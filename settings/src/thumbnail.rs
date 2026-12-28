//! Video thumbnails from the Windows shell, the same ones Explorer shows.

use std::path::Path;

use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits,
    GetObjectW, HBITMAP, ReleaseDC,
};
use windows::Win32::System::Com::IBindCtx;
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_THUMBNAILONLY,
};
use windows::core::{HSTRING, Result};

/// Rows from top to bottom, four bytes per pixel: blue, green, red, unused.
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// Blocks while the shell decodes a frame. `None` when it has no thumbnail.
/// The thread needs COM.
pub fn load(path: &Path, width: u32, height: u32) -> Option<Image> {
    let image = read(path, width as i32, height as i32).ok()??;
    Some(fit(image, width, height))
}

/// Cuts the image to the shape of the wanted size and makes it no larger. The
/// shell can return a full 4K frame, which would take 32 MB.
fn fit(image: Image, width: u32, height: u32) -> Image {
    if image.width <= width && image.height <= height {
        return image;
    }
    let (cut_width, cut_height) = if image.width * height > image.height * width {
        ((image.height * width / height).max(1), image.height)
    } else {
        (image.width, (image.width * height / width).max(1))
    };
    let left = (image.width - cut_width) / 2;
    let top = (image.height - cut_height) / 2;
    let (to_width, to_height) = (cut_width.min(width), cut_height.min(height));
    let mut pixels = Vec::with_capacity((to_width * to_height * 4) as usize);
    for y in 0..to_height {
        let rows = top + y * cut_height / to_height..top + (y + 1) * cut_height / to_height;
        for x in 0..to_width {
            // The average of all pixels that this one stands for.
            let columns = left + x * cut_width / to_width..left + (x + 1) * cut_width / to_width;
            let mut sum = [0u32; 4];
            for row in rows.clone() {
                let start = ((row * image.width + columns.start) * 4) as usize;
                let end = ((row * image.width + columns.end) * 4) as usize;
                for pixel in image.pixels[start..end].as_chunks::<4>().0 {
                    for (sum, value) in sum.iter_mut().zip(pixel) {
                        *sum += u32::from(*value);
                    }
                }
            }
            let count = (rows.len() * columns.len()) as u32;
            pixels.extend(sum.map(|sum| ((sum + count / 2) / count) as u8));
        }
    }
    Image {
        width: to_width,
        height: to_height,
        pixels,
    }
}

struct Bitmap(HBITMAP);

impl Drop for Bitmap {
    fn drop(&mut self) {
        let _ = unsafe { DeleteObject(self.0.into()) };
    }
}

fn read(path: &Path, width: i32, height: i32) -> Result<Option<Image>> {
    unsafe {
        let item: IShellItemImageFactory =
            SHCreateItemFromParsingName(&HSTRING::from(path), None::<&IBindCtx>)?;
        let size = SIZE {
            cx: width,
            cy: height,
        };
        let bitmap = Bitmap(item.GetImage(size, SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK)?);
        let mut info = BITMAP::default();
        let read = GetObjectW(
            bitmap.0.into(),
            size_of::<BITMAP>() as i32,
            Some((&raw mut info).cast()),
        );
        let (width, height) = (info.bmWidth, info.bmHeight.saturating_abs());
        if read == 0 || width <= 0 || height <= 0 {
            return Ok(None);
        }
        // Bound the temporary buffer even when a shell extension returns a large frame.
        let pixels = i64::from(width) * i64::from(height);
        if pixels > 7680 * 4320 || width > 8192 || height > 8192 {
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
        let mut pixels = vec![0u8; pixels as usize * 4];
        let screen = GetDC(None);
        if screen.is_invalid() {
            return Ok(None);
        }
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
        Ok((rows == height).then_some(Image {
            width: width as u32,
            height: height as u32,
            pixels,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(width: u32, height: u32, blue: impl Fn(u32) -> u8) -> Image {
        let pixels = (0..width * height).flat_map(|at| [blue(at % width), 0, 0, 255]);
        Image {
            width,
            height,
            pixels: pixels.collect(),
        }
    }

    fn size(width: u32, height: u32) -> (u32, u32) {
        let image = fit(image(width, height, |_| 0), 256, 144);
        assert_eq!(image.pixels.len() as u32, image.width * image.height * 4);
        (image.width, image.height)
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
        let wide = image(1000, 144, |x| if (400..600).contains(&x) { 255 } else { 0 });
        let small = fit(wide, 256, 144);
        let at = ((72 * 256 + 128) * 4) as usize;
        assert_eq!(small.pixels[at..at + 4], [255, 0, 0, 255]);
    }

    #[test]
    fn shrinking_takes_the_average() {
        let lines = image(512, 288, |x| if x % 2 == 0 { 0 } else { 200 });
        assert_eq!(fit(lines, 256, 144).pixels[..4], [100, 0, 0, 255]);
    }
}
