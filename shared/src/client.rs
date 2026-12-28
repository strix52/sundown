//! Sends commands to the running `sundown.exe` and reads its status.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetWindowTextW, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_COMMAND, WM_COPYDATA,
};

use crate::protocol::{CONTROL_CLASS, REPLY_BUSY, REPLY_DONE, Status};

const TIMEOUT_MS: u32 = 5_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    Done,
    /// Its menu or a file dialog is open.
    Busy,
    /// Sundown took the command, but could not do it.
    Failed,
    /// Sundown hangs, or it ended.
    NoAnswer,
}

/// The control window of the running instance.
pub fn find() -> Option<HWND> {
    unsafe { FindWindowW(CONTROL_CLASS, None) }.ok()
}

/// `None` when the running copy is Sundown 0.2 or older. For a window of
/// another process, Windows returns the stored title and sends no message.
pub fn status(hwnd: HWND) -> Option<Status> {
    // A fixed size: the title can grow between two calls.
    let mut title = vec![0u16; 64 * 1024];
    let length = unsafe { GetWindowTextW(hwnd, &mut title) }.max(0) as usize;
    Status::decode(&String::from_utf16_lossy(&title[..length]))
}

/// Sends a `WM_COMMAND` id from `protocol` and waits until it is handled.
pub fn command(hwnd: HWND, id: u32) -> Reply {
    send(hwnd, WM_COMMAND, id as usize, 0)
}

/// Sends a `WM_COPYDATA` kind from `protocol`, with its text.
pub fn text(hwnd: HWND, kind: usize, text: &OsStr) -> Reply {
    let wide: Vec<u16> = text.encode_wide().collect();
    let data = COPYDATASTRUCT {
        dwData: kind,
        cbData: (wide.len() * 2) as u32,
        lpData: wide.as_ptr() as *mut _,
    };
    send(hwnd, WM_COPYDATA, 0, &raw const data as isize)
}

fn send(hwnd: HWND, message: u32, wparam: usize, lparam: isize) -> Reply {
    let mut reply = 0;
    let sent = unsafe {
        SendMessageTimeoutW(
            hwnd,
            message,
            WPARAM(wparam),
            LPARAM(lparam),
            SMTO_ABORTIFHUNG,
            TIMEOUT_MS,
            Some(&raw mut reply),
        )
    };
    match reply as isize {
        _ if sent.0 == 0 => Reply::NoAnswer,
        REPLY_DONE => Reply::Done,
        REPLY_BUSY => Reply::Busy,
        _ => Reply::Failed,
    }
}
