use crate::{
    camera::{Camera, Device, Profile},
    program::Program,
};
use anyhow::{Result, anyhow};
use std::{
    ptr::null_mut,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage, WM_QUIT,
};

pub struct Video {
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<Result<()>>>,
}

impl Video {
    pub fn start(device: Device, profile: Profile, program: Arc<Program>) -> Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let closing = stop.clone();
        // The IPC thread blocks on stdin, so the MediaCapture owner needs a
        // separate, pumping STA for initialization, consent and release.
        let worker = thread::Builder::new()
            .name("Camera owner".into())
            .spawn(move || {
                if closing.load(Ordering::Acquire) {
                    return Ok(());
                }
                let mut camera = Camera::start(device, profile, program)?;
                loop {
                    let mut msg = MSG::default();
                    for _ in 0..32 {
                        if unsafe { PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) } == 0 {
                            break;
                        }
                        if msg.message == WM_QUIT {
                            closing.store(true, Ordering::Release);
                        }
                        unsafe {
                            TranslateMessage(&msg);
                            DispatchMessageW(&msg);
                        }
                    }
                    if closing.load(Ordering::Acquire) && !camera.stopping() {
                        camera.stop();
                    }
                    if let Some(result) = camera.finished() {
                        return result;
                    }
                    thread::sleep(Duration::from_millis(12));
                }
            })?;
        Ok(Self {
            stop,
            worker: Some(worker),
        })
    }

    pub fn finished(&mut self) -> Option<Result<()>> {
        if !self.worker.as_ref()?.is_finished() {
            return None;
        }
        Some(
            self.worker
                .take()?
                .join()
                .unwrap_or_else(|_| Err(anyhow!("Camera worker interrupted."))),
        )
    }
}

impl Drop for Video {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
