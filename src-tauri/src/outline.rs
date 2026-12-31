//! What the model reads of a tool's JSON result.
//!
//! The app keeps the JSON: the tool window, the cards and the charts read it. The model reads the same values as
//! text: `key: value` lines, rows of one shape as a `|` table with the column names once, and flat objects in
//! braces. `ok` is not written, as a failed call has its `error`, and neither is a `truncated` that is false. Three or
//! more empty fields of one object are one `null: a, b, c` line.
//!
//! A `note` holds one statement per line. A line that opens with names in backticks speaks about those fields:
//! "`a`, `b`: text" is written only when the result has a value for one of them, "`a` null: text" only when it has none.
//! A line the turn already holds is not written again.

use std::collections::HashSet;
use std::fmt::Write;

use serde_json::{Map, Value};

/// The text of a `note`: one statement per line.
macro_rules! note {
    ($($line:literal),+ $(,)?) => {
        concat!($($line, "\n"),+)
    };
}
pub(crate) use note;

/// A note with one more statement.
pub fn add_line(note: &str, line: &str) -> String {
    format!("{}\n{line}\n", note.trim_end())
}

/// The note lines a turn already holds.
#[derive(Default)]
pub struct Said(HashSet<String>);

impl Said {
    /// The note lines inside a text the turn already has, such as the instructions with an attached log's results.
    pub fn in_text(text: &str) -> Self {
        Self(text.lines().filter_map(|line| line.trim_start_matches([' ', '-']).strip_prefix("note: ")).map(str::to_string).collect())
    }

    fn first(&mut self, line: &str) -> bool {
        self.0.insert(line.to_string())
    }
}

/// The longest nested object or list written on one line, and the longest cell of a table.
const INLINE_MAX: usize = 200;
const CELL_MAX: usize = 160;
/// The longest string of an object that stays on one line whatever its length.
const WORDS_MAX: usize = 60;
/// From this many rows on, a column with one value in every row is written once above the table.
const SAME_FROM: usize = 4;
/// From this many on, the empty fields of an object share one line.
const NULLS_FROM: usize = 3;
/// The columns a table opens with: what the row is, then its value.
const LEADING: [&str; 5] = ["name", "id", "key", "motor", "value"];

/// The names of a result's fields, by whether they hold something anywhere in it.
#[derive(Default)]
pub struct Fields<'a> {
    given: HashSet<&'a str>,
    empty: HashSet<&'a str>,
}

impl<'a> Fields<'a> {
    pub fn add(&mut self, name: &'a str, has_value: bool) {
        if has_value { self.given.insert(name) } else { self.empty.insert(name) };
    }

    fn of(value: &'a Value) -> Self {
        let mut fields = Self::default();
        fields.collect(value);
        fields
    }

    fn collect(&mut self, value: &'a Value) {
        match value {
            Value::Object(map) => for (key, child) in map {
                self.add(key, !is_empty(child) && !says_nothing(key, child, map));
                self.collect(child);
            },
            Value::Array(list) => for child in list {
                self.collect(child);
            },
            _ => {}
        }
    }
}

fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        Value::Array(list) => list.is_empty(),
        Value::Object(map) => map.is_empty(),
        _ => false,
    }
}

/// The lines of a note that a result with these fields needs.
pub fn note_lines<'n>(note: &'n str, fields: &Fields) -> Vec<&'n str> {
    note.lines().map(str::trim).filter(|line| !line.is_empty() && line_applies(line, fields)).collect()
}

fn line_applies(line: &str, fields: &Fields) -> bool {
    let Some((head, _)) = line.split_once(": ").filter(|_| line.starts_with('`')) else { return true };
    let (names, of) = match head.strip_suffix(" null") {
        Some(names) => (names, &fields.empty),
        None => (head, &fields.given),
    };
    let Some(names) = names.strip_prefix('`').and_then(|names| names.strip_suffix('`')) else { return true };
    let names: Vec<&str> = names.split("`, `").collect();
    names.iter().any(|name| name.is_empty() || name.contains(['`', ' '])) || names.iter().any(|name| of.contains(name))
}

/// A text result without the note lines the turn already holds. The text of a page or a file is not touched.
pub fn text(result: &str, said: &mut Said) -> String {
    let mut out = String::with_capacity(result.len());
    let mut body = false;
    for line in result.split_inclusive('\n') {
        let bare = line.trim_end();
        match bare {
            "<text>" => body = true,
            "</text>" => body = false,
            _ => {}
        }
        if !body && bare.strip_prefix("note: ").is_some_and(|note| !said.first(note)) {
            continue;
        }
        out.push_str(line);
    }
    out
}

pub fn outline(value: &Value, said: &mut Said) -> String {
    let mut out = Outline { fields: Fields::of(value), said, out: String::new() };
    match value {
        Value::Object(map) => out.object(map, 0),
        Value::Array(list) if !list.is_empty() => out.list("", list, 0),
        other => out.out = scalar(other),
    }
    out.out.trim_end().to_string()
}

struct Outline<'a> {
    fields: Fields<'a>,
    said: &'a mut Said,
    out: String,
}

impl Outline<'_> {
    fn pad(&mut self, depth: usize) {
        for _ in 0..depth {
            self.out.push_str("  ");
        }
    }

    fn object(&mut self, map: &Map<String, Value>, depth: usize) {
        // A log or board row holds the user's own note under the same name.
        let own = map.contains_key("saved_at");
        let note = map.get("note").and_then(Value::as_str).filter(|_| !own);
        let shown = |key: &str, value: &Value| !(key == "note" && note.is_some()) && !says_nothing(key, value, map);
        let empty: Vec<&str> = map.iter().filter(|(_, value)| value.is_null()).map(|(key, _)| key.as_str()).collect();
        let empty = if empty.len() < NULLS_FROM { Vec::new() } else { empty };
        for (key, value) in map.iter().filter(|(key, value)| shown(key, value) && !nested(value) && !empty.contains(&key.as_str())) {
            self.entry(key, value, depth);
        }
        if !empty.is_empty() {
            self.pad(depth);
            let _ = writeln!(self.out, "null: {}", empty.join(", "));
        }
        for (key, value) in map.iter().filter(|(key, value)| shown(key, value) && nested(value)) {
            self.entry(key, value, depth);
        }
        self.notes(note.unwrap_or(""), depth);
    }

    fn notes(&mut self, note: &str, depth: usize) {
        for line in note_lines(note, &self.fields) {
            if self.said.first(line) {
                self.out.push_str(&"  ".repeat(depth));
                let _ = writeln!(self.out, "note: {line}");
            }
        }
    }

    fn entry(&mut self, key: &str, value: &Value, depth: usize) {
        if let Value::String(text) = value {
            if text.trim_end().contains('\n') {
                self.pad(depth);
                let _ = writeln!(self.out, "{key}: |");
                for line in text.trim_end().lines() {
                    self.pad(depth + 1);
                    self.out.push_str(line.trim_end());
                    self.out.push('\n');
                }
                return;
            }
        }
        if !nested(value) {
            self.pad(depth);
            let _ = writeln!(self.out, "{key}: {}", inline(value).unwrap_or_else(|| scalar(value)));
            return;
        }
        match value {
            Value::Object(map) => {
                self.pad(depth);
                let _ = writeln!(self.out, "{key}:");
                self.object(map, depth + 1);
            }
            Value::Array(list) => self.list(key, list, depth),
            _ => {}
        }
    }

    /// Rows of one shape as a table, anything else as `- ` items.
    fn list(&mut self, key: &str, list: &[Value], depth: usize) {
        self.pad(depth);
        let _ = write!(self.out, "{key}[{}]", list.len());
        // The notes of the rows go under the table, not into a column.
        let notes: Vec<&str> = list.iter().filter(|item| item.get("saved_at").is_none()).filter_map(|item| item.get("note")?.as_str()).collect();
        if let Some(table) = table(list, !notes.is_empty()) {
            if !table.same.is_empty() {
                let _ = write!(self.out, ", each with {}", table.same.join(", "));
            }
            self.out.push_str(":\n");
            for row in table.rows {
                self.pad(depth);
                self.out.push_str(&row);
                self.out.push('\n');
            }
            for note in notes {
                self.notes(note, depth);
            }
            return;
        }
        self.out.push_str(":\n");
        for item in list {
            let start = self.out.len();
            match item {
                Value::Object(map) if inline(item).is_none() => self.object(map, depth + 1),
                _ => {
                    self.pad(depth + 1);
                    let text = inline(item).unwrap_or_else(|| item.to_string());
                    self.out.push_str(&text);
                    self.out.push('\n');
                }
            }
            // The first line of an item carries its mark in place of the indent.
            if self.out.len() > start {
                self.out.replace_range(start..start + (depth + 1) * 2, &format!("{}- ", "  ".repeat(depth)));
            }
        }
    }
}

/// `ok` beside other fields says nothing they do not, and a list that was not cut short needs no mark.
fn says_nothing(key: &str, value: &Value, of: &Map<String, Value>) -> bool {
    match value {
        Value::Bool(true) => key == "ok" && of.len() > 1,
        Value::Bool(false) => key == "ok" && of.contains_key("error") || key == "tail_incomplete" || key.ends_with("truncated"),
        _ => false,
    }
}

/// Whether a value needs lines of its own.
fn nested(value: &Value) -> bool {
    match value {
        Value::Object(_) => inline(value).is_none(),
        Value::Array(list) => list.iter().any(|item| item.is_object() || item.is_array()) && inline(value).is_none(),
        _ => false,
    }
}

/// A value on one line: a scalar, a list or an object of scalars of any length, or a small nested one. None when it
/// holds a note or a text of several lines, or is nested and longer than `INLINE_MAX`.
fn inline(value: &Value) -> Option<String> {
    match value {
        Value::Object(map) => {
            if map.contains_key("note") {
                return None;
            }
            let mut parts = Vec::new();
            let empty: Vec<&str> = map.iter().filter(|(_, child)| child.is_null()).map(|(key, _)| key.as_str()).collect();
            let empty = if empty.len() < NULLS_FROM { Vec::new() } else { empty };
            for (key, child) in map.iter().filter(|(key, child)| !says_nothing(key, child, map) && !empty.contains(&key.as_str())) {
                parts.push(format!("{key}: {}", cell(child, &[',', '{', '}', '[', ']'])?));
            }
            if !empty.is_empty() {
                parts.push(format!("null: [{}]", empty.join(", ")));
            }
            let text = format!("{{{}}}", parts.join(", "));
            // Sentences read better on lines of their own.
            let flat = map.values().all(|child| match child {
                Value::Object(_) | Value::Array(_) => false,
                Value::String(text) => text.len() <= WORDS_MAX,
                _ => true,
            });
            (flat || text.len() <= INLINE_MAX).then_some(text)
        }
        Value::Array(list) => {
            let flat = list.iter().all(|item| !item.is_object() && !item.is_array());
            let parts: Option<Vec<String>> = list.iter().map(|item| if item.is_object() { None } else { cell(item, &[',', '{', '}', '[', ']']) }).collect();
            let text = format!("[{}]", parts?.join(", "));
            (flat || text.len() <= INLINE_MAX).then_some(text)
        }
        other => Some(scalar(other)),
    }
}

/// A value inside a line that `marks` divide: a string with one of them is quoted.
fn cell(value: &Value, marks: &[char]) -> Option<String> {
    match value {
        Value::String(text) if text.contains(marks) || text.contains('\n') => Some(value.to_string()),
        Value::Object(_) | Value::Array(_) => inline(value),
        other => Some(scalar(other)),
    }
}

/// A string is written bare when it cannot be read as another value.
fn scalar(value: &Value) -> String {
    match value {
        Value::String(text) => {
            let plain = !text.is_empty()
                && text.trim() == text
                && !text.contains('\n')
                && !text.starts_with(['"', '[', '{', '|'])
                && !matches!(text.as_str(), "true" | "false" | "null")
                && text.parse::<f64>().is_err();
            if plain { text.clone() } else { value.to_string() }
        }
        Value::Number(number) => match number.as_f64().filter(|x| number.is_f64() && x.fract() == 0.0 && x.abs() < 1e15) {
            Some(whole) => format!("{}", whole as i64),
            None => value.to_string(),
        },
        other => other.to_string(),
    }
}

struct Table {
    /// `name value` of each column that is the same in every row.
    same: Vec<String>,
    /// The column names, then one line per row.
    rows: Vec<String>,
}

/// None when the items are not flat objects of about one shape. A field a row does not have is an empty cell.
/// `without_note` leaves the `note` of the rows out.
fn table(list: &[Value], without_note: bool) -> Option<Table> {
    if list.len() < 2 {
        return None;
    }
    let maps: Vec<&Map<String, Value>> = list.iter().map(Value::as_object).collect::<Option<_>>()?;
    let mut names: Vec<&str> = Vec::new();
    for map in &maps {
        for (key, value) in map.iter() {
            if !names.contains(&key.as_str()) && !(without_note && key == "note") && !says_nothing(key, value, map) {
                names.push(key);
            }
        }
    }
    names.sort_by_key(|name| LEADING.iter().position(|lead| lead == name).unwrap_or(LEADING.len()));
    let filled: usize = maps.iter().map(|map| names.iter().filter(|name| map.contains_key(**name)).count()).sum();
    if names.is_empty() || filled * 10 < names.len() * maps.len() * 6 {
        return None;
    }
    let write = |value: Option<&Value>| -> Option<String> {
        let Some(value) = value else { return Some(String::new()) };
        cell(value, &['|']).filter(|text| text.len() <= CELL_MAX || !(value.is_object() || value.is_array()))
    };
    let columns: Vec<Vec<String>> = names.iter().map(|name| maps.iter().map(|map| write(map.get(*name))).collect()).collect::<Option<_>>()?;
    let mut same = Vec::new();
    let mut kept: Vec<usize> = Vec::new();
    for (at, column) in columns.iter().enumerate() {
        let one = list.len() >= SAME_FROM && column.iter().all(|text| *text == column[0]) && maps[0].contains_key(names[at]);
        if one { same.push(format!("{} {}", names[at], column[0])) } else { kept.push(at) }
    }
    // Rows that are all alike: nothing is left to divide.
    if kept.is_empty() {
        same.clear();
        kept = (0..names.len()).collect();
    }
    let mut rows = vec![kept.iter().map(|&at| names[at]).collect::<Vec<_>>().join("|")];
    for row in 0..list.len() {
        rows.push(kept.iter().map(|&at| columns[at][row].as_str()).collect::<Vec<_>>().join("|"));
    }
    Some(Table { same, rows })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn read(value: Value) -> String {
        outline(&value, &mut Said::default())
    }

    #[test]
    fn rows_of_one_shape_are_a_table() {
        let text = read(json!({ "ok": true, "message": "MODE", "rows": [{ "Mode": 0, "TimeUS": 10 }, { "Mode": 5, "TimeUS": 20 }] }));
        assert_eq!(text, "message: MODE\nrows[2]:\nMode|TimeUS\n0|10\n5|20");
        // A field one row does not have is an empty cell, and null stays null.
        let text = read(json!({ "p": [{ "a": 1, "b": null, "c": 3 }, { "a": 1, "c": 2 }] }));
        assert_eq!(text, "p[2]:\na|b|c\n1|null|3\n1||2");
        // Rows with hardly a field in common are items.
        let text = read(json!({ "p": [{ "a": 1 }, { "b": 1 }, { "c": 2 }] }));
        assert_eq!(text, "p[3]:\n- {a: 1}\n- {b: 1}\n- {c: 2}");
    }

    #[test]
    fn a_column_with_one_value_is_written_once() {
        let rows: Vec<Value> = (0..4).map(|n| json!({ "name": format!("P{n}"), "known": true, "value": n })).collect();
        assert_eq!(read(json!({ "params": rows })), "params[4], each with known true:\nname|value\nP0|0\nP1|1\nP2|2\nP3|3");
        let alike = vec![json!({ "a": 1 }); 4];
        assert_eq!(read(json!({ "x": alike })), "x[4]:\na\n1\n1\n1\n1");
    }

    #[test]
    fn a_string_that_reads_as_something_else_is_quoted() {
        let text = read(json!({ "a": "12", "b": "true", "c": "", "d": "Pre-arm: x, y", "e": " x" }));
        assert_eq!(text, "a: \"12\"\nb: \"true\"\nc: \"\"\nd: Pre-arm: x, y\ne: \" x\"");
        let text = read(json!({ "list": ["a, b", "c"], "row": [{ "t": "a|b", "n": 1 }, { "t": "c", "n": 2 }] }));
        assert_eq!(text, "list: [\"a, b\", c]\nrow[2]:\nn|t\n1|\"a|b\"\n2|c");
        assert_eq!(read(json!({ "lua": "local a = 1\n  a = \"x\"\n" })), "lua: |\n  local a = 1\n    a = \"x\"");
    }

    #[test]
    fn a_table_opens_with_what_the_row_is() {
        assert_eq!(read(json!({ "rows": [{ "default": 0.0, "name": "A", "value": 1949.0 }, { "default": 0.5, "name": "B", "value": 2 }] })), "rows[2]:\nname|value|default\nA|1949|0\nB|2|0.5");
    }

    #[test]
    fn the_empty_fields_of_an_object_share_one_place() {
        assert_eq!(read(json!({ "a": null, "b": null, "c": null, "d": 1 })), "d: 1\nnull: a, b, c");
        assert_eq!(read(json!({ "m": { "a": null, "b": null, "c": null, "d": 1 } })), "m: {d: 1, null: [a, b, c]}");
        assert_eq!(read(json!({ "m": { "a": null, "d": 1 } })), "m: {a: null, d: 1}");
    }

    #[test]
    fn a_mark_that_says_nothing_is_left_out() {
        assert_eq!(read(json!({ "a": 1, "ok": true, "truncated": false, "note": "`truncated`: more match.\n" })), "a: 1");
        assert_eq!(read(json!({ "ok": false, "error": "no such log" })), "error: no such log");
        assert_eq!(read(json!({ "a": 1, "truncated": true, "note": "`truncated`: more match.\n" })), "a: 1\ntruncated: true\nnote: `truncated`: more match.");
    }

    #[test]
    fn objects_nest_by_indent() {
        let text = read(json!({ "limits": { "rows": 200 }, "results": [{ "ok": true, "message": "A", "note": "One.", "rows": [{ "x": 1, "y": 2 }, { "x": 3, "y": 4 }] }, { "ok": false, "error": "no" }] }));
        assert_eq!(text, "limits: {rows: 200}\nresults[2]:\n- message: A\n  rows[2]:\n  x|y\n  1|2\n  3|4\n  note: One.\n- {error: no}");
        assert_eq!(read(json!({ "ok": true })), "ok: true");
        assert_eq!(read(json!([])), "[]");
    }

    #[test]
    fn a_note_line_is_written_once_and_only_for_fields_that_are_there() {
        let note = "Always.\n`gain`, `phase`: about them.\n`absent`: not here.";
        let mut said = Said::default();
        assert_eq!(outline(&json!({ "gain": 0, "note": note }), &mut said), "gain: 0\nnote: Always.\nnote: `gain`, `phase`: about them.");
        assert_eq!(outline(&json!({ "absent": 1, "note": note }), &mut said), "absent: 1\nnote: `absent`: not here.");
        // A row of a log list holds the user's note.
        assert_eq!(outline(&json!({ "note": "Always.", "saved_at": 1 }), &mut said), "note: Always.\nsaved_at: 1");
        // The rows of a table say it under the table.
        let jobs = json!({ "results": [{ "ok": true, "max": 1, "min": 0, "note": "Two." }, { "ok": true, "max": 3, "min": 2, "note": "Two." }] });
        assert_eq!(outline(&jobs, &mut said), "results[2]:\nmax|min\n1|0\n3|2\nnote: Two.");
        let mut held = Said::in_text("x\n    - note: Always.\nnote: other");
        assert_eq!(outline(&json!({ "a": 1, "note": "Always." }), &mut held), "a: 1");
    }

    #[test]
    fn an_empty_field_has_its_own_note_line() {
        let note = "`lag`: how late it is.\n`lag` null: the command barely moves.";
        assert_eq!(read(json!({ "lag": 1, "note": note })), "lag: 1\nnote: `lag`: how late it is.");
        assert_eq!(read(json!({ "lag": null, "note": note })), "lag: null\nnote: `lag` null: the command barely moves.");
        assert_eq!(read(json!({ "a": null, "b": 1, "c": null, "d": null })), "b: 1\nnull: a, c, d");
    }

    #[test]
    fn a_text_result_keeps_its_body() {
        let page = "<page>\nnote: Once.\ntitle: x\n<text>\nnote: Once.\n</text>\n</page>\n";
        let mut said = Said::default();
        assert_eq!(text(page, &mut said), page);
        assert_eq!(text(page, &mut said), "<page>\ntitle: x\n<text>\nnote: Once.\n</text>\n</page>\n");
    }
}
