use crate::{program::Program, render::Surface};
use std::{
    io,
    ptr::{null, null_mut},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicIsize, Ordering::SeqCst},
        mpsc,
    },
    thread::{self, JoinHandle},
};
use windows_sys::{
    Win32::{
        Foundation::{HWND, RECT},
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::w,
};

const CLASS: *const u16 = w!("RustyWebcamCleanOutput");
const REDRAW: u32 = WM_APP + 1;
const SHOW: u32 = WM_APP + 2;
const QUIT: u32 = WM_APP + 3;
const MUTE: i32 = 1;

#[derive(Default, Clone, Copy, PartialEq)]
pub enum Scale {
    #[default]
    Fit,
    Native,
    Half,
}

#[derive(Default)]
pub struct Signal {
    handle: AtomicIsize,
    queued: AtomicBool,
}

impl Signal {
    fn post(&self, message: u32, wp: usize, lp: isize) -> io::Result<()> {
        let hwnd = self.handle.load(SeqCst) as HWND;
        if hwnd.is_null() {
            return Err(io::Error::other(
                "Output window unavailable. Reopen the output.",
            ));
        }
        if unsafe { PostMessageW(hwnd, message, wp, lp) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn repaint(&self) {
        if self.handle.load(SeqCst) != 0
            && !self.queued.swap(true, SeqCst)
            && self.post(REDRAW, 0, 0).is_err()
        {
            self.queued.store(false, SeqCst);
        }
    }
}

pub struct Window {
    program: Arc<Program>,
    worker: Option<JoinHandle<()>>,
}

impl Window {
    pub fn new(program: Arc<Program>) -> io::Result<Self> {
        let shared = program.clone();
        let (ready, started) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("Clean output".into())
            .spawn(move || {
                let hwnd = match create(&shared) {
                    Ok(window) => window,
                    Err(e) => {
                        let _ = ready.send(Err(e));
                        return;
                    }
                };
                shared.window.handle.store(hwnd as isize, SeqCst);
                unsafe {
                    if ready.send(Ok(())).is_ok() {
                        let mut msg = MSG::default();
                        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                            TranslateMessage(&msg);
                            DispatchMessageW(&msg);
                        }
                    }
                    shared.window.handle.store(0, SeqCst);
                    shared.window.queued.store(false, SeqCst);
                    if IsWindow(hwnd) != 0 {
                        DestroyWindow(hwnd);
                    }
                    UnregisterClassW(CLASS, GetModuleHandleW(null()));
                }
                shared.close_output();
            })?;
        started.recv().map_err(io::Error::other)??;
        Ok(Self {
            program,
            worker: Some(worker),
        })
    }

    pub fn show(&self, [w, h]: [usize; 2], scale: Scale) -> io::Result<()> {
        self.program.arm(false);
        self.program
            .window
            .post(SHOW, w | (h << 16), scale as isize)
    }

    pub fn hide(&self) -> io::Result<()> {
        self.program.arm(false);
        self.program.window.post(WM_CLOSE, 0, 0)
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        self.program.arm(false);
        if let Some(worker) = self.worker.take() {
            let _ = self.program.window.post(QUIT, 0, 0);
            let _ = worker.join();
        }
    }
}

fn create(program: &Program) -> io::Result<HWND> {
    unsafe {
        let instance = GetModuleHandleW(null());
        let class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(handle_message),
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: GetStockObject(BLACK_BRUSH),
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(io::Error::last_os_error());
        }
        let window = CreateWindowExW(
            WS_EX_APPWINDOW,
            CLASS,
            w!("Rusty Webcam - Clean Output"),
            WS_POPUP | WS_SYSMENU,
            60,
            60,
            640,
            360,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if window.is_null() {
            let error = io::Error::last_os_error();
            UnregisterClassW(CLASS, instance);
            return Err(error);
        }
        // The output thread owns an Arc until after DestroyWindow.
        SetWindowLongPtrW(window, GWLP_USERDATA, std::ptr::from_ref(program) as isize);
        Ok(window)
    }
}

fn redraw(window: HWND) {
    unsafe {
        InvalidateRect(window, null(), 0);
        UpdateWindow(window);
    }
}

fn show(window: HWND, program: &Program, wp: usize, scale: isize) {
    let (w, h) = (wp & 0xffff, wp >> 16);
    if !(360..=1920).contains(&w) || !(360..=1920).contains(&h) {
        return;
    }
    unsafe {
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let screen = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        if GetMonitorInfoW(screen, &mut monitor) == 0 {
            program.paint_failed();
            return;
        }
        let area = monitor.rcWork;
        let (aw, ah) = (area.right - area.left, area.bottom - area.top);
        let factor = if scale == Scale::Native as isize {
            1.0
        } else if scale == Scale::Half as isize {
            0.5
        } else {
            (0.75 * (aw as f64 / w as f64).min(ah as f64 / h as f64)).min(1.)
        };
        let (width, height) = (
            (w as f64 * factor).round() as i32,
            (h as f64 * factor).round() as i32,
        );
        let (x, y) = (
            area.left + (aw - width).max(0) / 2,
            area.top + (ah - height).max(0) / 2,
        );
        if SetWindowPos(
            window,
            HWND_BOTTOM,
            x,
            y,
            width,
            height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        ) == 0
        {
            program.paint_failed();
            return;
        }
        let previous = program.status().output;
        let shortcut = previous.shortcut
            || RegisterHotKey(
                window,
                MUTE,
                MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
                b'M'.into(),
            ) != 0;
        program.open_output(shortcut, [width as usize, height as usize]);
        redraw(window);
    }
}

fn hide(window: HWND, program: &Program) {
    program.close_output();
    redraw(window);
    unsafe {
        UnregisterHotKey(window, MUTE);
        ShowWindow(window, SW_HIDE);
    }
}

unsafe extern "system" fn handle_message(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    unsafe {
        let data = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Program;
        let Some(program) = data.as_ref() else {
            return DefWindowProcW(hwnd, msg, wp, lp);
        };
        match msg {
            WM_ERASEBKGND => return 1,
            WM_NCHITTEST => return HTCAPTION as isize,
            WM_HOTKEY if wp == MUTE as usize => program.mute(),
            WM_KEYDOWN if wp == VK_ESCAPE as usize => program.mute(),
            WM_SYSCOMMAND if wp & 0xfff0 == SC_MINIMIZE as usize => hide(hwnd, program),
            WM_CLOSE => hide(hwnd, program),
            SHOW => show(hwnd, program, wp, lp),
            REDRAW => {
                program.window.queued.store(false, SeqCst);
                redraw(hwnd);
            }
            WM_PAINT | WM_PRINTCLIENT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = if msg == WM_PAINT {
                    BeginPaint(hwnd, &mut ps)
                } else {
                    wp as HDC
                };
                let mut rect = RECT::default();
                GetClientRect(hwnd, &mut rect);
                let surface = program.present();
                let ok = paint(dc, rect.right, rect.bottom, surface.as_deref());
                if msg == WM_PAINT {
                    EndPaint(hwnd, &ps);
                }
                if !ok {
                    program.paint_failed();
                }
            }
            QUIT => {
                hide(hwnd, program);
                DestroyWindow(hwnd);
            }
            WM_DESTROY => PostQuitMessage(0),
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        0
    }
}

fn bitmap(width: i32, height: i32) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn paint(dc: HDC, width: i32, height: i32, surface: Option<&Surface>) -> bool {
    if width <= 0 || height <= 0 {
        return true;
    }
    let black = || unsafe { PatBlt(dc, 0, 0, width, height, BLACKNESS) != 0 };
    let Some(frame) = surface else {
        return black();
    };
    let [w, h] = frame.size;
    if w == 0 || h == 0 || w * h != frame.pixels.len() {
        black();
        return false;
    }
    let (w, h) = (w as i32, h as i32);
    let ok = unsafe {
        if w != width || h != height {
            SetStretchBltMode(dc, HALFTONE);
            SetBrushOrgEx(dc, 0, 0, null_mut());
        }
        StretchDIBits(
            dc,
            0,
            0,
            width,
            height,
            0,
            0,
            w,
            h,
            frame.pixels.as_ptr().cast(),
            &bitmap(w, h),
            DIB_RGB_COLORS,
            SRCCOPY,
        ) > 0
    };
    if !ok {
        black();
    }
    ok
}

#[test]
fn synthetic_memory_dib_has_only_the_processed_image_then_black() {
    let mut pixels = vec![[0, 0, 255, 255]; 16];
    pixels[15] = [255, 0, 0, 255];
    let frame = Surface {
        size: [4, 4],
        pixels,
    };
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        assert!(!dc.is_null());
        let mut bits = null_mut();
        let dib = CreateDIBSection(dc, &bitmap(4, 4), DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        assert!(!dib.is_null());
        let old = SelectObject(dc, dib);
        assert!(paint(dc, 4, 4, Some(&frame)));
        assert_eq!(GetPixel(dc, 0, 0), 0x0000ff);
        assert_eq!(GetPixel(dc, 3, 3), 0xff0000);
        assert!(paint(dc, 4, 4, None));
        assert_eq!(GetPixel(dc, 0, 0), 0);
        assert_eq!(GetPixel(dc, 3, 3), 0);
        SelectObject(dc, old);
        DeleteObject(dib);
        DeleteDC(dc);
    }
}
