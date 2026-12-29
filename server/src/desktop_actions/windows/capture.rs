use super::{dimensions, Selected, CHANGED};
use ::windows::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, SelectObject,
        BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
    },
    Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS},
    UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId, PW_RENDERFULLCONTENT,
    },
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::{
    ffi::c_void,
    mem::size_of,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

const UNAVAILABLE: &str = "此窗口不支持单独截图，或正在保护显示内容。请直接查看窗口。";
const BUSY: &str = "窗口暂时没有响应，请稍后再试。";

struct MemoryDC(HDC);
impl Drop for MemoryDC {
    fn drop(&mut self) {
        // SAFETY: this is the memory DC allocated in print_window.
        unsafe {
            let _ = DeleteDC(self.0);
        }
    }
}

struct Bitmap(HBITMAP);
impl Drop for Bitmap {
    fn drop(&mut self) {
        // SAFETY: the original GDI object has been restored before deletion.
        unsafe {
            let _ = DeleteObject(HGDIOBJ(self.0 .0));
        }
    }
}

fn print_window(hwnd: HWND, pid: u32, width: u32, height: u32) -> Result<Vec<u8>, &'static str> {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32), // top-down, same origin as click coordinates
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: dimensions have already been checked. The DIB lives until after
    // GdiFlush and pixel copying. No desktop DC or screen-copy fallback.
    unsafe {
        let dc = MemoryDC(CreateCompatibleDC(None));
        if dc.0.is_invalid() {
            return Err(UNAVAILABLE);
        }
        let mut pixels = std::ptr::null_mut();
        let bitmap = Bitmap(
            CreateDIBSection(Some(dc.0), &info, DIB_RGB_COLORS, &mut pixels, None, 0)
                .map_err(|_| UNAVAILABLE)?,
        );
        if pixels.is_null() {
            return Err(UNAVAILABLE);
        }
        let size = width as usize * height as usize * 4;
        std::ptr::write_bytes(pixels.cast::<u8>(), 0, size);
        let mut current_pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut current_pid));
        if current_pid != pid || GetForegroundWindow() != hwnd {
            return Err(CHANGED);
        }
        let saved = SelectObject(dc.0, HGDIOBJ(bitmap.0 .0));
        if saved.is_invalid() {
            return Err(UNAVAILABLE);
        }
        let ok = PrintWindow(hwnd, dc.0, PRINT_WINDOW_FLAGS(PW_RENDERFULLCONTENT)).as_bool();
        let flushed = GdiFlush().as_bool();
        SelectObject(dc.0, saved);
        if !ok || !flushed {
            return Err(UNAVAILABLE);
        }
        let bytes = std::slice::from_raw_parts(pixels.cast::<u8>(), size);
        Ok(bytes.to_owned())
    }
}

fn encode(data: &[u8], width: u32, height: u32) -> Result<Value, &'static str> {
    if data.len() != width as usize * height as usize * 4
        || data.is_empty()
        || data.as_chunks::<4>().0.iter().all(|p| p[..3] == data[..3])
    {
        return Err(UNAVAILABLE);
    }
    let mut rgb = Vec::with_capacity(data.len() / 4 * 3);
    for pixel in data.as_chunks::<4>().0 {
        rgb.extend_from_slice(&[pixel[2], pixel[1], pixel[0]]);
    }
    let mut png = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png, width, height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().map_err(|_| UNAVAILABLE)?;
        writer.write_image_data(&rgb).map_err(|_| UNAVAILABLE)?;
        writer.finish().map_err(|_| UNAVAILABLE)?;
    }
    if png.len() > 12 * 1024 * 1024 {
        return Err("截图过大，请缩小目标窗口并重新选择。");
    }
    Ok(
        json!({"width":width, "height":height, "image":format!("data:image/png;base64,{}",STANDARD.encode(png))}),
    )
}

fn mask(bytes: &mut [u8], window: RECT, area: RECT) -> Result<(), &'static str> {
    let (width, height) = dimensions(window).ok_or(CHANGED)?;
    if dimensions(area).is_none()
        || area.left < window.left
        || area.top < window.top
        || area.right > window.right
        || area.bottom > window.bottom
        || bytes.len() != (width * height * 4) as usize
    {
        return Err(CHANGED);
    }
    let start = (area.left - window.left) as usize * 4;
    let end = (area.right - window.left) as usize * 4;
    for (y, row) in bytes.chunks_exact_mut(width as usize * 4).enumerate() {
        if (area.top..area.bottom).contains(&(window.top + y as i32)) {
            row[..start].fill(0);
            row[end..].fill(0);
        } else {
            row.fill(0);
        }
    }
    Ok(())
}

pub(super) fn window(selected: &Selected, visible: Option<RECT>) -> Result<Value, String> {
    // PrintWindow can block if the target hangs. Keep at most one such worker
    // and discard any late result. No delayed input is ever sent by it.
    static PRINTING: AtomicBool = AtomicBool::new(false);
    if PRINTING.swap(true, Ordering::AcqRel) {
        return Err(BUSY.into());
    }
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            PRINTING.store(false, Ordering::Release);
        }
    }
    let guard = Guard;
    let (width, height) = dimensions(selected.rect).ok_or(CHANGED)?;
    let raw = selected.hwnd.0 as isize;
    let pid = selected.pid;
    let (send, recv) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .spawn(move || {
            let _guard = guard;
            let result = print_window(HWND(raw as *mut c_void), pid, width, height);
            let _ = send.send(result);
        })
        .map_err(|_| BUSY)?;
    let mut bytes = recv
        .recv_timeout(Duration::from_secs(4))
        .map_err(|_| BUSY)??;
    if let Some(area) = visible {
        mask(&mut bytes, selected.rect, area)?;
    }
    Ok(encode(&bytes, width, height)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_browser_controls_without_shifting_coordinates() {
        let window = RECT {
            left: -64,
            top: 20,
            right: 0,
            bottom: 100,
        };
        let area = RECT {
            left: -60,
            top: 60,
            right: -10,
            bottom: 96,
        };
        let mut pixels = vec![123; 64 * 80 * 4];
        mask(&mut pixels, window, area).unwrap();
        for (index, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
            let visible = (4..54).contains(&(index % 64)) && (40..76).contains(&(index / 64));
            assert_eq!(*pixel, if visible { [123; 4] } else { [0; 4] });
        }
        assert!(mask(&mut pixels, window, RECT { left: -70, ..area }).is_err());
    }

    #[test]
    fn encodes_only_nonblank_rgb_pixels_at_original_size() {
        assert!(encode(&[0; 8], 2, 1).is_err());
        assert!(encode(&[0; 3], 1, 1).is_err());
        let data = encode(&[1, 2, 3, 0, 4, 5, 6, 255], 2, 1).unwrap();
        assert_eq!(data["width"], 2);
        assert_eq!(data["height"], 1);
        let raw = data["image"]
            .as_str()
            .unwrap()
            .strip_prefix("data:image/png;base64,")
            .unwrap();
        let png = STANDARD.decode(raw).unwrap();
        let mut reader = png::Decoder::new(png.as_slice()).read_info().unwrap();
        let mut bytes = vec![0; reader.output_buffer_size()];
        reader.next_frame(&mut bytes).unwrap();
        assert_eq!(bytes, [3, 2, 1, 6, 5, 4]);
    }
}
