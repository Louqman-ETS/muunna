//! The window, made of WinUI 3 controls: it follows the theme, accent colour and text size of Windows.

use super::{Bell, dialogs, menu};
use muunna_app::ffmpeg::{self, Action, Setup, Way};
use muunna_app::model::{Event, Mode, Model, Status};
use muunna_app::update::{self, State, Trouble};
use muunna_app::{inbox, text};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::UI::ViewManagement::UISettings;
use windows_reactor::*;

#[derive(Clone)]
enum Msg {
    Add(Vec<PathBuf>),
    PickFiles,
    PickFolder,
    Beside,
    FolderPicked(Vec<PathBuf>),
    Remove(u64),
    Clear,
    Mode(Option<usize>),
    Target(Option<usize>),
    Shift(u64, isize),
    Arrange(Vec<u64>),
    Start,
    /// Where to put the merged file; nothing if the user changed their mind.
    Merge(Option<PathBuf>),
    Stop,
    Events(Vec<Event>),
    Reveal(PathBuf),
    RightClick(bool),
    Mail(bool),
    Updates(bool),
    Turn(bool),
    Check,
    Update(Result<State, Trouble>),
    Restart,
    OpenFile(PathBuf),
    Ffmpeg(Action),
    /// Whether the user agrees to install it.
    Setup(bool),
    SetupDone(Result<(), ffmpeg::Trouble>),
}

struct Main {
    model: Model,
    right_click: bool,
    bell: Bell,
    icon: Option<String>,
    /// Of the window when it opens.
    width: f64,
    events: Option<Events>,
    update: State,
    trouble: Option<Trouble>,
    /// The page of the updates is shown, and GitHub is being asked.
    updates: bool,
    asking: bool,
    /// Whether to install FFmpeg is being asked, and how it would be.
    ask_setup: bool,
    way: Way,
}

/// Just wide enough for the bar at the bottom, whose words grow with the text size of Windows (1 to 2.25):
/// Windows may open a wider one partly outside of a small screen.
fn first_width() -> f64 {
    let text = UISettings::new().and_then(|s| s.TextScaleFactor()).unwrap_or(1.0);
    450.0 + 150.0 * text.clamp(1.0, 2.25)
}

/// Rows drawn at most.
const MOST_SHOWN: usize = 300;

/// The user asked to restart into the new version.
static REOPEN: AtomicBool = AtomicBool::new(false);

type Events = Arc<Mutex<Receiver<Event>>>;

/// Waits for news of the batch, then gathers what follows closely: a thousand small files
/// must not redraw the window a thousand times.
fn next(events: &Events) -> Msg {
    let rx = events.lock().unwrap_or_else(|e| e.into_inner());
    let mut list = Vec::new();
    if let Ok(e) = rx.recv() {
        list.push(e);
        std::thread::sleep(Duration::from_millis(30));
        list.extend(rx.try_iter());
    }
    Msg::Events(list)
}

/// Returns whether the app must open again.
pub fn run() -> bool {
    if let Err(e) = App::run_component::<Main>(()) {
        dialogs::error("Muunna", &e.message());
    }
    REOPEN.load(Ordering::Relaxed)
}

impl Main {
    /// Waits, without using the processor, for files handed over by other processes.
    fn watch(&self, context: &ComponentContext<Self>) {
        let bell = self.bell;
        context.spawn_background(move |_| Msg::Mail(bell.wait()));
    }

    fn listen(&self, context: &ComponentContext<Self>) {
        if let Some(e) = self.events.clone() {
            context.spawn_background(move |_| next(&e));
        }
    }
}

impl Component for Main {
    type Input = ();
    type Message = Msg;

    fn create(_: &(), context: &ComponentContext<Self>) -> Self {
        // Before reading the inbox: files that arrive in between ring the bell.
        let bell = Bell::new();
        let icon = std::env::current_exe().ok().map(|e| e.with_file_name("muunna.ico")).filter(|i| i.exists()).map(|i| i.display().to_string());
        let mut model = Model::new();
        let (files, mode) = inbox::receive();
        model.receive(files, mode);
        let mut right_click = menu::registered();
        // First start: the menu entry is what makes the app handy, and one switch removes it.
        let seen = muunna_app::model::config_dir().map(|d| d.join("menu.txt"));
        if let Some(seen) = seen.filter(|s| !s.exists()) {
            right_click = menu::register().is_ok();
            let _ = seen.parent().map(std::fs::create_dir_all);
            let _ = std::fs::write(seen, "1");
        }
        let m = Main {
            model,
            right_click,
            bell,
            icon,
            width: first_width(),
            events: None,
            update: update::state(),
            trouble: None,
            updates: false,
            asking: false,
            ask_setup: false,
            way: Way::Page,
        };
        if m.update != State::Off {
            context.spawn_background(|_| Msg::Update(update::check(false)));
        }
        // Loading the fonts early makes the first PDF as quick as the next ones.
        std::thread::spawn(muunna_core::doc::pdf_write::warm_up);
        m.watch(context);
        m
    }

    fn update(&mut self, msg: Msg, context: &ComponentContext<Self>) {
        match msg {
            Msg::Add(files) => self.model.add(files),
            Msg::PickFiles => {
                let owner = dialogs::owner();
                context.spawn_background(move |_| Msg::Add(dialogs::open(owner, false)));
            }
            Msg::PickFolder => {
                let owner = dialogs::owner();
                context.spawn_background(move |_| Msg::FolderPicked(dialogs::open(owner, true)));
            }
            Msg::Beside => self.model.set_folder(None),
            Msg::FolderPicked(f) => {
                if let Some(f) = f.into_iter().next() {
                    self.model.set_folder(Some(f));
                }
            }
            Msg::Remove(id) => self.model.remove(id),
            Msg::Clear => self.model.clear(),
            Msg::Mode(i) => {
                if let Some(m) = i.and_then(|i| Mode::ALL.get(i)) {
                    self.model.set_mode(*m);
                }
            }
            Msg::Target(i) => {
                if let Some(t) = i.and_then(|i| self.model.choices.get(i)).map(|c| c.0) {
                    self.model.choose(t);
                }
            }
            Msg::Shift(id, by) => self.model.shift(id, by),
            Msg::Arrange(ids) => self.model.arrange(&ids),
            Msg::Start if self.model.mode == Mode::Merge => {
                if let Some((name, to)) = self.model.merged_name().zip(self.model.target) {
                    let owner = dialogs::owner();
                    context.spawn_background(move |_| Msg::Merge(dialogs::save(owner, &name, text::format(to))));
                }
            }
            Msg::Merge(None) => {}
            Msg::Merge(Some(out)) => {
                let (tx, rx) = channel();
                self.model.merge(out, move |e| drop(tx.send(e)));
                self.events = self.model.running.then(|| Arc::new(Mutex::new(rx)));
                self.listen(context);
            }
            Msg::Start => {
                let (tx, rx) = channel();
                self.model.start(move |e| drop(tx.send(e)));
                self.events = self.model.running.then(|| Arc::new(Mutex::new(rx)));
                self.listen(context);
            }
            Msg::Stop => self.model.stop(),
            Msg::Events(list) => {
                for e in list {
                    self.model.apply(e);
                }
                if !self.model.running {
                    self.events = None;
                }
                self.listen(context);
            }
            Msg::Reveal(p) => dialogs::reveal(&p),
            Msg::RightClick(on) => {
                let ok = if on { menu::register() } else { menu::unregister() }.is_ok();
                self.right_click = if ok { on } else { menu::registered() };
            }
            Msg::Updates(on) => {
                self.updates = on;
                self.trouble = None;
            }
            Msg::Turn(on) => {
                self.update = update::turn(on);
                self.trouble = None;
                if on {
                    self.asking = true;
                    context.spawn_background(|_| Msg::Update(update::check(true)));
                }
            }
            Msg::Check => {
                self.asking = true;
                self.trouble = None;
                context.spawn_background(|_| Msg::Update(update::check(true)));
            }
            Msg::Update(r) => {
                self.asking = false;
                self.update = update::state();
                // Only told to someone who asked: a computer without Internet is not news.
                self.trouble = r.err().filter(|_| self.updates);
            }
            Msg::Restart => {
                REOPEN.store(true, Ordering::Relaxed);
                let _ = context.close_window();
            }
            Msg::OpenFile(p) => dialogs::launch(p.as_os_str()),
            Msg::Setup(yes) => {
                self.ask_setup = false;
                if yes && self.way == Way::Page {
                    self.open_ffmpeg_page();
                } else if yes && let Some(cancel) = self.model.begin_setup() {
                    context.spawn_background(move |_| Msg::SetupDone(ffmpeg::install(&cancel)));
                }
            }
            Msg::SetupDone(r) => {
                self.model.end_setup(r);
                self.refresh_menu();
            }
            Msg::Ffmpeg(Action::Install) => {
                self.way = ffmpeg::way();
                self.ask_setup = true;
            }
            Msg::Ffmpeg(Action::Stop) => self.model.stop_setup(),
            Msg::Ffmpeg(Action::OpenPage) => self.open_ffmpeg_page(),
            Msg::Ffmpeg(Action::LookAgain) => {
                self.model.look_for_ffmpeg();
                self.refresh_menu();
            }
            Msg::Mail(more) => {
                let (files, mode) = inbox::receive();
                // A second start without files only brings the window to the front.
                let _ = context.activate_window();
                self.model.receive(files, mode);
                if more {
                    self.watch(context);
                }
            }
        }
        self.model.catch_up();
    }

    fn view(&self, _: &(), context: &mut ViewContext<Self>) -> View {
        let mut visuals = WindowVisuals::new().backdrop(SystemBackdrop::Mica).client_size(self.width, 520.0);
        if let Some(icon) = &self.icon {
            visuals = visuals.icon(icon.as_str());
        }
        context.window_visuals(visuals);
        // The title bar of Windows itself: one drawn by the app is measured again at every step of a
        // move, which makes the window trail behind a fast mouse.
        context.window_title("Muunna");
        let page: View = if self.updates {
            self.update_page(context)
        } else if self.model.items.is_empty() {
            self.empty(context)
        } else {
            self.list(context)
        };
        let body: View = match self.news(context).filter(|_| !self.updates && !self.model.running) {
            Some(news) => Grid::new()
                .rows([GridLength::Auto, GridLength::STAR])
                .row_spacing(12.0)
                .children((news, Border::new().grid_row(1).content(page)))
                .into(),
            None => page,
        };
        Border::new()
            .padding(Thickness::uniform(20.0))
            .drop_policy(DragDropPolicy::new().storage_items(DragDropAction::new(DragDropOperation::Copy).caption(text::convert())))
            .on_drop(context.callback(|d: DroppedData| match d {
                DroppedData::StorageItems(i) => Msg::Add(i.into_iter().map(|i| PathBuf::from(i.path)).collect()),
                _ => Msg::Add(Vec::new()),
            }))
            .background(Color::transparent())
            .content(body)
            .content_dialog(self.setup_dialog(context))
    }
}

impl Main {
    /// A line at the top once a version is waiting.
    fn news(&self, context: &mut ViewContext<Self>) -> Option<View> {
        let (act, label) = match &self.update {
            State::Off | State::UpToDate => return None,
            State::Ready(_) => (Msg::Restart, text::restart()),
            State::ByHand(_, file) => (Msg::OpenFile(file.clone()), text::open_file()),
        };
        let line = Grid::new().columns([GridLength::STAR, GridLength::Auto]).column_spacing(12.0).children((
            TextBlock::new().text(text::update_state(&self.update)).text_wrapping(TextWrapping::Wrap).vertical_alignment(VerticalAlignment::Center),
            Button::new().grid_column(1).on_click(context.message(act)).content(label),
        ));
        Some(
            Border::new()
                .background(ThemeBrush::CardBackground)
                .border_brush(ThemeBrush::CardStroke)
                .border_thickness(Thickness::uniform(1.0))
                .corner_radius(CornerRadius::uniform(4.0))
                .padding(Thickness::xy(12.0, 8.0))
                .content(line)
                .into(),
        )
    }

    fn open_ffmpeg_page(&mut self) {
        dialogs::launch(ffmpeg::PAGE.as_ref());
        self.model.setup = Setup::Page;
    }

    /// The right-click menu lists what this computer can do: more, once FFmpeg is there.
    fn refresh_menu(&self) {
        if self.right_click && self.model.setup == Setup::Offered {
            let _ = menu::register();
        }
    }

    /// Nothing is downloaded before the answer.
    fn setup_dialog(&self, context: &mut ViewContext<Self>) -> ContentDialog {
        let way = self.way;
        ContentDialog::new()
            .is_open(self.ask_setup)
            .title(text::ffmpeg_title())
            .content(TextBlock::new().text(text::ffmpeg_ask(way)).text_wrapping(TextWrapping::Wrap))
            .primary_button_text(if way == Way::Page { text::ffmpeg_page() } else { text::install() })
            .close_button_text(text::cancel())
            .on_closed(context.callback(|r| Msg::Setup(r == ContentDialogResult::Primary)))
    }

    /// What FFmpeg is and how to get it, under the first file that needs it.
    fn setup(&self, context: &mut ViewContext<Self>) -> View {
        let say = |s: &str| TextBlock::new().text(s).font_size(12.0).text_wrapping(TextWrapping::Wrap);
        let setup = &self.model.setup;
        let mut v: Vec<View> = vec![say(text::ffmpeg_what()).into()];
        if let Some(s) = text::ffmpeg_setup(setup) {
            let line = say(&s);
            v.push(if matches!(setup, Setup::Failed(_)) { line.foreground(ThemeBrush::SystemCritical) } else { line }.into());
        }
        if *setup == Setup::Installing {
            v.push(ProgressBar::new().is_indeterminate(true).into());
        }
        let row: Vec<View> = setup
            .actions()
            .iter()
            .map(|a| {
                let act = context.message(Msg::Ffmpeg(*a));
                match a {
                    Action::OpenPage => HyperlinkButton::new().on_click(act).content(text::ffmpeg_action(*a)).into(),
                    _ => Button::new().on_click(act).content(text::ffmpeg_action(*a)).into(),
                }
            })
            .collect();
        v.push(StackPanel::new().orientation(Orientation::Horizontal).spacing(8.0).children(row).into());
        StackPanel::new().spacing(8.0).margin(Thickness::new(0.0, 8.0, 0.0, 0.0)).children(v).into()
    }

    fn update_page(&self, context: &mut ViewContext<Self>) -> View {
        let say = |s: &str| TextBlock::new().text(s).text_wrapping(TextWrapping::Wrap);
        let mut v: Vec<View> = vec![say(text::updates()).font_size(20.0).font_weight(FontWeight::SEMI_BOLD).into()];
        v.push(say(&text::update_state(&self.update)).opacity(0.7).into());
        v.push(say(text::updates_what()).into());
        let switch = ToggleSwitch::new()
            .is_enabled(!self.asking)
            .is_on(self.update != State::Off)
            .on_content(text::turned_on())
            .off_content(text::turned_off())
            .on_toggled(context.callback(Msg::Turn));
        v.push(switch.into());
        if self.update != State::Off {
            let check = Button::new()
                .is_enabled(!self.asking)
                .on_click(context.message(Msg::Check))
                .content(if self.asking { text::checking() } else { text::check_now() });
            let mut row: Vec<View> = vec![check.into()];
            if matches!(self.update, State::Ready(_)) {
                row.insert(0, Button::new().style(ButtonStyle::Accent).on_click(context.message(Msg::Restart)).content(text::restart()).into());
            }
            v.push(StackPanel::new().orientation(Orientation::Horizontal).spacing(8.0).children(row).into());
        }
        if let Some(t) = &self.trouble {
            v.push(say(&text::update_trouble(t)).foreground(ThemeBrush::SystemCritical).into());
        }
        Grid::new()
            .rows([GridLength::STAR, GridLength::Auto])
            .children((
                ScrollViewer::new().content(StackPanel::new().spacing(12.0).children(v)),
                Button::new().grid_row(1).on_click(context.message(Msg::Updates(false))).content(text::back()),
            ))
            .into()
    }

    fn empty(&self, context: &mut ViewContext<Self>) -> View {
        let center = StackPanel::new()
            .spacing(10.0)
            .horizontal_alignment(HorizontalAlignment::Center)
            .vertical_alignment(VerticalAlignment::Center)
            .children((
                FontIcon::new().glyph("\u{E8E5}").font_size(40.0).foreground(ThemeBrush::AccentText),
                TextBlock::new()
                    .text(text::drop_here())
                    .font_size(20.0)
                    .font_weight(FontWeight::SEMI_BOLD)
                    .horizontal_alignment(HorizontalAlignment::Center),
                TextBlock::new()
                    .text(text::drop_hint())
                    .opacity(0.7)
                    .text_wrapping(TextWrapping::Wrap)
                    .horizontal_alignment(HorizontalAlignment::Center),
                Button::new()
                    .style(ButtonStyle::Accent)
                    .margin(Thickness::new(0.0, 10.0, 0.0, 0.0))
                    .horizontal_alignment(HorizontalAlignment::Center)
                    .on_click(context.message(Msg::PickFiles))
                    .content(text::choose_files()),
            ));
        Grid::new()
            .rows([GridLength::STAR, GridLength::Auto])
            .children((
                Border::new()
                    .background(ThemeBrush::CardBackground)
                    .border_brush(ThemeBrush::CardStroke)
                    .border_thickness(Thickness::uniform(1.0))
                    .corner_radius(CornerRadius::uniform(8.0))
                    .content(center),
                ToggleSwitch::new()
                    .grid_row(1)
                    // The short menu is a package: it is removed with the app, not with this switch.
                    .is_enabled(!menu::short())
                    .margin(Thickness::new(0.0, 12.0, 0.0, 0.0))
                    .is_on(self.right_click)
                    .on_content(text::right_click())
                    .off_content(text::right_click())
                    .on_toggled(context.callback(Msg::RightClick)),
                HyperlinkButton::new()
                    .grid_row(1)
                    .horizontal_alignment(HorizontalAlignment::Right)
                    .vertical_alignment(VerticalAlignment::Bottom)
                    .on_click(context.message(Msg::Updates(true)))
                    .content(text::updates()),
            ))
            .into()
    }

    /// Up and down, beside the mouse: for the keyboard, and for those who cannot drag.
    fn moves(&self, at: usize, context: &mut ViewContext<Self>) -> View {
        let id = self.model.items[at].id;
        let one = |by: isize, glyph: &str, name: &str, context: &mut ViewContext<Self>| {
            Button::new()
                .style(ButtonStyle::Subtle)
                .is_enabled(at.checked_add_signed(by).is_some_and(|t| t < self.model.items.len()))
                .automation_name(name)
                .on_click(context.message(Msg::Shift(id, by)))
                .content(FontIcon::new().glyph(glyph).font_size(12.0))
        };
        let up = one(-1, "\u{E70E}", text::move_up(), context);
        let down = one(1, "\u{E70D}", text::move_down(), context);
        StackPanel::new().orientation(Orientation::Horizontal).children((up, down)).into()
    }

    fn row(&self, at: usize, setup: bool, context: &mut ViewContext<Self>) -> Border {
        let item = &self.model.items[at];
        let merge = self.model.mode == Mode::Merge;
        let failed = matches!(item.status, Status::Failed(_) | Status::NeedsFfmpeg);
        let action: View = match &item.status {
            Status::Running => ProgressRing::new().is_active(true).width(18.0).height(18.0).into(),
            Status::Done(_) | Status::Lighter(..) => {
                let first = item.result().map(PathBuf::from).unwrap_or_default();
                HyperlinkButton::new().on_click(context.message(Msg::Reveal(first))).content(text::show_result()).into()
            }
            _ if self.model.running => Border::new().into(),
            _ => Button::new()
                .style(ButtonStyle::Subtle)
                .on_click(context.message(Msg::Remove(item.id)))
                .content(FontIcon::new().glyph("\u{E711}").font_size(12.0))
                .into(),
        };
        let mut note = TextBlock::new().text(self.model.note(item)).font_size(12.0).text_trimming(TextTrimming::CharacterEllipsis);
        note = if failed { note.foreground(ThemeBrush::SystemCritical) } else { note.opacity(0.7) };
        let name = if merge { format!("{}. {}", at + 1, item.name()) } else { item.name() };
        let moves: View = if merge && !self.model.running { self.moves(at, context) } else { Border::new().into() };
        let setup: View = if setup { self.setup(context) } else { Border::new().into() };
        Border::new()
            .background(ThemeBrush::CardBackground)
            .border_brush(ThemeBrush::CardStroke)
            .border_thickness(Thickness::uniform(1.0))
            .corner_radius(CornerRadius::uniform(4.0))
            .padding(Thickness::xy(12.0, 8.0))
            .content(Grid::new().rows([GridLength::Auto, GridLength::Auto]).columns([GridLength::STAR, GridLength::Auto, GridLength::Auto]).column_spacing(8.0).children((
                StackPanel::new().children((
                    TextBlock::new().text(name).text_trimming(TextTrimming::CharacterEllipsis),
                    note,
                )),
                Border::new().grid_column(1).vertical_alignment(VerticalAlignment::Center).content(moves),
                Border::new().grid_column(2).vertical_alignment(VerticalAlignment::Center).content(action),
                Border::new().grid_row(1).grid_column_span(3).content(setup),
            )))
    }

    /// The files, in a list where the mouse changes the order when it matters.
    fn files(&self, context: &mut ViewContext<Self>) -> View {
        // Very long lists stay fluid: the rest is summed up in the line above.
        let shown = self.model.items.len().min(MOST_SHOWN);
        if self.model.mode == Mode::Merge && self.model.items.len() == shown {
            let items: Vec<DataItem> = (0..shown).map(|i| DataItem::new(self.model.items[i].id.to_string(), self.model.items[i].name()).content(self.row(i, false, context))).collect();
            return ListView::new()
                // The list keeps room around its rows, which the other lists do not have.
                .margin(Thickness::new(-16.0, 0.0, -12.0, 0.0))
                .selection_mode(ListViewSelectionMode::None)
                .can_drag_items(!self.model.running)
                .can_reorder_items(!self.model.running)
                .allow_drop(!self.model.running)
                .on_reordered(context.callback(|keys: Vec<Key>| Msg::Arrange(keys.iter().filter_map(|k| k.as_str()?.parse().ok()).collect())))
                .items(items)
                .into();
        }
        let ffmpeg = self.model.ffmpeg_row();
        let rows: Vec<KeyedView> = (0..shown).map(|i| keyed(self.model.items[i].id.to_string(), self.row(i, ffmpeg == Some(i), context))).collect();
        ScrollViewer::new().content(StackPanel::new().spacing(4.0).keyed_children(rows)).into()
    }

    fn list(&self, context: &mut ViewContext<Self>) -> View {
        let m = &self.model;
        let files = self.files(context);
        let head = if m.finished() { m.summary() } else { text::count(m.items.len()) };
        let top = Grid::new().columns([GridLength::STAR, GridLength::Auto, GridLength::Auto]).column_spacing(8.0).children((
            TextBlock::new().text(head).font_weight(FontWeight::SEMI_BOLD).vertical_alignment(VerticalAlignment::Center),
            Button::new().grid_column(1).is_enabled(!m.running).on_click(context.message(Msg::PickFiles)).content(text::add_files()),
            Button::new().grid_column(2).is_enabled(!m.running).on_click(context.message(Msg::Clear)).content(text::clear()),
        ));

        let labels: Vec<String> = m.choices.iter().map(|c| text::format(c.0).to_string()).collect();
        let selected = m.choices.iter().position(|c| Some(c.0) == m.target);
        let folder: View = if m.mode == Mode::Merge {
            // Asked with the name, when the file is made.
            Border::new().into()
        } else {
            let name = m.folder_name();
            let whole = m.folder.as_ref().map_or_else(|| name.clone(), |f| f.display().to_string());
            DropDownButton::new()
                .is_enabled(!m.running)
                .automation_name(&name)
                .content(TextBlock::new().text(name).text_trimming(TextTrimming::CharacterEllipsis))
                .menu(Menu::new(
                    [MenuItem::item("beside", text::beside()), MenuItem::item("folder", text::choose_folder())],
                    context.callback(|k: Key| if k == Key::from("folder") { Msg::PickFolder } else { Msg::Beside }),
                ))
                .tooltip(whole)
        };
        let act: View = if m.running {
            Button::new().on_click(context.message(Msg::Stop)).content(text::cancel()).into()
        } else {
            Button::new()
                .style(ButtonStyle::Accent)
                .is_enabled(m.can_start())
                .on_click(context.message(Msg::Start))
                .content(m.mode.verb())
                .into()
        };
        let modes: Vec<String> = Mode::ALL.iter().map(|m| m.label().to_string()).collect();
        // Compressing keeps the format: nothing to choose then.
        let formats: View = if m.mode != Mode::Compress {
            ComboBox::new()
                .min_width(130.0)
                .is_enabled(!m.running && !labels.is_empty())
                .placeholder_text(if m.mode == Mode::Merge { text::no_merge() } else { text::no_common() })
                .items_source(labels)
                .selected_index(selected)
                .on_selection_changed(context.callback(Msg::Target))
                .into()
        } else {
            Border::new().into()
        };
        let choices = Grid::new()
            .columns([GridLength::Auto, GridLength::Auto, GridLength::STAR])
            .column_spacing(8.0)
            .children((
                ComboBox::new()
                    .is_enabled(!m.running)
                    .items_source(modes)
                    .selected_index(Mode::ALL.iter().position(|o| *o == m.mode))
                    .on_selection_changed(context.callback(Msg::Mode)),
                Border::new().grid_column(1).content(formats),
                Border::new().grid_column(2).content(folder),
            ));
        // The button takes its room first: whatever the words beside it, it is never cut off.
        let bar = Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .column_spacing(8.0)
            .children((choices, Border::new().grid_column(1).content(act)));
        let (done, total) = m.progress();
        let mut foot: Vec<View> = Vec::new();
        if m.running {
            foot.push(ProgressBar::new().maximum(total.max(1) as f64).value(done as f64).into());
        } else if m.approximate() {
            foot.push(TextBlock::new().text(text::approximate()).font_size(12.0).opacity(0.7).into());
        } else if m.mode == Mode::Merge && !m.finished() {
            foot.push(TextBlock::new().text(text::merge_hint()).font_size(12.0).opacity(0.7).into());
        }
        foot.push(bar.into());
        Grid::new()
            .rows([GridLength::Auto, GridLength::STAR, GridLength::Auto])
            .row_spacing(12.0)
            .children((
                top,
                Border::new().grid_row(1).content(files),
                StackPanel::new().grid_row(2).spacing(8.0).children(foot),
            ))
            .into()
    }
}
