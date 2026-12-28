//! Everything that can block runs on a thread of its own and reports back to
//! the window with a message.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use sundown_shared::config::Config;
use sundown_shared::{dialog, playlist};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::link::{Command, Snapshot};
use crate::thumbnail::{self, Image};

/// Tells the window that an event waits for it.
pub const WM_EVENTS: u32 = WM_APP;
const REFRESH: Duration = Duration::from_millis(500);
/// Twice the size of their places, for screens at 200%.
const HERO: (u32, u32) = (640, 360);
const CLIP: (u32, u32) = (256, 144);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Video,
    Folder,
    Program,
}

pub enum Event {
    Read(Reading),
    /// The videos of a folder. They come later, because a lost drive is slow.
    Listed(PathBuf, std::io::Result<Vec<PathBuf>>),
    /// A command ended. The reading is from after that.
    Ran(Command, Result<(), String>, Reading),
    Picked(Pick, Result<Option<PathBuf>, String>),
    Picture {
        path: PathBuf,
        large: bool,
        image: Option<Image>,
    },
}

/// Two threads read at the same time, so an old reading can arrive after a new
/// one. The number tells which one started later.
pub struct Reading {
    pub number: u64,
    pub now: Box<Snapshot>,
}

#[derive(Clone)]
pub struct Workers {
    out: Arc<Reports>,
    pictures: Sender<(PathBuf, bool)>,
    commands: Sender<(Command, Option<Config>)>,
}

struct Reports {
    events: Sender<Event>,
    window: AtomicIsize,
    readings: AtomicU64,
}

impl Workers {
    /// Starts to read at once, before there is a window.
    pub fn start() -> (Self, Receiver<Event>) {
        let (events, receiver) = channel();
        let (pictures, wanted) = channel::<(PathBuf, bool)>();
        let (commands, queued) = channel::<(Command, Option<Config>)>();
        let this = Self {
            out: Arc::new(Reports {
                events,
                window: 0.into(),
                readings: 0.into(),
            }),
            pictures,
            commands,
        };
        let refresh = this.out.clone();
        std::thread::spawn(move || {
            let mut last = None;
            loop {
                let reading = refresh.read(last);
                last = reading.now.known.then(|| reading.now.config.clone());
                let folder = reading.now.folder.clone();
                if !refresh.send(Event::Read(reading)) || folder.is_some_and(|f| !refresh.list(f)) {
                    break;
                }
                std::thread::sleep(REFRESH);
            }
        });
        let loader = this.out.clone();
        std::thread::spawn(move || {
            let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
            for (path, large) in wanted {
                let (width, height) = if large { HERO } else { CLIP };
                let image = initialized
                    .then(|| thumbnail::load(&path, width, height))
                    .flatten();
                if !loader.send(Event::Picture { path, large, image }) {
                    break;
                }
            }
            if initialized {
                unsafe { CoUninitialize() };
            }
        });
        let runner = this.out.clone();
        std::thread::spawn(move || {
            // A later click must reach Sundown after an earlier one.
            for (command, last) in queued {
                let result = command.clone().run();
                let reading = runner.read(last);
                if !runner.send(Event::Ran(command, result, reading)) {
                    break;
                }
            }
        });
        (this, receiver)
    }

    pub fn attach(&self, hwnd: HWND) {
        self.out.window.store(hwnd.0 as isize, Ordering::Release);
    }

    /// Reads a new folder at once, also while a read of the old one still waits.
    pub fn list(&self, folder: PathBuf) {
        let out = self.out.clone();
        std::thread::spawn(move || out.list(folder));
    }

    pub fn run(&self, command: Command, last: Option<Config>) {
        let _ = self.commands.send((command, last));
    }

    pub fn load_picture(&self, path: &Path, large: bool) {
        let _ = self.pictures.send((path.to_owned(), large));
    }

    /// Shows a file dialog. It needs a single-threaded apartment of its own.
    pub fn pick(&self, pick: Pick, owner: HWND, video: Option<PathBuf>, folder: Option<PathBuf>) {
        let out = self.out.clone();
        let owner = owner.0 as isize;
        std::thread::spawn(move || {
            let owner = HWND(owner as *mut _);
            let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok();
            let picked = initialized
                .map(|()| {
                    let picked = match pick {
                        Pick::Video => dialog::choose_video(owner, video.as_deref()),
                        Pick::Folder => dialog::choose_folder(owner, folder.as_deref()),
                        Pick::Program => dialog::choose_program(owner),
                    };
                    unsafe { CoUninitialize() };
                    picked
                })
                .and_then(|picked| picked);
            out.send(Event::Picked(pick, picked.map_err(|error| error.message())));
        });
    }
}

impl Reports {
    fn send(&self, event: Event) -> bool {
        if self.events.send(event).is_err() {
            return false;
        }
        let hwnd = self.window.load(Ordering::Acquire);
        if hwnd != 0 {
            let hwnd = HWND(hwnd as *mut _);
            let _ = unsafe { PostMessageW(Some(hwnd), WM_EVENTS, WPARAM(0), LPARAM(0)) };
        }
        true
    }

    fn list(&self, folder: PathBuf) -> bool {
        let videos = playlist::videos(&folder);
        self.send(Event::Listed(folder, videos))
    }

    fn read(&self, last: Option<Config>) -> Reading {
        let number = self.readings.fetch_add(1, Ordering::Relaxed) + 1;
        let now = Box::new(Snapshot::without_videos(last));
        Reading { number, now }
    }
}
