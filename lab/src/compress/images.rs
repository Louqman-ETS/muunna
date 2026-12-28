use crate::{Error, Result};
use fast_ssim2::{PixelFormat, PixelView};
fn view(rgb: &[u8], (w, h): (usize, usize)) -> Option<PixelView<'_>> {
    PixelView::new(rgb, w as u32, h as u32, w * 3, PixelFormat::RGB8_SRGB).ok()
}
pub fn likeness(a: &[u8], b: &[u8], size: (usize, usize)) -> Option<f64> {
    fast_ssim2::compute_ssimulacra2(&view(a, size)?, &view(b, size)?).ok()
}
/// Lowest quality that still looks the same, or nothing if none does.
pub fn search(low: u8, high: u8, target: f64, mut score: impl FnMut(u8) -> Result<f64>, stop: &(dyn Fn() -> bool + Sync)) -> Result<Option<u8>> {
    let (mut low, mut high, mut found) = (low, high, None);
    while low <= high {
        if stop() {
            return Err(Error::Cancelled);
        }
        let q = low + (high - low) / 2;
        if score(q)? >= target {
            found = Some(q);
            if q == 0 {
                break;
            }
            high = q - 1;
        } else {
            low = q + 1;
        }
    }
    Ok(found)
}

