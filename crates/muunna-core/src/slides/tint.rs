//! Pictures as the slides show them: changed colours, and their own density.

use super::theme::Ink;
use crate::doc::Picture;
use image::{DynamicImage, ImageFormat, Rgba};
use std::io::Cursor;

/// How the colours of a picture change, one after the other.
#[derive(Clone, Debug, PartialEq)]
pub enum Tint {
    /// From the first colour in the dark to the second in the light.
    Two(Ink, Ink),
    Gray,
    /// Added light and contrast, from -1 to 1.
    Light(f32, f32),
}

impl Tint {
    fn pixel(&self, p: &mut Rgba<u8>) {
        let c = [p[0], p[1], p[2]].map(|c| c as f32 / 255.0);
        let l = c[0] * 0.2126 + c[1] * 0.7152 + c[2] * 0.0722;
        let c = match self {
            Tint::Two((a, x), (b, y)) => {
                p[3] = (p[3] as f32 * (x + (y - x) * l) + 0.5) as u8;
                [0, 1, 2].map(|i| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * l) / 255.0)
            }
            Tint::Gray => [l; 3],
            Tint::Light(bright, contrast) => {
                let k = if *contrast >= 0.0 { 1.0 / (1.0 - contrast).max(0.01) } else { 1.0 + contrast };
                c.map(|c| (c - 0.5) * k + 0.5 + bright)
            }
        };
        for i in 0..3 {
            p[i] = (c[i].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        }
    }
}

/// The same picture in other colours; the picture itself when it cannot be read.
pub fn apply(p: Picture, tints: &[Tint]) -> Picture {
    if tints.is_empty() {
        return p;
    }
    let Ok(img) = image::load_from_memory(&p.data) else { return p };
    let mut img = img.into_rgba8();
    img.pixels_mut().for_each(|p| tints.iter().for_each(|t| t.pixel(p)));
    let photo = p.ext == "jpg" && img.pixels().all(|p| p[3] == 255);
    let mut out = Cursor::new(Vec::new());
    let done = if photo {
        DynamicImage::ImageRgba8(img).to_rgb8().write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 92))
    } else {
        img.write_to(&mut out, ImageFormat::Png)
    };
    if done.is_err() {
        return p;
    }
    Picture { data: std::sync::Arc::new(out.into_inner()), ext: if photo { "jpg" } else { "png" }, ..p }
}

/// Dots per inch written in a PNG or a JPEG.
pub fn density(data: &[u8]) -> Option<f32> {
    let big = |i: usize| Some(u32::from_be_bytes(data.get(i..i + 4)?.try_into().ok()?));
    let found = if data.starts_with(b"\x89PNG") {
        // The chunk stands before the picture, near the start.
        let at = data.get(..data.len().min(4096))?.windows(4).position(|w| w == b"pHYs")?;
        (*data.get(at + 12)? == 1).then_some(big(at + 4)? as f32 * 0.0254)?
    } else if data.starts_with(b"\xff\xd8\xff\xe0") && data.get(6..10)? == b"JFIF" {
        let x = u16::from_be_bytes([*data.get(14)?, *data.get(15)?]) as f32;
        match data.get(13)? {
            1 => x,
            2 => x * 2.54,
            _ => return None,
        }
    } else {
        return None;
    };
    (10.0..5000.0).contains(&found).then_some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_colours_replace_the_grays() {
        let img = image::RgbImage::from_fn(2, 1, |x, _| image::Rgb([x as u8 * 255; 3]));
        let mut png = Cursor::new(Vec::new());
        img.write_to(&mut png, ImageFormat::Png).unwrap();
        let p = Picture::load(png.into_inner()).unwrap();
        let out = apply(p, &[Tint::Two(([10, 20, 30], 1.0), ([200, 100, 50], 1.0))]);
        let out = image::load_from_memory(&out.data).unwrap().to_rgb8();
        assert_eq!((out.get_pixel(0, 0).0, out.get_pixel(1, 0).0), ([10, 20, 30], [200, 100, 50]));
    }

    #[test]
    fn density_of_a_jpeg() {
        let mut head = b"\xff\xd8\xff\xe0\x00\x10JFIF\x00\x01\x01\x01\x01\x2c\x01\x2c\x00\x00".to_vec();
        assert_eq!(density(&head), Some(300.0));
        head[13] = 0;
        assert_eq!(density(&head), None);
        assert_eq!(density(b"\x89PNG"), None);
    }
}
