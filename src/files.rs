use crate::{
    camera::{self, Device},
    render::{Photo, Surface},
    scene::Look,
};
use anyhow::{Context, Result, ensure};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use pulse_ui::eframe;
use std::{
    fs::{self, File},
    io::BufReader,
    path::{Path, PathBuf},
    sync::Arc,
    thread::{self, JoinHandle},
};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

fn load(path: PathBuf) -> Result<Photo> {
    let file =
        File::open(&path).context("Cannot open the background. Choose a local JPEG or PNG.")?;
    ensure!(
        file.metadata()?.len() <= 48 * 1024 * 1024,
        "Choose a background under 48 MiB."
    );
    let mut reader = ImageReader::new(BufReader::new(file)).with_guessed_format()?;
    ensure!(
        matches!(reader.format(), Some(ImageFormat::Jpeg | ImageFormat::Png)),
        "Select a PNG or JPEG image."
    );
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(192 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let (w, h) = decoder.dimensions();
    ensure!(
        w > 0 && h > 0 && u64::from(w) * u64::from(h) <= 24_000_000,
        "Choose a background up to 24 megapixels."
    );
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    if image.width().max(image.height()) > 2560 {
        image = image.thumbnail(2560, 2560);
    }
    let size = [image.width() as usize, image.height() as usize];
    let image = image.into_rgba8();
    let pixels = image
        .as_raw()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&[r, g, b, a]| [b, g, r, a])
        .collect();
    Ok(Photo {
        path,
        image: Surface { size, pixels },
    })
}

fn save(frame: &Surface, path: &Path) -> Result<()> {
    ensure!(
        path.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("png")),
        "Use a file name ending in .png."
    );
    ensure!(
        !path.try_exists()?,
        "This file already exists. Choose a new name."
    );
    let mut staging = tempfile::Builder::new()
        .prefix(".webcam-")
        .tempfile_in(path.parent().context("Select a folder")?)
        .context("Cannot create the snapshot. Choose a writable folder.")?;
    let [w, h] = frame.size;
    let rgb: Vec<u8> = frame
        .pixels
        .iter()
        .flat_map(|&[b, g, r, _]| [r, g, b])
        .collect();
    image::write_buffer_with_format(
        staging.as_file_mut(),
        &rgb,
        w as u32,
        h as u32,
        image::ExtendedColorType::Rgb8,
        ImageFormat::Png,
    )
    .context("Could not encode the PNG. Check free disk space.")?;
    staging.as_file().sync_all()?;
    staging
        .persist_noclobber(path)
        .context("Cannot publish this file. Choose a new name.")?;
    Ok(())
}

fn filename() -> String {
    let mut t = Default::default();
    unsafe { GetLocalTime(&mut t) };
    format!(
        "Webcam-{:04}{:02}{:02}-{:02}{:02}{:02}-{:03}.png",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
    )
}

pub enum Done {
    Cameras(Vec<Device>),
    Background(Arc<Photo>, Option<Look>),
    Snapshot(PathBuf),
    Cancelled,
}

pub struct Work {
    pub label: &'static str,
    handle: JoinHandle<Result<Done>>,
}

impl Work {
    fn spawn(
        label: &'static str,
        work: impl FnOnce() -> Result<Done> + Send + 'static,
    ) -> Result<Self> {
        let handle = thread::Builder::new().name(label.to_owned()).spawn(work)?;
        Ok(Self { label, handle })
    }

    pub fn devices() -> Result<Self> {
        Self::spawn("Finding cameras", || {
            let list = camera::devices().context(
                "Check Windows camera permissions, the camera connection and any physical privacy switch.",
            )?;
            Ok(Done::Cameras(list))
        })
    }

    pub fn background(
        frame: &eframe::Frame,
        path: Option<PathBuf>,
        scene: Option<Look>,
    ) -> Result<Self> {
        let picker = rfd::FileDialog::new()
            .set_parent(frame)
            .set_title("Choose a background")
            .add_filter("Photo", &["jpg", "jpeg", "png"]);
        Self::spawn("Opening background", move || {
            let Some(path) = path.or_else(|| picker.pick_file()) else {
                return Ok(Done::Cancelled);
            };
            let photo = load(path).context("Background not applied")?;
            Ok(Done::Background(Arc::new(photo), scene))
        })
    }

    pub fn snapshot(
        frame: &eframe::Frame,
        image: Arc<Surface>,
        folder: Option<PathBuf>,
    ) -> Result<Self> {
        let name = filename();
        let picker = rfd::FileDialog::new()
            .set_parent(frame)
            .set_title("Save processed snapshot")
            .add_filter("PNG image", &["png"])
            .set_file_name(&name);
        Self::spawn("Saving snapshot", move || {
            let mut path = if let Some(folder) = folder {
                fs::create_dir_all(&folder)
                    .context("Cannot open the snapshots folder. Try Save as.")?;
                folder.join(name)
            } else if let Some(path) = picker.save_file() {
                path
            } else {
                return Ok(Done::Cancelled);
            };
            if path.extension().is_none() {
                path.set_extension("png");
            }
            save(&image, &path)?;
            Ok(Done::Snapshot(path))
        })
    }

    pub fn finished(&self) -> bool {
        self.handle.is_finished()
    }

    pub fn result(self) -> Result<Done> {
        self.handle
            .join()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("{} interrupted. Please retry.", self.label)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        render::{Plan, Renderer},
        scene::{Fill, Mask, Resolution},
    };

    #[test]
    fn local_photo_key_and_full_resolution_snapshot_round_trip() -> Result<()> {
        let file = tempfile::Builder::new()
            .suffix(".png")
            .tempfile_in(".")?
            .into_temp_path();
        let photo = Surface {
            size: [8, 8],
            pixels: vec![[71, 80, 150, 255]; 64],
        };
        fs::remove_file(&file)?;
        save(&photo, &file)?;
        let mut plan = Plan::default();
        plan.look.canvas.resolution = Resolution::Small;
        plan.photo = Some(Arc::new(load(file.to_path_buf())?));
        plan.look.background.fill = Fill::Photo;
        plan.look.background.mask = Mask::Chroma;
        let input = Surface {
            size: [16, 9],
            pixels: (0..144)
                .map(|i| {
                    if i % 16 < 8 {
                        [0, 255, 0, 255]
                    } else {
                        [0, 0, 211, 255]
                    }
                })
                .collect(),
        };
        let finished = Renderer::new()?.render(&input, &plan, None);
        assert!(save(&finished, &file).is_err());
        assert_eq!(load(file.to_path_buf())?.image.size, [8, 8]);
        fs::remove_file(&file)?;
        save(&finished, &file)?;
        let snapshot = image::open(&file)?.into_rgb8();
        assert_eq!(snapshot.dimensions(), (640, 360));
        assert_eq!(snapshot.get_pixel(0, 0).0, [150, 80, 71]);
        assert_eq!(snapshot.get_pixel(639, 359).0, [211, 0, 0]);
        Ok(())
    }

    #[test]
    fn invalid_picture_fails_without_replacing_file() -> Result<()> {
        let path = tempfile::NamedTempFile::new_in(".")?.into_temp_path();
        fs::write(&path, b"not a picture")?;
        assert!(load(path.to_path_buf()).is_err());
        assert_eq!(fs::read(&path)?, b"not a picture");
        Ok(())
    }
}
