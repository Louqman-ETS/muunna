//! Video with what macOS itself has (AVFoundation), when FFmpeg is not there.

use super::video::{Engine, alike};
use crate::external::TempDir;
use crate::{Error, Result};
use block2::RcBlock;
use objc2::rc::{Retained, autoreleasepool};
use objc2_av_foundation::*;
use objc2_core_graphics::*;
use objc2_core_media::{CMTime, CMTimeRange};
use objc2_foundation::*;
use std::path::Path;
use std::time::Duration;

type Stop<'a> = &'a (dyn Fn() -> bool + Sync);

pub struct System<'a> {
    input: &'a Path,
    mov: bool,
    stop: Stop<'a>,
    dir: TempDir,
    size: (usize, usize),
    rate: f64,
    hevc: bool,
    /// Weight of the sound, which the limit on the size counts as well.
    sound: f64,
    seconds: f64,
    pieces: Vec<(f64, f64, Vec<u8>)>,
}

fn time(seconds: f64) -> CMTime {
    // SAFETY: plain arithmetic.
    unsafe { CMTime::with_seconds(seconds, 90_000) }
}

fn url(p: &Path) -> Retained<NSURL> {
    let full = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    NSURL::fileURLWithPath(&NSString::from_str(&full.to_string_lossy()))
}

#[allow(deprecated)]
fn open(p: &Path) -> Retained<AVAsset> {
    // SAFETY: a plain file.
    unsafe { AVAsset::assetWithURL(&url(p)) }
}

#[allow(deprecated)]
fn tracks(a: &AVAsset, kind: &AVMediaType) -> Vec<Retained<AVAssetTrack>> {
    // SAFETY: waits until the file is read, away from the main thread.
    unsafe { a.tracksWithMediaType(kind) }.to_vec()
}

fn oops(e: Option<Retained<NSError>>) -> Error {
    Error::Other(format!("macOS: {}", e.map(|e| e.localizedDescription().to_string()).unwrap_or_default()))
}

impl<'a> System<'a> {
    pub fn new(input: &'a Path, mov: bool, stop: Stop<'a>) -> Result<System<'a>> {
        Ok(System {
            input,
            mov,
            stop,
            dir: TempDir::new()?,
            size: (0, 0),
            rate: 30.0,
            hevc: false,
            sound: 0.0,
            seconds: 0.0,
            pieces: Vec::new(),
        })
    }

    /// Bits a second for that step.
    fn bitrate(&self, step: u8) -> f64 {
        let points = self.size.0 as f64 * self.size.1 as f64 * self.rate.clamp(10.0, 60.0);
        let each = 0.03 * (0.4f64 / 0.03).powf(step as f64 / (self.steps() - 1) as f64);
        points * each * if self.hevc { 0.67 } else { 1.0 }
    }

    fn encode(&self, out: &Path, bitrate: f64, piece: Option<(f64, f64)>) -> Result<()> {
        let _ = std::fs::remove_file(out);
        let length = piece.map_or(self.seconds, |p| p.1);
        // SAFETY: documented calls on objects owned here; the session copies the block.
        let session = unsafe {
            let preset = if self.hevc { AVAssetExportPresetHEVCHighestQuality } else { AVAssetExportPresetHighestQuality };
            let s = AVAssetExportSession::exportSessionWithAsset_presetName(&open(self.input), preset).ok_or(Error::MissingTool("FFmpeg"))?;
            s.setOutputFileType(if self.mov { AVFileTypeQuickTimeMovie } else { AVFileTypeMPEG4 });
            s.setOutputURL(Some(&url(out)));
            s.setShouldOptimizeForNetworkUse(true);
            s.setFileLengthLimit(((bitrate + self.sound) / 8.0 * length) as i64);
            if let Some((start, length)) = piece {
                s.setTimeRange(CMTimeRange { start: time(start), duration: time(length) });
            }
            s.exportAsynchronouslyWithCompletionHandler(&RcBlock::new(|| {}));
            s
        };
        loop {
            // SAFETY: may be asked from any thread.
            let status = unsafe { session.status() };
            if status == AVAssetExportSessionStatus::Completed {
                return Ok(());
            }
            if status == AVAssetExportSessionStatus::Failed || status == AVAssetExportSessionStatus::Cancelled {
                // SAFETY: as above.
                return Err(if (self.stop)() { Error::Cancelled } else { oops(unsafe { session.error() }) });
            }
            if (self.stop)() {
                // SAFETY: as above.
                unsafe { session.cancelExport() };
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Four pictures of a piece, spread over its length.
    fn pictures(&self, of: &Path, length: f64) -> Result<Vec<u8>> {
        let (w, h) = self.size;
        let mut all = Vec::with_capacity(w * h * 12);
        // SAFETY: documented calls; the buffer outlives the drawing.
        unsafe {
            let g = AVAssetImageGenerator::assetImageGeneratorWithAsset(&open(of));
            g.setAppliesPreferredTrackTransform(true);
            g.setRequestedTimeToleranceBefore(time(0.0));
            g.setRequestedTimeToleranceAfter(time(0.0));
            let space = CGColorSpace::with_name(Some(kCGColorSpaceSRGB));
            for i in 0..4 {
                // Aims at the middle of a picture, so that rounding never gives its neighbour.
                let at = ((length * (0.15 + 0.2 * i as f64)) * self.rate).floor() / self.rate + 0.5 / self.rate;
                #[allow(deprecated)]
                let picture = g.copyCGImageAtTime_actualTime_error(time(at), std::ptr::null_mut()).map_err(|e| oops(Some(e)))?;
                let mut b = vec![0u8; w * h * 4];
                let page = CGBitmapContextCreate(b.as_mut_ptr().cast(), w, h, 8, w * 4, space.as_deref(), CGImageAlphaInfo::NoneSkipLast.0)
                    .ok_or_else(|| oops(None))?;
                let whole = objc2_foundation::NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w as f64, h as f64));
                CGContext::draw_image(Some(&page), whole, Some(&picture));
                drop(page);
                all.extend(b.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
            }
        }
        Ok(all)
    }
}

impl Engine for System<'_> {
    fn look(&mut self) -> Result<Option<(f64, u64)>> {
        autoreleasepool(|_| {
            let a = open(self.input);
            // SAFETY: constants and plain reads.
            unsafe {
                let video = AVMediaTypeVideo.map(|k| tracks(&a, k)).unwrap_or_default();
                let sound = AVMediaTypeAudio.map(|k| tracks(&a, k)).unwrap_or_default();
                let Some(v) = video.first() else { return Err(Error::MissingTool("FFmpeg")) };
                // Several languages would be lost on the way.
                if video.len() > 1 || sound.len() > 1 {
                    return Err(Error::MissingTool("FFmpeg"));
                }
                #[allow(deprecated)]
                let (natural, turn, rate, bits) = (v.naturalSize(), v.preferredTransform(), v.nominalFrameRate(), v.estimatedDataRate());
                let turned = turn.a.abs() < 0.5;
                let (w, h) = (natural.width.abs().round() as usize, natural.height.abs().round() as usize);
                self.size = if turned { (h, w) } else { (w, h) };
                self.rate = if rate > 0.0 { rate as f64 } else { 30.0 };
                #[allow(deprecated)]
                let kinds: Vec<u32> = v
                    .formatDescriptions()
                    .to_vec()
                    .iter()
                    .map(|d| objc2_core_media::CMFormatDescription::media_sub_type(&*(Retained::as_ptr(d).cast::<objc2_core_media::CMFormatDescription>())))
                    .collect();
                let is = |names: &[&[u8; 4]]| kinds.iter().any(|k| names.iter().any(|n| u32::from_be_bytes(**n) == *k));
                if is(&[b"av01", b"vp09"]) || w < 64 || h < 64 {
                    return Ok(None);
                }
                self.hevc = is(&[b"hvc1", b"hev1", b"dvh1", b"dvhe"]);
                #[allow(deprecated)]
                let d = a.duration();
                self.seconds = if d.timescale > 0 { d.value as f64 / d.timescale as f64 } else { 0.0 };
                if self.seconds < 0.5 {
                    return Ok(None);
                }
                #[allow(deprecated)]
                if let Some(s) = sound.first() {
                    self.sound = (s.estimatedDataRate() as f64).clamp(96_000.0, 320_000.0);
                }
                Ok(Some((self.seconds, (bits as f64 / 8.0 * self.seconds) as u64)))
            }
        })
    }

    fn steps(&self) -> u8 {
        12
    }

    fn cut(&mut self, starts: &[f64], length: f64) -> Result<()> {
        // Cut by the same means at a very high quality, so that the pictures fall together.
        let best = self.bitrate(self.steps() - 1) * 3.0;
        let out = self.dir.0.join(if self.mov { "piece.mov" } else { "piece.mp4" });
        for s in starts {
            let pictures = autoreleasepool(|_| {
                self.encode(&out, best, Some((*s, length)))?;
                self.pictures(&out, length)
            })?;
            self.pieces.push((*s, length, pictures));
        }
        Ok(())
    }

    fn attempt(&mut self, piece: usize, step: u8) -> Result<(f64, u64)> {
        let (start, length, old) = &self.pieces[piece];
        let out = self.dir.0.join(if self.mov { "attempt.mov" } else { "attempt.mp4" });
        autoreleasepool(|_| {
            self.encode(&out, self.bitrate(step), Some((*start, *length)))?;
            let bytes = (std::fs::metadata(&out)?.len() as f64 - self.sound / 8.0 * length).max(1.0) as u64;
            let new = self.pictures(&out, *length)?;
            Ok((alike(old, &new, self.size.0, self.size.1), bytes))
        })
    }

    fn whole(&mut self, step: u8, out: &Path) -> Result<()> {
        autoreleasepool(|_| {
            // The system wants an ordinary name, and refuses a file that is there already.
            let made = out.with_extension(if self.mov { "part.mov" } else { "part.mp4" });
            let done = self.encode(&made, self.bitrate(step), None);
            if let Err(e) = done {
                let _ = std::fs::remove_file(&made);
                return Err(e);
            }
            // SAFETY: a plain read.
            #[allow(deprecated)]
            let d = unsafe { open(&made).duration() };
            let length = if d.timescale > 0 { d.value as f64 / d.timescale as f64 } else { 0.0 };
            std::fs::rename(&made, out)?;
            // A file cut short must never pass for a light one.
            if (length - self.seconds).abs() > 1.0f64.max(self.seconds * 0.01) { Err(Error::Other("macOS: incomplete video".into())) } else { Ok(()) }
        })
    }
}
