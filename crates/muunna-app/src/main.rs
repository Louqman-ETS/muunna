#![cfg_attr(windows, windows_subsystem = "windows")]

use muunna_app::model::{Goal, Mode};
use muunna_core::Format;
use std::path::PathBuf;

#[cfg(target_os = "macos")]
mod mac;
#[cfg(windows)]
mod win;

/// How the app was started.
enum Start {
    /// `Muunna [files]` or `Muunna --merge files`: open the window.
    Window(Vec<PathBuf>, #[cfg_attr(not(windows), allow(dead_code))] Mode),
    /// `Muunna --convert pdf files` or `--compress files`: from the right-click menu, without a window unless it lasts.
    Quiet(Goal, Vec<PathBuf>),
    /// `Muunna --register` and `--unregister`: right-click menu of File Explorer.
    #[cfg_attr(not(windows), allow(dead_code))]
    Menu(bool),
    /// `Muunna --refresh`: after an update, brings the menu up to date if it is wanted.
    #[cfg_attr(not(windows), allow(dead_code))]
    Refresh,
    /// `Muunna --update`: looks for a new version, without any window.
    Update,
    /// `Muunna --short-menu` and `--no-short-menu`: short right-click menu of Windows 11.
    #[cfg_attr(not(windows), allow(dead_code))]
    ShortMenu(bool),
}

fn parse() -> Option<Start> {
    let mut args = std::env::args_os().skip(1).peekable();
    let first = args.peek().and_then(|a| a.to_str()).unwrap_or("").to_string();
    match first.as_str() {
        "--convert" => {
            args.next();
            let to = Format::from_ext(args.next()?.to_str()?)?;
            Some(Start::Quiet(Goal::To(to), args.map(PathBuf::from).collect()))
        }
        "--compress" => Some(Start::Quiet(Goal::Lighter, args.skip(1).map(PathBuf::from).collect())),
        "--merge" => Some(Start::Window(args.skip(1).map(PathBuf::from).collect(), Mode::Merge)),
        "--register" => Some(Start::Menu(true)),
        "--refresh" => Some(Start::Refresh),
        "--update" => Some(Start::Update),
        "--unregister" => Some(Start::Menu(false)),
        "--short-menu" => Some(Start::ShortMenu(true)),
        "--no-short-menu" => Some(Start::ShortMenu(false)),
        _ => Some(Start::Window(args.map(PathBuf::from).filter(|p| !p.to_string_lossy().starts_with("-psn")).collect(), Mode::Convert)),
    }
}

fn main() {
    let Some(start) = parse() else { std::process::exit(2) };
    if matches!(start, Start::Update) {
        return muunna_app::update::background();
    }
    #[cfg(windows)]
    win::main(start);
    #[cfg(target_os = "macos")]
    mac::main(start);
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        // No window here, but the rest runs, which is enough for the tests.
        match start {
            Start::Quiet(goal, files) => {
                let told = muunna_app::quiet::run(files, goal, |_, _| {});
                for (f, e) in told.iter().flat_map(|t| &t.1) {
                    eprintln!("{}: {e}", f.display());
                }
                std::process::exit(i32::from(told.is_some()));
            }
            Start::Window(..) | Start::Menu(_) | Start::ShortMenu(_) | Start::Refresh | Start::Update => {
                eprintln!("The Muunna window exists on macOS and Windows. Use the `muunna` command here.");
                std::process::exit(2);
            }
        }
    }
}
