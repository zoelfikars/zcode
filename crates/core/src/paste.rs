//! Lampiran dari clipboard / drag-and-drop: gambar dan file teks. Isinya dikirim UI, bukan dibaca dari disk.

use crate::error::{Error, Result};
use crate::provider::Part;
use serde::Deserialize;

const MAX_ITEMS: usize = 10;
const MAX_TEXT: usize = 200 * 1024;
const MAX_IMAGE_BASE64: usize = 7 * 1024 * 1024; // kira-kira 5 MB gambar

#[derive(Clone, Debug, Deserialize)]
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
