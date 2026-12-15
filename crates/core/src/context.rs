//! Perhitungan context. Angka akurat datang dari `usage` API; sisanya estimasi kasar.

pub const DEFAULT_WINDOW: u32 = 128_000;

/// Estimasi kasar tanpa tokenizer (hemat RAM): ~3.5 karakter per token.
pub fn estimate_tokens(s: &str) -> u32 {
    ((s.chars().count() as f64) / 3.5).ceil() as u32
}

/// Tebakan context window dari nama model, dipakai saat `/models` tidak memberi angkanya.
pub fn guess_window(id: &str) -> Option<u32> {
    let id = id.to_lowercase();
    let has = |s: &str| id.contains(s);
    Some(if has("1m") && (has("claude") || has("sonnet") || has("opus")) {
        1_000_000
    } else if has("claude") || has("sonnet") || has("opus") || has("haiku") {
        200_000
    } else if has("gpt-4.1") {
        1_047_576
    } else if has("gpt-5") {
        400_000
    } else if has("gpt-4o") || has("gpt-4-turbo") {
        128_000
    } else if has("o3") || has("o4-mini") {
        200_000
    } else if has("gemini") {
        1_048_576
    } else if has("qwen") {
        131_072
    } else if has("deepseek") || has("llama") || has("glm") || has("kimi") {
        128_000
    } else {
        return None;
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guesses() {
        assert_eq!(guess_window("claude-sonnet-4"), Some(200_000));
        assert_eq!(guess_window("cc/claude-opus-4[1m]"), Some(1_000_000));
        assert_eq!(guess_window("mystery-model"), None);
    }

    #[test]
    fn estimate_is_nonzero_for_text() {
        assert!(estimate_tokens("halo dunia") > 0);
        assert_eq!(estimate_tokens(""), 0);
    }
}
