//! Tiny state-change log: one file per run, plus stderr when it is redirected.
//! The file of the run before stays as `wallpaper.old.log`, so a crash can be read
//! after the next start.

use std::fmt;
use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;

use windows::Win32::System::SystemInformation::GetLocalTime;

static FILE: Mutex<Option<File>> = Mutex::new(None);

pub fn init(path: &Path) {
    let _ = std::fs::rename(path, path.with_extension("old.log"));
    if let Ok(file) = File::create(path)
        && let Ok(mut slot) = FILE.lock()
    {
        *slot = Some(file);
    }
    let date = unsafe { GetLocalTime() };
    write(format_args!(
        "Log of {:04}-{:02}-{:02}",
        date.wYear, date.wMonth, date.wDay
    ));
    // Release builds abort on a panic, and there is no console to see it.
    std::panic::set_hook(Box::new(|info| write(format_args!("Crash: {info}"))));
}

pub fn write(args: fmt::Arguments) {
    let time = unsafe { GetLocalTime() };
    let line = format!(
        "{:02}:{:02}:{:02}.{:03} {args}\r\n",
        time.wHour, time.wMinute, time.wSecond, time.wMilliseconds
    );
    let _ = std::io::stderr().write_all(line.as_bytes());
    let slot = if std::thread::panicking() {
        // This thread may hold the lock.
        FILE.try_lock().ok()
    } else {
        FILE.lock().ok()
    };
    if let Some(mut slot) = slot
        && let Some(file) = slot.as_mut()
    {
        let _ = file.write_all(line.as_bytes());
    }
}

macro_rules! log {
    ($($arg:tt)*) => { $crate::log::write(format_args!($($arg)*)) };
}
pub(crate) use log;
