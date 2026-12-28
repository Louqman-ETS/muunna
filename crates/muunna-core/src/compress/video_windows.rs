//! Video with what Windows itself has (Media Foundation), when FFmpeg is not there.

use super::video::{Engine, alike};
use crate::external::TempDir;
use crate::{Error, Result};
use std::path::Path;
use std::time::Duration;
use windows::Foundation::{AsyncStatus, TimeSpan};
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat, BitmapTransform, ColorManagementMode, ExifOrientationMode};
use windows::Media::Editing::{MediaClip, MediaComposition, VideoFramePrecision};
use windows::Media::MediaProperties::*;
use windows::Media::Transcoding::MediaTranscoder;
use windows::Storage::StorageFile;
use windows::core::HSTRING;

type Stop<'a> = &'a (dyn Fn() -> bool + Sync);

pub struct System<'a> {
    input: &'a Path,
    stop: Stop<'a>,
    dir: TempDir,
    size: (u32, u32),
    /// Size as it is seen: a phone held upright films on its side.
    shown: (u32, u32),
    rate: (u32, u32),
    hevc: bool,
    audio: Option<(u32, u32)>,
    seconds: f64,
    /// Start and length of each piece, and its pictures.
    pieces: Vec<(f64, f64, Vec<u8>)>,
}

fn oops(e: windows::core::Error) -> Error {
    Error::Other(format!("Windows: {}", e.message()))
}

fn span(seconds: f64) -> TimeSpan {
    TimeSpan { duration: (seconds * 1e7) as i64 }
}

fn file(p: &Path) -> windows::core::Result<StorageFile> {
    // This interface wants a full path, without the prefix of long ones.
    let full = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let text = full.to_string_lossy().trim_start_matches(r"\\?\").to_string();
    StorageFile::GetFileFromPathAsync(&HSTRING::from(text))?.join()
}

impl<'a> System<'a> {
    pub fn new(input: &'a Path, stop: Stop<'a>) -> Result<System<'a>> {
        Ok(System { input, stop, dir: TempDir::new()?, size: (0, 0), shown: (0, 0), rate: (30, 1), hevc: false, audio: None, seconds: 0.0, pieces: Vec::new() })
    }

    fn bitrate(&self, step: u8) -> u32 {
        // From 0.03 to 0.4 bit for each point of each picture; the newer kind needs a third less.
        let points = self.size.0 as f64 * self.size.1 as f64 * (self.rate.0 as f64 / self.rate.1.max(1) as f64).clamp(10.0, 60.0);
        let each = 0.03 * (0.4f64 / 0.03).powf(step as f64 / (self.steps() - 1) as f64);
        (points * each * if self.hevc { 0.67 } else { 1.0 }).clamp(200_000.0, 200e6) as u32
    }

    fn encode(&self, out: &Path, bitrate: u32, piece: Option<(f64, f64)>) -> Result<()> {
        std::fs::write(out, b"")?;
        let ready = || -> windows::core::Result<_> {
            let profile = MediaEncodingProfile::CreateMp4(VideoEncodingQuality::Auto)?;
            let video = if self.hevc { VideoEncodingProperties::CreateHevc()? } else { VideoEncodingProperties::CreateH264()? };
            video.SetWidth(self.size.0)?;
            video.SetHeight(self.size.1)?;
            video.SetBitrate(bitrate)?;
            video.FrameRate()?.SetNumerator(self.rate.0)?;
            video.FrameRate()?.SetDenominator(self.rate.1)?;
            video.PixelAspectRatio()?.SetNumerator(1)?;
            video.PixelAspectRatio()?.SetDenominator(1)?;
            profile.SetVideo(&video)?;
            match self.audio.filter(|_| piece.is_none()) {
                Some((rate, channels)) => profile.SetAudio(&AudioEncodingProperties::CreateAac(rate, channels, 192_000)?)?,
                None => profile.SetAudio(None::<&AudioEncodingProperties>)?,
            }
            let t = MediaTranscoder::new()?;
            t.SetAlwaysReencode(true)?;
            t.SetHardwareAccelerationEnabled(true)?;
            if let Some((start, length)) = piece {
                t.SetTrimStartTime(span(start))?;
                t.SetTrimStopTime(span(start + length))?;
            }
            let p = t.PrepareFileTranscodeAsync(&file(self.input)?, &file(out)?, &profile)?.join()?;
            Ok((p.CanTranscode()?, p))
        };
        let (can, work) = ready().map_err(oops)?;
        if !can {
            return Err(Error::MissingTool("FFmpeg"));
        }
        let task = work.TranscodeAsync().map_err(oops)?;
        while task.Status().map_err(oops)? == AsyncStatus::Started {
            if (self.stop)() {
                let _ = task.Cancel();
                return Err(Error::Cancelled);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        task.join().map_err(oops)
    }

    /// Four pictures of a piece, spread over its length.
    fn pictures(&self, of: &Path, length: f64) -> Result<Vec<u8>> {
        let (w, h) = self.shown;
        let run = || -> windows::core::Result<Vec<u8>> {
            let clip = MediaClip::CreateFromFileAsync(&file(of)?)?.join()?;
            let film = MediaComposition::new()?;
            film.Clips()?.Append(&clip)?;
            let mut out = Vec::new();
            for i in 0..4 {
                let at = length * (0.15 + 0.2 * i as f64);
                let picture = film.GetThumbnailAsync(span(at), w as i32, h as i32, VideoFramePrecision::NearestFrame)?.join()?;
                let d = BitmapDecoder::CreateAsync(&picture)?.join()?;
                let pixels = d
                    .GetPixelDataTransformedAsync(
                        BitmapPixelFormat::Rgba8,
                        BitmapAlphaMode::Ignore,
                        &BitmapTransform::new()?,
                        ExifOrientationMode::IgnoreExifOrientation,
                        ColorManagementMode::DoNotColorManage,
                    )?
                    .join()?
                    .DetachPixelData()?;
                if (d.PixelWidth()?, d.PixelHeight()?) != (w, h) {
                    return Err(windows::core::Error::empty());
                }
                out.extend(pixels.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
            }
            Ok(out)
        };
        run().map_err(oops)
    }
}

impl Engine for System<'_> {
    fn look(&mut self) -> Result<Option<(f64, u64)>> {
        let ask = || -> windows::core::Result<_> {
            let f = file(self.input)?;
            let p = MediaEncodingProfile::CreateFromFileAsync(&f)?.join()?;
            let more = f.Properties()?.GetVideoPropertiesAsync()?.join()?;
            Ok((p.Video()?, p.Audio().ok(), p.GetAudioTracks().and_then(|t| t.Size()).unwrap_or(1), more))
        };
        let (video, audio, tracks, more) = ask().map_err(|_| Error::MissingTool("FFmpeg"))?;
        let read = || -> windows::core::Result<_> {
            let rate = video.FrameRate()?;
            Ok((
                (video.Width()?, video.Height()?),
                (rate.Numerator()?, rate.Denominator()?),
                video.Bitrate()?,
                video.Subtype()?.to_string_lossy().to_uppercase(),
                more.Duration()?.duration as f64 / 1e7,
                more.Bitrate()?,
                more.Orientation().is_ok_and(|o| matches!(o.0, 90 | 270)),
            ))
        };
        let (size, rate, bits, kind, seconds, all, turned) = read().map_err(oops)?;
        // Several languages, or the wide colours of some phones, would be lost on the way.
        if tracks > 1 || wide_colours(&video) {
            return Err(Error::MissingTool("FFmpeg"));
        }
        if size.0 < 64 || size.1 < 64 || seconds < 0.5 || matches!(kind.as_str(), "VP90" | "VP9" | "AV1" | "AV01") {
            return Ok(None);
        }
        // Whole blocks of two points: what the encoders of Windows take.
        self.size = (size.0 & !1, size.1 & !1);
        self.shown = if turned { (self.size.1, self.size.0) } else { self.size };
        self.rate = if rate.0 == 0 || rate.1 == 0 { (30, 1) } else { rate };
        self.hevc = matches!(kind.as_str(), "HEVC" | "HVC1" | "HEV1" | "H265");
        self.audio = audio.and_then(|a| Some((a.SampleRate().ok()?, a.ChannelCount().ok()?))).filter(|a| a.0 > 0).map(|(r, c)| (if r == 44_100 { r } else { 48_000 }, c.clamp(1, 2)));
        self.seconds = seconds;
        let bits = if bits > 0 { bits } else { all };
        Ok(Some((seconds, (bits as f64 / 8.0 * seconds) as u64)))
    }

    fn steps(&self) -> u8 {
        12
    }

    fn cut(&mut self, starts: &[f64], length: f64) -> Result<()> {
        // Cut by the same means at a very high quality, so that the pictures fall together.
        let best = self.bitrate(self.steps() - 1).saturating_mul(3).min(240_000_000);
        for s in starts {
            let out = self.dir.0.join("piece.mp4");
            self.encode(&out, best, Some((*s, length)))?;
            let pictures = self.pictures(&out, length)?;
            self.pieces.push((*s, length, pictures));
        }
        Ok(())
    }

    fn attempt(&mut self, piece: usize, step: u8) -> Result<(f64, u64)> {
        let (start, length, old) = &self.pieces[piece];
        let out = self.dir.0.join("attempt.mp4");
        self.encode(&out, self.bitrate(step), Some((*start, *length)))?;
        let bytes = std::fs::metadata(&out)?.len();
        let new = self.pictures(&out, *length)?;
        Ok((alike(old, &new, self.shown.0 as usize, self.shown.1 as usize), bytes))
    }

    fn whole(&mut self, step: u8, out: &Path) -> Result<()> {
        self.encode(out, self.bitrate(step), None)?;
        // A file cut short must never pass for a light one.
        let made = file(out).and_then(|f| MediaClip::CreateFromFileAsync(&f)?.join()?.OriginalDuration()).map_err(oops)?.duration as f64 / 1e7;
        if (made - self.seconds).abs() > 1.0f64.max(self.seconds * 0.01) {
            return Err(Error::Other("Windows: incomplete video".into()));
        }
        // Windows leaves out when and where the video was taken.
        super::mp4::carry(self.input, out);
        Ok(())
    }
}

/// PQ and HLG, the curves of HDR videos.
fn wide_colours(v: &VideoEncodingProperties) -> bool {
    // MF_MT_TRANSFER_FUNCTION
    const CURVE: windows::core::GUID = windows::core::GUID::from_u128(0x5fb0fce9_be5c_4935_a811_ec838f8eed93);
    let read = || -> windows::core::Result<u32> {
        use windows::core::Interface;
        v.Properties()?.Lookup(CURVE)?.cast::<windows::Foundation::IPropertyValue>()?.GetUInt32()
    };
    matches!(read(), Ok(15 | 16 | 18))
}
