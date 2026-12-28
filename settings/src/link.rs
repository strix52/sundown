//! The connection to `sundown.exe`: what it reports, and the commands it takes.
//! Every call here can block, so the window runs them in the background.

use std::path::{Path, PathBuf};

use sundown_shared::client::{self, Reply};
use sundown_shared::config::{self, Config};
use sundown_shared::protocol::{
    COPY_TOGGLE_APP, ID_AUTOSTART, ID_PAUSE_ON, ID_RESUME, ID_SAVER, Status,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Link {
    #[default]
    NotRunning,
    /// Sundown 0.2 or older: it takes no commands from this window.
    TooOld,
    Ready,
}

/// Everything the window shows, read in one go.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub link: Link,
    pub status: Status,
    pub config: Config,
    pub autostart: bool,
    /// The playlist folder, or the folder of the current video.
    pub folder: Option<PathBuf>,
    pub videos: Vec<PathBuf>,
    /// False while no read of the settings file has worked: `config` then holds
    /// defaults that are not the settings of the user.
    pub known: bool,
    /// Why the settings file cannot be read.
    pub problem: Option<String>,
    /// Why the folder cannot be read.
    pub folder_problem: Option<String>,
}

impl Snapshot {
    /// Everything but the videos, because a folder on a sleeping or lost drive
    /// can take seconds. `last` stands in for a settings file that is in use.
    pub fn without_videos(last: Option<Config>) -> Self {
        let mut known = true;
        let (config, problem) = match Config::load() {
            Ok(config) => (config, None),
            Err(error) => (
                last.unwrap_or_else(|| {
                    known = false;
                    Config::default()
                }),
                Some(format!("Cannot read the settings of Sundown: {error}")),
            ),
        };
        let (link, status) = match client::find() {
            None => (Link::NotRunning, None),
            Some(hwnd) => match client::status(hwnd) {
                Some(status) => (Link::Ready, Some(status)),
                None => (Link::TooOld, None),
            },
        };
        let status = status.unwrap_or_else(|| Status {
            video: config.video.clone(),
            ..Status::default()
        });
        let folder = config
            .playlist
            .clone()
            .or_else(|| Some(status.video.as_deref()?.parent()?.to_path_buf()));
        Self {
            videos: Vec::new(),
            autostart: config::autostart_enabled(),
            link,
            status,
            config,
            folder,
            known,
            problem,
            folder_problem: None,
        }
    }

    /// Takes the result of a read of `folder`.
    pub fn set_videos(&mut self, read: std::io::Result<Vec<PathBuf>>) {
        (self.videos, self.folder_problem) = match read {
            Ok(videos) => (videos, None),
            Err(error) => (Vec::new(), Some(format!("Cannot read the folder: {error}"))),
        };
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// A `WM_COMMAND` id from `protocol`.
    Id(u32),
    /// A `WM_COPYDATA` kind from `protocol`, with its text.
    Text(usize, std::ffi::OsString),
    /// Starts `sundown.exe` from this program's folder.
    Start,
}

impl Command {
    pub fn path(kind: usize, path: &Path) -> Self {
        Self::Text(kind, path.as_os_str().to_owned())
    }

    /// True when the same command again would undo the first one.
    pub fn switches(&self) -> bool {
        matches!(
            self,
            Self::Id(ID_SAVER | ID_AUTOSTART) | Self::Text(COPY_TOGGLE_APP, _)
        )
    }

    /// Returns after Sundown has handled the command.
    pub fn run(self) -> Result<(), String> {
        if let Self::Start = self {
            return start();
        }
        let hwnd = client::find().ok_or("Sundown is not running.")?;
        let (reply, failure) = match self {
            Self::Id(id) => (
                client::command(hwnd, id),
                match id {
                    // These two always work; only the save can fail.
                    ID_PAUSE_ON | ID_RESUME => "Sundown did this, but could not save it.",
                    _ => "Sundown could not do that.",
                }
                .to_owned(),
            ),
            Self::Text(kind, text) => (
                client::text(hwnd, kind, &text),
                format!("Sundown cannot use {}.", text.to_string_lossy()),
            ),
            Self::Start => return Ok(()),
        };
        match reply {
            Reply::Done => Ok(()),
            Reply::Busy => {
                Err("Sundown is busy. Close its tray menu or file dialog and try again.".into())
            }
            Reply::Failed => Err(failure),
            Reply::NoAnswer => Err("Sundown did not answer.".into()),
        }
    }
}

fn start() -> Result<(), String> {
    let exe = std::env::current_exe()
        .map_err(|error| error.to_string())?
        .with_file_name("sundown.exe");
    std::process::Command::new(&exe)
        .spawn()
        .map_err(|error| format!("Could not start {}: {error}", exe.display()))?;
    // Its window appears a moment later.
    for _ in 0..60 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        if client::find().and_then(client::status).is_some() {
            return Ok(());
        }
    }
    Err("Sundown did not start.".into())
}
