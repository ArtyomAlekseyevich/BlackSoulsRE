//! The interactive event command list, its Insert picker and the
//! parameter dialogs. Every change is one undo step through
//! [`MapDoc::modify_event`]; the list operations themselves are the pure
//! functions in `cmdedit`.

use crate::cmdedit::{self, Change, ChoiceRow};
use crate::cmdtext::{self, Ctx, Db, Group, Kind};
use crate::commands;
use crate::doc::MapDoc;
use crate::translate::Table;
use eframe::egui::{self, Color32, Id, Key, Modifiers, RichText, Sense, TextStyle, Ui};
use rgx_formats::marshal::Value;

/// File names the dialogs offer, by folder.
#[derive(Default, Debug, Clone)]
pub struct Assets {
    pub bgm: Vec<String>,
    pub bgs: Vec<String>,
    pub me: Vec<String>,
    pub se: Vec<String>,
    pub faces: Vec<String>,
}

impl Assets {
    /// Collects base names (no folder, no extension) from file system paths.
    pub fn from_paths<'a>(paths: impl Iterator<Item = &'a str>) -> Assets {
        let mut a = Assets::default();
        for p in paths {
            let lower = p.to_lowercase();
            let Some((dir, file)) = p.rsplit_once('/') else { continue };
            let name = file.rsplit_once('.').map_or(file, |(n, _)| n).to_string();
            let dir_lower = &lower[..dir.len()];
            let slot = match dir_lower {
                "audio/bgm" => &mut a.bgm,
                "audio/bgs" => &mut a.bgs,
                "audio/me" => &mut a.me,
                "audio/se" => &mut a.se,
                "graphics/faces" => &mut a.faces,
                _ => continue,
            };
            slot.push(name);
        }
        for v in [&mut a.bgm, &mut a.bgs, &mut a.me, &mut a.se, &mut a.faces] {
            v.sort_by_key(|s| s.to_lowercase());
            v.dedup();
        }
        a
    }

    fn for_class(&self, class: &str) -> &[String] {
        match class {
            "RPG::BGM" => &self.bgm,
            "RPG::BGS" => &self.bgs,
            "RPG::ME" => &self.me,
            _ => &self.se,
        }
    }
}

/// What the widgets read from the app.
pub struct Env<'a> {
    pub db: &'a Db,
    /// None when translations are off.
    pub tr: Option<&'a Table>,
    pub assets: &'a Assets,
}

impl Env<'_> {
    fn cx(&self) -> Ctx<'_> {
        Ctx { db: self.db, tr: self.tr }
    }
}

/// The selected lines of one page's list.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sel {
    pub map: u32,
    pub event: u32,
    pub page: usize,
    pub anchor: usize,
    pub cursor: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Target {
    Edit { start: usize },
    Insert { at: usize, indent: i64 },
}

/// A parameter dialog being filled in.
pub struct Dialog {
    map: u32,
    event: u32,
    page: usize,
    target: Target,
    code: i64,
    params: Vec<Value>,
    text: String,
    choices: Vec<ChoiceRow>,
    has_else: bool,
    /// Show the one-row-per-parameter editor instead of the form.
    raw: bool,
    orig: Change,
}

impl Dialog {
    fn change(&self) -> Change {
        let text = match self.code {
            101 | 105 if self.text.is_empty() => Some(Vec::new()),
            101 | 105 | 108 | 355 => Some(self.text.split('\n').map(|l| l.trim_end_matches('\r').to_string()).collect()),
            _ => None,
        };
        Change {
            params: self.params.clone(),
            text,
            choices: (self.code == 102).then(|| self.choices.clone()),
            else_branch: (self.code == 111).then_some(self.has_else),
        }
    }
}

/// Where the Insert picker will put the new command.
#[derive(Debug, Clone, Copy)]
struct Place {
    map: u32,
    event: u32,
    page: usize,
    at: usize,
    indent: i64,
}

#[derive(Default)]
pub struct CmdUi {
    pub sel: Option<Sel>,
    /// Copied lines, indents relative to the first.
    pub clip: Vec<Value>,
    pub dialog: Option<Dialog>,
    picker: Option<Place>,
    picker_tab: usize,
    /// The list that takes keyboard input, set by clicking into it.
    pub owner: Option<Id>,
    pressed: bool,
    claimed: bool,
    reveal: bool,
    /// Page shown in the Event Commands tab.
    pub page: usize,
    tab_event: Option<(u32, u32)>,
    /// Ask the app to show the Event Commands tab.
    pub open_tab: bool,
    /// Messages for the Output Log.
    pub log: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Action {
    Edit,
    Insert,
    Cut,
    Copy,
    Paste,
    Duplicate,
    Delete,
    Up,
    Down,
}

impl CmdUi {
    /// Call before the panels draw.
    pub fn begin_frame(&mut self, ctx: &egui::Context) {
        self.pressed = ctx.input(|i| i.pointer.any_pressed());
        self.claimed = false;
    }

    /// Call after the panels and windows drew: a click anywhere but a
    /// command list takes keyboard input away from the lists.
    pub fn end_frame(&mut self) {
        if self.pressed && !self.claimed {
            self.owner = None;
        }
        self.reveal = false;
    }

    /// Whether a list (rather than the map) should get Delete and Ctrl+D.
    pub fn has_keyboard(&self) -> bool {
        self.owner.is_some() || self.dialog.is_some() || self.picker.is_some()
    }

    /// The map a dialog or the picker is editing.
    pub fn window_map(&self) -> Option<u32> {
        self.dialog.as_ref().map(|d| d.map).or(self.picker.map(|p| p.map))
    }

    /// Shows this page in the Event Commands tab and brings the tab forward.
    pub fn show_page(&mut self, map: u32, event: u32, page: usize) {
        self.tab_event = Some((map, event));
        self.page = page;
        self.open_tab = true;
    }

    fn sel_for(&self, map: u32, event: u32, page: usize) -> Option<Sel> {
        self.sel.filter(|s| s.map == map && s.event == event && s.page == page)
    }

    fn select(&mut self, map: u32, event: u32, page: usize, (a, c): (usize, usize)) {
        self.sel = Some(Sel { map, event, page, anchor: a, cursor: c });
        self.reveal = true;
    }
}

/// The list of a page, if the event and page exist.
pub fn page_list(doc: &MapDoc, event: u32, page: usize) -> Option<&[Value]> {
    let pages = doc.event_value(event)?.ivar("@pages")?.as_array()?;
    pages.get(page)?.ivar("@list")?.as_array()
}

/// Runs one list edit as one undo step. `f` returns None to change nothing.
fn edit_list<R>(doc: &mut MapDoc, event: u32, page: usize, f: impl FnOnce(&mut Vec<Value>) -> Option<R>) -> Option<R> {
    let mut out = None;
    doc.modify_event(event, None, |ev| {
        if let Some(Value::Array(pages)) = ev.ivar_mut("@pages") {
            if let Some(Value::Array(list)) = pages.get_mut(page).and_then(|p| p.ivar_mut("@list")) {
                let mut work = list.clone();
                out = f(&mut work);
                if out.is_some() {
                    *list = work;
                }
            }
        }
    });
    doc.seal();
    out
}

fn color(group: Group, dark: bool) -> Color32 {
    let (d, l) = match group {
        Group::Plain | Group::Message => (Color32::from_gray(225), Color32::from_gray(20)),
        Group::End => (Color32::from_gray(130), Color32::from_gray(120)),
        Group::Flow => (Color32::from_rgb(120, 175, 255), Color32::from_rgb(20, 70, 190)),
        Group::Data => (Color32::from_rgb(255, 140, 130), Color32::from_rgb(180, 30, 30)),
        Group::Movement => (Color32::from_rgb(205, 150, 255), Color32::from_rgb(120, 40, 170)),
        Group::Effect => (Color32::from_rgb(255, 195, 110), Color32::from_rgb(160, 90, 0)),
        Group::Scene => (Color32::from_rgb(110, 215, 215), Color32::from_rgb(0, 120, 120)),
        Group::Comment => (Color32::from_rgb(130, 210, 120), Color32::from_rgb(30, 130, 30)),
        Group::Script => (Color32::from_gray(175), Color32::from_gray(80)),
    };
    if dark {
        d
    } else {
        l
    }
}

fn row_height(ui: &Ui) -> f32 {
    ui.text_style_height(&TextStyle::Body) + 5.0
}

fn draw_row(ui: &mut Ui, row: &cmdtext::Row, selected: bool, h: f32) -> egui::Response {
    let w = ui.available_width().max(120.0);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), Sense::click());
    if ui.is_rect_visible(rect) {
        let vis = ui.visuals();
        let painter = ui.painter();
        if selected {
            painter.rect_filled(rect, 2.0, vis.selection.bg_fill);
        } else if resp.hovered() {
            painter.rect_filled(rect, 2.0, vis.widgets.hovered.weak_bg_fill);
        }
        let x = rect.left() + 4.0 + row.indent as f32 * 18.0;
        let col = if selected { vis.selection.stroke.color } else { color(row.group, vis.dark_mode) };
        let galley = egui::WidgetText::from(RichText::new(&row.text).color(col)).into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            (rect.right() - x - 2.0).max(10.0),
            TextStyle::Body,
        );
        let y = rect.center().y - galley.size().y / 2.0;
        ui.painter().galley(egui::pos2(x, y), galley, col);
    }
    match &row.original {
        Some(o) => resp.on_hover_text(o),
        None => resp,
    }
}

/// Toolbar for the list: the same actions as the context menu.
fn toolbar(ui: &mut Ui, st: &CmdUi, has_sel: bool) -> Option<Action> {
    let mut out = None;
    ui.horizontal_wrapped(|ui| {
        for (a, label, tip, on) in [
            (Action::Insert, "Insert…", "Insert / Space", true),
            (Action::Edit, "Edit…", "Enter / double-click", has_sel),
            (Action::Cut, "Cut", "Ctrl+X", has_sel),
            (Action::Copy, "Copy", "Ctrl+C", has_sel),
            (Action::Paste, "Paste", "Ctrl+V", !st.clip.is_empty()),
            (Action::Duplicate, "Duplicate", "Ctrl+D", has_sel),
            (Action::Delete, "Delete", "Del", has_sel),
            (Action::Up, "Move up", "Ctrl+Up", has_sel),
            (Action::Down, "Move down", "Ctrl+Down", has_sel),
        ] {
            if ui.add_enabled(on, egui::Button::new(label)).on_hover_text(tip).clicked() {
                out = Some(a);
            }
        }
    });
    out
}

fn context_menu(ui: &mut Ui, st: &CmdUi, has_sel: bool, out: &mut Option<Action>) {
    for (a, label, on) in [
        (Action::Edit, "Edit…\tEnter", has_sel),
        (Action::Insert, "Insert…\tIns", true),
        (Action::Cut, "Cut\tCtrl+X", has_sel),
        (Action::Copy, "Copy\tCtrl+C", has_sel),
        (Action::Paste, "Paste\tCtrl+V", !st.clip.is_empty()),
        (Action::Duplicate, "Duplicate\tCtrl+D", has_sel),
        (Action::Delete, "Delete\tDel", has_sel),
        (Action::Up, "Move Up\tCtrl+Up", has_sel),
        (Action::Down, "Move Down\tCtrl+Down", has_sel),
    ] {
        let label = label.replace('\t', "   ");
        if ui.add_enabled(on, egui::Button::new(label)).clicked() {
            *out = Some(a);
            ui.close_menu();
        }
    }
}

/// Keys for the list that owns the keyboard.
fn keys(ui: &Ui, st: &mut CmdUi, sel: &mut Option<Sel>, len: usize) -> Option<Action> {
    if ui.ctx().wants_keyboard_input() {
        return None;
    }
    let mut out = None;
    ui.input_mut(|i| {
        let copy = i.events.iter().any(|e| matches!(e, egui::Event::Copy));
        let cut = i.events.iter().any(|e| matches!(e, egui::Event::Cut));
        let paste = i.events.iter().any(|e| matches!(e, egui::Event::Paste(_)));
        i.events.retain(|e| !matches!(e, egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_)));
        let cmd = Modifiers::COMMAND;
        out = if i.consume_key(cmd, Key::ArrowUp) {
            Some(Action::Up)
        } else if i.consume_key(cmd, Key::ArrowDown) {
            Some(Action::Down)
        } else if copy || i.consume_key(cmd, Key::C) {
            Some(Action::Copy)
        } else if cut || i.consume_key(cmd, Key::X) {
            Some(Action::Cut)
        } else if paste || i.consume_key(cmd, Key::V) {
            Some(Action::Paste)
        } else if i.consume_key(cmd, Key::D) {
            Some(Action::Duplicate)
        } else if i.consume_key(Modifiers::NONE, Key::Delete) {
            Some(Action::Delete)
        } else if i.consume_key(Modifiers::NONE, Key::Enter) {
            Some(Action::Edit)
        } else if i.consume_key(Modifiers::NONE, Key::Insert) || i.consume_key(Modifiers::NONE, Key::Space) {
            Some(Action::Insert)
        } else {
            None
        };
        if out.is_some() || len == 0 {
            return;
        }
        let Some(s) = sel.as_mut() else { return };
        let step = |c: usize, up: bool| if up { c.saturating_sub(1) } else { (c + 1).min(len - 1) };
        for (key, up) in [(Key::ArrowUp, true), (Key::ArrowDown, false)] {
            if i.consume_key(Modifiers::SHIFT, key) {
                s.cursor = step(s.cursor, up);
                st.reveal = true;
            } else if i.consume_key(Modifiers::NONE, key) {
                s.cursor = step(s.cursor, up);
                s.anchor = s.cursor;
                st.reveal = true;
            }
        }
    });
    out
}

#[derive(Default)]
struct RowEvents {
    /// (line, shift held)
    clicked: Option<(usize, bool)>,
    double: Option<usize>,
    /// Any click on a row (claims the keyboard).
    touched: bool,
}

#[allow(clippy::too_many_arguments)]
fn draw_rows(
    ui: &mut Ui,
    rows: &[cmdtext::Row],
    range: std::ops::Range<usize>,
    hl: Option<(usize, usize)>,
    h: f32,
    st: &CmdUi,
    has_sel: bool,
    reveal: Option<usize>,
    action: &mut Option<Action>,
) -> RowEvents {
    let mut ev = RowEvents::default();
    ui.spacing_mut().item_spacing.y = 0.0;
    for i in range {
        let on = hl.is_some_and(|(a, b)| (a..=b).contains(&i));
        let r = draw_row(ui, &rows[i], on, h);
        if r.clicked() {
            ev.clicked = Some((i, ui.input(|inp| inp.modifiers.shift)));
        }
        if r.double_clicked() {
            ev.double = Some(i);
        }
        // A right-click on an unselected line selects it first.
        if r.secondary_clicked() && !on {
            ev.clicked = Some((i, false));
        }
        ev.touched |= r.clicked() || r.secondary_clicked() || r.double_clicked();
        r.context_menu(|ui| context_menu(ui, st, has_sel, action));
        if reveal == Some(i) {
            r.scroll_to_me(None);
        }
    }
    ev
}

/// One page's command list, interactive. `fill` makes it take the rest of
/// the panel and scroll by itself (the Event Commands tab); otherwise it
/// lays out every row in the surrounding scroll area (Details).
#[allow(clippy::too_many_arguments)]
pub fn list(ui: &mut Ui, id: Id, doc: &mut MapDoc, event: u32, page: usize, st: &mut CmdUi, env: &Env, fill: bool) {
    let Some(list) = page_list(doc, event, page).map(<[Value]>::to_vec) else {
        ui.weak("(no command list)");
        return;
    };
    let map = doc.id;
    let rows = cmdtext::rows(&list, &env.cx());
    let len = list.len();
    let mut sel = st.sel_for(map, event, page).map(|mut s| {
        s.anchor = s.anchor.min(len.saturating_sub(1));
        s.cursor = s.cursor.min(len.saturating_sub(1));
        s
    });
    let range = |s: &Option<Sel>| s.and_then(|s| cmdedit::selection(&list, s.anchor, s.cursor));
    let mut action = None;
    if fill {
        action = toolbar(ui, st, range(&sel).is_some());
        if action.is_some() {
            st.owner = Some(id);
            st.claimed = true;
        }
        ui.separator();
    }
    let owner = st.owner == Some(id) && st.dialog.is_none() && st.picker.is_none();
    if owner && action.is_none() {
        action = keys(ui, st, &mut sel, len);
    }
    let hl = match (range(&sel), sel) {
        (Some((a, b)), _) => Some((a, b)),
        (None, Some(s)) => Some((s.cursor, s.cursor)),
        _ => None,
    };
    let h = row_height(ui);
    let has_sel = range(&sel).is_some();
    let reveal = if st.reveal { sel.map(|s| s.cursor) } else { None };
    let mut ev = RowEvents::default();
    if fill {
        let vis_id = id.with("visible");
        let mut area = egui::ScrollArea::vertical().id_salt(id).auto_shrink(false);
        let last: Option<std::ops::Range<usize>> = ui.data(|d| d.get_temp(vis_id));
        if let (Some(c), Some(r)) = (reveal, last) {
            if !r.contains(&c) {
                area = area.vertical_scroll_offset((c as f32 - 3.0).max(0.0) * h);
            }
        }
        let out = area.show_rows(ui, h, len, |ui, r| {
            ui.data_mut(|d| d.insert_temp(vis_id, r.clone()));
            ev = draw_rows(ui, &rows, r, hl, h, st, has_sel, reveal, &mut action);
        });
        // Clicks below the last line put the cursor on the terminator.
        let bottom = out.inner_rect.top() + out.content_size.y - out.state.offset.y;
        if bottom < out.inner_rect.bottom() {
            let rect = egui::Rect::from_x_y_ranges(out.inner_rect.x_range(), bottom..=out.inner_rect.bottom());
            let r = ui.interact(rect, id.with("below"), Sense::click());
            if r.clicked() || r.secondary_clicked() {
                ev.clicked = Some((len.saturating_sub(1), false));
                ev.touched = true;
            }
        }
    } else {
        ev = draw_rows(ui, &rows, 0..len, hl, h, st, has_sel, reveal, &mut action);
    }
    let RowEvents { clicked, double, touched } = ev;
    if touched {
        st.owner = Some(id);
        st.claimed = true;
    }
    if let Some((i, shift)) = clicked {
        let anchor = match (shift, sel) {
            (true, Some(s)) => s.anchor,
            _ => i,
        };
        sel = Some(Sel { map, event, page, anchor, cursor: i });
    }
    if let Some(i) = double {
        sel = Some(Sel { map, event, page, anchor: i, cursor: i });
        action = Some(Action::Edit);
    }
    if sel.is_some() {
        st.sel = sel;
    }
    if let Some(a) = action {
        st.owner = Some(id);
        run(ui.ctx(), a, doc, event, page, &list, &rows, st);
    }
}

#[allow(clippy::too_many_arguments)]
fn run(ctx: &egui::Context, a: Action, doc: &mut MapDoc, event: u32, page: usize, list: &[Value], rows: &[cmdtext::Row], st: &mut CmdUi) {
    let map = doc.id;
    let last = list.len().saturating_sub(1);
    let s = st.sel_for(map, event, page).unwrap_or(Sel { map, event, page, anchor: last, cursor: last });
    let range = cmdedit::selection(list, s.anchor, s.cursor);
    let first = s.anchor.min(s.cursor);
    let copy_text = |r: (usize, usize)| {
        let text: Vec<String> = (r.0..=r.1).map(|i| format!("{}{}", "  ".repeat(rows[i].indent), rows[i].text)).collect();
        ctx.output_mut(|o| o.copied_text = text.join("\n"));
    };
    match a {
        Action::Copy | Action::Cut => {
            let Some(r) = range else { return };
            st.clip = cmdedit::copy(list, r);
            copy_text(r);
            if a == Action::Cut {
                if edit_list(doc, event, page, |l| Some(cmdedit::delete(l, r))).is_some() {
                    st.select(map, event, page, (r.0, r.0));
                }
                st.log.push(format!("Cut {} line(s)", r.1 - r.0 + 1));
            } else {
                st.log.push(format!("Copied {} line(s)", r.1 - r.0 + 1));
            }
        }
        Action::Delete => {
            let Some(r) = range else { return };
            if edit_list(doc, event, page, |l| Some(cmdedit::delete(l, r))).is_some() {
                st.select(map, event, page, (r.0, r.0));
            }
        }
        Action::Paste => {
            let clip = st.clip.clone();
            if let Some(r) = edit_list(doc, event, page, |l| cmdedit::paste_at_cursor(l, first, &clip)) {
                st.select(map, event, page, r);
            }
        }
        Action::Duplicate => {
            let Some(r) = range else { return };
            if let Some(r) = edit_list(doc, event, page, |l| cmdedit::duplicate(l, r)) {
                st.select(map, event, page, r);
            }
        }
        Action::Up | Action::Down => {
            let Some(r) = range else { return };
            if let Some(r) = edit_list(doc, event, page, |l| cmdedit::move_unit(l, r, a == Action::Up)) {
                st.select(map, event, page, r);
            }
        }
        Action::Insert => {
            let (at, indent) = cmdedit::insert_point(list, first);
            st.picker = Some(Place { map, event, page, at, indent });
        }
        Action::Edit => match range {
            Some((start, _)) => st.dialog = Some(open_dialog(list, start, map, event, page)),
            None => {
                let (at, indent) = cmdedit::insert_point(list, first);
                st.picker = Some(Place { map, event, page, at, indent });
            }
        },
    }
    if let Some(l) = page_list(doc, event, page) {
        if let Err(e) = cmdedit::validate(l) {
            st.log.push(format!("Warning: event {event:03} page {} list shape: {e}", page + 1));
        }
    }
}

/// Codes with a form of their own (others get the generic editor).
pub fn has_form(code: i64) -> bool {
    matches!(
        code,
        101 | 102 | 103 | 108 | 111 | 117 | 118 | 119 | 121 | 122 | 123 | 124 | 125 | 126 | 127 | 128 | 129 | 132 | 133
            | 134 | 135 | 136 | 137 | 201 | 203 | 211 | 216 | 223 | 224 | 225 | 230 | 241 | 242 | 245 | 246
            | 249 | 250 | 281 | 301 | 302 | 311 | 312 | 313 | 314 | 355
    )
}

/// Commands inserted without asking anything.
fn no_params(code: i64) -> bool {
    cmdedit::default_params(code).is_empty() && !matches!(code, 101 | 102 | 108 | 111 | 355)
}

fn open_dialog(list: &[Value], start: usize, map: u32, event: u32, page: usize) -> Dialog {
    let code = cmdedit::code(&list[start]);
    let mut params = cmdedit::params(&list[start]).to_vec();
    let defaults = cmdedit::default_params(code);
    if has_form(code) && params.len() < defaults.len() {
        params.extend(defaults[params.len()..].iter().cloned());
    }
    let text = if matches!(code, 101 | 105 | 108 | 355) { cmdedit::text_lines(list, start).join("\n") } else { String::new() };
    let choices = if code == 102 {
        params
            .first()
            .and_then(Value::as_array)
            .unwrap_or(&[])
            .iter()
            .enumerate()
            .map(|(k, v)| (Some(k), String::from_utf8_lossy(v.as_bytes().unwrap_or(&[])).into_owned()))
            .collect()
    } else {
        Vec::new()
    };
    let d = cmdedit::indent(&list[start]);
    let end = cmdedit::unit_end(list, start);
    let has_else = code == 111 && (start..=end).any(|k| cmdedit::code(&list[k]) == 411 && cmdedit::indent(&list[k]) == d);
    let mut dlg = Dialog {
        map,
        event,
        page,
        target: Target::Edit { start },
        code,
        params,
        text,
        choices,
        has_else,
        raw: !has_form(code),
        orig: Change::default(),
    };
    dlg.orig = dlg.change();
    dlg
}

fn new_dialog(place: Place, code: i64) -> Dialog {
    let params = cmdedit::default_params(code);
    let choices = if code == 102 { vec![(None, "Yes".to_string()), (None, "No".to_string())] } else { Vec::new() };
    let mut dlg = Dialog {
        map: place.map,
        event: place.event,
        page: place.page,
        target: Target::Insert { at: place.at, indent: place.indent },
        code,
        params,
        text: String::new(),
        choices,
        has_else: false,
        raw: !has_form(code),
        orig: Change::default(),
    };
    dlg.orig = dlg.change();
    dlg
}

/// RPG Maker's Insert dialog: three tabs of command groups.
const TABS: [&[(&str, &[i64])]; 3] = [
    &[
        ("Message", &[101, 102, 103, 104, 105]),
        ("Game Progression", &[121, 122, 123, 124]),
        ("Flow Control", &[111, 112, 113, 115, 117, 118, 119, 108]),
        ("Party", &[125, 126, 127, 128, 129]),
        ("Actor", &[311, 312, 313, 314, 315, 316, 317, 318, 319, 320, 321, 324]),
    ],
    &[
        ("Movement", &[201, 202, 203, 204, 205, 206]),
        ("Character", &[211, 216, 217, 212, 213, 214]),
        ("Screen Effects", &[221, 222, 223, 224, 225, 236]),
        ("Timing", &[230]),
        ("Picture and Weather", &[231, 232, 233, 234, 235]),
        ("Music and Sounds", &[241, 242, 243, 244, 245, 246, 249, 250, 251]),
        ("Movie", &[261]),
    ],
    &[
        ("Scene Control", &[301, 302, 303, 351, 352, 353, 354]),
        ("System Settings", &[132, 133, 134, 135, 136, 137, 138, 322, 323]),
        ("Map", &[281, 282, 283, 284, 285]),
        ("Battle", &[331, 332, 333, 334, 335, 336, 337, 339, 340]),
        ("Advanced", &[355]),
    ],
];

/// The Insert picker and the parameter dialog, drawn over everything.
/// `doc` is the map named by [`CmdUi::window_map`].
pub fn windows(ctx: &egui::Context, st: &mut CmdUi, doc: Option<&mut MapDoc>, env: &Env) {
    let Some(doc) = doc else {
        st.picker = None;
        st.dialog = None;
        return;
    };
    if st.dialog.is_some() || st.picker.is_some() {
        st.claimed |= st.pressed;
    }
    if let Some(place) = st.picker {
        let mut open = true;
        let mut chosen = None;
        egui::Window::new("Insert Command")
            .id(Id::new("cmd-insert"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_min_width(660.0);
                ui.horizontal(|ui| {
                    for k in 0..3 {
                        ui.selectable_value(&mut st.picker_tab, k, format!("  {}  ", k + 1));
                    }
                });
                ui.separator();
                let groups = TABS[st.picker_tab.min(2)];
                ui.columns(3, |cols| {
                    for (n, (name, codes)) in groups.iter().enumerate() {
                        let ui = &mut cols[[0, 1, 2, 0, 1, 2, 0][n.min(6)]];
                        ui.strong(*name);
                        for &c in *codes {
                            if ui.add_sized([ui.available_width(), 20.0], egui::Button::new(commands::label(c))).clicked() {
                                chosen = Some(c);
                            }
                        }
                        ui.add_space(8.0);
                    }
                });
                if ui.input(|i| i.key_pressed(Key::Escape)) {
                    st.picker = None;
                }
            });
        if !open {
            st.picker = None;
        }
        if let Some(code) = chosen {
            st.picker = None;
            if no_params(code) {
                let ch = Change { params: Vec::new(), ..Default::default() };
                if let Some(r) = edit_list(doc, place.event, place.page, |l| cmdedit::insert_new(l, place.at, place.indent, code, &ch)) {
                    st.select(place.map, place.event, place.page, r);
                }
            } else {
                st.dialog = Some(new_dialog(place, code));
            }
        }
    }
    let Some(dlg) = &mut st.dialog else { return };
    let mut answer = None;
    let mut open = true;
    let max_h = (ctx.screen_rect().height() - 140.0).max(200.0);
    egui::Window::new(format!("{}  [{}]", commands::label(dlg.code), dlg.code))
        .id(Id::new("cmd-dialog"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .min_width(440.0)
        .open(&mut open)
        .show(ctx, |ui| {
            egui::ScrollArea::vertical().max_height(max_h).auto_shrink([false, true]).show(ui, |ui| {
                ui.set_min_width(440.0);
                ui.spacing_mut().slider_width = 220.0;
                if dlg.raw {
                    generic(ui, &mut dlg.params);
                } else {
                    form(ui, dlg, env);
                }
            });
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("  OK  ").on_hover_text("Ctrl+Enter").clicked() {
                    answer = Some(true);
                }
                if ui.button("Cancel").on_hover_text("Esc").clicked() {
                    answer = Some(false);
                }
                if has_form(dlg.code) {
                    ui.separator();
                    ui.checkbox(&mut dlg.raw, "Raw parameters");
                }
            });
            ui.input(|i| {
                if i.key_pressed(Key::Escape) {
                    answer = Some(false);
                }
                if i.modifiers.command && i.key_pressed(Key::Enter) {
                    answer = Some(true);
                }
            });
        });
    if !open {
        answer = Some(false);
    }
    match answer {
        Some(true) => {
            let dlg = st.dialog.take().unwrap_or_else(|| unreachable!());
            commit(doc, dlg, st);
        }
        Some(false) => st.dialog = None,
        None => {}
    }
}

fn commit(doc: &mut MapDoc, dlg: Dialog, st: &mut CmdUi) {
    let ch = dlg.change();
    let (map, event, page) = (dlg.map, dlg.event, dlg.page);
    let r = match dlg.target {
        Target::Edit { start } => {
            if ch == dlg.orig {
                return;
            }
            edit_list(doc, event, page, |l| {
                (l.get(start).map(cmdedit::code) == Some(dlg.code)).then(|| cmdedit::apply(l, start, &ch))
            })
        }
        Target::Insert { at, indent } => edit_list(doc, event, page, |l| cmdedit::insert_new(l, at, indent, dlg.code, &ch)),
    };
    match r {
        Some(r) => st.select(map, event, page, r),
        None => st.log.push("The command list changed while the dialog was open; nothing was applied".into()),
    }
    if let Some(l) = page_list(doc, event, page) {
        if let Err(e) = cmdedit::validate(l) {
            st.log.push(format!("Warning: event {event:03} page {} list shape: {e}", page + 1));
        }
    }
}

// ---- the Event Commands tab

/// The full-size list of the selected event's chosen page.
pub fn tab(ui: &mut Ui, doc: Option<&mut MapDoc>, event: Option<u32>, st: &mut CmdUi, env: &Env) {
    let Some(doc) = doc else {
        crate::theme::empty_state(ui, "📋", "No event selected", "Open a map, then select one of its events.");
        return;
    };
    let Some(event) = event.filter(|e| doc.event(*e).is_some()) else {
        crate::theme::empty_state(
            ui,
            "📋",
            "No event selected",
            "Click an event in the Viewport (Select tool) or pick one in the Outliner.",
        );
        return;
    };
    let key = (doc.id, event);
    if st.tab_event != Some(key) {
        st.tab_event = Some(key);
        st.page = st.sel.filter(|s| s.map == doc.id && s.event == event).map_or(0, |s| s.page);
    }
    let Some(ev) = doc.event(event).cloned() else { return };
    st.page = st.page.min(ev.pages.len().saturating_sub(1));
    ui.horizontal_wrapped(|ui| {
        let name = env.cx().text(&ev.name);
        let r = ui.strong(format!("Map {:03} · Event {:03} {name}", doc.id, ev.id));
        if name != ev.name {
            r.on_hover_text(&ev.name);
        }
        ui.separator();
        for k in 0..ev.pages.len() {
            if ui.selectable_label(st.page == k, format!("Page {}", k + 1)).clicked() {
                st.page = k;
            }
        }
    });
    let page = st.page;
    list(ui, Id::new(("cmd-tab-list", doc.id, event, page)), doc, event, page, st, env, true);
}

// ---- forms

fn ensure(p: &mut Vec<Value>, n: usize) {
    while p.len() < n {
        p.push(Value::Int(0));
    }
}

fn geti(p: &[Value], i: usize) -> i64 {
    match p.get(i) {
        Some(Value::Int(v)) => *v,
        Some(Value::Bool(b)) => *b as i64,
        _ => 0,
    }
}

fn seti(p: &mut Vec<Value>, i: usize, v: i64) {
    ensure(p, i + 1);
    p[i] = Value::Int(v);
}

fn gets(p: &[Value], i: usize) -> String {
    p.get(i).and_then(Value::as_bytes).map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default()
}

fn sets(p: &mut Vec<Value>, i: usize, s: String) {
    ensure(p, i + 1);
    if gets(p, i) != s || !matches!(p[i], Value::Str(_)) {
        p[i] = Value::Str(s.into_bytes());
    }
}

fn int_field(ui: &mut Ui, p: &mut Vec<Value>, i: usize, range: std::ops::RangeInclusive<i64>) {
    let mut v = geti(p, i);
    if ui.add(egui::DragValue::new(&mut v).range(range)).changed() {
        seti(p, i, v);
    }
}

fn bool_field(ui: &mut Ui, p: &mut Vec<Value>, i: usize, label: &str) {
    let mut b = matches!(p.get(i), Some(Value::Bool(true)));
    if ui.checkbox(&mut b, label).changed() {
        ensure(p, i + 1);
        p[i] = Value::Bool(b);
    }
}

/// Radio buttons writing an int value.
fn radio(ui: &mut Ui, p: &mut Vec<Value>, i: usize, options: &[(i64, &str)]) -> bool {
    let mut v = geti(p, i);
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        for (val, label) in options {
            changed |= ui.radio_value(&mut v, *val, *label).changed();
        }
    });
    if changed {
        seti(p, i, v);
    }
    changed
}

fn combo(ui: &mut Ui, id: impl std::hash::Hash, p: &mut Vec<Value>, i: usize, options: &[(i64, &str)]) -> bool {
    let mut v = geti(p, i);
    let shown = options.iter().find(|(k, _)| *k == v).map_or_else(|| v.to_string(), |(_, l)| l.to_string());
    let mut changed = false;
    egui::ComboBox::from_id_salt(id).selected_text(shown).width(200.0).show_ui(ui, |ui| {
        for (val, label) in options {
            changed |= ui.selectable_value(&mut v, *val, *label).changed();
        }
    });
    if changed {
        seti(p, i, v);
    }
    changed
}

fn row(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    ui.label(label);
    ui.horizontal_wrapped(add);
    ui.end_row();
}

fn grid(ui: &mut Ui, id: &str, add: impl FnOnce(&mut Ui)) {
    egui::Grid::new(id).num_columns(2).spacing([14.0, 8.0]).show(ui, add);
}

/// A button showing the current choice that opens a searchable list.
/// Items are (shown text, hover). Returns the picked index.
pub(crate) fn search_popup(ui: &mut Ui, id: Id, current: &str, items: &[(String, Option<String>)], selected: Option<usize>) -> Option<usize> {
    let popup = id.with("popup");
    let shown = commands::truncate(current, 42);
    let resp = ui.add(egui::Button::new(shown).truncate().min_size(egui::vec2(ui.available_width().clamp(80.0, 240.0), 0.0)));
    if resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup));
    }
    let mut picked = None;
    egui::popup_below_widget(ui, popup, &resp, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
        ui.set_min_width(340.0);
        let fid = id.with("filter");
        let mut filter: String = ui.data_mut(|d| d.get_temp(fid).unwrap_or_default());
        let tid = id.with("filter-edit");
        // Read before the text field sees Enter (it gives up focus on it).
        let enter = ui.memory(|m| m.has_focus(tid)) && ui.input(|i| i.key_pressed(Key::Enter));
        let r = ui.add(egui::TextEdit::singleline(&mut filter).id(tid).hint_text("Search…").desired_width(320.0));
        r.request_focus();
        ui.data_mut(|d| d.insert_temp(fid, filter.clone()));
        let needle = filter.to_lowercase();
        let shown: Vec<usize> = (0..items.len())
            .filter(|&k| {
                needle.is_empty()
                    || items[k].0.to_lowercase().contains(&needle)
                    || items[k].1.as_ref().is_some_and(|h| h.to_lowercase().contains(&needle))
            })
            .collect();
        if enter {
            picked = shown.first().copied();
        }
        let h = ui.text_style_height(&TextStyle::Body) + ui.spacing().button_padding.y * 2.0;
        egui::ScrollArea::vertical().max_height(320.0).auto_shrink([false, true]).show_rows(ui, h, shown.len(), |ui, range| {
            for &k in &shown[range] {
                let r = ui.selectable_label(selected == Some(k), &items[k].0);
                let r = match &items[k].1 {
                    Some(h) => r.on_hover_text(h),
                    None => r,
                };
                if r.clicked() {
                    picked = Some(k);
                }
            }
        });
    });
    if picked.is_some() {
        ui.memory_mut(|m| m.close_popup());
        ui.data_mut(|d| d.remove::<String>(id.with("filter")));
    }
    picked
}

/// An id field plus a searchable "id: name" picker.
fn name_field(ui: &mut Ui, id: impl std::hash::Hash, env: &Env, kind: Kind, p: &mut Vec<Value>, i: usize) {
    name_field_or(ui, id, env, kind, p, i, None);
}

/// [`name_field`] where id 0 has a meaning of its own (`zero`).
fn name_field_or(ui: &mut Ui, id: impl std::hash::Hash, env: &Env, kind: Kind, p: &mut Vec<Value>, i: usize, zero: Option<&str>) {
    let id = Id::new(("name-field", id));
    let mut v = geti(p, i);
    if ui.add(egui::DragValue::new(&mut v).range(0..=9999)).changed() {
        seti(p, i, v);
    }
    let cx = env.cx();
    let width = if matches!(kind, Kind::Switch | Kind::Variable) { 4 } else { 3 };
    let mut list: Vec<(i64, String)> = Vec::new();
    if let Some(z) = zero {
        list.push((0, z.to_string()));
    }
    list.extend(env.db.list(kind).iter().cloned());
    let items: Vec<(String, Option<String>)> = list
        .iter()
        .map(|(k, n)| {
            let t = if *k == 0 && zero.is_some() { n.clone() } else { cx.text(n) };
            let hover = (t != *n).then(|| n.clone());
            (format!("{k:0width$}: {t}"), hover)
        })
        .collect();
    let cur = list.iter().position(|(k, _)| *k == v);
    let current = match cur {
        Some(c) => items[c].0.clone(),
        None if list.is_empty() => format!("({} list unavailable)", kind.word()),
        None => format!("{v:0width$}: (none)"),
    };
    if let Some(k) = search_popup(ui, id, &current, &items, cur) {
        seti(p, i, list[k].0);
    }
}

/// A file name picker over the folder's files, with "(None)" first.
fn file_field(ui: &mut Ui, id: impl std::hash::Hash, files: &[String], value: &mut String) -> bool {
    let mut items: Vec<(String, Option<String>)> = vec![("(None)".into(), None)];
    items.extend(files.iter().map(|f| (f.clone(), None)));
    let cur = if value.is_empty() { Some(0) } else { files.iter().position(|f| f == value).map(|k| k + 1) };
    let shown = if value.is_empty() { "(None)".to_string() } else { value.clone() };
    match search_popup(ui, Id::new(("file-field", id)), &shown, &items, cur) {
        Some(0) => {
            value.clear();
            true
        }
        Some(k) => {
            *value = files[k - 1].clone();
            true
        }
        None => false,
    }
}

fn audio_field(ui: &mut Ui, env: &Env, p: &mut Vec<Value>, i: usize, class: &str) {
    ensure(p, i + 1);
    if !matches!(p[i], Value::Object { .. }) {
        p[i] = cmdedit::default_params(match class {
            "RPG::BGM" => 241,
            "RPG::BGS" => 245,
            "RPG::ME" => 249,
            _ => 250,
        })
        .remove(0);
    }
    let obj = &mut p[i];
    let class = match obj {
        Value::Object { class, .. } => class.clone(),
        _ => class.to_string(),
    };
    let int = |o: &Value, n: &str, d: i64| o.ivar(n).and_then(Value::as_int).unwrap_or(d);
    grid(ui, "audio", |ui| {
        row(ui, "File", |ui| {
            let mut name = obj.ivar("@name").and_then(Value::as_bytes).map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default();
            if file_field(ui, ("audio", i), env.assets.for_class(&class), &mut name) {
                obj.set_ivar("@name", Value::Str(name.into_bytes()));
            }
        });
        row(ui, "Volume", |ui| {
            let mut v = int(obj, "@volume", 100);
            if ui.add(egui::Slider::new(&mut v, 0..=100)).changed() {
                obj.set_ivar("@volume", Value::Int(v));
            }
        });
        row(ui, "Pitch", |ui| {
            let mut v = int(obj, "@pitch", 100);
            if ui.add(egui::Slider::new(&mut v, 50..=150)).changed() {
                obj.set_ivar("@pitch", Value::Int(v));
            }
        });
    });
}

fn quad_field(ui: &mut Ui, p: &mut Vec<Value>, i: usize, class: &str, labels: [&str; 4], ranges: [(f64, f64); 4]) {
    let mut q = cmdtext::quad(p.get(i));
    let mut changed = false;
    grid(ui, class, |ui| {
        for k in 0..4 {
            row(ui, labels[k], |ui| {
                changed |= ui.add(egui::Slider::new(&mut q[k], ranges[k].0..=ranges[k].1).step_by(1.0)).changed();
            });
        }
    });
    if changed {
        ensure(p, i + 1);
        p[i] = cmdtext::make_quad(class, q);
    }
}

fn duration_wait(ui: &mut Ui, p: &mut Vec<Value>, dur: usize, wait: usize) {
    grid(ui, "dur", |ui| {
        row(ui, "Duration", |ui| {
            int_field(ui, p, dur, 1..=999);
            ui.weak("frames (1/60 sec)");
        });
        row(ui, "", |ui| bool_field(ui, p, wait, "Wait for completion"));
    });
}

/// Constant-or-variable operand pair at (`otype`, `value`).
fn operand(ui: &mut Ui, env: &Env, p: &mut Vec<Value>, otype: usize, value: usize, max: i64) {
    if radio(ui, p, otype, &[(0, "Constant"), (1, "Variable")]) {
        seti(p, value, if geti(p, otype) == 0 { 0 } else { 1 });
    }
    if geti(p, otype) == 0 {
        int_field(ui, p, value, 0..=max);
    } else {
        name_field(ui, ("operand", value), env, Kind::Variable, p, value);
    }
}

fn actor_target(ui: &mut Ui, env: &Env, p: &mut Vec<Value>) {
    row(ui, "Actor", |ui| {
        if radio(ui, p, 0, &[(0, "Fixed"), (1, "Variable")]) {
            seti(p, 1, if geti(p, 0) == 0 { 0 } else { 1 });
        }
    });
    row(ui, "", |ui| {
        if geti(p, 0) == 0 {
            name_field_or(ui, "actor", env, Kind::Actor, p, 1, Some("Entire Party"));
        } else {
            name_field(ui, "actor-var", env, Kind::Variable, p, 1);
        }
    });
}

fn text_box(ui: &mut Ui, text: &mut String, rows: usize, code: bool) {
    let mut te = egui::TextEdit::multiline(text).desired_rows(rows).desired_width(f32::INFINITY);
    if code {
        te = te.code_editor();
    }
    ui.add(te);
}

/// Switch or variable range (single id or start..end) at params 0 and 1.
fn id_range(ui: &mut Ui, env: &Env, p: &mut Vec<Value>, kind: Kind) {
    let single = geti(p, 0) == geti(p, 1);
    let id = ui.id().with("range-mode");
    let mut range = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(!single);
    ui.horizontal(|ui| {
        ui.radio_value(&mut range, false, "Single");
        ui.radio_value(&mut range, true, "Range");
    });
    ui.data_mut(|d| d.insert_temp(id, range));
    if range {
        ui.horizontal(|ui| {
            int_field(ui, p, 0, 1..=9999);
            ui.label("to");
            int_field(ui, p, 1, 1..=9999);
        });
        if geti(p, 1) < geti(p, 0) {
            seti(p, 1, geti(p, 0));
        }
    } else {
        ui.horizontal(|ui| name_field(ui, "range-single", env, kind, p, 0));
        let v = geti(p, 0);
        seti(p, 1, v);
    }
}

const DIRS: [(i64, &str); 5] = [(0, "Retain"), (2, "Down"), (4, "Left"), (6, "Right"), (8, "Up")];

fn form(ui: &mut Ui, d: &mut Dialog, env: &Env) {
    let code = d.code;
    let p = &mut d.params;
    match code {
        101 => {
            grid(ui, "text", |ui| {
                row(ui, "Face", |ui| {
                    let mut face = gets(p, 0);
                    if file_field(ui, "face", &env.assets.faces, &mut face) {
                        sets(p, 0, face);
                    }
                    ui.label("index");
                    int_field(ui, p, 1, 0..=7);
                });
                row(ui, "Background", |ui| {
                    radio(ui, p, 2, &[(0, "Normal"), (1, "Dim"), (2, "Transparent")]);
                });
                row(ui, "Position", |ui| {
                    radio(ui, p, 3, &[(0, "Top"), (1, "Middle"), (2, "Bottom")]);
                });
            });
            ui.label("Text");
            text_box(ui, &mut d.text, 4, false);
            let n = d.text.lines().count();
            if n > 4 {
                ui.colored_label(ui.visuals().warn_fg_color, format!("{n} lines; a message window shows 4."));
            }
        }
        105 => {
            grid(ui, "scroll", |ui| {
                row(ui, "Speed", |ui| int_field(ui, p, 0, 1..=8));
                row(ui, "", |ui| bool_field(ui, p, 1, "No fast forward"));
            });
            text_box(ui, &mut d.text, 8, false);
        }
        102 => choices_form(ui, d),
        103 => grid(ui, "num", |ui| {
            row(ui, "Variable", |ui| name_field(ui, "var", env, Kind::Variable, p, 0));
            row(ui, "Digits", |ui| int_field(ui, p, 1, 1..=8));
        }),
        108 => {
            ui.label("Comment");
            text_box(ui, &mut d.text, 6, false);
        }
        355 => {
            ui.label("Script");
            text_box(ui, &mut d.text, 12, true);
        }
        111 => branch_form(ui, p, &mut d.has_else, env),
        117 => grid(ui, "ce", |ui| row(ui, "Common Event", |ui| name_field(ui, "ce", env, Kind::CommonEvent, p, 0))),
        118 | 119 => grid(ui, "label", |ui| {
            row(ui, "Label name", |ui| {
                let mut s = gets(p, 0);
                if ui.text_edit_singleline(&mut s).changed() {
                    sets(p, 0, s);
                }
            })
        }),
        121 => grid(ui, "sw", |ui| {
            row(ui, "Switch", |ui| {
                ui.vertical(|ui| id_range(ui, env, p, Kind::Switch));
            });
            row(ui, "Operation", |ui| {
                radio(ui, p, 2, &[(0, "ON"), (1, "OFF")]);
            });
        }),
        122 => variables_form(ui, p, env),
        123 => grid(ui, "ss", |ui| {
            row(ui, "Self Switch", |ui| {
                let mut s = gets(p, 0);
                for l in ["A", "B", "C", "D"] {
                    if ui.radio_value(&mut s, l.to_string(), l).changed() {
                        sets(p, 0, s.clone());
                    }
                }
            });
            row(ui, "Operation", |ui| {
                radio(ui, p, 1, &[(0, "ON"), (1, "OFF")]);
            });
        }),
        124 => grid(ui, "timer", |ui| {
            row(ui, "Operation", |ui| {
                radio(ui, p, 0, &[(0, "Start"), (1, "Stop")]);
            });
            if geti(p, 0) == 0 {
                row(ui, "Time", |ui| {
                    let t = geti(p, 1);
                    let (mut m, mut s) = (t / 60, t % 60);
                    let a = ui.add(egui::DragValue::new(&mut m).range(0..=99).suffix(" min")).changed();
                    let b = ui.add(egui::DragValue::new(&mut s).range(0..=59).suffix(" sec")).changed();
                    if a || b {
                        seti(p, 1, m * 60 + s);
                    }
                });
            }
        }),
        125 => grid(ui, "gold", |ui| {
            row(ui, "Operation", |ui| {
                radio(ui, p, 0, &[(0, "Increase"), (1, "Decrease")]);
            });
            row(ui, "Operand", |ui| operand(ui, env, p, 1, 2, 9_999_999));
        }),
        126..=128 => {
            let kind = [Kind::Item, Kind::Weapon, Kind::Armor][(code - 126) as usize];
            grid(ui, "items", |ui| {
                row(ui, kind.word(), |ui| name_field(ui, "item", env, kind, p, 0));
                row(ui, "Operation", |ui| {
                    radio(ui, p, 1, &[(0, "Increase"), (1, "Decrease")]);
                });
                row(ui, "Operand", |ui| operand(ui, env, p, 2, 3, 99));
                if code > 126 {
                    row(ui, "", |ui| bool_field(ui, p, 4, "Include equipment"));
                }
            });
        }
        129 => grid(ui, "party", |ui| {
            row(ui, "Actor", |ui| name_field(ui, "actor", env, Kind::Actor, p, 0));
            row(ui, "Operation", |ui| {
                radio(ui, p, 1, &[(0, "Add"), (1, "Remove")]);
            });
            if geti(p, 1) == 0 {
                row(ui, "", |ui| {
                    let mut b = geti(p, 2) != 0;
                    if ui.checkbox(&mut b, "Initialize").changed() {
                        seti(p, 2, b as i64);
                    }
                });
            }
        }),
        132 => audio_field(ui, env, p, 0, "RPG::BGM"),
        133 => audio_field(ui, env, p, 0, "RPG::ME"),
        241 => audio_field(ui, env, p, 0, "RPG::BGM"),
        245 => audio_field(ui, env, p, 0, "RPG::BGS"),
        249 => audio_field(ui, env, p, 0, "RPG::ME"),
        250 => audio_field(ui, env, p, 0, "RPG::SE"),
        242 | 246 => grid(ui, "fade", |ui| {
            row(ui, "Duration", |ui| {
                int_field(ui, p, 0, 1..=60);
                ui.weak("seconds");
            })
        }),
        134..=137 => grid(ui, "access", |ui| {
            row(ui, "Setting", |ui| {
                radio(ui, p, 0, &[(0, "Disable"), (1, "Enable")]);
            })
        }),
        211 | 216 | 281 => grid(ui, "onoff", |ui| {
            row(ui, "Setting", |ui| {
                radio(ui, p, 0, &[(0, "ON"), (1, "OFF")]);
            })
        }),
        201 => grid(ui, "transfer", |ui| {
            row(ui, "Location", |ui| {
                radio(ui, p, 0, &[(0, "Direct designation"), (1, "Designation with variables")]);
            });
            if geti(p, 0) == 0 {
                row(ui, "Map", |ui| name_field(ui, "map", env, Kind::Map, p, 1));
                row(ui, "X, Y", |ui| {
                    int_field(ui, p, 2, 0..=999);
                    int_field(ui, p, 3, 0..=999);
                });
            } else {
                for (k, l) in [(1, "Map ID"), (2, "X"), (3, "Y")] {
                    row(ui, l, |ui| name_field(ui, ("tv", k), env, Kind::Variable, p, k));
                }
            }
            row(ui, "Direction", |ui| {
                combo(ui, "dir", p, 4, &DIRS);
            });
            row(ui, "Fade", |ui| {
                combo(ui, "fade", p, 5, &[(0, "Black"), (1, "White"), (2, "None")]);
            });
        }),
        203 => grid(ui, "evloc", |ui| {
            row(ui, "Event", |ui| {
                int_field(ui, p, 0, 0..=999);
                ui.weak("0 = this event");
            });
            row(ui, "Location", |ui| {
                radio(ui, p, 1, &[(0, "Direct"), (1, "Variables"), (2, "Exchange with event")]);
            });
            match geti(p, 1) {
                0 => row(ui, "X, Y", |ui| {
                    int_field(ui, p, 2, 0..=999);
                    int_field(ui, p, 3, 0..=999);
                }),
                1 => {
                    row(ui, "X", |ui| name_field(ui, "ex", env, Kind::Variable, p, 2));
                    row(ui, "Y", |ui| name_field(ui, "ey", env, Kind::Variable, p, 3));
                }
                _ => row(ui, "With event", |ui| int_field(ui, p, 2, 0..=999)),
            }
            row(ui, "Direction", |ui| {
                combo(ui, "dir", p, 4, &DIRS);
            });
        }),
        223 => {
            quad_field(ui, p, 0, "Tone", ["Red", "Green", "Blue", "Gray"], [(-255.0, 255.0), (-255.0, 255.0), (-255.0, 255.0), (0.0, 255.0)]);
            duration_wait(ui, p, 1, 2);
        }
        224 => {
            quad_field(ui, p, 0, "Color", ["Red", "Green", "Blue", "Strength"], [(0.0, 255.0); 4]);
            duration_wait(ui, p, 1, 2);
        }
        225 => {
            grid(ui, "shake", |ui| {
                row(ui, "Power", |ui| int_field(ui, p, 0, 1..=9));
                row(ui, "Speed", |ui| int_field(ui, p, 1, 1..=9));
            });
            duration_wait(ui, p, 2, 3);
        }
        230 => grid(ui, "wait", |ui| {
            row(ui, "Duration", |ui| {
                int_field(ui, p, 0, 1..=999);
                ui.weak(format!("frames ({:.2} sec)", geti(p, 0) as f64 / 60.0));
            })
        }),
        301 => grid(ui, "battle", |ui| {
            row(ui, "Troop", |ui| {
                radio(ui, p, 0, &[(0, "Direct"), (1, "Variable"), (2, "Same as random encounter")]);
            });
            match geti(p, 0) {
                0 => row(ui, "", |ui| name_field(ui, "troop", env, Kind::Troop, p, 1)),
                1 => row(ui, "", |ui| name_field(ui, "troop-var", env, Kind::Variable, p, 1)),
                _ => {}
            }
            row(ui, "", |ui| {
                bool_field(ui, p, 2, "Can escape");
                bool_field(ui, p, 3, "Continue when loser");
            });
        }),
        302 => grid(ui, "shop", |ui| {
            row(ui, "First item", |ui| {
                if combo(ui, "kind", p, 0, &[(0, "Item"), (1, "Weapon"), (2, "Armor")]) {
                    seti(p, 1, 1);
                }
            });
            let kind = [Kind::Item, Kind::Weapon, Kind::Armor][geti(p, 0).clamp(0, 2) as usize];
            row(ui, "", |ui| name_field(ui, "goods", env, kind, p, 1));
            row(ui, "Price", |ui| {
                radio(ui, p, 2, &[(0, "Standard"), (1, "Specify")]);
                if geti(p, 2) == 1 {
                    int_field(ui, p, 3, 0..=9_999_999);
                }
            });
            row(ui, "", |ui| bool_field(ui, p, 4, "Purchase only"));
            row(ui, "", |ui| {
                ui.weak("Further goods (the lines below the header) are kept as they are.");
            });
        }),
        311 | 312 => grid(ui, "hp", |ui| {
            actor_target(ui, env, p);
            row(ui, "Operation", |ui| {
                radio(ui, p, 2, &[(0, "Increase"), (1, "Decrease")]);
            });
            row(ui, "Operand", |ui| operand(ui, env, p, 3, 4, 9999));
            if code == 311 {
                row(ui, "", |ui| bool_field(ui, p, 5, "Allow knockout"));
            }
        }),
        313 => grid(ui, "state", |ui| {
            actor_target(ui, env, p);
            row(ui, "Operation", |ui| {
                radio(ui, p, 2, &[(0, "Add"), (1, "Remove")]);
            });
            row(ui, "State", |ui| name_field(ui, "state", env, Kind::State, p, 3));
        }),
        314 => grid(ui, "recover", |ui| actor_target(ui, env, p)),
        _ => generic(ui, p),
    }
}

fn choices_form(ui: &mut Ui, d: &mut Dialog) {
    ui.label("Choices (each keeps its branch's commands)");
    let mut remove = None;
    let mut swap = None;
    let n = d.choices.len();
    egui::Grid::new("choices").num_columns(4).spacing([6.0, 6.0]).show(ui, |ui| {
        for (k, (orig, text)) in d.choices.iter_mut().enumerate() {
            ui.label(format!("{}", k + 1));
            ui.add_sized([260.0, ui.spacing().interact_size.y], egui::TextEdit::singleline(text));
            ui.horizontal(|ui| {
                if ui.add_enabled(k > 0, egui::Button::new("⏶").small()).clicked() {
                    swap = Some(k - 1);
                }
                if ui.add_enabled(k + 1 < n, egui::Button::new("⏷").small()).clicked() {
                    swap = Some(k);
                }
                if ui.add_enabled(n > 1, egui::Button::new("✖").small()).on_hover_text("Remove (and its branch)").clicked() {
                    remove = Some(k);
                }
            });
            ui.weak(if orig.is_some() { "" } else { "new" });
            ui.end_row();
        }
    });
    if let Some(k) = swap {
        d.choices.swap(k, k + 1);
    }
    if let Some(k) = remove {
        d.choices.remove(k);
    }
    if ui.button("Add choice").clicked() {
        d.choices.push((None, String::new()));
    }
    if d.choices.len() > 4 {
        ui.colored_label(ui.visuals().warn_fg_color, "RPG Maker shows at most 4 choices.");
    }
    let p = &mut d.params;
    let n = d.choices.len() as i64;
    if geti(p, 1) > n && geti(p, 1) != cmdedit::CANCEL_BRANCH {
        seti(p, 1, 0);
    }
    let names: Vec<String> = d.choices.iter().enumerate().map(|(k, (_, t))| format!("Choice {}: {t}", k + 1)).collect();
    let mut opts: Vec<(i64, &str)> = vec![(0, "Disallow")];
    opts.extend(names.iter().enumerate().map(|(k, s)| (k as i64 + 1, s.as_str())));
    opts.push((cmdedit::CANCEL_BRANCH, "Branch (When Cancel)"));
    ui.horizontal(|ui| {
        ui.label("When cancelled");
        combo(ui, "cancel", p, 1, &opts);
    });
    // Keep the head's choice names in step for the generic view.
    ensure(p, 2);
    p[0] = Value::Array(d.choices.iter().map(|(_, t)| Value::Str(t.clone().into_bytes())).collect());
}

fn variables_form(ui: &mut Ui, p: &mut Vec<Value>, env: &Env) {
    grid(ui, "var", |ui| {
        row(ui, "Variable", |ui| {
            ui.vertical(|ui| id_range(ui, env, p, Kind::Variable));
        });
        row(ui, "Operation", |ui| {
            radio(ui, p, 2, &[(0, "Set"), (1, "Add"), (2, "Sub"), (3, "Mul"), (4, "Div"), (5, "Mod")]);
        });
        row(ui, "Operand", |ui| {
            let before = geti(p, 3);
            if radio(ui, p, 3, &[(0, "Constant"), (1, "Variable"), (2, "Random"), (3, "Game Data"), (4, "Script")]) {
                let t = geti(p, 3);
                if t != before {
                    p.truncate(4);
                    match t {
                        0 => p.push(Value::Int(0)),
                        1 => p.push(Value::Int(1)),
                        2 => p.extend([Value::Int(0), Value::Int(0)]),
                        3 => p.extend([Value::Int(7), Value::Int(2), Value::Int(0)]),
                        _ => p.push(Value::Str(Vec::new())),
                    }
                }
            }
        });
        match geti(p, 3) {
            0 => row(ui, "", |ui| int_field(ui, p, 4, -99_999_999..=99_999_999)),
            1 => row(ui, "", |ui| name_field(ui, "operand-var", env, Kind::Variable, p, 4)),
            2 => row(ui, "", |ui| {
                int_field(ui, p, 4, -99_999_999..=99_999_999);
                ui.label("to");
                int_field(ui, p, 5, -99_999_999..=99_999_999);
            }),
            3 => row(ui, "", |ui| {
                ui.label("type");
                int_field(ui, p, 4, 0..=7);
                ui.label("a");
                int_field(ui, p, 5, -1..=9999);
                ui.label("b");
                int_field(ui, p, 6, 0..=99);
                ui.weak(cmdtext::describe(122, p, &env.cx()).split_once(" = ").map_or(String::new(), |(_, r)| r.to_string()));
            }),
            _ => row(ui, "", |ui| {
                let mut s = gets(p, 4);
                if ui.add(egui::TextEdit::singleline(&mut s).code_editor().desired_width(300.0)).changed() {
                    sets(p, 4, s);
                }
            }),
        }
    });
}

const BRANCH_TYPES: [(i64, &str); 14] = [
    (0, "Switch"),
    (1, "Variable"),
    (2, "Self Switch"),
    (3, "Timer"),
    (4, "Actor"),
    (5, "Enemy"),
    (6, "Character"),
    (7, "Gold"),
    (8, "Item"),
    (9, "Weapon"),
    (10, "Armor"),
    (11, "Button"),
    (12, "Script"),
    (13, "Vehicle"),
];

fn branch_defaults(t: i64) -> Vec<Value> {
    use Value::{Bool as B, Int as I};
    match t {
        0 => vec![I(0), I(1), I(0)],
        1 => vec![I(1), I(1), I(0), I(0), I(0)],
        2 => vec![I(2), Value::Str(b"A".to_vec()), I(0)],
        3 => vec![I(3), I(0), I(0)],
        4 => vec![I(4), I(1), I(0)],
        5 => vec![I(5), I(0), I(0)],
        6 => vec![I(6), I(-1), I(2)],
        7 => vec![I(7), I(0), I(0)],
        8 => vec![I(8), I(1)],
        9 | 10 => vec![I(t), I(1), B(false)],
        11 => vec![I(11), I(13)],
        12 => vec![I(12), Value::Str(Vec::new())],
        _ => vec![I(13), I(0)],
    }
}

fn branch_form(ui: &mut Ui, p: &mut Vec<Value>, has_else: &mut bool, env: &Env) {
    grid(ui, "branch", |ui| {
        row(ui, "Condition", |ui| {
            let before = geti(p, 0);
            if combo(ui, "type", p, 0, &BRANCH_TYPES) && geti(p, 0) != before {
                *p = branch_defaults(geti(p, 0));
            }
        });
        match geti(p, 0) {
            0 => {
                row(ui, "Switch", |ui| name_field(ui, "sw", env, Kind::Switch, p, 1));
                row(ui, "is", |ui| {
                    radio(ui, p, 2, &[(0, "ON"), (1, "OFF")]);
                });
            }
            1 => {
                row(ui, "Variable", |ui| name_field(ui, "var", env, Kind::Variable, p, 1));
                row(ui, "Compare", |ui| {
                    combo(ui, "op", p, 4, &[(0, "== equal to"), (1, ">= at least"), (2, "<= at most"), (3, "> greater than"), (4, "< less than"), (5, "!= not equal")]);
                });
                row(ui, "With", |ui| {
                    if radio(ui, p, 2, &[(0, "Constant"), (1, "Variable")]) {
                        seti(p, 3, if geti(p, 2) == 0 { 0 } else { 1 });
                    }
                });
                row(ui, "", |ui| {
                    if geti(p, 2) == 0 {
                        int_field(ui, p, 3, -99_999_999..=99_999_999);
                    } else {
                        name_field(ui, "var2", env, Kind::Variable, p, 3);
                    }
                });
            }
            2 => {
                row(ui, "Self Switch", |ui| {
                    let mut s = gets(p, 1);
                    for l in ["A", "B", "C", "D"] {
                        if ui.radio_value(&mut s, l.to_string(), l).changed() {
                            sets(p, 1, s.clone());
                        }
                    }
                });
                row(ui, "is", |ui| {
                    radio(ui, p, 2, &[(0, "ON"), (1, "OFF")]);
                });
            }
            3 => {
                row(ui, "Timer", |ui| {
                    radio(ui, p, 2, &[(0, ">= at least"), (1, "<= at most")]);
                });
                row(ui, "Time", |ui| {
                    let t = geti(p, 1);
                    let (mut m, mut s) = (t / 60, t % 60);
                    let a = ui.add(egui::DragValue::new(&mut m).range(0..=99).suffix(" min")).changed();
                    let b = ui.add(egui::DragValue::new(&mut s).range(0..=59).suffix(" sec")).changed();
                    if a || b {
                        seti(p, 1, m * 60 + s);
                    }
                });
            }
            4 => {
                row(ui, "Actor", |ui| name_field(ui, "actor", env, Kind::Actor, p, 1));
                row(ui, "Test", |ui| {
                    let before = geti(p, 2);
                    if combo(ui, "atest", p, 2, &[(0, "In the party"), (1, "Name"), (2, "Class"), (3, "Skill"), (4, "Weapon"), (5, "Armor"), (6, "State")])
                        && geti(p, 2) != before
                    {
                        p.truncate(3);
                        match geti(p, 2) {
                            0 => {}
                            1 => p.push(Value::Str(Vec::new())),
                            _ => p.push(Value::Int(1)),
                        }
                    }
                });
                let sub = [None, None, Some(Kind::Class), Some(Kind::Skill), Some(Kind::Weapon), Some(Kind::Armor), Some(Kind::State)];
                match geti(p, 2) {
                    1 => row(ui, "Name", |ui| {
                        let mut s = gets(p, 3);
                        if ui.text_edit_singleline(&mut s).changed() {
                            sets(p, 3, s);
                        }
                    }),
                    k => {
                        if let Some(Some(kind)) = sub.get(k as usize) {
                            row(ui, kind.word(), |ui| name_field(ui, "asub", env, *kind, p, 3));
                        }
                    }
                }
            }
            5 => {
                row(ui, "Enemy", |ui| {
                    int_field(ui, p, 1, 0..=7);
                    ui.weak("troop index from 0");
                });
                row(ui, "Test", |ui| {
                    radio(ui, p, 2, &[(0, "Appeared"), (1, "State")]);
                });
                if geti(p, 2) == 1 {
                    row(ui, "State", |ui| name_field(ui, "estate", env, Kind::State, p, 3));
                }
            }
            6 => {
                row(ui, "Character", |ui| {
                    int_field(ui, p, 1, -1..=999);
                    ui.weak("-1 player, 0 this event");
                });
                row(ui, "Facing", |ui| {
                    combo(ui, "face", p, 2, &DIRS[1..]);
                });
            }
            7 => {
                row(ui, "Gold", |ui| int_field(ui, p, 1, 0..=99_999_999));
                row(ui, "Compare", |ui| {
                    radio(ui, p, 2, &[(0, ">= at least"), (1, "<= at most"), (2, "< less than")]);
                });
            }
            8 => row(ui, "Item", |ui| name_field(ui, "item", env, Kind::Item, p, 1)),
            9 | 10 => {
                let kind = if geti(p, 0) == 9 { Kind::Weapon } else { Kind::Armor };
                row(ui, kind.word(), |ui| name_field(ui, "warm", env, kind, p, 1));
                row(ui, "", |ui| bool_field(ui, p, 2, "Include equipment"));
            }
            11 => row(ui, "Button", |ui| {
                combo(ui, "btn", p, 1, &[(2, "Down"), (4, "Left"), (6, "Right"), (8, "Up"), (11, "A"), (12, "B"), (13, "C"), (14, "X"), (15, "Y"), (16, "Z"), (17, "L"), (18, "R")]);
            }),
            12 => row(ui, "Script", |ui| {
                let mut s = gets(p, 1);
                if ui.add(egui::TextEdit::singleline(&mut s).code_editor().desired_width(320.0)).changed() {
                    sets(p, 1, s);
                }
            }),
            _ => row(ui, "Vehicle", |ui| {
                radio(ui, p, 1, &[(0, "Boat"), (1, "Ship"), (2, "Airship")]);
            }),
        }
        row(ui, "", |ui| {
            ui.checkbox(has_else, "Set handling when the condition does not apply (Else)");
        });
    });
}

/// One row per parameter: ints, floats, booleans and strings are editable;
/// nested values are shown read-only and kept as they are.
fn generic(ui: &mut Ui, p: &mut [Value]) {
    if p.is_empty() {
        ui.weak("This command has no parameters.");
        return;
    }
    egui::Grid::new("generic").num_columns(3).striped(true).spacing([12.0, 6.0]).show(ui, |ui| {
        for (k, v) in p.iter_mut().enumerate() {
            ui.monospace(format!("[{k}]"));
            let kind = match v {
                Value::Int(_) => "int",
                Value::Float(_) => "float",
                Value::Bool(_) => "bool",
                Value::Str(_) => "string",
                Value::Symbol(_) => "symbol",
                Value::Nil => "nil",
                Value::Array(_) => "array",
                Value::Hash(_) => "hash",
                Value::Object { .. } => "object",
                Value::UserData { .. } => "data",
                Value::BigInt { .. } => "bigint",
                Value::Class(_) => "class",
            };
            ui.weak(kind);
            match v {
                Value::Int(i) => {
                    ui.add(egui::DragValue::new(i));
                }
                Value::Float(f) => {
                    ui.add(egui::DragValue::new(f).speed(0.1));
                }
                Value::Bool(b) => {
                    ui.checkbox(b, "");
                }
                Value::Str(bytes) => {
                    let mut s = String::from_utf8_lossy(bytes).into_owned();
                    let r = if s.contains('\n') {
                        ui.add(egui::TextEdit::multiline(&mut s).desired_width(300.0))
                    } else {
                        ui.add(egui::TextEdit::singleline(&mut s).desired_width(300.0))
                    };
                    if r.changed() {
                        *bytes = s.into_bytes();
                    }
                }
                Value::Symbol(s) => {
                    ui.add(egui::TextEdit::singleline(s).desired_width(200.0));
                }
                other => {
                    ui.add(egui::Label::new(RichText::new(commands::brief(other, 70)).monospace()).truncate());
                }
            }
            ui.end_row();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assets_by_folder() {
        let a = Assets::from_paths(
            ["Audio/SE/Bell.ogg", "Audio/se/bell2.wav", "Audio/BGM/Theme.ogg", "Graphics/Faces/Hero.png", "Audio/SE/Bell.ogg", "Data/Map001.rvdata2"].into_iter(),
        );
        assert_eq!(a.se, vec!["Bell", "bell2"]);
        assert_eq!(a.bgm, vec!["Theme"]);
        assert_eq!(a.faces, vec!["Hero"]);
        assert!(a.me.is_empty());
        assert_eq!(a.for_class("RPG::BGM"), &["Theme".to_string()]);
    }

    #[test]
    fn dialogs_round_trip_without_changes() {
        use crate::cmdedit::cmd;
        let s = |t: &str| Value::Str(t.as_bytes().to_vec());
        let list = vec![
            cmd(101, 0, vec![s(""), Value::Int(0), Value::Int(0), Value::Int(2)]),
            cmd(401, 0, vec![s("one")]),
            cmd(401, 0, vec![s("two")]),
            cmd(127, 0, vec![Value::Int(1), Value::Int(0), Value::Int(0), Value::Int(1)]),
            cmd(102, 0, vec![Value::Array(vec![s("a"), s("b")]), Value::Int(2)]),
            cmd(402, 0, vec![Value::Int(0), s("a")]),
            cmd(0, 1, vec![]),
            cmd(402, 0, vec![Value::Int(1), s("b")]),
            cmd(0, 1, vec![]),
            cmd(404, 0, vec![]),
            cmd(0, 0, vec![]),
        ];
        for start in [0, 3, 4] {
            let d = open_dialog(&list, start, 1, 1, 0);
            assert_eq!(d.change(), d.orig);
            let mut l = list.clone();
            let r = cmdedit::apply(&mut l, start, &d.change());
            assert_eq!(r, (start, cmdedit::unit_end(&list, start)));
            cmdedit::validate(&l).unwrap();
            if start != 3 {
                assert_eq!(l, list, "unchanged dialog of {start} rewrites nothing");
            }
        }
        let d = open_dialog(&list, 0, 1, 1, 0);
        assert_eq!(d.text, "one\ntwo");
        let d = open_dialog(&list, 3, 1, 1, 0);
        assert_eq!(d.params.len(), 5, "short parameter lists are filled to the form's shape");
        let d = open_dialog(&list, 4, 1, 1, 0);
        assert_eq!(d.choices, vec![(Some(0), "a".to_string()), (Some(1), "b".to_string())]);
    }

    #[test]
    fn every_insertable_command_builds_a_valid_unit() {
        for tab in TABS {
            for (_, codes) in tab {
                for &code in *codes {
                    let d = new_dialog(Place { map: 1, event: 1, page: 0, at: 0, indent: 0 }, code);
                    let mut l = vec![cmdedit::cmd(0, 0, vec![])];
                    let r = cmdedit::insert_new(&mut l, 0, 0, code, &d.change()).unwrap();
                    cmdedit::validate(&l).unwrap_or_else(|e| panic!("{code}: {e}"));
                    assert_eq!(cmdedit::code(&l[0]), code);
                    assert_eq!(r.1, l.len() - 2);
                    let db = Db::default();
                    let text = cmdtext::describe(code, cmdedit::params(&l[0]), &Ctx { db: &db, tr: None });
                    assert!(!text.is_empty(), "{code}");
                }
            }
        }
    }
}
