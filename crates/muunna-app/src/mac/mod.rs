//! macOS: AppKit window, services and requests from the Finder extension.

mod window;

use crate::Start;
use muunna_app::model::{Event, Goal, Mode, Model};
use muunna_app::{quiet, text, update};
use muunna_core::Format;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::cell::{Cell, OnceCell, RefCell};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use window::Window;

pub fn main(start: Start) {
    let mtm = MainThreadMarker::new().expect("main thread");
    let lang = NSLocale::preferredLanguages().firstObject().map(|l| l.to_string()).unwrap_or_default();
    text::set_language(&lang);
    let app = NSApplication::sharedApplication(mtm);
    let files = match start {
        Start::Quiet(goal, files) => {
            if let Some((title, list)) = quiet::run(files, goal, |_, _| {}) {
                alert(title, &list, mtm);
                std::process::exit(1);
            }
            return;
        }
        // The Finder menu is an extension turned on in System Settings, not something to install.
        Start::Menu(_) | Start::ShortMenu(_) | Start::Refresh | Start::Update => return,
        Start::Window(f, _) => f,
    };
    let delegate = Delegate::new(files, mtm);
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    app.run();
}

fn delegate() -> Option<Retained<Delegate>> {
    let app = NSApplication::sharedApplication(MainThreadMarker::new()?);
    app.delegate()?.downcast::<Delegate>().ok()
}

/// The newer `activate` only exists since macOS 14.
fn to_front(app: &NSApplication) {
    #[allow(deprecated)]
    app.activateIgnoringOtherApps(true);
}

fn alert(title: &str, list: &[(PathBuf, String)], mtm: MainThreadMarker) {
    let lines: Vec<String> =
        list.iter().take(10).map(|(f, e)| format!("{}\n{e}", f.file_name().unwrap_or(f.as_os_str()).to_string_lossy())).collect();
    let a = NSAlert::new(mtm);
    a.setAlertStyle(NSAlertStyle::Warning);
    a.setMessageText(&NSString::from_str(title));
    a.setInformativeText(&NSString::from_str(&lines.join("\n\n")));
    to_front(&NSApplication::sharedApplication(mtm));
    a.runModal();
}

/// What the Finder extension asks for: `muunna://convert?to=pdf&file=…`, `muunna://compress?file=…`
/// `muunna://merge?file=…` or `muunna://open?file=…`.
struct Request {
    goal: Option<Goal>,
    merge: bool,
    files: Vec<PathBuf>,
}

fn request(url: &NSURL) -> Option<Request> {
    if url.isFileURL() {
        return Some(Request { goal: None, merge: false, files: vec![PathBuf::from(url.path()?.to_string())] });
    }
    let parts = NSURLComponents::componentsWithURL_resolvingAgainstBaseURL(url, false)?;
    let host = parts.host()?.to_string();
    let mut r = Request { goal: (host == "compress").then_some(Goal::Lighter), merge: host == "merge", files: Vec::new() };
    for q in parts.queryItems()?.iter() {
        let value = q.value()?.to_string();
        match q.name().to_string().as_str() {
            "to" => r.goal = Some(Goal::To(Format::from_ext(&value)?)),
            // Any program can open such an address, so it can only name existing local files,
            // and a conversion never replaces or removes anything.
            "file" => r.files.extend(Some(PathBuf::from(value)).filter(|p| p.is_absolute() && p.is_file())),
            _ => {}
        }
    }
    (!r.files.is_empty()).then_some(r)
}

pub struct Ivars {
    files: Cell<Vec<PathBuf>>,
    window: OnceCell<Retained<Window>>,
    /// Conversions started from the Finder and not finished yet.
    quiet: Cell<usize>,
    /// Windows of those that last, with their number.
    works: RefCell<Vec<(usize, Retained<Window>)>>,
    started: Cell<usize>,
    asked: Cell<bool>,
    /// Held while the window is open.
    busy: Cell<Option<update::Busy>>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and `Delegate` does not implement `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "MuunnaDelegate"]
    #[ivars = Ivars]
    pub struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl NSApplicationDelegate for Delegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_finish_launching(&self, _: &NSNotification) {
            let app = NSApplication::sharedApplication(self.mtm());
            app.setMainMenu(Some(&main_menu(self.mtm())));
            // SAFETY: the provider implements the message named in Info.plist.
            unsafe { app.setServicesProvider(Some(self)) };
            // Started by the Finder for a conversion: no window.
            if !self.ivars().asked.get() {
                self.show(self.ivars().files.take());
            }
        }

        #[unsafe(method(application:openURLs:))]
        fn open_urls(&self, _: &NSApplication, urls: &NSArray<NSURL>) {
            let mut open = Vec::new();
            for r in urls.iter().filter_map(|u| request(&u)) {
                match r.goal {
                    _ if r.merge => {
                        self.ivars().asked.set(true);
                        self.show(Vec::new());
                        if let Some(w) = self.ivars().window.get() {
                            w.receive(r.files, Mode::Merge);
                        }
                    }
                    Some(goal) => self.work(r.files, goal),
                    None => open.extend(r.files),
                }
            }
            if !open.is_empty() {
                self.ivars().asked.set(true);
                self.show(open);
            }
        }

        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn reopen(&self, _: &NSApplication, _: bool) -> bool {
            self.show(Vec::new());
            true
        }

        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn quit_with_window(&self, _: &NSApplication) -> bool {
            self.ivars().quiet.get() == 0
        }

        #[unsafe(method(applicationWillTerminate:))]
        fn will_terminate(&self, _: &NSNotification) {
            if self.ivars().window.get().is_some() {
                drop(self.ivars().busy.take());
                update::leave(window::reopen());
            } else {
                update::start_background();
            }
        }
    }

    impl Delegate {
        /// "Convert with Muunna…" in the Services menu.
        #[unsafe(method(convertFiles:userData:error:))]
        fn service(&self, board: &NSPasteboard, _: &NSString, _: *mut *mut NSString) {
            self.ivars().asked.set(true);
            self.show(window::files(board));
        }
    }
);

impl Delegate {
    fn new(files: Vec<PathBuf>, mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars {
            files: Cell::new(files),
            window: OnceCell::new(),
            quiet: Cell::new(0),
            works: RefCell::default(),
            started: Cell::new(0),
            asked: Cell::new(false),
            busy: Cell::new(None),
        });
        // SAFETY: the signature of `init` is right.
        unsafe { msg_send![super(this), init] }
    }

    fn show(&self, files: Vec<PathBuf>) {
        let mtm = self.mtm();
        let app = NSApplication::sharedApplication(mtm);
        // The app only takes a place in the Dock once it has something to show.
        app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
        let w = self.ivars().window.get_or_init(|| {
            self.ivars().busy.set(Some(update::busy()));
            Window::new(mtm)
        });
        w.add(files);
        w.present();
        to_front(&app);
    }

    /// Work from the Finder menu, which gets a window of its own if it lasts.
    fn work(&self, files: Vec<PathBuf>, goal: Goal) {
        let iv = self.ivars();
        iv.asked.set(true);
        iv.quiet.set(iv.quiet.get() + 1);
        let number = iv.started.get();
        iv.started.set(number + 1);
        std::thread::spawn(move || {
            let busy = update::busy();
            let told = quiet::run(files, goal, move |m, rx| {
                dispatch2::DispatchQueue::main().exec_async(move || {
                    if let Some(d) = delegate() {
                        d.follow(number, m, rx);
                    }
                });
            });
            drop(busy);
            dispatch2::DispatchQueue::main().exec_async(move || {
                let Some(d) = delegate() else { return };
                let iv = d.ivars();
                // A window says it by itself, unless it was closed before the end.
                let seen = iv.works.borrow().iter().any(|w| w.0 == number && w.1.is_open());
                if let Some((title, list)) = told.as_ref().filter(|_| !seen) {
                    alert(title, list, d.mtm());
                }
                let left = iv.quiet.get().saturating_sub(1);
                iv.quiet.set(left);
                let open = iv.window.get().is_some_and(|w| w.is_open()) || iv.works.borrow().iter().any(|w| w.1.is_open());
                if left == 0 && !open {
                    NSApplication::sharedApplication(d.mtm()).terminate(None);
                }
            });
        });
    }

    /// Opens a window around work already started.
    fn follow(&self, number: usize, model: Model, events: Receiver<Event>) {
        let (iv, mtm) = (self.ivars(), self.mtm());
        NSApplication::sharedApplication(mtm).setActivationPolicy(NSApplicationActivationPolicy::Regular);
        let w = Window::new(mtm);
        w.follow(model, events);
        // It is the window of the app, unless the user has opened one.
        if iv.window.set(w.clone()).is_ok() {
            iv.busy.set(Some(update::busy()));
        }
        w.appear();
        iv.works.borrow_mut().push((number, w));
    }
}

/// Menu bar with the usual shortcuts.
fn main_menu(mtm: MainThreadMarker) -> Retained<NSMenu> {
    let bar = NSMenu::new(mtm);
    let add = |title: &str, items: &[Option<(&str, objc2::runtime::Sel, &str)>]| {
        let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(title));
        for i in items {
            match i {
                Some((t, action, key)) => {
                    // SAFETY: the actions are standard ones, sent along the responder chain.
                    let item = unsafe {
                        NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &NSString::from_str(t), Some(*action), &NSString::from_str(key))
                    };
                    menu.addItem(&item);
                }
                None => menu.addItem(&NSMenuItem::separatorItem(mtm)),
            }
        }
        let holder = NSMenuItem::new(mtm);
        holder.setSubmenu(Some(&menu));
        bar.addItem(&holder);
    };
    add("Muunna", &[
        Some((text::menu_about(), sel!(orderFrontStandardAboutPanel:), "")),
        Some((text::updates_menu(), sel!(updates:), "")),
        None,
        Some((text::menu_hide(), sel!(hide:), "h")),
        Some((text::menu_quit(), sel!(terminate:), "q")),
    ]);
    add(text::menu_file(), &[Some((text::choose_files(), sel!(pickFiles:), "o")), None, Some((text::menu_close(), sel!(performClose:), "w"))]);
    add(text::menu_window(), &[Some((text::menu_minimize(), sel!(performMiniaturize:), "m"))]);
    bar
}
