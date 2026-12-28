//! Video thumbnails from the Windows shell, the same ones Explorer shows.

use std::path::Path;
use std::sync::Arc;

use gpui_kit::RenderImage;
use image::{Frame, RgbaImage, imageops};
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits,
    GetObjectW, HBITMAP, ReleaseDC,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize, IBindCtx};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_THUMBNAILONLY,
};
use windows::core::{HSTRING, Result};

/// Blocks while the shell decodes a frame. `None` when it has no thumbnail.
pub fn load(path: &Path, width: i32, height: i32) -> Option<Arc<RenderImage>> {
    let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let image = read(path, width, height)
        .ok()
        .flatten()
        .map(|image| fit(image, width as u32, height as u32));
    if initialized {
        unsafe { CoUninitialize() };
    }
    // GPUI wants BGRA in this buffer, which is what GDI gives.
    Some(Arc::new(RenderImage::new(vec![Frame::new(image?)])))
}

/// Cuts the image to the shape of the wanted size and makes it no larger. The
/// shell can return a full 4K frame, which would take 32 MB.
fn fit(image: RgbaImage, width: u32, height: u32) -> RgbaImage {
    let (from_width, from_height) = image.dimensions();
    if from_width <= width && from_height <= height {
        return image;
    }
    let (cut_width, cut_height) = if from_width * height > from_height * width {
        ((from_height * width / height).max(1), from_height)
    } else {
        (from_width, (from_width * height / width).max(1))
    };
    let (x, y) = ((from_width - cut_width) / 2, (from_height - cut_height) / 2);
    let cut = imageops::crop_imm(&image, x, y, cut_width, cut_height);
    if cut_width <= width {
        return cut.to_image();
    }
    imageops::thumbnail(&*cut, width, height)
}

struct Bitmap(HBITMAP);

impl Drop for Bitmap {
    fn drop(&mut self) {
        let _ = unsafe { DeleteObject(self.0.into()) };
    }
}

fn read(path: &Path, width: i32, height: i32) -> Result<Option<RgbaImage>> {
    unsafe {
        let item: IShellItemImageFactory =
            SHCreateItemFromParsingName(&HSTRING::from(path), None::<&IBindCtx>)?;
        let size = SIZE {
            cx: width,
            cy: height,
        };
        let bitmap = Bitmap(item.GetImage(size, SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK)?);
        let mut info = BITMAP::default();
        GetObjectW(
            bitmap.0.into(),
            size_of::<BITMAP>() as i32,
            Some((&raw mut info).cast()),
        );
        let (width, height) = (info.bmWidth, info.bmHeight.abs());
        if width <= 0 || height <= 0 {
            return Ok(None);
        }
        let mut header = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // Negative: rows from top to bottom.
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; width as usize * height as usize * 4];
        let screen = GetDC(None);
        let rows = GetDIBits(
            screen,
            bitmap.0,
            0,
            height as u32,
            Some(pixels.as_mut_ptr().cast()),
            &mut header,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, screen);
        if rows != height {
            return Ok(None);
        }
        // Video frames are opaque, but the shell can leave alpha at 0.
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
        Ok(RgbaImage::from_raw(width as u32, height as u32, pixels))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(width: u32, height: u32) -> (u32, u32) {
        fit(RgbaImage::new(width, height), 256, 144).dimensions()
    }

    #[test]
    fn large_frames_shrink_and_small_ones_stay() {
        assert_eq!(size(3840, 2160), (256, 144));
        assert_eq!(size(3440, 1440), (256, 144));
        assert_eq!(size(1080, 1920), (256, 144));
        assert_eq!(size(200, 100), (200, 100));
        assert_eq!(size(256, 144), (256, 144));
        // Tall and narrow: cut, but not enlarged.
        assert_eq!(size(144, 256), (144, 81));
    }

    #[test]
    fn the_middle_of_the_frame_stays() {
        let wide = RgbaImage::from_fn(1000, 144, |x, _| {
            image::Rgba([if (400..600).contains(&x) { 255 } else { 0 }, 0, 0, 255])
        });
        assert_eq!(fit(wide, 256, 144).get_pixel(128, 72).0, [255, 0, 0, 255]);
    }
}
