//! A stand-in for `sundown.exe` in UI checks: it takes the same commands and
//! reports the same status, but plays nothing. Set `APPDATA` to a test folder
//! first, because it writes `config.ini`. It prints its window and each command.

use std::path::PathBuf;

use sundown_shared::config::Config;
use sundown_shared::playlist;
use sundown_shared::protocol::*;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, w};

fn main() -> windows::core::Result<()> {
    let root = std::env::var("APPDATA").unwrap_or_default();
    assert!(
        root.contains("sundown-test"),
        "APPDATA is not a test folder"
    );
    unsafe {
        let class = if std::env::var_os("SUNDOWN_TEST_CONTROL_CLASS").is_some() {
            CONTROL_CLASS
        } else {
            w!("SundownFake")
        };
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(procedure),
            lpszClassName: class,
            ..Default::default()
        });
        let style = WINDOW_STYLE::default();
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class,
            None,
            style,
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        )?;
        println!("{}", hwnd.0 as isize);
        publish(hwnd);
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            DispatchMessageW(&message);
        }
    }
    Ok(())
}

/// Makes the status fit the settings, and writes it to the title.
fn publish(hwnd: HWND) {
    let config = Config::load().unwrap_or_default();
    let status = Status {
        state: match (&config.video, config.paused) {
            (None, _) => State::Idle,
            (_, true) => State::Paused,
            _ => State::Playing,
        },
        reason: if config.paused { "manual" } else { "" }.into(),
        can_capture: config.video.is_some(),
        last_app: Some("editor.exe".into()),
        video: config.video,
    };
    let title = HSTRING::from(status.encode());
    let _ = unsafe { SetWindowTextW(hwnd, &title) };
}

fn command(id: u32) -> bool {
    println!("id {id}");
    let mut config = Config::load().unwrap_or_default();
    match id {
        ID_PAUSE_ON => config.paused = true,
        ID_RESUME => config.paused = false,
        ID_SAVER => config.pause_on_energy_saver ^= true,
        ID_PLAYLIST_OFF => config.playlist = None,
        ID_NEXT => {
            let folder = config.playlist.clone().unwrap_or_default();
            let videos = playlist::videos(&folder).unwrap_or_default();
            let at = videos
                .iter()
                .position(|path| Some(path) == config.video.as_ref());
            config.video = videos
                .get(at.map_or(0, |at| (at + 1) % videos.len()))
                .cloned();
        }
        ID_STILL => config.original_wallpaper = Some("before.jpg".into()),
        ID_RESTORE => config.original_wallpaper = None,
        // The real one writes to the registry.
        ID_AUTOSTART => return false,
        _ => match INTERVALS.get(id.wrapping_sub(ID_INTERVALS) as usize) {
            Some((minutes, _)) => config.playlist_minutes = *minutes,
            None => return false,
        },
    }
    config.save().is_ok()
}

fn text(kind: usize, text: &str) -> bool {
    println!("text {:x} {text}", kind & 0xff);
    let mut config = Config::load().unwrap_or_default();
    let path = PathBuf::from(text);
    match kind {
        COPY_VIDEO if path.extension().is_some_and(|end| end == "mp4") => config.video = Some(path),
        COPY_PLAYLIST => config.playlist = Some(path),
        COPY_TOGGLE_APP => {
            let name = text.to_lowercase();
            match config.pause_apps.iter().position(|app| *app == name) {
                Some(at) => drop(config.pause_apps.remove(at)),
                None => config.pause_apps.push(name),
            }
        }
        _ => return false,
    }
    config.save().is_ok()
}

unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let done = match message {
        WM_COMMAND => command(wparam.0 as u32),
        WM_COPYDATA => {
            let data = unsafe { &*(lparam.0 as *const COPYDATASTRUCT) };
            let units = data.cbData as usize / 2;
            let wide = unsafe { std::slice::from_raw_parts(data.lpData.cast::<u16>(), units) };
            text(data.dwData, &String::from_utf16_lossy(wide))
        }
        _ => return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    };
    publish(hwnd);
    LRESULT(if done { REPLY_DONE } else { REPLY_FAILED })
}
