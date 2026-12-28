//! Finder extension. It runs in the sandbox of macOS, so it converts nothing itself:
//! it draws the menu and passes the request to the app.

#[cfg(target_os = "macos")]
mod mac {
    use muunna_app::text;
    use muunna_core::{Format, menu};
    use objc2::rc::Retained;
    use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
    use objc2_app_kit::{NSMenu, NSMenuItem, NSWorkspace};
    use objc2_finder_sync::{FIFinderSync, FIFinderSyncController, FIFinderSyncProtocol, FIMenuKind};
    use objc2_foundation::*;
    use std::path::PathBuf;

    /// Tag of "Compress"; the formats are numbered from zero, and -1 opens the window.
    const LIGHTER: isize = -2;
    const MERGE: isize = -3;

    define_class!(
        // SAFETY: FIFinderSync is made to be subclassed and `Sync` does not implement `Drop`.
        #[unsafe(super(FIFinderSync, NSObject))]
        #[name = "MuunnaFinderSync"]
        pub struct Sync;

        unsafe impl NSObjectProtocol for Sync {}

        impl Sync {
            #[unsafe(method_id(init))]
            fn init(this: objc2::rc::Allocated<Self>) -> Option<Retained<Self>> {
                let this = this.set_ivars(());
                // SAFETY: the signature of `init` is right.
                let this: Option<Retained<Self>> = unsafe { msg_send![super(this), init] };
                let lang = NSLocale::preferredLanguages().firstObject().map(|l| l.to_string()).unwrap_or_default();
                text::set_language(&lang);
                // The menu is offered everywhere.
                let root = NSURL::fileURLWithPath(&NSString::from_str("/"));
                // SAFETY: called while the extension starts, as documented.
                unsafe { FIFinderSyncController::defaultController().setDirectoryURLs(Some(&NSSet::from_retained_slice(&[root]))) };
                log("ready");
                this
            }

            #[unsafe(method(convertTo:))]
            fn convert_to(&self, item: &NSMenuItem) {
                let files = selection();
                // Finder rebuilds the items on its side and only keeps their tag.
                let to = usize::try_from(item.tag()).ok().and_then(|i| Format::ALL.get(i));
                let url = NSURLComponents::new();
                url.setScheme(Some(&NSString::from_str("muunna")));
                let ask = if item.tag() == LIGHTER {
                    "compress"
                } else if item.tag() == MERGE {
                    "merge"
                } else if to.is_some() {
                    "convert"
                } else {
                    "open"
                };
                url.setHost(Some(&NSString::from_str(ask)));
                let query = |k: &str, v: &str| NSURLQueryItem::queryItemWithName_value(&NSString::from_str(k), Some(&NSString::from_str(v)));
                let mut q: Vec<_> = to.iter().map(|t| query("to", t.ext())).collect();
                q.extend(files.iter().map(|f| query("file", &f.to_string_lossy())));
                url.setQueryItems(Some(&NSArray::from_retained_slice(&q)));
                if let Some(u) = url.URL() {
                    NSWorkspace::sharedWorkspace().openURL(&u);
                }
            }
        }

        unsafe impl FIFinderSyncProtocol for Sync {
            #[unsafe(method_id(menuForMenuKind:))]
            fn menu(&self, kind: FIMenuKind) -> Option<Retained<NSMenu>> {
                build(kind)
            }
        }
    );

    fn build(kind: FIMenuKind) -> Option<Retained<NSMenu>> {
        if kind != FIMenuKind::ContextualMenuForItems {
            return None;
        }
        // SAFETY: Finder may ask from another thread, and waits for the answer. The menu is not shown
        // here: it is copied and sent to Finder, so no other thread ever touches it.
        let mtm = unsafe { MainThreadMarker::new_unchecked() };
        let files = selection();
        let to = menu(&files);
        log(&format!("menu for {} files: {} formats, lighter {}", files.len(), to.formats.len(), to.lighter));
        if to.is_empty() {
            return None;
        }
        let item = |title: &str, tag: isize| {
            // SAFETY: the principal object implements the action.
            let i = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &NSString::from_str(title), Some(sel!(convertTo:)), &NSString::new())
            };
            i.setTag(tag);
            i
        };
        let sub = NSMenu::new(mtm);
        for t in to.formats {
            let tag = Format::ALL.iter().position(|f| *f == t).map_or(-1, |i| i as isize);
            sub.addItem(&item(text::format(t), tag));
        }
        sub.addItem(&NSMenuItem::separatorItem(mtm));
        if to.lighter {
            sub.addItem(&item(text::compress(), LIGHTER));
        }
        if to.merge {
            sub.addItem(&item(text::merge(), MERGE));
        }
        sub.addItem(&item(text::more(), -1));
        let whole = NSMenu::new(mtm);
        let holder = NSMenuItem::new(mtm);
        holder.setTitle(&NSString::from_str(text::convert()));
        holder.setSubmenu(Some(&sub));
        whole.addItem(&holder);
        Some(whole)
    }

    fn selection() -> Vec<PathBuf> {
        // SAFETY: valid inside the callbacks of the extension.
        let urls = unsafe { FIFinderSyncController::defaultController().selectedItemURLs() };
        urls.iter().flat_map(|u| u.to_vec()).filter_map(|u| Some(PathBuf::from(u.path()?.to_string()))).collect()
    }

    /// Visible in Console; only counts, never file names.
    fn log(s: &str) {
        // SAFETY: the format takes one object.
        unsafe { NSLog(&*NSString::from_str("%{public}@"), &*NSString::from_str(s)) };
    }

    unsafe extern "C" {
        fn NSLog(format: *const NSString, ...);
        fn NSExtensionMain(argc: i32, argv: *const *const std::ffi::c_char) -> i32;
    }

    pub fn main() {
        use objc2::ClassType;
        log("start");
        // Registers the class named in Info.plist before the system looks for it.
        let _ = Sync::class();
        let name = c"MuunnaFinder";
        let argv = [name.as_ptr(), std::ptr::null()];
        // SAFETY: the list ends with a null pointer and outlives the call.
        std::process::exit(unsafe { NSExtensionMain(1, argv.as_ptr()) });
    }
}

fn main() {
    #[cfg(target_os = "macos")]
    mac::main();
}
