use std::path::Path;
#[cfg(windows)]
fn rename_new(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")] unsafe extern "system" { fn MoveFileW(a: *const u16, b: *const u16) -> i32; }
    let from = std::fs::canonicalize(from).map_err(|e| { println!("   canonicalize: {e}"); e })?;
    let to = from.with_file_name(to.file_name().unwrap());
    let w = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
    if unsafe { MoveFileW(w(&from).as_ptr(), w(&to).as_ptr()) } != 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}
#[cfg(target_os = "macos")]
fn rename_new(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    unsafe extern "C" { fn renameatx_np(a: i32, f: *const i8, b: i32, t: *const i8, flags: u32) -> i32; }
    let c = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes()).unwrap();
    let (a, b) = (c(from), c(to));
    if unsafe { renameatx_np(-2, a.as_ptr().cast(), -2, b.as_ptr().cast(), 4) } == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}
fn main() {
    for d in std::env::args().skip(1) {
        let d = Path::new(&d);
        let (a, b) = (d.join(".x.part"), d.join("x.txt"));
        let _ = std::fs::remove_file(&b);
        if let Err(e) = std::fs::write(&a, "one") { println!("RESULT {} cannot write: {e}", d.display()); continue; }
        let free = rename_new(&a, &b);
        let plain = if free.is_err() { std::fs::rename(&a, &b) } else { Ok(()) };
        std::fs::write(&a, "two").unwrap();
        let taken = rename_new(&a, &b);
        println!("RESULT {} | free name: {free:?} | plain rename: {plain:?} | taken name: {taken:?} kind {:?}", d.display(), taken.as_ref().err().map(|e| e.kind()));
        let _ = std::fs::remove_file(&a);
    }
}
