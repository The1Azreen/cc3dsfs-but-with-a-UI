//! Saves the screens as shown (crop, rotation and 3D mode applied, no
//! screen filter) as PNG files in Pictures\cc3dsfs.

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};

use crate::capture::frame::Plane;

fn folder() -> PathBuf {
    dirs::picture_dir().or_else(dirs::config_dir).unwrap_or_else(|| PathBuf::from(".")).join("cc3dsfs")
}

fn write_png(path: &Path, plane: &Plane) -> Result<(), String> {
    let file = File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut encoder = png::Encoder::new(BufWriter::new(file), plane.width as u32, plane.height as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(&plane.rgb).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())
}

/// Writes `<stamp>_top.png` and `<stamp>_bottom.png` (for the screens that
/// are shown) into `dir`. Returns the files written.
pub fn save_to(dir: &Path, stamp: &str, top: Option<&Plane>, bottom: Option<&Plane>) -> Result<Vec<PathBuf>, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut written = Vec::new();
    for (name, plane) in [("top", top), ("bottom", bottom)] {
        let Some(plane) = plane else { continue };
        let path = dir.join(format!("cc3dsfs_{stamp}_{name}.png"));
        write_png(&path, plane)?;
        written.push(path);
    }
    if written.is_empty() {
        return Err("No screens are shown".into());
    }
    Ok(written)
}

/// Saves into Pictures\cc3dsfs with a timestamp. Returns the folder.
pub fn save(top: Option<&Plane>, bottom: Option<&Plane>) -> Result<PathBuf, String> {
    let dir = folder();
    let stamp = chrono::Local::now().format("%Y%m%d_%H%M%S%.3f").to_string().replace('.', "_");
    save_to(&dir, &stamp, top, bottom)?;
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_readable_pngs() {
        let dir = std::env::temp_dir().join(format!("cc3dsfs_shot_test_{}", std::process::id()));
        let top = Plane { width: 3, height: 2, rgb: (0..18).collect() };
        let files = save_to(&dir, "t", Some(&top), None).unwrap();
        assert_eq!(files.len(), 1);
        let decoder = png::Decoder::new(std::io::BufReader::new(File::open(&files[0]).unwrap()));
        let mut reader = decoder.read_info().unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        assert_eq!((info.width, info.height), (3, 2));
        assert_eq!(&buf[..18], &top.rgb[..]);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(save_to(&dir, "t", None, None).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
