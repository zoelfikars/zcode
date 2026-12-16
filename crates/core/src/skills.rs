//! Skills: folder berisi `SKILL.md`. Hanya nama dan deskripsinya yang ikut di system prompt; isinya
//! baru dimuat saat model memanggil tool `skill`, jadi banyak skill tidak membebani context.
//!
//! Dicari di `~/.claude/skills`, `~/.zcode/skills`, lalu `<project>/.claude/skills`,
//! `<project>/.zcode/skills` (yang belakangan menimpa nama yang sama).

use crate::error::{Error, Result};
use crate::tools::ToolDef;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

const MAX_BYTES: u64 = 64 * 1024;
const MAX_SKILLS: usize = 50;
const MAX_DESCRIPTION: usize = 300;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub scope: &'static str,
    /// Path `SKILL.md`.
    pub path: String,
}

fn home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from)
}

pub fn list(folder: Option<&Path>) -> Vec<Skill> {
    list_from(home().as_deref(), folder)
}

fn list_from(home: Option<&Path>, folder: Option<&Path>) -> Vec<Skill> {
    let mut found = BTreeMap::new();
    for (root, scope) in [(home, "global"), (folder, "project")] {
        let Some(root) = root else { continue };
        for dir in [".claude", ".zcode"] {
            let Ok(entries) = std::fs::read_dir(root.join(dir).join("skills")) else { continue };
            for folder in entries.flatten().map(|e| e.path()) {
                if let Some(s) = read(&folder, scope) {
                    found.insert(s.name.clone(), s);
                }
            }
        }
    }
    found.into_values().take(MAX_SKILLS).collect()
}

fn read_text(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return None;
    }
    Some(std::fs::read_to_string(path).ok()?.replace("\r\n", "\n").trim_start_matches('\u{feff}').to_string())
}

/// `description:` di frontmatter, termasuk bentuk YAML berbaris-baris (`>`, `|`, atau baris menjorok).
fn description(front: &str) -> Option<String> {
    let mut lines = front.lines().skip_while(|l| !l.starts_with("description:"));
    let first = lines.next()?.trim_start_matches("description:").trim();
    let mut text = if matches!(first, ">" | "|" | ">-" | "|-") { String::new() } else { first.to_string() };
    for l in lines.take_while(|l| l.starts_with([' ', '\t'])) {
        text.push(' ');
        text.push_str(l.trim());
    }
    let text = text.trim().trim_matches(['"', '\'']).to_string();
    (!text.is_empty()).then_some(text)
}

fn split_front(text: &str) -> (&str, &str) {
    text.strip_prefix("---\n").and_then(|rest| rest.split_once("\n---")).map_or(("", text), |(f, b)| (f, b))
}

fn read(folder: &Path, scope: &'static str) -> Option<Skill> {
    let name = folder.file_name()?.to_str()?.to_string();
    let path = folder.join("SKILL.md");
    let text = read_text(&path)?;
    let (front, body) = split_front(&text);
    let description = description(front)
        .unwrap_or_else(|| body.trim().lines().next().unwrap_or("").trim_start_matches('#').trim().to_string());
    Some(Skill {
        name,
        description: description.chars().take(MAX_DESCRIPTION).collect(),
        scope,
        path: path.to_string_lossy().into_owned(),
    })
}

/// Bagian system prompt yang memberi tahu model skill apa saja yang ada.
pub(crate) fn prompt(skills: &[Skill]) -> String {
    if skills.is_empty() {
        return String::new();
    }
    let mut s = String::from(
        "\nSkills are task-specific instructions you can load. When a request matches one, call the `skill` tool \
with its name BEFORE doing the work, then follow what it says.\n",
    );
    for k in skills {
        s.push_str(&format!("- {}: {}\n", k.name, k.description));
    }
    s
}

pub(crate) fn definition() -> ToolDef {
    ToolDef {
        name: "skill".into(),
        description: "Load the instructions of a skill listed in the system prompt. Pass `file` to read another file \
from that skill's folder when its instructions refer to one."
            .into(),
        schema: json!({
            "type": "object",
            "properties": {
                "name": {"type": "string", "description": "Skill name"},
                "file": {"type": "string", "description": "Optional file inside the skill folder (default SKILL.md)"}
            },
            "required": ["name"]
        }),
    }
}

/// Jalankan tool `skill`. File tambahan dibatasi di dalam folder skill itu.
pub(crate) fn run(skills: &[Skill], args: &Value) -> Result<String> {
    let name = args["name"].as_str().unwrap_or("");
    let skill = skills.iter().find(|s| s.name == name).ok_or_else(|| Error::msg(format!("unknown skill: {name}")))?;
    let dir = Path::new(&skill.path).parent().ok_or_else(|| Error::msg("invalid skill path"))?;
    let file = args["file"].as_str().filter(|f| !f.is_empty()).unwrap_or("SKILL.md");
    let root = dir.canonicalize()?;
    let target = root.join(file).canonicalize().map_err(|_| Error::msg(format!("{file} not found in skill {name}")))?;
    if !target.starts_with(&root) {
        return Err(Error::msg("file is outside the skill folder"));
    }
    read_text(&target).ok_or_else(|| Error::msg(format!("cannot read {file} (missing or too large)")))
}

/// Buat `<root>/.zcode/skills/<name>/SKILL.md`; tidak pernah menimpa.
pub fn create(folder: Option<&Path>, scope: &str, name: &str, description: &str, body: &str) -> Result<String> {
    let root = match scope {
        "project" => folder.ok_or_else(|| Error::msg("this session has no project folder"))?.to_path_buf(),
        "global" => home().ok_or_else(|| Error::msg("home folder not found"))?,
        other => return Err(Error::msg(format!("unknown scope: {other}"))),
    };
    create_in(&root, name, description, body)
}

fn create_in(root: &Path, name: &str, description: &str, body: &str) -> Result<String> {
    crate::custom::check_name(name)?;
    let description = description.split_whitespace().collect::<Vec<_>>().join(" ");
    if description.is_empty() || body.trim().is_empty() {
        return Err(Error::msg("description and instructions are both required"));
    }
    let dir = root.join(".zcode").join("skills").join(name);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("SKILL.md");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|e| Error::msg(format!("cannot create {}: {e}", path.display())))?;
    file.write_all(format!("---\nname: {name}\ndescription: {description}\n---\n{}\n", body.trim()).as_bytes())?;
    Ok(path.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_loads_and_stays_inside_the_skill_folder() {
        let root = std::env::temp_dir().join(format!("zcode-skill-{}", std::process::id()));
        let write = |rel: &str, content: &str| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, content).unwrap();
        };
        write("proj/.claude/skills/rilis/SKILL.md", "---\r\nname: rilis\r\ndescription: >\r\n  Cara merilis\r\n  aplikasi\r\n---\r\nLangkah 1\r\n");
        write("proj/.claude/skills/rilis/catatan.md", "isi catatan");
        write("proj/rahasia.txt", "jangan");
        let proj = root.join("proj");
        create_in(&proj, "uji", "Menguji", "jalankan tes").unwrap();
        assert!(create_in(&proj, "uji", "x", "y").is_err());
        assert!(create_in(&proj, "../x", "x", "y").is_err());

        let skills = list_from(None, Some(&proj));
        assert_eq!(skills.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["rilis", "uji"]);
        assert_eq!(skills[0].description, "Cara merilis aplikasi");
        assert!(run(&skills, &json!({"name": "rilis"})).unwrap().contains("Langkah 1"));
        assert_eq!(run(&skills, &json!({"name": "rilis", "file": "catatan.md"})).unwrap(), "isi catatan");
        assert!(run(&skills, &json!({"name": "rilis", "file": "../../../rahasia.txt"})).is_err());
        assert!(run(&skills, &json!({"name": "tidak-ada"})).is_err());
        std::fs::remove_dir_all(&root).ok();
    }
}
