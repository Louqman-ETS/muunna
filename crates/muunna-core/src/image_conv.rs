//! Pictures.

use crate::{Error, Format, Result, invalid};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use std::io::Cursor;
use std::path::Path;

fn native(f: Format) -> Option<ImageFormat> {
    Some(match f {
        Format::Png => ImageFormat::Png,
        Format::Jpeg => ImageFormat::Jpeg,
        Format::Webp => ImageFormat::WebP,
        Format::Avif => ImageFormat::Avif,
        Format::Gif => ImageFormat::Gif,
        Format::Tiff => ImageFormat::Tiff,
        Format::Bmp => ImageFormat::Bmp,
        Format::Ico => ImageFormat::Ico,
        Format::Tga => ImageFormat::Tga,
        Format::Qoi => ImageFormat::Qoi,
        Format::Ppm => ImageFormat::Pnm,
        _ => return None,
    })
}

/// Decodes a picture and applies its EXIF rotation, so that photos never come out sideways.
pub fn load(path: &Path, from: Format) -> Result<DynamicImage> {
    match from {
        Format::Svg => return render_svg(&std::fs::read(path)?, 1.0),
        // These need a patented or C decoder: the one of the system is used instead.
        Format::Heic | Format::Avif => return crate::external::system_image(path),
        _ => {}
    }
    let mut reader = ImageReader::open(path)?;
    reader.set_format(native(from).ok_or(Error::UnknownFormat)?);
    let mut limits = Limits::default();
    limits.max_alloc = Some(4 << 30);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(invalid)?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder).map_err(invalid)?;
    img.apply_orientation(orientation);
    Ok(img)
}

pub fn render_svg(data: &[u8], scale: f32) -> Result<DynamicImage> {
    use resvg::{tiny_skia, usvg};
    // Pictures referenced by path or address are ignored: an SVG may come from anywhere.
    let resolvers = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver { resolve_string: Box::new(|_, _, _| None), ..Default::default() },
        font: &SystemFonts,
    };
    let tree = usvg::Tree::from_data(data, &usvg::Options::default(), &resolvers).map_err(invalid)?;
    let size = tree.size();
    // Icons are drawn at a useful size; huge drawings are kept within memory.
    let longest = size.width().max(size.height());
    let scale = (scale * (1024.0 / longest).max(1.0)).min(12000.0 / longest);
    let (w, h) = ((size.width() * scale).ceil() as u32, (size.height() * scale).ceil() as u32);
    let mut pix = tiny_skia::Pixmap::new(w.max(1), h.max(1)).ok_or_else(|| invalid("SVG size"))?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pix.as_mut());
    let rgba = pix.take_demultiplied();
    Ok(image::RgbaImage::from_raw(w.max(1), h.max(1), rgba).ok_or_else(|| invalid("SVG size"))?.into())
}

/// Puts transparent pictures on white for the formats without transparency.
pub fn flatten(img: &DynamicImage) -> image::RgbImage {
    if !img.color().has_alpha() {
        return img.to_rgb8();
    }
    let rgba = img.to_rgba8();
    let mut out = image::RgbImage::new(rgba.width(), rgba.height());
    for (o, p) in out.pixels_mut().zip(rgba.pixels()) {
        let a = p.0[3] as u32;
        for i in 0..3 {
            o.0[i] = ((p.0[i] as u32 * a + 255 * (255 - a) + 127) / 255) as u8;
        }
    }
    out
}

pub fn jpeg(img: &DynamicImage, quality: u8) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut enc = jpeg_encoder::Encoder::new(&mut out, quality);
    // Full colour resolution keeps text and sharp edges clean at high quality.
    enc.set_sampling_factor(if quality >= 90 {
        jpeg_encoder::SamplingFactor::F_1_1
    } else {
        jpeg_encoder::SamplingFactor::F_2_2
    });
    let size = |v: u32| u16::try_from(v).map_err(|_| Error::Other("JPEG is limited to 65535 pixels a side".into()));
    match img {
        DynamicImage::ImageLuma8(g) => {
            let (w, h) = (size(g.width())?, size(g.height())?);
            enc.encode(g.as_raw(), w, h, jpeg_encoder::ColorType::Luma).map_err(invalid)?;
        }
        _ => {
            let rgb = flatten(img);
            let (w, h) = (size(rgb.width())?, size(rgb.height())?);
            enc.encode(rgb.as_raw(), w, h, jpeg_encoder::ColorType::Rgb).map_err(invalid)?;
        }
    }
    Ok(out)
}

pub fn encode(img: &DynamicImage, to: Format, quality: u8) -> Result<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    match to {
        Format::Jpeg => return jpeg(img, quality),
        Format::Webp => {
            if img.width() > 16383 || img.height() > 16383 {
                return Err(Error::Other("WebP is limited to 16383 pixels a side".into()));
            }
            // Quality 100 means lossless.
            let run = |enc: webp::Encoder| if quality >= 100 { enc.encode_lossless() } else { enc.encode(quality as f32) };
            return Ok(if img.color().has_alpha() {
                let p = img.to_rgba8();
                run(webp::Encoder::from_rgba(p.as_raw(), p.width(), p.height())).to_vec()
            } else {
                let p = img.to_rgb8();
                run(webp::Encoder::from_rgb(p.as_raw(), p.width(), p.height())).to_vec()
            });
        }
        Format::Avif => {
            let enc = image::codecs::avif::AvifEncoder::new_with_speed_quality(&mut out, 10, quality.clamp(1, 100));
            DynamicImage::from(img.to_rgba8()).write_with_encoder(enc).map_err(invalid)?;
        }
        Format::Png => {
            use image::codecs::png::{CompressionType, FilterType, PngEncoder};
            // The fast mode is several times quicker for files about as small on photos.
            let enc = PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Adaptive);
            img.write_with_encoder(enc).map_err(invalid)?;
        }
        Format::Ico => {
            let fit = if img.width() > 256 || img.height() > 256 {
                img.resize(256, 256, image::imageops::FilterType::Lanczos3)
            } else {
                img.clone()
            };
            DynamicImage::from(fit.to_rgba8()).write_to(&mut out, ImageFormat::Ico).map_err(invalid)?;
        }
        Format::Gif => DynamicImage::from(img.to_rgba8()).write_to(&mut out, ImageFormat::Gif).map_err(invalid)?,
        Format::Ppm | Format::Bmp => {
            let f = native(to).unwrap();
            DynamicImage::from(flatten(img)).write_to(&mut out, f).map_err(invalid)?;
        }
        Format::Tga | Format::Qoi => {
            let img: DynamicImage = if img.color().has_alpha() { img.to_rgba8().into() } else { img.to_rgb8().into() };
            img.write_to(&mut out, native(to).unwrap()).map_err(invalid)?;
        }
        _ => {
            let f = native(to).ok_or(Error::UnknownFormat)?;
            img.write_to(&mut out, f).map_err(invalid)?;
        }
    }
    Ok(out.into_inner())
}

/// Animated GIF to animated WebP keeps the frames; other targets take the first one.
pub fn gif_to_webp(path: &Path, quality: u8) -> Result<Option<Vec<u8>>> {
    use image::AnimationDecoder;
    let f = std::io::BufReader::new(std::fs::File::open(path)?);
    let frames: Vec<image::Frame> =
        image::codecs::gif::GifDecoder::new(f).map_err(invalid)?.into_frames().collect::<std::result::Result<_, _>>().map_err(invalid)?;
    if frames.len() < 2 {
        return Ok(None);
    }
    let (w, h) = frames[0].buffer().dimensions();
    let mut cfg = webp::WebPConfig::new().map_err(|_| invalid("WebP"))?;
    cfg.quality = quality as f32;
    let mut enc = webp::AnimEncoder::new(w, h, &cfg);
    let mut t = 0i32;
    for f in &frames {
        enc.add_frame(webp::AnimFrame::from_rgba(f.buffer().as_raw(), w, h, t));
        let (n, d) = f.delay().numer_denom_ms();
        t += (n / d.max(1)).max(10) as i32;
    }
    Ok(Some(enc.try_encode().map_err(|e| invalid(format!("{e:?}")))?.to_vec()))
}

/// Gives SVG text the same fonts as documents, without a second scan of the system.
struct SystemFonts;

impl resvg::usvg::FontResolver for SystemFonts {
    fn select_font(&self, font: &resvg::usvg::Font) -> Option<resvg::usvg::FontKey> {
        use resvg::usvg::FontFamily as F;
        let book = crate::doc::pdf_write::fonts().book();
        let names = font.families().iter().flat_map(|f| match f {
            F::Named(n) => vec![n.to_lowercase()],
            F::Serif => vec!["times new roman".into(), "liberation serif".into(), "libertinus serif".into()],
            F::Monospace => vec!["menlo".into(), "consolas".into(), "dejavu sans mono".into()],
            _ => vec!["helvetica".into(), "arial".into(), "liberation sans".into()],
        });
        let extra = ["arial", "liberation sans", "libertinus serif"].map(String::from);
        names.chain(extra).find_map(|n| book.select(&n, variant(font))).map(|i| resvg::usvg::FontKey(i as u64))
    }

    fn select_fallback(&self, c: char, font: &resvg::usvg::Font, used: &[resvg::usvg::FontKey]) -> Option<resvg::usvg::FontKey> {
        let book = crate::doc::pdf_write::fonts().book();
        let like = used.first().and_then(|k| book.info(k.0 as usize));
        book.select_fallback(like, variant(font), &c.to_string()).map(|i| resvg::usvg::FontKey(i as u64))
    }

    fn load(&self, key: resvg::usvg::FontKey) -> Option<resvg::usvg::FontData> {
        let f = crate::doc::pdf_write::fonts().font(key.0 as usize)?;
        let index = f.index();
        Some(resvg::usvg::FontData::new(f.data().clone(), index))
    }
}

fn variant(f: &resvg::usvg::Font) -> typst::text::FontVariant {
    use typst::text::{FontStretch, FontStyle, FontVariant, FontWeight};
    let style = match f.style() {
        resvg::usvg::FontStyle::Normal => FontStyle::Normal,
        resvg::usvg::FontStyle::Italic => FontStyle::Italic,
        resvg::usvg::FontStyle::Oblique => FontStyle::Oblique,
    };
    FontVariant::new(style, FontWeight::from_number(f.weight()), FontStretch::NORMAL)
}
