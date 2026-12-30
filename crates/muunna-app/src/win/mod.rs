//! Windows: WinUI 3 window, native dialogs and right-click menu.

mod dialogs;
mod menu;
mod short;
mod window;

use crate::Start;
use muunna_app::model::{Goal, Mode};
use muunna_app::{inbox, quiet, text, update};
use std::path::PathBuf;
use std::sync::mpsc::channel;
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows::Win32::Globalization::GetUserDefaultLocaleName;
use windows::Win32::System::Threading::{CreateEventW, CreateMutexW, INFINITE, SetEvent, WaitForSingleObject};
use windows::core::w;

/// Tells the open window that files are waiting for it, so that it never has to look for them.
#[derive(Clone, Copy)]
struct Bell(isize);

impl Bell {
    fn new() -> Bell {
        // SAFETY: the handle is kept open on purpose until the process ends.
        Bell(unsafe { CreateEventW(None, false, false, w!("Local\\MuunnaInbox")) }.map_or(0, |h| h.0 as isize))
    }

    fn ring(self) {
        // SAFETY: the handle stays open.
        let _ = unsafe { SetEvent(HANDLE(self.0 as _)) };
    }

    /// Waits for the next ring; `false` if there is nothing to wait for.
    fn wait(self) -> bool {
        // SAFETY: the handle stays open.
        self.0 != 0 && unsafe { WaitForSingleObject(HANDLE(self.0 as _), INFINITE) }.0 == 0
    }
}

pub fn main(start: Start) {
    let mut name = [0u16; 85];
    // SAFETY: the buffer has the documented maximum length.
    let n = unsafe { GetUserDefaultLocaleName(&mut name) };
    text::set_language(&String::from_utf16_lossy(&name[..(n.max(1) - 1) as usize]));
    match start {
        Start::Quiet(goal, files) => work(files, goal),
        Start::Menu(on) => {
            let r = if on { menu::register() } else { menu::unregister() };
            std::process::exit(i32::from(r.is_err()));
        }
        // The switch of the window may be off: then it stays off.
        Start::Refresh => std::process::exit(i32::from(menu::registered() && menu::register().is_err())),
        Start::Update => {}
        Start::ShortMenu(on) => std::process::exit(short::main(on)),
        Start::Window(files, mode) => window(&files, mode),
    }
}

/// Work from the right-click menu, which gets a window of its own if it lasts.
fn work(files: Vec<PathBuf>, goal: Goal) {
    let busy = update::busy();
    let (lasts, asked) = channel();
    let work = std::thread::spawn(move || quiet::run(files, goal, move |m, rx| drop(lasts.send((m, rx)))));
    // Nothing comes when the work ends early.
    let window = asked.recv().ok().map(|w| window::run(Some(w)));
    // Closed before the end, the window leaves the work to go on; what went wrong is then told like without one.
    let seen = window.is_some() && work.is_finished();
    let told = work.join().ok().flatten().filter(|_| !seen);
    drop(busy);
    match window {
        Some(reopen) => update::leave(reopen),
        None => update::start_background(),
    }
    if let Some((title, list)) = told {
        let lines: Vec<String> = list
            .iter()
            .take(10)
            .map(|(f, e)| format!("{}\n{e}", f.file_name().unwrap_or(f.as_os_str()).to_string_lossy()))
            .collect();
        dialogs::error(title, &lines.join("\n\n"));
        std::process::exit(1);
    }
}

/// One window for all: later starts pass their files to it.
fn window(files: &[PathBuf], mode: Mode) {
    // SAFETY: the handle is kept open on purpose until the process ends.
    let first = unsafe { CreateMutexW(None, false, w!("Local\\MuunnaWindow")).is_ok() && GetLastError() != ERROR_ALREADY_EXISTS };
    if !files.is_empty() || !first {
        let _ = inbox::send(files, mode);
        Bell::new().ring();
    }
    if first {
        let busy = update::busy();
        let reopen = window::run(None);
        drop(busy);
        update::leave(reopen);
    }
}
