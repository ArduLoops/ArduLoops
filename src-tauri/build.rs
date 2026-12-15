use std::fs;
use std::path::Path;

fn main() {
    println!("cargo::rustc-check-cfg=cfg(mobile)");
    embed_migrations();
    embed_skills();
    #[cfg(feature = "desktop")]
    tauri_build::build();
}

/// Embeds src-tauri/migrations/NNNN_name.sql in numeric order.
/// The packaged app has no migrations folder to scan at runtime.
fn embed_migrations() {
    println!("cargo:rerun-if-changed=migrations");
    let mut found = Vec::new();
    for entry in fs::read_dir("migrations").unwrap_or_else(|error| panic!("read migrations: {error}")) {
        let path = entry.unwrap_or_else(|error| panic!("read migrations: {error}")).path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("sql") {
            continue;
        }
        println!("cargo:rerun-if-changed={}", path.display());
        let stem = path.file_stem().and_then(|stem| stem.to_str()).unwrap_or("");
        let (number, name) = stem.split_once('_').unwrap_or_else(|| {
            panic!("migration {} must be NNNN_snake_name.sql", path.display());
        });
        if number.len() != 4 || !number.chars().all(|c| c.is_ascii_digit()) {
            panic!("migration {} must start with four digits", path.display());
        }
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') {
            panic!("migration {} name must be snake_case", path.display());
        }
        let version: i64 = number.parse().unwrap();
        let sql = fs::read_to_string(&path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
        found.push((version, name.to_string(), sql));
    }
    found.sort_by_key(|(version, _, _)| *version);
    if found.is_empty() {
        panic!("migrations directory has no SQL files");
    }
    for (index, (version, _, _)) in found.iter().enumerate() {
        let expected = index as i64 + 1;
        if *version != expected {
            panic!("migration versions must be contiguous from 0001; expected {expected:04}, found {version:04}");
        }
    }
    let mut code = String::from(
        "struct MigrationFn {\n    version: i64,\n    name: &'static str,\n    sql: &'static str,\n    run: fn(&Connection) -> Result<(), String>,\n}\n\n",
    );
    for (version, name, sql) in &found {
        let fn_name = format!("migration_{version:04}_{name}");
        let sql_const = format!("MIGRATION_{version:04}_SQL");
        code.push_str(&format!("const {sql_const}: &str = {};\n\n", rust_raw_string(sql)));
        code.push_str(&format!("fn {fn_name}(conn: &Connection) -> Result<(), String> {{\n"));
        code.push_str(&function_body(*version, &sql_const));
        code.push_str("}\n\n");
    }
    code.push_str("static MIGRATIONS: &[MigrationFn] = &[\n");
    for (version, name, _) in &found {
        let fn_name = format!("migration_{version:04}_{name}");
        let sql_const = format!("MIGRATION_{version:04}_SQL");
        code.push_str(&format!(
            "    MigrationFn {{ version: {version}, name: \"{name}\", sql: {sql_const}, run: {fn_name} }},\n"
        ));
    }
    code.push_str("];\n");
    let dest = Path::new(&std::env::var("OUT_DIR").unwrap()).join("migrations.rs");
    fs::write(&dest, code).unwrap_or_else(|error| panic!("write {}: {error}", dest.display()));
}

/// The SQL runs one statement at a time (`run_sql`). The baseline also adds columns that an
/// older table may already lack, so those ALTERs are not in the SQL file.
fn function_body(version: i64, sql_const: &str) -> String {
    let mut body = format!("    run_sql(conn, {sql_const})?;\n");
    if version == 1 {
        body.push_str("    repair_baseline(conn)?;\n");
    }
    body.push_str("    Ok(())\n");
    body
}

/// Embeds ../skills/ROOT.md and every other ../skills/*.md as a loadable skill. The packaged app does not read that
/// folder at runtime. A running bridge picks up a change to these embedded skills only when cargo runs again.
///
/// A skill file opens with a front matter block of three lines: `name:`, `when:` and `tools:` (comma separated).
/// ROOT.md is sent on every turn; its `<!-- skills -->` line becomes the catalog: each skill, when it applies, and
/// its tool names. A skill body is sent only after that skill is loaded, together with its tools.
fn embed_skills() {
    let dir = Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../skills");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<_> = fs::read_dir(&dir)
        .unwrap_or_else(|error| panic!("read {}: {error}", dir.display()))
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "md"))
        .collect();
    files.sort();
    let mut skills = Vec::new();
    for path in &files {
        println!("cargo:rerun-if-changed={}", path.display());
        if path.file_name().is_some_and(|name| name == "ROOT.md") {
            continue;
        }
        let text = fs::read_to_string(path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
        let text = text.replace("\r\n", "\n");
        let rest = text.strip_prefix("---\n").unwrap_or_else(|| panic!("{}: front matter missing", path.display()));
        let (head, body) = rest.split_once("\n---\n").unwrap_or_else(|| panic!("{}: front matter not closed", path.display()));
        let field = |key: &str| {
            head.lines()
                .find_map(|line| line.strip_prefix(&format!("{key}:")))
                .map(|value| value.trim().to_string())
                .unwrap_or_else(|| panic!("{}: `{key}:` missing", path.display()))
        };
        let name = field("name");
        let stem = path.file_stem().unwrap().to_string_lossy().to_string();
        assert_eq!(name, stem, "{}: name must match the file name", path.display());
        let tools: Vec<String> = field("tools").split(',').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect();
        skills.push((name, field("when"), tools, body.trim().to_string()));
    }
    let root_path = dir.join("ROOT.md");
    let root = fs::read_to_string(&root_path).unwrap_or_else(|error| panic!("read {}: {error}", root_path.display())).replace("\r\n", "\n");
    let catalog: String = skills
        .iter()
        .map(|(name, when, tools, _)| {
            let names: Vec<String> = tools.iter().map(|t| format!("`{t}`")).collect();
            if names.is_empty() {
                format!("- `{name}` — {when} No tools: its text only.")
            } else {
                format!("- `{name}` — {when} Tools: {}.", names.join(", "))
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(root.contains("<!-- skills -->"), "ROOT.md needs a <!-- skills --> line for the skill catalog");
    let root = root.replace("<!-- skills -->", &catalog);
    let mut code = format!("const SKILL_ROOT: &str = {};\n", rust_raw_string(&root));
    code.push_str("const SKILLS: &[SkillDoc] = &[\n");
    for (name, when, tools, body) in &skills {
        let list: Vec<String> = tools.iter().map(|t| format!("{t:?}")).collect();
        code.push_str(&format!(
            "    SkillDoc {{ name: {name:?}, when: {}, tools: &[{}], body: {} }},\n",
            rust_raw_string(when),
            list.join(", "),
            rust_raw_string(body)
        ));
    }
    code.push_str("];\n");
    let dest = Path::new(&std::env::var("OUT_DIR").unwrap()).join("skills.rs");
    fs::write(&dest, code).unwrap_or_else(|error| panic!("write {}: {error}", dest.display()));
}

fn rust_raw_string(value: &str) -> String {
    let mut hashes = 1;
    loop {
        let fence = "#".repeat(hashes);
        if !value.contains(&format!("\"{fence}")) {
            return format!("r{fence}\"{value}\"{fence}");
        }
        hashes += 1;
    }
}
