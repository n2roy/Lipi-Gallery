use egui::{
    Align2, Color32, CornerRadius, FontId, Margin, Pos2, Rect, Sense, Shadow, Stroke, Vec2,
};

// Material You / Android 15–16 Google Photos dark tonal palette
pub const BG_BASE: Color32 = Color32::from_rgb(19, 19, 20); // #131314 M3 Surface
pub const BG_VIEWER: Color32 = Color32::from_rgb(8, 9, 11); // Deep obsidian lightbox
pub const BG_SURFACE: Color32 = Color32::from_rgb(27, 27, 29); // #1B1B1D Surface Container Low (rail, drawer)
pub const BG_ELEVATED: Color32 = Color32::from_rgb(33, 34, 38); // #212226 Surface Container (cards, modals)
pub const BG_CHIP: Color32 = Color32::from_rgb(42, 44, 50); // #2A2C32 Surface Container High (search pill, chips)
pub const BG_CHIP_HOVER: Color32 = Color32::from_rgb(54, 57, 66); // #363942 Surface Container Highest
pub const BG_TILE_PLACEHOLDER: Color32 = Color32::from_rgb(30, 31, 36);

pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(48, 50, 58);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(72, 75, 86);

pub const ACCENT: Color32 = Color32::from_rgb(168, 199, 250); // #A8C7FA Pixel Blue (Primary)
pub const ACCENT_CONTAINER: Color32 = Color32::from_rgb(0, 74, 119); // #004A77 M3 Primary Container (active pill)
pub const ACCENT_ON_CONTAINER: Color32 = Color32::from_rgb(194, 231, 255); // #C2E7FF text/icon on active pill
pub const ACCENT_CONTAINER_HOVER: Color32 = Color32::from_rgb(14, 92, 140);

pub const FAVORITE_RED: Color32 = Color32::from_rgb(255, 117, 143); // Warm soft coral-red heart
pub const SUCCESS_GREEN: Color32 = Color32::from_rgb(129, 201, 149);
pub const WARNING_AMBER: Color32 = Color32::from_rgb(253, 214, 99);
pub const DANGER_BG: Color32 = Color32::from_rgb(60, 30, 34); // Soft dark crimson pill
pub const DANGER_BG_HOVER: Color32 = Color32::from_rgb(82, 38, 44);
pub const DANGER_RED: Color32 = Color32::from_rgb(248, 180, 176); // Crisp readable coral on dark
pub const ON_PRIMARY: Color32 = Color32::from_rgb(6, 46, 111); // High-contrast dark ink on Pixel blue pill

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(227, 227, 227); // #E3E3E3 On-Surface
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(196, 199, 197); // #C4C7C5 On-Surface Variant
pub const TEXT_MUTED: Color32 = Color32::from_rgb(142, 145, 143); // #8E918F Outline / Muted

pub const OVERLAY_DARK: Color32 = Color32::from_rgba_premultiplied(21, 22, 26, 225);
pub const OVERLAY_PILL: Color32 = Color32::from_rgba_premultiplied(11, 12, 15, 195);

pub fn floating_shadow() -> Shadow {
    Shadow {
        offset: [0, 6],
        blur: 18,
        spread: 0,
        color: Color32::from_rgba_unmultiplied(0, 0, 0, 115),
    }
}

pub fn apply_theme(ctx: &egui::Context) {
    let mut visuals = Visuals::dark();
    visuals.dark_mode = true;
    visuals.panel_fill = BG_BASE;
    visuals.window_fill = BG_ELEVATED;
    visuals.extreme_bg_color = BG_CHIP;
    visuals.faint_bg_color = BG_SURFACE;
    visuals.window_stroke = Stroke::new(1.0, BORDER_SUBTLE);
    visuals.window_corner_radius = CornerRadius::same(22);
    visuals.window_shadow = floating_shadow();
    visuals.menu_corner_radius = CornerRadius::same(14);
    visuals.popup_shadow = floating_shadow();
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.hyperlink_color = ACCENT;

    visuals.selection.bg_fill = ACCENT_CONTAINER;
    visuals.selection.stroke = Stroke::new(1.5, ACCENT);
    visuals.slider_trailing_fill = true;

    let w = &mut visuals.widgets;
    w.noninteractive.bg_fill = BG_SURFACE;
    w.noninteractive.weak_bg_fill = BG_SURFACE;
    w.noninteractive.bg_stroke = Stroke::new(1.0, BORDER_SUBTLE);
    w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    w.noninteractive.corner_radius = CornerRadius::same(12);

    w.inactive.bg_fill = BG_CHIP;
    w.inactive.weak_bg_fill = BG_CHIP;
    w.inactive.bg_stroke = Stroke::new(1.0, BORDER_SUBTLE);
    w.inactive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    w.inactive.corner_radius = CornerRadius::same(18);

    w.hovered.bg_fill = BG_CHIP_HOVER;
    w.hovered.weak_bg_fill = BG_CHIP_HOVER;
    w.hovered.bg_stroke = Stroke::new(1.0, BORDER_STRONG);
    w.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    w.hovered.corner_radius = CornerRadius::same(18);

    w.active.bg_fill = ACCENT_CONTAINER;
    w.active.weak_bg_fill = ACCENT_CONTAINER;
    w.active.bg_stroke = Stroke::new(1.0, ACCENT);
    w.active.fg_stroke = Stroke::new(1.0, ACCENT_ON_CONTAINER);
    w.active.corner_radius = CornerRadius::same(18);

    w.open.bg_fill = BG_CHIP_HOVER;
    w.open.weak_bg_fill = BG_CHIP_HOVER;
    w.open.bg_stroke = Stroke::new(1.0, BORDER_STRONG);
    w.open.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    w.open.corner_radius = CornerRadius::same(18);

    let mut style = (*ctx.style_of(egui::Theme::Dark)).clone();
    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    style.spacing.window_margin = Margin::same(20);
    style.spacing.slider_rail_height = 5.0;
    style.spacing.scroll.bar_width = 7.0;
    style.spacing.scroll.bar_inner_margin = 3.0;
    style.spacing.scroll.bar_outer_margin = 2.0;
    style.spacing.scroll.handle_min_length = 42.0;
    style.spacing.scroll.floating = true;

    style.text_styles.insert(TextStyle::Heading, FontId::proportional(20.0));
    style.text_styles.insert(TextStyle::Body, FontId::proportional(13.5));
    style.text_styles.insert(TextStyle::Button, FontId::proportional(13.0));
    style.text_styles.insert(TextStyle::Small, FontId::proportional(11.5));
    style.text_styles.insert(TextStyle::Monospace, FontId::monospace(12.0));

    // CRITICAL: force Dark theme (including OS window titlebar!) AND install our style into
    // BOTH Dark and Light slots so Windows Light Mode can never switch widgets to white/black!
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.set_style_of(egui::Theme::Dark, style.clone());
    ctx.set_style_of(egui::Theme::Light, style);
}

/// Apply genuine Windows 11/10 DWM dark titlebar colors directly on the native HWND.
/// Fixes winit 0.30's WCA_USEDARKMODECOLORS issue on Windows 11 Light Mode where the caption
/// bar background stayed white while "Lipi Gallery" and min/max/close glyphs turned white.
#[cfg(windows)]
pub fn apply_native_dark_titlebar_from_handle(handle: &impl raw_window_handle::HasWindowHandle) {
    if let Ok(wh) = handle.window_handle()
        && let raw_window_handle::RawWindowHandle::Win32(h) = wh.as_raw()
    {
        apply_native_dark_titlebar(h.hwnd.get());
    }
}

#[cfg(not(windows))]
pub fn apply_native_dark_titlebar_from_handle(_handle: &impl raw_window_handle::HasWindowHandle) {}

#[cfg(windows)]
pub fn apply_native_dark_titlebar(hwnd: isize) {
    if hwnd == 0 {
        return;
    }
    const DWMWA_USE_IMMERSIVE_DARK_MODE_BEFORE_20H1: u32 = 19;
    const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
    const DWMWA_BORDER_COLOR: u32 = 34;
    const DWMWA_CAPTION_COLOR: u32 = 35;
    const DWMWA_TEXT_COLOR: u32 = 36;
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOZORDER: u32 = 0x0004;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SWP_FRAMECHANGED: u32 = 0x0020;

    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: isize,
            dw_attribute: u32,
            pv_attribute: *const std::ffi::c_void,
            cb_attribute: u32,
        ) -> i32;
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SetWindowPos(
            hwnd: isize,
            hwnd_insert_after: isize,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            u_flags: u32,
        ) -> i32;
    }

    let colorref = |c: Color32| -> u32 {
        (c.r() as u32) | ((c.g() as u32) << 8) | ((c.b() as u32) << 16)
    };
    let dark_mode: i32 = 1;
    let caption_bg: u32 = colorref(BG_BASE);
    let caption_text: u32 = colorref(TEXT_PRIMARY);
    let border_col: u32 = colorref(BORDER_SUBTLE);

    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark_mode as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE_BEFORE_20H1,
            (&dark_mode as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            (&caption_bg as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TEXT_COLOR,
            (&caption_text as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            (&border_col as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        let _ = SetWindowPos(
            hwnd,
            0,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

/// High-contrast Material 3 tonal pill chip (replaces dim default `selectable_label` in editors/bars).
pub fn chip_button(ui: &mut egui::Ui, active: bool, label: &str) -> egui::Response {
    let (bg, fg, stroke) = if active {
        (ACCENT_CONTAINER, ACCENT_ON_CONTAINER, Stroke::new(1.0, ACCENT))
    } else {
        (BG_CHIP, TEXT_PRIMARY, Stroke::new(1.0, BORDER_SUBTLE))
    };
    let btn = egui::Button::new(egui::RichText::new(label).size(12.0).color(fg))
        .fill(bg)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(14))
        .min_size(Vec2::new(0.0, 26.0))
        .wrap_mode(egui::TextWrapMode::Extend);
    ui.add(btn)
}

/// Subtle high-contrast dark pill button for neutral actions.
pub fn tonal_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let btn = egui::Button::new(egui::RichText::new(label).size(12.5).color(TEXT_PRIMARY))
        .fill(BG_CHIP)
        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(16))
        .min_size(Vec2::new(0.0, 28.0));
    ui.add(btn)
}

/// Primary Pixel-blue pill button with crisp dark-blue AAA contrast text.
pub fn primary_button(ui: &mut egui::Ui, label: &str, min_w: f32) -> egui::Response {
    let btn = egui::Button::new(egui::RichText::new(label).size(13.0).strong().color(ON_PRIMARY))
        .fill(ACCENT)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(18))
        .min_size(Vec2::new(min_w, 32.0));
    ui.add(btn)
}

/// Dark crimson danger pill button (crisp coral text on deep red surface).
pub fn danger_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let btn = egui::Button::new(egui::RichText::new(label).size(12.5).color(DANGER_RED))
        .fill(DANGER_BG)
        .stroke(Stroke::new(1.0, DANGER_BG_HOVER))
        .corner_radius(CornerRadius::same(16))
        .min_size(Vec2::new(0.0, 28.0));
    ui.add(btn)
}

use egui::{TextStyle, Visuals};

// === Crisp Vector Icons (DPI-independent, zero missing-glyph boxes!) ===

#[derive(Debug, Clone, Copy)]
pub enum Icon {
    Menu,
    Search,
    AllMedia,
    Photos,
    Videos,
    Heart,
    HeartFilled,
    Heic,
    Drive,
    Folder,
    FolderPlus,
    Refresh,
    Settings,
    Sliders,
    FlipH,
    FlipV,
    Edit,
    RotateCw,
    Crop,
    Sparkle,
    Pen,
    Filter,
}

/// Draw the colorful 4-petal Google Photos–inspired Lipi Gallery pinwheel mark.
pub fn draw_logo_mark(painter: &egui::Painter, center: Pos2, radius: f32) {
    let petals = [
        (0.0f32, -0.42f32, Color32::from_rgb(234, 67, 53), 1),  // Red (top)
        (0.42f32, 0.0f32, Color32::from_rgb(66, 133, 244), 0),  // Blue (right)
        (0.0f32, 0.42f32, Color32::from_rgb(52, 168, 83), 3),   // Green (bottom)
        (-0.42f32, 0.0f32, Color32::from_rgb(251, 188, 4), 2),  // Yellow (left)
    ];
    let r = radius * 0.48;
    for (ox, oy, col, dir) in petals {
        let c = Pos2::new(center.x + ox * radius, center.y + oy * radius);
        let mut pts = Vec::with_capacity(11);
        let start = match dir {
            0 => -std::f32::consts::FRAC_PI_2,
            1 => std::f32::consts::PI,
            2 => std::f32::consts::FRAC_PI_2,
            _ => 0.0,
        };
        let end = start + std::f32::consts::PI;
        for i in 0..=10 {
            let a = start + (end - start) * (i as f32 / 10.0);
            pts.push(Pos2::new(c.x + a.cos() * r, c.y + a.sin() * r));
        }
        painter.add(egui::Shape::convex_polygon(pts, col, Stroke::NONE));
    }
}

pub fn draw_icon(painter: &egui::Painter, icon: Icon, center: Pos2, size: f32, color: Color32) {
    let r = size * 0.5;
    let stroke = Stroke::new((size * 0.105).clamp(1.2, 2.0), color);

    match icon {
        Icon::Menu => {
            for dy in [-r * 0.58, 0.0, r * 0.58] {
                painter.line_segment(
                    [
                        Pos2::new(center.x - r * 0.78, center.y + dy),
                        Pos2::new(center.x + r * 0.78, center.y + dy),
                    ],
                    stroke,
                );
            }
        }
        Icon::Search => {
            let cc = Pos2::new(center.x - r * 0.16, center.y - r * 0.16);
            painter.circle_stroke(cc, r * 0.56, stroke);
            painter.line_segment(
                [
                    Pos2::new(cc.x + r * 0.40, cc.y + r * 0.40),
                    Pos2::new(center.x + r * 0.78, center.y + r * 0.78),
                ],
                stroke,
            );
        }
        Icon::AllMedia => {
            let gap = r * 0.14;
            let cell = r * 0.70;
            for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let cx = center.x + sx * (cell * 0.5 + gap * 0.5);
                let cy = center.y + sy * (cell * 0.5 + gap * 0.5);
                painter.rect_stroke(
                    Rect::from_center_size(Pos2::new(cx, cy), Vec2::splat(cell)),
                    CornerRadius::same(2),
                    stroke,
                    egui::StrokeKind::Inside,
                );
            }
        }
        Icon::Photos => {
            let box_r = Rect::from_center_size(center, Vec2::new(size * 0.88, size * 0.78));
            painter.rect_stroke(
                box_r,
                CornerRadius::same(3),
                stroke,
                egui::StrokeKind::Inside,
            );
            painter.circle_filled(
                Pos2::new(box_r.left() + box_r.width() * 0.30, box_r.top() + box_r.height() * 0.32),
                size * 0.085,
                color,
            );
            let p1 = Pos2::new(box_r.left() + box_r.width() * 0.14, box_r.bottom() - box_r.height() * 0.18);
            let p2 = Pos2::new(box_r.left() + box_r.width() * 0.42, box_r.bottom() - box_r.height() * 0.48);
            let p3 = Pos2::new(box_r.left() + box_r.width() * 0.62, box_r.bottom() - box_r.height() * 0.30);
            let p4 = Pos2::new(box_r.left() + box_r.width() * 0.76, box_r.bottom() - box_r.height() * 0.44);
            let p5 = Pos2::new(box_r.right() - box_r.width() * 0.12, box_r.bottom() - box_r.height() * 0.18);
            painter.add(egui::Shape::line(vec![p1, p2, p3, p4, p5], stroke));
        }
        Icon::Videos => {
            painter.circle_stroke(center, r * 0.86, stroke);
            let tri = vec![
                Pos2::new(center.x - r * 0.24, center.y - r * 0.38),
                Pos2::new(center.x - r * 0.24, center.y + r * 0.38),
                Pos2::new(center.x + r * 0.42, center.y),
            ];
            painter.add(egui::Shape::convex_polygon(tri, color, Stroke::NONE));
        }
        Icon::Heart | Icon::HeartFilled => {
            let filled = matches!(icon, Icon::HeartFilled);
            let s = size * 0.42;
            let mut pts = Vec::with_capacity(22);
            for i in 0..22 {
                let t = i as f32 / 22.0 * std::f32::consts::TAU;
                let x = 16.0 * t.sin().powi(3);
                let y = -(13.0 * t.cos() - 5.0 * (2.0 * t).cos() - 2.0 * (3.0 * t).cos() - (4.0 * t).cos());
                pts.push(Pos2::new(center.x + x * s / 16.5, center.y + y * s / 15.5 - r * 0.05));
            }
            if filled {
                painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
            } else {
                pts.push(pts[0]);
                painter.add(egui::Shape::line(pts, stroke));
            }
        }
        Icon::Heic => {
            let pts = vec![
                Pos2::new(center.x, center.y - r * 0.82),
                Pos2::new(center.x + r * 0.72, center.y),
                Pos2::new(center.x, center.y + r * 0.82),
                Pos2::new(center.x - r * 0.72, center.y),
            ];
            painter.add(egui::Shape::closed_line(pts, stroke));
            painter.circle_filled(center, size * 0.12, color);
        }
        Icon::Drive => {
            let rect = Rect::from_center_size(center, Vec2::new(size * 0.88, size * 0.62));
            painter.rect_stroke(
                rect,
                CornerRadius::same(3),
                stroke,
                egui::StrokeKind::Inside,
            );
            painter.line_segment(
                [
                    Pos2::new(rect.left() + 2.0, rect.center().y + r * 0.12),
                    Pos2::new(rect.right() - 2.0, rect.center().y + r * 0.12),
                ],
                stroke,
            );
            painter.circle_filled(
                Pos2::new(rect.right() - r * 0.34, rect.bottom() - r * 0.24),
                size * 0.075,
                color,
            );
        }
        Icon::Folder => {
            let w = size * 0.88;
            let h = size * 0.68;
            let left = center.x - w * 0.5;
            let top = center.y - h * 0.5;
            let pts = vec![
                Pos2::new(left, top + h * 0.16),
                Pos2::new(left + w * 0.38, top + h * 0.16),
                Pos2::new(left + w * 0.48, top + h * 0.30),
                Pos2::new(left + w, top + h * 0.30),
                Pos2::new(left + w, top + h),
                Pos2::new(left, top + h),
            ];
            painter.add(egui::Shape::closed_line(pts, stroke));
        }
        Icon::FolderPlus => {
            draw_icon(painter, Icon::Folder, center, size, color);
            let p = Pos2::new(center.x, center.y + r * 0.22);
            painter.line_segment(
                [Pos2::new(p.x - r * 0.28, p.y), Pos2::new(p.x + r * 0.28, p.y)],
                stroke,
            );
            painter.line_segment(
                [Pos2::new(p.x, p.y - r * 0.28), Pos2::new(p.x, p.y + r * 0.28)],
                stroke,
            );
        }
        Icon::Refresh => {
            let rad = r * 0.72;
            let mut pts = Vec::with_capacity(16);
            let start = -0.35f32;
            let end = std::f32::consts::TAU - 1.1;
            for i in 0..=15 {
                let a = start + (end - start) * (i as f32 / 15.0);
                pts.push(Pos2::new(center.x + a.cos() * rad, center.y + a.sin() * rad));
            }
            painter.add(egui::Shape::line(pts.clone(), stroke));
            if let Some(&tip) = pts.last() {
                painter.line_segment(
                    [tip, Pos2::new(tip.x - r * 0.34, tip.y - r * 0.16)],
                    stroke,
                );
                painter.line_segment(
                    [tip, Pos2::new(tip.x + r * 0.04, tip.y - r * 0.38)],
                    stroke,
                );
            }
        }
        Icon::Settings => {
            painter.circle_stroke(center, r * 0.36, stroke);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::FRAC_PI_4;
                let p1 = Pos2::new(center.x + a.cos() * r * 0.56, center.y + a.sin() * r * 0.56);
                let p2 = Pos2::new(center.x + a.cos() * r * 0.84, center.y + a.sin() * r * 0.84);
                painter.line_segment([p1, p2], Stroke::new((size * 0.14).clamp(1.6, 2.4), color));
            }
        }
        Icon::Sliders => {
            for (dy, knob_x) in [(-r * 0.42, 0.25f32), (r * 0.42, -0.25f32)] {
                painter.line_segment(
                    [
                        Pos2::new(center.x - r * 0.78, center.y + dy),
                        Pos2::new(center.x + r * 0.78, center.y + dy),
                    ],
                    stroke,
                );
                painter.circle_filled(
                    Pos2::new(center.x + knob_x * r, center.y + dy),
                    size * 0.14,
                    color,
                );
            }
        }
        Icon::FlipH => {
            // Vertical center mirror line + mirrored triangles
            painter.line_segment(
                [Pos2::new(center.x, center.y - r * 0.85), Pos2::new(center.x, center.y + r * 0.85)],
                Stroke::new(1.3, color),
            );
            let left = vec![
                Pos2::new(center.x - r * 0.20, center.y - r * 0.56),
                Pos2::new(center.x - r * 0.20, center.y + r * 0.56),
                Pos2::new(center.x - r * 0.84, center.y + r * 0.56),
            ];
            let right = vec![
                Pos2::new(center.x + r * 0.20, center.y - r * 0.56),
                Pos2::new(center.x + r * 0.20, center.y + r * 0.56),
                Pos2::new(center.x + r * 0.84, center.y + r * 0.56),
            ];
            painter.add(egui::Shape::convex_polygon(left, color, Stroke::NONE));
            painter.add(egui::Shape::closed_line(right, stroke));
        }
        Icon::FlipV => {
            // Horizontal center mirror line + mirrored triangles
            painter.line_segment(
                [Pos2::new(center.x - r * 0.85, center.y), Pos2::new(center.x + r * 0.85, center.y)],
                Stroke::new(1.3, color),
            );
            let top = vec![
                Pos2::new(center.x - r * 0.56, center.y - r * 0.20),
                Pos2::new(center.x + r * 0.56, center.y - r * 0.20),
                Pos2::new(center.x + r * 0.56, center.y - r * 0.84),
            ];
            let bot = vec![
                Pos2::new(center.x - r * 0.56, center.y + r * 0.20),
                Pos2::new(center.x + r * 0.56, center.y + r * 0.20),
                Pos2::new(center.x + r * 0.56, center.y + r * 0.84),
            ];
            painter.add(egui::Shape::convex_polygon(top, color, Stroke::NONE));
            painter.add(egui::Shape::closed_line(bot, stroke));
        }
        Icon::Edit => {
            // Crisp diagonal pencil
            let p1 = Pos2::new(center.x - r * 0.65, center.y + r * 0.65);
            let p2 = Pos2::new(center.x + r * 0.42, center.y - r * 0.42);
            let p3 = Pos2::new(center.x + r * 0.68, center.y - r * 0.68);
            painter.line_segment([p1, p2], Stroke::new((size * 0.20).clamp(2.2, 3.8), color));
            painter.line_segment([p2, p3], Stroke::new((size * 0.20).clamp(2.2, 3.8), color));
            let tip = vec![
                Pos2::new(center.x - r * 0.82, center.y + r * 0.82),
                Pos2::new(center.x - r * 0.72, center.y + r * 0.42),
                Pos2::new(center.x - r * 0.42, center.y + r * 0.72),
            ];
            painter.add(egui::Shape::convex_polygon(tip, color, Stroke::NONE));
        }
        Icon::RotateCw => {
            let rad = r * 0.72;
            let mut pts = Vec::with_capacity(16);
            let start = -std::f32::consts::FRAC_PI_2;
            let end = std::f32::consts::PI * 1.15;
            for i in 0..=15 {
                let a = start + (end - start) * (i as f32 / 15.0);
                pts.push(Pos2::new(center.x + a.cos() * rad, center.y + a.sin() * rad));
            }
            painter.add(egui::Shape::line(pts, stroke));
            let tip = Pos2::new(center.x + rad * 0.1, center.y - rad);
            painter.line_segment([tip, Pos2::new(tip.x - r * 0.34, tip.y - r * 0.24)], stroke);
            painter.line_segment([tip, Pos2::new(tip.x - r * 0.32, tip.y + r * 0.28)], stroke);
        }
        Icon::Crop => {
            painter.line_segment([Pos2::new(center.x - r * 0.48, center.y - r * 0.86), Pos2::new(center.x - r * 0.48, center.y + r * 0.48)], stroke);
            painter.line_segment([Pos2::new(center.x - r * 0.48, center.y + r * 0.48), Pos2::new(center.x + r * 0.86, center.y + r * 0.48)], stroke);
            painter.line_segment([Pos2::new(center.x - r * 0.86, center.y - r * 0.48), Pos2::new(center.x + r * 0.48, center.y - r * 0.48)], stroke);
            painter.line_segment([Pos2::new(center.x + r * 0.48, center.y - r * 0.48), Pos2::new(center.x + r * 0.48, center.y + r * 0.86)], stroke);
        }
        Icon::Sparkle => {
            let pts = vec![
                Pos2::new(center.x, center.y - r * 0.88),
                Pos2::new(center.x + r * 0.24, center.y - r * 0.24),
                Pos2::new(center.x + r * 0.88, center.y),
                Pos2::new(center.x + r * 0.24, center.y + r * 0.24),
                Pos2::new(center.x, center.y + r * 0.88),
                Pos2::new(center.x - r * 0.24, center.y + r * 0.24),
                Pos2::new(center.x - r * 0.88, center.y),
                Pos2::new(center.x - r * 0.24, center.y - r * 0.24),
            ];
            painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
        }
        Icon::Pen => {
            let pts = vec![
                Pos2::new(center.x - r * 0.72, center.y + r * 0.55),
                Pos2::new(center.x - r * 0.22, center.y - r * 0.35),
                Pos2::new(center.x + r * 0.16, center.y + r * 0.35),
                Pos2::new(center.x + r * 0.72, center.y - r * 0.45),
            ];
            painter.add(egui::Shape::line(pts, stroke));
        }
        Icon::Filter => {
            painter.circle_stroke(Pos2::new(center.x, center.y - r * 0.26), r * 0.48, stroke);
            painter.circle_stroke(Pos2::new(center.x - r * 0.28, center.y + r * 0.24), r * 0.48, stroke);
            painter.circle_stroke(Pos2::new(center.x + r * 0.28, center.y + r * 0.24), r * 0.48, stroke);
        }
    }
}

/// Material 3 capsule navigation pill button used in the left sidebar.
pub fn nav_pill(
    ui: &mut egui::Ui,
    expanded: bool,
    active: bool,
    icon: Icon,
    label: &str,
    badge: Option<String>,
) -> egui::Response {
    let w = if expanded { ui.available_width().max(120.0) } else { 40.0 };
    let h = 38.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());

    let (bg, fg) = if active {
        (
            if resp.hovered() {
                ACCENT_CONTAINER_HOVER
            } else {
                ACCENT_CONTAINER
            },
            ACCENT_ON_CONTAINER,
        )
    } else if resp.hovered() {
        (BG_CHIP, TEXT_PRIMARY)
    } else {
        (Color32::TRANSPARENT, TEXT_SECONDARY)
    };

    if bg != Color32::TRANSPARENT {
        ui.painter().rect_filled(rect, CornerRadius::same(19), bg);
    }

    if expanded {
        draw_icon(
            ui.painter(),
            icon,
            Pos2::new(rect.left() + 20.0, rect.center().y),
            16.5,
            fg,
        );
        ui.painter().text(
            Pos2::new(rect.left() + 40.0, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(13.5),
            fg,
        );
        if let Some(btxt) = badge {
            let bw = (btxt.len() as f32 * 6.5 + 14.0).max(26.0);
            let br = Rect::from_center_size(
                Pos2::new(rect.right() - bw * 0.5 - 8.0, rect.center().y),
                Vec2::new(bw, 20.0),
            );
            let bbg = if active {
                Color32::from_rgba_unmultiplied(194, 231, 255, 38)
            } else {
                BG_CHIP
            };
            ui.painter().rect_filled(br, CornerRadius::same(10), bbg);
            ui.painter().text(
                br.center(),
                Align2::CENTER_CENTER,
                btxt,
                FontId::proportional(10.5),
                if active { ACCENT_ON_CONTAINER } else { TEXT_MUTED },
            );
        }
    } else {
        draw_icon(ui.painter(), icon, rect.center(), 17.5, fg);
    }

    resp.on_hover_text(label)
}

/// Circular icon button used in top bar and floating viewer controls.
pub fn icon_circle_button(
    ui: &mut egui::Ui,
    icon: Icon,
    tooltip: &str,
    size: f32,
    tint: Color32,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    if resp.hovered() {
        ui.painter().circle_filled(rect.center(), size * 0.5, BG_CHIP_HOVER);
    }
    draw_icon(ui.painter(), icon, rect.center(), size * 0.48, tint);
    resp.on_hover_text(tooltip)
}

const LOGO_PNG_BYTES: &[u8] = include_bytes!("../assets/icon_128.png");

/// Load the optimized embedded Lipi Gallery logo texture once for the top bar.
pub fn load_logo_texture(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let img = image::load_from_memory(LOGO_PNG_BYTES).ok()?.to_rgba8();
    let [w, h] = [img.width() as usize, img.height() as usize];
    let color_img = egui::ColorImage::from_rgba_unmultiplied([w, h], img.as_raw());
    Some(ctx.load_texture("lipi_logo", color_img, egui::TextureOptions::LINEAR))
}

/// Load the optimized embedded app icon (64x64 RGBA) for the window & taskbar.
pub fn build_app_icon() -> egui::IconData {
    if let Ok(img) = image::load_from_memory(LOGO_PNG_BYTES) {
        let resized = img.resize_exact(64, 64, image::imageops::FilterType::Lanczos3);
        let rgba = resized.to_rgba8();
        return egui::IconData {
            rgba: rgba.into_raw(),
            width: 64,
            height: 64,
        };
    }

    // Minimal fallback if embedded PNG ever failed to decode.
    egui::IconData {
        rgba: vec![0u8; 64 * 64 * 4],
        width: 64,
        height: 64,
    }
}
