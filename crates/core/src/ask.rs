//! `ask_user`: model bertanya, UI menampilkan pilihan jawaban, giliran menunggu.

use crate::tools::ToolDef;
use serde_json::{json, Value};

pub const NAME: &str = "ask_user";

pub fn definition() -> ToolDef {
    ToolDef {
        name: NAME.into(),
        description: "Ask the user when the request is ambiguous and a wrong guess would matter. They pick one of your \
options or type their own answer. Ask everything you need in one call (at most 4 questions). Do not use it for \
permission to run tools."
            .into(),
        schema: json!({
            "type": "object",
            "properties": {
                "questions": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "question": {"type": "string"},
                            "options": {
                                "type": "array",
                                "description": "2-3 likely answers, the recommended one first. A free-text choice is added automatically.",
                                "items": {"type": "string"}
                            }
                        },
                        "required": ["question", "options"]
                    }
                }
            },
            "required": ["questions"]
        }),
    }
}

pub fn valid(args: &Value) -> bool {
    args["questions"].as_array().is_some_and(|q| !q.is_empty() && q.iter().all(|q| q["question"].is_string()))
}
