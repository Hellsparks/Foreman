//! `cargo xtask orca-schema [--tag v2.5.3] [--out <file>]`
//!
//! Builds Foreman's OrcaSlicer settings schema (label, tooltip, type, min/max, enum,
//! category, and which preset holds the key) from Orca's own sources at a release
//! tag: `src/libslic3r/PrintConfig.cpp` (the definitions) and `Preset.cpp` (which
//! keys live in the process, filament and machine presets). The sources are
//! downloaded with `curl` into `.dev-logs/scratch/` (read-only use; nothing from
//! Orca is committed except the generated JSON).
//!
//! Output: `crates/foreman-core/assets/orca_settings_schema.json`.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    process::Command,
};

use serde_json::{json, Map, Value};

const DEFAULT_TAG: &str = "v2.5.3";
const DEFAULT_OUT: &str = "crates/foreman-core/assets/orca_settings_schema.json";
const RAW: &str = "https://raw.githubusercontent.com/OrcaSlicer/OrcaSlicer";

pub fn run(args: Vec<String>) {
    let mut tag = DEFAULT_TAG.to_owned();
    let mut out = PathBuf::from(DEFAULT_OUT);
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--tag" => tag = it.next().unwrap_or_else(|| die("--tag needs a value")),
            "--out" => out = PathBuf::from(it.next().unwrap_or_else(|| die("--out needs a value"))),
            other => die(&format!("unknown argument {other}")),
        }
    }
    let scratch = PathBuf::from(".dev-logs/scratch");
    if let Err(e) = std::fs::create_dir_all(&scratch) {
        die(&format!("{}: {e}", scratch.display()));
    }
    let print_config = fetch(&tag, "src/libslic3r/PrintConfig.cpp", &scratch);
    let preset = fetch(&tag, "src/libslic3r/Preset.cpp", &scratch);
    let owners = preset_owners(&preset);
    let defs = parse_defs(&print_config);
    let mut settings = Vec::new();
    for (key, def) in defs {
        let Some(owner) = owners.get(&key) else {
            continue;
        };
        let mut d = def;
        d.insert("key".into(), json!(key));
        d.insert("preset".into(), json!(owner));
        settings.push(Value::Object(d));
    }
    let doc = json!({
        "orca_version": tag.trim_start_matches('v'),
        "generated_by": "cargo xtask orca-schema",
        "settings": settings,
    });
    let text = match serde_json::to_string_pretty(&doc) {
        Ok(t) => t,
        Err(e) => die(&format!("json: {e}")),
    };
    if let Some(p) = out.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    if let Err(e) = std::fs::write(&out, text + "\n") {
        die(&format!("{}: {e}", out.display()));
    }
    println!(
        "orca-schema: {} settings from OrcaSlicer {tag} → {}",
        doc["settings"].as_array().map_or(0, Vec::len),
        out.display()
    );
}

fn die(msg: &str) -> ! {
    eprintln!("orca-schema: {msg}");
    std::process::exit(1);
}

fn fetch(tag: &str, path: &str, scratch: &Path) -> String {
    let name = Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let dest = scratch.join(format!("{}-{tag}", name));
    if !dest.is_file() {
        let url = format!("{RAW}/{tag}/{path}");
        let ok = Command::new("curl")
            .args(["-fsSL", "-o"])
            .arg(&dest)
            .arg(&url)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ok {
            die(&format!("could not download {url}"));
        }
    }
    std::fs::read_to_string(&dest).unwrap_or_else(|e| die(&format!("{}: {e}", dest.display())))
}

/// String literals in a C++ expression, concatenated and unescaped.
fn literals(expr: &str) -> Option<String> {
    let mut out = String::new();
    let mut found = false;
    let mut chars = expr.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '"' {
            continue;
        }
        found = true;
        while let Some(c) = chars.next() {
            match c {
                '"' => break,
                '\\' => match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some(o) => out.push(o),
                    None => {}
                },
                o => out.push(o),
            }
        }
    }
    found.then_some(out)
}

/// Split a C++ block into statements at `;` outside string literals.
fn statements(block: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_str = false;
    let mut esc = false;
    for c in block.chars() {
        cur.push(c);
        if in_str {
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                in_str = false;
            }
        } else if c == '"' {
            in_str = true;
        } else if c == ';' {
            out.push(std::mem::take(&mut cur));
        }
    }
    out
}

/// Drop `// …` comments outside strings, line by line.
fn strip_comments(src: &str) -> String {
    src.lines()
        .map(|l| {
            let mut in_str = false;
            let mut esc = false;
            let b: Vec<char> = l.chars().collect();
            for i in 0..b.len() {
                let c = b[i];
                if in_str {
                    if esc {
                        esc = false;
                    } else if c == '\\' {
                        esc = true;
                    } else if c == '"' {
                        in_str = false;
                    }
                } else if c == '"' {
                    in_str = true;
                } else if c == '/' && b.get(i + 1) == Some(&'/') {
                    return b[..i].iter().collect::<String>();
                }
            }
            l.to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn type_name(co: &str) -> (&'static str, bool) {
    let co = co.trim().trim_start_matches("co");
    match co {
        "Float" => ("float", false),
        "Floats" => ("float", true),
        "Int" => ("int", false),
        "Ints" => ("int", true),
        "Bool" => ("bool", false),
        "Bools" => ("bool", true),
        "String" => ("string", false),
        "Strings" => ("string", true),
        "Percent" => ("percent", false),
        "Percents" => ("percent", true),
        "FloatOrPercent" => ("float_or_percent", false),
        "FloatsOrPercents" => ("float_or_percent", true),
        "Point" => ("point", false),
        "Points" => ("point", true),
        "Point3" => ("point3", false),
        "Enum" => ("enum", false),
        "Enums" => ("enum", true),
        _ => ("other", false),
    }
}

fn number(expr: &str) -> Option<f64> {
    let t = expr
        .trim()
        .trim_end_matches(';')
        .trim()
        .trim_end_matches(['f', 'F']);
    t.parse().ok()
}

/// key → definition fields, from every `this->add(…)` before the CLI section.
fn parse_defs(src: &str) -> BTreeMap<String, Map<String, Value>> {
    let src = strip_comments(src);
    let end = src
        .find("CLIActionsConfigDef::CLIActionsConfigDef")
        .unwrap_or(src.len());
    let src = &src[..end];
    let mut starts: Vec<usize> = Vec::new();
    for pat in ["this->add(", "this->add_nullable("] {
        let mut from = 0;
        while let Some(i) = src[from..].find(pat) {
            starts.push(from + i);
            from += i + pat.len();
        }
    }
    starts.sort_unstable();
    let mut out = BTreeMap::new();
    for (n, &s) in starts.iter().enumerate() {
        let e = starts.get(n + 1).copied().unwrap_or(src.len());
        let block = &src[s..e];
        let Some(open) = block.find('(') else {
            continue;
        };
        let Some(close) = block.find(')') else {
            continue;
        };
        let head = &block[open + 1..close];
        let Some((k, co)) = head.split_once(',') else {
            continue;
        };
        let Some(key) = literals(k) else { continue };
        let (ty, multi) = type_name(co);
        let mut d = Map::new();
        d.insert("type".into(), json!(ty));
        d.insert("multi".into(), json!(multi));
        if block.starts_with("this->add_nullable(") {
            d.insert("nullable".into(), json!(true));
        }
        let mut enum_values: Vec<String> = Vec::new();
        let mut enum_labels: Vec<String> = Vec::new();
        for st in statements(&block[close..]) {
            let st = st.trim();
            let Some(rest) = st.split("def->").nth(1) else {
                continue;
            };
            let (field, value) = match rest.split_once('=') {
                Some((f, v)) if !f.contains('(') => (f.trim(), v),
                _ => (rest.split(['.', '(']).next().unwrap_or("").trim(), rest),
            };
            match field {
                "label" | "full_label" | "category" | "tooltip" | "sidetext" => {
                    if let Some(s) = literals(value) {
                        d.insert(field.into(), json!(s));
                    }
                }
                "min" | "max" => {
                    if let Some(v) = number(value) {
                        d.insert(field.into(), json!(v));
                    }
                }
                "mode" => {
                    let m = value.trim().trim_end_matches(';').trim();
                    let m = m.trim_start_matches("com").to_ascii_lowercase();
                    d.insert("mode".into(), json!(m));
                }
                "enum_values" if rest.contains("push_back") => {
                    if let Some(s) = literals(value) {
                        enum_values.push(s);
                    }
                }
                "enum_values" => {
                    // `= { "a", "b" }`: each literal separately.
                    for part in value.split(',') {
                        if let Some(s) = literals(part) {
                            enum_values.push(s);
                        }
                    }
                }
                "enum_labels" if rest.contains("push_back") => {
                    if let Some(s) = literals(value) {
                        enum_labels.push(s);
                    }
                }
                _ => {}
            }
        }
        if !enum_values.is_empty() {
            d.insert("enum_values".into(), json!(enum_values));
        }
        if !enum_labels.is_empty() {
            d.insert("enum_labels".into(), json!(enum_labels));
        }
        out.insert(key, d);
    }
    out
}

/// key → "process" | "filament" | "machine", from Preset.cpp's option lists.
fn preset_owners(src: &str) -> BTreeMap<String, &'static str> {
    let src = strip_comments(src);
    let mut out = BTreeMap::new();
    for (list, owner) in [
        ("s_Preset_print_options", "process"),
        ("s_Preset_filament_options", "filament"),
        ("s_Preset_printer_options", "machine"),
        ("s_Preset_machine_limits_options", "machine"),
    ] {
        let decl = format!("static std::vector<std::string> {list}");
        let Some(i) = src.find(&decl) else {
            die(&format!("Preset.cpp: {list} not found"));
        };
        let Some(open) = src[i..].find('{') else {
            continue;
        };
        let Some(close) = src[i + open..].find("};") else {
            continue;
        };
        let body = &src[i + open + 1..i + open + close];
        let keys: BTreeSet<String> = body.split(',').filter_map(literals).collect();
        for k in keys {
            out.entry(k).or_insert(owner);
        }
    }
    out
}
