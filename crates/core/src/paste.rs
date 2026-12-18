//! Lampiran dari clipboard / drag-and-drop: gambar dan file teks. Isinya dikirim UI, bukan dibaca dari disk.

use crate::error::{Error, Result};
use crate::provider::Part;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::Path;

const MAX_ITEMS: usize = 10;
const MAX_TEXT: usize = 200 * 1024;
const MAX_IMAGE_BASE64: usize = 7 * 1024 * 1024; // kira-kira 5 MB gambar

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum Pasted {
    Text { name: String, content: String },
    Image { name: String, media_type: String, data: String },
}

/// Nama ikut masuk ke penanda `<file path="…">`, jadi karakter yang bisa merusaknya dibuang.
fn clean(name: &str) -> String {
    let name: String = name.chars().filter(|c| !c.is_control() && !matches!(c, '"' | '<' | '>')).take(80).collect();
    if name.trim().is_empty() { "pasted".into() } else { name }
}

pub(crate) fn parts(items: &[Pasted]) -> Result<Vec<Part>> {
    if items.len() > MAX_ITEMS {
        return Err(Error::msg(format!("at most {MAX_ITEMS} attachments per message")));
    }
    items
        .iter()
        .map(|item| match item {
            Pasted::Text { name, content } => {
                if content.len() > MAX_TEXT {
                    return Err(Error::msg(format!("{} is larger than 200 KB", clean(name))));
                }
                Ok(Part::File { path: clean(name), content: content.clone(), pasted: true })
            }
            Pasted::Image { name, media_type, data } => {
                if !matches!(media_type.as_str(), "image/png" | "image/jpeg" | "image/gif" | "image/webp") {
                    return Err(Error::msg(format!("unsupported image type: {media_type}")));
                }
                let base64 = data.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='));
                if data.is_empty() || data.len() > MAX_IMAGE_BASE64 || !base64 {
                    return Err(Error::msg(format!("{} is not a valid image under 5 MB", clean(name))));
                }
                Ok(Part::Image { name: clean(name), media_type: media_type.clone(), data: data.clone() })
            }
        })
        .collect()
}

/// File / folder dari dialog pilih (chat biasa). File jadi satu lampiran; folder digabung jadi satu lampiran teks
/// berisi semua file teksnya (sesuai .gitignore), dipotong di batas ukuran lampiran.
pub fn from_paths(paths: &[String]) -> Result<Vec<Pasted>> {
    paths
        .iter()
        .map(|s| {
            let p = Path::new(s);
            let name = p.file_name().map_or_else(|| s.clone(), |n| n.to_string_lossy().into_owned());
            if p.is_dir() {
                let mut content = String::new();
                for rel in crate::tools::list_files(p)? {
                    let left = MAX_TEXT.saturating_sub(content.len());
                    if left < 64 {
                        content.push_str("\n…[folder truncated]");
                        break;
                    }
                    let mut buf = Vec::new();
                    let Ok(f) = std::fs::File::open(p.join(&rel)) else { continue };
                    if f.take(left as u64).read_to_end(&mut buf).is_err() || crate::tools::looks_binary(&buf) {
                        continue;
                    }
                    content.push_str(&format!("=== {rel} ===\n{}\n\n", String::from_utf8_lossy(&buf)));
                }
                return Ok(Pasted::Text { name, content });
            }
            let bytes = std::fs::read(p)?;
            let media = match p.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
                Some("png") => Some("image/png"),
                Some("jpg" | "jpeg") => Some("image/jpeg"),
                Some("gif") => Some("image/gif"),
                Some("webp") => Some("image/webp"),
                _ => None,
            };
            if let Some(media) = media {
                use base64::Engine;
                let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
                return Ok(Pasted::Image { name, media_type: media.into(), data });
            }
            if bytes.len() > MAX_TEXT {
                return Err(Error::msg(format!("{name} is larger than 200 KB")));
            }
            if crate::tools::looks_binary(&bytes) {
                return Err(Error::msg(format!("{name} is not a text file or image")));
            }
            Ok(Pasted::Text { name, content: String::from_utf8_lossy(&bytes).into_owned() })
        })
        .collect()
}
