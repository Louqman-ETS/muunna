//! "Convert" in the short right-click menu of Windows 11.
//!
//! Explorer loads this library in a helper process. It only draws the menu: the work is done by
//! `Muunna.exe`, so a damaged file can never disturb Explorer.
#![cfg(windows)]
#![allow(non_snake_case)]

use muunna_app::text;
use muunna_core::{Format, Menu, menu};
use std::sync::Mutex;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, AtomicU32, AtomicUsize, Ordering};
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::GetUserDefaultLocaleName;
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows::Win32::UI::Shell::*;
use windows::core::*;

/// Named in `packaging/windows/AppxManifest.xml`.
const CLSID: GUID = GUID::from_u128(0x323af80a_6b66_4b3b_af77_0b44adfa3629);

static MODULE: AtomicIsize = AtomicIsize::new(0);
/// Objects alive: the library may only be unloaded without any.
static OBJECTS: AtomicU32 = AtomicU32::new(0);

struct Alive;

impl Alive {
    fn new() -> Alive {
        OBJECTS.fetch_add(1, Ordering::Relaxed);
        Alive
    }
}

impl Drop for Alive {
    fn drop(&mut self) {
        OBJECTS.fetch_sub(1, Ordering::Relaxed);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Entry {
    Root,
    To(Format),
    Lighter,
    Merge,
    Separator,
    More,
}

#[implement(IExplorerCommand)]
struct Command {
    entry: Entry,
    /// What the sub-menu of the root is made of, read when the state is asked.
    offer: Mutex<Menu>,
    _alive: Alive,
}

impl Command {
    fn new(entry: Entry) -> IExplorerCommand {
        Command { entry, offer: Mutex::default(), _alive: Alive::new() }.into()
    }
}

fn copy(s: &str) -> Result<PWSTR> {
    // SAFETY: Explorer frees the copy, as the interface requires.
    unsafe { SHStrDupW(&HSTRING::from(s)) }
}

fn files(items: Ref<IShellItemArray>) -> Vec<PathBuf> {
    let Some(items) = items.as_ref() else { return Vec::new() };
    let mut out = Vec::new();
    // SAFETY: plain calls on a valid array; each name is freed after its copy.
    unsafe {
        for i in 0..items.GetCount().unwrap_or(0).min(1000) {
            if let Ok(n) = items.GetItemAt(i).and_then(|i| i.GetDisplayName(SIGDN_FILESYSPATH)) {
                if let Ok(s) = n.to_string() {
                    out.push(PathBuf::from(s));
                }
                CoTaskMemFree(Some(n.0 as _));
            }
        }
    }
    out
}

/// `Muunna.exe`, beside this library.
fn app() -> Option<PathBuf> {
    let mut b = [0u16; 1024];
    // SAFETY: the handle was given by Windows when the library was loaded.
    let n = unsafe { GetModuleFileNameW(Some(HMODULE(MODULE.load(Ordering::Relaxed) as _)), &mut b) } as usize;
    let p = PathBuf::from(String::from_utf16_lossy(&b[..n]));
    Some(p.parent()?.join("Muunna.exe"))
}

impl IExplorerCommand_Impl for Command_Impl {
    fn GetTitle(&self, _: Ref<IShellItemArray>) -> Result<PWSTR> {
        copy(match self.entry {
            Entry::Root => text::convert(),
            Entry::To(f) => text::format(f),
            Entry::Lighter => text::compress(),
            Entry::Merge => text::merge(),
            Entry::More => text::more(),
            Entry::Separator => "",
        })
    }

    fn GetIcon(&self, _: Ref<IShellItemArray>) -> Result<PWSTR> {
        match (self.entry, app()) {
            (Entry::Root, Some(a)) => copy(&format!("{},0", a.display())),
            _ => Err(E_NOTIMPL.into()),
        }
    }

    fn GetToolTip(&self, _: Ref<IShellItemArray>) -> Result<PWSTR> {
        Err(E_NOTIMPL.into())
    }

    fn GetCanonicalName(&self) -> Result<GUID> {
        Ok(GUID::zeroed())
    }

    fn GetState(&self, items: Ref<IShellItemArray>, _: BOOL) -> Result<u32> {
        if self.entry != Entry::Root {
            return Ok(ECS_ENABLED.0 as u32);
        }
        let offer = menu(&files(items));
        let show = !offer.is_empty();
        *self.offer.lock().unwrap_or_else(|e| e.into_inner()) = offer;
        Ok(if show { ECS_ENABLED.0 } else { ECS_HIDDEN.0 } as u32)
    }

    fn Invoke(&self, items: Ref<IShellItemArray>, _: Ref<IBindCtx>) -> Result<()> {
        let app = app().ok_or(E_FAIL)?;
        let mut c = std::process::Command::new(app);
        match self.entry {
            Entry::To(f) => {
                c.args(["--convert", f.ext()]);
            }
            Entry::Lighter => {
                c.arg("--compress");
            }
            Entry::Merge => {
                c.arg("--merge");
            }
            Entry::More => {}
            Entry::Root | Entry::Separator => return Ok(()),
        }
        c.args(files(items)).spawn().map_err(|_| Error::from(E_FAIL))?;
        Ok(())
    }

    fn GetFlags(&self) -> Result<u32> {
        Ok(match self.entry {
            Entry::Root => ECF_HASSUBCOMMANDS.0,
            Entry::Separator => ECF_ISSEPARATOR.0,
            _ => ECF_DEFAULT.0,
        } as u32)
    }

    fn EnumSubCommands(&self) -> Result<IEnumExplorerCommand> {
        if self.entry != Entry::Root {
            return Err(E_NOTIMPL.into());
        }
        let offer = self.offer.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let mut list: Vec<Entry> = offer.formats.into_iter().map(Entry::To).collect();
        if !list.is_empty() {
            list.push(Entry::Separator);
        }
        if offer.lighter {
            list.push(Entry::Lighter);
        }
        if offer.merge {
            list.push(Entry::Merge);
        }
        list.push(Entry::More);
        Ok(List { list, at: AtomicUsize::new(0), _alive: Alive::new() }.into())
    }
}

#[implement(IEnumExplorerCommand)]
struct List {
    list: Vec<Entry>,
    at: AtomicUsize,
    _alive: Alive,
}

impl IEnumExplorerCommand_Impl for List_Impl {
    fn Next(&self, count: u32, out: *mut Option<IExplorerCommand>, fetched: *mut u32) -> HRESULT {
        let mut n = 0;
        while n < count
            && let Some(e) = self.list.get(self.at.load(Ordering::Relaxed))
        {
            // SAFETY: the caller gives room for `count` pointers.
            unsafe { out.add(n as usize).write(Some(Command::new(*e))) };
            self.at.fetch_add(1, Ordering::Relaxed);
            n += 1;
        }
        if !fetched.is_null() {
            // SAFETY: checked just above.
            unsafe { fetched.write(n) };
        }
        if n == count { S_OK } else { S_FALSE }
    }

    fn Skip(&self, count: u32) -> Result<()> {
        self.at.fetch_add(count as usize, Ordering::Relaxed);
        Ok(())
    }

    fn Reset(&self) -> Result<()> {
        self.at.store(0, Ordering::Relaxed);
        Ok(())
    }

    fn Clone(&self) -> Result<IEnumExplorerCommand> {
        Ok(List { list: self.list.clone(), at: AtomicUsize::new(self.at.load(Ordering::Relaxed)), _alive: Alive::new() }.into())
    }
}

#[implement(IClassFactory)]
struct Factory(Alive);

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(&self, outer: Ref<IUnknown>, iid: *const GUID, out: *mut *mut c_void) -> Result<()> {
        if !outer.is_null() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        // SAFETY: COM gives valid pointers.
        unsafe { Command::new(Entry::Root).query(iid, out).ok() }
    }

    fn LockServer(&self, lock: BOOL) -> Result<()> {
        if lock.as_bool() { OBJECTS.fetch_add(1, Ordering::Relaxed) } else { OBJECTS.fetch_sub(1, Ordering::Relaxed) };
        Ok(())
    }
}

/// SAFETY: called by Windows with valid arguments.
#[unsafe(no_mangle)]
unsafe extern "system" fn DllMain(module: HMODULE, reason: u32, _: *mut c_void) -> BOOL {
    if reason == 1 {
        MODULE.store(module.0 as isize, Ordering::Relaxed);
    }
    TRUE
}

/// SAFETY: called by COM with valid pointers.
#[unsafe(no_mangle)]
unsafe extern "system" fn DllGetClassObject(class: *const GUID, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    let mut name = [0u16; 85];
    unsafe {
        let n = GetUserDefaultLocaleName(&mut name);
        text::set_language(&String::from_utf16_lossy(&name[..(n.max(1) - 1) as usize]));
        if *class != CLSID {
            return CLASS_E_CLASSNOTAVAILABLE;
        }
        let f: IClassFactory = Factory(Alive::new()).into();
        f.query(iid, out)
    }
}

#[unsafe(no_mangle)]
extern "system" fn DllCanUnloadNow() -> HRESULT {
    if OBJECTS.load(Ordering::Relaxed) == 0 { S_OK } else { S_FALSE }
}
