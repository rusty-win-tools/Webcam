use std::{fs, io, path::Path};

#[path = r"..\..\..\src\camera.rs"]
pub mod camera;
#[path = r"..\..\..\src\output.rs"]
pub mod output;
#[path = r"..\..\..\src\program.rs"]
pub mod program;
#[path = r"..\..\..\src\render.rs"]
pub mod render;
#[path = r"..\..\..\src\scene.rs"]
pub mod scene;
pub mod video;

// Use the original image processor, invalidation gates and native output. Only
// processed thumbnails in WinUI's BGRA format cross the private preview pipe.
extern crate self as pulse_ui;
pub use bridge as egui;

pub mod bridge {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    #[derive(Default, Clone)]
    pub struct Context(Arc<AtomicBool>);

    impl Context {
        pub fn request_repaint(&self) {
            self.0.store(true, Ordering::Release);
        }
        pub fn changed(&self) -> bool {
            self.0.swap(false, Ordering::AcqRel)
        }
    }

    pub struct Color32;
    impl Color32 {
        pub fn from_rgb(r: u8, g: u8, b: u8) -> [u8; 4] {
            [b, g, r, 255]
        }
    }

    pub struct ColorImage {
        pub size: [usize; 2],
        pub pixels: Vec<[u8; 4]>,
    }

    impl ColorImage {
        pub fn new(size: [usize; 2], pixels: Vec<[u8; 4]>) -> Self {
            Self { size, pixels }
        }
    }
}

pub fn save(path: &Path, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    let pending = path.with_added_extension(format!("pending-{}", std::process::id()));
    fs::write(&pending, bytes)?;
    fs::rename(pending, path)
}
