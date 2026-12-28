//! `%APPDATA%\Sundown\config.ini` and the per-user Run entry.

use std::fs;
use std::io::{self, Write as _};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows::core::{PCWSTR, Result, w};

pub const APP_DIR: &str = "Sundown";
/// `DWPOS_FILL`: fill the screen and crop, as Sundown shows videos.
const FILL: i32 = 4;
const FILE: &str = "config.ini";
/// An antivirus or backup program can hold the file for a moment.
const TRIES: u32 = 5;
const TRY_AGAIN: Duration = Duration::from_millis(30);
const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE: PCWSTR = w!("Sundown");

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub video: Option<PathBuf>,
    pub paused: bool,
    /// Pause while Energy Saver or Battery Saver is on. Off by default.
    pub pause_on_energy_saver: bool,
    /// Pause while one of these programs is in front. Lower-case exe names.
    pub pause_apps: Vec<String>,
    /// Folder whose videos play in turn.
    pub playlist: Option<PathBuf>,
    /// Minutes between playlist videos. 0 changes only by hand.
    pub playlist_minutes: u32,
    /// The Windows wallpaper from before Sundown set a still, and its position
    /// (`DESKTOP_WALLPAPER_POSITION`).
    pub original_wallpaper: Option<PathBuf>,
    pub original_position: i32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            video: None,
            paused: false,
            pause_on_energy_saver: false,
            pause_apps: Vec::new(),
            playlist: None,
            playlist_minutes: 30,
            original_wallpaper: None,
            original_position: FILL,
        }
    }
}

pub fn dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|base| PathBuf::from(base).join(APP_DIR))
}

/// The folder from before the app was renamed.
pub fn old_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|base| PathBuf::from(base).join("Lull"))
}

/// Copies the settings of Lull on the first start of Sundown.
pub fn import_old() -> bool {
    let (Some(old), Some(new)) = (old_dir(), dir()) else {
        return false;
    };
    let new = new.join(FILE);
    !new.exists() && fs::copy(old.join(FILE), new).is_ok()
}

/// Renames a config file that cannot be read to `config.ini.bad`, so that a
/// save cannot destroy it. Earlier ones stay: the next is `config.ini.bad2`.
pub fn set_aside() -> io::Result<()> {
    set_aside_in(&dir().ok_or_else(no_dir)?)
}

fn set_aside_in(dir: &Path) -> io::Result<()> {
    let mut to = dir.join("config.ini.bad");
    let mut number = 2;
    // `try_exists` fails when Windows cannot tell. Then keep the file.
    while to.try_exists()? {
        to = dir.join(format!("config.ini.bad{number}"));
        number += 1;
    }
    match fs::rename(dir.join(FILE), to) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn no_dir() -> io::Error {
    io::Error::other("APPDATA is not set")
}

/// Runs `work` again while another program holds the file. A missing file and
/// bad contents do not change by waiting.
fn persist<T>(mut work: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    for _ in 1..TRIES {
        match work() {
            Err(error)
                if !matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::InvalidData
                ) =>
            {
                std::thread::sleep(TRY_AGAIN);
            }
            result => return result,
        }
    }
    work()
}

impl Config {
    /// The defaults when there is no file yet. An error means that there is a
    /// file, but it cannot be read.
    pub fn load() -> io::Result<Self> {
        dir().map_or_else(|| Ok(Self::default()), |dir| Self::load_from(&dir))
    }

    fn load_from(dir: &Path) -> io::Result<Self> {
        match persist(|| fs::read_to_string(dir.join(FILE))) {
            // Some editors add a byte order mark.
            Ok(text) => Ok(Self::parse(text.trim_start_matches('\u{feff}'))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
        }
    }

    pub fn parse(text: &str) -> Self {
        let mut config = Self::default();
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with(['#', ';', '[']) {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            match key.trim().to_ascii_lowercase().as_str() {
                "video" => config.video = path(value),
                "pause_apps" => {
                    config.pause_apps = value
                        .split(';')
                        .map(|name| name.trim().to_lowercase())
                        .filter(|name| !name.is_empty())
                        .collect();
                }
                "playlist" => config.playlist = path(value),
                "playlist_minutes" => {
                    config.playlist_minutes = value.parse().unwrap_or(config.playlist_minutes);
                }
                "original_wallpaper" => config.original_wallpaper = path(value),
                "original_position" => {
                    config.original_position = value.parse().unwrap_or(FILL);
                }
                "paused" => config.paused = is_true(value),
                "pause_on_energy_saver" => config.pause_on_energy_saver = is_true(value),
                _ => {}
            }
        }
        config
    }

    pub fn to_text(&self) -> String {
        let text = |path: &Option<PathBuf>| {
            path.as_deref()
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        format!(
            "# Sundown settings\r\nvideo={}\r\npaused={}\r\n\
             pause_on_energy_saver={}\r\npause_apps={}\r\nplaylist={}\r\n\
             playlist_minutes={}\r\noriginal_wallpaper={}\r\noriginal_position={}\r\n",
            text(&self.video),
            self.paused,
            self.pause_on_energy_saver,
            self.pause_apps.join(";"),
            text(&self.playlist),
            self.playlist_minutes,
            text(&self.original_wallpaper),
            self.original_position,
        )
    }

    pub fn save(&self) -> io::Result<()> {
        self.save_to(&dir().ok_or_else(no_dir)?)
    }

    /// Replaces the file in one step, so a crash leaves the old or the new one.
    fn save_to(&self, dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        let temp = dir.join("config.ini.tmp");
        persist(|| {
            let mut file = fs::File::create(&temp)?;
            file.write_all(self.to_text().as_bytes())?;
            file.sync_all()
        })?;
        persist(|| fs::rename(&temp, dir.join(FILE)))
    }
}

fn path(value: &str) -> Option<PathBuf> {
    (!value.is_empty()).then(|| PathBuf::from(value))
}

fn is_true(value: &str) -> bool {
    matches!(value.to_ascii_lowercase().as_str(), "true" | "1" | "yes")
}

pub fn autostart_enabled() -> bool {
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            RUN_VALUE,
            RRF_RT_REG_SZ,
            None,
            None,
            None,
        ) == ERROR_SUCCESS
    }
}

pub fn set_autostart(enabled: bool) -> Result<()> {
    unsafe {
        if !enabled {
            return RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE).ok();
        }
        let exe = std::env::current_exe()?;
        let mut command: Vec<u16> = "\"".encode_utf16().collect();
        command.extend(exe.as_os_str().encode_wide());
        command.extend("\"\0".encode_utf16());
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            RUN_VALUE,
            REG_SZ.0,
            Some(command.as_ptr().cast()),
            (command.len() * 2) as u32,
        )
        .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let config = Config {
            video: Some(PathBuf::from(r"D:\Videos\a b=c.mp4")),
            paused: true,
            pause_on_energy_saver: true,
            pause_apps: vec!["game.exe".into(), "my editor.exe".into()],
            playlist: Some(PathBuf::from(r"D:\Videos")),
            playlist_minutes: 0,
            original_wallpaper: Some(PathBuf::from(r"D:\Pictures\a.jpg")),
            original_position: 2,
        };
        assert_eq!(Config::parse(&config.to_text()), config);
    }

    #[test]
    fn tolerates_junk_and_defaults() {
        let config = Config::parse("[main]\n; note\n Video = x.mp4 \nrenderer=bogus\nnoise\n");
        assert_eq!(config.video, Some(PathBuf::from("x.mp4")));
        assert!(!config.paused);
        assert!(!config.pause_on_energy_saver);
        assert!(Config::parse("pause_on_energy_saver=1").pause_on_energy_saver);
        assert_eq!(Config::parse(""), Config::default());
        assert_eq!(
            Config::parse("pause_apps= Game.EXE ;; b.exe;").pause_apps,
            ["game.exe", "b.exe"]
        );
        assert_eq!(Config::parse("playlist_minutes=soon").playlist_minutes, 30);
    }

    /// A new empty folder, removed at the end of the test.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let id = std::process::id();
            let folder = std::env::temp_dir().join(format!("sundown-{name}-{id}"));
            let _ = fs::remove_dir_all(&folder);
            fs::create_dir_all(&folder).unwrap();
            Self(folder)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_missing_file_gives_defaults_but_an_unreadable_one_is_an_error() {
        let folder = Folder::new("unreadable");
        assert_eq!(Config::load_from(&folder.0).unwrap(), Config::default());

        fs::write(folder.0.join(FILE), b"video=\xff\xfe.mp4").unwrap();
        assert!(Config::load_from(&folder.0).is_err());

        set_aside_in(&folder.0).unwrap();
        assert!(folder.0.join("config.ini.bad").is_file());
        assert_eq!(Config::load_from(&folder.0).unwrap(), Config::default());
        // Nothing left to set aside is not an error.
        set_aside_in(&folder.0).unwrap();

        // A second bad file does not replace the first.
        fs::write(folder.0.join(FILE), "second").unwrap();
        set_aside_in(&folder.0).unwrap();
        assert_ne!(
            fs::read(folder.0.join("config.ini.bad")).unwrap(),
            b"second"
        );
        assert_eq!(
            fs::read(folder.0.join("config.ini.bad2")).unwrap(),
            b"second"
        );
    }

    #[test]
    fn a_save_that_fails_leaves_the_old_file() {
        let folder = Folder::new("blocked");
        let old = Config {
            video: Some(PathBuf::from(r"D:\a.mp4")),
            ..Config::default()
        };
        old.save_to(&folder.0).unwrap();
        // A folder with the name of the temporary file blocks the save.
        fs::create_dir(folder.0.join("config.ini.tmp")).unwrap();
        assert!(Config::default().save_to(&folder.0).is_err());
        assert_eq!(Config::load_from(&folder.0).unwrap(), old);
    }

    #[test]
    fn waits_for_a_program_that_holds_the_file() {
        use std::os::windows::fs::OpenOptionsExt as _;

        let folder = Folder::new("held");
        let config = Config {
            video: Some(PathBuf::from(r"D:\a.mp4")),
            ..Config::default()
        };
        config.save_to(&folder.0).unwrap();
        // No sharing at all, as a backup program may open it.
        let holder = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(folder.0.join(FILE))
            .unwrap();
        assert!(Config::load_from(&folder.0).is_err());
        let release = std::thread::spawn(move || {
            std::thread::sleep(TRY_AGAIN);
            drop(holder);
        });
        assert_eq!(Config::load_from(&folder.0).unwrap(), config);
        release.join().unwrap();
    }

    #[test]
    fn saves_over_an_old_file_and_accepts_a_byte_order_mark() {
        let folder = Folder::new("save");
        fs::write(folder.0.join(FILE), "\u{feff}video=old.mp4\n").unwrap();
        let old = Config::load_from(&folder.0).unwrap();
        assert_eq!(old.video, Some(PathBuf::from("old.mp4")));
        let new = Config {
            paused: true,
            ..old
        };
        new.save_to(&folder.0).unwrap();
        assert_eq!(Config::load_from(&folder.0).unwrap(), new);
    }
}
