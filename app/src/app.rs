//! Playback policy. Every input becomes an [`Event`]; [`App::apply`] then
//! reconciles the renderer with the current pause reasons.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::Foundation::TimeSpan;
use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::System::Power::{
    GetSystemPowerStatus, HPOWERNOTIFY, RegisterPowerSettingNotification, SYSTEM_POWER_STATUS,
    UnregisterPowerSettingNotification,
};
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows::Win32::System::SystemServices::{
    GUID_CONSOLE_DISPLAY_STATE, GUID_POWER_SAVING_STATUS,
};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::UI::WindowsAndMessaging::{
    DEVICE_NOTIFY_WINDOW_HANDLE, KillTimer, SetTimer, SetWindowTextW,
};
use windows::core::{GUID, HSTRING, Result};

use crate::config::{self, Config};
use crate::desktop::{self, Desktop, ForegroundApp};
use crate::frame_server::{OpenError, Player};
use crate::log::log;
use crate::policy::{Backoff, Coverage, Losses, Now, Pauses, Step, next_step, reason};
use crate::protocol::{SETTINGS_EXE, State, Status};
use crate::tray::{Glyph, Tray};
use crate::{playlist, still};

pub const TIMER_POLL: usize = 1;
pub const TIMER_RELEASE: usize = 2;
pub const TIMER_MISSING: usize = 3;
pub const TIMER_CONFIG: usize = 4;
const POLL_MS: u32 = 250;
const RELEASE_MS: u32 = 20_000;
/// How often to look for a video that is not there, for example on a drive that
/// connects late. The wait doubles up to the longest.
const MISSING_MS: u32 = 10_000;
const MISSING_LONGEST_MS: u32 = 5 * 60_000;
/// How often to try a config file that could not be read.
const CONFIG_MS: u32 = 5_000;

/// Windows 11 Energy Saver status (winnt.h). The `windows` crate does not
/// declare it. Values: 0 off, 1 standard, 2 high savings.
pub const GUID_ENERGY_SAVER_STATUS: GUID = GUID::from_u128(0x550e8400_e29b_41d4_a716_446655440000);

pub enum Event {
    Start,
    Tick,
    Release,
    /// Looks again for a missing video.
    Missing,
    /// Tries the config file again, after it could not be read.
    ReadConfig,
    /// Another window came to the front.
    Foreground,
    Reason(u8, bool),
    Video(PathBuf),
    NextVideo,
    Playlist(Option<PathBuf>),
    PlaylistMinutes(u32),
    /// Adds the program to the pause list, or removes it.
    ToggleApp(String),
    UseStill,
    RestoreWallpaper,
    TogglePause,
    SetPaused(bool),
    ToggleSaverPause,
    /// The file has a video that this PC can open.
    MediaOpened(usize),
    MediaFailed(usize),
    DeviceLost(usize),
    TaskbarCreated,
    DisplayChanged,
}

/// Field order matters: the player detaches from the host window before the
/// window is destroyed.
struct Active {
    player: Player,
    desktop: Desktop,
    /// True while paused, and while the player has no decoder.
    paused: bool,
}

impl Active {
    fn now(&self) -> Now {
        if self.player.is_released() {
            Now::Released
        } else if self.paused {
            Now::Paused
        } else {
            Now::Playing
        }
    }
}

/// Process memory for the log: working set and private bytes, in MB.
struct Memory;

impl std::fmt::Display for Memory {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let mut counters = PROCESS_MEMORY_COUNTERS_EX {
            cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            ..Default::default()
        };
        let ok = unsafe {
            GetProcessMemoryInfo(
                GetCurrentProcess(),
                (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>(),
                counters.cb,
            )
        }
        .is_ok();
        if !ok {
            return f.write_str("memory unknown");
        }
        const MB: f64 = 1024.0 * 1024.0;
        write!(
            f,
            "working set {:.1} MB, private {:.1} MB",
            counters.WorkingSetSize as f64 / MB,
            counters.PrivateUsage as f64 / MB
        )
    }
}

/// The settings that a chosen video changes at once.
struct Before {
    playlist: Option<PathBuf>,
    paused: bool,
}

pub struct App {
    hwnd: HWND,
    config: Config,
    /// The config file could not be read. It is set aside before a save.
    unread: bool,
    /// The last save failed, so the file is behind `config`.
    save_failed: bool,
    /// The video in the config file.
    saved_video: Option<PathBuf>,
    pauses: Pauses,
    failed: bool,
    /// The wait before the next look for a missing video, while `failed`.
    missing_ms: Option<u32>,
    /// False until `Event::Start`: queued startup events only update state.
    started: bool,
    /// The chosen video is saved to the config only after it opens.
    unsaved_video: bool,
    /// What to put back when the chosen video does not open.
    before: Option<Before>,
    losses: Losses,
    active: Option<Active>,
    /// Where the next player starts after a rebuild of the desktop window.
    resume_at: Option<TimeSpan>,
    /// When the current playlist video was chosen.
    video_since: Instant,
    /// Playlist videos that failed since one was last chosen on purpose.
    playlist_failures: usize,
    foreground: ForegroundApp,
    /// The last program in front other than the shell and Sundown.
    last_app: Option<String>,
    generation: usize,
    polling: bool,
    release_armed: bool,
    /// Spaces out attempts to get a window on the desktop.
    attach: Backoff,
    /// The current series of failed attempts is in the log.
    attach_logged: bool,
    status: String,
    /// The last status given to the settings window.
    published: String,
    coverage: Coverage,
    power: Vec<HPOWERNOTIFY>,
    session: bool,
    tray: Tray,
}

impl App {
    pub fn new(hwnd: HWND, config: Config, unread: bool) -> Result<Self> {
        let tray = Tray::new(hwnd)?;
        if !tray.add() {
            log!("Tray icon not added yet; waiting for TaskbarCreated");
        }
        let mut power = Vec::new();
        for guid in [
            GUID_CONSOLE_DISPLAY_STATE,
            GUID_POWER_SAVING_STATUS,
            GUID_ENERGY_SAVER_STATUS,
        ] {
            match unsafe {
                RegisterPowerSettingNotification(HANDLE(hwnd.0), &guid, DEVICE_NOTIFY_WINDOW_HANDLE)
            } {
                Ok(handle) => power.push(handle),
                Err(error) => log!("Power notification {guid:?} unavailable: {error}"),
            }
        }
        let session = unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) }
            .inspect_err(|error| log!("Session notifications unavailable: {error}"))
            .is_ok();

        let mut pauses = Pauses::new(config.pause_on_energy_saver);
        pauses.set(reason::MANUAL, config.paused);
        let mut status = SYSTEM_POWER_STATUS::default();
        if unsafe { GetSystemPowerStatus(&mut status) }.is_ok() && status.SystemStatusFlag == 1 {
            pauses.set(reason::SAVER, true);
        }
        log!(
            "Started: version {}, video {:?}",
            env!("CARGO_PKG_VERSION"),
            config.video.as_deref().map(Path::display)
        );
        if unread {
            unsafe { SetTimer(Some(hwnd), TIMER_CONFIG, CONFIG_MS, None) };
            tray.balloon(
                "Sundown",
                "Sundown cannot read its settings and uses the defaults. It tries again until \
                 you change something. Then it keeps the old file as config.ini.bad.",
            );
        }
        Ok(Self {
            hwnd,
            saved_video: config.video.clone(),
            config,
            unread,
            save_failed: false,
            pauses,
            failed: false,
            missing_ms: None,
            started: false,
            unsaved_video: false,
            before: None,
            losses: Losses::default(),
            active: None,
            resume_at: None,
            video_since: Instant::now(),
            playlist_failures: 0,
            foreground: ForegroundApp::default(),
            last_app: None,
            generation: 0,
            polling: false,
            release_armed: false,
            attach: Backoff::default(),
            attach_logged: false,
            status: String::new(),
            published: String::new(),
            coverage: Coverage::default(),
            power,
            session,
            tray,
        })
    }

    pub fn pause_on_energy_saver(&self) -> bool {
        self.config.pause_on_energy_saver
    }

    pub fn manually_paused(&self) -> bool {
        self.pauses.has(reason::MANUAL)
    }

    /// True when the tray click should open the file chooser instead.
    pub fn needs_video(&self) -> bool {
        self.config.video.is_none() || self.failed
    }

    pub fn playlist(&self) -> Option<&Path> {
        self.config.playlist.as_deref()
    }

    pub fn playlist_minutes(&self) -> u32 {
        self.config.playlist_minutes
    }

    pub fn pause_apps(&self) -> &[String] {
        &self.config.pause_apps
    }

    /// The program to offer for the pause list.
    pub fn last_app(&self) -> Option<&str> {
        self.last_app.as_deref()
    }

    /// True while a decoder can give the current frame.
    pub fn can_capture(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|active| !active.player.is_released())
    }

    pub fn has_original_wallpaper(&self) -> bool {
        self.config.original_wallpaper.is_some()
    }

    pub fn current_video(&self) -> Option<&Path> {
        self.config.video.as_deref()
    }

    /// Returns false when a command could not do its work.
    pub fn handle(&mut self, event: Event) -> bool {
        // A change must build on the real settings when they can be read now.
        if self.unread && !matches!(event, Event::Tick | Event::Foreground) {
            self.read_config();
        }
        let done = self.react(event);
        if self.started {
            self.apply();
        }
        done
    }

    fn react(&mut self, event: Event) -> bool {
        match event {
            Event::Start => self.started = true,
            Event::Tick => {
                if self.active.as_ref().is_some_and(|a| !a.desktop.is_alive()) {
                    self.detach();
                    self.attach.failed(Instant::now());
                    log!("Desktop host changed; reattaching");
                }
                if self.active.as_ref().is_some_and(|a| a.player.device_lost()) {
                    self.device_lost();
                }
                self.refresh_polled();
                let minutes = u64::from(self.config.playlist_minutes);
                if minutes != 0
                    && self.config.playlist.is_some()
                    && !self.pauses.any()
                    && self.video_since.elapsed() >= Duration::from_secs(minutes * 60)
                {
                    self.playlist_failures = 0;
                    self.play_next();
                }
            }
            Event::Release => {
                self.disarm_release();
                if let Some(active) = self.active.as_mut()
                    && active.now() == Now::Paused
                {
                    // Keep the window and the last frame; free the decoder.
                    let at = active.player.release().unwrap_or_default();
                    self.generation = self.generation.wrapping_add(1);
                    log!(
                        "Released decoder at {:.2} s; last frame kept; {}",
                        at.as_secs_f64(),
                        Memory
                    );
                }
            }
            Event::Missing => self.look_for_missing(),
            // `handle` did it.
            Event::ReadConfig => {}
            Event::Foreground => self.refresh_app(),
            Event::Reason(flag, on) => self.pauses.set(flag, on),
            Event::Video(path) => return self.choose_video(path),
            Event::NextVideo => {
                self.playlist_failures = 0;
                if !self.play_next() {
                    log!("The playlist has no other video");
                    self.tray
                        .balloon("Sundown", "The playlist folder has no other video.");
                    return false;
                }
                self.before = None;
                self.unpause();
                return self.save();
            }
            Event::Playlist(Some(folder)) => return self.choose_playlist(folder),
            Event::Playlist(None) => {
                log!("Playlist off");
                self.config.playlist = None;
                if let Some(before) = &mut self.before {
                    before.playlist = None;
                }
                return self.save();
            }
            Event::PlaylistMinutes(minutes) => {
                self.config.playlist_minutes = minutes;
                self.video_since = Instant::now();
                return self.save();
            }
            Event::ToggleApp(name) => {
                let apps = &mut self.config.pause_apps;
                if let Some(at) = apps.iter().position(|app| *app == name) {
                    apps.remove(at);
                    log!("No longer pausing for {name}");
                } else {
                    log!("Pausing for {name}");
                    apps.push(name);
                }
                return self.save();
            }
            Event::UseStill => return self.use_still(),
            Event::RestoreWallpaper => return self.restore_wallpaper(),
            Event::TogglePause => return self.set_paused(!self.manually_paused()),
            Event::SetPaused(paused) => return self.set_paused(paused),
            Event::ToggleSaverPause => {
                self.config.pause_on_energy_saver ^= true;
                self.pauses.savers_count = self.config.pause_on_energy_saver;
                log!(
                    "Pause on Energy Saver: {}",
                    self.config.pause_on_energy_saver
                );
                return self.save();
            }
            Event::MediaOpened(generation) => {
                if generation == self.generation && self.active.is_some() {
                    self.opened();
                }
            }
            Event::MediaFailed(generation) => {
                if generation == self.generation
                    && let Some(active) = &self.active
                {
                    // Without its device, no video can play.
                    if active.player.device_lost() {
                        self.device_lost();
                    } else {
                        self.playback_failed("The video could not be played.");
                    }
                }
            }
            Event::DeviceLost(generation) => {
                if generation == self.generation && self.active.is_some() {
                    self.device_lost();
                }
            }
            Event::TaskbarCreated => {
                self.tray.add();
                self.attach.reset();
                if self.detach() {
                    log!("Explorer restarted; reattaching");
                }
            }
            Event::DisplayChanged => {
                self.attach.reset();
                if self.detach() {
                    log!("Display changed; reattaching");
                }
            }
        }
        true
    }

    fn choose_video(&mut self, path: PathBuf) -> bool {
        let refusal = if !path.is_file() {
            format!("Video not found: {}", path.display())
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("gif"))
        {
            "Sundown does not play GIF files. Convert it to MP4 first.".to_owned()
        } else {
            let in_playlist = match (&self.config.playlist, path.parent()) {
                (Some(folder), Some(parent)) => playlist::same_path(folder, parent),
                _ => false,
            };
            // With an earlier choice still unopened, keep what was before that.
            self.before.get_or_insert_with(|| Before {
                playlist: self.config.playlist.clone(),
                paused: self.config.paused,
            });
            if !in_playlist {
                self.config.playlist = None;
            }
            self.playlist_failures = 0;
            self.unpause();
            self.set_video(path);
            // The video is saved when it opens, which can be much later while
            // the desktop is covered. The rest is true now, and `fail` puts it
            // back when the video does not open.
            return self.save();
        };
        // Keep the current video, playing or not, and the saved config.
        log!("Ignored {}: {refusal}", path.display());
        self.tray.balloon("Sundown", &refusal);
        false
    }

    fn choose_playlist(&mut self, folder: PathBuf) -> bool {
        let videos = match playlist::videos(&folder) {
            Ok(videos) if !videos.is_empty() => videos,
            result => {
                let message = match result {
                    Ok(_) => format!("No videos in {}", folder.display()),
                    Err(error) => format!("Cannot read {}: {error}", folder.display()),
                };
                log!("{message}");
                self.tray.balloon("Sundown", &message);
                return false;
            }
        };
        log!("Playlist: {} videos in {}", videos.len(), folder.display());
        self.config.playlist = Some(folder);
        self.before = None;
        self.playlist_failures = 0;
        self.video_since = Instant::now();
        let current = self.config.video.as_deref();
        let listed = current.is_some_and(|video| playlist::contains(&videos, video));
        if self.failed || !listed {
            // The only video of the folder can be the one that failed: try again.
            let next = playlist::next(&videos, current).unwrap_or(&videos[0]);
            self.set_video(next.clone());
        }
        self.unpause();
        self.save()
    }

    fn set_paused(&mut self, paused: bool) -> bool {
        self.pauses.set(reason::MANUAL, paused);
        self.config.paused = paused;
        if let Some(before) = &mut self.before {
            before.paused = paused;
        }
        self.save()
    }

    fn apply(&mut self) {
        // Coverage and app rules only matter while nothing else holds playback.
        let eligible = self.config.video.is_some() && !self.failed && self.pauses.need_poll();
        if eligible != self.polling {
            self.polling = eligible;
            unsafe {
                if eligible {
                    SetTimer(Some(self.hwnd), TIMER_POLL, POLL_MS, None);
                } else {
                    let _ = KillTimer(Some(self.hwnd), TIMER_POLL);
                }
            }
            if eligible {
                self.refresh_polled();
            }
        }
        if !eligible {
            self.pauses.set(reason::POLLED, false);
        }

        let now = self.active.as_ref().map_or(Now::Absent, Active::now);
        let may_play = eligible && !self.pauses.any();
        if may_play {
            self.disarm_release();
        }
        match (next_step(may_play, now), self.active.as_mut()) {
            (Step::Open, _) => self.open(),
            (Step::Reopen, Some(active)) => {
                log!("Reopening decoder; {}", Memory);
                match active.player.reopen(self.generation) {
                    Ok(()) => active.paused = false,
                    Err(error) => self.open_again(&error),
                }
            }
            (Step::Resume, Some(active)) => match active.player.set_paused(false) {
                Ok(()) => active.paused = false,
                Err(error) => self.open_again(&error),
            },
            (Step::Pause, Some(active)) => match active.player.set_paused(true) {
                Ok(()) => {
                    active.paused = true;
                    if !self.release_armed {
                        self.release_armed = true;
                        unsafe { SetTimer(Some(self.hwnd), TIMER_RELEASE, RELEASE_MS, None) };
                    }
                }
                Err(error) => {
                    log!("Pause failed: {error}");
                    self.detach();
                }
            },
            _ => {}
        }
        self.update_status();
    }

    /// `apply` opens a new player, with a new device, when playback is allowed.
    fn device_lost(&mut self) {
        let now = Instant::now();
        if self.losses.lost(now) {
            log!("Graphics device lost; reopening the player");
            self.detach();
            self.attach.failed(now);
        } else {
            self.fail("The graphics device was lost too often. Choose a video to try again.");
        }
    }

    /// Uses the config file when it can be read now.
    fn read_config(&mut self) {
        let Ok(config) = Config::load() else {
            return;
        };
        log!("config.ini can be read now");
        self.unread = false;
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_CONFIG) };
        self.active = None;
        self.resume_at = None;
        self.before = None;
        self.clear_failure();
        self.saved_video = config.video.clone();
        self.pauses.savers_count = config.pause_on_energy_saver;
        let old = std::mem::replace(&mut self.config, config);
        if self.save_failed {
            // The user chose something while the file was locked. Keep that.
            if old.video.is_some() {
                self.before = self.unsaved_video.then(|| Before {
                    playlist: self.config.playlist.clone(),
                    paused: self.config.paused,
                });
                self.config.video = old.video;
                self.config.playlist = old.playlist;
            }
            self.config.paused = old.paused;
            self.save();
        } else {
            self.unsaved_video = false;
        }
        self.pauses.set(reason::MANUAL, self.config.paused);
    }

    /// Builds a new player after the old one could not continue.
    fn open_again(&mut self, error: &windows::core::Error) {
        log!("Resume failed: {error}");
        self.detach();
        self.open();
    }

    /// Drops the player and its window, and remembers the position for the next
    /// one. Returns false when there was no player.
    fn detach(&mut self) -> bool {
        let Some(active) = self.active.take() else {
            return false;
        };
        self.resume_at = active.player.position();
        true
    }

    /// Switches to `path`. `apply` opens it when playback is allowed.
    fn set_video(&mut self, path: PathBuf) {
        log!("Video set: {}", path.display());
        if let Some(active) = self.active.as_mut() {
            // Keep the current frame until the new video presents one.
            active.player.replace(&path);
            active.paused = true;
            self.generation = self.generation.wrapping_add(1);
        }
        self.resume_at = None;
        self.clear_failure();
        self.config.video = Some(path);
        self.unsaved_video = true;
        self.video_since = Instant::now();
    }

    fn unpause(&mut self) {
        self.pauses.set(reason::MANUAL, false);
        self.config.paused = false;
    }

    fn clear_failure(&mut self) {
        self.failed = false;
        if self.missing_ms.take().is_some() {
            let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_MISSING) };
        }
    }

    /// Plays the video when it is there now. If not, looks again later.
    fn look_for_missing(&mut self) {
        let Some(wait) = self.missing_ms else {
            return;
        };
        if self.config.video.as_deref().is_some_and(Path::is_file) {
            log!("The missing video is back");
            self.playlist_failures = 0;
            self.clear_failure();
        } else {
            self.wait_for_missing((wait * 2).min(MISSING_LONGEST_MS));
        }
    }

    fn wait_for_missing(&mut self, wait: u32) {
        self.missing_ms = Some(wait);
        unsafe { SetTimer(Some(self.hwnd), TIMER_MISSING, wait, None) };
    }

    /// Moves to the next playlist video. Returns false when there is none.
    fn play_next(&mut self) -> bool {
        let Some(folder) = &self.config.playlist else {
            return false;
        };
        let videos = playlist::videos(folder).unwrap_or_else(|error| {
            log!("Cannot read {}: {error}", folder.display());
            Vec::new()
        });
        let next = playlist::next(&videos, self.config.video.as_deref()).cloned();
        // With no other video, look again after a full interval.
        self.video_since = Instant::now();
        let found = next.is_some();
        if let Some(path) = next {
            self.set_video(path);
        }
        found
    }

    /// Skips a playlist video that does not play. Fails when there is no
    /// playlist, or when every video in it has failed in a row.
    fn playback_failed(&mut self, message: &str) {
        self.playlist_failures += 1;
        let current = self.config.video.clone();
        let more = self
            .config
            .playlist
            .as_deref()
            .and_then(|folder| playlist::videos(folder).ok())
            .is_some_and(|videos| {
                // A video that is no longer in the folder failed on top of those.
                let listed = current
                    .as_deref()
                    .is_some_and(|video| playlist::contains(&videos, video));
                self.playlist_failures < videos.len() + usize::from(!listed)
            });
        if more {
            log!("Skipped: {message}");
        }
        if more && self.play_next() {
            return;
        }
        self.fail(message);
        // Its drive can come back, also after it was lost during playback.
        if !current.is_some_and(|video| video.is_file()) {
            self.wait_for_missing(MISSING_MS);
        }
    }

    fn use_still(&mut self) -> bool {
        let Some(active) = &self.active else {
            return false;
        };
        let frame = active.player.capture();
        let (frame, original) = match frame.and_then(|frame| Ok((frame, still::original()?))) {
            Ok(both) => both,
            Err(error) => return self.still_failed(&error),
        };
        let before = (
            self.config.original_wallpaper.clone(),
            self.config.original_position,
        );
        let replaces = original.as_ref().map(|original| original.path.clone());
        if let Some(original) = original {
            // On disk first, so the way back is never lost.
            self.config.original_wallpaper = Some(original.path);
            self.config.original_position = original.position;
            if !self.save() {
                (
                    self.config.original_wallpaper,
                    self.config.original_position,
                ) = before;
                return false;
            }
        }
        match still::set(&frame, replaces.as_deref()) {
            Ok(()) => {
                log!("Windows wallpaper set to the current frame");
                true
            }
            Err(error) => {
                if replaces.is_some() {
                    (
                        self.config.original_wallpaper,
                        self.config.original_position,
                    ) = before;
                    self.save();
                }
                self.still_failed(&error)
            }
        }
    }

    fn still_failed(&self, error: &windows::core::Error) -> bool {
        log!("Still wallpaper failed: {error}");
        self.tray.balloon("Sundown", &error.message());
        false
    }

    fn restore_wallpaper(&mut self) -> bool {
        let Some(path) = self.config.original_wallpaper.clone() else {
            return false;
        };
        let original = still::Original {
            path,
            position: self.config.original_position,
        };
        match still::restore(&original) {
            Ok(restored) => {
                log!("Windows wallpaper restored: {restored}");
                if !restored {
                    self.tray.balloon(
                        "Sundown",
                        "You changed the Windows wallpaper since then, so Sundown left it alone.",
                    );
                }
                self.config.original_wallpaper = None;
                self.save()
            }
            Err(error) => {
                log!("Wallpaper restore failed: {error}");
                self.tray.balloon("Sundown", &error.message());
                false
            }
        }
    }

    fn open(&mut self) {
        let Some(path) = self.config.video.clone() else {
            return;
        };
        if !path.is_file() {
            self.playback_failed(&format!("Video not found: {}", path.display()));
            return;
        }
        let now = Instant::now();
        if !self.attach.ready(now) {
            return;
        }
        let desktop = match Desktop::attach() {
            Ok(desktop) => desktop,
            Err(error) => {
                // A later poll tick tries again, for example while Explorer starts.
                self.attach.failed(now);
                if !self.attach_logged {
                    self.attach_logged = true;
                    log!("Desktop attach failed: {error}");
                }
                return;
            }
        };
        self.attach_logged = false;
        self.generation = self.generation.wrapping_add(1);
        let (hwnd, width, height) = (desktop.hwnd, desktop.width, desktop.height);
        let start = self.resume_at;
        let (notify, generation) = (self.hwnd, self.generation);
        let opened = Player::open(hwnd, width, height, &path, start, notify, generation);
        match opened {
            Ok(player) => {
                log!("Opened renderer on {width}x{height}");
                self.resume_at = None;
                self.active = Some(Active {
                    player,
                    desktop,
                    paused: false,
                });
            }
            Err(OpenError::Graphics(error)) => {
                // Not the fault of the video. A later poll tick tries again.
                if self.attach.failed(now) {
                    log!("Graphics device not ready: {error}");
                }
            }
            Err(OpenError::Video(error)) => {
                self.playback_failed(&format!("The video could not be opened ({error})."));
            }
        }
    }

    /// Saves a newly chosen video once Windows has opened it.
    fn opened(&mut self) {
        if self.unsaved_video {
            self.unsaved_video = false;
            self.before = None;
            self.saved_video = self.config.video.clone();
            self.save();
        }
    }

    /// Stops trying until a new video is chosen and tells the user once.
    fn fail(&mut self, message: &str) {
        log!("Failed: {message}");
        self.clear_failure();
        self.failed = true;
        self.active = None;
        self.resume_at = None;
        self.disarm_release();
        self.tray.balloon("Sundown", message);
        self.put_back();
    }

    /// Undoes what choosing a video changed, when that video never opened.
    fn put_back(&mut self) {
        if let Some(before) = self.before.take() {
            self.config.playlist = before.playlist;
            self.config.paused = before.paused;
            self.pauses.set(reason::MANUAL, before.paused);
            self.save();
        }
    }

    fn refresh_polled(&mut self) {
        let released = self
            .active
            .as_ref()
            .is_some_and(|active| active.player.is_released());
        if let Some(covered) = self.coverage.poll(desktop::covered(), released) {
            self.pauses.set(reason::COVERED, covered);
        }
        self.refresh_app();
    }

    fn refresh_app(&mut self) {
        match desktop::foreground_app(&mut self.foreground) {
            // The tray menu is ours: keep the state from before it opened.
            Some("sundown.exe") => {}
            Some(app) => {
                let listed = self.config.pause_apps.iter().any(|name| name == app);
                self.pauses.set(reason::APP, listed);
                if app != "explorer.exe"
                    && app != SETTINGS_EXE
                    && self.last_app.as_deref() != Some(app)
                {
                    self.last_app = Some(app.to_owned());
                }
            }
            None => self.pauses.set(reason::APP, false),
        }
    }

    fn disarm_release(&mut self) {
        if self.release_armed {
            self.release_armed = false;
            let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_RELEASE) };
        }
    }

    /// Returns false when the settings are not on disk.
    fn save(&mut self) -> bool {
        let mut config = self.config.clone();
        if self.unsaved_video {
            // Keep the last saved video until the new one opens.
            config.video = self.saved_video.clone();
        }
        let aside = if self.unread {
            config::set_aside()
        } else {
            Ok(())
        };
        match aside.and_then(|()| {
            if self.unread {
                self.unread = false;
                let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_CONFIG) };
            }
            config.save()
        }) {
            Ok(()) => {
                self.save_failed = false;
                true
            }
            Err(error) => {
                self.save_failed = true;
                log!("Config save failed: {error}");
                self.tray
                    .balloon("Sundown", &format!("Settings not saved: {error}"));
                false
            }
        }
    }

    fn update_status(&mut self) {
        let name = self
            .config
            .video
            .as_deref()
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (glyph, status) = if self.config.video.is_none() {
            (
                Glyph::Idle,
                "No video. Right-click to choose one.".to_owned(),
            )
        } else if self.failed {
            (Glyph::Idle, format!("Cannot play {name}"))
        } else if self.pauses.any() {
            (
                Glyph::Paused,
                format!("Paused ({}): {name}", self.pauses.text()),
            )
        } else if self.active.is_some() {
            (Glyph::Playing, format!("Playing {name}"))
        } else {
            (Glyph::Idle, "Waiting for the desktop".to_owned())
        };
        let state = match glyph {
            Glyph::Playing => State::Playing,
            Glyph::Paused => State::Paused,
            Glyph::Idle if self.failed => State::Failed,
            Glyph::Idle => State::Idle,
        };
        let published = Status {
            state,
            reason: self.pauses.text().to_owned(),
            video: self.config.video.clone(),
            last_app: self.last_app.clone(),
            can_capture: self.can_capture(),
        }
        .encode();
        if published != self.published {
            let _ = unsafe { SetWindowTextW(self.hwnd, &HSTRING::from(&published)) };
            self.published = published;
        }
        if status != self.status {
            log!("{status}");
            self.tray.update(glyph, &format!("Sundown\n{status}"));
            self.status = status;
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.active = None;
        self.put_back();
        // Whatever blocked the file may be gone. A file that was never read is
        // left alone.
        if self.save_failed && !self.unread {
            self.save();
        }
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_CONFIG);
            let _ = KillTimer(Some(self.hwnd), TIMER_POLL);
            let _ = KillTimer(Some(self.hwnd), TIMER_RELEASE);
            let _ = KillTimer(Some(self.hwnd), TIMER_MISSING);
            for handle in self.power.drain(..) {
                let _ = UnregisterPowerSettingNotification(handle);
            }
            if self.session {
                let _ = WTSUnRegisterSessionNotification(self.hwnd);
            }
        }
        log!("Stopped; stock wallpaper restored");
    }
}

/// Returns false when Windows refuses the change.
pub fn toggle_autostart() -> bool {
    let enable = !config::autostart_enabled();
    match config::set_autostart(enable) {
        Ok(()) => log!("Start with Windows: {enable}"),
        Err(error) => {
            log!("Start with Windows change failed: {error}");
            return false;
        }
    }
    true
}

/// A lower-case exe name for the pause list, or `None` when `text` is not one.
/// `;` separates the names in `config.ini`.
pub fn exe_name(text: &str) -> Option<String> {
    let name = text.trim().to_lowercase();
    let stem = name.strip_suffix(".exe")?;
    (!stem.is_empty() && !name.contains(['\\', '/', ':', ';', '"'])).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::exe_name;

    #[test]
    fn only_bare_exe_names_count() {
        assert_eq!(exe_name(" My Game.EXE "), Some("my game.exe".into()));
        for bad in [".exe", "game", "a;b.exe", r"C:\game.exe", ""] {
            assert_eq!(exe_name(bad), None, "{bad}");
        }
    }
}
