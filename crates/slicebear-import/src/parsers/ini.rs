//! Shared INI / Klipper-style config parser supporting `[section]` headers,
//! `#` and `;` comments, `=` and `:` key separators, indented multiline values,
//! and Klipper `#*#` SAVE_CONFIG blocks.

use std::collections::BTreeMap;

#[derive(Debug, Clone)]
pub struct IniSection {
    pub name: String,
    pub entries: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default)]
pub struct IniDocument {
    pub root: BTreeMap<String, String>,
    pub sections: Vec<IniSection>,
}

impl IniDocument {
    pub fn find_section(&self, exact_name: &str) -> Option<&IniSection> {
        self.sections.iter().find(|s| s.name == exact_name)
    }

    pub fn sections_with_prefix(&self, prefix: &str) -> Vec<&IniSection> {
        self.sections
            .iter()
            .filter(|s| s.name.starts_with(prefix))
            .collect()
    }
}

pub fn parse_ini(
    text: &str,
    allow_colon_sep: bool,
    unwrap_klipper_save_config: bool,
) -> IniDocument {
    let mut doc = IniDocument::default();
    let mut current_idx: Option<usize> = None;
    let mut last_key: Option<String> = None;

    for raw_line in text.lines() {
        let mut line = raw_line.trim_end_matches('\r');

        if unwrap_klipper_save_config {
            if let Some(stripped) = line.strip_prefix("#*# ") {
                line = stripped;
            } else if line.trim() == "#*#" {
                continue;
            }
        }

        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }

        // Section header `[name]`
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            let sec_name = trimmed[1..trimmed.len() - 1].trim().to_string();
            doc.sections.push(IniSection {
                name: sec_name,
                entries: BTreeMap::new(),
            });
            current_idx = Some(doc.sections.len() - 1);
            last_key = None;
            continue;
        }

        // Indented continuation line (Klipper macros / calibrate / Moonraker lists)
        let is_indented = line.starts_with(' ') || line.starts_with('\t');
        if is_indented {
            if let Some(key) = &last_key {
                let target = match current_idx {
                    Some(i) => &mut doc.sections[i].entries,
                    None => &mut doc.root,
                };
                if let Some(existing) = target.get_mut(key) {
                    if !existing.is_empty() {
                        existing.push('\n');
                    }
                    existing.push_str(trimmed);
                    continue;
                }
            }
        }

        // Key-value pair (`key = value` or `key: value` when allowed)
        let split_pos = find_separator(trimmed, allow_colon_sep);
        if let Some(idx) = split_pos {
            let key = trimmed[..idx].trim().to_string();
            let val_raw = trimmed[idx + 1..].trim();
            let val = strip_inline_comment(val_raw).to_string();
            let target = match current_idx {
                Some(i) => &mut doc.sections[i].entries,
                None => &mut doc.root,
            };
            target.insert(key.clone(), val);
            last_key = Some(key);
        }
    }

    doc
}

fn find_separator(line: &str, allow_colon_sep: bool) -> Option<usize> {
    let eq = line.find('=');
    let colon = if allow_colon_sep {
        line.find(':')
    } else {
        None
    };
    match (eq, colon) {
        (Some(e), Some(c)) => Some(e.min(c)),
        (Some(e), None) => Some(e),
        (None, Some(c)) => Some(c),
        (None, None) => None,
    }
}

fn strip_inline_comment(val: &str) -> &str {
    // Do not strip inside G-code strings containing `;` comments unless preceded by ` # `
    if let Some(idx) = val.find(" # ") {
        val[..idx].trim_end()
    } else {
        val
    }
}
