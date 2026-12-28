//! The window, made of WinUI 3 controls: it follows the theme, accent colour and text size of Windows.

use super::{Bell, dialogs, menu};
use kimia_app::model::{Event, Model, Status};
use kimia_app::update::{self, State, Trouble};
use kimia_app::{inbox, text};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;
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
    Target(Option<usize>),
    Start,
    Stop,
    Events(Vec<Event>),
    Reveal(PathBuf),
    RightClick(bool),
    Mail(bool),
    Updates(bool),
    MakeKey,
    Key(String),
    Connect,
    Disconnect,
    Check,
    Update(Result<State, Trouble>),
    Restart,
    OpenFile(PathBuf),
}

struct Main {
    model: Model,
    right_click: bool,
    bell: Bell,
    icon: Option<String>,
    events: Option<Events>,
    update: State,
    trouble: Option<Trouble>,
    /// The page of the updates is shown, and GitHub is being asked.
    updates: bool,
    asking: bool,
    key: String,
}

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
        dialogs::error("Kimia", &e.message());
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
        let icon = std::env::current_exe().ok().map(|e| e.with_file_name("kimia.ico")).filter(|i| i.exists()).map(|i| i.display().to_string());
        let mut model = Model::new();
        model.add(inbox::receive());
        let mut right_click = menu::registered();
        // First start: the menu entry is what makes the app handy, and one switch removes it.
        let seen = kimia_app::model::config_dir().map(|d| d.join("menu.txt"));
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
            events: None,
            update: update::state(),
            trouble: None,
            updates: false,
            asking: false,
            key: String::new(),
        };
        if m.update != State::Off {
            context.spawn_background(|_| Msg::Update(update::check(false)));
        }
        // Loading the fonts early makes the first PDF as quick as the next ones.
        std::thread::spawn(kimia_core::doc::pdf_write::warm_up);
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
            Msg::Target(i) => {
                if let Some(t) = i.and_then(|i| self.model.choices.get(i)).map(|c| c.0) {
                    self.model.choose(t);
                }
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
                self.key.clear();
                self.trouble = None;
            }
            Msg::MakeKey => dialogs::launch(update::KEY_PAGE.as_ref()),
            Msg::Key(k) => self.key = k,
            Msg::Connect => {
                let key = std::mem::take(&mut self.key);
                self.asking = true;
                self.trouble = None;
                context.spawn_background(move |_| Msg::Update(update::connect(&key)));
            }
            Msg::Disconnect => {
                update::disconnect();
                self.update = State::Off;
                self.trouble = None;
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
            Msg::Mail(more) => {
                let files = inbox::receive();
                // A second start without files only brings the window to the front.
                let _ = context.activate_window();
                self.model.add(files);
                if more {
                    self.watch(context);
                }
            }
        }
    }

    fn view(&self, _: &(), context: &mut ViewContext<Self>) -> View {
        let mut visuals = WindowVisuals::new().backdrop(SystemBackdrop::Mica).client_size(560.0, 520.0);
        if let Some(icon) = &self.icon {
            visuals = visuals.icon(icon.as_str());
        }
        context.window_visuals(visuals);
        // The title bar of Windows itself: one drawn by the app is measured again at every step of a
        // move, which makes the window trail behind a fast mouse.
        context.window_title("Kimia");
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
            .into()
    }
}

impl Main {
    /// A line at the top once a version is waiting, or when the key has to be renewed.
    fn news(&self, context: &mut ViewContext<Self>) -> Option<View> {
        let (act, label) = match &self.update {
            State::Off | State::UpToDate => return None,
            State::Ready(_) => (Msg::Restart, text::restart()),
            State::ByHand(_, file) => (Msg::OpenFile(file.clone()), text::open_file()),
            State::Refused => (Msg::Updates(true), text::make_key()),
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

    fn update_page(&self, context: &mut ViewContext<Self>) -> View {
        let say = |s: &str| TextBlock::new().text(s).text_wrapping(TextWrapping::Wrap);
        let mut v: Vec<View> = vec![say(text::updates()).font_size(20.0).font_weight(FontWeight::SEMI_BOLD).into()];
        v.push(say(&text::update_state(&self.update)).opacity(0.7).into());
        let left = HorizontalAlignment::Left;
        if matches!(self.update, State::Off | State::Refused) {
            v.push(say(text::updates_why()).into());
            v.push(say(text::updates_step1()).into());
            v.push(Button::new().horizontal_alignment(left).on_click(context.message(Msg::MakeKey)).content(text::make_key()).into());
            v.push(say(text::updates_step2()).into());
            let field = PasswordBox::new()
                .placeholder_text("github_pat_…")
                .is_enabled(!self.asking)
                .password(self.key.as_str())
                .on_password_changed(context.callback(|k: Rc<str>| Msg::Key(k.to_string())));
            v.push(field.into());
            let on = Button::new()
                .style(ButtonStyle::Accent)
                .is_enabled(!self.asking && !self.key.trim().is_empty())
                .on_click(context.message(Msg::Connect))
                .content(if self.asking { text::checking() } else { text::turn_on() });
            v.push(on.horizontal_alignment(left).into());
        } else {
            let check = Button::new()
                .is_enabled(!self.asking)
                .on_click(context.message(Msg::Check))
                .content(if self.asking { text::checking() } else { text::check_now() });
            let off = Button::new().is_enabled(!self.asking).on_click(context.message(Msg::Disconnect)).content(text::turn_off());
            let mut row: Vec<View> = vec![check.into(), off.into()];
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

    fn row(&self, item: &kimia_app::model::Item, context: &mut ViewContext<Self>) -> KeyedView {
        let failed = matches!(item.status, Status::Failed(_));
        let action: View = match &item.status {
            Status::Running => ProgressRing::new().is_active(true).width(18.0).height(18.0).into(),
            Status::Done(files) => {
                let first = files.first().cloned().unwrap_or_default();
                HyperlinkButton::new().on_click(context.message(Msg::Reveal(first))).content(text::show_result()).into()
            }
            _ if self.model.running => Border::new().into(),
            _ => Button::new()
                .style(ButtonStyle::Subtle)
                .on_click(context.message(Msg::Remove(item.id)))
                .content(FontIcon::new().glyph("\u{E711}").font_size(12.0))
                .into(),
        };
        let mut note = TextBlock::new().text(item.note()).font_size(12.0).text_trimming(TextTrimming::CharacterEllipsis);
        note = if failed { note.foreground(ThemeBrush::SystemCritical) } else { note.opacity(0.7) };
        let row = Border::new()
            .background(ThemeBrush::CardBackground)
            .border_brush(ThemeBrush::CardStroke)
            .border_thickness(Thickness::uniform(1.0))
            .corner_radius(CornerRadius::uniform(4.0))
            .padding(Thickness::xy(12.0, 8.0))
            .content(Grid::new().columns([GridLength::STAR, GridLength::Auto]).column_spacing(12.0).children((
                StackPanel::new().children((
                    TextBlock::new().text(item.name()).text_trimming(TextTrimming::CharacterEllipsis),
                    note,
                )),
                Border::new().grid_column(1).vertical_alignment(VerticalAlignment::Center).content(action),
            )));
        keyed(item.id.to_string(), row)
    }

    fn list(&self, context: &mut ViewContext<Self>) -> View {
        let m = &self.model;
        // Very long lists stay fluid: the rest is summed up in the line above.
        let rows: Vec<KeyedView> = m.items.iter().take(300).map(|i| self.row(i, context)).collect();
        let head = if m.finished() { m.summary() } else { text::count(m.items.len()) };
        let top = Grid::new().columns([GridLength::STAR, GridLength::Auto, GridLength::Auto]).column_spacing(8.0).children((
            TextBlock::new().text(head).font_weight(FontWeight::SEMI_BOLD).vertical_alignment(VerticalAlignment::Center),
            Button::new().grid_column(1).is_enabled(!m.running).on_click(context.message(Msg::PickFiles)).content(text::add_files()),
            Button::new().grid_column(2).is_enabled(!m.running).on_click(context.message(Msg::Clear)).content(text::clear()),
        ));

        let labels: Vec<String> = m.choices.iter().map(|c| text::format(c.0).to_string()).collect();
        let selected = m.choices.iter().position(|c| Some(c.0) == m.target);
        let folder = DropDownButton::new().is_enabled(!m.running).content(m.folder_name()).menu(Menu::new(
            [MenuItem::item("beside", text::beside()), MenuItem::item("folder", text::choose_folder())],
            context.callback(|k: Key| if k == Key::from("folder") { Msg::PickFolder } else { Msg::Beside }),
        ));
        let act: View = if m.running {
            Button::new().on_click(context.message(Msg::Stop)).content(text::cancel()).into()
        } else {
            Button::new()
                .style(ButtonStyle::Accent)
                .is_enabled(m.can_start())
                .on_click(context.message(Msg::Start))
                .content(text::convert())
                .into()
        };
        let label = |s: &str| TextBlock::new().text(s).vertical_alignment(VerticalAlignment::Center);
        let bar = Grid::new()
            .columns([GridLength::Auto, GridLength::Auto, GridLength::Auto, GridLength::STAR, GridLength::Auto])
            .column_spacing(8.0)
            .children((
                label(text::convert_to()),
                ComboBox::new()
                    .grid_column(1)
                    .min_width(130.0)
                    .is_enabled(!m.running && !labels.is_empty())
                    .placeholder_text(text::no_common())
                    .items_source(labels)
                    .selected_index(selected)
                    .on_selection_changed(context.callback(Msg::Target)),
                Border::new().grid_column(2).content(folder),
                Border::new().grid_column(4).content(act),
            ));
        let (done, total) = m.progress();
        let mut foot: Vec<View> = Vec::new();
        if m.running {
            foot.push(ProgressBar::new().maximum(total.max(1) as f64).value(done as f64).into());
        } else if m.approximate() {
            foot.push(TextBlock::new().text(text::approximate()).font_size(12.0).opacity(0.7).into());
        }
        foot.push(bar.into());
        Grid::new()
            .rows([GridLength::Auto, GridLength::STAR, GridLength::Auto])
            .row_spacing(12.0)
            .children((
                top,
                ScrollViewer::new().grid_row(1).content(StackPanel::new().spacing(4.0).keyed_children(rows)),
                StackPanel::new().grid_row(2).spacing(8.0).children(foot),
            ))
            .into()
    }
}
