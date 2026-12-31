use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use rusty_webcam_engine::render::{Photo, Surface};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::BufReader,
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::{Component, Path, PathBuf},
};
use windows_sys::Win32::{
    Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, GetDriveTypeW},
    System::{
        SystemInformation::GetLocalTime,
        WindowsProgramming::{DRIVE_CDROM, DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOVABLE},
    },
};

fn local_entry(path: &Path) -> Result<fs::Metadata> {
    ensure!(
        crate::store::local(path) && !path.components().any(|part| part == Component::ParentDir),
        "Choose a full path on a local drive."
    );
    let root: Vec<u16> = path.as_os_str().encode_wide().take(3).chain([0]).collect();
    ensure!(
        matches!(
            unsafe { GetDriveTypeW(root.as_ptr()) },
            DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_CDROM | DRIVE_RAMDISK
        ),
        "Choose a local drive, not a mapped network location."
    );
    let mut entry = None;
    for part in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let metadata = fs::symlink_metadata(part).context("Cannot access this photo or folder.")?;
        ensure!(
            metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
            "Choose a local file or folder, not a shortcut, junction or cloud link."
        );
        entry = Some(metadata);
    }
    entry.context("Select a local picture or folder.")
}

pub fn select(paths: &Value) -> Result<Photo> {
    let [file] = paths.as_array().map(Vec::as_slice).unwrap_or_default() else {
        anyhow::bail!("Choose one local JPEG or PNG background at a time.");
    };
    load(PathBuf::from(
        file.as_str()
            .context("Choose a local photo, not a folder.")?,
    ))
}

pub fn load(path: PathBuf) -> Result<Photo> {
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let format = match extension.as_str() {
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        "png" => ImageFormat::Png,
        _ => anyhow::bail!("Choose a .jpg, .jpeg or .png image."),
    };
    let selected = local_entry(&path)?;
    ensure!(
        selected.is_file() && (1..=48 * 1024 * 1024).contains(&selected.len()),
        "Choose one non-empty local image up to 48 MiB, not a folder or link."
    );
    let file = File::open(&path).context("Cannot open this photo. Choose a local JPEG or PNG.")?;
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file() && metadata.len() <= 48 * 1024 * 1024,
        "Select an image under 48 MiB."
    );
    let mut reader = ImageReader::new(BufReader::new(file)).with_guessed_format()?;
    ensure!(
        reader.format() == Some(format),
        "The photo is not a JPEG or PNG matching its extension."
    );
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(192 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let (w, h) = decoder.dimensions();
    ensure!(
        (1..=8192).contains(&w)
            && (1..=8192).contains(&h)
            && u64::from(w) * u64::from(h) <= 24_000_000,
        "Choose a photo up to 24 megapixels and 8192 pixels per side."
    );
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    if image.width().max(image.height()) > 2560 {
        image = image.thumbnail(2560, 2560);
    }
    let size = [image.width() as usize, image.height() as usize];
    let pixels = image
        .into_rgba8()
        .pixels()
        .map(|p| {
            let [r, g, b, a] = p.0;
            [b, g, r, a]
        })
        .collect();
    Ok(Photo {
        path,
        image: Surface { size, pixels },
    })
}

pub fn preview(photo: &Photo) -> Value {
    let [width, height] = photo.image.size;
    let step = width.div_ceil(360).max(height.div_ceil(240));
    let size = [width.div_ceil(step), height.div_ceil(step)];
    let mut bgra = Vec::with_capacity(size[0] * size[1] * 4);
    for row in photo.image.pixels.chunks_exact(width).step_by(step) {
        for &[b, g, r, a] in row.iter().step_by(step) {
            let blend = |c: u8| ((u16::from(c) * u16::from(a) + 127) / 255) as u8;
            bgra.extend_from_slice(&[blend(b), blend(g), blend(r), a]);
        }
    }
    json!({"size":size,"pixels":STANDARD.encode(bgra)})
}

fn safe_name(name: &str) -> Result<String> {
    let name = name.trim();
    ensure!(
        !name.is_empty()
            && name.chars().count() <= 100
            && !name.ends_with('.')
            && !name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
            && !name.chars().any(char::is_control),
        "Enter a file name without folders or special characters."
    );
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let reserved = matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || (stem.starts_with("COM") || stem.starts_with("LPT"))
        && stem.chars().count() == 4
        && stem.ends_with(|c: char| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³'));
    ensure!(!reserved && !stem.is_empty(), "Choose another file name.");
    Ok(if name.to_ascii_lowercase().ends_with(".png") {
        name.to_owned()
    } else {
        format!("{name}.png")
    })
}

pub fn destination(folder: Option<&str>, name: Option<&str>) -> Result<PathBuf> {
    if let Some(folder) = folder {
        let dir = Path::new(folder);
        ensure!(local_entry(dir)?.is_dir(), "Choose a local folder.");
        return Ok(dir.join(safe_name(name.context("Enter a PNG name.")?)?));
    }
    let dir = crate::data_dir()?.join("Snapshots");
    fs::create_dir_all(&dir)?;
    let mut t = Default::default();
    unsafe { GetLocalTime(&mut t) };
    Ok(dir.join(format!(
        "Webcam-{:04}{:02}{:02}-{:02}{:02}{:02}-{:03}.png",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
    )))
}

pub fn save(image: &Surface, path: &Path) -> Result<()> {
    ensure!(
        path.extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("png")),
        "Use a PNG file name."
    );
    ensure!(!path.try_exists()?, "That file exists. Choose a new name.");
    let mut staging = tempfile::Builder::new()
        .prefix(".webcam-")
        .tempfile_in(path.parent().context("Select a folder.")?)?;
    let [w, h] = image.size;
    let rgb: Vec<u8> = image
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
    )?;
    staging.as_file().sync_all()?;
    staging
        .persist_noclobber(path)
        .context("Could not publish the snapshot. Choose another file name.")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_names_cannot_escape_selected_folder_or_name_a_device() {
        for name in [
            "..",
            r"..\outside.png",
            "file.png:stream",
            "NUL",
            "COM1.png",
            "aux .png",
        ] {
            assert!(safe_name(name).is_err());
        }
        assert_eq!(safe_name("My shot").unwrap(), "My shot.png");
    }

    #[test]
    fn synthetic_bgra_snapshots_roundtrip_and_refuse_overwrite() -> Result<()> {
        let path = tempfile::Builder::new()
            .suffix(".png")
            .tempfile_in(".")?
            .into_temp_path();
        fs::remove_file(&path)?;
        let surface = Surface {
            size: [2, 1],
            pixels: vec![[1, 7, 90, 255], [80, 12, 43, 255]],
        };
        save(&surface, &path)?;
        assert!(save(&surface, &path).is_err());
        let reopening = std::env::current_dir()?.join(path.file_name().unwrap());
        let photo = load(reopening)?;
        assert_eq!(photo.image.pixels, surface.pixels);
        Ok(())
    }

    #[test]
    fn background_selection_is_all_or_nothing_and_validates_content() -> Result<()> {
        let file = tempfile::Builder::new()
            .suffix(".png")
            .tempfile_in(".")?
            .into_temp_path();
        let path = std::env::current_dir()?.join(file.file_name().unwrap());
        assert!(select(&json!([])).is_err());
        assert!(select(&json!([path, path])).is_err());
        assert!(select(&json!([r"\\remote\share\image.png"])).is_err());
        assert!(select(&json!([r"Z:\photo.png:stream.png"])).is_err());
        assert!(select(&json!([r"C:\folder\..\other.png"])).is_err());
        fs::write(&file, b"not an image")?;
        assert!(select(&json!([path])).is_err());
        assert_eq!(fs::read(&file)?, b"not an image");
        image::RgbImage::new(1, 1).save_with_format(&file, ImageFormat::Jpeg)?;
        assert!(select(&json!([path])).is_err());
        image::RgbImage::new(8193, 1).save(&file)?;
        assert!(select(&json!([path])).is_err());
        image::RgbaImage::from_pixel(721, 30, image::Rgba([0, 51, 255, 128])).save(&file)?;
        let photo = select(&json!([path]))?;
        let thumbnail = preview(&photo);
        assert_eq!(thumbnail["size"], json!([241, 10]));
        let data = STANDARD.decode(thumbnail["pixels"].as_str().unwrap())?;
        assert_eq!(&data[..4], &[128, 26, 0, 128]);
        Ok(())
    }
}
