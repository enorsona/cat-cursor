//! Windows fallback for drivers without a transparent swap chain.
use std::ptr::{null, null_mut};

use cat_core::{tr, tr_format};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::{
    Foundation::{HWND, POINT},
    Graphics::Gdi::{
        AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
        CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HBITMAP, HDC,
        SelectObject,
    },
    UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow},
};
use winit::window::Window;

pub(super) struct LayeredWindow {
    hwnd: HWND,
    size: (u32, u32),
    dc: HDC,
    bitmap: HBITMAP,
    bits: *mut u8,
    len: usize,
}

fn win_error(call: &str) -> String {
    let error = std::io::Error::last_os_error();
    tr_format!(
        "透明窗口调用 {call} 失败：{error}",
        "透明ウィンドウの {call} に失敗しました：{error}",
        "Transparent window operation {call} failed: {error}"
    )
}

fn dib_layout(width: u32, height: u32) -> Option<(i32, i32, usize)> {
    // At 32 bpp, rows already satisfy GDI's DWORD alignment. Keep the
    // allocation representable both as a Win32 DWORD and a Rust slice.
    let bytes = width.checked_mul(height)?.checked_mul(4)?;
    if bytes == 0 || bytes as usize > isize::MAX as usize {
        return None;
    }
    Some((width as i32, -(height as i32), bytes as usize))
}

impl LayeredWindow {
    pub(super) fn new(window: &Window, width: u32, height: u32) -> Result<Self, String> {
        let Some(RawWindowHandle::Win32(handle)) = window.window_handle().ok().map(|h| h.as_raw())
        else {
            return Err(tr!(
                "无法获取透明窗口的 Win32 句柄",
                "透明ウィンドウの Win32 ハンドルを取得できません",
                "Could not obtain the Win32 overlay window handle",
            )
            .to_owned());
        };
        Self::allocate(handle.hwnd.get() as HWND, width, height)
    }

    fn allocate(hwnd: HWND, width: u32, height: u32) -> Result<Self, String> {
        let (bi_width, bi_height, len) = dib_layout(width, height).ok_or_else(|| {
            tr_format!(
                "透明位图尺寸无效（{width}×{height}）",
                "透明ビットマップのサイズが無効です（{width}×{height}）",
                "Invalid transparent bitmap size ({width}×{height})"
            )
        })?;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: bi_width,
                biHeight: bi_height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };

        // This private memory DC is only used on the event loop thread.
        let dc = unsafe { CreateCompatibleDC(null_mut()) };
        if dc.is_null() {
            return Err(win_error("CreateCompatibleDC"));
        }
        let mut bits = null_mut();
        let bitmap =
            unsafe { CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0) };
        let layer = Self {
            hwnd,
            size: (width, height),
            dc,
            bitmap,
            bits: bits.cast(),
            len,
        };
        if bitmap.is_null() || bits.is_null() {
            return Err(win_error("CreateDIBSection"));
        }
        if unsafe { SelectObject(dc, bitmap) }.is_null() {
            return Err(win_error("SelectObject"));
        }
        // Initialize all pixels, including alpha, before exposing the slice.
        unsafe { layer.bits.write_bytes(0, len) };
        Ok(layer)
    }

    pub(super) fn resize(&mut self, width: u32, height: u32) -> Result<(), String> {
        if self.size != (width, height) {
            *self = Self::allocate(self.hwnd, width, height)?;
        }
        Ok(())
    }

    /// Top-down premultiplied BGRA. The DIB stays selected until drop.
    pub(super) fn pixels(&mut self) -> &mut [u8] {
        // Exclusive access prevents presentation, resize and drop during drawing.
        unsafe { std::slice::from_raw_parts_mut(self.bits, self.len) }
    }

    pub(super) fn present(&self) -> Result<(), String> {
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        // Keep the HWND's live position and size. Never drive a second
        // resize from a paint while a DPI change is being delivered.
        let ok = unsafe {
            UpdateLayeredWindow(
                self.hwnd,
                null_mut(),
                null(),
                null(),
                self.dc,
                &POINT::default(),
                0,
                &blend,
                ULW_ALPHA,
            )
        };
        if ok == 0 {
            return Err(win_error("UpdateLayeredWindow"));
        }
        Ok(())
    }
}

impl Drop for LayeredWindow {
    fn drop(&mut self) {
        // Deleting our private DC deselects the DIB, including on error paths.
        unsafe {
            DeleteDC(self.dc);
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gdi_reads_the_top_row_and_resize_starts_transparent() {
        use windows_sys::Win32::Graphics::Gdi::GetPixel;

        // No window is needed to exercise the in-memory DC.
        let mut layer = LayeredWindow::allocate(null_mut(), 3, 2).unwrap();
        layer.pixels()[..4].copy_from_slice(&[0, 0, 255, 255]);
        assert_eq!(unsafe { GetPixel(layer.dc, 0, 0) }, 0x0000ff);
        assert_eq!(unsafe { GetPixel(layer.dc, 0, 1) }, 0);
        assert!(layer.resize(u32::MAX, 1).is_err());
        assert_eq!(&layer.pixels()[..4], &[0, 0, 255, 255]);
        layer.resize(2, 1).unwrap();
        assert_eq!(layer.pixels(), &[0; 8]);
    }

    #[test]
    fn dib_is_top_down_with_four_bytes_per_pixel_and_checked_dimensions() {
        assert_eq!(dib_layout(3, 2), Some((3, -2, 24)));
        assert_eq!(dib_layout(2560, 1600), Some((2560, -1600, 16_384_000)));
        for (w, h) in [(0, 2), (1, 0), (u32::MAX, 1), (65536, 65536)] {
            assert!(dib_layout(w, h).is_none());
        }
    }
}
