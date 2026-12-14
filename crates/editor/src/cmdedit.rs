//! Pure operations on an event page's command list (`@list`, an array of
//! `RPG::EventCommand`), keeping the shape RPG Maker writes:
//!
//! * every list ends with a code-0 line at indent 0;
//! * a block (Conditional Branch 111, Show Choices 102, Loop 112, Battle
//!   Processing 301 with outcome branches) keeps its branch lines
//!   (411 / 402 / 403 / 601-603) and its closer (412 / 404 / 413 / 604) at
//!   its own indent, and each body is one level deeper and ends with its own
//!   code-0 line;
//! * continuation lines (401 after Show Text, 408 after Comment, 655 after
//!   Script, 505 after Set Move Route, 405, 605) follow their head.
//!
//! Selections are whole *units*: a command with its continuation lines, or
//! a block from its opener through its closer. Everything here works on
//! plain `Vec<Value>` so it can be tested without a window.

use rgx_formats::marshal::Value;

pub fn cmd(code: i64, indent: i64, params: Vec<Value>) -> Value {
    Value::Object {
        class: "RPG::EventCommand".into(),
        ivars: vec![
            ("@code".into(), Value::Int(code)),
            ("@indent".into(), Value::Int(indent)),
            ("@parameters".into(), Value::Array(params)),
        ],
    }
}

pub fn code(c: &Value) -> i64 {
    c.ivar("@code").and_then(Value::as_int).unwrap_or(-1)
}

pub fn indent(c: &Value) -> i64 {
    c.ivar("@indent").and_then(Value::as_int).unwrap_or(0)
}

pub fn params(c: &Value) -> &[Value] {
    c.ivar("@parameters").and_then(Value::as_array).unwrap_or(&[])
}

fn set_indent(c: &mut Value, i: i64) {
    c.set_ivar("@indent", Value::Int(i));
}

fn set_params(c: &mut Value, p: Vec<Value>) {
    c.set_ivar("@parameters", Value::Array(p));
}

/// The continuation code that follows a head command, if it has one.
pub fn continuation(head: i64) -> Option<i64> {
    Some(match head {
        101 => 401,
        105 => 405,
        108 => 408,
        205 => 505,
        302 => 605,
        355 => 655,
        _ => return None,
    })
}

/// The head a continuation code belongs to.
pub fn continues(code: i64) -> Option<i64> {
    Some(match code {
        401 => 101,
        405 => 105,
        408 => 108,
        505 => 205,
        605 => 302,
        655 => 355,
        _ => return None,
    })
}

/// Commands that may own branches and bodies.
pub fn is_opener(code: i64) -> bool {
    matches!(code, 102 | 111 | 112 | 301)
}

/// Lines at a block's own indent that start a body.
pub fn is_branch(code: i64) -> bool {
    matches!(code, 402 | 403 | 411 | 601 | 602 | 603)
}

/// Lines that close a block.
pub fn is_closer(code: i64) -> bool {
    matches!(code, 404 | 412 | 413 | 604)
}

/// What a line is to selection and insertion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Starts a unit (a command, or a block opener).
    Head,
    /// Belongs to the unit starting at this index (continuation, branch or
    /// closer line).
    Part(usize),
    /// A code-0 line ending a body (or the whole list).
    End,
}

pub fn role(list: &[Value], i: usize) -> Role {
    let Some(line) = list.get(i) else { return Role::End };
    let c = code(line);
    if c == 0 {
        return Role::End;
    }
    if let Some(head) = continues(c) {
        let mut k = i;
        while k > 0 && code(&list[k - 1]) == c {
            k -= 1;
        }
        return match k.checked_sub(1) {
            Some(h) if code(&list[h]) == head => Role::Part(h),
            _ => Role::Head,
        };
    }
    if is_branch(c) || is_closer(c) {
        let d = indent(line);
        for k in (0..i).rev() {
            let l = &list[k];
            let ld = indent(l);
            if ld > d {
                continue;
            }
            if ld < d {
                break;
            }
            let lc = code(l);
            if is_opener(lc) {
                return Role::Part(k);
            }
            if !is_branch(lc) {
                break;
            }
        }
    }
    Role::Head
}

/// Last line (inclusive) of the unit that starts at `i`.
pub fn unit_end(list: &[Value], i: usize) -> usize {
    let Some(head) = list.get(i) else { return i };
    let (c, d) = (code(head), indent(head));
    let mut j = i;
    if let Some(k) = continuation(c) {
        while j + 1 < list.len() && code(&list[j + 1]) == k {
            j += 1;
        }
        return j;
    }
    if !is_opener(c) {
        return i;
    }
    while j + 1 < list.len() {
        let n = &list[j + 1];
        let (nc, nd) = (code(n), indent(n));
        if nd > d {
            j += 1;
        } else if nd == d && (is_branch(nc) || is_closer(nc)) {
            j += 1;
            if is_closer(nc) {
                break;
            }
        } else {
            break;
        }
    }
    j
}

/// The opener of the block whose body holds line `i`.
pub fn enclosing(list: &[Value], i: usize) -> Option<usize> {
    let d = indent(list.get(i)?);
    let k = (0..i).rev().find(|&k| indent(&list[k]) < d)?;
    if is_opener(code(&list[k])) {
        return Some(k);
    }
    match role(list, k) {
        Role::Part(o) => Some(o),
        _ => None,
    }
}

/// The smallest run of whole units at one level covering lines `a..=b`.
/// None when the lines are only body ends (an insertion point, not
/// commands).
pub fn selection(list: &[Value], a: usize, b: usize) -> Option<(usize, usize)> {
    if list.is_empty() {
        return None;
    }
    let last = list.len() - 1;
    let (mut s, mut e) = (a.min(b).min(last), a.max(b).min(last));
    while e > s && code(&list[e]) == 0 {
        e -= 1;
    }
    while s < e && code(&list[s]) == 0 {
        s += 1;
    }
    if code(&list[s]) == 0 {
        return None;
    }
    loop {
        let (mut ns, mut ne) = (s, e);
        for i in s..=e {
            let start = match role(list, i) {
                Role::Head => i,
                Role::Part(o) => o,
                Role::End => enclosing(list, i)?,
            };
            ns = ns.min(start);
            ne = ne.max(unit_end(list, start));
        }
        if (ns, ne) == (s, e) {
            return Some((s, e));
        }
        (s, e) = (ns, ne);
    }
}

/// Whether a unit may be placed just before line `p`, and at which indent.
pub fn slot(list: &[Value], p: usize) -> Option<i64> {
    let line = list.get(p)?;
    match role(list, p) {
        Role::Head | Role::End => Some(indent(line)),
        Role::Part(_) => None,
    }
}

/// Where new commands go when line `line` is the cursor: before a command
/// or a body end, into the body after a branch line, and after the block
/// for a closer or a continuation line.
pub fn insert_point(list: &[Value], line: usize) -> (usize, i64) {
    if list.is_empty() {
        return (0, 0);
    }
    let line = line.min(list.len() - 1);
    match role(list, line) {
        Role::Head | Role::End => (line, indent(&list[line])),
        Role::Part(owner) => {
            if is_branch(code(&list[line])) {
                (line + 1, indent(&list[line]) + 1)
            } else {
                (unit_end(list, owner) + 1, indent(&list[owner]))
            }
        }
    }
}

/// The lines of a selection, with indents made relative to its first line.
pub fn copy(list: &[Value], (s, e): (usize, usize)) -> Vec<Value> {
    let base = indent(&list[s]);
    list[s..=e]
        .iter()
        .map(|c| {
            let mut c = c.clone();
            let d = indent(&c) - base;
            set_indent(&mut c, d);
            c
        })
        .collect()
}

pub fn delete(list: &mut Vec<Value>, (s, e): (usize, usize)) -> Vec<Value> {
    let out = copy(list, (s, e));
    list.drain(s..=e);
    out
}

/// Inserts copied lines before line `at`, re-indented to `ind`. Returns
/// the inserted range.
pub fn paste(list: &mut Vec<Value>, at: usize, ind: i64, clip: &[Value]) -> Option<(usize, usize)> {
    if clip.is_empty() || at > list.len() {
        return None;
    }
    let base = clip.iter().map(indent).min().unwrap_or(0);
    let lines: Vec<Value> = clip
        .iter()
        .map(|c| {
            let mut c = c.clone();
            let d = indent(&c) - base + ind;
            set_indent(&mut c, d);
            c
        })
        .collect();
    list.splice(at..at, lines);
    Some((at, at + clip.len() - 1))
}

/// Pastes at the insertion point of cursor line `line`.
pub fn paste_at_cursor(list: &mut Vec<Value>, line: usize, clip: &[Value]) -> Option<(usize, usize)> {
    let (at, ind) = insert_point(list, line);
    paste(list, at, ind, clip)
}

/// Moves a selection one slot up or down, entering and leaving bodies the
/// way the cursor would. Returns the new range, or None at either end.
pub fn move_unit(list: &mut Vec<Value>, (s, e): (usize, usize), up: bool) -> Option<(usize, usize)> {
    let clip = copy(list, (s, e));
    let mut rest = list.clone();
    rest.drain(s..=e);
    let target = if up {
        (0..s).rev().find(|&p| slot(&rest, p).is_some())?
    } else {
        (s + 1..rest.len()).find(|&p| slot(&rest, p).is_some())?
    };
    let ind = slot(&rest, target)?;
    let r = paste(&mut rest, target, ind, &clip)?;
    *list = rest;
    Some(r)
}

/// Copies a selection to just after itself.
pub fn duplicate(list: &mut Vec<Value>, (s, e): (usize, usize)) -> Option<(usize, usize)> {
    let clip = copy(list, (s, e));
    let ind = indent(&list[s]);
    paste(list, e + 1, ind, &clip)
}

/// Checks the shape described in the module notes.
pub fn validate(list: &[Value]) -> Result<(), String> {
    if list.is_empty() {
        return Err("empty list (no terminator)".into());
    }
    let end = body(list, 0, 0)?;
    if end != list.len() {
        return Err(format!("{} lines after the final terminator", list.len() - end));
    }
    Ok(())
}

fn expect(list: &[Value], i: usize, want: &[i64], d: i64) -> Result<i64, String> {
    let line = list.get(i).ok_or_else(|| format!("list ends where {want:?} was expected"))?;
    let c = code(line);
    if !want.contains(&c) || indent(line) != d {
        return Err(format!("line {i}: code {c} indent {}, expected {want:?} at indent {d}", indent(line)));
    }
    Ok(c)
}

/// Reads a body at indent `d` from `i`; returns the index after its code-0 line.
fn body(list: &[Value], mut i: usize, d: i64) -> Result<usize, String> {
    loop {
        let line = list.get(i).ok_or_else(|| format!("body at indent {d} has no terminator"))?;
        let (c, ci) = (code(line), indent(line));
        if ci != d {
            return Err(format!("line {i}: code {c} has indent {ci}, expected {d}"));
        }
        let at = |k: usize, want: i64| list.get(k).is_some_and(|l| code(l) == want && indent(l) == d);
        match c {
            0 => return Ok(i + 1),
            111 => {
                i = body(list, i + 1, d + 1)?;
                if at(i, 411) {
                    i = body(list, i + 1, d + 1)?;
                }
                expect(list, i, &[412], d)?;
                i += 1;
            }
            102 => {
                i += 1;
                while at(i, 402) || at(i, 403) {
                    i = body(list, i + 1, d + 1)?;
                }
                expect(list, i, &[404], d)?;
                i += 1;
            }
            112 => {
                i = body(list, i + 1, d + 1)?;
                expect(list, i, &[413], d)?;
                i += 1;
            }
            301 => {
                i += 1;
                if at(i, 601) || at(i, 602) || at(i, 603) {
                    while at(i, 601) || at(i, 602) || at(i, 603) {
                        i = body(list, i + 1, d + 1)?;
                    }
                    expect(list, i, &[604], d)?;
                    i += 1;
                }
            }
            c if continues(c).is_some() => return Err(format!("line {i}: continuation {c} without its head")),
            c if is_branch(c) || is_closer(c) => return Err(format!("line {i}: stray block line {c}")),
            _ => {
                i += 1;
                if let Some(k) = continuation(c) {
                    while list.get(i).is_some_and(|l| code(l) == k) {
                        if indent(&list[i]) != d {
                            return Err(format!("line {i}: continuation at indent {}, head at {d}", indent(&list[i])));
                        }
                        i += 1;
                    }
                }
            }
        }
    }
}

// ---- building and rewriting units

/// Branch lines of the block at `start` with their bodies: (header index,
/// body lines including the body's code-0 line).
fn bodies(list: &[Value], start: usize) -> Vec<(usize, Vec<Value>)> {
    let d = indent(&list[start]);
    let end = unit_end(list, start);
    let headers: Vec<usize> =
        (start + 1..=end).filter(|&k| indent(&list[k]) == d && is_branch(code(&list[k]))).collect();
    headers
        .iter()
        .map(|&h| {
            let stop = (h + 1..=end).find(|&k| indent(&list[k]) <= d).unwrap_or(end);
            (h, list[h + 1..stop].to_vec())
        })
        .collect()
}

fn empty_body(d: i64) -> Vec<Value> {
    vec![cmd(0, d + 1, vec![])]
}

/// One row of a Show Choices edit: which old choice it was (to keep that
/// branch's body), and its text.
pub type ChoiceRow = (Option<usize>, String);

/// The cancel type meaning "its own branch" (`When Cancel`).
pub const CANCEL_BRANCH: i64 = 5;

/// Rewrites a Show Choices block: new choices and cancel type, keeping the
/// body of every surviving choice (and of the cancel branch).
pub fn set_choices(list: &mut Vec<Value>, start: usize, rows: &[ChoiceRow], cancel: i64) -> (usize, usize) {
    let d = indent(&list[start]);
    let end = unit_end(list, start);
    let mut old: Vec<(i64, Vec<Value>)> = Vec::new();
    let mut cancel_body = None;
    for (h, b) in bodies(list, start) {
        match code(&list[h]) {
            402 => old.push((params(&list[h]).first().and_then(Value::as_int).unwrap_or(-1), b)),
            403 => cancel_body = Some(b),
            _ => {}
        }
    }
    let mut head = list[start].clone();
    let mut p = params(&head).to_vec();
    let texts: Vec<Value> = rows.iter().map(|(_, t)| Value::Str(t.clone().into_bytes())).collect();
    if p.is_empty() {
        p.push(Value::Nil);
    }
    p[0] = Value::Array(texts);
    if p.len() < 2 {
        p.push(Value::Int(0));
    }
    p[1] = Value::Int(cancel);
    set_params(&mut head, p);
    let mut out = vec![head];
    for (k, (orig, text)) in rows.iter().enumerate() {
        out.push(cmd(402, d, vec![Value::Int(k as i64), Value::Str(text.clone().into_bytes())]));
        let body = orig.and_then(|o| old.iter().find(|(i, _)| *i == o as i64)).map(|(_, b)| b.clone());
        out.extend(body.unwrap_or_else(|| empty_body(d)));
    }
    if cancel == CANCEL_BRANCH {
        out.push(cmd(403, d, vec![]));
        out.extend(cancel_body.unwrap_or_else(|| empty_body(d)));
    }
    out.push(cmd(404, d, vec![]));
    let n = out.len();
    list.splice(start..=end, out);
    (start, start + n - 1)
}

/// Adds or removes the Else branch of a Conditional Branch.
pub fn set_else(list: &mut Vec<Value>, start: usize, on: bool) -> (usize, usize) {
    let d = indent(&list[start]);
    let end = unit_end(list, start);
    let else_at = (start + 1..=end).find(|&k| indent(&list[k]) == d && code(&list[k]) == 411);
    match (else_at, on) {
        (None, true) if code(&list[end]) == 412 => {
            list.splice(end..end, [cmd(411, d, vec![]), cmd(0, d + 1, vec![])]);
        }
        (Some(k), false) => {
            list.drain(k..end);
        }
        _ => {}
    }
    (start, unit_end(list, start))
}

/// Rebuilds Battle Processing's outcome branches for its escape and lose
/// flags, keeping existing branch bodies.
pub fn set_battle_branches(list: &mut Vec<Value>, start: usize, escape: bool, lose: bool) -> (usize, usize) {
    let d = indent(&list[start]);
    let end = unit_end(list, start);
    let old: Vec<(i64, Vec<Value>)> = bodies(list, start).into_iter().map(|(h, b)| (code(&list[h]), b)).collect();
    let take = |c: i64| old.iter().find(|(k, _)| *k == c).map(|(_, b)| b.clone()).unwrap_or_else(|| empty_body(d));
    let mut out = vec![list[start].clone()];
    if escape || lose {
        out.push(cmd(601, d, vec![]));
        out.extend(take(601));
        if escape {
            out.push(cmd(602, d, vec![]));
            out.extend(take(602));
        }
        if lose {
            out.push(cmd(603, d, vec![]));
            out.extend(take(603));
        }
        out.push(cmd(604, d, vec![]));
    }
    let n = out.len();
    list.splice(start..=end, out);
    (start, start + n - 1)
}

/// Rewrites a text-carrying command (Show Text, Scrolling Text, Comment,
/// Script) from its head parameters and lines. For Comment and Script the
/// first line is the head's own parameter.
pub fn set_text(list: &mut Vec<Value>, start: usize, head_params: Vec<Value>, lines: &[String]) -> (usize, usize) {
    let d = indent(&list[start]);
    let c = code(&list[start]);
    let end = unit_end(list, start);
    let Some(k) = continuation(c) else { return (start, end) };
    let mut head = list[start].clone();
    let s = |t: &String| Value::Str(t.clone().into_bytes());
    let mut out = Vec::new();
    if matches!(c, 108 | 355) {
        let first = lines.first().cloned().unwrap_or_default();
        set_params(&mut head, vec![Value::Str(first.into_bytes())]);
        out.push(head);
        out.extend(lines.iter().skip(1).map(|t| cmd(k, d, vec![s(t)])));
    } else {
        set_params(&mut head, head_params);
        out.push(head);
        out.extend(lines.iter().map(|t| cmd(k, d, vec![s(t)])));
    }
    let n = out.len();
    list.splice(start..=end, out);
    (start, start + n - 1)
}

/// The text lines a text-carrying unit holds (see [`set_text`]).
pub fn text_lines(list: &[Value], start: usize) -> Vec<String> {
    let c = code(&list[start]);
    let end = unit_end(list, start);
    let s = |v: &Value| params(v).first().and_then(Value::as_bytes).map(|b| String::from_utf8_lossy(b).into_owned());
    let mut out = Vec::new();
    if matches!(c, 108 | 355) {
        out.push(s(&list[start]).unwrap_or_default());
    }
    out.extend(list[start + 1..=end].iter().map(|l| s(l).unwrap_or_default()));
    out
}

/// A finished parameter edit, as the dialog hands it over.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Change {
    pub params: Vec<Value>,
    /// Text lines for Show Text, Scrolling Text, Comment and Script.
    pub text: Option<Vec<String>>,
    /// Show Choices rows.
    pub choices: Option<Vec<ChoiceRow>>,
    /// Conditional Branch: whether it has an Else branch.
    pub else_branch: Option<bool>,
}

fn flag(p: &[Value], i: usize) -> bool {
    matches!(p.get(i), Some(Value::Bool(true)))
}

/// Applies a change to the unit at `start`; returns its new extent.
pub fn apply(list: &mut Vec<Value>, start: usize, ch: &Change) -> (usize, usize) {
    let c = code(&list[start]);
    if let (Some(text), true) = (&ch.text, continuation(c).is_some() && matches!(c, 101 | 105 | 108 | 355)) {
        return set_text(list, start, ch.params.clone(), text);
    }
    set_params(&mut list[start], ch.params.clone());
    match c {
        102 => {
            let rows = ch.choices.clone().unwrap_or_else(|| {
                let names = ch.params.first().and_then(Value::as_array).unwrap_or(&[]);
                names
                    .iter()
                    .enumerate()
                    .map(|(k, v)| (Some(k), String::from_utf8_lossy(v.as_bytes().unwrap_or(&[])).into_owned()))
                    .collect()
            });
            let cancel = ch.params.get(1).and_then(Value::as_int).unwrap_or(0);
            set_choices(list, start, &rows, cancel)
        }
        111 => match ch.else_branch {
            Some(on) => set_else(list, start, on),
            None => (start, unit_end(list, start)),
        },
        301 => set_battle_branches(list, start, flag(&ch.params, 2), flag(&ch.params, 3)),
        _ => (start, unit_end(list, start)),
    }
}

/// The smallest valid unit for a new command (at indent 0), before
/// [`apply`] fills it in.
pub fn skeleton(code: i64) -> Vec<Value> {
    match code {
        111 => vec![cmd(111, 0, vec![]), cmd(0, 1, vec![]), cmd(412, 0, vec![])],
        112 => vec![cmd(112, 0, vec![]), cmd(0, 1, vec![]), cmd(413, 0, vec![])],
        102 => vec![cmd(102, 0, vec![]), cmd(404, 0, vec![])],
        c => vec![cmd(c, 0, vec![])],
    }
}

/// Builds a new command from a change and inserts it before line `at` at
/// indent `ind`. Returns the inserted range.
pub fn insert_new(list: &mut Vec<Value>, at: usize, ind: i64, code: i64, ch: &Change) -> Option<(usize, usize)> {
    let mut tmp = skeleton(code);
    tmp.push(cmd(0, 0, vec![]));
    apply(&mut tmp, 0, ch);
    tmp.pop();
    paste(list, at, ind, &tmp)
}

/// Rough shape of the parameters the editor gives a new command.
pub fn default_params(code: i64) -> Vec<Value> {
    use Value::{Bool as B, Int as I};
    let s = |t: &str| Value::Str(t.as_bytes().to_vec());
    let audio = |class: &str| {
        Value::Object {
            class: class.into(),
            ivars: vec![("@name".into(), s("")), ("@volume".into(), I(if class == "RPG::SE" { 80 } else { 100 })), ("@pitch".into(), I(100))],
        }
    };
    let tone = |r: f64, g: f64, b: f64, x: f64| Value::UserData { class: "Tone".into(), data: [r, g, b, x].iter().flat_map(|v| v.to_le_bytes()).collect() };
    let color = |r: f64, g: f64, b: f64, a: f64| Value::UserData { class: "Color".into(), data: [r, g, b, a].iter().flat_map(|v| v.to_le_bytes()).collect() };
    match code {
        101 => vec![s(""), I(0), I(0), I(2)],
        102 => vec![Value::Array(vec![s("Yes"), s("No")]), I(2)],
        103 => vec![I(1), I(1)],
        104 => vec![I(1)],
        105 => vec![I(2), B(false)],
        108 | 118 | 119 | 355 => vec![s("")],
        111 => vec![I(0), I(1), I(0)],
        117 => vec![I(1)],
        121 => vec![I(1), I(1), I(0)],
        122 => vec![I(1), I(1), I(0), I(0), I(0)],
        123 => vec![s("A"), I(0)],
        124 => vec![I(0), I(60)],
        125 => vec![I(0), I(0), I(0)],
        126 => vec![I(1), I(0), I(0), I(1)],
        127 | 128 => vec![I(1), I(0), I(0), I(1), B(false)],
        129 => vec![I(1), I(0), I(0)],
        132 => vec![audio("RPG::BGM")],
        133 => vec![audio("RPG::ME")],
        134..=137 | 211 | 216 | 281 => vec![I(0)],
        138 => vec![tone(0.0, 0.0, 0.0, 0.0)],
        201 => vec![I(0), I(1), I(0), I(0), I(0), I(0)],
        202 => vec![I(0), I(0), I(1), I(0), I(0)],
        203 => vec![I(0), I(0), I(0), I(0), I(0)],
        204 => vec![I(2), I(1), I(4)],
        205 => vec![
            I(0),
            Value::Object {
                class: "RPG::MoveRoute".into(),
                ivars: vec![
                    ("@repeat".into(), B(false)),
                    ("@skippable".into(), B(false)),
                    ("@wait".into(), B(true)),
                    (
                        "@list".into(),
                        Value::Array(vec![Value::Object {
                            class: "RPG::MoveCommand".into(),
                            ivars: vec![("@code".into(), I(0)), ("@parameters".into(), Value::Array(vec![]))],
                        }]),
                    ),
                ],
            },
        ],
        212 | 213 => vec![I(0), I(1), B(false)],
        223 => vec![tone(0.0, 0.0, 0.0, 0.0), I(60), B(true)],
        224 => vec![color(255.0, 255.0, 255.0, 170.0), I(60), B(true)],
        225 => vec![I(5), I(5), I(60), B(true)],
        230 => vec![I(60)],
        231 => vec![I(1), s(""), I(0), I(0), I(0), I(0), I(100), I(100), I(255), I(0)],
        232 => vec![I(1), Value::Nil, I(0), I(0), I(0), I(0), I(100), I(100), I(255), I(0), I(60), B(true)],
        233 => vec![I(1), I(0)],
        234 => vec![I(1), tone(0.0, 0.0, 0.0, 0.0), I(60), B(true)],
        235 => vec![I(1)],
        236 => vec![Value::Symbol("none".into()), I(0), I(60), B(false)],
        241 => vec![audio("RPG::BGM")],
        245 => vec![audio("RPG::BGS")],
        249 => vec![audio("RPG::ME")],
        250 => vec![audio("RPG::SE")],
        242 | 246 => vec![I(10)],
        261 => vec![s("")],
        282 => vec![I(1)],
        283 => vec![s(""), s("")],
        284 => vec![s(""), B(false), B(false), I(0), I(0)],
        285 => vec![I(1), I(0), I(0), I(0), I(0)],
        301 => vec![I(0), I(1), B(false), B(false)],
        302 => vec![I(0), I(1), I(0), I(0), B(false)],
        303 => vec![I(1), I(8)],
        311 => vec![I(0), I(0), I(0), I(0), I(1), B(false)],
        312 => vec![I(0), I(0), I(0), I(0), I(1)],
        313 => vec![I(0), I(0), I(0), I(1)],
        314 => vec![I(0), I(0)],
        315 | 316 => vec![I(0), I(0), I(0), I(0), I(1), B(false)],
        317 => vec![I(0), I(1), I(0), I(0), I(0), I(1)],
        318 => vec![I(0), I(1), I(0), I(1)],
        319 => vec![I(1), I(0), I(0)],
        320 | 324 => vec![I(1), s("")],
        321 => vec![I(1), I(1)],
        322 => vec![I(1), s(""), I(0), s(""), I(0)],
        323 => vec![I(0), s(""), I(0)],
        331 => vec![I(-1), I(0), I(0), I(1), B(false)],
        332 => vec![I(-1), I(0), I(0), I(1)],
        333 => vec![I(-1), I(0), I(1)],
        334 | 335 => vec![I(0)],
        336 => vec![I(0), I(1)],
        337 => vec![I(-1), I(1)],
        339 => vec![I(0), I(0), I(1), I(-2)],
        _ => vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(t: &str) -> Value {
        Value::Str(t.as_bytes().to_vec())
    }

    /// Builds a list from (code, indent) pairs; params are a marker int so
    /// lines can be told apart.
    fn list(spec: &[(i64, i64)]) -> Vec<Value> {
        spec.iter().enumerate().map(|(k, &(c, d))| cmd(c, d, if c == 0 { vec![] } else { vec![Value::Int(k as i64)] })).collect()
    }

    fn shape(l: &[Value]) -> Vec<(i64, i64)> {
        l.iter().map(|c| (code(c), indent(c))).collect()
    }

    /// Wait, Branch(then: Wait, else: Text+2 lines), Choices(2: Wait / empty), Wait, end.
    fn sample() -> Vec<Value> {
        let mut l = sample_shape();
        set_params(&mut l[11], vec![Value::Int(0), s("a")]);
        set_params(&mut l[14], vec![Value::Int(1), s("b")]);
        l
    }

    fn sample_shape() -> Vec<Value> {
        list(&[
            (230, 0), // 0
            (111, 0), // 1
            (230, 1), // 2
            (0, 1),   // 3
            (411, 0), // 4
            (101, 1), // 5
            (401, 1), // 6
            (401, 1), // 7
            (0, 1),   // 8
            (412, 0), // 9
            (102, 0), // 10
            (402, 0), // 11
            (230, 1), // 12
            (0, 1),   // 13
            (402, 0), // 14
            (0, 1),   // 15
            (404, 0), // 16
            (230, 0), // 17
            (0, 0),   // 18
        ])
    }

    #[test]
    fn sample_is_valid_and_extents_are_blocks() {
        let l = sample();
        validate(&l).unwrap();
        assert_eq!(unit_end(&l, 0), 0);
        assert_eq!(unit_end(&l, 1), 9);
        assert_eq!(unit_end(&l, 5), 7);
        assert_eq!(unit_end(&l, 10), 16);
        assert_eq!(role(&l, 6), Role::Part(5));
        assert_eq!(role(&l, 4), Role::Part(1));
        assert_eq!(role(&l, 9), Role::Part(1));
        assert_eq!(role(&l, 14), Role::Part(10));
        assert_eq!(role(&l, 3), Role::End);
        assert_eq!(enclosing(&l, 3), Some(1));
        assert_eq!(enclosing(&l, 8), Some(1));
        assert_eq!(enclosing(&l, 15), Some(10));
        assert_eq!(enclosing(&l, 18), None);
    }

    #[test]
    fn validate_rejects_broken_shapes() {
        assert!(validate(&[]).is_err());
        assert!(validate(&list(&[(230, 0)])).is_err(), "no terminator");
        assert!(validate(&list(&[(111, 0), (0, 1), (0, 0)])).is_err(), "no 412");
        assert!(validate(&list(&[(111, 0), (230, 1), (412, 0), (0, 0)])).is_err(), "body lacks its 0");
        assert!(validate(&list(&[(401, 0), (0, 0)])).is_err(), "stray continuation");
        assert!(validate(&list(&[(230, 1), (0, 0)])).is_err(), "bad indent");
        assert!(validate(&list(&[(0, 0), (230, 0)])).is_err(), "after terminator");
        validate(&list(&[(301, 0), (230, 0), (0, 0)])).unwrap();
        validate(&list(&[(301, 0), (601, 0), (0, 1), (603, 0), (0, 1), (604, 0), (0, 0)])).unwrap();
        validate(&list(&[(112, 0), (113, 1), (0, 1), (413, 0), (0, 0)])).unwrap();
    }

    #[test]
    fn selection_takes_whole_units() {
        let l = sample();
        assert_eq!(selection(&l, 0, 0), Some((0, 0)));
        assert_eq!(selection(&l, 6, 6), Some((5, 7)), "text line selects its message");
        assert_eq!(selection(&l, 4, 4), Some((1, 9)), "else selects the branch");
        assert_eq!(selection(&l, 12, 12), Some((12, 12)));
        assert_eq!(selection(&l, 3, 3), None, "a body end is a position");
        assert_eq!(selection(&l, 18, 18), None);
        assert_eq!(selection(&l, 0, 2), Some((0, 9)), "range out of a body widens to the block");
        assert_eq!(selection(&l, 2, 3), Some((2, 2)), "trailing body end is dropped");
        assert_eq!(selection(&l, 2, 5), Some((1, 9)));
        assert_eq!(selection(&l, 16, 18), Some((10, 17)));
    }

    #[test]
    fn delete_keeps_terminators() {
        let mut l = sample();
        delete(&mut l, (1, 9));
        validate(&l).unwrap();
        assert_eq!(l.len(), 10);
        let mut l = sample();
        delete(&mut l, (12, 12));
        validate(&l).unwrap();
        assert_eq!(shape(&l[10..15]), vec![(102, 0), (402, 0), (0, 1), (402, 0), (0, 1)]);
        let mut l = sample();
        delete(&mut l, (5, 7));
        validate(&l).unwrap();
    }

    #[test]
    fn insert_points() {
        let l = sample();
        assert_eq!(insert_point(&l, 0), (0, 0));
        assert_eq!(insert_point(&l, 3), (3, 1), "before a body end, inside the body");
        assert_eq!(insert_point(&l, 4), (5, 1), "after Else, into its body");
        assert_eq!(insert_point(&l, 9), (10, 0), "after a closer, after the block");
        assert_eq!(insert_point(&l, 7), (8, 1), "after a message's last line");
        assert_eq!(insert_point(&l, 18), (18, 0));
    }

    #[test]
    fn paste_reindents_to_the_destination() {
        let mut l = sample();
        let clip = copy(&l, (1, 9));
        assert_eq!(indent(&clip[0]), 0);
        let r = paste_at_cursor(&mut l, 13, &clip).unwrap();
        assert_eq!(r, (13, 21));
        validate(&l).unwrap();
        assert_eq!(indent(&l[13]), 1);
        assert_eq!(indent(&l[15]), 2);
        // And back out to the top level.
        let clip2 = copy(&l, (13, 21));
        let end = l.len() - 1;
        paste_at_cursor(&mut l, end, &clip2).unwrap();
        validate(&l).unwrap();
        assert_eq!(indent(&l[l.len() - 10]), 0);
    }

    #[test]
    fn moving_steps_through_slots() {
        let mut l = sample();
        // The first Wait moves down into the branch's then-body.
        let r = move_unit(&mut l, (0, 0), false).unwrap();
        assert_eq!(r, (1, 1));
        assert_eq!(shape(&l[0..3]), vec![(111, 0), (230, 1), (230, 1)]);
        validate(&l).unwrap();
        // Back up out of it.
        let r = move_unit(&mut l, r, true).unwrap();
        assert_eq!(r, (0, 0));
        assert_eq!(l, sample());
        assert!(move_unit(&mut l, (0, 0), true).is_none());
        // The last Wait cannot pass the terminator.
        assert!(move_unit(&mut l, (17, 17), false).is_none());
        // A whole block moves up past a command.
        let mut l = sample();
        let r = move_unit(&mut l, (1, 9), true).unwrap();
        assert_eq!(r, (0, 8));
        assert_eq!(code(&l[9]), 230);
        validate(&l).unwrap();
        // Walk every unit all the way down and up; the shape stays valid.
        let mut l = sample();
        let mut r = (5, 7);
        while let Some(n) = move_unit(&mut l, r, false) {
            validate(&l).unwrap();
            r = n;
        }
        assert_eq!(code(&l[r.0]), 101);
        assert_eq!(r.1, l.len() - 2);
        while let Some(n) = move_unit(&mut l, r, true) {
            validate(&l).unwrap();
            r = n;
        }
        assert_eq!(r.0, 0);
    }

    #[test]
    fn duplicate_copies_after() {
        let mut l = sample();
        let r = duplicate(&mut l, (10, 16)).unwrap();
        assert_eq!(r, (17, 23));
        validate(&l).unwrap();
        assert_eq!(l[10..17], l[17..24]);
    }

    #[test]
    fn choices_keep_their_branches() {
        let mut l = sample();
        let marker = l[12].clone();
        // Rename, insert a new choice first, keep choice 0 second, drop choice 1.
        let rows = vec![(None, "new".to_string()), (Some(0), "renamed".to_string())];
        let r = set_choices(&mut l, 10, &rows, CANCEL_BRANCH);
        validate(&l).unwrap();
        let block = &l[r.0..=r.1];
        assert_eq!(
            shape(block),
            vec![(102, 0), (402, 0), (0, 1), (402, 0), (230, 1), (0, 1), (403, 0), (0, 1), (404, 0)]
        );
        assert_eq!(block[4], marker, "the body of old choice 0 moved with it");
        assert_eq!(params(&block[3]), &[Value::Int(1), s("renamed")]);
        assert_eq!(params(&block[0])[0], Value::Array(vec![s("new"), s("renamed")]));
        assert_eq!(params(&block[0])[1], Value::Int(CANCEL_BRANCH));
        // Dropping the cancel branch again.
        let rows = vec![(Some(1), "renamed".to_string())];
        set_choices(&mut l, 10, &rows, 0);
        validate(&l).unwrap();
        assert_eq!(shape(&l[10..15]), vec![(102, 0), (402, 0), (230, 1), (0, 1), (404, 0)]);
    }

    #[test]
    fn else_and_battle_branches() {
        let mut l = sample();
        let r = set_else(&mut l, 1, false);
        assert_eq!(r, (1, 4));
        validate(&l).unwrap();
        let r = set_else(&mut l, 1, true);
        assert_eq!(r, (1, 6));
        assert_eq!(shape(&l[1..7]), vec![(111, 0), (230, 1), (0, 1), (411, 0), (0, 1), (412, 0)]);
        validate(&l).unwrap();
        let mut l = list(&[(301, 0), (0, 0)]);
        set_battle_branches(&mut l, 0, true, false);
        validate(&l).unwrap();
        assert_eq!(shape(&l), vec![(301, 0), (601, 0), (0, 1), (602, 0), (0, 1), (604, 0), (0, 0)]);
        l.insert(2, cmd(230, 1, vec![]));
        set_battle_branches(&mut l, 0, false, true);
        validate(&l).unwrap();
        assert_eq!(shape(&l), vec![(301, 0), (601, 0), (230, 1), (0, 1), (603, 0), (0, 1), (604, 0), (0, 0)]);
        set_battle_branches(&mut l, 0, false, false);
        assert_eq!(shape(&l), vec![(301, 0), (0, 0)]);
    }

    #[test]
    fn text_blocks() {
        let mut l = sample();
        let r = set_text(&mut l, 5, vec![s("face"), Value::Int(1), Value::Int(0), Value::Int(2)], &["one".into(), "two".into(), "three".into()]);
        assert_eq!(r, (5, 8));
        validate(&l).unwrap();
        assert_eq!(text_lines(&l, 5), vec!["one", "two", "three"]);
        let mut l = list(&[(0, 0)]);
        let ch = Change { params: vec![s("")], text: Some(vec!["a = 1".into(), "b = 2".into()]), ..Default::default() };
        let r = insert_new(&mut l, 0, 0, 355, &ch).unwrap();
        assert_eq!(r, (0, 1));
        assert_eq!(shape(&l), vec![(355, 0), (655, 0), (0, 0)]);
        assert_eq!(params(&l[0]), &[s("a = 1")]);
        assert_eq!(text_lines(&l, 0), vec!["a = 1", "b = 2"]);
    }

    #[test]
    fn new_blocks_have_their_skeletons() {
        for (code, ch) in [
            (111, Change { params: default_params(111), else_branch: Some(true), ..Default::default() }),
            (111, Change { params: default_params(111), else_branch: Some(false), ..Default::default() }),
            (102, Change { params: default_params(102), ..Default::default() }),
            (112, Change::default()),
            (301, Change { params: vec![Value::Int(0), Value::Int(1), Value::Bool(true), Value::Bool(true)], ..Default::default() }),
            (101, Change { params: default_params(101), text: Some(vec!["hello".into()]), ..Default::default() }),
            (230, Change { params: default_params(230), ..Default::default() }),
        ] {
            let mut l = sample();
            let r = insert_new(&mut l, 3, 1, code, &ch).unwrap();
            validate(&l).unwrap_or_else(|e| panic!("{code}: {e}"));
            assert_eq!(code_at(&l, r.0), code);
            assert_eq!(unit_end(&l, r.0), r.1, "{code}");
            assert!(l[r.0..=r.1].iter().all(|c| indent(c) >= 1));
        }
        fn code_at(l: &[Value], i: usize) -> i64 {
            code(&l[i])
        }
    }

    #[test]
    fn apply_keeps_unrelated_lines() {
        let mut l = sample();
        let before = l.clone();
        let ch = Change { params: vec![Value::Int(0), Value::Int(9), Value::Int(1)], ..Default::default() };
        let r = apply(&mut l, 1, &ch);
        assert_eq!(r, (1, 9));
        assert_eq!(params(&l[1]), &[Value::Int(0), Value::Int(9), Value::Int(1)]);
        assert_eq!(l[2..], before[2..]);
    }

    #[test]
    fn cut_and_paste_back_is_identity() {
        let l0 = sample();
        for i in 0..l0.len() {
            let Some(r) = selection(&l0, i, i) else { continue };
            let mut l = l0.clone();
            let ind = indent(&l[r.0]);
            let clip = delete(&mut l, r);
            validate(&l).unwrap();
            paste(&mut l, r.0, ind, &clip);
            assert_eq!(l, l0, "line {i}");
        }
    }

    // ---- against the real game data, when it is present

    fn game_lists() -> Option<Vec<Vec<Value>>> {
        use rgx_formats::archive::Archive;
        use rgx_formats::marshal;
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../game/Game.rgss3a");
        let archive = Archive::open(&path).ok()?;
        let mut out = Vec::new();
        for e in archive.entries() {
            let name = e.name.to_lowercase();
            let is_map = name.starts_with("data/map") && !name.contains("infos") && name.ends_with(".rvdata2");
            if !is_map && name != "data/commonevents.rvdata2" {
                continue;
            }
            let v = marshal::load(&archive.read(e).ok()?).ok()?;
            let mut push = |l: Option<&Value>| {
                if let Some(Value::Array(a)) = l {
                    out.push(a.clone());
                }
            };
            if is_map {
                if let Some(Value::Hash(evs)) = v.ivar("@events") {
                    for (_, ev) in evs {
                        for p in ev.ivar("@pages").and_then(Value::as_array).unwrap_or(&[]) {
                            push(p.ivar("@list"));
                        }
                    }
                }
            } else {
                for c in v.as_array().unwrap_or(&[]) {
                    push(c.ivar("@list"));
                }
            }
        }
        Some(out)
    }

    #[test]
    fn game_lists_round_trip() {
        let Some(lists) = game_lists() else {
            eprintln!("game/ not present; skipping");
            return;
        };
        assert!(!lists.is_empty());
        let db = crate::cmdtext::Db::default();
        let cx = crate::cmdtext::Ctx { db: &db, tr: None };
        let mut units = 0usize;
        for (n, l0) in lists.iter().enumerate() {
            validate(l0).unwrap_or_else(|e| panic!("list {n}: {e}"));
            for c in l0 {
                let _ = crate::cmdtext::describe(code(c), params(c), &cx);
            }
            let mut i = 0;
            while i < l0.len() {
                if role(l0, i) == Role::Head {
                    let e = unit_end(l0, i);
                    assert_eq!(selection(l0, i, i), Some((i, e)), "list {n} line {i}");
                    let mut l = l0.clone();
                    let ind = indent(&l[i]);
                    let clip = delete(&mut l, (i, e));
                    validate(&l).unwrap_or_else(|err| panic!("list {n} after cutting {i}..={e}: {err}"));
                    paste(&mut l, i, ind, &clip);
                    assert!(l == *l0, "list {n}: cut/paste of {i}..={e} changed the list");
                    units += 1;
                }
                i += 1;
            }
        }
        assert!(units > 0);
    }
}
