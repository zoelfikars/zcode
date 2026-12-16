use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    OpenAi,
    Anthropic,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::OpenAi => "openai",
            Kind::Anthropic => "anthropic",
        }
    }
    pub fn parse(s: &str) -> crate::Result<Kind> {
        match s {
            "openai" => Ok(Kind::OpenAi),
            "anthropic" => Ok(Kind::Anthropic),
            other => Err(crate::Error::msg(format!("tipe provider tidak dikenal: {other}"))),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Provider {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub base_url: String,
    pub has_key: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Model {
    pub provider_id: String,
    pub id: String,
    pub context_window: u32,
    /// api | table | default | manual
    pub context_source: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: String,
    pub title: String,
    pub folder: String,
    pub provider_id: Option<String>,
    pub model: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    /// "project" atau "chat"
    pub kind: String,
    /// ask | accept_edits | bypass
    pub permission: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub id: String,
    pub role: String,
    pub text: String,
    /// Isi lengkap: text, tool_call, tool_result (bentuk JSON sama dengan yang tersimpan).
    pub parts: Vec<serde_json::Value>,
    pub created_at: i64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstructionFile {
    pub path: String,
    pub scope: String,
    pub content: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstructionInfo {
    pub path: String,
    pub scope: String,
    pub tokens: u32,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextUsage {
    pub window: u32,
    /// Token terpakai: angka asli dari API kalau ada, kalau belum estimasi.
    pub used: u32,
    /// true kalau `used` berasal dari `usage` API (akurat).
    pub exact: bool,
    pub system_tokens: u32,
    pub instruction_tokens: u32,
    pub tool_tokens: u32,
    pub message_tokens: u32,
    pub instructions: Vec<InstructionInfo>,
}
