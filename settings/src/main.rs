#![windows_subsystem = "windows"]

//! The window of Sundown, drawn with Direct2D and without a UI framework. It
//! holds no settings of its own: it shows what `sundown.exe` reports and sends
//! it commands. Closing it frees all its memory.

mod app;
mod drop;
mod geometry;
mod link;
mod page;
mod paint;
mod theme;
mod thumbnail;
mod uia;
mod window;
mod work;

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
use windows::Win32::System::Threading::CreateMutexW;
use windows::core::w;

fn main() {
    let name = if cfg!(feature = "driver") {
        w!("Local\\Sundown.Settings.Driver")
    } else {
        w!("Local\\Sundown.Settings")
    };
    // The handle stays open until the process ends.
    let mutex = unsafe { CreateMutexW(None, false, name) };
    if mutex.is_ok() && unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        window::show_existing();
        return;
    }
    if let Err(error) = window::run() {
        window::report(&error);
    }
    // Background reads and thumbnail requests have nothing to save on exit.
}
