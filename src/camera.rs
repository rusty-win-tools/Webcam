use crate::{
    program::Program,
    render::{Renderer, Surface},
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    ptr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows::{
    Devices::Enumeration::{DeviceClass, DeviceInformation},
    Foundation::TypedEventHandler,
    Graphics::Imaging::{
        BitmapAlphaMode, BitmapBufferAccessMode, BitmapPixelFormat, SoftwareBitmap,
    },
    Media::{
        Capture::{
            Frames::{
                MediaFrameArrivedEventArgs, MediaFrameFormat, MediaFrameReader,
                MediaFrameReaderAcquisitionMode, MediaFrameReaderStartStatus, MediaFrameReference,
                MediaFrameSource, MediaFrameSourceKind,
            },
            MediaCapture, MediaCaptureFailedEventHandler, MediaCaptureInitializationSettings,
            MediaCaptureMemoryPreference, MediaCaptureSharingMode, MediaStreamType,
            StreamingCaptureMode,
        },
        MediaProperties::MediaEncodingSubtypes,
    },
    Win32::System::WinRT::{
        IMemoryBufferByteAccess, RO_INIT_MULTITHREADED, RO_INIT_SINGLETHREADED, RO_INIT_TYPE,
        RoInitialize, RoUninitialize,
    },
    core::{AgileReference, HSTRING, Interface},
};
use windows_future::{AsyncStatus, IAsyncAction, IAsyncInfo};

struct Apartment;

impl Apartment {
    fn enter(mode: RO_INIT_TYPE) -> Result<Self> {
        unsafe { RoInitialize(mode)? };
        Ok(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}

#[derive(Clone)]
pub struct Device {
    id: String,
    pub name: String,
}

#[derive(Clone, Copy, Default, PartialEq)]
pub enum Profile {
    #[default]
    Hd,
    Full,
    Shared,
}

impl Profile {
    pub const ALL: [Self; 3] = [Self::Hd, Self::Full, Self::Shared];

    pub fn label(self) -> &'static str {
        match self {
            Self::Hd => "Prefer 720p",
            Self::Full => "Prefer 1080p",
            Self::Shared => "Shared",
        }
    }
}

fn wait(op: &impl Interface, stop: &AtomicBool, seconds: u64) -> Result<()> {
    let info: IAsyncInfo = op.cast()?;
    let started = Instant::now();
    while info.Status()? == AsyncStatus::Started {
        if stop.load(Relaxed) || started.elapsed().as_secs() >= seconds {
            let _ = info.Cancel();
            bail!("Camera operation interrupted. Check the device and Windows camera permissions.");
        }
        thread::sleep(Duration::from_millis(12));
    }
    ensure!(!stop.load(Relaxed), "Camera stopped.");
    Ok(())
}

pub fn devices() -> Result<Vec<Device>> {
    let _apartment = Apartment::enter(RO_INIT_MULTITHREADED)?;
    let op = DeviceInformation::FindAllAsyncDeviceClass(DeviceClass::VideoCapture)?;
    wait(&op, &AtomicBool::new(false), 12)?;
    let mut list = Vec::new();
    for item in op.GetResults()? {
        if item.IsEnabled()? {
            let id = item.Id()?.to_string();
            if !id.is_empty() {
                let name = item.Name()?.to_string();
                list.push(Device { name, id });
            }
        }
    }
    list.sort_by_cached_key(|d| d.name.to_lowercase());
    ensure!(
        !list.is_empty(),
        "No enabled camera found. Connect or enable a camera, then refresh."
    );
    Ok(list)
}

fn score(profile: Profile, w: u32, h: u32, fps: u32) -> Option<u32> {
    if !(16..=4096).contains(&w) || !(16..=4096).contains(&h) || w * h > 8_847_360 {
        return None;
    }
    let target = if profile == Profile::Hd {
        [1280, 720]
    } else {
        [1920, 1080]
    };
    let speed_penalty = if fps < 24 { 2400 } else { 0 };
    Some(
        speed_penalty
            + w.abs_diff(target[0])
            + h.abs_diff(target[1])
            + 4 * fps.min(240).abs_diff(30),
    )
}

fn input(capture: &MediaCapture, profile: Profile, stop: &AtomicBool) -> Result<MediaFrameSource> {
    let mut selected: Option<(u32, MediaFrameSource, Option<MediaFrameFormat>)> = None;
    for item in capture.FrameSources()? {
        let source = item.Value()?;
        let info = source.Info()?;
        let stream = info.MediaStreamType()?;
        if info.SourceKind()? != MediaFrameSourceKind::Color
            || !matches!(
                stream,
                MediaStreamType::VideoPreview | MediaStreamType::VideoRecord
            )
        {
            continue;
        }
        let penalty = u32::from(stream != MediaStreamType::VideoPreview);
        if profile == Profile::Shared {
            if selected.as_ref().is_none_or(|s| s.0 > penalty) {
                selected = Some((penalty, source, None));
            }
            continue;
        }
        for format in source.SupportedFormats()? {
            let Ok(video) = format.VideoFormat() else {
                continue;
            };
            let fps = format
                .FrameRate()
                .and_then(|rate| {
                    let denominator = rate.Denominator()?.max(1);
                    Ok(rate.Numerator()?.saturating_add(denominator / 2) / denominator)
                })
                .unwrap_or(0);
            if let Some(cost) = score(profile, video.Width()?, video.Height()?, fps) {
                let cost = cost + penalty;
                if selected.as_ref().is_none_or(|s| s.0 > cost) {
                    selected = Some((cost, source.clone(), Some(format)));
                }
            }
        }
    }
    let (_, source, format) =
        selected.context("No usable color video stream. Try Shared mode or another camera.")?;
    if let Some(format) = format {
        let change = source.SetFormatAsync(&format)?;
        wait(&change, stop, 10)?;
        change
            .GetResults()
            .context("The camera refused this format. Try Shared mode.")?;
    }
    Ok(source)
}

fn dimensions(bitmap: &SoftwareBitmap) -> Result<[usize; 2]> {
    let (w, h) = (bitmap.PixelWidth()?, bitmap.PixelHeight()?);
    ensure!(
        (1..=4096).contains(&w) && (1..=4096).contains(&h) && w * h <= 8_847_360,
        "Unsupported input size {w} × {h}. Try Prefer 720p."
    );
    Ok([w as usize, h as usize])
}

fn copy_bitmap(bitmap: &SoftwareBitmap) -> Result<Surface> {
    let size @ [w, h] = dimensions(bitmap)?;
    let converted;
    let bitmap = if bitmap.BitmapPixelFormat()? == BitmapPixelFormat::Bgra8 {
        bitmap
    } else {
        converted = SoftwareBitmap::ConvertWithAlpha(
            bitmap,
            BitmapPixelFormat::Bgra8,
            BitmapAlphaMode::Ignore,
        )
        .context("Cannot convert this camera's pixel format. Try another input mode")?;
        &converted
    };
    let buffer = bitmap.LockBuffer(BitmapBufferAccessMode::Read)?;
    let plane = buffer.GetPlaneDescription(0)?;
    ensure!(
        plane.Width >= w as i32
            && plane.Height >= h as i32
            && plane.Stride.unsigned_abs() as usize >= w * 4,
        "Invalid video stride reported by the camera."
    );
    let lease = buffer.CreateReference()?;
    let access: IMemoryBufferByteAccess = lease.cast()?;
    let (mut pointer, mut capacity) = (ptr::null_mut(), 0);
    unsafe {
        access.GetBuffer(&mut pointer, &mut capacity)?;
    }
    ensure!(!pointer.is_null(), "The camera supplied an empty frame.");
    let mut pixels = Vec::with_capacity(w * h);
    for y in 0..h {
        let offset = i64::from(plane.StartIndex) + y as i64 * i64::from(plane.Stride);
        ensure!(
            offset >= 0 && offset + w as i64 * 4 <= i64::from(capacity),
            "Camera buffer is truncated."
        );
        // Keep the bitmap lock and memory reference alive for each bounded row.
        let row = unsafe {
            std::slice::from_raw_parts(pointer.add(offset as usize).cast::<[u8; 4]>(), w)
        };
        pixels.extend_from_slice(row);
    }
    drop(access);
    lease.Close()?;
    buffer.Close()?;
    Ok(Surface { size, pixels })
}

type Delivery = (Instant, windows::core::Result<MediaFrameReference>);

#[derive(Default)]
struct Mailbox(Mutex<Option<Delivery>>);

impl Mailbox {
    fn replace(&self, incoming: Option<Delivery>) {
        let old = std::mem::replace(
            &mut *self.0.lock().unwrap_or_else(|e| e.into_inner()),
            incoming,
        );
        if let Some((_, Ok(frame))) = old {
            let _ = frame.Close();
        }
    }
}

struct Reader {
    reader: MediaFrameReader,
    token: i64,
    arrived: mpsc::Receiver<()>,
    frames: Arc<Mailbox>,
}

impl Reader {
    fn open(
        capture: &MediaCapture,
        source: &MediaFrameSource,
        stop: &AtomicBool,
        bgra: bool,
    ) -> Result<Self> {
        let op = if bgra {
            capture.CreateFrameReaderWithSubtypeAsync(source, &MediaEncodingSubtypes::Bgra8()?)?
        } else {
            capture.CreateFrameReaderAsync(source)?
        };
        wait(&op, stop, 12)?;
        let reader = op.GetResults()?;
        let _ = reader.SetAcquisitionMode(MediaFrameReaderAcquisitionMode::Realtime);
        let (notify, arrived) = mpsc::sync_channel(1);
        let frames = Arc::new(Mailbox::default());
        let inbox = frames.clone();
        let handler = TypedEventHandler::<MediaFrameReader, MediaFrameArrivedEventArgs>::new(
            move |reader, _| {
                let at = Instant::now();
                let frame = reader.ok()?.TryAcquireLatestFrame();
                if let Err(e) = &frame
                    && e.code().is_ok()
                {
                    return Ok(());
                }
                inbox.replace(Some((at, frame)));
                let _ = notify.try_send(());
                Ok(())
            },
        );
        let token = reader.FrameArrived(&handler)?;
        let stream = Self {
            reader,
            token,
            arrived,
            frames,
        };
        let start = stream.reader.StartAsync()?;
        wait(&start, stop, 12)?;
        match start.GetResults()? {
            MediaFrameReaderStartStatus::Success => Ok(stream),
            MediaFrameReaderStartStatus::ExclusiveControlNotAvailable => {
                bail!("Camera busy. Close other camera apps or select Shared mode.")
            }
            MediaFrameReaderStartStatus::DeviceNotAvailable => {
                bail!("Camera unavailable. Reconnect it and refresh the list.")
            }
            MediaFrameReaderStartStatus::OutputFormatNotSupported => {
                bail!("Unsupported camera format. Change input mode.")
            }
            _ => bail!(
                "The camera failed to start. Check privacy settings or choose a different device."
            ),
        }
    }

    fn run(
        &self,
        program: &Program,
        stop: &AtomicBool,
        failures: mpsc::Receiver<String>,
    ) -> Result<()> {
        let renderer = Renderer::new()?;
        let mut last = Instant::now();
        let mut meter = last;
        let mut count = 0;
        let mut fps = 0.;
        let mut next = last;
        while !stop.load(Relaxed) {
            if let Ok(message) = failures.try_recv() {
                bail!("Camera disconnected or stopped: {message}. Refresh the list and restart.");
            }
            ensure!(
                last.elapsed().as_secs() < 6,
                "No frames for six seconds. Check the camera, then select Refresh and start again."
            );
            match self.arrived.recv_timeout(Duration::from_millis(100)) {
                Ok(()) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(_) => bail!("The camera event stream ended. Reconnect the device."),
            }
            let Some((at, frame)) = self
                .frames
                .0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take()
            else {
                continue;
            };
            let frame = frame.context("Camera frame unavailable. Try Shared mode.")?;
            last = Instant::now();
            if last < next || !program.processing() {
                let _ = frame.Close();
                continue;
            }
            next = last + Duration::from_millis(30);
            let result = frame
                .VideoMediaFrame()
                .and_then(|f| f.SoftwareBitmap())
                .context("This camera did not return CPU video. Try another input mode.")
                .and_then(|bitmap| {
                    let result = copy_bitmap(&bitmap);
                    let _ = bitmap.Close();
                    result
                });
            let _ = frame.Close();
            let raw = Arc::new(result?);
            let Some(request) = program.request(at, &raw) else {
                continue;
            };
            let image = renderer.render(&raw, &request.plan, request.plate.as_deref());
            count += 1;
            if meter.elapsed().as_secs() >= 1 {
                fps = count as f32 / meter.elapsed().as_secs_f32();
                meter = Instant::now();
                count = 0;
            }
            program.publish(request, image, fps);
        }
        Ok(())
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let _ = self.reader.RemoveFrameArrived(self.token);
        self.frames.replace(None);
        if let Ok(action) = self.reader.StopAsync() {
            let _ = wait(&action, &AtomicBool::new(false), 2);
        }
        let _ = self.reader.Close();
    }
}

struct Startup {
    capture: AgileReference<MediaCapture>,
    init: IAsyncAction,
    id: String,
    profile: Profile,
}

impl Startup {
    fn run(self, program: &Program, stop: &AtomicBool) -> Result<()> {
        let _apartment = Apartment::enter(RO_INIT_MULTITHREADED)?;
        let startup = self;
        let capture = startup.capture.resolve()?;
        let result = startup.stream(&capture, program, stop);
        program.end();
        let _ = capture.Close();
        result
    }

    fn stream(&self, capture: &MediaCapture, program: &Program, stop: &AtomicBool) -> Result<()> {
        wait(&self.init, stop, 30)?;
        self.init.GetResults().context("Windows could not open the camera. Allow desktop apps under Settings > Privacy > Camera, or try Shared mode.")?;
        let settings = capture.MediaCaptureSettings()?;
        ensure!(
            settings.StreamingCaptureMode()? == StreamingCaptureMode::Video
                && settings
                    .VideoDeviceId()?
                    .to_string()
                    .eq_ignore_ascii_case(&self.id),
            "Camera identity changed. Refresh the list and explicitly select the device."
        );
        let (send, errors) = mpsc::sync_channel(1);
        let failed = capture.Failed(&MediaCaptureFailedEventHandler::new(move |_, event| {
            let message = event
                .as_ref()
                .and_then(|e| e.Message().ok())
                .map_or_else(|| "device unavailable".into(), |msg| msg.to_string());
            let _ = send.try_send(message);
            Ok(())
        }))?;
        let source = input(capture, self.profile, stop)
            .context("Cannot select the video format. Try Shared mode")?;
        let reader = Reader::open(capture, &source, stop, true).or_else(|e| {
            if stop.load(Relaxed) {
                return Err(e);
            }
            Reader::open(capture, &source, stop, false).context(
                "Unable to read a color stream. Close other camera apps or try another mode",
            )
        })?;
        let result = reader.run(program, stop, errors);
        program.end();
        let _ = capture.RemoveFailed(failed);
        drop(reader);
        result
    }
}

pub struct Camera {
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<Result<()>>>,
    program: Arc<Program>,
    owner: MediaCapture,
    _apartment: Apartment,
}

impl Camera {
    pub fn start(device: Device, profile: Profile, program: Arc<Program>) -> Result<Self> {
        ensure!(!device.id.is_empty(), "Choose a camera first.");
        // Initiate consent from the foreground STA. The worker receives a
        // marshalled reference; it never assumes MediaCapture itself is Send.
        let apartment = Apartment::enter(RO_INIT_SINGLETHREADED)?;
        let settings = MediaCaptureInitializationSettings::new()?;
        settings.SetStreamingCaptureMode(StreamingCaptureMode::Video)?;
        settings.SetVideoDeviceId(&HSTRING::from(&device.id))?;
        settings.SetMemoryPreference(MediaCaptureMemoryPreference::Cpu)?;
        settings.SetSharingMode(if profile == Profile::Shared {
            MediaCaptureSharingMode::SharedReadOnly
        } else {
            MediaCaptureSharingMode::ExclusiveControl
        })?;
        let owner = MediaCapture::new()?;
        let capture = AgileReference::new(&owner)?;
        let init = owner.InitializeWithSettingsAsync(&settings)
            .context("Windows could not access the camera. Check privacy permissions and close other camera apps.")?;
        let startup = Startup {
            capture,
            init: init.clone(),
            id: device.id,
            profile,
        };
        let stop = Arc::new(AtomicBool::new(false));
        let cancelled = stop.clone();
        let output = program.clone();
        program.begin();
        let worker = thread::Builder::new()
            .name("Camera video".into())
            .spawn(move || {
                let result = startup.run(&output, &cancelled);
                output.end();
                if cancelled.load(Relaxed) {
                    Ok(())
                } else {
                    result
                }
            });
        match worker {
            Ok(worker) => Ok(Self {
                stop,
                worker: Some(worker),
                program,
                owner,
                _apartment: apartment,
            }),
            Err(e) => {
                program.end();
                let _ = init.Cancel();
                let _ = owner.Close();
                Err(e.into())
            }
        }
    }

    pub fn stop(&self) {
        self.stop.store(true, Relaxed);
        self.program.end();
    }

    pub fn stopping(&self) -> bool {
        self.stop.load(Relaxed)
    }

    pub fn finished(&mut self) -> Option<Result<()>> {
        if !self.worker.as_ref()?.is_finished() {
            return None;
        }
        Some(self.worker.take()?.join().unwrap_or_else(|_| {
            Err(anyhow::anyhow!(
                "The camera worker stopped. Reconnect or choose another input mode."
            ))
        }))
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        self.stop();
        let _ = self.owner.Close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_windows_bitmap_round_trips_bgra_rows_without_a_camera() -> Result<()> {
        let _apartment = Apartment::enter(RO_INIT_MULTITHREADED)?;
        let bitmap = SoftwareBitmap::CreateWithAlpha(
            BitmapPixelFormat::Bgra8,
            13,
            7,
            BitmapAlphaMode::Ignore,
        )?;
        {
            let buffer = bitmap.LockBuffer(BitmapBufferAccessMode::Write)?;
            let plane = buffer.GetPlaneDescription(0)?;
            let lease = buffer.CreateReference()?;
            let bytes: IMemoryBufferByteAccess = lease.cast()?;
            let (mut ptr, mut capacity) = (ptr::null_mut(), 0);
            unsafe {
                bytes.GetBuffer(&mut ptr, &mut capacity)?;
            }
            assert!(!ptr.is_null());
            for y in 0..7 {
                let offset = (plane.StartIndex + y * plane.Stride) as usize;
                assert!(offset + 13 * 4 <= capacity as usize);
                let row = unsafe {
                    std::slice::from_raw_parts_mut(ptr.add(offset).cast::<[u8; 4]>(), 13)
                };
                for (x, pixel) in row.iter_mut().enumerate() {
                    *pixel = [x as u8, y as u8, 123, 255];
                }
            }
            drop(bytes);
            lease.Close()?;
            buffer.Close()?;
        }
        let frame = copy_bitmap(&bitmap)?;
        assert_eq!(frame.size, [13, 7]);
        assert_eq!(frame.pixels[13], [0, 1, 123, 255]);
        assert_eq!(frame.pixels[90], [12, 6, 123, 255]);
        Ok(())
    }

    #[test]
    fn format_choice_avoids_slow_large_modes_and_prefers_near_target() {
        assert!(score(Profile::Hd, 1280, 720, 30) < score(Profile::Hd, 1920, 1080, 30));
        assert!(score(Profile::Full, 1280, 720, 30) < score(Profile::Full, 1920, 1080, 10));
        assert!(score(Profile::Full, 8192, 8192, 30).is_none());
    }
}
