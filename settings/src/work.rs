//! Everything that can block runs on a thread of its own and reports back to
//! the window with a message.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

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
    /// A command ended. The number counts the commands.
    Ran(Command, Result<(), String>, u64),
    Picked(Pick, Result<Option<PathBuf>, String>),
    Picture {
        path: PathBuf,
        large: bool,
        image: Option<Image>,
    },
}

pub struct Reading {
    /// How many commands had ended when the read began.
    pub ran: u64,
    pub now: Box<Snapshot>,
}

#[derive(Clone)]
pub struct Workers {
    out: Arc<Reports>,
    pictures: Sender<(PathBuf, bool)>,
    commands: Sender<Command>,
}

struct Reports {
    events: Sender<Event>,
    window: AtomicIsize,
    /// How many commands have ended.
    ran: AtomicU64,
    scans: Mutex<Scans>,
}

/// The reads of folders. Each has a thread, so that a lost drive holds up
/// nothing else.
#[derive(Default)]
struct Scans {
    /// The number of the newest read.
    number: u64,
    /// The folder that it reads now.
    folder: Option<PathBuf>,
}

impl Scans {
    /// The number for a new read. `None` while the same folder is being read.
    fn start(&mut self, folder: &Path) -> Option<u64> {
        if self.folder.as_deref() == Some(folder) {
            return None;
        }
        self.number += 1;
        self.folder = Some(folder.to_owned());
        Some(self.number)
    }

    /// False for a read that a newer one has replaced.
    fn end(&mut self, number: u64) -> bool {
        let newest = number == self.number;
        if newest {
            self.folder = None;
        }
        newest
    }
}

impl Workers {
    /// Starts to read at once, before there is a window.
    pub fn start() -> (Self, Receiver<Event>) {
        let (events, receiver) = channel();
        let (pictures, wanted) = channel::<(PathBuf, bool)>();
        let (commands, queued) = channel::<Command>();
        let (refresh, refreshes) = channel::<()>();
        let this = Self {
            out: Arc::new(Reports {
                events,
                window: 0.into(),
                ran: 0.into(),
                scans: Mutex::default(),
            }),
            pictures,
            commands,
        };
        let reader = this.out.clone();
        std::thread::spawn(move || {
            let mut last = None;
            loop {
                let ran = reader.ran.load(Ordering::Acquire);
                let now = Box::new(Snapshot::without_videos(last));
                last = now.known.then(|| now.config.clone());
                let folder = now.folder.clone();
                if !reader.send(Event::Read(Reading { ran, now })) {
                    break;
                }
                if let Some(folder) = folder {
                    Reports::list(&reader, folder);
                }
                // A command asks for a read at once.
                if refreshes.recv_timeout(REFRESH) == Err(RecvTimeoutError::Disconnected) {
                    break;
                }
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
            for command in queued {
                let result = command.clone().run();
                let number = runner.ran.fetch_add(1, Ordering::AcqRel) + 1;
                if !runner.send(Event::Ran(command, result, number)) || refresh.send(()).is_err() {
                    break;
                }
            }
        });
        (this, receiver)
    }

    pub fn attach(&self, hwnd: HWND) {
        self.out.window.store(hwnd.0 as isize, Ordering::Release);
    }

    pub fn run(&self, command: Command) {
        let _ = self.commands.send(command);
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

    fn list(this: &Arc<Self>, folder: PathBuf) {
        let Some(number) = this.scans.lock().unwrap().start(&folder) else {
            return;
        };
        let this = this.clone();
        std::thread::spawn(move || {
            let videos = playlist::videos(&folder);
            // Locked until it is sent, so that a newer list comes later.
            let mut scans = this.scans.lock().unwrap();
            if scans.end(number) {
                this.send(Event::Listed(folder, videos));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_read_of_a_folder_does_not_replace_a_newer_one() {
        let (a, b) = (Path::new("a"), Path::new("b"));
        let mut scans = Scans::default();
        let first = scans.start(a).unwrap();
        assert_eq!(scans.start(a), None);
        let second = scans.start(b).unwrap();
        let third = scans.start(a).unwrap();
        assert!(!scans.end(first));
        assert_eq!(scans.start(a), None);
        assert!(scans.end(third));
        assert!(!scans.end(second));
        assert!(scans.start(a).is_some());
    }
}
