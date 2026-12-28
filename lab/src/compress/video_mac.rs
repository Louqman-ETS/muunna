//! Video with what macOS itself has (AVFoundation), when FFmpeg is not there.

use super::video::{Engine, alike};
use crate::external::TempDir;
use crate::{Error, Result};
use block2::RcBlock;
use objc2::rc::{Retained, autoreleasepool};
use objc2_av_foundation::*;
use objc2_core_graphics::*;
use objc2::Message;
use objc2::runtime::AnyObject;
use objc2_core_foundation::{CFNumber, CFString};
use objc2_core_media::{CMFormatDescription, CMTime, CMTimeRange};
use objc2_core_video::{kCVPixelBufferPixelFormatTypeKey, kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange, kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange};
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
    /// Size as it is stored, before any rotation.
    stored: (usize, usize),
    /// More than eight bits a colour.
    deep: bool,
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

fn formats(t: &AVAssetTrack) -> Vec<Retained<CMFormatDescription>> {
    #[allow(deprecated)]
    // SAFETY: the list holds format descriptions, and nothing else.
    unsafe {
        t.formatDescriptions().to_vec().into_iter().map(|d| Retained::cast_unchecked(d)).collect()
    }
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
            stored: (0, 0),
            deep: false,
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

    /// The pictures are made again; the sound is copied as it is.
    fn encode(&self, out: &Path, bitrate: f64, piece: Option<(f64, f64)>) -> Result<()> {
        let _ = std::fs::remove_file(out);
        let none = || Error::MissingTool("FFmpeg");
        // SAFETY: documented calls on objects owned here, used by this thread alone.
        unsafe {
            let asset = open(self.input);
            let video = tracks(&asset, AVMediaTypeVideo.ok_or_else(none)?);
            let video = video.first().ok_or_else(none)?;
            let sound = if piece.is_none() { tracks(&asset, AVMediaTypeAudio.ok_or_else(none)?) } else { Vec::new() };
            let reader = AVAssetReader::assetReaderWithAsset_error(&asset).map_err(|e| oops(Some(e)))?;
            let from = piece.map_or(time(0.0), |p| time(p.0));
            if let Some((start, length)) = piece {
                reader.setTimeRange(CMTimeRange { start: time(start), duration: time(length) });
            }
            let writer = AVAssetWriter::assetWriterWithURL_fileType_error(
                &url(out),
                if self.mov { AVFileTypeQuickTimeMovie } else { AVFileTypeMPEG4 }.ok_or_else(none)?,
            )
            .map_err(|e| oops(Some(e)))?;
            // Date, place and model of the phone.
            writer.setMetadata(&asset.metadata());
            writer.setShouldOptimizeForNetworkUse(true);

            let number = |n: f64| Retained::into_super(Retained::into_super(Retained::into_super(NSNumber::new_f64(n))));
            let text = |t: Option<&NSString>| t.map(|t| Retained::into_super(Retained::into_super(t.retain()))).ok_or_else(none);
            // Ten bits a colour for the videos that have them.
            let depth = if self.deep { kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange } else { kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange };
            let key: &NSString = &*(kCVPixelBufferPixelFormatTypeKey as *const _ as *const NSString);
            let plain = NSDictionary::<NSString, AnyObject>::from_retained_objects(&[key], &[number(depth as f64)]);
            let mut pack_keys: Vec<&NSString> = vec![AVVideoAverageBitRateKey.ok_or_else(none)?, AVVideoExpectedSourceFrameRateKey.ok_or_else(none)?];
            let mut pack: Vec<Retained<AnyObject>> = vec![number(bitrate.round()), number(self.rate.round())];
            if self.deep {
                pack_keys.push(AVVideoProfileLevelKey.ok_or_else(none)?);
                pack.push(Retained::into_super(Retained::into_super(NSString::from_str("HEVC_Main10_AutoLevel"))));
            } else if !self.hevc {
                pack_keys.push(AVVideoProfileLevelKey.ok_or_else(none)?);
                pack.push(text(AVVideoProfileLevelH264HighAutoLevel)?);
            }
            let pack = NSDictionary::<NSString, AnyObject>::from_retained_objects(&pack_keys, &pack);
            let codec = if self.hevc { AVVideoCodecTypeHEVC } else { AVVideoCodecTypeH264 };
            let wanted = NSDictionary::<NSString, AnyObject>::from_retained_objects(
                &[
                    AVVideoCodecKey.ok_or_else(none)?,
                    AVVideoWidthKey.ok_or_else(none)?,
                    AVVideoHeightKey.ok_or_else(none)?,
                    AVVideoCompressionPropertiesKey.ok_or_else(none)?,
                ],
                &[text(codec)?, number(self.stored.0 as f64), number(self.stored.1 as f64), Retained::into_super(Retained::into_super(pack))],
            );
            let mut lines: Vec<(Retained<AVAssetReaderTrackOutput>, Retained<AVAssetWriterInput>, bool)> = Vec::new();
            let output = AVAssetReaderTrackOutput::assetReaderTrackOutputWithTrack_outputSettings(video, Some(&plain));
            let kind = AVMediaTypeVideo.ok_or_else(none)?;
            if !writer.canApplyOutputSettings_forMediaType(Some(&wanted), kind) {
                return Err(none());
            }
            let input = AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(kind, Some(&wanted));
            #[allow(deprecated)]
            input.setTransform(video.preferredTransform());
            lines.push((output, input, false));
            for s in &sound {
                let output = AVAssetReaderTrackOutput::assetReaderTrackOutputWithTrack_outputSettings(s, None);
                let format = formats(s).into_iter().next();
                let input = AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings_sourceFormatHint(
                    AVMediaTypeAudio.ok_or_else(none)?,
                    None,
                    format.as_deref(),
                );
                lines.push((output, input, false));
            }
            for (o, i, _) in &lines {
                o.setAlwaysCopiesSampleData(false);
                i.setExpectsMediaDataInRealTime(false);
                if !reader.canAddOutput(o) || !writer.canAddInput(i) {
                    return Err(none());
                }
                reader.addOutput(o);
                writer.addInput(i);
            }
            if !writer.startWriting() {
                return Err(oops(writer.error()));
            }
            if !reader.startReading() {
                writer.cancelWriting();
                return Err(oops(reader.error()));
            }
            writer.startSessionAtSourceTime(from);
            while lines.iter().any(|l| !l.2) {
                if (self.stop)() {
                    reader.cancelReading();
                    writer.cancelWriting();
                    return Err(Error::Cancelled);
                }
                let mut moved = false;
                for (o, i, done) in lines.iter_mut().filter(|l| !l.2) {
                    while i.isReadyForMoreMediaData() {
                        moved = true;
                        let more = autoreleasepool(|_| match o.copyNextSampleBuffer() {
                            Some(b) => i.appendSampleBuffer(&b),
                            None => false,
                        });
                        if !more {
                            i.markAsFinished();
                            *done = true;
                            break;
                        }
                        if (self.stop)() {
                            break;
                        }
                    }
                }
                if writer.status() == AVAssetWriterStatus::Failed {
                    reader.cancelReading();
                    return Err(oops(writer.error()));
                }
                if !moved {
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
            if reader.status() == AVAssetReaderStatus::Failed {
                writer.cancelWriting();
                return Err(oops(reader.error()));
            }
            writer.finishWritingWithCompletionHandler(&RcBlock::new(|| {}));
            while writer.status() == AVAssetWriterStatus::Writing {
                std::thread::sleep(Duration::from_millis(5));
            }
            if writer.status() == AVAssetWriterStatus::Completed { Ok(()) } else { Err(oops(writer.error())) }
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
                let found = formats(v);
                let kinds: Vec<u32> = found.iter().map(|d| d.media_sub_type()).collect();
                self.stored = (w, h);
                self.deep = found.iter().any(|d| {
                    d.extension(&CFString::from_str("BitsPerComponent")).and_then(|n| n.downcast::<CFNumber>().ok()?.as_i64()).is_some_and(|n| n > 8)
                });
                let is = |names: &[&[u8; 4]]| kinds.iter().any(|k| names.iter().any(|n| u32::from_be_bytes(**n) == *k));
                if is(&[b"av01", b"vp09"]) || w < 64 || h < 64 {
                    return Ok(None);
                }
                self.hevc = self.deep || is(&[b"hvc1", b"hev1", b"dvh1", b"dvhe"]);
                #[allow(deprecated)]
                let d = a.duration();
                self.seconds = if d.timescale > 0 { d.value as f64 / d.timescale as f64 } else { 0.0 };
                if self.seconds < 0.5 {
                    return Ok(None);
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
            let bytes = std::fs::metadata(&out)?.len();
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
            // The rest of what the phone wrote is copied by the writer.
            let _ = super::mp4::carry_day(self.input, out);
            // A file cut short must never pass for a light one.
            if (length - self.seconds).abs() > 1.0f64.max(self.seconds * 0.01) { Err(Error::Other("macOS: incomplete video".into())) } else { Ok(()) }
        })
    }
}
