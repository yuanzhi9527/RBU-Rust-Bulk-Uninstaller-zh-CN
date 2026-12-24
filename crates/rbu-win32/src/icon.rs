//! Safe extraction of shell icons into RGBA8 pixels.

use std::ffi::c_void;
use std::path::{Path, PathBuf};

use rbu_core::util::expand_env_vars;
use windows::core::PCWSTR;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
};
use windows::Win32::UI::Shell::ExtractIconExW;
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, GetIconInfo, LoadImageW, HICON, ICONINFO, IMAGE_ICON, LR_LOADFROMFILE,
};

use crate::error::Win32Error;

/// Decoded icon pixels. Rows are top-down and channels are unmultiplied RGBA.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IconImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Extracts the icon referenced by a registry `DisplayIcon` value.
#[derive(Debug, Default, Clone, Copy)]
pub struct Win32IconExtractor;

impl Win32IconExtractor {
    pub fn new() -> Self {
        Self
    }

    pub fn extract_display_icon(&self, spec: &str) -> Result<IconImage, Win32Error> {
        let parsed = parse_icon_spec(spec)
            .ok_or_else(|| Win32Error::Message(format!("invalid icon spec: {spec}")))?;
        let icon = if is_ico(&parsed.path) {
            load_ico(&parsed.path)?
        } else {
            extract_icon(&parsed.path, parsed.index)?
        };
        image_from_icon(&icon)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct IconSpec {
    path: PathBuf,
    index: i32,
}

fn parse_icon_spec(raw: &str) -> Option<IconSpec> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let (path_text, index) = match trimmed.rsplit_once(',') {
        Some((path, suffix)) if suffix.trim().parse::<i32>().is_ok() => {
            (path, suffix.trim().parse::<i32>().ok()?)
        }
        _ => (trimmed, 0),
    };
    let path_text = path_text.trim().trim_matches('"').trim();
    if path_text.is_empty() {
        return None;
    }

    Some(IconSpec {
        path: PathBuf::from(expand_env_vars(path_text)),
        index,
    })
}

fn is_ico(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("ico"))
}

fn load_ico(path: &Path) -> Result<OwnedIcon, Win32Error> {
    let wide = wide(path);
    // SAFETY: `wide` is null-terminated and points into a live Vec for the
    // duration of the call. The returned handle is owned by `OwnedIcon`.
    let handle = unsafe {
        LoadImageW(
            None,
            PCWSTR(wide.as_ptr()),
            IMAGE_ICON,
            32,
            32,
            LR_LOADFROMFILE,
        )
    }
    .map_err(Win32Error::from)?;
    let icon = HICON(handle.0);
    if icon.is_invalid() {
        return Err(Win32Error::Message(format!(
            "LoadImageW returned no icon for {}",
            path.display()
        )));
    }
    Ok(OwnedIcon(icon))
}

fn extract_icon(path: &Path, index: i32) -> Result<OwnedIcon, Win32Error> {
    let wide = wide(path);
    let mut large = HICON::default();
    let mut small = HICON::default();
    // SAFETY: `wide` is null-terminated, and both out-pointers refer to local
    // HICON values that stay alive for the call. Negative indices are passed
    // through as resource identifiers, which ExtractIconExW supports.
    let count = unsafe {
        ExtractIconExW(
            PCWSTR(wide.as_ptr()),
            index,
            Some(&mut large),
            Some(&mut small),
            1,
        )
    };
    if !small.is_invalid() {
        // SAFETY: `small` is an icon handle produced by ExtractIconExW and is
        // not used after this point.
        let _ = unsafe { DestroyIcon(small) };
    }
    if count == 0 || large.is_invalid() {
        return Err(Win32Error::Message(format!(
            "no icon at {} index {index}",
            path.display()
        )));
    }
    Ok(OwnedIcon(large))
}

fn image_from_icon(icon: &OwnedIcon) -> Result<IconImage, Win32Error> {
    let mut info = ICONINFO::default();
    // SAFETY: `icon` is a live HICON and `info` is a valid out pointer.
    unsafe { GetIconInfo(icon.0, &mut info) }?;
    let color = OwnedBitmap(info.hbmColor);
    let mask = OwnedBitmap(info.hbmMask);
    if info.hbmColor.is_invalid() {
        return Err(Win32Error::Message(
            "monochrome icons are not supported".into(),
        ));
    }

    let mut bitmap = BITMAP::default();
    // SAFETY: `bitmap` is a valid out pointer and the color bitmap is live.
    let copied = unsafe {
        GetObjectW(
            HGDIOBJ(color.0 .0),
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut bitmap as *mut _ as *mut c_void),
        )
    };
    if copied == 0 || bitmap.bmWidth <= 0 || bitmap.bmHeight <= 0 {
        return Err(Win32Error::last());
    }
    let width = u32::try_from(bitmap.bmWidth)
        .map_err(|_| Win32Error::Message("icon width is invalid".into()))?;
    let height = u32::try_from(bitmap.bmHeight)
        .map_err(|_| Win32Error::Message("icon height is invalid".into()))?;
    if width == 0 || height == 0 || width > 512 || height > 512 {
        return Err(Win32Error::Message(format!(
            "icon dimensions are unsupported: {width}x{height}"
        )));
    }

    // SAFETY: CreateCompatibleDC with no source returns a private memory DC.
    let dc = unsafe { CreateCompatibleDC(None) };
    if dc.is_invalid() {
        return Err(Win32Error::last());
    }
    let dc = OwnedDc(dc);

    let color_pixels = read_pixels(dc.0, color.0, width, height)?;
    let mask_pixels = if mask.0.is_invalid() {
        None
    } else {
        read_pixels(dc.0, mask.0, width, height).ok()
    };

    Ok(IconImage {
        width,
        height,
        rgba: rgba_from_bgra(width, height, color_pixels, mask_pixels.as_deref()),
    })
}

fn read_pixels(dc: HDC, bitmap: HBITMAP, width: u32, height: u32) -> Result<Vec<u8>, Win32Error> {
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: i32::try_from(width)
                .map_err(|_| Win32Error::Message("icon width is invalid".into()))?,
            biHeight: -i32::try_from(height)
                .map_err(|_| Win32Error::Message("icon height is invalid".into()))?,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut pixels = vec![0u8; width as usize * height as usize * 4];
    // SAFETY: the DIB header describes `pixels` exactly, the bitmap is live,
    // and `dc` is a compatible device context.
    let lines = unsafe {
        GetDIBits(
            dc,
            bitmap,
            0,
            height,
            Some(pixels.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        )
    };
    if lines == 0 {
        return Err(Win32Error::last());
    }
    Ok(pixels)
}

fn rgba_from_bgra(width: u32, height: u32, mut color: Vec<u8>, mask: Option<&[u8]>) -> Vec<u8> {
    let pixel_count = width as usize * height as usize;
    color.truncate(pixel_count * 4);
    let has_alpha = color
        .as_chunks::<4>()
        .0
        .iter()
        .any(|&[_, _, _, alpha]| alpha != 0);

    for (index, pixel) in color
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .enumerate()
        .take(pixel_count)
    {
        let blue = pixel[0];
        let green = pixel[1];
        let red = pixel[2];
        let alpha = if has_alpha {
            pixel[3]
        } else {
            mask.and_then(|pixels| pixels.get(index * 4))
                .map_or(255, |value| if *value == 0 { 255 } else { 0 })
        };
        if alpha != 0 {
            pixel[0] = red;
            pixel[1] = green;
            pixel[2] = blue;
            pixel[3] = alpha;
        } else {
            pixel.fill(0);
        }
    }
    color
}

fn wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

struct OwnedIcon(HICON);

impl Drop for OwnedIcon {
    fn drop(&mut self) {
        // SAFETY: this handle was created by ExtractIconExW or LoadImageW and
        // is destroyed exactly once here.
        let _ = unsafe { DestroyIcon(self.0) };
    }
}

struct OwnedBitmap(HBITMAP);

impl Drop for OwnedBitmap {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: this bitmap came from GetIconInfo and is owned here.
            let _ = unsafe { DeleteObject(HGDIOBJ(self.0 .0)) };
        }
    }
}

struct OwnedDc(HDC);

impl Drop for OwnedDc {
    fn drop(&mut self) {
        // SAFETY: this DC was created by CreateCompatibleDC in this module.
        let _ = unsafe { DeleteDC(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_icon_spec, rgba_from_bgra};
    use std::path::PathBuf;

    #[test]
    fn parses_signed_indices_and_quotes() {
        let spec = parse_icon_spec(r#"  "C:\Program Files\App\app.exe",-101  "#).unwrap();
        assert_eq!(spec.path, PathBuf::from(r"C:\Program Files\App\app.exe"));
        assert_eq!(spec.index, -101);
    }

    #[test]
    fn keeps_commas_inside_paths() {
        let spec = parse_icon_spec(r"C:\odd,dir\app.exe,7").unwrap();
        assert_eq!(spec.path, PathBuf::from(r"C:\odd,dir\app.exe"));
        assert_eq!(spec.index, 7);
    }

    #[test]
    fn converts_bgra_and_mask_alpha() {
        let color = [10, 20, 30, 0, 40, 50, 60, 0];
        let mask = [0u8, 0, 0, 0, 255, 0, 0, 0];
        let rgba = rgba_from_bgra(2, 1, color.to_vec(), Some(&mask));
        assert_eq!(&rgba[0..4], &[30, 20, 10, 255]);
        assert_eq!(&rgba[4..8], &[0, 0, 0, 0]);
    }

    #[test]
    fn keeps_real_alpha() {
        let color = [1, 2, 3, 128];
        let rgba = rgba_from_bgra(1, 1, color.to_vec(), None);
        assert_eq!(rgba, vec![3, 2, 1, 128]);
    }
}
