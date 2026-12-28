use crate::{Error, Result};
use std::path::{Path, PathBuf};
pub struct TempDir(pub PathBuf);
impl TempDir {
    pub fn new() -> Result<TempDir> {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let d = std::env::temp_dir().join(format!("lab-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&d)?;
        Ok(TempDir(d))
    }
}
pub fn ffmpeg_run(_: &[String], _: &Path, _: &[String], _: &Path, _: &dyn Fn() -> bool) -> Result<()> { Err(Error::MissingTool("FFmpeg")) }
pub fn ffprobe(_: &Path, _: &dyn Fn() -> bool) -> Result<serde_json::Value> { Err(Error::MissingTool("FFmpeg")) }
