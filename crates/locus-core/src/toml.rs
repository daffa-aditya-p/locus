//! Hand-rolled parser for the TOML subset LOCUS config uses.
//!
//! Supported: comments (`#`), sections (`[a.b]`), arrays of tables
//! (`[[agents]]`), dotted keys (`a.b = 1`), basic strings (`"..."` with
//! `\" \\ \n \r \t \uXXXX \UXXXXXXXX` escapes), literal strings (`'...'`),
//! integers (optional sign, `_` separators), booleans, and arrays of values
//! (including multi-line arrays and nested arrays). Floats, dates, and
//! inline tables are intentionally not supported and produce a clear,
//! line-numbered error instead of a silent misparse.

use std::collections::BTreeMap;
use std::fmt;

/// A parsed TOML value (public, line numbers stripped).
#[derive(Debug, Clone, PartialEq)]
pub enum TomlValue {
    String(String),
    Integer(i64),
    Bool(bool),
    Array(Vec<TomlValue>),
    Table(BTreeMap<String, TomlValue>),
    ArrayOfTables(Vec<BTreeMap<String, TomlValue>>),
}

/// A TOML table: key → value. BTreeMap so iteration order is deterministic.
pub type TomlTable = BTreeMap<String, TomlValue>;

/// Config/TOML error, with a 1-based line number when known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError {
    pub line: Option<usize>,
    pub message: String,
}

impl ConfigError {
    pub fn at_line(line: usize, message: impl Into<String>) -> Self {
        ConfigError {
            line: Some(line),
            message: message.into(),
        }
    }

    pub fn msg(message: impl Into<String>) -> Self {
        ConfigError {
            line: None,
            message: message.into(),
        }
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(line) => write!(f, "line {line}: {}", self.message),
            None => f.write_str(&self.message),
        }
    }
}

impl std::error::Error for ConfigError {}

/// Parse the supported TOML subset into a table.
pub fn parse_toml(input: &str) -> Result<TomlTable, ConfigError> {
    let spanned = parse_spanned(input)?;
    Ok(spanned
        .into_iter()
        .map(|(k, v)| (k, v.into_public()))
        .collect())
}

// --- internal spanned tree (keeps line numbers for config mapping) ---

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SKind {
    Str(String),
    Int(i64),
    Bool(bool),
    Arr(Vec<SNode>),
    Table(BTreeMap<String, SNode>),
    Tables(Vec<BTreeMap<String, SNode>>),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SNode {
    pub kind: SKind,
    pub line: usize,
}

impl SNode {
    fn new(kind: SKind, line: usize) -> Self {
        SNode { kind, line }
    }

    fn into_public(self) -> TomlValue {
        match self.kind {
            SKind::Str(s) => TomlValue::String(s),
            SKind::Int(i) => TomlValue::Integer(i),
            SKind::Bool(b) => TomlValue::Bool(b),
            SKind::Arr(items) => {
                TomlValue::Array(items.into_iter().map(|n| n.into_public()).collect())
            }
            SKind::Table(t) => {
                TomlValue::Table(t.into_iter().map(|(k, v)| (k, v.into_public())).collect())
            }
            SKind::Tables(ts) => TomlValue::ArrayOfTables(
                ts.into_iter()
                    .map(|t| t.into_iter().map(|(k, v)| (k, v.into_public())).collect())
                    .collect(),
            ),
        }
    }
}

/// Hard input ceiling: config/state files are kilobytes-to-megabytes;
/// refuse larger inputs before allocating proportionally to them.
const MAX_INPUT_BYTES: usize = 4 * 1024 * 1024;
/// Max items in one array value (bounds allocation from a single key).
const MAX_ARRAY_ITEMS: usize = 100_000;

pub(crate) fn parse_spanned(input: &str) -> Result<BTreeMap<String, SNode>, ConfigError> {
    if input.len() > MAX_INPUT_BYTES {
        return Err(ConfigError::msg(format!(
            "input is {} bytes, max is {MAX_INPUT_BYTES}",
            input.len()
        )));
    }
    let mut root: BTreeMap<String, SNode> = BTreeMap::new();
    // Current section path; empty = root. `current_is_array` means the last
    // path element is an array-of-tables and we write into its last entry.
    let mut current_path: Vec<String> = Vec::new();
    let mut current_is_array = false;
    let mut defined_sections: Vec<Vec<String>> = Vec::new();

    let lines: Vec<&str> = input.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let line_no = i + 1;
        let stripped = strip_comment(lines[i]);
        let text = stripped.trim();
        i += 1;
        if text.is_empty() {
            continue;
        }

        if text.starts_with('[') {
            let (path, is_array) = parse_header(text, line_no)?;
            if is_array {
                ensure_tables(&mut root, &path, line_no)?;
            } else {
                if defined_sections.contains(&path) {
                    return Err(ConfigError::at_line(
                        line_no,
                        format!("duplicate section [{}]", path.join(".")),
                    ));
                }
                defined_sections.push(path.clone());
                ensure_table(&mut root, &path, line_no)?;
            }
            current_path = path;
            current_is_array = is_array;
            continue;
        }

        // key = value (value may be a multi-line array)
        let eq = find_equals(text).ok_or_else(|| {
            ConfigError::at_line(line_no, format!("expected `key = value`, got {text:?}"))
        })?;
        let key_part = text[..eq].trim();
        let mut value_part = text[eq + 1..].trim().to_string();
        if key_part.is_empty() {
            return Err(ConfigError::at_line(line_no, "empty key before `=`"));
        }
        let key_path = parse_key_path(key_part, line_no)?;

        // Multi-line array: scan each continuation once, carrying the
        // bracket/string state. Rescanning the accumulated value per
        // line made a many-line array quadratic in its size.
        if value_part.starts_with('[') {
            let mut scan = BracketScan::default();
            scan.feed(&value_part);
            while !scan.balanced() {
                if i >= lines.len() {
                    return Err(ConfigError::at_line(line_no, "unterminated array"));
                }
                let cont = strip_comment(lines[i]);
                i += 1;
                let cont = cont.trim();
                scan.feed(cont);
                value_part.push('\n');
                value_part.push_str(cont);
            }
        }

        let value = parse_value(&value_part, line_no)?;
        let table = current_table_mut(&mut root, &current_path, current_is_array, line_no)?;
        insert_dotted(table, &key_path, value, line_no)?;
    }
    Ok(root)
}

/// Remove a `#` comment that is outside any string.
fn strip_comment(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    let mut in_basic = false;
    let mut in_literal = false;
    while let Some(c) = chars.next() {
        if in_basic {
            out.push(c);
            if c == '\\' {
                if let Some(n) = chars.next() {
                    out.push(n);
                }
            } else if c == '"' {
                in_basic = false;
            }
        } else if in_literal {
            out.push(c);
            if c == '\'' {
                in_literal = false;
            }
        } else if c == '"' {
            in_basic = true;
            out.push(c);
        } else if c == '\'' {
            in_literal = true;
            out.push(c);
        } else if c == '#' {
            break;
        } else {
            out.push(c);
        }
    }
    out
}

/// Incremental bracket-balance scanner for multi-line arrays: feed
/// each line once instead of rescanning the accumulated value.
#[derive(Default)]
struct BracketScan {
    depth: i32,
    in_basic: bool,
    in_literal: bool,
    escaped: bool,
}

impl BracketScan {
    fn feed(&mut self, s: &str) {
        for c in s.chars() {
            if self.in_basic {
                if self.escaped {
                    self.escaped = false;
                } else if c == '\\' {
                    self.escaped = true;
                } else if c == '"' {
                    self.in_basic = false;
                }
            } else if self.in_literal {
                if c == '\'' {
                    self.in_literal = false;
                }
            } else {
                match c {
                    '"' => self.in_basic = true,
                    '\'' => self.in_literal = true,
                    '[' => self.depth += 1,
                    ']' => self.depth -= 1,
                    _ => {}
                }
            }
        }
    }

    fn balanced(&self) -> bool {
        self.depth <= 0
    }
}

/// Index of the first `=` outside a string (keys are bare, so this is the
/// assignment; a `=` inside a quoted value comes later).
fn find_equals(s: &str) -> Option<usize> {
    s.find('=')
}

fn parse_header(text: &str, line: usize) -> Result<(Vec<String>, bool), ConfigError> {
    let (inner, is_array) = if let Some(rest) = text.strip_prefix("[[") {
        let inner = rest.strip_suffix("]]").ok_or_else(|| {
            ConfigError::at_line(line, format!("malformed array-of-tables header {text:?}"))
        })?;
        (inner, true)
    } else {
        let rest = text.strip_prefix('[').unwrap();
        let inner = rest.strip_suffix(']').ok_or_else(|| {
            ConfigError::at_line(line, format!("malformed section header {text:?}"))
        })?;
        if inner.contains('[') || inner.contains(']') {
            return Err(ConfigError::at_line(
                line,
                format!("malformed section header {text:?}"),
            ));
        }
        (inner, false)
    };
    let path = parse_key_path(inner.trim(), line)?;
    if path.is_empty() {
        return Err(ConfigError::at_line(line, "empty section header"));
    }
    Ok((path, is_array))
}

/// Parse `a.b.c` into segments. Bare keys: `[A-Za-z0-9_-]+`.
/// Max dotted-key / section-path segments. Bounds recursion in
/// insert_dotted/ensure_table/current_table_mut: a hostile 20k-segment
/// key previously overflowed the stack (abort) instead of erroring.
const MAX_KEY_DEPTH: usize = 32;
/// Max nested-array depth, same reason (parse_value recursion).
const MAX_ARRAY_DEPTH: usize = 64;

fn parse_key_path(s: &str, line: usize) -> Result<Vec<String>, ConfigError> {
    if s.split('.').count() > MAX_KEY_DEPTH {
        return Err(ConfigError::at_line(
            line,
            format!("key path too deep (max {MAX_KEY_DEPTH} segments)"),
        ));
    }
    let mut parts = Vec::new();
    for seg in s.split('.') {
        let seg = seg.trim();
        if seg.is_empty()
            || seg.len() > 128
            || !seg
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err(ConfigError::at_line(
                line,
                format!("invalid key {seg:?} in {s:?} (bare keys only: A-Za-z0-9_-)"),
            ));
        }
        parts.push(seg.to_string());
    }
    Ok(parts)
}

fn ensure_table(
    root: &mut BTreeMap<String, SNode>,
    path: &[String],
    line: usize,
) -> Result<(), ConfigError> {
    fn rec(
        table: &mut BTreeMap<String, SNode>,
        path: &[String],
        line: usize,
    ) -> Result<(), ConfigError> {
        if path.is_empty() {
            return Ok(());
        }
        let entry = table
            .entry(path[0].clone())
            .or_insert_with(|| SNode::new(SKind::Table(BTreeMap::new()), line));
        match &mut entry.kind {
            SKind::Table(inner) => rec(inner, &path[1..], line),
            SKind::Tables(_) => Err(ConfigError::at_line(
                line,
                format!("`{}` is an array of tables, not a section", path[0]),
            )),
            _ => Err(ConfigError::at_line(
                line,
                format!("`{}` already defined as a value", path[0]),
            )),
        }
    }
    rec(root, path, line)
}

fn ensure_tables(
    root: &mut BTreeMap<String, SNode>,
    path: &[String],
    line: usize,
) -> Result<(), ConfigError> {
    let (last, parents) = path.split_last().unwrap();
    ensure_table(root, parents, line)?;
    // Navigate to parent table.
    fn nav<'a>(
        table: &'a mut BTreeMap<String, SNode>,
        path: &[String],
    ) -> &'a mut BTreeMap<String, SNode> {
        if path.is_empty() {
            return table;
        }
        match &mut table.get_mut(&path[0]).unwrap().kind {
            SKind::Table(inner) => nav(inner, &path[1..]),
            _ => unreachable!("parents ensured as tables"),
        }
    }
    let parent = nav(root, parents);
    let entry = parent
        .entry(last.clone())
        .or_insert_with(|| SNode::new(SKind::Tables(Vec::new()), line));
    match &mut entry.kind {
        SKind::Tables(list) => {
            list.push(BTreeMap::new());
            Ok(())
        }
        _ => Err(ConfigError::at_line(
            line,
            format!("`{last}` already defined as something else"),
        )),
    }
}

fn current_table_mut<'a>(
    root: &'a mut BTreeMap<String, SNode>,
    path: &[String],
    is_array: bool,
    line: usize,
) -> Result<&'a mut BTreeMap<String, SNode>, ConfigError> {
    fn rec<'a>(
        table: &'a mut BTreeMap<String, SNode>,
        path: &[String],
        is_array: bool,
        line: usize,
    ) -> Result<&'a mut BTreeMap<String, SNode>, ConfigError> {
        if path.is_empty() {
            return Ok(table);
        }
        let node = table
            .get_mut(&path[0])
            .ok_or_else(|| ConfigError::at_line(line, format!("missing section {}", path[0])))?;
        if path.len() == 1 && is_array {
            match &mut node.kind {
                SKind::Tables(list) => list
                    .last_mut()
                    .ok_or_else(|| ConfigError::at_line(line, "empty array of tables")),
                _ => Err(ConfigError::at_line(line, "expected array of tables")),
            }
        } else {
            match &mut node.kind {
                SKind::Table(inner) => rec(inner, &path[1..], is_array, line),
                SKind::Tables(list) => {
                    // e.g. [agents.michie] is not supported under [[agents]];
                    // dotted access into last entry is not part of the subset.
                    let _ = list;
                    Err(ConfigError::at_line(
                        line,
                        format!("cannot nest a section under array of tables `{}`", path[0]),
                    ))
                }
                _ => Err(ConfigError::at_line(
                    line,
                    format!("`{}` is not a table", path[0]),
                )),
            }
        }
    }
    rec(root, path, is_array, line)
}

fn insert_dotted(
    table: &mut BTreeMap<String, SNode>,
    key_path: &[String],
    value: SNode,
    line: usize,
) -> Result<(), ConfigError> {
    if key_path.len() == 1 {
        if table.contains_key(&key_path[0]) {
            return Err(ConfigError::at_line(
                line,
                format!("duplicate key `{}`", key_path[0]),
            ));
        }
        table.insert(key_path[0].clone(), value);
        return Ok(());
    }
    let entry = table
        .entry(key_path[0].clone())
        .or_insert_with(|| SNode::new(SKind::Table(BTreeMap::new()), line));
    match &mut entry.kind {
        SKind::Table(inner) => insert_dotted(inner, &key_path[1..], value, line),
        _ => Err(ConfigError::at_line(
            line,
            format!("`{}` already defined as a value", key_path[0]),
        )),
    }
}

// --- value parsing ---

struct Cursor {
    chars: Vec<char>,
    pos: usize,
    line: usize,
    depth: usize,
}

impl Cursor {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }
    fn next(&mut self) -> Option<char> {
        let c = self.peek();
        if c.is_some() {
            self.pos += 1;
        }
        c
    }
    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(c) if c.is_whitespace()) {
            self.pos += 1;
        }
    }
    fn err(&self, msg: impl Into<String>) -> ConfigError {
        ConfigError::at_line(self.line, msg)
    }

    fn parse_value(&mut self) -> Result<SNode, ConfigError> {
        self.skip_ws();
        match self.peek() {
            Some('"') => Ok(SNode::new(
                SKind::Str(self.parse_basic_string()?),
                self.line,
            )),
            Some('\'') => Ok(SNode::new(
                SKind::Str(self.parse_literal_string()?),
                self.line,
            )),
            Some('[') => self.parse_array(),
            Some('{') => Err(self.err("inline tables are not supported in the LOCUS TOML subset")),
            Some(_) => self.parse_bare(),
            None => Err(self.err("missing value")),
        }
    }

    fn parse_basic_string(&mut self) -> Result<String, ConfigError> {
        self.next(); // opening "
        let mut out = String::new();
        loop {
            match self.next() {
                None => return Err(self.err("unterminated string")),
                Some('"') => return Ok(out),
                Some('\\') => match self.next() {
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some('u') => out.push(self.parse_unicode(4)?),
                    Some('U') => out.push(self.parse_unicode(8)?),
                    Some(other) => {
                        return Err(self.err(format!("unsupported escape \\{other} in string")))
                    }
                    None => return Err(self.err("unterminated string escape")),
                },
                Some(c) => out.push(c),
            }
        }
    }

    fn parse_unicode(&mut self, digits: usize) -> Result<char, ConfigError> {
        let mut code = 0u32;
        for _ in 0..digits {
            let c = self
                .next()
                .ok_or_else(|| self.err("truncated unicode escape"))?;
            let d = c
                .to_digit(16)
                .ok_or_else(|| self.err("invalid hex digit in unicode escape"))?;
            code = code * 16 + d;
        }
        char::from_u32(code).ok_or_else(|| self.err("invalid unicode scalar in escape"))
    }

    fn parse_literal_string(&mut self) -> Result<String, ConfigError> {
        self.next(); // opening '
        let mut out = String::new();
        loop {
            match self.next() {
                None => return Err(self.err("unterminated literal string")),
                Some('\'') => return Ok(out),
                Some(c) => out.push(c),
            }
        }
    }

    fn parse_array(&mut self) -> Result<SNode, ConfigError> {
        self.depth += 1;
        if self.depth > MAX_ARRAY_DEPTH {
            return Err(self.err(format!(
                "array nested too deep (max {MAX_ARRAY_DEPTH} levels)"
            )));
        }
        let result = self.parse_array_inner();
        self.depth -= 1;
        result
    }

    fn parse_array_inner(&mut self) -> Result<SNode, ConfigError> {
        self.next(); // [
        let mut items = Vec::new();
        loop {
            self.skip_ws();
            match self.peek() {
                Some(']') => {
                    self.next();
                    return Ok(SNode::new(SKind::Arr(items), self.line));
                }
                None => return Err(self.err("unterminated array")),
                _ => {
                    if items.len() >= MAX_ARRAY_ITEMS {
                        return Err(
                            self.err(format!("array has too many items (max {MAX_ARRAY_ITEMS})"))
                        );
                    }
                    items.push(self.parse_value()?);
                    self.skip_ws();
                    match self.next() {
                        Some(',') => continue,
                        Some(']') => return Ok(SNode::new(SKind::Arr(items), self.line)),
                        _ => return Err(self.err("expected `,` or `]` in array")),
                    }
                }
            }
        }
    }

    fn parse_bare(&mut self) -> Result<SNode, ConfigError> {
        let mut tok = String::new();
        while let Some(c) = self.peek() {
            if c.is_whitespace() || c == ',' || c == ']' {
                break;
            }
            tok.push(c);
            self.pos += 1;
        }
        match tok.as_str() {
            "true" => return Ok(SNode::new(SKind::Bool(true), self.line)),
            "false" => return Ok(SNode::new(SKind::Bool(false), self.line)),
            _ => {}
        }
        let cleaned: String = tok.chars().filter(|c| *c != '_').collect();
        if let Ok(i) = cleaned.parse::<i64>() {
            // Reject things like "+" or "--1" that parse would reject anyway,
            // and leading-zero forms are accepted leniently.
            return Ok(SNode::new(SKind::Int(i), self.line));
        }
        if tok
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit() || c == '+' || c == '-')
        {
            return Err(self.err(format!(
                "unsupported number {tok:?} (only integers in the LOCUS TOML subset)"
            )));
        }
        Err(self.err(format!(
            "unsupported value {tok:?} (expected string, integer, boolean, or array)"
        )))
    }
}

fn parse_value(text: &str, line: usize) -> Result<SNode, ConfigError> {
    let mut cur = Cursor {
        chars: text.chars().collect(),
        pos: 0,
        line,
        depth: 0,
    };
    let value = cur.parse_value()?;
    cur.skip_ws();
    if cur.pos != cur.chars.len() {
        let rest: String = cur.chars[cur.pos..].iter().collect();
        return Err(ConfigError::at_line(
            line,
            format!("trailing characters after value: {rest:?}"),
        ));
    }
    Ok(value)
}

/// Escape a string as a TOML basic string (including the quotes).
pub(crate) fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || (c as u32) == 0x7f => {
                out.push_str(&format!("\\u{:04X}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Render a string array as `["a", "b"]` (`[]` when empty).
pub(crate) fn quote_array(items: &[String]) -> String {
    let inner: Vec<String> = items.iter().map(|s| quote(s)).collect();
    format!("[{}]", inner.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sections_arrays_and_comments() {
        let t = parse_toml(
            "# hi\n[workspace] # trailing\nname = \"locus # not comment\"\nmax = 2\n\
             flags = [\"a\", 'b',\n  \"c\"]\n[[agents]]\nid = \"michie\"\n[[agents]]\nid = \"sweet\"\n",
        )
        .unwrap();
        let ws = match &t["workspace"] {
            TomlValue::Table(t) => t,
            other => panic!("{other:?}"),
        };
        assert_eq!(ws["name"], TomlValue::String("locus # not comment".into()));
        assert_eq!(ws["max"], TomlValue::Integer(2));
        assert_eq!(
            ws["flags"],
            TomlValue::Array(vec![
                TomlValue::String("a".into()),
                TomlValue::String("b".into()),
                TomlValue::String("c".into()),
            ])
        );
        match &t["agents"] {
            TomlValue::ArrayOfTables(list) => assert_eq!(list.len(), 2),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn dotted_keys_bools_ints_escapes() {
        let t = parse_toml("a.b = true\nn = -1_000\ns = \"x\\\"y\\n\\u00e9\"\n").unwrap();
        match &t["a"] {
            TomlValue::Table(inner) => assert_eq!(inner["b"], TomlValue::Bool(true)),
            other => panic!("{other:?}"),
        }
        assert_eq!(t["n"], TomlValue::Integer(-1000));
        assert_eq!(t["s"], TomlValue::String("x\"y\né".into()));
    }

    #[test]
    fn errors_carry_line_numbers() {
        let e = parse_toml("ok = 1\nbad line here\n").unwrap_err();
        assert_eq!(e.line, Some(2));
        let e = parse_toml("[a]\nx = 1\nx = 2\n").unwrap_err();
        assert_eq!(e.line, Some(3));
        assert!(e.message.contains("duplicate"));
        let e = parse_toml("x = 1.5\n").unwrap_err();
        assert_eq!(e.line, Some(1));
        let e = parse_toml("x = \"unterminated\n").unwrap_err();
        assert_eq!(e.line, Some(1));
        let e = parse_toml("[a]\n[a]\n").unwrap_err();
        assert_eq!(e.line, Some(2));
    }
}
