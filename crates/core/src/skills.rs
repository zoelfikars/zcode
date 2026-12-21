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

// ---------- pasang dari repository Git ----------

const MAX_FOUND: usize = 200;
const MAX_COPY_BYTES: u64 = 5 * 1024 * 1024;
const MAX_COPY_FILES: usize = 300;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    pub name: String,
    pub description: String,
    /// Folder skill relatif terhadap repo ("" = repo itu sendiri satu skill).
    pub path: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    pub id: String,
    pub skills: Vec<Candidate>,
}

/// Tempat repo yang baru di-clone menunggu dipilih user.
fn stash() -> PathBuf {
    std::env::temp_dir().join("zcode-skill-repos")
}

fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.chars().all(|c| c.is_ascii_hexdigit())
}

/// `owner/repo` atau URL https/ssh. Tidak boleh berawalan `-` atau berisi spasi (jadi argumen git), dan protokol
/// lain seperti `ext::` (menjalankan perintah) ditolak.
fn repo_url(repo: &str) -> Result<String> {
    let r = repo.trim();
    if r.is_empty() || r.starts_with('-') || r.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(Error::msg("enter a GitHub owner/repo or a Git repository URL"));
    }
    if r.contains("://") || r.starts_with("git@") {
        return if r.starts_with("https://") || r.starts_with("ssh://") || r.starts_with("git@") {
            Ok(r.to_string())
        } else {
            Err(Error::msg("only https:// and ssh:// repository URLs are supported"))
        };
    }
    let part = |s: &str| !s.is_empty() && !s.starts_with('.') && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    match r.split_once('/') {
        Some((owner, name)) if part(owner) && part(name.trim_end_matches(".git")) => Ok(format!("https://github.com/{owner}/{}.git", name.trim_end_matches(".git"))),
        _ => Err(Error::msg("enter a GitHub owner/repo or a Git repository URL")),
    }
}

/// Semua folder berisi `SKILL.md` di dalam `repo` (kedalaman maksimal 6, tanpa `.git` dan `node_modules`).
fn scan(repo: &Path, fallback_name: &str) -> Vec<Candidate> {
    fn walk(dir: &Path, repo: &Path, fallback: &str, depth: usize, out: &mut Vec<Candidate>) {
        if out.len() >= MAX_FOUND {
            return;
        }
        if let Some(s) = read(dir, "repo") {
            let rel = dir.strip_prefix(repo).unwrap_or(dir).to_string_lossy().replace('\\', "/");
            let name = if rel.is_empty() { fallback.to_string() } else { s.name };
            out.push(Candidate { name, description: s.description, path: rel });
        }
        if depth == 0 {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        let mut dirs: Vec<PathBuf> = entries
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()) && !matches!(e.file_name().to_str(), Some(".git" | "node_modules")))
            .map(|e| e.path())
            .collect();
        dirs.sort();
        for d in dirs {
            walk(&d, repo, fallback, depth - 1, out);
        }
    }
    let mut out = vec![];
    walk(repo, repo, fallback_name, 6, &mut out);
    out
}

/// Clone dangkal `repo` lalu cari skill di dalamnya. Hasilnya menunggu di folder sementara sampai `install` atau `discard`.
pub async fn find(repo: &str) -> Result<Found> {
    let url = repo_url(repo)?;
    let root = stash();
    std::fs::create_dir_all(&root)?;
    // sisa clone yang tidak pernah dipilih (aplikasi ditutup) dibuang setelah sejam
    for e in std::fs::read_dir(&root)?.flatten() {
        if e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age.as_secs() > 3600) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
    let id = uuid::Uuid::new_v4().simple().to_string();
    let dir = root.join(&id);
    let mut git = tokio::process::Command::new("git");
    git.args(["-c", "protocol.ext.allow=never", "clone", "--depth", "1", "--quiet", "--", &url])
        .arg(&dir)
        .env("GIT_TERMINAL_PROMPT", "0") // tanpa prompt yang tidak bisa dijawab
        .env("GIT_ALLOW_PROTOCOL", "https:ssh")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    if std::env::var_os("APPDIR").is_some() {
        git.env_remove("LD_LIBRARY_PATH");
    }
    let out = tokio::time::timeout(std::time::Duration::from_secs(300), git.output())
        .await
        .map_err(|_| Error::msg("cloning took too long"))?
        .map_err(|e| Error::msg(format!("cannot run git: {e}")))?;
    if !out.status.success() {
        let _ = std::fs::remove_dir_all(&dir);
        let why = String::from_utf8_lossy(&out.stderr);
        return Err(Error::msg(format!("cannot clone {url}: {}", why.lines().last().unwrap_or("git failed").trim())));
    }
    let name = url.trim_end_matches('/').rsplit(['/', ':']).next().unwrap_or("skill").trim_end_matches(".git").to_string();
    let skills = scan(&dir, &name);
    if skills.is_empty() {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(Error::msg("no skills (folders with a SKILL.md) found in this repository"));
    }
    Ok(Found { id, skills })
}

/// Buang clone sementara (user membatalkan).
pub fn discard(id: &str) {
    if valid_id(id) {
        let _ = std::fs::remove_dir_all(stash().join(id));
    }
}

fn copy_tree(src: &Path, dst: &Path, bytes: &mut u64, files: &mut usize) -> Result<()> {
    std::fs::create_dir_all(dst)?;
    for e in std::fs::read_dir(src)?.flatten() {
        let (from, ty) = (e.path(), e.file_type()?);
        let to = dst.join(e.file_name());
        // symlink dan .git tidak ikut: link bisa menunjuk keluar repo
        if ty.is_symlink() || e.file_name() == ".git" {
            continue;
        }
        if ty.is_dir() {
            copy_tree(&from, &to, bytes, files)?;
        } else {
            *bytes += e.metadata()?.len();
            *files += 1;
            if *bytes > MAX_COPY_BYTES || *files > MAX_COPY_FILES {
                return Err(Error::msg("this skill is too large to install (limit 5 MB / 300 files)"));
            }
            std::fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

/// Salin skill terpilih (`paths` dari `Found`) ke `<root>/.zcode/skills/<name>`. Tidak menimpa yang sudah ada, dan
/// tidak ada yang disalin kalau salah satunya bermasalah.
pub fn install(folder: Option<&Path>, scope: &str, id: &str, paths: &[String]) -> Result<Vec<String>> {
    if !valid_id(id) {
        return Err(Error::msg("invalid repository id"));
    }
    let repo = stash().join(id);
    if !repo.is_dir() {
        return Err(Error::msg("this repository is no longer available; find it again"));
    }
    let root = match scope {
        "project" => folder.ok_or_else(|| Error::msg("this session has no project folder"))?.to_path_buf(),
        "global" => home().ok_or_else(|| Error::msg("home folder not found"))?,
        other => return Err(Error::msg(format!("unknown scope: {other}"))),
    };
    let target = root.join(".zcode").join("skills");
    let found = scan(&repo, "skill");
    let mut plan = vec![];
    for rel in paths {
        let c = found.iter().find(|c| &c.path == rel).ok_or_else(|| Error::msg(format!("{rel} is not a skill of this repository")))?;
        let ok = !c.name.is_empty() && c.name.len() <= 64 && !c.name.starts_with('.') && c.name.chars().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'));
        if !ok {
            return Err(Error::msg(format!("{}: skill names may only use letters, digits, - _ and .", c.name)));
        }
        let dest = target.join(&c.name);
        if dest.exists() {
            return Err(Error::msg(format!("{} is already installed; delete it first to replace it", c.name)));
        }
        plan.push((repo.join(rel), dest, c.name.clone()));
    }
    for (src, dest, _) in &plan {
        copy_tree(src, dest, &mut 0, &mut 0)?;
    }
    Ok(plan.into_iter().map(|(_, _, name)| name).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Butuh jaringan dan `git`: `cargo test -- --ignored clones_a_public_repo`.
    #[tokio::test]
    #[ignore]
    async fn clones_a_public_repo() {
        let found = find("anthropics/skills").await.unwrap();
        assert!(!found.skills.is_empty());
        discard(&found.id);
        assert!(find("zcode-nonexistent-owner/nonexistent-repo-xyz").await.is_err());
    }

    #[test]
    fn repo_urls_are_normalised_and_unsafe_ones_refused() {
        assert_eq!(repo_url("anthropics/skills").unwrap(), "https://github.com/anthropics/skills.git");
        assert_eq!(repo_url(" owner/name.git ").unwrap(), "https://github.com/owner/name.git");
        assert_eq!(repo_url("https://github.com/a/b").unwrap(), "https://github.com/a/b");
        assert!(repo_url("git@github.com:a/b.git").is_ok());
        for bad in ["", "-oProxyCommand=x", "--upload-pack=x", "ext::sh -c id", "ext::curl", "file:///etc", "a/b/c", "../x", "a b/c", "http-only", "/abs/path"] {
            assert!(repo_url(bad).is_err(), "{bad:?} harus ditolak");
        }
    }

    #[test]
    fn finds_nested_skills_and_installs_only_the_picked_ones_without_overwriting() {
        let base = std::env::temp_dir().join(format!("zcode-skill-repo-{}", std::process::id()));
        std::fs::remove_dir_all(&base).ok();
        let id = "0123456789abcdef0123456789abcdef";
        let repo = stash().join(id);
        std::fs::remove_dir_all(&repo).ok();
        let write = |rel: &str, content: &str| {
            let p = repo.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, content).unwrap();
        };
        write("skills/rilis/SKILL.md", "---\nname: rilis\ndescription: Cara merilis\n---\nlangkah");
        write("skills/rilis/lampiran/catatan.md", "catatan");
        write("plugins/x/skills/review/SKILL.md", "---\ndescription: Review kode\n---\nisi");
        write(".git/skills/palsu/SKILL.md", "---\ndescription: jangan\n---\n");
        write("node_modules/pkg/SKILL.md", "---\ndescription: jangan\n---\n");
        let found = scan(&repo, "repo");
        assert_eq!(found.iter().map(|c| c.path.as_str()).collect::<Vec<_>>(), ["plugins/x/skills/review", "skills/rilis"]);
        assert_eq!(found[1].description, "Cara merilis");

        let proj = base.join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        let done = install(Some(&proj), "project", id, &["skills/rilis".into()]).unwrap();
        assert_eq!(done, ["rilis"]);
        assert_eq!(std::fs::read_to_string(proj.join(".zcode/skills/rilis/lampiran/catatan.md")).unwrap(), "catatan");
        assert!(!proj.join(".zcode/skills/review").exists(), "yang tidak dipilih tidak dipasang");
        assert!(install(Some(&proj), "project", id, &["skills/rilis".into()]).is_err(), "tidak menimpa");
        assert!(install(Some(&proj), "project", id, &["plugins/x/skills/review".into(), "../../etc".into()]).is_err());
        assert!(!proj.join(".zcode/skills/review").exists(), "salah satu bermasalah: tidak ada yang disalin");
        assert!(install(Some(&proj), "project", "../x", &[]).is_err());
        discard(id);
        assert!(!repo.exists());
        std::fs::remove_dir_all(&base).ok();
    }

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
