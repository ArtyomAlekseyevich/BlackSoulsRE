//! Keyboard shortcuts: the single-key tool and layer keys, and the list the
//! Help > Keyboard shortcuts window shows. The handlers live in `main.rs`
//! (editor-wide keys), `cmdui.rs` (the event command list) and `lightui.rs`
//! (via `main.rs`, for the Lights tool's selection).

use crate::theme;
use crate::tools::{LayerSel, Tool};
use eframe::egui::{self, Key};

/// The key that picks each tool.
pub fn tool_key(t: Tool) -> Key {
    match t {
        Tool::Select => Key::V,
        Tool::Pencil => Key::B,
        Tool::Rect => Key::U,
        Tool::Fill => Key::G,
        Tool::Eraser => Key::E,
        Tool::Eyedropper => Key::I,
        Tool::Shadow => Key::H,
        Tool::Region => Key::R,
        Tool::Lights => Key::L,
    }
}

/// The key that picks each layer.
pub fn layer_key(l: LayerSel) -> Key {
    match l {
        LayerSel::L1 => Key::Num1,
        LayerSel::L2 => Key::Num2,
        LayerSel::L3 => Key::Num3,
        LayerSel::Auto => Key::A,
    }
}

/// The text shown for a single key.
pub fn key_text(k: Key) -> &'static str {
    k.symbol_or_name()
}

/// Toolbar icon of a tool.
pub fn tool_icon(t: Tool) -> &'static str {
    match t {
        Tool::Select => "⬉",
        Tool::Pencil => "✏",
        Tool::Rect => "☐",
        Tool::Fill => "💧",
        Tool::Eraser => "🗙",
        Tool::Eyedropper => "💉",
        Tool::Shadow => "🌓",
        Tool::Region => "⚑",
        Tool::Lights => "💡",
    }
}

/// A tool's name on the toolbar, kept short so the tools fit in one row.
pub fn short_label(t: Tool) -> &'static str {
    match t {
        Tool::Rect => "Rect",
        Tool::Eraser => "Erase",
        Tool::Eyedropper => "Pick",
        Tool::Shadow => "Shadow",
        t => t.label(),
    }
}

/// What a tool does with the mouse, for its tooltip and the status bar.
pub fn tool_hint(t: Tool) -> &'static str {
    match t {
        Tool::Select => "Click an event to select it, drag it to move it",
        Tool::Pencil => "Click or drag to paint the brush from the Tileset panel",
        Tool::Rect => "Drag a rectangle to fill it with the brush",
        Tool::Fill => "Click to flood-fill the connected area with the brush",
        Tool::Eraser => "Click or drag to erase tiles on the chosen layer (Auto: the top one)",
        Tool::Eyedropper => "Click a tile to make it the brush",
        Tool::Shadow => "Click a quarter tile to toggle its shadow, drag to paint the same state",
        Tool::Region => "Click or drag to paint the region id",
        Tool::Lights => "Click to add, drag to move, Shift+drag to box-select, Del to delete",
    }
}

/// Shown after every tool's hint.
pub const NAV_HINT: &str = "Pan: right/middle drag or Space+drag · Zoom: wheel";

/// Every shortcut, by section, as (keys, action).
pub fn sections() -> Vec<(&'static str, Vec<(String, String)>)> {
    let s = |a: &str, b: &str| (a.to_string(), b.to_string());
    let mut tools: Vec<(String, String)> =
        Tool::ALL.iter().map(|&t| (key_text(tool_key(t)).to_string(), format!("{} tool", t.label()))).collect();
    tools.extend(LayerSel::ALL.iter().map(|&l| {
        let what = match l {
            LayerSel::Auto => "Paint on layer Auto (A tiles to 1, B-E to 3)".to_string(),
            l => format!("Paint on layer {}", l.label()),
        };
        (key_text(layer_key(l)).to_string(), what)
    }));
    vec![
        (
            "General",
            vec![
                s("Ctrl+S", "Save the current map"),
                s("Ctrl+Shift+S", "Save all maps"),
                s("Ctrl+Z", "Undo"),
                s("Ctrl+Y / Ctrl+Shift+Z", "Redo"),
                s("F5", "Save all and play the game"),
                s("F1", "This list of shortcuts"),
                s("Ctrl+Q", "Quit (asks about unsaved maps)"),
            ],
        ),
        ("Tools and layers", tools),
        (
            "Viewport",
            vec![
                s("F", "Fit the map in the viewport"),
                s("Wheel", "Zoom about the cursor"),
                s("Right/middle drag, Space+drag", "Pan"),
                s("Del", "Delete the selected event"),
                s("Ctrl+D", "Duplicate the selected event"),
            ],
        ),
        (
            "Lights tool",
            vec![
                s("Click", "Add the chosen light or window"),
                s("Ctrl+click / Shift+click", "Add to or take from the selection"),
                s("Shift+drag", "Select in a box"),
                s("Ctrl while placing or dragging", "Snap lights to tile centres (windows: move freely)"),
                s("Ctrl+A", "Select all lights and windows"),
                s("Del", "Delete the selection"),
                s("Ctrl+D", "Duplicate the selection"),
                s("Ctrl+C / Ctrl+V", "Copy / paste the selection"),
                s("Esc", "Clear the selection"),
            ],
        ),
        (
            "Event command list",
            vec![
                s("Up / Down", "Move the cursor"),
                s("Shift+Up / Shift+Down", "Extend the selection"),
                s("Ctrl+Up / Ctrl+Down", "Move the selected commands"),
                s("Enter", "Edit the command"),
                s("Insert / Space", "Insert a command"),
                s("Ctrl+C / Ctrl+X / Ctrl+V", "Copy / cut / paste"),
                s("Ctrl+D", "Duplicate"),
                s("Del", "Delete"),
            ],
        ),
        ("Dialogs", vec![s("Ctrl+Enter", "OK"), s("Esc", "Cancel")]),
    ]
}

/// The Help > Keyboard shortcuts window.
pub fn window(ctx: &egui::Context, open: &mut bool) {
    egui::Window::new("⌨ Keyboard shortcuts")
        .open(open)
        .collapsible(false)
        .resizable(true)
        .default_size([520.0, 560.0])
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.screen_rect().center())
        .show(ctx, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                for (title, rows) in sections() {
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new(title).strong().size(15.0));
                    ui.add_space(2.0);
                    egui::Grid::new(("shortcuts", title)).num_columns(2).min_col_width(230.0).spacing([16.0, 4.0]).striped(true).show(ui, |ui| {
                        for (k, what) in rows {
                            key_cap(ui, &k);
                            ui.label(what);
                            ui.end_row();
                        }
                    });
                    ui.add_space(6.0);
                }
            });
        });
}

/// Keys drawn as a monospace chip.
fn key_cap(ui: &mut egui::Ui, keys: &str) {
    let fill = ui.visuals().widgets.inactive.bg_fill;
    egui::Frame::none().fill(fill).rounding(4.0).inner_margin(egui::Margin::symmetric(6.0, 1.0)).show(ui, |ui| {
        ui.label(egui::RichText::new(keys).monospace().color(ui.visuals().strong_text_color()));
    });
}

/// The Help > About window.
pub fn about(ctx: &egui::Context, open: &mut bool) {
    egui::Window::new("About")
        .open(open)
        .collapsible(false)
        .resizable(false)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.screen_rect().center())
        .show(ctx, |ui| {
            ui.set_width(380.0);
            ui.vertical_centered(|ui| {
                ui.label(egui::RichText::new("🗺").size(40.0).color(theme::accent(ui)));
                ui.label(egui::RichText::new("Black Souls RE editor").size(20.0).strong());
                ui.weak(format!("rgx-editor {}", env!("CARGO_PKG_VERSION")));
                ui.add_space(8.0);
                ui.label("A map, event and lighting editor for RPG Maker VX Ace games running on the rgx engine.");
                ui.add_space(4.0);
                ui.weak("Edits are saved to a mod folder; the game's own files are never changed.");
            });
        });
}
