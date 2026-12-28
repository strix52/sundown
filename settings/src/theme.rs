//! The colours: those of Windows 11 in light or dark mode, with the sunset
//! orange of Sundown's icon.

use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Gdi::{
    COLOR_BTNFACE, COLOR_BTNTEXT, COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT,
    COLOR_WINDOW, COLOR_WINDOWTEXT, GetSysColor, SYS_COLOR_INDEX,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};
use windows::core::w;

pub type Color = D2D1_COLOR_F;

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub dark: bool,
    /// The user chose the colours in Windows, for more contrast.
    pub contrast: bool,
    pub window: Color,
    pub text: Color,
    pub muted: Color,
    pub disabled: Color,
    pub card: Color,
    pub card_edge: Color,
    pub control: Color,
    pub control_hover: Color,
    pub control_pressed: Color,
    pub control_edge: Color,
    /// For controls without a frame, and tiles.
    pub quiet_hover: Color,
    pub quiet_pressed: Color,
    pub accent: Color,
    pub accent_hover: Color,
    pub accent_pressed: Color,
    pub on_accent: Color,
    /// The frame and the knob of a switch that is off.
    pub switch: Color,
    pub menu: Color,
    pub menu_edge: Color,
    pub picture: Color,
    pub scrollbar: Color,
    pub good: Color,
    pub bad: Color,
    pub error: Color,
}

const fn rgb(value: u32) -> Color {
    Color {
        r: ((value >> 16) & 255) as f32 / 255.,
        g: ((value >> 8) & 255) as f32 / 255.,
        b: (value & 255) as f32 / 255.,
        a: 1.,
    }
}

pub const fn alpha(color: Color, a: f32) -> Color {
    Color { a, ..color }
}

const WHITE: Color = rgb(0xffffff);
const BLACK: Color = rgb(0);

impl Theme {
    pub fn now() -> Self {
        if high_contrast() {
            return Self::contrast();
        }
        #[cfg(feature = "driver")]
        match std::env::var("SUNDOWN_THEME").as_deref() {
            Ok("light") => return Self::light(),
            Ok("dark") => return Self::dark(),
            _ => {}
        }
        if windows_is_dark() {
            Self::dark()
        } else {
            Self::light()
        }
    }

    fn dark() -> Self {
        Self {
            dark: true,
            contrast: false,
            window: rgb(0x202020),
            text: WHITE,
            muted: alpha(WHITE, 0.70),
            disabled: alpha(WHITE, 0.36),
            card: alpha(WHITE, 0.05),
            card_edge: alpha(WHITE, 0.06),
            control: alpha(WHITE, 0.07),
            control_hover: alpha(WHITE, 0.11),
            control_pressed: alpha(WHITE, 0.04),
            control_edge: alpha(WHITE, 0.09),
            quiet_hover: alpha(WHITE, 0.07),
            quiet_pressed: alpha(WHITE, 0.04),
            accent: rgb(0xde987c),
            accent_hover: rgb(0xe4ab94),
            accent_pressed: rgb(0xd88664),
            on_accent: rgb(0x25130e),
            switch: alpha(WHITE, 0.60),
            menu: rgb(0x2c2c2c),
            menu_edge: alpha(WHITE, 0.10),
            picture: alpha(WHITE, 0.06),
            scrollbar: alpha(WHITE, 0.54),
            good: rgb(0x6ccb5f),
            bad: rgb(0xff99a4),
            error: rgb(0x442726),
        }
    }

    fn light() -> Self {
        Self {
            dark: false,
            contrast: false,
            window: rgb(0xf3f3f3),
            text: alpha(BLACK, 0.90),
            muted: alpha(BLACK, 0.61),
            disabled: alpha(BLACK, 0.36),
            card: alpha(WHITE, 0.70),
            card_edge: alpha(BLACK, 0.06),
            control: alpha(WHITE, 0.80),
            control_hover: alpha(BLACK, 0.035),
            control_pressed: alpha(BLACK, 0.06),
            control_edge: alpha(BLACK, 0.12),
            quiet_hover: alpha(BLACK, 0.045),
            quiet_pressed: alpha(BLACK, 0.07),
            accent: rgb(0xab4f2b),
            accent_hover: rgb(0x974626),
            accent_pressed: rgb(0x833d21),
            on_accent: WHITE,
            switch: alpha(BLACK, 0.55),
            menu: rgb(0xfbfbfb),
            menu_edge: alpha(BLACK, 0.12),
            picture: alpha(BLACK, 0.06),
            scrollbar: alpha(BLACK, 0.45),
            good: rgb(0x0f7b0f),
            bad: rgb(0xc42b1c),
            error: rgb(0xfde7e9),
        }
    }

    fn contrast() -> Self {
        let (window, text) = (system(COLOR_WINDOW), system(COLOR_WINDOWTEXT));
        let (button, on_button) = (system(COLOR_BTNFACE), system(COLOR_BTNTEXT));
        let (accent, on_accent) = (system(COLOR_HIGHLIGHT), system(COLOR_HIGHLIGHTTEXT));
        Self {
            dark: window.r + window.g + window.b < 1.5,
            contrast: true,
            window,
            text,
            muted: text,
            disabled: system(COLOR_GRAYTEXT),
            card: window,
            card_edge: text,
            control: button,
            control_hover: button,
            control_pressed: button,
            control_edge: on_button,
            quiet_hover: button,
            quiet_pressed: button,
            accent,
            accent_hover: accent,
            accent_pressed: accent,
            on_accent,
            switch: text,
            menu: window,
            menu_edge: text,
            picture: button,
            scrollbar: text,
            good: text,
            bad: text,
            error: window,
        }
    }
}

fn system(index: SYS_COLOR_INDEX) -> Color {
    // Red is in the lowest byte.
    let value = unsafe { GetSysColor(index) };
    rgb((value & 0xff) << 16 | value & 0xff00 | (value >> 16) & 0xff)
}

fn windows_is_dark() -> bool {
    let (mut light, mut size) = (1u32, 4u32);
    let _ = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut light).cast()),
            Some(&raw mut size),
        )
    };
    light == 0
}

fn high_contrast() -> bool {
    let mut info = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            info.cbSize,
            Some((&raw mut info).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    read.is_ok() && info.dwFlags.contains(HCF_HIGHCONTRASTON)
}
