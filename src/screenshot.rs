//! Saves the screens as shown (crop, rotation and 3D mode applied, no
//! screen filter) as PNG files in Pictures/cc3dsfs, and copies them to the
//! clipboard as one image (Windows and Linux desktops).

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use crate::capture::frame::Plane;

fn folder() -> PathBuf {
    dirs::picture_dir().or_else(dirs::config_dir).unwrap_or_else(|| PathBuf::from(".")).join("cc3dsfs")
}

fn encode_png(out: impl Write, plane: &Plane) -> Result<(), String> {
    let mut encoder = png::Encoder::new(out, plane.width as u32, plane.height as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(&plane.rgb).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())
}

fn write_png(path: &Path, plane: &Plane) -> Result<(), String> {
    let file = File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    encode_png(BufWriter::new(file), plane)
}

/// The shown screens in one image: top above bottom, each centred, on black.
pub fn stacked(top: Option<&Plane>, bottom: Option<&Plane>) -> Option<Plane> {
    let planes: Vec<&Plane> = [top, bottom].into_iter().flatten().collect();
    let width = planes.iter().map(|p| p.width).max()?;
    let height = planes.iter().map(|p| p.height).sum();
    let mut rgb = vec![0u8; width * height * 3];
    let mut y0 = 0;
    for p in planes {
        let x0 = (width - p.width) / 2;
        for y in 0..p.height {
            let d = ((y0 + y) * width + x0) * 3;
            rgb[d..d + p.width * 3].copy_from_slice(&p.rgb[y * p.width * 3..(y + 1) * p.width * 3]);
        }
        y0 += p.height;
    }
    Some(Plane { width, height, rgb })
}

/// A packed DIB (BITMAPINFOHEADER + bottom-up BGR rows padded to 4 bytes),
/// the clipboard's standard image format.
#[cfg_attr(not(windows), allow(dead_code))]
fn dib(plane: &Plane) -> Vec<u8> {
    let stride = (plane.width * 3 + 3) & !3;
    let image_size = stride * plane.height;
    let mut out = Vec::with_capacity(40 + image_size);
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(plane.width as i32).to_le_bytes());
    out.extend_from_slice(&(plane.height as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // planes
    out.extend_from_slice(&24u16.to_le_bytes()); // bits per pixel
    out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    out.extend_from_slice(&(image_size as u32).to_le_bytes());
    out.extend_from_slice(&[0; 16]); // resolution, palette
    for y in (0..plane.height).rev() {
        let row = &plane.rgb[y * plane.width * 3..(y + 1) * plane.width * 3];
        for px in row.chunks_exact(3) {
            out.extend_from_slice(&[px[2], px[1], px[0]]);
        }
        out.resize(out.len() + stride - plane.width * 3, 0);
    }
    out
}

/// Puts the image on the clipboard as a bitmap and as PNG (which keeps
/// exact colours in apps that read it, such as browsers and Discord).
#[cfg(windows)]
pub fn copy_to_clipboard(plane: &Plane) -> Result<(), String> {
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData};
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows::core::w;

    const CF_DIB: u32 = 8;

    fn set(format: u32, bytes: &[u8]) -> Result<(), String> {
        unsafe {
            let mem: HGLOBAL = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).map_err(|e| e.to_string())?;
            let ptr = GlobalLock(mem) as *mut u8;
            if ptr.is_null() {
                let _ = GlobalFree(Some(mem));
                return Err("Could not lock clipboard memory".into());
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
            let _ = GlobalUnlock(mem);
            // On success the clipboard owns the memory.
            if let Err(e) = SetClipboardData(format, Some(HANDLE(mem.0))) {
                let _ = GlobalFree(Some(mem));
                return Err(e.to_string());
            }
        }
        Ok(())
    }

    let mut png = Vec::new();
    encode_png(&mut png, plane)?;
    unsafe {
        OpenClipboard(None).map_err(|e| format!("Clipboard is busy: {e}"))?;
        let result = EmptyClipboard().map_err(|e| e.to_string()).and_then(|_| set(CF_DIB, &dib(plane))).and_then(|_| {
            let png_format = RegisterClipboardFormatW(w!("PNG"));
            if png_format != 0 { set(png_format, &png) } else { Ok(()) }
        });
        let _ = CloseClipboard();
        result
    }
}

/// Puts the image on the clipboard (as PNG, on X11 or Wayland). `clipboard`
/// is kept by the caller: on X11 this program has to keep answering paste
/// requests, which stops once the last clipboard handle is dropped.
#[cfg(target_os = "linux")]
pub fn copy_to_clipboard(clipboard: &mut Option<arboard::Clipboard>, plane: &Plane) -> Result<(), String> {
    if clipboard.is_none() {
        *clipboard = Some(arboard::Clipboard::new().map_err(|e| e.to_string())?);
    }
    let rgba: Vec<u8> = plane.rgb.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect();
    let image = arboard::ImageData { width: plane.width, height: plane.height, bytes: rgba.into() };
    let result = clipboard.as_mut().unwrap().set_image(image).map_err(|e| e.to_string());
    if result.is_err() {
        // Try a fresh connection next time (the display may have restarted).
        *clipboard = None;
    }
    result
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
    fn stacks_screens_centred() {
        let top = Plane { width: 4, height: 1, rgb: vec![9; 12] };
        let bottom = Plane { width: 2, height: 2, rgb: vec![5; 12] };
        let s = stacked(Some(&top), Some(&bottom)).unwrap();
        assert_eq!((s.width, s.height), (4, 3));
        assert_eq!(&s.rgb[12..15], &[0; 3]); // left of the narrower bottom screen
        assert_eq!(&s.rgb[15..18], &[5; 3]);
        assert!(stacked(None, None).is_none());
    }

    #[test]
    fn dib_rows_are_bottom_up_bgr_and_padded() {
        let plane = Plane { width: 1, height: 2, rgb: vec![1, 2, 3, 4, 5, 6] };
        let d = dib(&plane);
        assert_eq!(d.len(), 40 + 4 * 2);
        assert_eq!(&d[40..44], &[6, 5, 4, 0]);
        assert_eq!(&d[44..48], &[3, 2, 1, 0]);
    }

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
