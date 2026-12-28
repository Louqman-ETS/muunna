//! Windows: WinUI 3 window, native dialogs and right-click menu.

mod dialogs;
mod menu;
mod window;

use crate::Start;
use kimia_app::{inbox, model, text};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
use windows::Win32::Globalization::GetUserDefaultLocaleName;
use windows::Win32::System::Threading::CreateMutexW;
use windows::core::w;

pub fn main(start: Start) {
    let mut name = [0u16; 85];
    // SAFETY: the buffer has the documented maximum length.
    let n = unsafe { GetUserDefaultLocaleName(&mut name) };
    text::set_language(&String::from_utf16_lossy(&name[..(n.max(1) - 1) as usize]));
    match start {
        Start::Quiet(to, files) => {
            let failed = model::convert_quietly(&files, to);
            if !failed.is_empty() {
                let lines: Vec<String> = failed
                    .iter()
                    .take(10)
                    .map(|(f, e)| format!("{}\n{e}", f.file_name().unwrap_or(f.as_os_str()).to_string_lossy()))
                    .collect();
                dialogs::error(text::failed_title(), &lines.join("\n\n"));
                std::process::exit(1);
            }
        }
        Start::Menu(on) => {
            let r = if on { menu::register() } else { menu::unregister() };
            std::process::exit(i32::from(r.is_err()));
        }
        Start::Window(files) => {
            // One window for all: later starts pass their files to it.
            // SAFETY: the handle is kept open on purpose until the process ends.
            let first = unsafe { CreateMutexW(None, false, w!("Local\\KimiaWindow")).is_ok() && GetLastError() != ERROR_ALREADY_EXISTS };
            if !files.is_empty() || !first {
                let _ = inbox::send(&files);
            }
            if first {
                window::run();
            }
        }
    }
}
