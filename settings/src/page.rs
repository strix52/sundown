//! What the window shows and where. It turns a `Snapshot` into rectangles, texts
//! and controls. `paint` draws them, `app` runs them, `uia` describes them.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::Path;

use sundown_shared::playlist;
use sundown_shared::protocol::{ID_INTERVALS, INTERVALS, State};

use crate::geometry::{Rect, columns, menu, wrap};
use crate::link::{Command, Link, Snapshot};

/// Thumbnails cost memory, so a large folder shows its videos in steps.
pub const CLIPS_FIRST: usize = 24;
pub const CLIPS_MORE: usize = 48;
/// The smallest width of a tile, and the space between two.
const CLIP_WIDTH: f32 = 140.;
const CLIP_GAP: f32 = 4.;
/// The space around the picture of a tile, and the height of its name.
pub const CLIP_PADDING: f32 = 6.;
const CLIP_NAME: f32 = 24.;
/// The page is as wide as the window up to this, with this padding.
const PAGE: f32 = 840.;
const PAGE_WIDE: f32 = 1160.;
pub const PADDING: f32 = 24.;
/// From this width, the last two sections stand side by side, so that a
/// maximized window shows everything.
const TWO_COLUMNS: f32 = 1000.;
const SECTION_GAP: f32 = 32.;
const GAP: f32 = 8.;
const HERO: (f32, f32) = (288., 162.);
/// The space inside a card, and its lowest row.
const CARD: f32 = 16.;
const ROW: f32 = 64.;
const LINE: f32 = 20.;

pub const BUTTON: f32 = 32.;
pub const BUTTON_PADDING: f32 = 12.;
/// An icon of a button with the space after it.
pub const ICON: f32 = 24.;
/// The arrow of a menu button, or the cross of a chip, with the space before it.
pub const MARK: f32 = 18.;
pub const SWITCH: (f32, f32) = (40., 20.);
pub const MENU_ITEM: f32 = 32.;

/// Glyphs of Segoe Fluent Icons.
pub mod icon {
    pub const PLAY: char = '\u{e768}';
    pub const PAUSE: char = '\u{e769}';
    pub const NEXT: char = '\u{e893}';
    pub const FOLDER: char = '\u{e8b7}';
    pub const FOLDER_OPEN: char = '\u{e838}';
    pub const ADD: char = '\u{e710}';
    pub const DOWN: char = '\u{e70d}';
    pub const CLOSE: char = '\u{e711}';
    pub const PICTURE: char = '\u{e91b}';
    pub const FILM: char = '\u{e8b2}';
    pub const CHECK: char = '\u{e73e}';
    pub const WARNING: char = '\u{e783}';
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Font {
    Title,
    Heading,
    Body,
    Small,
    Icon,
    IconSmall,
    IconLarge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Text,
    Muted,
    Good,
    Bad,
}

/// The size of a text. A finite width wraps it.
pub trait Measure {
    fn size(&self, text: &str, font: Font, width: f32) -> (f32, f32);
}

/// Names a control. It stays the same when the page changes, so that the focus
/// survives a refresh.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Id {
    ChooseVideo,
    Pause,
    Start,
    Clip(usize),
    More,
    Interval,
    Next,
    Playlist,
    ChooseFolder,
    Saver,
    AddApp,
    App(usize),
    Autostart,
    Restore,
    Still,
    /// An entry of the open menu.
    Menu(usize),
}

impl Id {
    /// The same video or program in a newer reading, where it can have another
    /// place. `None` when it is gone.
    pub fn follow(self, old: &Snapshot, new: &Snapshot) -> Option<Self> {
        fn place<T: PartialEq>(at: usize, old: &[T], new: &[T]) -> Option<usize> {
            let item = old.get(at)?;
            new.iter().position(|other| other == item)
        }
        match self {
            Self::Clip(at) => place(at, &old.videos, &new.videos).map(Self::Clip),
            Self::App(at) => {
                place(at, &old.config.pause_apps, &new.config.pause_apps).map(Self::App)
            }
            _ => Some(self),
        }
    }
}

/// The names of the controls for UI Automation: numbers. A screen reader can
/// hold one for a long time, so a number never moves to another control.
#[derive(Default)]
pub struct Numbers {
    items: HashMap<OsString, i32>,
    last: i32,
    /// The number of the first entry of the open menu.
    menu: i32,
}

impl Numbers {
    /// Above the numbers of the buttons and the texts.
    const FIRST: i32 = 2_000_000;

    /// Gives numbers to new videos and programs.
    pub fn add(&mut self, now: &Snapshot) {
        let videos = now.videos.iter().map(|path| path.as_os_str());
        let apps = now.config.pause_apps.iter().map(OsStr::new);
        for item in videos.chain(apps) {
            if !self.items.contains_key(item) {
                self.last += 1;
                self.items.insert(item.to_owned(), Self::FIRST + self.last);
            }
        }
    }

    pub fn open_menu(&mut self, entries: usize) {
        self.menu = Self::FIRST + self.last + 1;
        self.last += entries as i32;
    }

    pub fn of(&self, id: Id, now: &Snapshot) -> i32 {
        let item = |item: Option<&OsStr>| {
            let number = item.and_then(|item| self.items.get(item));
            number.copied().unwrap_or(0)
        };
        match id {
            Id::ChooseVideo => 1,
            Id::Pause => 2,
            Id::Start => 3,
            Id::More => 4,
            Id::Interval => 5,
            Id::Next => 6,
            Id::Playlist => 7,
            Id::ChooseFolder => 8,
            Id::Saver => 9,
            Id::AddApp => 10,
            Id::Autostart => 11,
            Id::Restore => 12,
            Id::Still => 13,
            Id::Menu(index) => self.menu + index as i32,
            Id::App(index) => item(now.config.pause_apps.get(index).map(OsStr::new)),
            Id::Clip(index) => item(now.videos.get(index).map(|path| path.as_os_str())),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Button,
    Primary,
    /// Without a frame.
    Quiet,
    /// A button that opens a menu.
    Menu,
    /// A program with a cross that removes it.
    Chip,
    Switch(bool),
    /// A video. True for the one that is the wallpaper.
    Clip(bool),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Control {
    pub id: Id,
    pub kind: Kind,
    pub rect: Rect,
    pub icon: Option<char>,
    pub text: String,
    /// For screen readers.
    pub name: String,
    /// Shows when the mouse rests on the control.
    pub tip: Option<String>,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Text {
        rect: Rect,
        text: String,
        font: Font,
        tone: Tone,
        wrap: bool,
    },
    Dot(Rect, Tone),
    /// The large picture of the current video.
    Hero(Rect),
    Card(Rect),
    Line(Rect),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    pub items: Vec<Item>,
    pub controls: Vec<Control>,
    pub height: f32,
    /// Tiles in one row of the grid.
    pub columns: usize,
}

impl Page {
    pub fn control(&self, id: Id) -> Option<&Control> {
        self.controls.iter().find(|control| control.id == id)
    }

    /// The control at a point of the page.
    pub fn hit(&self, x: f32, y: f32) -> Option<&Control> {
        self.controls.iter().find(|control| {
            // A switch is low, so its row counts too.
            let more = (BUTTON - control.rect.h).max(0.) / 2.;
            let mut rect = control.rect;
            rect.y -= more;
            rect.h += 2. * more;
            rect.contains(x, y)
        })
    }

    /// The control that Tab goes to. The grid is one stop, in which the arrow
    /// keys move.
    pub fn tab(&self, from: Option<Id>, back: bool) -> Option<Id> {
        let is_clip = |id: Id| matches!(id, Id::Clip(_));
        let current = self
            .controls
            .iter()
            .find(|control| control.kind == Kind::Clip(true))
            .map_or(Id::Clip(0), |control| control.id);
        let stops: Vec<_> = self
            .controls
            .iter()
            .filter(|control| {
                // The focused control stays, so that the search can start there.
                Some(control.id) == from
                    || control.enabled
                        && (!is_clip(control.id)
                            || control.id == current && !from.is_some_and(is_clip))
            })
            .map(|control| control.id)
            .collect();
        if stops.is_empty() {
            return None;
        }
        let at = stops.iter().position(|id| Some(*id) == from);
        let to = match (at, back) {
            (Some(at), false) => (at + 1) % stops.len(),
            (Some(at), true) => (at + stops.len() - 1) % stops.len(),
            (None, false) => 0,
            (None, true) => stops.len() - 1,
        };
        Some(stops[to])
    }
}

pub struct Input<'a> {
    pub now: &'a Snapshot,
    /// True while a system file dialog is open.
    pub picking: bool,
    /// How many videos of the folder to show.
    pub limit: usize,
    /// Of the window.
    pub width: f32,
}

pub fn build(input: &Input, measure: &dyn Measure) -> Page {
    let wide = input.width >= TWO_COLUMNS;
    let page = input.width.min(if wide { PAGE_WIDE } else { PAGE });
    let width = page - 2. * PADDING;
    let x = ((input.width - page) / 2.).floor() + PADDING;
    let mut builder = Builder {
        input,
        measure,
        page: Page::default(),
    };
    let mut y = builder.hero(x, PADDING, width);
    if input.now.link == Link::Ready && input.now.known {
        y = builder.folder(x, y + SECTION_GAP, width) + SECTION_GAP;
        if wide {
            let half = ((width - SECTION_GAP) / 2.).floor();
            let left = builder.pausing(x, y, half);
            let right = builder.system(x + half + SECTION_GAP, y, half);
            y = left.max(right);
        } else {
            y = builder.pausing(x, y, width) + SECTION_GAP;
            y = builder.system(x, y, width);
        }
    }
    builder.page.height = y + PADDING;
    builder.page
}

struct Builder<'a> {
    input: &'a Input<'a>,
    measure: &'a dyn Measure,
    page: Page,
}

impl Builder<'_> {
    /// One line, cut with an ellipsis when it is too long.
    fn line(&mut self, rect: Rect, text: impl Into<String>, font: Font, tone: Tone) {
        self.page.items.push(Item::Text {
            rect,
            text: text.into(),
            font,
            tone,
            wrap: false,
        });
    }

    /// Returns the bottom of the text.
    fn paragraph(&mut self, x: f32, y: f32, width: f32, text: &str, tone: Tone) -> f32 {
        let height = self.measure.size(text, Font::Body, width).1.ceil();
        self.page.items.push(Item::Text {
            rect: Rect::new(x, y, width, height),
            text: text.into(),
            font: Font::Body,
            tone,
            wrap: true,
        });
        y + height
    }

    /// A control with the size of its text, at (0, 0).
    fn button(&self, id: Id, kind: Kind, icon: Option<char>, text: impl Into<String>) -> Control {
        let text = text.into();
        let label = self.measure.size(&text, Font::Body, f32::INFINITY).0.ceil();
        let width = label
            + 2. * BUTTON_PADDING
            + icon.map_or(0., |_| ICON)
            + if matches!(kind, Kind::Menu | Kind::Chip) {
                MARK
            } else {
                0.
            };
        Control {
            id,
            kind,
            rect: Rect::new(0., 0., width, BUTTON),
            icon,
            name: text.clone(),
            text,
            tip: None,
            enabled: true,
        }
    }

    fn switch(&self, id: Id, on: bool, name: &str) -> Control {
        Control {
            id,
            kind: Kind::Switch(on),
            rect: Rect::new(0., 0., SWITCH.0, SWITCH.1),
            icon: None,
            text: String::new(),
            name: name.into(),
            tip: None,
            enabled: true,
        }
    }

    /// Places controls in lines. Returns the bottom of the last one.
    fn flow(&mut self, x: f32, y: f32, width: f32, controls: Vec<Control>) -> f32 {
        let sizes: Vec<_> = controls.iter().map(|c| (c.rect.w, c.rect.h)).collect();
        let (places, height) = wrap(&sizes, width, GAP);
        for (mut control, place) in controls.into_iter().zip(places) {
            control.rect = place.moved(x, y);
            self.page.controls.push(control);
        }
        y + height
    }

    /// A title. Returns where its section goes on.
    fn section(&mut self, x: f32, y: f32, width: f32, title: impl Into<String>) -> f32 {
        let rect = Rect::new(x, y, width, 24.);
        self.line(rect, title, Font::Heading, Tone::Text);
        y + 24. + 12.
    }

    /// A row of a card, with its controls at the right. Returns its bottom.
    fn row(
        &mut self,
        (x, y, width): (f32, f32, f32),
        title: &str,
        detail: &str,
        controls: Vec<Control>,
    ) -> f32 {
        let beside: f32 = controls.iter().map(|control| control.rect.w + GAP).sum();
        let text = (width - 2. * CARD - beside - GAP).max(80.);
        let lines = LINE + self.measure.size(detail, Font::Body, text).1.ceil();
        let height = (lines + 24.).max(ROW);
        let top = y + ((height - lines) / 2.).floor();
        self.line(
            Rect::new(x + CARD, top, text, LINE),
            title,
            Font::Body,
            Tone::Text,
        );
        self.paragraph(x + CARD, top + LINE, text, detail, Tone::Muted);
        let mut left = x + width - CARD - (beside - GAP);
        for mut control in controls {
            let middle = y + (height - control.rect.h) / 2.;
            control.rect = control.rect.moved(left, middle);
            left = control.rect.right() + GAP;
            self.page.controls.push(control);
        }
        y + height
    }

    fn separator(&mut self, x: f32, y: f32, width: f32) {
        self.page.items.push(Item::Line(Rect::new(x, y, width, 1.)));
    }

    /// Puts a card behind everything that `content` adds. Returns its bottom.
    fn card(
        &mut self,
        (x, y, width): (f32, f32, f32),
        content: impl FnOnce(&mut Self) -> f32,
    ) -> f32 {
        let at = self.page.items.len();
        let bottom = content(self);
        let card = Item::Card(Rect::new(x, y, width, bottom - y));
        self.page.items.insert(at, card);
        bottom
    }

    fn hero(&mut self, x: f32, y: f32, width: f32) -> f32 {
        let now = self.input.now;
        let video = now.status.video.as_deref();
        self.page
            .items
            .push(Item::Hero(Rect::new(x, y, HERO.0, HERO.1)));

        let left = x + HERO.0 + 20.;
        let width = x + width - left;
        let name = video.map_or("No video yet".into(), file_name);
        let state = status_text(now);
        let state_height = self.measure.size(state, Font::Body, width - 16.).1.ceil();

        let mut buttons = Vec::new();
        match now.link {
            Link::Ready => {
                let kind = if video.is_none() {
                    Kind::Primary
                } else {
                    Kind::Button
                };
                let icon = Some(icon::FOLDER_OPEN);
                let mut choose = self.button(Id::ChooseVideo, kind, icon, "Choose video…");
                choose.enabled = !self.input.picking;
                let (icon, text) = if now.paused() {
                    (icon::PLAY, "Resume")
                } else {
                    (icon::PAUSE, "Pause")
                };
                let mut pause = self.button(Id::Pause, Kind::Button, Some(icon), text);
                pause.enabled = video.is_some() && now.status.state != State::Failed;
                buttons = vec![choose, pause];
            }
            Link::NotRunning => {
                let icon = Some(icon::PLAY);
                buttons.push(self.button(Id::Start, Kind::Primary, icon, "Start Sundown"));
            }
            Link::Checking | Link::TooOld => {}
        }
        let sizes: Vec<_> = buttons.iter().map(|c| (c.rect.w, c.rect.h)).collect();
        let below = wrap(&sizes, width, GAP).1;
        let height = 28. + 4. + state_height + if below > 0. { 16. + below } else { 0. };

        let mut top = y + ((HERO.1 - height) / 2.).max(0.).floor();
        self.line(
            Rect::new(left, top, width, 28.),
            name,
            Font::Title,
            Tone::Text,
        );
        top += 32.;
        let dot = match (now.link, now.status.state) {
            (Link::Ready, State::Playing) => Tone::Good,
            (Link::Ready, State::Failed) => Tone::Bad,
            _ => Tone::Muted,
        };
        let place = Rect::new(left, top + (LINE - 8.) / 2., 8., 8.);
        self.page.items.push(Item::Dot(place, dot));
        top = self.paragraph(left + 16., top, width - 16., state, Tone::Muted);
        let bottom = self.flow(left, top + 16., width, buttons);
        bottom.max(y + HERO.1)
    }

    fn folder(&mut self, x: f32, y: f32, width: f32) -> f32 {
        let now = self.input.now;
        let on = now.config.playlist.is_some();
        let count = now.videos.len();
        let title = match &now.folder {
            Some(folder) => format!("Videos in {}", file_name(folder)),
            None => "Videos".into(),
        };
        let mut y = self.section(x, y, width, title);

        // The tiles share the width, and their padding goes over the edge so that
        // the pictures line up with the text.
        let left = x - CLIP_PADDING;
        let (across, each) = columns(width + 2. * CLIP_PADDING, CLIP_WIDTH, CLIP_GAP);
        let picture = ((each - 2. * CLIP_PADDING) * 9. / 16.).floor();
        let high = picture + 2. * CLIP_PADDING + CLIP_NAME;
        self.page.columns = across;
        let shown = count.min(self.input.limit);
        for (index, path) in now.videos.iter().take(shown).enumerate() {
            let current = now.status.video.as_deref();
            let current = current.is_some_and(|video| playlist::same_path(video, path));
            let name = file_name(path);
            self.page.controls.push(Control {
                id: Id::Clip(index),
                kind: Kind::Clip(current),
                rect: Rect::new(
                    left + (index % across) as f32 * (each + CLIP_GAP),
                    y - CLIP_PADDING + (index / across) as f32 * (high + CLIP_GAP),
                    each,
                    high,
                ),
                icon: None,
                text: name.clone(),
                tip: Some(name.clone()),
                name,
                enabled: true,
            });
        }
        if shown > 0 {
            let rows = shown.div_ceil(across) as f32;
            y += rows * (high + CLIP_GAP) + 4.;
        }
        if count > shown {
            let more = self.button(Id::More, Kind::Button, None, "Show more");
            let beside = more.rect.w + 12.;
            self.flow(x, y, width, vec![more]);
            self.line(
                Rect::new(
                    x + beside,
                    y + (BUTTON - LINE) / 2.,
                    (width - beside).max(0.),
                    LINE,
                ),
                format!("{shown} of {count} videos"),
                Font::Body,
                Tone::Muted,
            );
            y += BUTTON + 16.;
        }

        self.card((x, y, width), |page| {
            let mut controls = Vec::new();
            if on {
                let interval = interval_text(now.config.playlist_minutes);
                controls.push(page.button(Id::Interval, Kind::Menu, None, interval));
                controls.push(page.button(Id::Next, Kind::Button, Some(icon::NEXT), "Next"));
            }
            let mut turn = page.switch(Id::Playlist, on, "Play these videos in turn");
            turn.enabled = now.folder.is_some() && (count > 0 || on);
            controls.push(turn);
            let y = page.row(
                (x, y, width),
                "Play these videos in turn",
                "Sundown changes the wallpaper for you.",
                controls,
            );
            page.separator(x, y, width);
            let icon = Some(icon::FOLDER);
            let mut choose = page.button(Id::ChooseFolder, Kind::Button, icon, "Choose folder…");
            choose.enabled = !page.input.picking;
            page.row(
                (x, y, width),
                "Use another folder",
                "Its videos appear above and play in turn.",
                vec![choose],
            )
        })
    }

    fn pausing(&mut self, x: f32, y: f32, width: f32) -> f32 {
        let now = self.input.now;
        let y = self.section(x, y, width, "Pause");
        let y = self.paragraph(
            x,
            y - 8.,
            width,
            "Sundown always pauses when windows cover the desktop, and when the screen is \
             locked or off.",
            Tone::Muted,
        ) + 12.;
        self.card((x, y, width), |page| {
            let on = now.config.pause_on_energy_saver;
            let saver = page.switch(Id::Saver, on, "Pause while Energy Saver is on");
            let y = page.row(
                (x, y, width),
                "While Energy Saver is on",
                "Also for Battery Saver.",
                vec![saver],
            );
            page.separator(x, y, width);
            let mut add = page.button(Id::AddApp, Kind::Menu, Some(icon::ADD), "Add");
            add.name = "Add a program".into();
            add.enabled = !page.input.picking;
            let y = page.row(
                (x, y, width),
                "While I use these programs",
                "Sundown pauses when one of them is in front.",
                vec![add],
            );
            if now.config.pause_apps.is_empty() {
                return y;
            }
            let chips = now.config.pause_apps.iter().enumerate();
            let chips = chips.map(|(index, name)| Control {
                name: format!("Remove {name}"),
                tip: Some("Remove".into()),
                ..page.button(Id::App(index), Kind::Chip, None, name)
            });
            let chips = chips.collect();
            page.flow(x + CARD, y, width - 2. * CARD, chips) + CARD
        })
    }

    fn system(&mut self, x: f32, y: f32, width: f32) -> f32 {
        let now = self.input.now;
        let y = self.section(x, y, width, "Windows");
        self.card((x, y, width), |page| {
            let start = page.switch(Id::Autostart, now.autostart, "Start with Windows");
            let y = page.row(
                (x, y, width),
                "Start with Windows",
                "Sundown starts when you sign in.",
                vec![start],
            );
            page.separator(x, y, width);
            let mut controls = Vec::new();
            if now.config.original_wallpaper.is_some() {
                controls.push(page.button(Id::Restore, Kind::Quiet, None, "Restore mine"));
            }
            let icon = Some(icon::PICTURE);
            let mut still = page.button(Id::Still, Kind::Button, icon, "Use this frame");
            still.enabled = now.status.can_capture;
            controls.push(still);
            let detail = if now.status.can_capture {
                "Makes the current frame your Windows wallpaper, for when Sundown is not running."
            } else {
                "Available while the video plays or has just paused."
            };
            page.row((x, y, width), "Matching still wallpaper", detail, controls)
        })
    }
}

/// What a menu entry does.
#[derive(Clone, Debug, PartialEq)]
pub enum Todo {
    Run(Command),
    AddProgram(String),
    ChooseProgram,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub text: String,
    /// `None` in a menu without a choice.
    pub checked: Option<bool>,
    pub todo: Todo,
}

/// An open menu, drawn over the page. Its places are relative to the window.
#[derive(Clone, Debug, PartialEq)]
pub struct Menu {
    /// The button that opened it.
    pub owner: Id,
    pub entries: Vec<Entry>,
    pub rect: Rect,
    /// The entry under the mouse or the arrow keys.
    pub at: Option<usize>,
}

const MENU_PADDING: f32 = 4.;

impl Menu {
    pub fn intervals(now: &Snapshot) -> Vec<Entry> {
        let entry = |(index, (minutes, text)): (usize, &(u32, &str))| Entry {
            text: (*text).into(),
            checked: Some(*minutes == now.config.playlist_minutes),
            todo: Todo::Run(Command::Id(ID_INTERVALS + index as u32)),
        };
        INTERVALS.iter().enumerate().map(entry).collect()
    }

    pub fn programs(now: &Snapshot) -> Vec<Entry> {
        let apps = &now.config.pause_apps;
        let recent = now.status.last_app.as_ref();
        let recent = recent.filter(|name| !apps.contains(name));
        let recent = recent.map(|name| Entry {
            text: format!("{name} (last used)"),
            checked: None,
            todo: Todo::AddProgram(name.clone()),
        });
        let choose = Entry {
            text: "Choose a program…".into(),
            checked: None,
            todo: Todo::ChooseProgram,
        };
        recent.into_iter().chain([choose]).collect()
    }

    pub fn open(
        owner: Id,
        anchor: Rect,
        entries: Vec<Entry>,
        bounds: Rect,
        measure: &dyn Measure,
    ) -> Self {
        let text = |entry: &Entry| measure.size(&entry.text, Font::Body, f32::INFINITY).0;
        let widest = entries.iter().map(text).fold(0., f32::max).ceil();
        let marks = entries.iter().any(|entry| entry.checked.is_some());
        let width = widest + 2. * (MENU_PADDING + BUTTON_PADDING) + if marks { ICON } else { 0. };
        let height = entries.len() as f32 * MENU_ITEM + 2. * MENU_PADDING;
        Self {
            owner,
            rect: menu(anchor, (width.max(anchor.w), height), bounds),
            entries,
            at: None,
        }
    }

    pub fn entry(&self, index: usize) -> Rect {
        let inside = self.rect.inset(MENU_PADDING);
        Rect::new(
            inside.x,
            inside.y + index as f32 * MENU_ITEM,
            inside.w,
            MENU_ITEM,
        )
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<usize> {
        (0..self.entries.len()).find(|index| self.entry(*index).contains(x, y))
    }

    /// Moves to the next or the previous entry, and around the ends.
    pub fn step(&mut self, back: bool) {
        let count = self.entries.len();
        self.at = Some(match (self.at, back) {
            (Some(at), false) => (at + 1) % count,
            (Some(at), true) => (at + count - 1) % count,
            (None, false) => 0,
            (None, true) => count - 1,
        });
    }
}

pub fn file_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

fn interval_text(minutes: u32) -> String {
    INTERVALS
        .iter()
        .find(|(value, _)| *value == minutes)
        .map_or_else(
            || format!("Every {minutes} minutes"),
            |(_, text)| (*text).into(),
        )
}

pub fn status_text(now: &Snapshot) -> &'static str {
    match now.link {
        Link::Checking => return "Checking Sundown…",
        Link::NotRunning => return "Sundown is not running",
        Link::TooOld => return "An older Sundown is running. Exit it and start Sundown again.",
        Link::Ready => {}
    }
    let status = &now.status;
    match status.state {
        State::Playing => "Playing",
        State::Failed => "Sundown cannot play this video. Choose another one.",
        State::Idle if status.video.is_none() => "Choose a video, or drop one here",
        State::Idle => "Waiting for the desktop",
        State::Paused => match status.reason.as_str() {
            "manual" => "Paused",
            "covered" => "Paused while windows cover the desktop",
            "energy saver" => "Paused while Energy Saver is on",
            "app rule" => "Paused for the program in front",
            _ => "Paused while the screen is off or locked",
        },
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    /// Each letter is 7 wide, and a line is 20 high.
    struct Letters;

    impl Measure for Letters {
        fn size(&self, text: &str, _: Font, width: f32) -> (f32, f32) {
            let all = text.chars().count() as f32 * 7.;
            (all.min(width), (all / width).ceil().max(1.) * 20.)
        }
    }

    fn snapshot(videos: usize) -> Snapshot {
        let mut now = Snapshot {
            link: Link::Ready,
            known: true,
            folder: Some(PathBuf::from(r"D:\Videos")),
            videos: (0..videos)
                .map(|n| PathBuf::from(format!(r"D:\Videos\{n}.mp4")))
                .collect(),
            ..Snapshot::default()
        };
        now.status.video = now.videos.get(2).cloned();
        now.config.playlist = now.folder.clone();
        now.config.pause_apps = (0..9).map(|n| format!("program {n}.exe")).collect();
        now.config.original_wallpaper = Some(PathBuf::from("a.jpg"));
        now
    }

    fn page(now: &Snapshot, width: f32) -> Page {
        let input = Input {
            now,
            picking: false,
            limit: CLIPS_FIRST,
            width,
        };
        build(&input, &Letters)
    }

    #[test]
    fn controls_stay_inside_and_apart() {
        let now = snapshot(60);
        for width in (540..2000).step_by(20) {
            let width = width as f32;
            let page = page(&now, width);
            for (index, control) in page.controls.iter().enumerate() {
                let rect = control.rect;
                assert!(rect.x >= 0. && rect.right() <= width, "{control:?}");
                assert!(rect.bottom() <= page.height, "{control:?}");
                for other in &page.controls[index + 1..] {
                    let other = other.rect;
                    let apart = rect.right() <= other.x
                        || other.right() <= rect.x
                        || !rect.crosses(other.y, other.bottom());
                    assert!(apart, "{control:?} is over {other:?} at {width}");
                }
            }
        }
    }

    #[test]
    fn a_large_folder_shows_in_steps() {
        let clips = |page: &Page| {
            let is_clip = |c: &&Control| matches!(c.id, Id::Clip(_));
            page.controls.iter().filter(is_clip).count()
        };
        let large = page(&snapshot(60), 720.);
        assert_eq!(clips(&large), CLIPS_FIRST);
        assert!(large.control(Id::More).is_some());
        let small = page(&snapshot(24), 720.);
        assert_eq!(clips(&small), 24);
        assert!(small.control(Id::More).is_none());
    }

    #[test]
    fn names_stay_with_their_video_or_program() {
        let old = snapshot(5);
        let mut new = old.clone();
        new.videos.remove(1);
        new.config.pause_apps.remove(0);
        assert_eq!(Id::Clip(0).follow(&old, &new), Some(Id::Clip(0)));
        assert_eq!(Id::Clip(1).follow(&old, &new), None);
        assert_eq!(Id::Clip(4).follow(&old, &new), Some(Id::Clip(3)));
        assert_eq!(Id::App(0).follow(&old, &new), None);
        assert_eq!(Id::App(1).follow(&old, &new), Some(Id::App(0)));
        assert_eq!(Id::Next.follow(&old, &new), Some(Id::Next));

        let mut numbers = Numbers::default();
        numbers.add(&old);
        let before = numbers.of(Id::Clip(4), &old);
        let gone = numbers.of(Id::Clip(1), &old);
        numbers.open_menu(3);
        let menu = numbers.of(Id::Menu(0), &old);
        new.videos.push("new.mp4".into());
        numbers.add(&new);
        numbers.open_menu(2);
        assert_eq!(numbers.of(Id::Clip(3), &new), before);
        assert_ne!(numbers.of(Id::Menu(0), &new), menu);
        let page = page(&new, 720.);
        let ids = page.controls.iter().map(|control| control.id);
        let all: Vec<_> = ids
            .chain([Id::Menu(0), Id::Menu(1)])
            .map(|id| numbers.of(id, &new))
            .collect();
        assert!(!all.contains(&gone) && !all.contains(&menu));
        let different: std::collections::HashSet<_> = all.iter().collect();
        assert_eq!(different.len(), all.len());
    }

    #[test]
    fn a_point_finds_its_control() {
        let page = page(&snapshot(5), 720.);
        for control in &page.controls {
            let rect = control.rect;
            let found = page.hit(rect.x + rect.w / 2., rect.y + rect.h / 2.);
            assert_eq!(found, Some(control));
        }
        assert_eq!(page.hit(1., 1.), None);
        // Just above the switch, but in its row.
        let switch = page.control(Id::Saver).unwrap();
        assert_eq!(
            page.hit(switch.rect.x + 1., switch.rect.y - 4.),
            Some(switch)
        );
    }

    #[test]
    fn tab_visits_each_control_and_the_grid_once() {
        let page = page(&snapshot(5), 720.);
        let mut seen = Vec::new();
        let mut at = None;
        loop {
            at = page.tab(at, false);
            if seen.contains(&at) {
                break;
            }
            seen.push(at);
        }
        assert_eq!(seen[0], Some(Id::ChooseVideo));
        // The tile of the current video stands for the grid.
        assert!(seen.contains(&Some(Id::Clip(2))));
        let still = page.control(Id::Still).unwrap();
        assert!(!still.enabled && !seen.contains(&Some(Id::Still)));
        assert_eq!(seen.len(), page.controls.len() - 4 - 1);
        // From another tile, and back.
        assert_eq!(page.tab(Some(Id::Clip(4)), false), Some(Id::Interval));
        assert_eq!(page.tab(Some(Id::Clip(4)), true), Some(Id::Pause));
        assert_eq!(page.tab(Some(Id::Interval), true), Some(Id::Clip(2)));
        assert_eq!(page.tab(None, true), Some(Id::Restore));
    }

    #[test]
    fn without_sundown_only_start_is_left() {
        let now = Snapshot {
            link: Link::NotRunning,
            ..Snapshot::default()
        };
        let page = page(&now, 720.);
        assert_eq!(page.controls.len(), 1);
        assert_eq!(page.controls[0].id, Id::Start);
        assert_eq!(status_text(&now), "Sundown is not running");
    }

    #[test]
    fn unread_settings_are_not_shown() {
        let mut now = snapshot(5);
        now.known = false;
        let input = Input {
            now: &now,
            picking: false,
            limit: CLIPS_FIRST,
            width: 900.,
        };
        let page = build(&input, &Letters);
        assert!(page.control(Id::Pause).is_some());
        assert!(page.control(Id::Saver).is_none());
        assert!(page.control(Id::Playlist).is_none());
    }

    #[test]
    fn the_pause_button_follows_sundown() {
        let mut now = snapshot(1);
        now.status.reason = "manual".into();
        assert!(now.paused());
        now.link = Link::NotRunning;
        assert!(!now.paused());
    }

    #[test]
    fn cannot_start_sundown_while_checking() {
        let now = Snapshot::default();
        assert!(page(&now, 720.).controls.is_empty());
        assert_eq!(status_text(&now), "Checking Sundown…");
    }

    #[test]
    fn wide_windows_use_two_columns() {
        let now = snapshot(3);
        let narrow = page(&now, 990.);
        let wide = page(&now, 1000.);
        let y = |page: &Page, id| page.control(id).unwrap().rect.y;
        assert!(y(&narrow, Id::Autostart) > y(&narrow, Id::AddApp));
        assert!(y(&wide, Id::Autostart) < y(&wide, Id::AddApp));
        assert!(wide.height < narrow.height);
    }

    #[test]
    fn menus_offer_what_is_not_there_yet() {
        let mut now = snapshot(1);
        assert_eq!(Menu::programs(&now).len(), 1);
        now.status.last_app = Some("game.exe".into());
        assert_eq!(Menu::programs(&now)[0].text, "game.exe (last used)");
        now.config.pause_apps.push("game.exe".into());
        assert_eq!(Menu::programs(&now).len(), 1);

        let bounds = Rect::new(0., 0., 700., 600.);
        let anchor = Rect::new(400., 100., 100., 32.);
        let entries = Menu::intervals(&now);
        let mut menu = Menu::open(Id::Interval, anchor, entries, bounds, &Letters);
        for index in 0..INTERVALS.len() {
            let entry = menu.entry(index);
            assert_eq!(menu.hit(entry.x + 5., entry.y + 5.), Some(index));
        }
        assert_eq!(menu.hit(1., 1.), None);
        menu.step(true);
        assert_eq!(menu.at, Some(INTERVALS.len() - 1));
        menu.step(false);
        assert_eq!(menu.at, Some(0));
    }
}
