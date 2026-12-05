//! Minimal INI reader with the same rules as Python's `configparser`
//! (as used by the Python gateway), so existing `config.ini` files load unchanged:
//!
//! - `[section]` headers; names are case-sensitive.
//! - `key = value` or `key: value`; keys are lower-cased, keys and values trimmed.
//! - Whole-line comments start with `#` or `;`. A `;` after a value is part of the value.
//! - Indented lines continue the previous value (joined with `\n`).
//! - `[DEFAULT]` keys apply to every section unless the section sets them.
//! - Duplicate sections or keys, keys before any section, and lines without
//!   `=` / `:` are errors.
//! - A UTF-8 byte order mark (Notepad) is ignored.

use std::collections::HashMap;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IniError {
    pub line: usize,
    pub message: String,
}

impl fmt::Display for IniError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for IniError {}

#[derive(Debug, Clone, Default)]
pub struct Ini {
    defaults: HashMap<String, String>,
    sections: Vec<(String, HashMap<String, String>)>,
}

impl Ini {
    pub fn parse(text: &str) -> Result<Ini, IniError> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut ini = Ini::default();
        // Index into `sections`, or None for [DEFAULT].
        let mut current: Option<Option<usize>> = None;
        let mut last_key: Option<String> = None;
        let mut last_indent = 0usize;

        for (idx, raw_line) in text.lines().enumerate() {
            let line_no = idx + 1;
            let trimmed = raw_line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
                if trimmed.is_empty() {
                    last_key = None;
                }
                continue;
            }
            let indent = raw_line.len() - raw_line.trim_start().len();

            // Continuation of the previous value.
            if let (Some(sec), Some(key)) = (current, last_key.as_ref()) {
                if indent > last_indent {
                    let map = ini.map_mut(sec);
                    if let Some(value) = map.get_mut(key) {
                        value.push('\n');
                        value.push_str(trimmed);
                    }
                    continue;
                }
            }

            if trimmed.starts_with('[') {
                if let Some(end) = trimmed.rfind(']') {
                    if end > 1 {
                        let name = trimmed[1..end].to_string();
                        if name == "DEFAULT" {
                            current = Some(None);
                        } else {
                            if ini.sections.iter().any(|(n, _)| *n == name) {
                                return Err(IniError {
                                    line: line_no,
                                    message: format!("section [{name}] appears twice"),
                                });
                            }
                            ini.sections.push((name, HashMap::new()));
                            current = Some(Some(ini.sections.len() - 1));
                        }
                        last_key = None;
                        continue;
                    }
                }
            }

            let Some(sec) = current else {
                return Err(IniError {
                    line: line_no,
                    message: format!("'{trimmed}' is outside any [section]"),
                });
            };

            let delim = trimmed.find(['=', ':']);
            let Some(pos) = delim else {
                return Err(IniError {
                    line: line_no,
                    message: format!("expected 'key = value', found '{trimmed}'"),
                });
            };
            let key = trimmed[..pos].trim().to_lowercase();
            let value = trimmed[pos + 1..].trim().to_string();
            if key.is_empty() {
                return Err(IniError {
                    line: line_no,
                    message: format!("missing key name in '{trimmed}'"),
                });
            }
            let map = ini.map_mut(sec);
            if map.contains_key(&key) {
                return Err(IniError {
                    line: line_no,
                    message: format!("key '{key}' appears twice in the same section"),
                });
            }
            map.insert(key.clone(), value);
            last_key = Some(key);
            last_indent = indent;
        }
        Ok(ini)
    }

    fn map_mut(&mut self, sec: Option<usize>) -> &mut HashMap<String, String> {
        match sec {
            None => &mut self.defaults,
            Some(i) => &mut self.sections[i].1,
        }
    }

    /// Section names in file order (without `DEFAULT`).
    pub fn section_names(&self) -> Vec<String> {
        self.sections.iter().map(|(n, _)| n.clone()).collect()
    }

    pub fn has_section(&self, name: &str) -> bool {
        self.sections.iter().any(|(n, _)| n == name)
    }

    /// All keys of a section, with `[DEFAULT]` values filled in.
    pub fn section(&self, name: &str) -> Option<HashMap<String, String>> {
        let (_, map) = self.sections.iter().find(|(n, _)| n == name)?;
        let mut out = self.defaults.clone();
        out.extend(map.iter().map(|(k, v)| (k.clone(), v.clone())));
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_example_layout() {
        let ini = Ini::parse(
            "\u{feff}; comment\n[gateway]\nlisten_host = 0.0.0.0\nLog_Level: INFO\n\n[serial_port_1]\nname = Seplos\n# x\nrequest_terminator = \\r\n",
        )
        .unwrap();
        assert_eq!(ini.section_names(), vec!["gateway", "serial_port_1"]);
        let g = ini.section("gateway").unwrap();
        assert_eq!(g["listen_host"], "0.0.0.0");
        assert_eq!(g["log_level"], "INFO");
        assert_eq!(
            ini.section("serial_port_1").unwrap()["request_terminator"],
            "\\r"
        );
    }

    #[test]
    fn inline_semicolon_is_part_of_value() {
        let ini = Ini::parse("[a]\nk = v ; not a comment\n").unwrap();
        assert_eq!(ini.section("a").unwrap()["k"], "v ; not a comment");
    }

    #[test]
    fn defaults_and_continuation() {
        let ini = Ini::parse("[DEFAULT]\nbaudrate = 9600\n[p]\nhosts = a,\n  b\n").unwrap();
        let p = ini.section("p").unwrap();
        assert_eq!(p["baudrate"], "9600");
        assert_eq!(p["hosts"], "a,\nb");
    }

    #[test]
    fn rejects_duplicates_and_orphans() {
        assert!(Ini::parse("[a]\n[a]\n").is_err());
        assert!(Ini::parse("[a]\nk=1\nk=2\n").is_err());
        assert!(Ini::parse("k=1\n").is_err());
        assert!(Ini::parse("[a]\njustakey\n").is_err());
    }
}
