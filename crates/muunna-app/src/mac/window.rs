//! The window, made of standard AppKit controls: it follows the appearance, accent colour
//! and accessibility settings of the Mac.

use muunna_app::ffmpeg::{self, Action, Setup, Way};
use muunna_app::model::{Event, Item, Mode, Model, Status};
use muunna_app::text;
use muunna_app::update::{self, State, Trouble};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_finder_sync::FIFinderSyncController;
use objc2_foundation::*;
use std::cell::{Cell, OnceCell, RefCell};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// The user asked to restart into the new version.
static REOPEN: AtomicBool = AtomicBool::new(false);

pub fn reopen() -> bool {
    REOPEN.load(Ordering::Relaxed)
}

struct Views {
    window: Retained<NSWindow>,
    empty: Retained<NSView>,
    full: Retained<NSView>,
    table: Retained<NSTableView>,
    head: Retained<NSTextField>,
    hint: Retained<NSTextField>,
    modes: Retained<NSPopUpButton>,
    formats: Retained<NSPopUpButton>,
    folder: Retained<NSPopUpButton>,
    bar: Retained<NSProgressIndicator>,
    act: Retained<NSButton>,
    add: Retained<NSButton>,
    clear: Retained<NSButton>,
    /// Only shown when a version is waiting: one for each of the two views.
    news: [Retained<NSButton>; 2],
}

pub struct Ivars {
    model: RefCell<Model>,
    views: OnceCell<Views>,
    /// The row that also explains FFmpeg.
    tall: Cell<Option<isize>>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and `Window` does not implement `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "MuunnaWindow"]
    #[ivars = Ivars]
    pub struct Window;

    unsafe impl NSObjectProtocol for Window {}

    unsafe impl NSTableViewDataSource for Window {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn rows(&self, _: &NSTableView) -> isize {
            self.ivars().model.borrow().items.len() as isize
        }

        #[unsafe(method_id(tableView:pasteboardWriterForRow:))]
        fn dragged(&self, _: &NSTableView, row: isize) -> Option<Retained<ProtocolObject<dyn NSPasteboardWriting>>> {
            let m = self.ivars().model.borrow();
            (m.mode == Mode::Merge && !m.running).then(|| {
                let item = NSPasteboardItem::new();
                item.setString_forType(&ns(&row.to_string()), &ns(ROW));
                ProtocolObject::from_retained(item)
            })
        }

        #[unsafe(method(tableView:validateDrop:proposedRow:proposedDropOperation:))]
        fn over(&self, table: &NSTableView, info: &ProtocolObject<dyn NSDraggingInfo>, row: isize, _: NSTableViewDropOperation) -> NSDragOperation {
            if info.draggingPasteboard().stringForType(&ns(ROW)).is_none() {
                return NSDragOperation::None;
            }
            // Between two files, never on one.
            table.setDropRow_dropOperation(row, NSTableViewDropOperation::Above);
            NSDragOperation::Move
        }

        #[unsafe(method(tableView:acceptDrop:row:dropOperation:))]
        fn moved(&self, _: &NSTableView, info: &ProtocolObject<dyn NSDraggingInfo>, row: isize, _: NSTableViewDropOperation) -> bool {
            self.drop_row(&info.draggingPasteboard(), row).is_some()
        }
    }

    unsafe impl NSControlTextEditingDelegate for Window {}

    // Being the delegate of the window also makes this object answer the menu bar.
    unsafe impl NSWindowDelegate for Window {}

    unsafe impl NSTableViewDelegate for Window {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn cell(&self, _: &NSTableView, column: Option<&NSTableColumn>, row: isize) -> Option<Retained<NSView>> {
            self.cell_at(column, row)
        }

        #[unsafe(method(tableView:heightOfRow:))]
        fn height(&self, _: &NSTableView, row: isize) -> f64 {
            if self.ivars().tall.get() == Some(row) { ROW_HEIGHT + self.setup_view().fittingSize().height + 10.0 } else { ROW_HEIGHT }
        }

        // The explanation takes more lines in a narrower window.
        #[unsafe(method(tableViewColumnDidResize:))]
        fn resized(&self, _: &NSNotification) {
            // Also told while the window is being built.
            let Some(table) = self.ivars().views.get().map(|v| &v.table) else { return };
            if let Some(row) = self.ivars().tall.get().filter(|r| *r < table.numberOfRows()) {
                let rows = NSIndexSet::indexSetWithIndex(row as usize);
                table.noteHeightOfRowsWithIndexesChanged(&rows);
                table.reloadDataForRowIndexes_columnIndexes(&rows, &NSIndexSet::indexSetWithIndex(0));
            }
        }

        #[unsafe(method(tableView:shouldSelectRow:))]
        fn selectable(&self, _: &NSTableView, _: isize) -> bool {
            false
        }
    }

    impl Window {
        #[unsafe(method(pickFiles:))]
        fn pick_files(&self, _: Option<&AnyObject>) {
            let files = self.open_panel(false);
            self.add(files);
        }

        #[unsafe(method(finderMenu:))]
        fn finder_menu(&self, _: Option<&AnyObject>) {
            // SAFETY: plain call on the main thread.
            unsafe { FIFinderSyncController::showExtensionManagementInterface() };
        }

        #[unsafe(method(updates:))]
        fn updates(&self, _: Option<&AnyObject>) {
            self.update_dialog(None);
        }

        #[unsafe(method(news:))]
        fn news(&self, _: Option<&AnyObject>) {
            match update::state() {
                State::Ready(_) if !self.ivars().model.borrow().running => self.restart(),
                State::ByHand(_, file) => {
                    NSWorkspace::sharedWorkspace().openURL(&NSURL::fileURLWithPath(&ns(&file.to_string_lossy())));
                }
                _ => {}
            }
        }

        #[unsafe(method(clearAll:))]
        fn clear_all(&self, _: Option<&AnyObject>) {
            self.ivars().model.borrow_mut().clear();
            self.refresh();
        }

        #[unsafe(method(rowAction:))]
        fn row_action(&self, sender: &NSButton) {
            let row = usize::try_from(sender.tag()).unwrap_or(usize::MAX);
            let hit = self.ivars().model.borrow().items.get(row).map(|i| (i.id, i.status.clone()));
            match hit {
                Some((_, Status::Done(files))) => reveal(&files),
                Some((_, Status::Lighter(file, ..))) => reveal(&[file]),
                Some((id, _)) => {
                    self.ivars().model.borrow_mut().remove(id);
                    self.refresh();
                }
                None => {}
            }
        }

        #[unsafe(method(ffmpeg:))]
        fn ffmpeg(&self, sender: &NSButton) {
            let action = usize::try_from(sender.tag()).ok().and_then(|i| self.ivars().model.borrow().setup.actions().get(i).copied());
            match action {
                Some(Action::Install) => self.ask_setup(),
                Some(Action::Stop) => self.ivars().model.borrow().stop_setup(),
                Some(Action::LookAgain) => self.ivars().model.borrow_mut().look_for_ffmpeg(),
                Some(Action::OpenPage) => self.open_ffmpeg_page(),
                None => {}
            }
            self.refresh();
        }

        #[unsafe(method(rowUp:))]
        fn row_up(&self, sender: &NSButton) {
            self.shift(sender.tag(), -1);
        }

        #[unsafe(method(rowDown:))]
        fn row_down(&self, sender: &NSButton) {
            self.shift(sender.tag(), 1);
        }

        #[unsafe(method(modeChosen:))]
        fn mode_chosen(&self, sender: &NSPopUpButton) {
            if let Some(m) = usize::try_from(sender.indexOfSelectedItem()).ok().and_then(|i| Mode::ALL.get(i)) {
                self.set_mode(*m);
            }
        }

        #[unsafe(method(formatChosen:))]
        fn format_chosen(&self, sender: &NSPopUpButton) {
            let i = usize::try_from(sender.indexOfSelectedItem()).unwrap_or(usize::MAX);
            let mut m = self.ivars().model.borrow_mut();
            if let Some(t) = m.choices.get(i).map(|c| c.0) {
                m.choose(t);
            }
            drop(m);
            self.refresh();
        }

        #[unsafe(method(folderChosen:))]
        fn folder_chosen(&self, sender: &NSPopUpButton) {
            let last = sender.numberOfItems() - 1;
            match sender.indexOfSelectedItem() {
                0 => self.ivars().model.borrow_mut().set_folder(None),
                i if i == last => {
                    if let Some(f) = self.open_panel(true).into_iter().next() {
                        self.ivars().model.borrow_mut().set_folder(Some(f));
                    }
                }
                _ => {}
            }
            self.refresh();
        }

        #[unsafe(method(startOrStop:))]
        fn start_or_stop(&self, _: Option<&AnyObject>) {
            let mut m = self.ivars().model.borrow_mut();
            if m.running {
                m.stop();
                return;
            }
            if m.mode == Mode::Merge {
                let name = m.merged_name();
                drop(m);
                // The dialog lets the window redraw: the model must be free.
                if let Some(out) = name.and_then(|n| self.save_panel(&n)) {
                    let report = self.reporter();
                    self.ivars().model.borrow_mut().merge(out, report);
                }
                self.refresh();
                return;
            }
            m.start(self.reporter());
            drop(m);
            self.refresh();
        }
    }
);

const ROW_HEIGHT: f64 = 44.0;
/// Of the icon of a file, and the room after it.
const ICON: (f64, f64) = (28.0, 10.0);

/// Kind of what is dragged inside the list: the place of a file.
const ROW: &str = "io.github.louqman-ets.muunna.row";

#[derive(Clone, Copy)]
struct MainThreadPointer(*const Window);
// SAFETY: only the main queue reads the pointer.
unsafe impl Send for MainThreadPointer {}
unsafe impl Sync for MainThreadPointer {}

impl MainThreadPointer {
    /// SAFETY: call on the main thread while the window object exists.
    unsafe fn get(&self) -> &Window {
        unsafe { &*self.0 }
    }
}

define_class!(
    // SAFETY: NSView may be subclassed and `DropView` does not implement `Drop`.
    #[unsafe(super(NSVisualEffectView, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "MuunnaDropView"]
    #[ivars = OnceCell<*const Window>]
    struct DropView;

    unsafe impl NSObjectProtocol for DropView {}

    unsafe impl NSDraggingDestination for DropView {
        #[unsafe(method(draggingEntered:))]
        fn entered(&self, _: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            NSDragOperation::Copy
        }

        #[unsafe(method(performDragOperation:))]
        fn dropped(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
            let files = files(&info.draggingPasteboard());
            let some = !files.is_empty();
            if let Some(w) = self.ivars().get().filter(|_| some) {
                // SAFETY: the window object owns this view and lives as long as the app.
                unsafe { &**w }.add(files);
            }
            some
        }
    }
);

/// The files on a pasteboard, whether dropped, copied or sent by a service.
pub fn files(board: &NSPasteboard) -> Vec<PathBuf> {
    use objc2::ClassType;
    let classes = NSArray::from_slice(&[NSURL::class()]);
    // SAFETY: the array holds the class that is read back below.
    let found = unsafe { board.readObjectsForClasses_options(&classes, None) };
    let paths = found.iter().flat_map(|a| a.to_vec()).filter_map(|o| o.downcast::<NSURL>().ok());
    paths.filter(|u| u.isFileURL()).filter_map(|u| Some(PathBuf::from(u.path()?.to_string()))).collect()
}

fn reveal(files: &[PathBuf]) {
    let urls: Vec<_> = files.iter().map(|f| NSURL::fileURLWithPath(&ns(&f.to_string_lossy()))).collect();
    NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&NSArray::from_retained_slice(&urls));
}

fn ns(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}

fn label(s: &str, mtm: MainThreadMarker) -> Retained<NSTextField> {
    let l = NSTextField::labelWithString(&ns(s), mtm);
    l.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
    l.setContentCompressionResistancePriority_forOrientation(250.0, NSLayoutConstraintOrientation::Horizontal);
    l
}

fn small(l: &NSTextField) {
    l.setFont(Some(&NSFont::systemFontOfSize(NSFont::smallSystemFontSize())));
    l.setTextColor(Some(&NSColor::secondaryLabelColor()));
}

fn stack(views: &[&NSView], vertical: bool, spacing: f64, mtm: MainThreadMarker) -> Retained<NSStackView> {
    let s = NSStackView::stackViewWithViews(&NSArray::from_slice(views), mtm);
    if vertical {
        s.setOrientation(NSUserInterfaceLayoutOrientation::Vertical);
    }
    s.setSpacing(spacing);
    s
}

/// Pins `v` inside `to` with the given margins.
fn pin(v: &NSView, to: &NSView, x: f64, top: f64, bottom: f64) {
    v.setTranslatesAutoresizingMaskIntoConstraints(false);
    to.addSubview(v);
    let all = [
        v.leadingAnchor().constraintEqualToAnchor_constant(&to.leadingAnchor(), x),
        v.trailingAnchor().constraintEqualToAnchor_constant(&to.trailingAnchor(), -x),
        v.topAnchor().constraintEqualToAnchor_constant(&to.topAnchor(), top),
        v.bottomAnchor().constraintEqualToAnchor_constant(&to.bottomAnchor(), -bottom),
    ];
    NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&all));
}

impl Window {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars { model: RefCell::new(Model::new()), views: OnceCell::new(), tall: Cell::new(None) });
        // SAFETY: the signature of `init` is right.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        let _ = this.ivars().views.set(this.build());
        this.views().window.setDelegate(Some(ProtocolObject::from_ref(&*this)));
        this.refresh();
        this.ask_updates(|| update::check(false), false);
        // Loading the fonts early makes the first PDF as quick as the next ones.
        std::thread::spawn(muunna_core::doc::pdf_write::warm_up);
        this
    }

    fn restart(&self) {
        REOPEN.store(true, Ordering::Relaxed);
        NSApplication::sharedApplication(self.mtm()).terminate(None);
    }

    /// Asks GitHub on another thread. `tell` shows the answer in the dialog.
    fn ask_updates(&self, ask: impl FnOnce() -> Result<State, Trouble> + Send + 'static, tell: bool) {
        let address = MainThreadPointer(self as *const Window);
        std::thread::spawn(move || {
            let r = ask();
            dispatch2::DispatchQueue::main().exec_async(move || {
                let address = address;
                // SAFETY: the window object lives as long as the app, and this is the main thread.
                let w = unsafe { address.get() };
                w.refresh();
                if tell {
                    w.update_dialog(r.err());
                }
            });
        });
    }

    fn update_dialog(&self, trouble: Option<Trouble>) {
        let mtm = self.mtm();
        let state = update::state();
        let a = NSAlert::new(mtm);
        a.setMessageText(&ns(text::updates()));
        let line = trouble.map_or_else(|| text::update_state(&state), |t| text::update_trouble(&t));
        a.setInformativeText(&ns(&format!("{line}\n\n{}", text::updates_what())));
        a.addButtonWithTitle(&ns(text::back()));
        if state == State::Off {
            a.addButtonWithTitle(&ns(text::turn_on()));
            if a.runModal() == NSAlertSecondButtonReturn {
                update::turn(true);
                self.ask_updates(|| update::check(true), true);
            }
            return;
        }
        a.addButtonWithTitle(&ns(text::check_now()));
        a.addButtonWithTitle(&ns(text::turn_off()));
        match a.runModal() {
            r if r == NSAlertSecondButtonReturn => self.ask_updates(|| update::check(true), true),
            r if r == NSAlertThirdButtonReturn => {
                update::turn(false);
                self.refresh();
            }
            _ => {}
        }
    }

    /// Nothing is downloaded before the answer.
    fn ask_setup(&self) {
        let way = ffmpeg::way();
        let a = NSAlert::new(self.mtm());
        a.setMessageText(&ns(text::ffmpeg_title()));
        a.setInformativeText(&ns(&text::ffmpeg_ask(way)));
        a.addButtonWithTitle(&ns(if way == Way::Page { text::ffmpeg_page() } else { text::install() }));
        a.addButtonWithTitle(&ns(text::cancel()));
        if a.runModal() != NSAlertFirstButtonReturn {
            return;
        }
        if way == Way::Page {
            return self.open_ffmpeg_page();
        }
        let Some(cancel) = self.ivars().model.borrow_mut().begin_setup() else { return };
        let address = MainThreadPointer(self as *const Window);
        std::thread::spawn(move || {
            let r = ffmpeg::install(&cancel);
            dispatch2::DispatchQueue::main().exec_async(move || {
                let address = address;
                // SAFETY: the window object lives as long as the app, and this is the main thread.
                let w = unsafe { address.get() };
                w.ivars().model.borrow_mut().end_setup(r);
                w.refresh();
            });
        });
    }

    fn open_ffmpeg_page(&self) {
        if let Some(page) = NSURL::URLWithString(&ns(ffmpeg::PAGE)) {
            NSWorkspace::sharedWorkspace().openURL(&page);
        }
        self.ivars().model.borrow_mut().setup = Setup::Page;
    }

    pub fn present(&self) {
        self.views().window.makeKeyAndOrderFront(None);
    }

    pub fn add(&self, files: Vec<PathBuf>) {
        self.ivars().model.borrow_mut().add(files);
        self.refresh();
    }

    /// Brings news of the work back to the window, from any thread.
    fn reporter(&self) -> impl Fn(Event) + Send + Sync + 'static {
        let waiting: Arc<Mutex<Vec<Event>>> = Arc::default();
        let address = MainThreadPointer(self as *const Window);
        move |e: Event| {
            let mut w = waiting.lock().unwrap_or_else(|e| e.into_inner());
            w.push(e);
            // One redraw takes everything that arrived since the last one.
            if w.len() == 1 {
                let waiting = waiting.clone();
                let address = address;
                dispatch2::DispatchQueue::main().exec_async(move || {
                    let list = std::mem::take(&mut *waiting.lock().unwrap_or_else(|e| e.into_inner()));
                    // SAFETY: the window object lives as long as the app, and this is the main thread.
                    unsafe { address.get() }.apply(list);
                });
            }
        }
    }

    fn drop_row(&self, board: &NSPasteboard, row: isize) -> Option<()> {
        let from: usize = board.stringForType(&ns(ROW))?.to_string().parse().ok()?;
        let to = usize::try_from(row).ok()?;
        // The place counts the file that is about to leave.
        self.ivars().model.borrow_mut().place(from, if to > from { to - 1 } else { to });
        self.refresh();
        Some(())
    }

    fn shift(&self, row: isize, by: isize) {
        let id = usize::try_from(row).ok().and_then(|r| self.ivars().model.borrow().items.get(r).map(|i| i.id));
        if let Some(id) = id {
            self.ivars().model.borrow_mut().shift(id, by);
            self.refresh();
        }
    }

    /// Files from the Finder menu, with what was chosen there.
    pub fn receive(&self, files: Vec<PathBuf>, mode: Mode) {
        self.ivars().model.borrow_mut().receive(files, Some(mode));
        self.refresh();
    }

    fn set_mode(&self, mode: Mode) {
        self.ivars().model.borrow_mut().set_mode(mode);
        self.refresh();
    }

    fn apply(&self, list: Vec<Event>) {
        for e in list {
            self.ivars().model.borrow_mut().apply(e);
        }
        self.refresh();
    }

    fn views(&self) -> &Views {
        self.ivars().views.get().expect("built with the window")
    }

    fn button(&self, title: &str, action: objc2::runtime::Sel) -> Retained<NSButton> {
        // SAFETY: `self` implements the action and outlives the button.
        unsafe { NSButton::buttonWithTitle_target_action(&ns(title), Some(self), Some(action), self.mtm()) }
    }

    fn popup(&self, action: objc2::runtime::Sel) -> Retained<NSPopUpButton> {
        let mtm = self.mtm();
        let p = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), NSRect::ZERO, false);
        // SAFETY: `self` implements the action and outlives the control.
        unsafe {
            p.setTarget(Some(self));
            p.setAction(Some(action));
        }
        p
    }

    fn build(&self) -> Views {
        let mtm = self.mtm();
        let style = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Miniaturizable
            | NSWindowStyleMask::Resizable
            | NSWindowStyleMask::FullSizeContentView;
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(520.0, 460.0));
        // SAFETY: the window is owned by `Views`, so AppKit must not release it as well.
        let window = unsafe {
            let w = NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), frame, style, NSBackingStoreType::Buffered, false);
            w.setReleasedWhenClosed(false);
            w
        };
        window.setTitle(&ns("Muunna"));
        window.setTitlebarAppearsTransparent(true);
        window.setContentMinSize(NSSize::new(440.0, 320.0));
        window.center();
        window.setFrameAutosaveName(&ns("main"));

        let root = DropView::alloc(mtm).set_ivars(OnceCell::from(self as *const Window));
        // SAFETY: the signature of `initWithFrame:` is right.
        let root: Retained<DropView> = unsafe { msg_send![super(root), initWithFrame: frame] };
        root.setMaterial(NSVisualEffectMaterial::WindowBackground);
        root.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
        // SAFETY: a constant of the system.
        root.registerForDraggedTypes(&NSArray::from_slice(&[unsafe { NSPasteboardTypeFileURL }]));
        window.setContentView(Some(&root));

        // Without files.
        let icon = NSImageView::new(mtm);
        icon.setImage(NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns("arrow.triangle.2.circlepath"), None).as_deref());
        icon.setSymbolConfiguration(Some(&NSImageSymbolConfiguration::configurationWithPointSize_weight(40.0, 0.0)));
        icon.setContentTintColor(Some(&NSColor::controlAccentColor()));
        let title = label(text::drop_here(), mtm);
        title.setFont(Some(&NSFont::boldSystemFontOfSize(18.0)));
        let note = label(text::drop_hint(), mtm);
        note.setTextColor(Some(&NSColor::secondaryLabelColor()));
        let choose = self.button(text::choose_files(), sel!(pickFiles:));
        choose.setKeyEquivalent(&ns("\r"));
        // macOS asks the user to allow the entry in the Finder menu; this opens the right page.
        let finder = self.button(text::allow_right_click(), sel!(finderMenu:));
        finder.setBordered(false);
        finder.setContentTintColor(Some(&NSColor::controlAccentColor()));
        // SAFETY: plain call on the main thread.
        finder.setHidden(unsafe { FIFinderSyncController::isExtensionEnabled() });
        let news = [(); 2].map(|()| self.button("", sel!(news:)));
        let empty = stack(&[&icon, &title, &note, &choose, &finder, &news[0]], true, 12.0, mtm);
        empty.setTranslatesAutoresizingMaskIntoConstraints(false);
        root.addSubview(&empty);
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&[
            empty.centerXAnchor().constraintEqualToAnchor(&root.centerXAnchor()),
            empty.centerYAnchor().constraintEqualToAnchor(&root.centerYAnchor()),
        ]));

        // With files.
        let head = label("", mtm);
        head.setFont(Some(&NSFont::boldSystemFontOfSize(NSFont::systemFontSize())));
        let add = self.button(text::add_files(), sel!(pickFiles:));
        let clear = self.button(text::clear(), sel!(clearAll:));
        let top = stack(&[&head, &NSView::new(mtm), &add, &clear], false, 8.0, mtm);

        let table = NSTableView::new(mtm);
        for (name, width) in [("file", 340.0), ("action", 96.0)] {
            let c = NSTableColumn::initWithIdentifier(NSTableColumn::alloc(mtm), &ns(name));
            c.setWidth(width);
            if name == "action" {
                c.setMinWidth(width);
                c.setMaxWidth(width);
            }
            table.addTableColumn(&c);
        }
        table.registerForDraggedTypes(&NSArray::from_retained_slice(&[ns(ROW)]));
        table.setHeaderView(None);
        table.setRowHeight(ROW_HEIGHT);
        table.setStyle(NSTableViewStyle::Inset);
        table.setUsesAlternatingRowBackgroundColors(false);
        table.setBackgroundColor(&NSColor::clearColor());
        table.setColumnAutoresizingStyle(NSTableViewColumnAutoresizingStyle::FirstColumnOnlyAutoresizingStyle);
        // SAFETY: `self` outlives the table.
        unsafe {
            table.setDataSource(Some(ProtocolObject::from_ref(self)));
            table.setDelegate(Some(ProtocolObject::from_ref(self)));
        }
        let scroll = NSScrollView::new(mtm);
        scroll.setDocumentView(Some(&table));
        scroll.setHasVerticalScroller(true);
        scroll.setDrawsBackground(false);

        let modes = self.popup(sel!(modeChosen:));
        for m in Mode::ALL {
            modes.addItemWithTitle(&ns(m.label()));
        }
        let formats = self.popup(sel!(formatChosen:));
        let folder = self.popup(sel!(folderChosen:));
        let act = self.button(text::convert(), sel!(startOrStop:));
        act.setKeyEquivalent(&ns("\r"));
        let controls = stack(&[&modes, &formats, &folder, &NSView::new(mtm), &act], false, 8.0, mtm);
        let bar = NSProgressIndicator::new(mtm);
        bar.setIndeterminate(false);
        let hint = label("", mtm);
        small(&hint);
        let full = stack(&[&news[1], &top, &scroll, &bar, &hint, &controls], true, 10.0, mtm);
        full.setAlignment(NSLayoutAttribute::Leading);
        pin(&full, &root, 20.0, 40.0, 20.0);
        for v in [&*top as &NSView, &scroll, &bar, &controls] {
            v.widthAnchor().constraintEqualToAnchor(&full.widthAnchor()).setActive(true);
        }
        Views {
            window,
            empty: Retained::into_super(empty),
            full: Retained::into_super(full),
            table,
            head,
            hint,
            modes,
            formats,
            folder,
            bar,
            act,
            add,
            clear,
            news,
        }
    }

    fn refresh(&self) {
        let v = self.views();
        self.ivars().model.borrow_mut().catch_up();
        let m = self.ivars().model.borrow();
        v.empty.setHidden(!m.items.is_empty());
        v.full.setHidden(m.items.is_empty());
        v.head.setStringValue(&ns(&if m.finished() { m.summary() } else { text::count(m.items.len()) }));
        v.add.setEnabled(!m.running);
        v.clear.setEnabled(!m.running);

        v.modes.selectItemAtIndex(Mode::ALL.iter().position(|o| *o == m.mode).unwrap_or(0) as isize);
        v.modes.setEnabled(!m.running);
        // Compressing keeps the format: nothing to choose then.
        v.formats.setHidden(m.mode == Mode::Compress);
        // Asked with the name when files are merged.
        v.folder.setHidden(m.mode == Mode::Merge);
        v.formats.removeAllItems();
        for c in &m.choices {
            v.formats.addItemWithTitle(&ns(text::format(c.0)));
        }
        if let Some(i) = m.choices.iter().position(|c| Some(c.0) == m.target) {
            v.formats.selectItemAtIndex(i as isize);
        } else {
            v.formats.addItemWithTitle(&ns(if m.mode == Mode::Merge { text::no_merge() } else { text::no_common() }));
        }
        v.formats.setEnabled(!m.running && m.target.is_some());

        v.folder.removeAllItems();
        v.folder.addItemWithTitle(&ns(text::beside()));
        if m.folder.is_some() {
            v.folder.addItemWithTitle(&ns(&m.folder_name()));
            v.folder.selectItemAtIndex(1);
        }
        v.folder.addItemWithTitle(&ns(text::choose_folder()));
        v.folder.setEnabled(!m.running);

        let (done, total) = m.progress();
        v.bar.setHidden(!m.running);
        v.bar.setMaxValue(total.max(1) as f64);
        v.bar.setDoubleValue(done as f64);
        let order = m.mode == Mode::Merge && !m.finished();
        v.hint.setHidden(m.running || !(m.approximate() || order));
        v.hint.setStringValue(&ns(if order { text::merge_hint() } else { text::approximate() }));
        v.act.setTitle(&ns(if m.running { text::cancel() } else { m.mode.verb() }));
        v.act.setEnabled(m.running || m.can_start());
        let state = update::state();
        let act = match &state {
            State::Ready(_) => Some(text::restart()),
            State::ByHand(..) => Some(text::open_file()),
            State::Off | State::UpToDate => None,
        };
        for b in &v.news {
            b.setHidden(act.is_none() || m.running);
            b.setTitle(&ns(&format!("{} {}", text::update_state(&state), act.unwrap_or_default())));
        }
        self.ivars().tall.set(m.ffmpeg_row().map(|r| r as isize));
        // The table reads the model again, so it must be free.
        drop(m);
        v.table.sizeToFit();
        v.table.reloadData();
    }

    fn cell_at(&self, column: Option<&NSTableColumn>, row: isize) -> Option<Retained<NSView>> {
        let m = self.ivars().model.borrow();
        let item = m.items.get(usize::try_from(row).ok()?)?;
        let action = column.is_some_and(|c| c.identifier().to_string() == "action");
        let merge = m.mode == Mode::Merge;
        let tall = self.ivars().tall.get() == Some(row);
        let cell = if action { self.action_cell(item, row, m.running, merge.then_some(m.items.len())) } else { self.file_cell(item, &m.note(item), merge.then_some(row + 1)) };
        if !tall {
            return Some(Retained::into_super(cell));
        }
        cell.heightAnchor().constraintEqualToConstant(ROW_HEIGHT).setActive(true);
        // What the row always shows stays at the top, above the explanation.
        let all = if action { stack(&[&cell], true, 0.0, self.mtm()) } else { stack(&[&cell, &self.setup_view()], true, 0.0, self.mtm()) };
        all.setAlignment(if action { NSLayoutAttribute::Trailing } else { NSLayoutAttribute::Leading });
        Some(Retained::into_super(all))
    }

    /// What FFmpeg is and how to get it, under the first file that needs it.
    fn setup_view(&self) -> Retained<NSStackView> {
        let mtm = self.mtm();
        let setup = self.ivars().model.borrow().setup.clone();
        let column = self.views().table.tableColumns().firstObject().map_or(0.0, |c| c.width());
        let left = ICON.0 + ICON.1;
        let say = |s: &str| {
            let l = NSTextField::wrappingLabelWithString(&ns(s), mtm);
            small(&l);
            l.setSelectable(false);
            l.setPreferredMaxLayoutWidth((column - left).max(100.0));
            l
        };
        let all = stack(&[&say(text::ffmpeg_what())], true, 6.0, mtm);
        all.setAlignment(NSLayoutAttribute::Leading);
        all.setEdgeInsets(NSEdgeInsets { top: 0.0, left, bottom: 0.0, right: 0.0 });
        if let Some(s) = text::ffmpeg_setup(&setup) {
            let line = say(&s);
            if matches!(setup, Setup::Failed(_)) {
                line.setTextColor(Some(&NSColor::systemRedColor()));
            }
            all.addArrangedSubview(&line);
        }
        let row = stack(&[], false, 8.0, mtm);
        if setup == Setup::Installing {
            row.addArrangedSubview(&self.spinner());
        }
        for (i, a) in setup.actions().iter().enumerate() {
            let b = self.button(text::ffmpeg_action(*a), sel!(ffmpeg:));
            b.setTag(i as isize);
            b.setControlSize(NSControlSize::Small);
            row.addArrangedSubview(&b);
        }
        all.addArrangedSubview(&row);
        all
    }

    fn spinner(&self) -> Retained<NSProgressIndicator> {
        let p = NSProgressIndicator::new(self.mtm());
        p.setStyle(NSProgressIndicatorStyle::Spinning);
        p.setControlSize(NSControlSize::Small);
        // SAFETY: called on the main thread.
        unsafe { p.startAnimation(None) };
        p
    }

    fn file_cell(&self, item: &Item, note: &str, number: Option<isize>) -> Retained<NSStackView> {
        let mtm = self.mtm();
        let icon = NSImageView::new(mtm);
        icon.setImage(Some(&NSWorkspace::sharedWorkspace().iconForFile(&ns(&item.path.to_string_lossy()))));
        for a in [icon.widthAnchor(), icon.heightAnchor()] {
            a.constraintEqualToConstant(ICON.0).setActive(true);
        }
        let name = label(&number.map_or(item.name(), |n| format!("{n}. {}", item.name())), mtm);
        let note = label(note, mtm);
        small(&note);
        if matches!(item.status, Status::Failed(_) | Status::NeedsFfmpeg) {
            note.setTextColor(Some(&NSColor::systemRedColor()));
        }
        let words = stack(&[&name, &note], true, 1.0, mtm);
        words.setAlignment(NSLayoutAttribute::Leading);
        stack(&[&icon, &words], false, ICON.1, mtm)
    }

    /// `merge` is the number of files when their order matters.
    fn action_cell(&self, item: &Item, row: isize, running: bool, merge: Option<usize>) -> Retained<NSStackView> {
        let mtm = self.mtm();
        let inner: Retained<NSView> = match item.status {
            Status::Running => Retained::into_super(self.spinner()),
            Status::Done(_) | Status::Lighter(..) => {
                let b = self.button(text::show_result(), sel!(rowAction:));
                b.setTag(row);
                b.setControlSize(NSControlSize::Small);
                Retained::into_super(Retained::into_super(b))
            }
            _ if running => NSView::new(mtm),
            _ => {
                let small = |symbol: &str, name: &str, action| {
                    let b = self.button("", action);
                    b.setImage(NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns(symbol), Some(&ns(name))).as_deref());
                    b.setBordered(false);
                    b.setContentTintColor(Some(&NSColor::tertiaryLabelColor()));
                    b.setTag(row);
                    b
                };
                let remove = small("xmark.circle.fill", text::remove(), sel!(rowAction:));
                match merge {
                    Some(n) => {
                        let up = small("chevron.up", text::move_up(), sel!(rowUp:));
                        let down = small("chevron.down", text::move_down(), sel!(rowDown:));
                        up.setEnabled(row > 0);
                        down.setEnabled(row + 1 < n as isize);
                        for b in [&up, &down] {
                            b.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
                        }
                        Retained::into_super(stack(&[&up, &down, &remove], false, 8.0, mtm))
                    }
                    None => Retained::into_super(Retained::into_super(remove)),
                }
            }
        };
        stack(&[&NSView::new(mtm), &inner], false, 0.0, mtm)
    }

    fn save_panel(&self, name: &std::path::Path) -> Option<PathBuf> {
        let p = NSSavePanel::savePanel(self.mtm());
        p.setNameFieldStringValue(&ns(&name.file_name()?.to_string_lossy()));
        p.setDirectoryURL(name.parent().map(|d| NSURL::fileURLWithPath(&ns(&d.to_string_lossy()))).as_deref());
        p.setCanCreateDirectories(true);
        if p.runModal() != NSModalResponseOK {
            return None;
        }
        Some(PathBuf::from(p.URL()?.path()?.to_string()))
    }

    fn open_panel(&self, folder: bool) -> Vec<PathBuf> {
        let p = NSOpenPanel::openPanel(self.mtm());
        p.setCanChooseDirectories(true);
        p.setCanChooseFiles(!folder);
        p.setAllowsMultipleSelection(!folder);
        p.setCanCreateDirectories(folder);
        if p.runModal() != NSModalResponseOK {
            return Vec::new();
        }
        p.URLs().iter().filter_map(|u| Some(PathBuf::from(u.path()?.to_string()))).collect()
    }
}
