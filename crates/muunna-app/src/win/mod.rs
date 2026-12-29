//! Windows: WinUI 3 window, native dialogs and right-click menu.

mod dialogs;
mod menu;
mod short;
mod window;

use crate::Start;
use muunna_app::model::Mode;
use muunna_app::{inbox, model, text, update};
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
        Start::Quiet(goal, files) if model::needs_window(&files, goal) => window(&files, Mode::Compress),
        Start::Quiet(goal, files) => {
            let busy = update::busy();
            let told = model::quietly(&files, goal);
            drop(busy);
            update::start_background();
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
        Start::Menu(on) => {
            let r = if on { menu::register() } else { menu::unregister() };
            std::process::exit(i32::from(r.is_err()));
        }
        // The switch of the window may be off: then it stays off.
        Start::Refresh => std::process::exit(i32::from(menu::registered() && menu::register().is_err())),
        Start::Update => {}
        Start::ShortMenu(on) => std::process::exit(short::main(on)),
        Start::Window(files) => window(&files, Mode::Convert),
    }
}

/// One window for all: later starts pass their files to it.
fn window(files: &[std::path::PathBuf], mode: Mode) {
    // SAFETY: the handle is kept open on purpose until the process ends.
    let first = unsafe { CreateMutexW(None, false, w!("Local\\MuunnaWindow")).is_ok() && GetLastError() != ERROR_ALREADY_EXISTS };
    if !files.is_empty() || !first {
        let _ = inbox::send(files, mode);
        Bell::new().ring();
    }
    if first {
        let busy = update::busy();
        let reopen = window::run();
        drop(busy);
        update::leave(reopen);
    }
}
