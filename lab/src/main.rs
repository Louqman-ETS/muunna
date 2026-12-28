#![allow(dead_code)]
mod compress;
mod external;
#[derive(Debug)]
pub enum Error { Io(std::io::Error), MissingTool(&'static str), Cancelled, Other(String) }
impl From<std::io::Error> for Error { fn from(e: std::io::Error) -> Self { Error::Io(e) } }
pub type Result<T> = std::result::Result<T, Error>;
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Format { Mp4, Mov, Mkv }
impl Format { pub fn from_name(_: &std::path::Path) -> Option<Format> { None } }
use compress::video::{Engine, run};
struct Loud<'a>(Box<dyn Engine + 'a>);
impl Engine for Loud<'_> {
    fn look(&mut self) -> Result<Option<(f64, u64)>> { let r = self.0.look(); println!("LAB  look {r:?}"); r }
    fn steps(&self) -> u8 { self.0.steps() }
    fn attempt(&mut self, p: usize, s: u8) -> Result<(f64, u64)> { let t = std::time::Instant::now(); let r = self.0.attempt(p, s); println!("LAB  piece {p} step {s}: {r:?} {:?}", t.elapsed()); r }
    fn cut(&mut self, a: &[f64], l: f64) -> Result<()> { let t = std::time::Instant::now(); let r = self.0.cut(a, l); println!("LAB  cut {a:?} {l}: {r:?} {:?}", t.elapsed()); r }
    fn whole(&mut self, s: u8, o: &std::path::Path) -> Result<()> { let t = std::time::Instant::now(); let r = self.0.whole(s, o); println!("LAB  whole step {s}: {r:?} {:?}", t.elapsed()); r }
}
fn main() {
    let stop = || false;
    for f in std::env::args().skip(1) {
        let p = std::path::Path::new(&f);
        let mov = f.ends_with(".mov");
        #[cfg(windows)]
        let e = { let _ = mov; compress::video_windows::System::new(p, &stop) };
        #[cfg(target_os = "macos")]
        let e = compress::video_mac::System::new(p, mov, &stop);
        #[cfg(any(windows, target_os = "macos"))]
        {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            let out = std::env::current_dir().unwrap().join("out").join(format!("{name}.part"));
            std::fs::create_dir_all(out.parent().unwrap()).unwrap();
            let r = e.and_then(|e| run(&mut Loud(Box::new(e)), &out, &stop));
            println!("LAB {name}: {r:?}, {} -> {:?} bytes", std::fs::metadata(p).unwrap().len(), std::fs::metadata(&out).map(|m| m.len()).ok());
            if matches!(r, Ok(true)) { let _ = std::fs::rename(&out, out.with_extension("")); }
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        { let _ = (p, mov, &stop); let _ = run; }
    }
}
