//! Standard dialogs of Windows.

use std::path::{Path, PathBuf};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Interface, PCWSTR, Result};

pub fn error(title: &str, message: &str) {
    // SAFETY: both strings outlive the call.
    unsafe {
        MessageBoxW(None, &HSTRING::from(message), &HSTRING::from(title), MB_OK | MB_ICONWARNING | MB_SETFOREGROUND);
    }
}

/// Opens an address or a file with the program chosen by the user.
pub fn launch(what: &std::ffi::OsStr) {
    // SAFETY: the string outlives the call.
    unsafe { ShellExecuteW(None, windows::core::w!("open"), &HSTRING::from(what), None, None, SW_SHOWNORMAL) };
}

/// The window to attach dialogs to.
pub fn owner() -> isize {
    // SAFETY: no preconditions.
    unsafe { GetForegroundWindow().0 as isize }
}

/// Runs on a background thread, so that the window goes on drawing.
pub fn open(owner: isize, folder: bool) -> Vec<PathBuf> {
    let run = || -> Result<Vec<PathBuf>> {
        // SAFETY: COM is started on this thread and every object stays on it.
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok()?;
            let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            let kind = if folder { FOS_PICKFOLDERS } else { FOS_ALLOWMULTISELECT | FOS_FILEMUSTEXIST };
            d.SetOptions(d.GetOptions()? | kind | FOS_FORCEFILESYSTEM)?;
            d.Show(Some(HWND(owner as _)))?;
            let items = d.GetResults()?;
            paths(&items)
        }
    };
    // Closing the dialog is reported as an error: it simply means no file.
    run().unwrap_or_default()
}

/// Asks for the name and the place of a new file. An existing file is never replaced: the engine
/// gives the new one a number, so there is nothing to confirm.
pub fn save(owner: isize, name: &Path, kind: &str) -> Option<PathBuf> {
    let run = || -> Result<Option<PathBuf>> {
        let ext = name.extension().unwrap_or_default().to_string_lossy().into_owned();
        let (label, filter) = (HSTRING::from(kind), HSTRING::from(format!("*.{ext}")));
        // SAFETY: COM is started on this thread, every object stays on it and the strings outlive the calls.
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok()?;
            let d: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
            d.SetOptions((d.GetOptions()? | FOS_FORCEFILESYSTEM) & !FOS_OVERWRITEPROMPT)?;
            d.SetFileTypes(&[Common::COMDLG_FILTERSPEC { pszName: PCWSTR(label.as_ptr()), pszSpec: PCWSTR(filter.as_ptr()) }])?;
            d.SetDefaultExtension(&HSTRING::from(ext))?;
            d.SetFileName(&HSTRING::from(name.file_name().unwrap_or_default()))?;
            if let Some(dir) = name.parent()
                && let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(dir), None)
            {
                d.SetFolder(&item)?;
            }
            d.Show(Some(HWND(owner as _)))?;
            let items: IShellItemArray = SHCreateShellItemArrayFromShellItem(&d.GetResult()?)?;
            Ok(paths(&items)?.pop())
        }
    };
    run().ok().flatten()
}

/// SAFETY: COM must be initialised on this thread.
pub unsafe fn paths(items: &IShellItemArray) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    unsafe {
        for i in 0..items.GetCount()? {
            let name = items.GetItemAt(i)?.GetDisplayName(SIGDN_FILESYSPATH)?;
            out.push(PathBuf::from(name.to_string()?));
            CoTaskMemFree(Some(name.0 as _));
        }
    }
    Ok(out)
}

/// Opens File Explorer with the file selected.
pub fn reveal(path: &Path) {
    let run = || -> Result<()> {
        // SAFETY: the list is freed after its only use.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
            let list = SHGetIDListFromObject(&item.cast::<windows::core::IUnknown>()?)?;
            let r = SHOpenFolderAndSelectItems(list, None, 0);
            CoTaskMemFree(Some(list as _));
            r
        }
    };
    let _ = run();
}
