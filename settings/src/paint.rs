//! Draws the window with Direct2D and DirectWrite.

use std::cell::RefCell;
use std::collections::HashMap;

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
#[cfg(feature = "driver")]
use windows::Win32::{Foundation::RECT, Graphics::Gdi::HDC};
use windows::core::{Result, w};
use windows_numerics::Matrix3x2;

use crate::geometry::{Rect, Scroll};
use crate::page::*;
use crate::theme::{Color, Theme, alpha};
use crate::thumbnail::Image;

/// The scrollbar at the right edge: the width of its area and of its thumb.
pub const SCROLLBAR: f32 = 14.;
const THUMB: (f32, f32) = (3., 7.);
const RADIUS: f32 = 4.;
const CARD_RADIUS: f32 = 8.;

/// Everything to draw in one frame.
pub struct Scene<'a> {
    pub theme: &'a Theme,
    /// Leaves the background to Mica, the wallpaper tint of Windows 11.
    pub mica: bool,
    pub page: &'a Page,
    pub scroll: Scroll,
    /// Where the page starts, below the error.
    pub top: f32,
    pub width: f32,
    pub error: Option<&'a str>,
    pub hover: Option<Id>,
    pub pressed: Option<Id>,
    /// Only while the keyboard is in use.
    pub focus: Option<Id>,
    pub hero: Option<&'a ID2D1Bitmap>,
    /// One per tile, in the same order.
    pub clips: Vec<Option<&'a ID2D1Bitmap>>,
    pub menu: Option<&'a Menu>,
    /// The text, the place of the mouse, and the width of the box.
    pub tip: Option<(&'a str, f32, f32, f32)>,
    pub dropping: bool,
    /// The mouse is on the scrollbar, or drags it.
    pub scrollbar: bool,
}

/// By text, font and the bits of the width.
type Sizes = HashMap<(String, Font, u32), (f32, f32)>;

struct Format {
    line: IDWriteTextFormat,
    wrap: IDWriteTextFormat,
}

pub struct Painter {
    factory: ID2D1Factory,
    write: IDWriteFactory,
    formats: HashMap<Font, Format>,
    target: Option<(ID2D1HwndRenderTarget, ID2D1SolidColorBrush)>,
    #[cfg(feature = "driver")]
    print: Option<(ID2D1DCRenderTarget, ID2D1SolidColorBrush)>,
    scale: f32,
    /// Texts keep their size, so the page is cheap to build again.
    sizes: RefCell<Sizes>,
}

impl Measure for Painter {
    fn size(&self, text: &str, font: Font, width: f32) -> (f32, f32) {
        let key = (text.to_owned(), font, width.to_bits());
        if let Some(size) = self.sizes.borrow().get(&key) {
            return *size;
        }
        let size = self.measure(text, font, width).unwrap_or_default();
        let mut sizes = self.sizes.borrow_mut();
        // While the window changes its size, each width is new.
        if sizes.len() > 500 {
            sizes.clear();
        }
        sizes.insert(key, size);
        size
    }
}

impl Painter {
    pub fn new() -> Result<Self> {
        let write: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        let mut formats = HashMap::new();
        for font in [
            Font::Title,
            Font::Heading,
            Font::Body,
            Font::Small,
            Font::Icon,
            Font::IconSmall,
            Font::IconLarge,
        ] {
            formats.insert(font, format(&write, font)?);
        }
        Ok(Self {
            factory: unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? },
            write,
            formats,
            target: None,
            #[cfg(feature = "driver")]
            print: None,
            scale: 1.,
            sizes: RefCell::default(),
        })
    }

    fn measure(&self, text: &str, font: Font, width: f32) -> Result<(f32, f32)> {
        let format = &self.formats[&font];
        let (format, width) = if width.is_finite() {
            (&format.wrap, width)
        } else {
            (&format.line, 1e5)
        };
        let text: Vec<u16> = text.encode_utf16().collect();
        let mut metrics = DWRITE_TEXT_METRICS::default();
        unsafe {
            let layout = self.write.CreateTextLayout(&text, format, width, 1e5)?;
            layout.GetMetrics(&mut metrics)?;
        }
        Ok((metrics.width, metrics.height))
    }

    pub fn resize(&mut self, width: u32, height: u32, scale: f32) {
        self.scale = scale;
        #[cfg(feature = "driver")]
        if let Some((target, _)) = &self.print {
            unsafe { target.SetDpi(96. * scale, 96. * scale) };
        }
        if let Some((target, _)) = &self.target {
            let size = D2D_SIZE_U { width, height };
            unsafe {
                target.SetDpi(96. * scale, 96. * scale);
                if target.Resize(&size).is_err() {
                    self.target = None;
                }
            }
        }
    }

    /// Makes the target when there is none. True when it is new, because then
    /// the old pictures are lost.
    pub fn prepare(&mut self, hwnd: HWND, width: u32, height: u32) -> Result<bool> {
        if self.target.is_some() {
            return Ok(false);
        }
        let format = D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        };
        // The processor draws this small window fast enough, and a Direct3D
        // device would take more memory than all the rest.
        #[allow(unused_mut)]
        let mut kind = D2D1_RENDER_TARGET_TYPE_SOFTWARE;
        #[cfg(feature = "driver")]
        if std::env::var_os("SUNDOWN_GPU").is_some() {
            kind = D2D1_RENDER_TARGET_TYPE_HARDWARE;
        }
        let target = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: kind,
            pixelFormat: format,
            dpiX: 96. * self.scale,
            dpiY: 96. * self.scale,
            ..Default::default()
        };
        #[cfg(feature = "driver")]
        if std::env::var_os("SUNDOWN_PRINT").is_some() {
            if self.print.is_some() {
                return Ok(false);
            }
            unsafe {
                let target = self.factory.CreateDCRenderTarget(&target)?;
                target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                let brush = target.CreateSolidColorBrush(&Color::default(), None)?;
                self.print = Some((target, brush));
            }
            return Ok(true);
        }
        let window = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd,
            pixelSize: D2D_SIZE_U { width, height },
            presentOptions: D2D1_PRESENT_OPTIONS_NONE,
        };
        unsafe {
            let target = self.factory.CreateHwndRenderTarget(&target, &window)?;
            // Coloured edges do not work on Mica, and Windows 11 has none either.
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = target.CreateSolidColorBrush(&Color::default(), None)?;
            self.target = Some((target, brush));
        }
        Ok(true)
    }

    pub fn picture(&self, image: &Image) -> Option<ID2D1Bitmap> {
        let target = self.target.as_ref().map(|(target, _)| &**target);
        #[cfg(feature = "driver")]
        let target = target.or_else(|| self.print.as_ref().map(|(target, _)| &**target));
        let target = target?;
        let size = D2D_SIZE_U {
            width: image.width,
            height: image.height,
        };
        let properties = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                // The shell can leave alpha at 0.
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: 96.,
            dpiY: 96.,
        };
        let pixels = Some(image.pixels.as_ptr().cast());
        unsafe { target.CreateBitmap(size, pixels, image.width * 4, &properties) }.ok()
    }

    /// An error means that the target is lost: prepare a new one and try again.
    pub fn draw(&mut self, scene: &Scene) -> Result<()> {
        let Some((target, brush)) = &self.target else {
            return Ok(());
        };
        let drawn = self.draw_to(target, brush, scene);
        if drawn.is_err() {
            self.target = None;
        }
        drawn
    }

    #[cfg(feature = "driver")]
    pub fn print(&mut self, dc: HDC, width: u32, height: u32, scene: &Scene) -> Result<()> {
        let Some((target, brush)) = &self.print else {
            return Ok(());
        };
        let bounds = RECT {
            right: width as i32,
            bottom: height as i32,
            ..Default::default()
        };
        unsafe { target.BindDC(dc, &bounds)? };
        let drawn = self.draw_to(target, brush, scene);
        if drawn.is_err() {
            self.print = None;
        }
        drawn
    }

    fn draw_to(
        &self,
        target: &ID2D1RenderTarget,
        brush: &ID2D1SolidColorBrush,
        scene: &Scene,
    ) -> Result<()> {
        let frame = Frame {
            target,
            brush,
            formats: &self.formats,
            scale: self.scale,
            theme: scene.theme,
        };
        unsafe {
            target.BeginDraw();
            frame.scene(scene);
            target.EndDraw(None, None)
        }
    }
}

fn format(write: &IDWriteFactory, font: Font) -> Result<Format> {
    let (family, size, weight) = match font {
        Font::Title => (
            w!("Segoe UI Variable Display"),
            20.,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
        ),
        Font::Heading => (
            w!("Segoe UI Variable Text"),
            16.,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
        ),
        Font::Body => (w!("Segoe UI Variable Text"), 14., DWRITE_FONT_WEIGHT_NORMAL),
        Font::Small => (
            w!("Segoe UI Variable Small"),
            12.,
            DWRITE_FONT_WEIGHT_NORMAL,
        ),
        Font::Icon => (w!("Segoe Fluent Icons"), 16., DWRITE_FONT_WEIGHT_NORMAL),
        Font::IconSmall => (w!("Segoe Fluent Icons"), 10., DWRITE_FONT_WEIGHT_NORMAL),
        Font::IconLarge => (w!("Segoe Fluent Icons"), 24., DWRITE_FONT_WEIGHT_NORMAL),
    };
    let make = || unsafe {
        write.CreateTextFormat(
            family,
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            w!("en-us"),
        )
    };
    let (line, wrap) = (make()?, make()?);
    unsafe {
        line.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        line.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        if matches!(font, Font::Icon | Font::IconSmall | Font::IconLarge) {
            line.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
        } else {
            let trimming = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                ..Default::default()
            };
            let sign = write.CreateEllipsisTrimmingSign(&line)?;
            line.SetTrimming(&trimming, &sign)?;
        }
        // Lines of 20, like the text styles of Windows 11.
        wrap.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, 20., 15.)?;
    }
    Ok(Format { line, wrap })
}

fn d2d(rect: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: rect.x,
        top: rect.y,
        right: rect.right(),
        bottom: rect.bottom(),
    }
}

struct Frame<'a> {
    target: &'a ID2D1RenderTarget,
    brush: &'a ID2D1SolidColorBrush,
    formats: &'a HashMap<Font, Format>,
    scale: f32,
    theme: &'a Theme,
}

impl Frame<'_> {
    /// Moves an edge to a whole pixel, so that it is sharp at 125% too.
    fn snap(&self, value: f32) -> f32 {
        (value * self.scale).round() / self.scale
    }

    fn snapped(&self, rect: Rect) -> Rect {
        let (x, y) = (self.snap(rect.x), self.snap(rect.y));
        Rect::new(
            x,
            y,
            self.snap(rect.right()) - x,
            self.snap(rect.bottom()) - y,
        )
    }

    /// The thickness of a thin line: whole pixels.
    fn hair(&self) -> f32 {
        self.scale.floor().max(1.) / self.scale
    }

    fn color(&self, color: Color) -> &ID2D1SolidColorBrush {
        unsafe { self.brush.SetColor(&color) };
        self.brush
    }

    fn fill(&self, rect: Rect, radius: f32, color: Color) {
        let shape = D2D1_ROUNDED_RECT {
            rect: d2d(rect),
            radiusX: radius,
            radiusY: radius,
        };
        unsafe { self.target.FillRoundedRectangle(&shape, self.color(color)) };
    }

    /// A frame inside the edge of `rect`.
    fn edge(&self, rect: Rect, radius: f32, width: f32, color: Color) {
        let radius = (radius - width / 2.).max(0.);
        let shape = D2D1_ROUNDED_RECT {
            rect: d2d(rect.inset(width / 2.)),
            radiusX: radius,
            radiusY: radius,
        };
        let brush = self.color(color);
        unsafe { self.target.DrawRoundedRectangle(&shape, brush, width, None) };
    }

    fn text(&self, text: &str, rect: Rect, font: Font, color: Color, wrap: bool) {
        let text: Vec<u16> = text.encode_utf16().collect();
        let format = &self.formats[&font];
        unsafe {
            self.target.DrawText(
                &text,
                if wrap { &format.wrap } else { &format.line },
                &d2d(rect),
                self.color(color),
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    fn icon(&self, icon: char, rect: Rect, font: Font, color: Color) {
        self.text(icon.encode_utf8(&mut [0; 4]), rect, font, color, false);
    }

    fn origin(&self, y: f32) {
        let matrix = Matrix3x2::translation(0., y);
        unsafe { self.target.SetTransform(&matrix) };
    }

    /// Fills a rounded rectangle with the middle of a picture, or with a film
    /// icon while there is none.
    fn picture(&self, bitmap: Option<&ID2D1Bitmap>, rect: Rect, radius: f32) {
        let theme = self.theme;
        let Some(bitmap) = bitmap else {
            self.fill(rect, radius, theme.picture);
            self.icon(icon::FILM, rect, Font::IconLarge, theme.muted);
            return;
        };
        unsafe {
            let size = bitmap.GetSize();
            let scale = (rect.w / size.width).max(rect.h / size.height);
            let x = rect.x + (rect.w - size.width * scale) / 2.;
            let y = rect.y + (rect.h - size.height * scale) / 2.;
            let properties = D2D1_BITMAP_BRUSH_PROPERTIES {
                interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                ..Default::default()
            };
            let Ok(brush) = self
                .target
                .CreateBitmapBrush(bitmap, Some(&properties), None)
            else {
                return;
            };
            brush.SetTransform(&Matrix3x2 {
                M11: scale,
                M12: 0.,
                M21: 0.,
                M22: scale,
                M31: x,
                M32: y,
            });
            let shape = D2D1_ROUNDED_RECT {
                rect: d2d(rect),
                radiusX: radius,
                radiusY: radius,
            };
            self.target.FillRoundedRectangle(&shape, &brush);
        }
    }

    fn scene(&self, scene: &Scene) {
        let theme = self.theme;
        let background = if scene.mica {
            Color::default()
        } else {
            theme.window
        };
        let view = Rect::new(0., self.snap(scene.top), scene.width, scene.scroll.view);
        unsafe { self.target.Clear(Some(&background)) };

        let whole = D2D1_ANTIALIAS_MODE_ALIASED;
        unsafe { self.target.PushAxisAlignedClip(&d2d(view), whole) };
        self.origin(self.snap(scene.top - scene.scroll.offset));
        let (first, last) = (
            scene.scroll.offset - 8.,
            scene.scroll.offset + scene.scroll.view + 8.,
        );
        for item in &scene.page.items {
            self.item(item, scene, first, last);
        }
        let mut clips = scene.clips.iter();
        for control in &scene.page.controls {
            let bitmap = match control.kind {
                Kind::Clip(_) => clips.next().copied().flatten(),
                _ => None,
            };
            if control.rect.crosses(first, last) {
                self.control(control, scene, bitmap);
            }
        }
        self.origin(0.);
        self.scrollbar(scene, view);
        if scene.dropping {
            self.fill(view, 0., alpha(theme.accent, 0.12));
            self.edge(view.inset(4.), CARD_RADIUS, 2., theme.accent);
        }
        unsafe { self.target.PopAxisAlignedClip() };

        if let Some(error) = scene.error {
            let bar = Rect::new(0., 0., scene.width, scene.top);
            self.fill(self.snapped(bar), 0., theme.error);
            let line = Rect::new(0., self.snap(scene.top) - self.hair(), scene.width, 1.);
            self.fill(line, 0., theme.card_edge);
            let icon = Rect::new(PADDING, 8., 16., 20.);
            self.icon(icon::WARNING, icon, Font::Icon, theme.bad);
            let left = PADDING + ICON;
            let text = Rect::new(left, 8., scene.width - left - PADDING, scene.top - 16.);
            self.text(error, text, Font::Body, theme.text, true);
        }
        if let Some(menu) = scene.menu {
            self.menu(menu);
        }
        if let Some(tip) = scene.tip {
            self.tip(tip, scene);
        }
    }

    fn item(&self, item: &Item, scene: &Scene, first: f32, last: f32) {
        let theme = self.theme;
        let tone = |tone: Tone| match tone {
            Tone::Text => theme.text,
            Tone::Muted => theme.muted,
            Tone::Good => theme.good,
            Tone::Bad => theme.bad,
        };
        match item {
            Item::Text {
                rect,
                text,
                font,
                tone: color,
                wrap,
            } if rect.crosses(first, last) => self.text(text, *rect, *font, tone(*color), *wrap),
            Item::Dot(rect, color) => self.fill(self.snapped(*rect), 4., tone(*color)),
            Item::Hero(rect) if rect.crosses(first, last) => {
                self.picture(scene.hero, self.snapped(*rect), CARD_RADIUS);
            }
            Item::Card(rect) if rect.crosses(first, last) => {
                let rect = self.snapped(*rect);
                self.fill(rect, CARD_RADIUS, theme.card);
                self.edge(rect, CARD_RADIUS, self.hair(), theme.card_edge);
            }
            Item::Line(rect) => {
                let mut rect = self.snapped(*rect);
                rect.h = self.hair();
                self.fill(rect, 0., theme.card_edge);
            }
            _ => {}
        }
    }

    fn control(&self, control: &Control, scene: &Scene, bitmap: Option<&ID2D1Bitmap>) {
        let theme = self.theme;
        let rect = self.snapped(control.rect);
        let open = scene.menu.is_some_and(|menu| menu.owner == control.id);
        let over = control.enabled && scene.hover == Some(control.id);
        let down = control.enabled && scene.pressed == Some(control.id) && over || open;
        let pick = |plain, hover, pressed| match (down, over) {
            (true, _) => pressed,
            (_, true) => hover,
            _ => plain,
        };
        let clear = Color::default();
        let mut round = RADIUS;
        match control.kind {
            Kind::Switch(on) => {
                round = rect.h / 2.;
                self.switch(control, rect, on, over, down);
            }
            Kind::Clip(current) => {
                round = CARD_RADIUS;
                let plain = if current { theme.quiet_hover } else { clear };
                self.fill(
                    rect,
                    round,
                    pick(plain, theme.quiet_hover, theme.quiet_pressed),
                );
                let inside = control.rect.inset(CLIP_PADDING);
                let high = (inside.w * 9. / 16.).floor();
                let picture = self.snapped(Rect::new(inside.x, inside.y, inside.w, high));
                self.picture(bitmap, picture, RADIUS);
                if current {
                    self.edge(picture.inset(-4.), RADIUS + 4., 2., theme.accent);
                }
                let top = picture.bottom() + 4.;
                let name = Rect::new(inside.x + 2., top, inside.w - 4., rect.bottom() - top - 2.);
                let color = if current { theme.text } else { theme.muted };
                self.text(&control.text, name, Font::Small, color, false);
            }
            kind => {
                let mut color = theme.text;
                if !control.enabled {
                    color = theme.disabled;
                }
                match kind {
                    Kind::Primary => {
                        color = theme.on_accent;
                        let fill = pick(theme.accent, theme.accent_hover, theme.accent_pressed);
                        let fill = if control.enabled {
                            fill
                        } else {
                            theme.disabled
                        };
                        self.fill(rect, round, fill);
                    }
                    Kind::Quiet => {
                        let fill = pick(clear, theme.quiet_hover, theme.quiet_pressed);
                        self.fill(rect, round, fill);
                    }
                    _ => {
                        let fill = pick(theme.control, theme.control_hover, theme.control_pressed);
                        self.fill(rect, round, fill);
                        self.edge(rect, round, self.hair(), theme.control_edge);
                    }
                }
                self.label(control, color);
            }
        }
        if theme.contrast && over && !matches!(control.kind, Kind::Switch(_)) {
            self.edge(rect, round, 2., theme.accent);
        }
        if scene.focus == Some(control.id) {
            let ring = self.snapped(control.rect.inset(-3.));
            self.edge(ring, round + 3., 2., theme.text);
        }
    }

    /// The icon, text and mark of a button.
    fn label(&self, control: &Control, color: Color) {
        let mut rect = control.rect;
        rect.x += BUTTON_PADDING;
        rect.w -= 2. * BUTTON_PADDING;
        if let Some(icon) = control.icon {
            let place = Rect::new(rect.x, rect.y, 16., rect.h);
            self.icon(icon, place, Font::Icon, color);
            rect.x += ICON;
            rect.w -= ICON;
        }
        let mark = match control.kind {
            Kind::Menu => Some(icon::DOWN),
            Kind::Chip => Some(icon::CLOSE),
            _ => None,
        };
        if let Some(mark) = mark {
            let place = Rect::new(rect.right() - 10., rect.y + 1., 10., rect.h);
            self.icon(mark, place, Font::IconSmall, color);
            rect.w -= MARK;
        }
        // The measured width can be a hair too small for the drawn text.
        rect.w += 1.;
        rect.h -= 1.;
        self.text(&control.text, rect, Font::Body, color, false);
    }

    fn switch(&self, control: &Control, rect: Rect, on: bool, over: bool, down: bool) {
        let theme = self.theme;
        let round = rect.h / 2.;
        let knob = if over { 14. } else { 12. };
        let middle = if on {
            rect.right() - round
        } else {
            rect.x + round
        };
        // It grows to the side while the mouse button is down.
        let wide = if down { 17. } else { knob };
        let left = match (down, on) {
            (true, true) => rect.right() - 3. - wide,
            (true, false) => rect.x + 3.,
            _ => middle - knob / 2.,
        };
        let place = Rect::new(left, rect.y + round - knob / 2., wide, knob);
        if on {
            let fill = match (control.enabled, down, over) {
                (false, _, _) => theme.disabled,
                (_, true, _) => theme.accent_pressed,
                (_, _, true) => theme.accent_hover,
                _ => theme.accent,
            };
            self.fill(rect, round, fill);
            self.fill(place, knob / 2., theme.on_accent);
        } else {
            let color = if control.enabled {
                theme.switch
            } else {
                theme.disabled
            };
            if over {
                self.fill(rect, round, theme.quiet_hover);
            }
            self.edge(rect, round, self.hair(), color);
            self.fill(place, knob / 2., color);
        }
    }

    fn scrollbar(&self, scene: &Scene, view: Rect) {
        let Some((top, height)) = scene.scroll.thumb(view.h - 8.) else {
            return;
        };
        let width = if scene.scrollbar { THUMB.1 } else { THUMB.0 };
        let left = view.right() - SCROLLBAR / 2. - width / 2.;
        let thumb = Rect::new(left, view.y + 4. + top, width, height);
        self.fill(thumb, width / 2., self.theme.scrollbar);
    }

    /// A soft shadow from a few flat frames.
    fn shadow(&self, rect: Rect, radius: f32) {
        for step in 1..=6 {
            let out = step as f32;
            let shade = Color {
                a: 0.03,
                ..Color::default()
            };
            self.fill(rect.inset(-out).moved(0., 2.), radius + out, shade);
        }
    }

    fn menu(&self, menu: &Menu) {
        let theme = self.theme;
        let rect = self.snapped(menu.rect);
        self.shadow(rect, CARD_RADIUS);
        self.fill(rect, CARD_RADIUS, theme.menu);
        self.edge(rect, CARD_RADIUS, self.hair(), theme.menu_edge);
        for (index, entry) in menu.entries.iter().enumerate() {
            let place = menu.entry(index);
            let mut color = theme.text;
            if menu.at == Some(index) {
                let shape = self.snapped(place.inset(1.));
                let fill = if theme.contrast {
                    color = theme.on_accent;
                    theme.accent
                } else {
                    theme.quiet_hover
                };
                self.fill(shape, RADIUS, fill);
            }
            let mut text = place;
            text.x += BUTTON_PADDING;
            text.w -= 2. * BUTTON_PADDING - 1.;
            if let Some(checked) = entry.checked {
                if checked {
                    let mark = Rect::new(text.x, text.y, 16., text.h);
                    let color = if theme.contrast { color } else { theme.accent };
                    self.icon(icon::CHECK, mark, Font::Icon, color);
                }
                text.x += ICON;
                text.w -= ICON;
            }
            self.text(&entry.text, text, Font::Body, color, false);
        }
    }

    fn tip(&self, (text, x, y, width): (&str, f32, f32, f32), scene: &Scene) {
        let theme = self.theme;
        let bottom = scene.top + scene.scroll.view;
        let width = width.min(scene.width - 16.);
        let left = x.min(scene.width - width - 8.).max(8.);
        let top = if y + 52. > bottom { y - 36. } else { y + 20. };
        let rect = self.snapped(Rect::new(left, top, width, 30.));
        self.shadow(rect, RADIUS);
        self.fill(rect, RADIUS, theme.menu);
        self.edge(rect, RADIUS, self.hair(), theme.menu_edge);
        let mut inside = rect;
        inside.x += 8.;
        inside.w -= 15.;
        self.text(text, inside, Font::Small, theme.text, false);
    }
}
