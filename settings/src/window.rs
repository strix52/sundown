//! The Win32 side: one window, its messages, and its look in the title bar.

use std::cell::RefCell;
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, HBRUSH, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
    MonitorFromPoint, PAINTSTRUCT, UpdateWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::{
    OleInitialize, OleUninitialize, RegisterDragDrop, RevokeDragDrop,
};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, PCWSTR, Result, w};

use crate::app::App;
use crate::drop::Target;
use crate::theme::Theme;
use crate::work::Workers;

const TITLE: PCWSTR = w!("Sundown settings");
const CLASS: PCWSTR = w!("SundownSettings");
const SIZE: (f32, f32) = (720., 640.);
const LEAST: (f32, f32) = (560., 400.);
/// The first page waits this long for the videos, so that it does not jump.
const FIRST_READ: Duration = Duration::from_millis(150);

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// `None` while the app handles another message. Windows sends some messages
/// in the middle of a call.
pub fn with<R>(work: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|app| Some(work(app.try_borrow_mut().ok()?.as_mut()?)))
}

struct Ole;

impl Drop for Ole {
    fn drop(&mut self) {
        unsafe { OleUninitialize() };
    }
}

struct Window(HWND);

impl Drop for Window {
    fn drop(&mut self) {
        if unsafe { IsWindow(Some(self.0)) }.as_bool() {
            let _ = unsafe { DestroyWindow(self.0) };
        }
        APP.with(|slot| drop(slot.borrow_mut().take()));
    }
}

pub fn run() -> Result<()> {
    let (workers, events) = Workers::start();
    unsafe {
        OleInitialize(None)?;
        let _ole = Ole;
        let instance = GetModuleHandleW(None)?.into();
        // 1 is the icon in `sundown-settings.rc`.
        let icon = PCWSTR(1 as _);
        let load = |size| {
            let size = GetSystemMetrics(size);
            LoadImageW(Some(instance), icon, IMAGE_ICON, size, size, LR_SHARED)
                .map(|icon| HICON(icon.0))
                .unwrap_or_default()
        };
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            hIcon: load(SM_CXICON),
            hIconSm: load(SM_CXSMICON),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: HBRUSH::default(),
            lpszClassName: CLASS,
            ..Default::default()
        });
        let place = first_place();
        let window = Window(CreateWindowExW(
            // Like a dialog: tiling window managers let it float above the tiles.
            WS_EX_DLGMODALFRAME,
            CLASS,
            TITLE,
            WS_OVERLAPPEDWINDOW,
            place.left,
            place.top,
            place.right - place.left,
            place.bottom - place.top,
            None,
            None,
            Some(instance),
            None,
        )?);
        let hwnd = window.0;
        // This window style hides the icon of the class.
        let small = LPARAM(load(SM_CXSMICON).0 as isize);
        SendMessageW(
            hwnd,
            WM_SETICON,
            Some(WPARAM(ICON_SMALL as usize)),
            Some(small),
        );

        let scale = GetDpiForWindow(hwnd) as f32 / 96.;
        let first = events.recv_timeout(FIRST_READ).ok();
        let mut client = RECT::default();
        GetClientRect(hwnd, &mut client)?;
        let mut app = App::new(hwnd, workers.clone(), events, scale)?;
        app.resize(client.right as u32, client.bottom as u32);
        app.open(first);
        APP.with(|slot| *slot.borrow_mut() = Some(app));
        workers.attach(hwnd);
        with(App::events);
        RegisterDragDrop(hwnd, &Target::create(hwnd))?;

        // Hidden until the first frame is there, so that nothing flashes.
        set(hwnd, DWMWA_CLOAK, &BOOL(1));
        let _ = ShowWindow(hwnd, SW_SHOWDEFAULT);
        let _ = UpdateWindow(hwnd);
        set(hwnd, DWMWA_CLOAK, &BOOL(0));

        let mut message = MSG::default();
        loop {
            match GetMessageW(&mut message, None, 0, 0).0 {
                -1 => return Err(windows::core::Error::from_thread()),
                0 => break,
                _ => DispatchMessageW(&message),
            };
        }
        workers.attach(HWND::default());
    }
    Ok(())
}

/// In the middle of the main screen, and not larger than its free part.
fn first_place() -> RECT {
    unsafe {
        let monitor = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(monitor, &mut info);
        let (mut dpi, mut same) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut same);
        let work = info.rcWork;
        let size = wanted_size();
        let fit = |wanted: f32, from: i32, to: i32| {
            let length = ((wanted * dpi as f32 / 96.) as i32).min(to - from);
            let start = from + (to - from - length) / 2;
            (start, start + length)
        };
        let (left, right) = fit(size.0, work.left, work.right);
        let (top, bottom) = fit(size.1, work.top, work.bottom);
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }
}

fn wanted_size() -> (f32, f32) {
    // For screenshots: `SUNDOWN_SIZE=1200x800`, in driver builds only.
    #[cfg(feature = "driver")]
    if let Ok(size) = std::env::var("SUNDOWN_SIZE")
        && let Some((width, height)) = size.split_once('x')
        && let (Ok(width), Ok(height)) = (width.parse(), height.parse())
    {
        return (width, height);
    }
    SIZE
}

fn set<T>(hwnd: HWND, attribute: DWMWINDOWATTRIBUTE, value: &T) -> bool {
    let size = size_of::<T>() as u32;
    unsafe { DwmSetWindowAttribute(hwnd, attribute, (&raw const *value).cast(), size) }.is_ok()
}

/// Gives the title bar the colours of the theme. True when Mica is behind the
/// window. Windows 11 22H2 and later have it.
pub fn dress(hwnd: HWND, theme: &Theme) -> bool {
    set(
        hwnd,
        DWMWA_USE_IMMERSIVE_DARK_MODE,
        &BOOL(theme.dark.into()),
    );
    #[cfg(feature = "driver")]
    let print = std::env::var_os("SUNDOWN_PRINT").is_some();
    #[cfg(not(feature = "driver"))]
    let print = false;
    let solid = theme.contrast || print;
    let kind = if solid {
        DWMSBT_NONE
    } else {
        DWMSBT_MAINWINDOW
    };
    let mica = set(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &kind) && !solid;
    // Mica goes under the whole window, not only under the title bar.
    let all = if mica { -1 } else { 0 };
    let margins = MARGINS {
        cxLeftWidth: all,
        cxRightWidth: all,
        cyTopHeight: all,
        cyBottomHeight: all,
    };
    mica && unsafe { DwmExtendFrameIntoClientArea(hwnd, &margins) }.is_ok()
}

pub fn show_existing() {
    // A second launch can arrive before the first has made its window.
    for _ in 0..50 {
        unsafe {
            if let Ok(hwnd) = FindWindowW(CLASS, TITLE)
                && IsWindowVisible(hwnd).as_bool()
            {
                if IsIconic(hwnd).as_bool() {
                    let _ = ShowWindowAsync(hwnd, SW_RESTORE);
                }
                let _ = SetForegroundWindow(hwnd);
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub fn report(error: &windows::core::Error) {
    let text = HSTRING::from(format!("The window cannot open.\n{}", error.message()));
    unsafe { MessageBoxW(None, &text, TITLE, MB_ICONERROR) };
}

unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match message {
            // Direct2D paints everything.
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut paint);
                with(|app| app.paint(dc));
                let _ = EndPaint(hwnd, &paint);
                return LRESULT(0);
            }
            #[cfg(feature = "driver")]
            WM_PRINTCLIENT if std::env::var_os("SUNDOWN_PRINT").is_some() => {
                // PrintWindow on a hidden desktop has no DWM surface to copy.
                with(|app| app.paint(windows::Win32::Graphics::Gdi::HDC(wparam.0 as _)));
                return LRESULT(0);
            }
            WM_GETMINMAXINFO => {
                let scale = GetDpiForWindow(hwnd) as f32 / 96.;
                let info = &mut *(lparam.0 as *mut MINMAXINFO);
                info.ptMinTrackSize = POINT {
                    x: (LEAST.0 * scale) as i32,
                    y: (LEAST.1 * scale) as i32,
                };
                return LRESULT(0);
            }
            WM_DPICHANGED => {
                with(|app| app.set_scale((wparam.0 & 0xffff) as f32 / 96.));
                let to = &*(lparam.0 as *const RECT);
                let (width, height) = (to.right - to.left, to.bottom - to.top);
                let flags = SWP_NOZORDER | SWP_NOACTIVATE;
                let _ = SetWindowPos(hwnd, None, to.left, to.top, width, height, flags);
                return LRESULT(0);
            }
            WM_GETOBJECT => {
                if let Some(answer) = crate::uia::answer(hwnd, wparam, lparam) {
                    return answer;
                }
            }
            crate::uia::WM_DESCRIBE => {
                if let Some(tree) = with(|app| app.describe()) {
                    crate::uia::update(hwnd, tree);
                }
                return LRESULT(0);
            }
            WM_DESTROY => {
                let _ = RevokeDragDrop(hwnd);
                PostQuitMessage(0);
                return LRESULT(0);
            }
            _ => {
                if let Some(Some(answer)) = with(|app| app.message(message, wparam, lparam)) {
                    return answer;
                }
            }
        }
        DefWindowProcW(hwnd, message, wparam, lparam)
    }
}
