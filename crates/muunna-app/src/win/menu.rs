//! "Convert" in the right-click menu, for the current user only: no administrator rights needed.
//!
//! These entries are the main menu of Windows 10. Windows 11 shows them under "Show more options";
//! its short menu only accepts signed packages, see `packaging/windows`.

use muunna_app::text;
use muunna_core::compress::offered;
use muunna_core::{Format, merge, targets};
use std::path::PathBuf;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
use windows::core::{HSTRING, PCWSTR, Result};

const CLASSES: &str = "Software\\Classes\\SystemFileAssociations";
const VERB: &str = "shell\\Muunna";
/// Longest list that stays easy to read.
const MOST: usize = 9;

fn set(key: &str, name: Option<&str>, value: &str) -> Result<()> {
    let wide: Vec<u16> = value.encode_utf16().chain([0]).collect();
    let name = name.map(HSTRING::from);
    // SAFETY: the pointers are valid for the length given.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            name.as_ref().map_or(PCWSTR::null(), |n| PCWSTR(n.as_ptr())),
            REG_SZ.0,
            Some(wide.as_ptr().cast()),
            (wide.len() * 2) as u32,
        )
        .ok()
    }
}

fn delete(key: &str) {
    // SAFETY: plain call on a key this app created.
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key));
        let _ = RegDeleteKeyW(HKEY_CURRENT_USER, &HSTRING::from(key));
    }
}

fn changed() {
    // SAFETY: documented call without data.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}

/// Whether `short.rs` has added the short menu of Windows 11, which also shows in the full one.
pub fn short() -> bool {
    std::env::current_exe().is_ok_and(|e| e.with_file_name("short-menu.txt").exists())
}

pub fn register() -> Result<()> {
    if short() {
        return unregister();
    }
    let exe: PathBuf = std::env::current_exe().map_err(|_| windows::core::Error::empty())?;
    let exe = exe.display().to_string();
    unregister()?;
    for f in Format::ALL {
        let to = targets(*f);
        let lighter = offered(*f);
        if to.is_empty() && !lighter {
            continue;
        }
        for ext in f.extensions().iter().filter(|e| !e.contains('.')) {
            let root = format!("{CLASSES}\\.{ext}\\{VERB}");
            set(&root, Some("MUIVerb"), text::convert())?;
            set(&root, Some("Icon"), &format!("\"{exe}\",0"))?;
            set(&root, Some("SubCommands"), "")?;
            // Lets the menu appear for up to a hundred files instead of fifteen.
            set(&root, Some("MultiSelectModel"), "Player")?;
            for (i, (t, _)) in to.iter().take(MOST).enumerate() {
                // Windows sorts the entries by key name.
                let k = format!("{root}\\shell\\{i:02}{}", t.ext());
                set(&k, Some("MUIVerb"), text::format(*t))?;
                set(&k, Some("MultiSelectModel"), "Player")?;
                set(&format!("{k}\\command"), None, &format!("\"{exe}\" --convert {} \"%1\"", t.ext()))?;
            }
            if lighter {
                let k = format!("{root}\\shell\\90lighter");
                set(&k, Some("MUIVerb"), text::compress())?;
                set(&k, Some("MultiSelectModel"), "Player")?;
                // ECF_SEPARATORBEFORE
                set_number(&k, "CommandFlags", 0x20)?;
                set(&format!("{k}\\command"), None, &format!("\"{exe}\" --compress \"%1\""))?;
            }
            // The menu cannot know how many files are selected.
            if !merge::targets(&[*f]).is_empty() {
                let k = format!("{root}\\shell\\91merge");
                set(&k, Some("MUIVerb"), text::merge())?;
                set(&k, Some("MultiSelectModel"), "Player")?;
                set(&format!("{k}\\command"), None, &format!("\"{exe}\" --merge \"%1\""))?;
            }
            let k = format!("{root}\\shell\\99more");
            set(&k, Some("MUIVerb"), text::more())?;
            set(&k, Some("MultiSelectModel"), "Player")?;
            // ECF_SEPARATORBEFORE
            set_number(&k, "CommandFlags", 0x20)?;
            set(&format!("{k}\\command"), None, &format!("\"{exe}\" \"%1\""))?;
        }
    }
    changed();
    Ok(())
}

fn set_number(key: &str, name: &str, value: u32) -> Result<()> {
    // SAFETY: four bytes, as announced.
    unsafe {
        RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name), REG_DWORD.0, Some((&raw const value).cast()), 4).ok()
    }
}

pub fn unregister() -> Result<()> {
    for f in Format::ALL {
        for ext in f.extensions() {
            delete(&format!("{CLASSES}\\.{ext}\\{VERB}"));
        }
    }
    changed();
    Ok(())
}

pub fn registered() -> bool {
    if short() {
        return true;
    }
    let key = HSTRING::from(format!("{CLASSES}\\.pdf\\{VERB}"));
    // SAFETY: only asks whether the value exists.
    unsafe { RegGetValueW(HKEY_CURRENT_USER, &key, windows::core::w!("MUIVerb"), RRF_RT_REG_SZ, None, None, None).is_ok() }
}
