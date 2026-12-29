//! Video. A few seconds are tried at several qualities and compared with the original; the
//! lightest one that still looks the same is then used for the whole.

use super::images;
use crate::{Error, Format, Result, external};
use std::path::Path;

type Stop<'a> = &'a (dyn Fn() -> bool + Sync);

/// Asked from each picture of a video: a little less than for a photo, which is looked at for long.
const TARGET: f64 = 80.0;

/// Something able to make videos on this computer.
pub trait Engine {
    /// Length in seconds and weight of the pictures alone, in bytes. Nothing when the video is
    /// better left as it is.
    fn look(&mut self) -> Result<Option<(f64, u64)>>;
    /// Number of steps, from the lightest quality to the best.
    fn steps(&self) -> u8;
    /// Tries a piece at that step: how alike it is, and its weight.
    fn attempt(&mut self, piece: usize, step: u8) -> Result<(f64, u64)>;
    /// Prepares pieces of the original: starts and length, in seconds.
    fn cut(&mut self, starts: &[f64], length: f64) -> Result<()>;
    fn whole(&mut self, step: u8, out: &Path) -> Result<()>;
}

/// Writes the lighter video, or says that there is nothing to gain.
pub fn run(engine: &mut dyn Engine, out: &Path, stop: Stop) -> Result<bool> {
    let Some((seconds, weight)) = engine.look()? else { return Ok(false) };
    let length = 1.5;
    let starts: Vec<f64> = if seconds <= 6.0 { vec![0.0] } else { [0.1, 0.4, 0.7].iter().map(|p| p * seconds).collect() };
    let length = if starts.len() == 1 { seconds.min(4.0) } else { length };
    engine.cut(&starts, length)?;
    let tried = length * starts.len() as f64;
    let mut size = 0;
    // Every video already packed loses a little by being packed again: only for a gain that counts.
    let heavy = |bytes: u64| bytes as f64 / tried * seconds > weight as f64 * 0.85;
    let mut useless = false;
    let steps = engine.steps();
    let found = images::search(
        0,
        steps - 1,
        TARGET,
        |step| {
            if useless {
                return Ok(0.0);
            }
            let (mut score, mut bytes) = (0.0, 0);
            for i in 0..starts.len() {
                let (s, b) = engine.attempt(i, step)?;
                score += s / starts.len() as f64;
                bytes += b;
            }
            if score >= TARGET {
                size = bytes;
            } else if heavy(bytes) {
                // A better quality would only weigh more.
                useless = true;
            }
            Ok(score)
        },
        stop,
    )?;
    let Some(step) = found else { return Ok(false) };
    if heavy(size) {
        return Ok(false);
    }
    engine.whole(step, out)?;
    Ok(true)
}

/// Average likeness of the pictures of two pieces.
pub fn alike(old: &[u8], new: &[u8], width: usize, height: usize) -> f64 {
    let one = width * height * 3;
    let count = (old.len() / one).min(new.len() / one);
    if count == 0 || old.len() / one != new.len() / one {
        return 0.0;
    }
    let scores = (0..count).map(|i| images::likeness(&old[i * one..][..one], &new[i * one..][..one], (width, height)).unwrap_or(0.0));
    scores.sum::<f64>() / count as f64
}

/// FFmpeg, when the user has it.
pub struct Ffmpeg<'a> {
    input: &'a Path,
    to: Format,
    stop: Stop<'a>,
    dir: external::TempDir,
    video: usize,
    size: (usize, usize),
    encoder: &'static str,
    ten_bits: bool,
    /// Its colours are stored in a way every player knows: kept as they are.
    common: bool,
    interlaced: bool,
    audio: Vec<&'static str>,
    pieces: Vec<Vec<u8>>,
}

impl<'a> Ffmpeg<'a> {
    pub fn new(input: &'a Path, to: Format, stop: Stop<'a>) -> Result<Ffmpeg<'a>> {
        Ok(Ffmpeg {
            input,
            to,
            stop,
            dir: external::TempDir::new()?,
            video: 0,
            size: (0, 0),
            encoder: "libx264",
            ten_bits: false,
            common: false,
            interlaced: false,
            audio: Vec::new(),
            pieces: Vec::new(),
        })
    }

    fn quality(&self, step: u8) -> Vec<String> {
        let crf = 32 - step;
        let mut a: Vec<String> = vec!["-c:v".into(), self.encoder.into(), "-crf".into(), crf.to_string()];
        if self.encoder == "libx265" {
            a.extend(["-preset", "fast", "-tag:v", "hvc1", "-x265-params", "log-level=error"].map(String::from));
        } else {
            a.extend(["-preset", "medium"].map(String::from));
        }
        if self.interlaced && self.encoder == "libx264" {
            a.extend(["-flags", "+ilme+ildct"].map(String::from));
        }
        if !self.common {
            a.extend(["-pix_fmt".into(), if self.ten_bits { "yuv420p10le".into() } else { "yuv420p".into() }]);
        }
        a
    }

    /// Some of its pictures, spread over the piece.
    fn pictures(&self, file: &Path) -> Result<Vec<u8>> {
        let out = self.dir.0.join("pictures.raw");
        let args = ["-vf", "select='not(mod(n,12))'", "-fps_mode", "passthrough", "-pix_fmt", "rgb24", "-f", "rawvideo"];
        external::ffmpeg_run(&[], file, &args.map(String::from), &out, self.stop)?;
        let b = std::fs::read(&out)?;
        let _ = std::fs::remove_file(out);
        Ok(b)
    }
}

impl Engine for Ffmpeg<'_> {
    fn look(&mut self) -> Result<Option<(f64, u64)>> {
        let info = external::ffprobe(self.input, self.stop)?;
        let text = |v: &serde_json::Value, k: &str| v[k].as_str().unwrap_or("").to_string();
        let empty = Vec::new();
        let streams = info["streams"].as_array().unwrap_or(&empty);
        let of = |kind: &'static str| streams.iter().filter(move |s| s["codec_type"] == kind);
        let Some((at, v)) = of("video").enumerate().find(|(_, s)| s["disposition"]["attached_pic"] != 1) else { return Ok(None) };
        self.video = at;
        let seconds: f64 = text(&info["format"], "duration").parse().unwrap_or(0.0);
        let bits: u64 = text(&info["format"], "size").parse().unwrap_or(0);
        self.size = (v["width"].as_u64().unwrap_or(0) as usize, v["height"].as_u64().unwrap_or(0) as usize);
        if seconds < 0.5 || self.size.0 < 32 || self.size.1 < 32 {
            return Ok(None);
        }
        let turned = v["side_data_list"].as_array().and_then(|l| l.iter().find_map(|d| d["rotation"].as_f64())).unwrap_or(0.0);
        if (turned.abs() / 90.0).round() as i64 % 2 == 1 {
            self.size = (self.size.1, self.size.0);
        }
        let (codec, pixels) = (text(v, "codec_name"), text(v, "pix_fmt"));
        // The most recent kinds are already as light as they can be, and transparency would be lost.
        if matches!(codec.as_str(), "vp9" | "av1" | "vvc" | "") || pixels.contains("yuva") || pixels.contains("rgba") || pixels.contains("argb") || pixels.contains("bgra") {
            return Ok(None);
        }
        self.ten_bits = ["10", "12", "16"].iter().any(|b| pixels.contains(&format!("p{b}")));
        self.common = matches!(pixels.as_str(), "yuv420p" | "yuvj420p" | "yuv420p10le");
        // The same family as the original, so that whatever played it plays the result.
        self.encoder = if codec == "hevc" || self.ten_bits { "libx265" } else { "libx264" };
        self.interlaced = !matches!(text(v, "field_order").as_str(), "" | "progressive" | "unknown");
        let mut sound = 0;
        for s in of("audio") {
            sound += text(s, "bit_rate").parse::<u64>().unwrap_or(128_000);
            self.audio.push(match text(s, "codec_name").as_str() {
                "aac" | "mp3" | "ac3" | "eac3" | "opus" | "vorbis" | "dts" => "copy",
                _ if self.to == Format::Mkv => "flac",
                _ => "aac",
            });
        }
        let weight = match text(v, "bit_rate").parse::<u64>() {
            Ok(b) => (b as f64 / 8.0 * seconds) as u64,
            _ => bits.saturating_sub((sound as f64 / 8.0 * seconds) as u64),
        };
        Ok(Some((seconds, weight)))
    }

    fn steps(&self) -> u8 {
        17
    }

    fn cut(&mut self, starts: &[f64], length: f64) -> Result<()> {
        for (i, s) in starts.iter().enumerate() {
            let out = self.dir.0.join(format!("piece{i}.mkv"));
            let map = format!("0:v:{}", self.video);
            let args = ["-map", &map, "-an", "-sn", "-dn", "-c:v", "ffv1", "-level", "3", "-g", "1", "-f", "matroska"].map(String::from);
            external::ffmpeg_run(&["-ss".into(), format!("{s:.3}"), "-t".into(), format!("{length:.3}")], self.input, &args, &out, self.stop)?;
            self.pieces.push(self.pictures(&out)?);
        }
        Ok(())
    }

    fn attempt(&mut self, piece: usize, step: u8) -> Result<(f64, u64)> {
        let from = self.dir.0.join(format!("piece{piece}.mkv"));
        let out = self.dir.0.join("attempt.mkv");
        let mut args = self.quality(step);
        args.extend(["-f", "matroska"].map(String::from));
        external::ffmpeg_run(&[], &from, &args, &out, self.stop)?;
        let bytes = std::fs::metadata(&out)?.len();
        let new = self.pictures(&out)?;
        Ok((alike(&self.pieces[piece], &new, self.size.0, self.size.1), bytes))
    }

    fn whole(&mut self, step: u8, out: &Path) -> Result<()> {
        let mut args: Vec<String> = vec!["-map".into(), format!("0:v:{}", self.video), "-map".into(), "0:a?".into()];
        // The other containers would refuse some kinds of subtitles.
        if matches!(self.to, Format::Mkv | Format::Mp4 | Format::Mov) && crate::Format::from_name(self.input) == Some(self.to) {
            args.extend(["-map", "0:s?", "-c:s", "copy"].map(String::from));
        }
        args.extend(self.quality(step));
        for (i, c) in self.audio.iter().enumerate() {
            args.extend([format!("-c:a:{i}"), c.to_string()]);
            if *c == "aac" {
                args.extend([format!("-b:a:{i}"), "256k".into()]);
            }
        }
        args.extend(["-map_metadata", "0", "-map_chapters", "0"].map(String::from));
        match self.to {
            Format::Mkv => args.extend(["-f", "matroska"].map(String::from)),
            Format::Mov => args.extend(["-movflags", "+faststart+use_metadata_tags", "-f", "mov"].map(String::from)),
            _ => args.extend(["-movflags", "+faststart", "-f", "mp4"].map(String::from)),
        }
        external::ffmpeg_run(&[], self.input, &args, out, self.stop)?;
        // A file cut short must never pass for a light one.
        let length = |p: &Path| -> Result<f64> { Ok(external::ffprobe(p, self.stop)?["format"]["duration"].as_str().and_then(|d| d.parse().ok()).unwrap_or(0.0)) };
        let (old, new) = (length(self.input)?, length(out)?);
        if (old - new).abs() > 1.0f64.max(old * 0.01) { Err(Error::Other("FFmpeg: incomplete video".into())) } else { Ok(()) }
    }
}
