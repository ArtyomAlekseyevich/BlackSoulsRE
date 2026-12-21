//! The editor's look: a neutral dark (or light) theme with one accent
//! colour, rounded widgets, compact spacing, and matching dock tabs. Also
//! small shared pieces of UI chrome (empty-state hints, toolbar buttons).

use eframe::egui::{self, Color32, FontFamily, FontId, Margin, Rounding, Shadow, Stroke, TextStyle, Vec2};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Theme {
    #[default]
    Dark,
    Light,
}

impl Theme {
    pub const ALL: [Theme; 2] = [Theme::Dark, Theme::Light];

    pub fn label(self) -> &'static str {
        match self {
            Theme::Dark => "Dark",
            Theme::Light => "Light",
        }
    }

    pub fn parse(s: &str) -> Option<Theme> {
        Theme::ALL.into_iter().find(|t| t.label().eq_ignore_ascii_case(s))
    }

    pub fn icon(self) -> &'static str {
        match self {
            Theme::Dark => "🌙",
            Theme::Light => "☀",
        }
    }
}

/// Colours of one theme.
struct Palette {
    /// Panels and tab bodies.
    panel: Color32,
    /// Windows and menus, a step above the panels.
    window: Color32,
    /// Text fields, the tab bar, the viewport surround.
    deep: Color32,
    /// Alternate grid rows.
    faint: Color32,
    button: Color32,
    hovered: Color32,
    pressed: Color32,
    /// Separators and outlines.
    line: Color32,
    text: Color32,
    strong: Color32,
    accent: Color32,
    /// Text on accent fills.
    on_accent: Color32,
    warn: Color32,
    error: Color32,
    shadow: Color32,
}

fn palette(theme: Theme) -> Palette {
    let rgb = Color32::from_rgb;
    match theme {
        Theme::Dark => Palette {
            panel: rgb(32, 34, 38),
            window: rgb(39, 41, 46),
            deep: rgb(22, 23, 26),
            faint: rgb(37, 39, 44),
            button: rgb(48, 51, 57),
            hovered: rgb(60, 64, 72),
            pressed: rgb(72, 77, 86),
            line: rgb(50, 53, 59),
            text: rgb(206, 209, 214),
            strong: rgb(245, 246, 248),
            accent: rgb(64, 128, 238),
            on_accent: Color32::WHITE,
            warn: rgb(240, 180, 80),
            error: rgb(240, 95, 90),
            shadow: Color32::from_black_alpha(110),
        },
        Theme::Light => Palette {
            panel: rgb(243, 244, 246),
            window: rgb(251, 251, 252),
            deep: rgb(255, 255, 255),
            faint: rgb(235, 237, 240),
            button: rgb(226, 229, 234),
            hovered: rgb(214, 218, 225),
            pressed: rgb(200, 205, 213),
            line: rgb(215, 218, 223),
            text: rgb(40, 42, 46),
            strong: rgb(10, 10, 12),
            accent: rgb(40, 105, 225),
            on_accent: Color32::WHITE,
            warn: rgb(170, 100, 0),
            error: rgb(200, 40, 40),
            shadow: Color32::from_black_alpha(40),
        },
    }
}

/// Behind the panels: the menu and status bars, the tab bars and the gaps
/// between panels. Darker than the panels in both themes.
pub fn backdrop(v: &egui::Visuals) -> Color32 {
    if v.dark_mode {
        v.extreme_bg_color
    } else {
        Color32::from_rgb(222, 225, 230)
    }
}

/// The accent colour of the current theme (selection, active tool).
pub fn accent(ui: &egui::Ui) -> Color32 {
    ui.visuals().selection.bg_fill
}

/// Installs `theme` on the context: visuals, text sizes and spacing.
pub fn apply(ctx: &egui::Context, theme: Theme) {
    let p = palette(theme);
    let mut style = (*ctx.style()).clone();
    let mut v = match theme {
        Theme::Dark => egui::Visuals::dark(),
        Theme::Light => egui::Visuals::light(),
    };
    let small = Rounding::same(5.0);
    v.panel_fill = p.panel;
    v.window_fill = p.window;
    v.extreme_bg_color = p.deep;
    v.faint_bg_color = p.faint;
    v.code_bg_color = p.deep;
    v.window_stroke = Stroke::new(1.0f32, p.line);
    v.window_rounding = Rounding::same(8.0);
    v.menu_rounding = Rounding::same(7.0);
    v.window_shadow = Shadow { offset: Vec2::new(0.0, 6.0), blur: 18.0, spread: 0.0, color: p.shadow };
    v.popup_shadow = Shadow { offset: Vec2::new(0.0, 4.0), blur: 12.0, spread: 0.0, color: p.shadow };
    v.selection.bg_fill = p.accent;
    v.selection.stroke = Stroke::new(1.0f32, p.on_accent);
    v.hyperlink_color = p.accent;
    v.warn_fg_color = p.warn;
    v.error_fg_color = p.error;
    v.override_text_color = None;
    v.striped = true;
    v.slider_trailing_fill = true;
    v.collapsing_header_frame = false;
    v.indent_has_left_vline = true;

    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.panel;
    w.noninteractive.weak_bg_fill = p.panel;
    w.noninteractive.bg_stroke = Stroke::new(1.0f32, p.line);
    w.noninteractive.fg_stroke = Stroke::new(1.0f32, p.text);
    w.noninteractive.rounding = small;
    w.inactive.bg_fill = p.button;
    w.inactive.weak_bg_fill = p.button;
    w.inactive.bg_stroke = Stroke::NONE;
    w.inactive.fg_stroke = Stroke::new(1.0f32, p.text);
    w.inactive.rounding = small;
    w.hovered.bg_fill = p.hovered;
    w.hovered.weak_bg_fill = p.hovered;
    w.hovered.bg_stroke = Stroke::new(1.0f32, p.accent.gamma_multiply(0.6));
    w.hovered.fg_stroke = Stroke::new(1.5f32, p.strong);
    w.hovered.rounding = small;
    w.hovered.expansion = 0.0;
    w.active.bg_fill = p.pressed;
    w.active.weak_bg_fill = p.pressed;
    w.active.bg_stroke = Stroke::new(1.0f32, p.accent);
    w.active.fg_stroke = Stroke::new(1.5f32, p.strong);
    w.active.rounding = small;
    w.active.expansion = 0.0;
    w.open.bg_fill = p.hovered;
    w.open.weak_bg_fill = p.hovered;
    w.open.bg_stroke = Stroke::new(1.0f32, p.line);
    w.open.fg_stroke = Stroke::new(1.0f32, p.strong);
    w.open.rounding = small;
    style.visuals = v;

    style.text_styles = [
        (TextStyle::Small, FontId::new(11.0, FontFamily::Proportional)),
        (TextStyle::Body, FontId::new(14.0, FontFamily::Proportional)),
        (TextStyle::Button, FontId::new(14.0, FontFamily::Proportional)),
        (TextStyle::Heading, FontId::new(16.0, FontFamily::Proportional)),
        (TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace)),
    ]
    .into();

    let s = &mut style.spacing;
    s.item_spacing = Vec2::new(6.0, 4.0);
    s.button_padding = Vec2::new(6.0, 2.0);
    s.interact_size = Vec2::new(36.0, 22.0);
    s.icon_width = 16.0;
    s.icon_width_inner = 9.0;
    s.icon_spacing = 6.0;
    s.indent = 14.0;
    s.menu_margin = Margin::same(6.0);
    s.window_margin = Margin::same(10.0);
    s.combo_height = 300.0;
    style.interaction.tooltip_delay = 0.35;
    ctx.set_style(style);
}

/// The dock area's style for the current egui style: tabs sit in a darker
/// bar, the open tab joins its panel, and the focused one is drawn in the
/// accent colour.
pub fn dock_style(style: &egui::Style) -> egui_dock::Style {
    let v = &style.visuals;
    let mut d = egui_dock::Style::from_egui(style);
    let bar = backdrop(v);
    let body = v.panel_fill;
    let weak = v.weak_text_color();
    d.tab_bar.bg_fill = bar;
    d.tab_bar.height = 26.0;
    d.tab_bar.hline_color = v.widgets.noninteractive.bg_stroke.color;
    d.tab_bar.rounding = Rounding { nw: 6.0, ne: 6.0, sw: 0.0, se: 0.0 };
    let top = Rounding { nw: 6.0, ne: 6.0, sw: 0.0, se: 0.0 };
    let set = |t: &mut egui_dock::TabInteractionStyle, bg: Color32, text: Color32, outline: Color32| {
        t.bg_fill = bg;
        t.text_color = text;
        t.outline_color = outline;
        t.rounding = top;
    };
    let line = v.widgets.noninteractive.bg_stroke.color;
    set(&mut d.tab.active, body, v.text_color(), line);
    set(&mut d.tab.active_with_kb_focus, body, v.strong_text_color(), line);
    set(&mut d.tab.focused, body, v.strong_text_color(), v.selection.bg_fill);
    set(&mut d.tab.focused_with_kb_focus, body, v.strong_text_color(), v.selection.bg_fill);
    set(&mut d.tab.inactive, bar, weak, bar);
    set(&mut d.tab.inactive_with_kb_focus, bar, v.text_color(), line);
    set(&mut d.tab.hovered, v.widgets.inactive.bg_fill, v.text_color(), bar);
    d.tab.hline_below_active_tab_name = false;
    d.tab.minimum_width = Some(64.0);
    d.tab.tab_body.bg_fill = body;
    d.tab.tab_body.stroke = Stroke::new(1.0f32, line);
    d.tab.tab_body.rounding = Rounding { nw: 0.0, ne: 0.0, sw: 6.0, se: 6.0 };
    d.tab.tab_body.inner_margin = Margin::symmetric(6.0, 4.0);
    d.buttons.close_tab_color = weak;
    d.separator.width = 2.0;
    d.separator.color_idle = bar;
    d.separator.color_hovered = v.selection.bg_fill;
    d.separator.color_dragged = v.selection.bg_fill;
    d.dock_area_padding = Some(Margin::same(2.0));
    d.main_surface_border_stroke = Stroke::NONE;
    d.overlay.selection_color = v.selection.bg_fill.gamma_multiply(0.35);
    d
}

/// A friendly centred message for a panel with nothing to show yet.
pub fn empty_state(ui: &mut egui::Ui, icon: &str, title: &str, hint: &str) {
    let weak = ui.visuals().weak_text_color();
    ui.centered_and_justified(|ui| {
        ui.vertical_centered(|ui| {
            let h = 34.0 + 28.0 + 24.0 + 20.0;
            ui.add_space(((ui.available_height() - h) / 2.0).max(8.0));
            ui.label(egui::RichText::new(icon).size(34.0).color(weak));
            ui.add_space(6.0);
            ui.label(egui::RichText::new(title).size(18.0).strong());
            ui.add_space(2.0);
            ui.label(egui::RichText::new(hint).color(weak));
        });
    });
}

/// A toolbar toggle: icon and label, filled with the accent colour while on.
pub fn tool_toggle(ui: &mut egui::Ui, on: bool, icon: &str, label: &str) -> egui::Response {
    let text = if label.is_empty() { icon.to_string() } else { format!("{icon} {label}") };
    let mut rt = egui::RichText::new(text);
    if on {
        rt = rt.color(ui.visuals().selection.stroke.color);
    }
    let mut b = egui::Button::new(rt).min_size(Vec2::new(26.0, 24.0));
    b = if on { b.fill(ui.visuals().selection.bg_fill) } else { b.fill(Color32::TRANSPARENT) };
    ui.add(b)
}

/// A small caption in front of a toolbar group.
pub fn caption(ui: &mut egui::Ui, text: &str) {
    ui.label(egui::RichText::new(text).small().color(ui.visuals().weak_text_color()));
}
