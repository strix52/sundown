//! The state of the window: what it shows, and what the mouse and the keyboard
//! do with it.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use sundown_shared::protocol::*;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::Win32::Graphics::Gdi::{HDC, InvalidateRect};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::Result;

use crate::geometry::{Arrow, Rect, Scroll, neighbour};
use crate::link::{Command, Link, Snapshot};
use crate::page::{self, *};
use crate::paint::{Painter, SCROLLBAR, Scene};
use crate::theme::Theme;
use crate::thumbnail::Image;
use crate::uia;
use crate::window;
use crate::work::{Event, Pick, Reading, WM_EVENTS, Workers};

/// The timer that shows a tooltip.
const TIP: usize = 1;
const TIP_MS: u32 = 500;
/// The timer that paints again after a failure.
const REPAINT: usize = 2;
const REPAINT_MS: u32 = 250;
/// How far one step of the wheel or an arrow key scrolls.
const WHEEL_LINE: f32 = 32.;
const KEY_LINE: f32 = 48.;

struct Thumbnail {
    /// `None` when Windows had no thumbnail for the file.
    image: Option<ID2D1Bitmap>,
    tries: u32,
    at: Instant,
}

impl Thumbnail {
    /// A file can still be copying, so ask again a few times, ever later.
    fn retry(&self) -> bool {
        self.image.is_none()
            && self.tries < 4
            && self.at.elapsed() >= Duration::from_secs(5 * 6u64.pow(self.tries - 1))
    }
}

pub struct App {
    hwnd: HWND,
    workers: Workers,
    events: Receiver<Event>,
    painter: Painter,
    theme: Theme,
    mica: bool,
    /// Pixels per unit, and the size in pixels.
    scale: f32,
    size: (u32, u32),

    now: Snapshot,
    error: Option<String>,
    /// True while a system file dialog is open.
    picking: bool,
    /// How many videos of the folder to show.
    limit: usize,
    /// Commands whose effect does not show yet. Those that ended have a number.
    running: Vec<(Command, Option<u64>)>,
    numbers: Numbers,

    page: Page,
    /// The height of the error above the page.
    top: f32,
    scroll: Scroll,

    /// The current video, large. Only one is kept.
    hero: Option<(PathBuf, Thumbnail)>,
    /// The tiles near the visible part.
    clips: HashMap<PathBuf, Thumbnail>,
    loading: bool,

    mouse: Option<(f32, f32)>,
    hover: Option<Id>,
    pressed: Option<Id>,
    /// Where on the scrollbar thumb the mouse holds it.
    grip: Option<f32>,
    focus: Option<Id>,
    /// True while the user moves the focus with the keyboard.
    keys: bool,
    menu: Option<Menu>,
    /// The text, the place of the mouse, and the width.
    tip: Option<(String, f32, f32, f32)>,
    dropping: bool,
}

impl App {
    pub fn new(hwnd: HWND, workers: Workers, events: Receiver<Event>, scale: f32) -> Result<Self> {
        let theme = Theme::now();
        Ok(Self {
            hwnd,
            workers,
            events,
            painter: Painter::new()?,
            mica: window::dress(hwnd, &theme),
            theme,
            scale,
            size: (0, 0),
            now: Snapshot::default(),
            error: None,
            picking: false,
            limit: CLIPS_FIRST,
            running: Vec::new(),
            numbers: Numbers::default(),
            page: Page::default(),
            top: 0.,
            scroll: Scroll::default(),
            hero: None,
            clips: HashMap::new(),
            loading: false,
            mouse: None,
            hover: None,
            pressed: None,
            grip: None,
            focus: None,
            keys: false,
            menu: None,
            tip: None,
            dropping: false,
        })
    }

    /// Shows the first reading. Without one, a slow drive holds the videos back.
    pub fn open(&mut self, first: Option<Event>) {
        match first {
            Some(Event::Read(reading)) => self.show(reading),
            _ => {
                self.layout();
                self.load_pictures();
            }
        }
        // For screenshots, in driver builds only.
        #[cfg(feature = "driver")]
        if let Some(offset) = std::env::var("SUNDOWN_SCROLL")
            .ok()
            .and_then(|offset| offset.parse().ok())
        {
            self.scroll.to(offset);
            self.load_pictures();
        }
    }

    /// `None` leaves the message to Windows.
    pub fn message(&mut self, message: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        let (low, high) = (lparam.0 as i16, (lparam.0 >> 16) as i16);
        let point = (f32::from(low) / self.scale, f32::from(high) / self.scale);
        match message {
            WM_SIZE if wparam.0 as u32 != SIZE_MINIMIZED => {
                self.resize(low as u16 as u32, high as u16 as u32);
            }
            WM_EVENTS => self.events(),
            WM_MOUSEMOVE => self.mouse_move(point),
            // In UI checks, the real mouse is somewhere else.
            WM_MOUSELEAVE if cfg!(feature = "driver") => {}
            WM_MOUSELEAVE => {
                self.mouse = None;
                self.rehover();
            }
            WM_LBUTTONDOWN => self.press(point),
            WM_LBUTTONUP => self.release(point),
            WM_CAPTURECHANGED => {
                (self.pressed, self.grip) = (None, None);
                self.redraw();
            }
            WM_MOUSEWHEEL => self.wheel(f32::from((wparam.0 >> 16) as i16) / 120.),
            WM_KEYDOWN => {
                let again = lparam.0 & 1 << 30 != 0;
                if !self.key(VIRTUAL_KEY(wparam.0 as u16), again) {
                    return None;
                }
            }
            WM_KILLFOCUS => {
                self.close_menu();
                self.hide_tip();
                self.redraw();
            }
            WM_SETFOCUS => self.redraw(),
            WM_TIMER if wparam.0 == TIP => self.show_tip(),
            WM_TIMER if wparam.0 == REPAINT => {
                let _ = unsafe { KillTimer(Some(self.hwnd), REPAINT) };
                self.redraw();
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED | WM_SYSCOLORCHANGE => {
                self.restyle();
                return None;
            }
            uia::WM_ACTIVATE_CONTROL => {
                if let Some(id) = self.numbered(wparam.0 as i32) {
                    self.activate(id);
                }
            }
            uia::WM_FOCUS_CONTROL => {
                if let Some(id) = self.numbered(wparam.0 as i32) {
                    let _ = unsafe { SetFocus(Some(self.hwnd)) };
                    self.focus_on(id);
                }
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }

    fn redraw(&self) {
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    // --- Look ---

    fn restyle(&mut self) {
        let theme = Theme::now();
        if theme != self.theme {
            self.theme = theme;
            self.mica = window::dress(self.hwnd, &self.theme);
            self.redraw();
        }
    }

    pub fn set_scale(&mut self, scale: f32) {
        self.scale = scale;
        self.close_menu();
        self.resize(self.size.0, self.size.1);
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.size = (width, height);
        self.painter.resize(width, height, self.scale);
        self.close_menu();
        self.hide_tip();
        self.layout();
        self.load_pictures();
    }

    fn width(&self) -> f32 {
        self.size.0 as f32 / self.scale
    }

    fn height(&self) -> f32 {
        self.size.1 as f32 / self.scale
    }

    /// Why something does not work, for the bar above the page.
    fn problem(&self) -> Option<String> {
        let all = [&self.error, &self.now.problem, &self.now.folder_problem];
        let all: Vec<_> = all.into_iter().flatten().map(String::as_str).collect();
        (!all.is_empty()).then(|| all.join("\n"))
    }

    fn layout(&mut self) {
        let width = self.width();
        self.top = self.problem().map_or(0., |text| {
            let space = width - 2. * PADDING - ICON;
            self.painter.size(&text, Font::Body, space).1.ceil() + 16.
        });
        let input = Input {
            now: &self.now,
            picking: self.picking,
            limit: self.limit,
            width,
        };
        self.page = page::build(&input, &self.painter);
        self.scroll.page = self.page.height;
        self.scroll.view = (self.height() - self.top).max(0.);
        self.scroll.to(self.scroll.offset);

        let page = &self.page;
        let gone = |id: Id| page.control(id).is_none_or(|control| !control.enabled);
        if self.menu.as_ref().is_some_and(|menu| gone(menu.owner)) {
            self.menu = None;
        }
        self.focus = self.focus.filter(|id| page.control(*id).is_some());
        self.rehover();
        self.redraw();
    }

    pub fn paint(&mut self, _dc: HDC) {
        let (width, height) = self.size;
        match self.painter.prepare(self.hwnd, width, height) {
            Ok(false) => {}
            Ok(true) => {
                // Pictures belong to the target that they were made for.
                self.clips.retain(|_, clip| clip.image.is_none());
                self.hero = self.hero.take().filter(|(_, hero)| hero.image.is_none());
                self.load_pictures();
            }
            Err(_) => return self.repaint_later(),
        }
        let problem = self.problem();
        let video = self.now.status.video.as_deref();
        let hero = self.hero.as_ref();
        let hero = hero.filter(|(path, _)| Some(path.as_path()) == video);
        let clips = self.now.videos.iter().take(self.limit);
        let scene = Scene {
            theme: &self.theme,
            mica: self.mica,
            page: &self.page,
            scroll: self.scroll,
            top: self.top,
            width: width as f32 / self.scale,
            error: problem.as_deref(),
            hover: self.hover,
            pressed: self.pressed,
            focus: self.focus.filter(|_| self.keys),
            hero: hero.and_then(|(_, hero)| hero.image.as_ref()),
            clips: clips
                .map(|path| self.clips.get(path)?.image.as_ref())
                .collect(),
            menu: self.menu.as_ref(),
            tip: self
                .tip
                .as_ref()
                .map(|(text, x, y, width)| (text.as_str(), *x, *y, *width)),
            dropping: self.dropping,
            scrollbar: self.grip.is_some() || self.on_scrollbar(),
        };
        #[cfg(feature = "driver")]
        let drawn = if std::env::var_os("SUNDOWN_PRINT").is_some() {
            self.painter.print(_dc, width, height, &scene)
        } else {
            self.painter.draw(&scene)
        };
        #[cfg(not(feature = "driver"))]
        let drawn = self.painter.draw(&scene);
        if drawn.is_err() {
            // The target is lost. The next frame makes a new one.
            self.repaint_later();
        }
        if uia::wanted() {
            let _ =
                unsafe { PostMessageW(Some(self.hwnd), uia::WM_DESCRIBE, WPARAM(0), LPARAM(0)) };
        }
    }

    /// Not at once: a failure that stays would keep the processor busy.
    fn repaint_later(&self) {
        unsafe { SetTimer(Some(self.hwnd), REPAINT, REPAINT_MS, None) };
    }

    // --- News from the other threads ---

    pub fn events(&mut self) {
        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::Read(reading) => self.show(reading),
                Event::Listed(folder, videos) => self.listed(&folder, videos),
                Event::Ran(command, result, number) => {
                    let mut running = self.running.iter_mut();
                    if let Some(ended) = running.find(|other| **other == (command.clone(), None)) {
                        ended.1 = Some(number);
                    }
                    if let Err(error) = result {
                        self.error = Some(error);
                        self.layout();
                    }
                }
                Event::Picked(pick, picked) => {
                    self.picking = false;
                    match picked {
                        Ok(Some(path)) => self.picked(pick, &path),
                        Ok(None) => {}
                        Err(error) => self.error = Some(error),
                    }
                    self.layout();
                }
                Event::Picture { path, large, image } => self.add_picture(path, large, image),
            }
        }
    }

    fn show(&mut self, reading: Reading) {
        // While the settings file cannot be read, a switch can show its old value.
        let unread = reading.now.problem.is_some();
        self.running.retain(|(command, ended)| {
            ended.is_none_or(|number| number > reading.ran) || unread && command.switches()
        });
        let mut now = *reading.now;
        if self.now.folder == now.folder {
            now.videos = self.now.videos.clone();
            now.folder_problem = self.now.folder_problem.clone();
        } else {
            self.limit = CLIPS_FIRST;
        }
        if self.now.link != Link::Ready && now.link == Link::Ready {
            // For example a start that took longer than the wait for it.
            self.error = None;
        }
        self.replace(now);
        self.load_pictures();
    }

    fn listed(&mut self, folder: &Path, videos: std::io::Result<Vec<PathBuf>>) {
        if self.now.folder.as_deref() == Some(folder) {
            let mut now = self.now.clone();
            now.set_videos(videos);
            self.replace(now);
        }
        self.load_pictures();
    }

    fn replace(&mut self, now: Snapshot) {
        if self.now == now {
            return;
        }
        let follow = |id: Id| id.follow(&self.now, &now);
        self.pressed = self.pressed.and_then(follow);
        self.focus = self.focus.and_then(|id| match id {
            // After the user removed a program, stay in that part of the page.
            Id::App(_) => follow(id).or(Some(Id::AddApp)),
            _ => follow(id),
        });
        self.numbers.add(&now);
        self.now = now;
        self.layout();
    }

    /// Asks for one missing picture, then the next: the large one first.
    fn load_pictures(&mut self) {
        // Only tiles near the visible part keep a picture, so that a large
        // folder does not fill the memory.
        let (first, last) = (
            self.scroll.offset - self.scroll.view,
            self.scroll.offset + 2. * self.scroll.view,
        );
        let near = |control: &&Control| {
            matches!(control.kind, Kind::Clip(_)) && control.rect.crosses(first, last)
        };
        let near: Vec<&PathBuf> = self
            .page
            .controls
            .iter()
            .filter(near)
            .filter_map(|control| match control.id {
                Id::Clip(index) => self.now.videos.get(index),
                _ => None,
            })
            .collect();
        let keep: HashSet<_> = near.iter().copied().collect();
        self.clips.retain(|path, _| keep.contains(path));
        if self.loading {
            return;
        }
        let hero = self.now.status.video.as_ref().filter(|path| {
            let hero = self.hero.as_ref();
            hero.is_none_or(|(shown, hero)| shown != *path || hero.retry())
        });
        let missing = |path: &&&PathBuf| !self.clips.contains_key(**path);
        let again = |path: &&&PathBuf| self.clips.get(**path).is_some_and(Thumbnail::retry);
        let next = hero
            .or_else(|| near.iter().find(missing).copied())
            .or_else(|| near.iter().find(again).copied());
        if let Some(path) = next {
            self.workers.load_picture(path, hero.is_some());
            self.loading = true;
        }
    }

    fn add_picture(&mut self, path: PathBuf, large: bool, image: Option<Image>) {
        self.loading = false;
        let old = if large {
            let old = self.hero.take().filter(|(shown, _)| *shown == path);
            old.map(|(_, old)| old)
        } else {
            self.clips.remove(&path)
        };
        let picture = image.as_ref().and_then(|image| self.painter.picture(image));
        // Without a target there is no place for it yet: ask again later.
        if picture.is_some() || image.is_none() {
            let thumbnail = Thumbnail {
                image: picture,
                tries: old.map_or(1, |old| old.tries + 1),
                at: Instant::now(),
            };
            if large {
                self.hero = Some((path, thumbnail));
            } else {
                self.clips.insert(path, thumbnail);
            }
            self.load_pictures();
        }
        self.redraw();
    }

    // --- Actions ---

    fn run(&mut self, command: Command) {
        // A second click on a switch that has not moved yet would undo the first.
        let again = if command.switches() {
            self.running.iter().any(|(other, _)| *other == command)
        } else {
            let last = self.running.last();
            command != Command::Id(ID_NEXT) && last.is_some_and(|(last, _)| *last == command)
        };
        if again {
            return;
        }
        self.running.push((command.clone(), None));
        if self.error.take().is_some() {
            self.layout();
        }
        self.workers.run(command);
    }

    fn add_program(&mut self, name: &OsStr) {
        let listed = name.to_string_lossy().to_lowercase();
        // The command is a toggle: do not remove a listed program.
        if !self.now.config.pause_apps.contains(&listed) {
            self.run(Command::Text(COPY_TOGGLE_APP, name.to_owned()));
        }
    }

    fn pick(&mut self, pick: Pick) {
        if self.picking {
            return;
        }
        self.picking = true;
        self.error = None;
        let video = self.now.status.video.clone();
        let folder = self.now.folder.clone();
        self.workers.pick(pick, self.hwnd, video, folder);
        self.layout();
    }

    fn picked(&mut self, pick: Pick, path: &Path) {
        let command = match pick {
            Pick::Video => Command::path(COPY_VIDEO, path),
            Pick::Folder => Command::path(COPY_PLAYLIST, path),
            Pick::Program => {
                if let Some(name) = path.file_name() {
                    self.add_program(name);
                }
                return;
            }
        };
        self.run(command);
    }

    /// Files are over the window, or left it. True when it takes them.
    pub fn drag(&mut self, over: bool) -> bool {
        self.dropping = over && !self.picking && self.now.link == Link::Ready;
        self.redraw();
        self.dropping
    }

    pub fn dropped(&mut self, path: &Path) {
        self.run(Command::Drop(path.to_owned()));
    }

    fn activate(&mut self, id: Id) {
        if let Id::Menu(index) = id {
            return self.choose(index);
        }
        let Some(control) = self.page.control(id).filter(|control| control.enabled) else {
            return;
        };
        let (anchor, now) = (self.on_screen(control.rect), &self.now);
        let command = match id {
            Id::ChooseVideo => return self.pick(Pick::Video),
            Id::ChooseFolder => return self.pick(Pick::Folder),
            Id::Interval => return self.open_menu(id, anchor, Menu::intervals(now)),
            Id::AddApp => return self.open_menu(id, anchor, Menu::programs(now)),
            Id::More => {
                self.limit += CLIPS_MORE;
                self.layout();
                return self.load_pictures();
            }
            Id::Start => Command::Start,
            Id::Pause if now.paused() => Command::Id(ID_RESUME),
            Id::Pause => Command::Id(ID_PAUSE_ON),
            Id::Next => Command::Id(ID_NEXT),
            Id::Saver => Command::Id(ID_SAVER),
            Id::Autostart => Command::Id(ID_AUTOSTART),
            Id::Restore => Command::Id(ID_RESTORE),
            Id::Still => Command::Id(ID_STILL),
            Id::Playlist if now.config.playlist.is_some() => Command::Id(ID_PLAYLIST_OFF),
            Id::Playlist => match &now.folder {
                Some(folder) => Command::path(COPY_PLAYLIST, folder),
                None => return,
            },
            Id::Clip(index) => match now.videos.get(index) {
                Some(path) => Command::path(COPY_VIDEO, path),
                None => return,
            },
            Id::App(index) => match now.config.pause_apps.get(index) {
                Some(name) => Command::Text(COPY_TOGGLE_APP, name.into()),
                None => return,
            },
            Id::Menu(_) => return,
        };
        self.run(command);
    }

    // --- Menu and tooltip ---

    fn open_menu(&mut self, owner: Id, anchor: Rect, entries: Vec<Entry>) {
        self.hide_tip();
        let bounds = Rect::new(0., 0., self.width(), self.height()).inset(8.);
        let mut menu = Menu::open(owner, anchor, entries, bounds, &self.painter);
        if self.keys {
            let checked = |entry: &Entry| entry.checked == Some(true);
            menu.at = Some(menu.entries.iter().position(checked).unwrap_or(0));
        }
        self.numbers.open_menu(menu.entries.len());
        self.menu = Some(menu);
        self.rehover();
        self.redraw();
    }

    fn close_menu(&mut self) {
        if self.menu.take().is_some() {
            self.rehover();
            self.redraw();
        }
    }

    fn choose(&mut self, index: usize) {
        let entry = self.menu.as_ref().and_then(|menu| menu.entries.get(index));
        let todo = entry.map(|entry| entry.todo.clone());
        self.close_menu();
        match todo {
            Some(Todo::Run(command)) => self.run(command),
            Some(Todo::AddProgram(name)) => self.add_program(name.as_ref()),
            Some(Todo::ChooseProgram) => self.pick(Pick::Program),
            None => {}
        }
    }

    fn show_tip(&mut self) {
        let _ = unsafe { KillTimer(Some(self.hwnd), TIP) };
        let control = self.hover.and_then(|id| self.page.control(id));
        let text = control.and_then(|control| control.tip.clone());
        if let (Some(text), Some((x, y))) = (text, self.mouse) {
            let width = self.painter.size(&text, Font::Small, f32::INFINITY).0;
            self.tip = Some((text, x, y, width.ceil() + 18.));
            self.redraw();
        }
    }

    fn hide_tip(&mut self) {
        let _ = unsafe { KillTimer(Some(self.hwnd), TIP) };
        if self.tip.take().is_some() {
            self.redraw();
        }
    }

    // --- Mouse ---

    /// From the page to the window.
    fn on_screen(&self, rect: Rect) -> Rect {
        rect.moved(0., self.top - self.scroll.offset)
    }

    fn under(&self, (x, y): (f32, f32)) -> Option<Id> {
        if y < self.top || x >= self.width() - SCROLLBAR && self.scroll.most() > 0. {
            return None;
        }
        let control = self.page.hit(x, y - self.top + self.scroll.offset)?;
        control.enabled.then_some(control.id)
    }

    fn on_scrollbar(&self) -> bool {
        self.scroll.most() > 0.
            && self.menu.is_none()
            && self
                .mouse
                .is_some_and(|(x, y)| x >= self.width() - SCROLLBAR && y >= self.top)
    }

    /// Finds what is under the mouse, after it or the page moved.
    fn rehover(&mut self) {
        let hover = match self.mouse {
            Some(point) if self.menu.is_none() && self.grip.is_none() => self.under(point),
            _ => None,
        };
        if hover != self.hover {
            self.hide_tip();
            self.hover = hover;
            let control = hover.and_then(|id| self.page.control(id));
            if control.is_some_and(|control| control.tip.is_some()) {
                unsafe { SetTimer(Some(self.hwnd), TIP, TIP_MS, None) };
            }
            self.redraw();
        }
    }

    fn mouse_move(&mut self, point: (f32, f32)) {
        if self.mouse.is_none() {
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            let _ = unsafe { TrackMouseEvent(&mut track) };
        }
        let was_on_scrollbar = self.on_scrollbar();
        // Windows also reports a move when only the page moved.
        if self.mouse == Some(point) {
            return;
        }
        self.mouse = Some(point);
        if let Some(grip) = self.grip {
            let top = point.1 - self.top - 4. - grip;
            self.scroll_to(self.scroll.at_thumb(top, self.scroll.view - 8.));
        } else if let Some(menu) = &mut self.menu {
            let at = menu.hit(point.0, point.1);
            if at.is_some() && at != menu.at {
                menu.at = at;
                self.redraw();
            }
        }
        if was_on_scrollbar != self.on_scrollbar() {
            self.redraw();
        }
        self.rehover();
    }

    fn press(&mut self, point: (f32, f32)) {
        self.mouse = Some(point);
        self.hide_tip();
        self.keys = false;
        if let Some(menu) = &self.menu {
            if !menu.rect.contains(point.0, point.1) {
                self.close_menu();
            }
            return;
        }
        if self.on_scrollbar() {
            let y = point.1 - self.top - 4.;
            let track = self.scroll.view - 8.;
            if let Some((top, height)) = self.scroll.thumb(track) {
                // Next to the thumb: bring its middle there first.
                let grip = y - top;
                let inside = (0. ..height).contains(&grip);
                self.grip = Some(if inside { grip } else { height / 2. });
                if !inside {
                    self.scroll_to(self.scroll.at_thumb(y - height / 2., track));
                }
            }
        } else {
            self.rehover();
            self.pressed = self.hover;
            if self.pressed.is_some() {
                self.focus = self.pressed;
            }
        }
        unsafe { SetCapture(self.hwnd) };
        self.redraw();
    }

    fn release(&mut self, point: (f32, f32)) {
        if let Some(menu) = &self.menu {
            if let Some(index) = menu.hit(point.0, point.1) {
                self.choose(index);
            }
            return;
        }
        let pressed = self.pressed.take();
        self.grip = None;
        if unsafe { GetCapture() } == self.hwnd {
            let _ = unsafe { ReleaseCapture() };
        }
        self.rehover();
        self.redraw();
        if let Some(id) = pressed
            && self.under(point) == Some(id)
        {
            self.activate(id);
        }
    }

    fn wheel(&mut self, steps: f32) {
        let mut lines = 3u32;
        let read = Some((&raw mut lines).cast());
        let none = SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0);
        let _ = unsafe { SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, read, none) };
        // The largest number stands for a whole page.
        let distance = if lines == u32::MAX {
            self.scroll.view
        } else {
            lines as f32 * WHEEL_LINE
        };
        self.close_menu();
        self.scroll_to(self.scroll.offset - steps * distance);
    }

    fn scroll_to(&mut self, offset: f32) {
        if self.scroll.to(offset) {
            self.scrolled();
        }
    }

    fn scrolled(&mut self) {
        self.hide_tip();
        self.rehover();
        self.load_pictures();
        self.redraw();
    }

    // --- Keyboard ---

    /// True when the key did something. `again` while the user holds it.
    fn key(&mut self, key: VIRTUAL_KEY, again: bool) -> bool {
        if self.menu.is_some() {
            return self.menu_key(key, again);
        }
        self.hide_tip();
        let page = self.scroll.view - KEY_LINE;
        let offset = self.scroll.offset;
        match key {
            VK_TAB => {
                let back = unsafe { GetKeyState(VK_SHIFT.0.into()) } < 0;
                if let Some(id) = self.page.tab(self.focus, back) {
                    self.focus_on(id);
                }
            }
            VK_RETURN | VK_SPACE => {
                self.keys = true;
                self.redraw();
                if let Some(id) = self.focus
                    && !again
                {
                    self.activate(id);
                }
            }
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN => {
                let arrow = match key {
                    VK_LEFT => Arrow::Left,
                    VK_RIGHT => Arrow::Right,
                    VK_UP => Arrow::Up,
                    _ => Arrow::Down,
                };
                match (self.focus, arrow) {
                    (Some(Id::Clip(from)), _) => {
                        let count = self.now.videos.len().min(self.limit);
                        let to = neighbour(from, count, self.page.columns, arrow);
                        self.focus_on(Id::Clip(to));
                    }
                    (_, Arrow::Up) => self.scroll_to(offset - KEY_LINE),
                    (_, Arrow::Down) => self.scroll_to(offset + KEY_LINE),
                    _ => return false,
                }
            }
            VK_PRIOR => self.scroll_to(offset - page),
            VK_NEXT => self.scroll_to(offset + page),
            VK_HOME => self.scroll_to(0.),
            VK_END => self.scroll_to(self.scroll.most()),
            _ => return false,
        }
        true
    }

    fn menu_key(&mut self, key: VIRTUAL_KEY, again: bool) -> bool {
        self.keys = true;
        let Some(menu) = &mut self.menu else {
            return false;
        };
        match key {
            VK_UP | VK_DOWN => menu.step(key == VK_UP),
            VK_HOME => menu.at = Some(0),
            VK_END => menu.at = Some(menu.entries.len() - 1),
            VK_ESCAPE | VK_TAB => self.close_menu(),
            VK_RETURN | VK_SPACE if !again => {
                if let Some(index) = menu.at {
                    self.choose(index);
                }
            }
            _ => return false,
        }
        self.redraw();
        true
    }

    fn focus_on(&mut self, id: Id) {
        if let (Id::Menu(index), Some(menu)) = (id, &mut self.menu) {
            menu.at = Some(index);
            self.keys = true;
            return self.redraw();
        }
        let Some(control) = self.page.control(id) else {
            return;
        };
        let rect = control.rect.inset(-PADDING);
        self.focus = Some(id);
        self.keys = true;
        if self.scroll.reveal(rect.y, rect.bottom()) {
            self.scrolled();
        }
        self.redraw();
    }

    // --- Screen readers ---

    fn numbered(&self, number: i32) -> Option<Id> {
        let entries = self.menu.as_ref().map_or(0, |menu| menu.entries.len());
        let controls = self.page.controls.iter().map(|control| control.id);
        controls
            .chain((0..entries).map(Id::Menu))
            .find(|id| self.numbers.of(*id, &self.now) == number)
    }

    /// Gives UI Automation a new copy of the page.
    pub fn describe(&self) -> uia::Tree {
        let pixels = |rect: Rect| {
            let scale = self.scale;
            Rect::new(
                rect.x * scale,
                rect.y * scale,
                rect.w * scale,
                rect.h * scale,
            )
        };
        let (first, last) = (self.scroll.offset, self.scroll.offset + self.scroll.view);
        let node = |number, role, name: &str, rect: Rect, enabled| uia::Node {
            number,
            role,
            name: name.into(),
            rect: pixels(self.on_screen(rect)),
            enabled,
            visible: rect.crosses(first, last),
        };
        let mut nodes = Vec::new();
        if let Some(error) = self.problem() {
            nodes.push((
                f32::NEG_INFINITY,
                uia::Node {
                    number: 999_999,
                    role: uia::Role::Text,
                    name: error,
                    rect: pixels(Rect::new(0., 0., self.width(), self.top)),
                    enabled: true,
                    visible: self.top > 0.,
                },
            ));
        }
        for (index, item) in self.page.items.iter().enumerate() {
            if let Item::Text { rect, text, .. } = item {
                let number = 1_000_000 + index as i32;
                nodes.push((rect.y, node(number, uia::Role::Text, text, *rect, true)));
            }
        }
        for control in &self.page.controls {
            let role = match control.kind {
                Kind::Switch(on) => uia::Role::Switch(on),
                Kind::Clip(current) => uia::Role::Clip(current),
                _ => uia::Role::Button,
            };
            let rect = control.rect;
            let node = node(
                self.numbers.of(control.id, &self.now),
                role,
                &control.name,
                rect,
                control.enabled,
            );
            nodes.push((rect.y, node));
        }
        // Texts and controls in reading order.
        nodes.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut nodes: Vec<_> = nodes.into_iter().map(|(_, node)| node).collect();
        let mut focus = self.focus;
        if let Some(menu) = &self.menu {
            focus = menu.at.map(Id::Menu).or(focus);
            for (index, entry) in menu.entries.iter().enumerate() {
                nodes.push(uia::Node {
                    number: self.numbers.of(Id::Menu(index), &self.now),
                    role: uia::Role::MenuItem,
                    name: entry.text.clone(),
                    rect: pixels(menu.entry(index)),
                    enabled: true,
                    visible: true,
                });
            }
        }
        // Without the keyboard, the window has no focus to report.
        let focus = focus.filter(|_| unsafe { GetFocus() } == self.hwnd);
        uia::Tree {
            nodes,
            focus: focus.map(|id| self.numbers.of(id, &self.now)),
            error: self.problem(),
            size: (self.size.0 as f32, self.size.1 as f32),
        }
    }
}
