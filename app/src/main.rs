#![windows_subsystem = "windows"]

//! Sundown: a resident tray app that plays a looping video under the
//! desktop icons and steps aside whenever nobody can see it.

mod app;
mod desktop;
mod frame_server;
mod log;
mod policy;
mod still;
mod tray;

use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use app::{App, Event, TIMER_CONFIG, TIMER_MISSING, TIMER_POLL, TIMER_RELEASE};
use client::Reply;
use config::Config;
use log::log;
use policy::reason;
use protocol::*;
use sundown_shared::{client, config, dialog, playlist, protocol};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, WAIT_OBJECT_0,
    WPARAM,
};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::POWERBROADCAST_SETTING;
use windows::Win32::System::SystemServices::{
    GUID_CONSOLE_DISPLAY_STATE, GUID_POWER_SAVING_STATUS,
};
use windows::Win32::System::Threading::{
    CreateMutexW, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
};
use windows::Win32::System::WinRT::{RO_INIT_SINGLETHREADED, RoInitialize, RoUninitialize};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Shell::NIN_SELECT;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{GUID, HSTRING, PCWSTR, Result, w};

pub const WM_APP_TRAY: u32 = WM_APP + 1;
pub const WM_APP_MEDIA_FAILED: u32 = WM_APP + 2;
const WM_APP_DRAIN: u32 = WM_APP + 3;
pub const WM_APP_DEVICE_LOST: u32 = WM_APP + 4;
pub const WM_APP_MEDIA_OPENED: u32 = WM_APP + 5;

const INSTANCE_MUTEX: PCWSTR = w!("Local\\Sundown.Instance");

// Commands that only the tray menu uses. The rest are in `protocol`.
const ID_CHOOSE: u32 = 1;
const ID_PLAYLIST: u32 = 7;
const ID_ADD_APP: u32 = 11;
const ID_SETTINGS: u32 = 12;
/// One id per program in the pause list.
const ID_APPS: u32 = 200;
const MAX_APPS: usize = 50;

const USAGE: &str = "\
Usage: sundown [video]
       sundown <command>

Commands for the running copy:
  --status         print the state, video, folder and timer
  --folder <path>  play the videos of a folder in turn
  --next           play the next video of the folder
  --every <min>    change video every 10, 30, 60 or 1440 minutes; 0 = never
  --pause          pause until --resume
  --resume         undo --pause
  --stop           exit

Exit codes: 0 done, 1 failed or not running, 2 wrong usage.";

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static PENDING: RefCell<Vec<Event>> = const { RefCell::new(Vec::new()) };
    static STOPPING: Cell<bool> = const { Cell::new(false) };
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
    /// True while the tray menu or the file dialog runs its modal loop.
    static MODAL: Cell<bool> = const { Cell::new(false) };
    /// A close request that arrived during a modal loop.
    static CLOSE_DEFERRED: Cell<bool> = const { Cell::new(false) };
}

/// Marks a modal loop on this thread. On drop, it replays a deferred close.
struct Modal(HWND);

impl Modal {
    fn enter(hwnd: HWND) -> Option<Self> {
        // Not `then_some`: it builds the guard first, and dropping that guard
        // would end the modal loop that is already running.
        (!MODAL.replace(true)).then(|| Self(hwnd))
    }
}

impl Drop for Modal {
    fn drop(&mut self) {
        MODAL.set(false);
        if CLOSE_DEFERRED.replace(false) {
            let _ = unsafe { PostMessageW(Some(self.0), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
    }
}

enum Command {
    Run(Option<PathBuf>),
    Control(Control),
    Stop,
    Help,
}

/// What a script can ask of the running instance.
#[derive(Debug, PartialEq, Eq)]
enum Control {
    Status,
    Folder(PathBuf),
    Next,
    /// A `WM_COMMAND` id of one entry of `INTERVALS`.
    Every(u32),
    Pause,
    Resume,
}

fn parse_args(mut args: impl Iterator<Item = OsString>) -> std::result::Result<Command, String> {
    let (mut video, mut only) = (None, None);
    let mut count = 0;
    while let Some(arg) = args.next() {
        count += 1;
        match arg.to_str() {
            Some("--stop") => only = Some(Command::Stop),
            Some("--status") => only = Some(Command::Control(Control::Status)),
            Some("--next") => only = Some(Command::Control(Control::Next)),
            Some("--pause") => only = Some(Command::Control(Control::Pause)),
            Some("--resume") => only = Some(Command::Control(Control::Resume)),
            Some("--folder") => {
                let folder = args.next().ok_or("--folder needs a path")?;
                let folder = std::path::absolute(folder).map_err(|e| e.to_string())?;
                only = Some(Command::Control(Control::Folder(folder)));
            }
            Some("--every") => {
                let minutes = args.next().and_then(|text| text.to_str()?.parse().ok());
                let index = INTERVALS
                    .iter()
                    .position(|(each, _)| Some(*each) == minutes)
                    .ok_or("--every needs 10, 30, 60, 1440 or 0")?;
                only = Some(Command::Control(Control::Every(
                    ID_INTERVALS + index as u32,
                )));
            }
            Some("--help" | "-h" | "/?") => return Ok(Command::Help),
            Some(flag) if flag.starts_with("--") => return Err(format!("Unknown option {flag}")),
            _ if video.is_some() => return Err("Give one video path".into()),
            _ => {
                let path = std::path::absolute(PathBuf::from(arg)).map_err(|e| e.to_string())?;
                video = Some(path);
            }
        }
    }
    match only {
        Some(_) if count > 1 => Err("Give one command at a time".into()),
        Some(command) => Ok(command),
        None => Ok(Command::Run(video)),
    }
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

struct Apartment;

impl Apartment {
    fn enter() -> Result<Self> {
        unsafe { RoInitialize(RO_INIT_SINGLETHREADED) }?;
        Ok(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() };
    }
}

fn main() -> ExitCode {
    let command = match parse_args(std::env::args_os().skip(1)) {
        Ok(Command::Help) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Ok(command) => command,
        Err(message) => {
            eprintln!("sundown: {message}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let mutex = unsafe { CreateMutexW(None, false, INSTANCE_MUTEX) };
    let existing = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    let _mutex = match mutex {
        Ok(handle) => Handle(handle),
        Err(error) => {
            eprintln!("sundown: {error}");
            return ExitCode::FAILURE;
        }
    };
    if existing {
        return forward(command);
    }
    match command {
        Command::Run(video) => match run(video) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                log!("Fatal: {error}");
                ExitCode::FAILURE
            }
        },
        _ => {
            eprintln!("sundown is not running");
            ExitCode::from(1)
        }
    }
}

fn explain(reply: Reply) -> std::result::Result<(), String> {
    Err(match reply {
        Reply::Done => return Ok(()),
        Reply::Busy => "the running instance is busy; close its menu or dialog and try again",
        Reply::Failed => "the running instance could not do it; see wallpaper.log",
        Reply::NoAnswer => "the running instance did not answer",
    }
    .into())
}

fn load_config() -> std::result::Result<Config, String> {
    Config::load().map_err(|error| format!("cannot read config.ini: {error}"))
}

fn videos(folder: &Path) -> std::result::Result<Vec<PathBuf>, String> {
    playlist::videos(folder).map_err(|error| format!("cannot read {}: {error}", folder.display()))
}

fn control(hwnd: HWND, control: Control) -> std::result::Result<(), String> {
    let id = match control {
        Control::Status => {
            print!("{}", status_text(hwnd)?);
            return Ok(());
        }
        Control::Folder(folder) => {
            if videos(&folder)?.is_empty() {
                return Err(format!("no videos in {}", folder.display()));
            }
            return explain(client::text(hwnd, COPY_PLAYLIST, folder.as_os_str()));
        }
        Control::Next => {
            // The running copy decides: its folder can differ from the file on
            // disk after a save that failed.
            return match client::command(hwnd, ID_NEXT) {
                Reply::Failed => {
                    Err("there is no other video, or a save failed; see wallpaper.log".into())
                }
                reply => explain(reply),
            };
        }
        Control::Every(id) => id,
        Control::Pause => ID_PAUSE_ON,
        Control::Resume => ID_RESUME,
    };
    explain(client::command(hwnd, id))
}

fn status_text(hwnd: HWND) -> std::result::Result<String, String> {
    let status = client::status(hwnd).ok_or("the running instance is another version")?;
    let config = load_config()?;
    let path = |path: Option<PathBuf>| path.map(|p| p.display().to_string()).unwrap_or_default();
    Ok(format!(
        "state={}\nreason={}\nvideo={}\nfolder={}\nevery={}\n",
        status.state.name(),
        status.reason,
        path(status.video),
        path(config.playlist),
        config.playlist_minutes,
    ))
}

/// Hands a command to the running instance.
fn forward(command: Command) -> ExitCode {
    let mut target = None;
    // The first instance may still be creating its window.
    for _ in 0..50 {
        if let Some(hwnd) = client::find() {
            target = Some(hwnd);
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let Some(hwnd) = target else {
        eprintln!("sundown: the running instance has no window");
        return ExitCode::FAILURE;
    };
    match command {
        Command::Stop => unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, Some(&raw mut pid));
            let process = OpenProcess(PROCESS_SYNCHRONIZE, false, pid)
                .ok()
                .map(Handle);
            if PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)).is_err() {
                eprintln!("sundown: could not reach the running instance");
                return ExitCode::FAILURE;
            }
            if let Some(process) = process
                && WaitForSingleObject(process.0, 10_000) != WAIT_OBJECT_0
            {
                eprintln!("sundown: the running instance did not exit in 10 s");
                return ExitCode::FAILURE;
            }
            ExitCode::SUCCESS
        },
        Command::Run(Some(path)) => {
            match explain(client::text(hwnd, COPY_VIDEO, path.as_os_str())) {
                Ok(()) => ExitCode::SUCCESS,
                Err(message) => {
                    eprintln!("sundown: {message}");
                    ExitCode::FAILURE
                }
            }
        }
        Command::Control(command) => match control(hwnd, command) {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                eprintln!("sundown: {message}");
                ExitCode::FAILURE
            }
        },
        // The Start menu shortcut of a running Sundown opens its window.
        Command::Run(None) | Command::Help => {
            open_settings();
            ExitCode::SUCCESS
        }
    }
}

/// The settings, and true when there is a file that cannot be read. Another
/// program can hold the file for some time while Windows starts.
fn read_config() -> (Config, bool) {
    for _ in 0..10 {
        match Config::load() {
            Ok(config) => return (config, false),
            Err(error) => {
                log!("Cannot read config.ini: {error}");
                // Bad contents do not change by waiting.
                if error.kind() == std::io::ErrorKind::InvalidData {
                    break;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    (Config::default(), true)
}

/// Tells the app when another window comes to the front. Unlike the poll, this
/// also works while Sundown is paused, and it costs nothing in between.
struct ForegroundHook(HWINEVENTHOOK);

impl ForegroundHook {
    fn new() -> Self {
        Self(unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(on_foreground),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        })
    }
}

impl Drop for ForegroundHook {
    fn drop(&mut self) {
        let _ = unsafe { UnhookWinEvent(self.0) };
    }
}

unsafe extern "system" fn on_foreground(
    _: HWINEVENTHOOK,
    _: u32,
    _: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    dispatch(HWND::default(), Event::Foreground);
}

fn run(video: Option<PathBuf>) -> Result<()> {
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    if let Some(dir) = config::dir() {
        let _ = std::fs::create_dir_all(&dir);
        log::init(&dir.join("wallpaper.log"));
        if config::import_old() {
            log!("Imported the settings of Lull");
        }
    }
    let _apartment = Apartment::enter()?;
    let (config, unread) = read_config();

    let hwnd = unsafe {
        TASKBAR_CREATED.set(RegisterWindowMessageW(w!("TaskbarCreated")));
        let instance = windows::Win32::Foundation::HINSTANCE(GetModuleHandleW(None)?.0);
        if RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: CONTROL_CLASS,
            ..Default::default()
        }) == 0
        {
            return Err(windows::core::Error::from_thread());
        }
        // A hidden top-level window: it receives broadcasts such as
        // TaskbarCreated, which message-only windows do not.
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            CONTROL_CLASS,
            w!("Sundown"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )?
    };
    let app = App::new(hwnd, config, unread)?;
    APP.with_borrow_mut(|slot| *slot = Some(app));
    // Before Start, events only update state. So the first open already sees
    // the power and session notifications that arrived during setup.
    if let Some(video) = video {
        dispatch(hwnd, Event::Video(video));
    }
    pump_pending();
    drain(hwnd);
    dispatch(hwnd, Event::Start);
    let _foreground = ForegroundHook::new();
    if with_app(|app| app.current_video().is_none()).unwrap_or(false) && settings_exe().is_some() {
        open_settings();
    }

    let mut message = MSG::default();
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    shutdown();
    Ok(())
}

/// Delivers the messages already waiting for this thread.
fn pump_pending() {
    let mut message = MSG::default();
    for _ in 0..256 {
        if !unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
            break;
        }
        if message.message == WM_QUIT {
            unsafe { PostQuitMessage(message.wParam.0 as i32) };
            break;
        }
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

/// Runs `event` now, or queues it if the app is busy further up this thread's
/// stack (COM calls and modal loops can dispatch messages re-entrantly).
/// Returns false when the event ran and could not do its work.
fn dispatch(hwnd: HWND, event: Event) -> bool {
    let result = APP.with(|cell| match cell.try_borrow_mut() {
        Ok(mut slot) => match slot.as_mut() {
            Some(app) => Ok(app.handle(event)),
            None => Err(event),
        },
        Err(_) => Err(event),
    });
    let event = match result {
        Ok(done) => return done,
        Err(event) => event,
    };
    if !matches!(event, Event::Tick | Event::Foreground) && !STOPPING.get() {
        PENDING.with_borrow_mut(|pending| pending.push(event));
        let _ = unsafe { PostMessageW(Some(hwnd), WM_APP_DRAIN, WPARAM(0), LPARAM(0)) };
    }
    true
}

/// Runs a command from another process and tells it the result. A busy app
/// takes no command, because the sender could not learn how it ended.
fn answer(hwnd: HWND, command: impl FnOnce() -> bool) -> LRESULT {
    let modal = Modal::enter(hwnd);
    let free = APP.with(|cell| cell.try_borrow_mut().is_ok_and(|slot| slot.is_some()));
    LRESULT(if modal.is_none() || !free {
        REPLY_BUSY
    } else if command() {
        REPLY_DONE
    } else {
        REPLY_FAILED
    })
}

fn drain(hwnd: HWND) {
    for event in PENDING.with_borrow_mut(std::mem::take) {
        dispatch(hwnd, event);
    }
}

fn with_app<R>(f: impl FnOnce(&App) -> R) -> Option<R> {
    APP.with(|cell| cell.try_borrow().ok().and_then(|slot| slot.as_ref().map(f)))
}

fn shutdown() {
    STOPPING.set(true);
    let app = APP.with(|cell| cell.try_borrow_mut().ok().and_then(|mut slot| slot.take()));
    drop(app);
}

fn settings_exe() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.with_file_name(SETTINGS_EXE);
    exe.is_file().then_some(exe)
}

/// Starts the settings window. A second copy only brings the first forward.
fn open_settings() {
    let Some(exe) = settings_exe() else {
        eprintln!("sundown is already running");
        return;
    };
    if let Err(error) = std::process::Command::new(exe).spawn() {
        log!("Settings window failed: {error}");
    }
}

fn choose_video(hwnd: HWND) {
    let current = with_app(|app| app.current_video().map(Path::to_path_buf)).flatten();
    match dialog::choose_video(hwnd, current.as_deref()) {
        Ok(Some(path)) => {
            dispatch(hwnd, Event::Video(path));
        }
        Ok(None) => {}
        Err(error) => log!("File dialog failed: {error}"),
    }
}

fn choose_playlist(hwnd: HWND) {
    let current = with_app(|app| {
        let folder = app
            .playlist()
            .or_else(|| app.current_video().and_then(Path::parent));
        folder.map(Path::to_path_buf)
    })
    .flatten();
    match dialog::choose_folder(hwnd, current.as_deref()) {
        Ok(Some(folder)) => {
            dispatch(hwnd, Event::Playlist(Some(folder)));
        }
        Ok(None) => {}
        Err(error) => log!("Folder dialog failed: {error}"),
    }
}

/// A popup menu under construction. Attached submenus are freed with it.
struct Menu(HMENU);

impl Menu {
    fn new() -> Result<Self> {
        unsafe { CreatePopupMenu() }.map(Self)
    }

    fn item(&self, id: u32, text: &str, flags: MENU_ITEM_FLAGS) {
        let text = HSTRING::from(text);
        let _ = unsafe { AppendMenuW(self.0, MF_STRING | flags, id as usize, &text) };
    }

    fn separator(&self) {
        let _ = unsafe { AppendMenuW(self.0, MF_SEPARATOR, 0, PCWSTR::null()) };
    }

    fn submenu(&self, menu: Self, text: &str) {
        let text = HSTRING::from(text);
        unsafe {
            if AppendMenuW(self.0, MF_POPUP, menu.0.0 as usize, &text).is_err() {
                let _ = DestroyMenu(menu.0);
            }
        }
    }
}

fn checked(on: bool) -> MENU_ITEM_FLAGS {
    if on { MF_CHECKED } else { MF_UNCHECKED }
}

fn enabled(on: bool) -> MENU_ITEM_FLAGS {
    if on { MF_ENABLED } else { MF_GRAYED }
}

fn build_menu(app: &App) -> Result<Menu> {
    let playlist = Menu::new()?;
    let on = app.playlist().is_some();
    playlist.item(ID_NEXT, "Next video", enabled(on));
    playlist.separator();
    for (index, (minutes, text)) in INTERVALS.iter().enumerate() {
        let flags = enabled(on) | checked(app.playlist_minutes() == *minutes);
        playlist.item(ID_INTERVALS + index as u32, text, flags);
    }
    playlist.separator();
    playlist.item(ID_PLAYLIST, "Choose folder…", MF_ENABLED);
    playlist.item(ID_PLAYLIST_OFF, "Turn off", enabled(on));

    let apps = Menu::new()?;
    // A click on a listed program removes it. `&` marks a shortcut key.
    for (index, name) in app.pause_apps().iter().take(MAX_APPS).enumerate() {
        apps.item(ID_APPS + index as u32, &name.replace('&', "&&"), MF_CHECKED);
    }
    match app.last_app() {
        Some(name) if !app.pause_apps().iter().any(|listed| listed == name) => {
            let text = format!("Add {}", name.replace('&', "&&"));
            apps.item(ID_ADD_APP, &text, MF_ENABLED);
        }
        None if app.pause_apps().is_empty() => {
            apps.item(0, "Use a program first, then open this menu", MF_GRAYED);
        }
        _ => {}
    }

    let menu = Menu::new()?;
    let pause = if app.manually_paused() {
        "Resume"
    } else {
        "Pause"
    };
    if settings_exe().is_some() {
        menu.item(ID_SETTINGS, "Open Sundown", MF_DEFAULT);
        menu.separator();
    }
    menu.item(ID_CHOOSE, "Choose video…", MF_ENABLED);
    menu.item(ID_PAUSE, pause, enabled(!app.needs_video()));
    menu.separator();
    menu.submenu(playlist, "Playlist");
    menu.submenu(apps, "Pause while using");
    menu.separator();
    menu.item(
        ID_STILL,
        "Use this frame as Windows wallpaper",
        enabled(app.can_capture()),
    );
    if app.has_original_wallpaper() {
        menu.item(ID_RESTORE, "Restore my wallpaper", MF_ENABLED);
    }
    menu.separator();
    menu.item(
        ID_SAVER,
        "Pause on Energy Saver",
        checked(app.pause_on_energy_saver()),
    );
    menu.item(
        ID_AUTOSTART,
        "Start with Windows",
        checked(config::autostart_enabled()),
    );
    menu.separator();
    menu.item(ID_EXIT, "Exit", MF_ENABLED);
    Ok(menu)
}

fn show_menu(hwnd: HWND, x: i32, y: i32) {
    let Some(Ok(menu)) = with_app(build_menu) else {
        return;
    };
    let command = unsafe {
        // Required so the menu closes when the user clicks elsewhere.
        let _ = SetForegroundWindow(hwnd);
        let command = TrackPopupMenuEx(
            menu.0,
            (TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON).0,
            x,
            y,
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu.0);
        command.0 as u32
    };
    run_command(hwnd, command);
}

/// Runs a menu command. `WM_COMMAND` from the settings window also comes here.
/// Returns false when it could not do its work, or when there is no such id.
fn run_command(hwnd: HWND, command: u32) -> bool {
    let event = match command {
        ID_SETTINGS => {
            open_settings();
            return true;
        }
        ID_CHOOSE => {
            choose_video(hwnd);
            return true;
        }
        ID_PLAYLIST => {
            choose_playlist(hwnd);
            return true;
        }
        ID_AUTOSTART => return app::toggle_autostart(),
        ID_EXIT => return unsafe { DestroyWindow(hwnd) }.is_ok(),
        ID_PAUSE => Some(Event::TogglePause),
        ID_PAUSE_ON => Some(Event::SetPaused(true)),
        ID_RESUME => Some(Event::SetPaused(false)),
        ID_SAVER => Some(Event::ToggleSaverPause),
        ID_NEXT => Some(Event::NextVideo),
        ID_PLAYLIST_OFF => Some(Event::Playlist(None)),
        ID_STILL => Some(Event::UseStill),
        ID_RESTORE => Some(Event::RestoreWallpaper),
        ID_ADD_APP => with_app(|app| app.last_app().map(str::to_owned))
            .flatten()
            .map(Event::ToggleApp),
        ID_APPS.. => with_app(|app| {
            let index = (command - ID_APPS) as usize;
            app.pause_apps().get(index).cloned()
        })
        .flatten()
        .map(Event::ToggleApp),
        _ => command
            .checked_sub(ID_INTERVALS)
            .and_then(|index| INTERVALS.get(index as usize))
            .map(|(minutes, _)| Event::PlaylistMinutes(*minutes)),
    };
    event.is_some_and(|event| dispatch(hwnd, event))
}

fn on_tray(hwnd: HWND, event: u32, anchor: WPARAM) {
    if !matches!(event, NIN_SELECT | WM_CONTEXTMENU) {
        return;
    }
    // Ignore clicks while the menu or the file dialog is already open.
    let Some(_modal) = Modal::enter(hwnd) else {
        return;
    };
    match event {
        NIN_SELECT => {
            if with_app(App::needs_video).unwrap_or(false) {
                choose_video(hwnd);
            } else {
                dispatch(hwnd, Event::TogglePause);
            }
        }
        WM_CONTEXTMENU => {
            let x = i32::from(anchor.0 as u16 as i16);
            let y = i32::from((anchor.0 >> 16) as u16 as i16);
            show_menu(hwnd, x, y);
        }
        _ => {}
    }
}

/// Copies the kind and the text out of a `WM_COPYDATA` message. Rejects empty,
/// oversized and multi-line text.
unsafe fn copied_text(lparam: LPARAM) -> Option<(usize, OsString)> {
    let data = lparam.0 as *const COPYDATASTRUCT;
    if data.is_null() {
        return None;
    }
    let data = unsafe { data.read_unaligned() };
    let bytes = data.cbData as usize;
    if data.lpData.is_null() || bytes == 0 || !bytes.is_multiple_of(2) || bytes > COPY_MAX_BYTES {
        return None;
    }
    let mut units = vec![0u16; bytes / 2];
    // The sender's buffer may not be 2-byte aligned: copy bytes.
    unsafe {
        std::ptr::copy_nonoverlapping(
            data.lpData as *const u8,
            units.as_mut_ptr().cast::<u8>(),
            bytes,
        );
    }
    if units.iter().any(|&unit| matches!(unit, 0 | 0x0a | 0x0d)) {
        return None;
    }
    Some((data.dwData, OsString::from_wide(&units)))
}

/// Runs a command that carries text. Returns false when it cannot work, so the
/// sender can report the failure too.
fn run_text_command(hwnd: HWND, kind: usize, text: OsString) -> bool {
    let event = match kind {
        COPY_VIDEO if Path::new(&text).is_absolute() => Some(Event::Video(text.into())),
        COPY_PLAYLIST if Path::new(&text).is_absolute() => Some(Event::Playlist(Some(text.into()))),
        COPY_TOGGLE_APP => text.to_str().and_then(app::exe_name).map(Event::ToggleApp),
        _ => None,
    };
    event.is_some_and(|event| dispatch(hwnd, event))
}

/// Reads one `POWERBROADCAST_SETTING` without reading past a 1-byte field.
unsafe fn power_setting(lparam: LPARAM) -> Option<(GUID, u32)> {
    let base = lparam.0 as *const u8;
    if base.is_null() {
        return None;
    }
    unsafe {
        let guid = base.cast::<GUID>().read_unaligned();
        let length = base
            .add(std::mem::offset_of!(POWERBROADCAST_SETTING, DataLength))
            .cast::<u32>()
            .read_unaligned();
        let data = base.add(std::mem::offset_of!(POWERBROADCAST_SETTING, Data));
        (length >= 4).then(|| (guid, data.cast::<u32>().read_unaligned()))
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_TIMER => {
            let event = match wparam.0 {
                TIMER_POLL => Some(Event::Tick),
                TIMER_RELEASE => Some(Event::Release),
                TIMER_MISSING => Some(Event::Missing),
                TIMER_CONFIG => Some(Event::ReadConfig),
                _ => None,
            };
            if let Some(event) = event {
                dispatch(hwnd, event);
            }
            LRESULT(0)
        }
        WM_APP_TRAY => {
            on_tray(hwnd, lparam.0 as u32 & 0xffff, wparam);
            LRESULT(0)
        }
        WM_COMMAND => answer(hwnd, || run_command(hwnd, wparam.0 as u32 & 0xffff)),
        WM_APP_MEDIA_OPENED => {
            dispatch(hwnd, Event::MediaOpened(wparam.0));
            LRESULT(0)
        }
        WM_APP_MEDIA_FAILED => {
            dispatch(hwnd, Event::MediaFailed(wparam.0));
            LRESULT(0)
        }
        WM_APP_DRAIN => {
            drain(hwnd);
            LRESULT(0)
        }
        WM_APP_DEVICE_LOST => {
            dispatch(hwnd, Event::DeviceLost(wparam.0));
            LRESULT(0)
        }
        WM_COPYDATA => {
            let text = unsafe { copied_text(lparam) };
            answer(hwnd, || {
                text.is_some_and(|(kind, text)| run_text_command(hwnd, kind, text))
            })
        }
        WM_CLOSE => {
            // Never destroy the window under a modal loop (menu or dialog).
            if MODAL.get() {
                CLOSE_DEFERRED.set(true);
            } else {
                let _ = unsafe { DestroyWindow(hwnd) };
            }
            LRESULT(0)
        }
        WM_WTSSESSION_CHANGE => {
            let change = match wparam.0 as u32 {
                WTS_SESSION_LOCK => Some((reason::LOCKED, true)),
                WTS_SESSION_UNLOCK => Some((reason::LOCKED, false)),
                WTS_CONSOLE_DISCONNECT | WTS_REMOTE_DISCONNECT => {
                    Some((reason::DISCONNECTED, true))
                }
                WTS_CONSOLE_CONNECT | WTS_REMOTE_CONNECT => Some((reason::DISCONNECTED, false)),
                _ => None,
            };
            if let Some((flag, on)) = change {
                dispatch(hwnd, Event::Reason(flag, on));
            }
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            if wparam.0 as u32 == PBT_POWERSETTINGCHANGE
                && let Some((guid, value)) = unsafe { power_setting(lparam) }
            {
                if guid == GUID_CONSOLE_DISPLAY_STATE {
                    dispatch(hwnd, Event::Reason(reason::DISPLAY_OFF, value == 0));
                } else if guid == GUID_POWER_SAVING_STATUS {
                    dispatch(hwnd, Event::Reason(reason::SAVER, value != 0));
                } else if guid == app::GUID_ENERGY_SAVER_STATUS {
                    dispatch(hwnd, Event::Reason(reason::ENERGY_SAVER, value != 0));
                }
            }
            LRESULT(1)
        }
        WM_DISPLAYCHANGE => {
            dispatch(hwnd, Event::DisplayChanged);
            LRESULT(0)
        }
        WM_ENDSESSION => {
            if wparam.0 != 0 {
                shutdown();
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            shutdown();
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ if message != 0 && message == TASKBAR_CREATED.get() => {
            dispatch(hwnd, Event::TaskbarCreated);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> std::result::Result<Command, String> {
        parse_args(args.iter().map(OsString::from))
    }

    #[test]
    fn reads_commands() {
        let control = |args: &[&str]| match parse(args) {
            Ok(Command::Control(control)) => Some(control),
            _ => None,
        };
        assert_eq!(control(&["--next"]), Some(Control::Next));
        assert_eq!(
            control(&["--folder", r"D:\My Videos"]),
            Some(Control::Folder(PathBuf::from(r"D:\My Videos")))
        );
        assert_eq!(
            control(&["--every", "60"]),
            Some(Control::Every(ID_INTERVALS + 2))
        );
        assert!(matches!(parse(&["--stop"]), Ok(Command::Stop)));
        assert!(matches!(parse(&[r"D:\a.mp4"]), Ok(Command::Run(Some(_)))));
    }

    #[test]
    fn rejects_wrong_usage() {
        for args in [
            &["--folder"][..],
            &["--every"],
            &["--every", "7"],
            &["--pause", "--next"],
            &["--next", r"D:\a.mp4"],
            &["--unknown"],
            &["--media-engine"],
        ] {
            assert!(parse(args).is_err(), "{args:?}");
        }
    }
}
