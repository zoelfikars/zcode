//! Tool `patch`: banyak perubahan di banyak file dalam satu panggilan (format "*** Begin Patch", sama seperti opencode).

use crate::error::{Error, Result};
use crate::tools::{resolve, resolve_for_write};
use std::{fs, path::Path};

enum Op {
    Add(String, String),
    Delete(String),
    Update { path: String, to: Option<String>, chunks: Vec<Chunk> },
}

#[derive(Default)]
struct Chunk {
    header: Option<String>,
    old: Vec<String>,
    new: Vec<String>,
    eof: bool,
}

fn parse(patch: &str) -> Result<Vec<Op>> {
    let lines: Vec<&str> = patch.lines().map(|l| l.trim_end_matches('\r')).collect();
    let (Some(start), Some(end)) = (
        lines.iter().position(|l| l.trim() == "*** Begin Patch"),
        lines.iter().rposition(|l| l.trim() == "*** End Patch"),
    ) else {
        return Err(Error::msg("patch must start with `*** Begin Patch` and end with `*** End Patch`"));
    };
    let mut ops: Vec<Op> = Vec::new();
    for &l in &lines[start + 1..end] {
        if let Some(p) = l.strip_prefix("*** Add File: ") {
            ops.push(Op::Add(p.trim().into(), String::new()));
        } else if let Some(p) = l.strip_prefix("*** Delete File: ") {
            ops.push(Op::Delete(p.trim().into()));
        } else if let Some(p) = l.strip_prefix("*** Update File: ") {
            ops.push(Op::Update { path: p.trim().into(), to: None, chunks: vec![] });
        } else if let (Some(p), Some(Op::Update { to, .. })) = (l.strip_prefix("*** Move to: "), ops.last_mut()) {
            *to = Some(p.trim().into());
        } else {
            match ops.last_mut() {
                Some(Op::Add(_, content)) => {
                    let line = l.strip_prefix('+').ok_or_else(|| Error::msg("every line of an added file must start with `+`"))?;
                    content.push_str(line);
                    content.push('\n');
                }
                Some(Op::Update { chunks, .. }) => {
                    if l == "*** End of File" {
                        if let Some(c) = chunks.last_mut() {
                            c.eof = true;
                        }
                    } else if let Some(h) = l.strip_prefix("@@") {
                        chunks.push(Chunk { header: Some(h.trim().to_string()).filter(|h| !h.is_empty()), ..Default::default() });
                    } else {
                        if chunks.last().is_none() {
                            chunks.push(Chunk::default());
                        }
                        let c = chunks.last_mut().unwrap();
                        match l.split_at_checked(1) {
                            Some(("+", t)) => c.new.push(t.into()),
                            Some(("-", t)) => c.old.push(t.into()),
                            Some((" ", t)) => (c.old.push(t.into()), c.new.push(t.into())).0,
                            _ if l.is_empty() => (c.old.push(String::new()), c.new.push(String::new())).0,
                            _ => return Err(Error::msg(format!("unexpected line in patch: {l}"))),
                        }
                    }
                }
                _ if l.trim().is_empty() => {}
                _ => return Err(Error::msg(format!("unexpected line in patch: {l}"))),
            }
        }
    }
    if ops.is_empty() {
        return Err(Error::msg("patch has no file operations"));
    }
    Ok(ops)
}

/// Semua path yang disentuh patch (untuk checkpoint dan ringkasan).
pub fn paths(patch: &str) -> Vec<String> {
    patch
        .lines()
        .filter_map(|l| {
            ["*** Add File: ", "*** Delete File: ", "*** Update File: ", "*** Move to: "]
                .iter()
                .find_map(|p| l.trim_end().strip_prefix(p))
        })
        .map(|p| p.trim().to_string())
        .collect()
}

/// Cari `needle` mulai dari `from`: persis dulu, lalu abaikan spasi di ujung, lalu spasi di kedua sisi.
fn seek(hay: &[String], needle: &[String], from: usize, eof: bool) -> Option<usize> {
    if needle.is_empty() {
        return Some(if eof { hay.len() } else { from });
    }
    if needle.len() > hay.len() {
        return None;
    }
    let last = hay.len() - needle.len();
    let tiers: [fn(&str) -> &str; 3] = [|s| s, |s| s.trim_end(), |s| s.trim()];
    tiers.iter().find_map(|t| {
        let at = |i: &usize| hay[*i..*i + needle.len()].iter().zip(needle).all(|(a, b)| t(a) == t(b));
        if eof { Some(last).filter(at) } else { (from..=last).find(at) }
    })
}

fn update(content: &str, chunks: &[Chunk], path: &str) -> Result<String> {
    let crlf = content.contains("\r\n");
    let mut lines: Vec<String> = content.split('\n').map(|l| l.trim_end_matches('\r').to_string()).collect();
    let trailing = lines.last().is_some_and(|l| l.is_empty());
    if trailing {
        lines.pop();
    }
    let mut cursor = 0;
    for c in chunks {
        if let Some(h) = &c.header {
            let at = (cursor..lines.len()).find(|&i| lines[i].trim() == h.as_str());
            cursor = at.ok_or_else(|| Error::msg(format!("{path}: context line `{h}` not found")))? + 1;
        }
        let at = seek(&lines, &c.old, cursor, c.eof).ok_or_else(|| {
            Error::msg(format!("{path}: could not find the lines to change (first: `{}`); read the file again", c.old.first().map_or("", |s| s.as_str())))
        })?;
        lines.splice(at..at + c.old.len(), c.new.iter().cloned());
        cursor = at + c.new.len();
    }
    let mut out = lines.join(if crlf { "\r\n" } else { "\n" });
    if trailing || lines.is_empty() {
        out.push_str(if crlf { "\r\n" } else { "\n" });
    }
    Ok(out)
}

/// Terapkan patch. Semua perubahan dihitung dulu; tidak ada file yang ditulis kalau salah satunya gagal.
pub fn apply(root: &Path, patch: &str) -> Result<String> {
    let mut writes: Vec<(std::path::PathBuf, Option<String>)> = Vec::new();
    let mut summary: Vec<String> = Vec::new();
    for op in parse(patch)? {
        match op {
            Op::Add(path, content) => {
                let p = resolve_for_write(root, &path)?;
                if p.exists() {
                    return Err(Error::msg(format!("{path} already exists; use Update File")));
                }
                writes.push((p, Some(content)));
                summary.push(format!("A {path}"));
            }
            Op::Delete(path) => {
                writes.push((resolve(root, &path)?, None));
                summary.push(format!("D {path}"));
            }
            Op::Update { path, to, chunks } => {
                let p = resolve(root, &path)?;
                let new = update(&String::from_utf8(fs::read(&p)?).map_err(|_| Error::msg(format!("{path} is not UTF-8 text")))?, &chunks, &path)?;
                match to {
                    Some(to) => {
                        writes.push((resolve_for_write(root, &to)?, Some(new)));
                        writes.push((p, None));
                        summary.push(format!("R {path} -> {to}"));
                    }
                    None => {
                        writes.push((p, Some(new)));
                        summary.push(format!("M {path}"));
                    }
                }
            }
        }
    }
    for (p, content) in writes {
        match content {
            Some(c) => {
                if let Some(dir) = p.parent() {
                    fs::create_dir_all(dir)?;
                }
                fs::write(&p, c)?;
            }
            None => fs::remove_file(&p)?,
        }
    }
    Ok(format!("Patch applied:\n{}", summary.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applies_add_update_move_delete_atomically() {
        let d = std::env::temp_dir().join(format!("zcode-patch-{}", std::process::id()));
        fs::remove_dir_all(&d).ok();
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("a.py"), "def greet():\n    print(\"Hi\")\n\nx = 1\n").unwrap();
        fs::write(d.join("old.txt"), "bye\n").unwrap();
        let patch = "*** Begin Patch\n*** Add File: new/n.txt\n+hello\n*** Update File: a.py\n*** Move to: b.py\n@@ def greet():\n-    print(\"Hi\")\n+    print(\"Hello\")\n*** Delete File: old.txt\n*** End Patch";
        apply(&d, patch).unwrap();
        assert_eq!(fs::read_to_string(d.join("new/n.txt")).unwrap(), "hello\n");
        assert_eq!(fs::read_to_string(d.join("b.py")).unwrap(), "def greet():\n    print(\"Hello\")\n\nx = 1\n");
        assert!(!d.join("a.py").exists() && !d.join("old.txt").exists());
        // falha di satu file: tidak ada yang berubah
        let bad = "*** Begin Patch\n*** Add File: z.txt\n+z\n*** Update File: b.py\n-nonexistent\n+x\n*** End Patch";
        assert!(apply(&d, bad).is_err());
        assert!(!d.join("z.txt").exists());
        assert_eq!(paths(patch), ["new/n.txt", "a.py", "b.py", "old.txt"]);
    }
}
