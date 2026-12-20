use std::io::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::error::AppError;
use crate::normalization::tts_preprocess::strip_thinking_blocks;

use super::{atomic_write_bytes, Database};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DatasetFormat {
    ShareGpt,
    ChatMl,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportDatasetRequest {
    pub format: DatasetFormat,
    /// When true, exports only conversations/turns containing at least one starred message.
    pub starred_only: bool,
    pub output_path: String,
    pub default_system_prompt: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportDatasetResult {
    pub output_path: String,
    pub conversations_exported: usize,
    pub turns_exported: usize,
    pub format: DatasetFormat,
}

/// Exports curated Farsi conversations directly from SQLite into Unsloth-ready
/// ShareGPT or ChatML `.jsonl` datasets while preserving ZWNJ and edited replies.
pub fn export_curated_jsonl(
    db: &Database,
    req: &ExportDatasetRequest,
) -> Result<ExportDatasetResult, AppError> {
    let conversations = db.list_conversations(true)?;
    let out_path = Path::new(&req.output_path);
    let mut output_buf: Vec<u8> = Vec::with_capacity(4096);

    let mut conversations_exported = 0usize;
    let mut turns_exported = 0usize;

    for conv in conversations {
        let msgs = db.get_active_branch_messages(&conv.id)?;
        if msgs.is_empty() {
            continue;
        }

        if req.starred_only && !msgs.iter().any(|m| m.starred) {
            continue;
        }

        // If starred_only is enabled, include the branch up to the last starred assistant turn
        // so context remains coherent for supervised fine-tuning (SFT).
        let curated_msgs = if req.starred_only {
            let last_star_idx = msgs
                .iter()
                .rposition(|m| m.starred)
                .unwrap_or(msgs.len().saturating_sub(1));
            &msgs[..=last_star_idx]
        } else {
            &msgs[..]
        };

        let cleaned_msgs: Vec<(&str, String)> = curated_msgs
            .iter()
            .filter_map(|m| {
                let text = if m.role == "assistant" {
                    strip_thinking_blocks(&m.content)
                } else {
                    m.content.clone()
                };
                if text.trim().is_empty() {
                    None
                } else {
                    Some((m.role.as_str(), text))
                }
            })
            .collect();

        let has_assistant = cleaned_msgs.iter().any(|(role, _)| *role == "assistant");
        if !has_assistant {
            continue;
        }

        let system_prompt = conv
            .system_prompt_override
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                req.default_system_prompt
                    .clone()
                    .filter(|s| !s.trim().is_empty())
            });

        let line_value = match req.format {
            DatasetFormat::ShareGpt => {
                let mut entries = Vec::new();
                if let Some(sys) = system_prompt {
                    entries.push(json!({ "from": "system", "value": sys }));
                }
                for (role, content) in &cleaned_msgs {
                    let from = match *role {
                        "user" => "human",
                        "assistant" => "gpt",
                        other => other,
                    };
                    entries.push(json!({ "from": from, "value": content }));
                }
                json!({
                    "id": conv.id,
                    "conversations": entries
                })
            }
            DatasetFormat::ChatMl => {
                let mut entries = Vec::new();
                if let Some(sys) = system_prompt {
                    entries.push(json!({ "role": "system", "content": sys }));
                }
                for (role, content) in &cleaned_msgs {
                    entries.push(json!({ "role": role, "content": content }));
                }
                json!({
                    "id": conv.id,
                    "messages": entries
                })
            }
        };

        writeln!(output_buf, "{}", serde_json::to_string(&line_value)?)?;
        conversations_exported += 1;
        turns_exported += cleaned_msgs.len();
    }

    atomic_write_bytes(out_path, &output_buf)?;

    Ok(ExportDatasetResult {
        output_path: req.output_path.clone(),
        conversations_exported,
        turns_exported,
        format: req.format,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exports_starred_conversations_to_sharegpt_and_chatml_jsonl() {
        let db = Database::open_in_memory().unwrap();
        let c1 = db
            .create_conversation(Some("شعر فارسی".into()), None, None)
            .unwrap();
        let u1 = db
            .insert_message(&c1.id, None, "user", "یک بیت از حافظ بنویس", None, 6, 0.0)
            .unwrap();
        let a1 = db
            .insert_message(
                &c1.id,
                Some(&u1.id),
                "assistant",
                "شب تاریک و بیم موج و گردابی چنین هایل",
                None,
                10,
                30.0,
            )
            .unwrap();
        db.toggle_star_message(&a1.id, true).unwrap();

        let c2 = db
            .create_conversation(Some("بدون ستاره".into()), None, None)
            .unwrap();
        let u2 = db
            .insert_message(&c2.id, None, "user", "سلام", None, 1, 0.0)
            .unwrap();
        db.insert_message(&c2.id, Some(&u2.id), "assistant", "درود", None, 1, 10.0)
            .unwrap();

        let tmp = tempfile::tempdir().unwrap();
        let sharegpt_path = tmp.path().join("sft_sharegpt.jsonl");
        let res = export_curated_jsonl(
            &db,
            &ExportDatasetRequest {
                format: DatasetFormat::ShareGpt,
                starred_only: true,
                output_path: sharegpt_path.to_string_lossy().to_string(),
                default_system_prompt: Some("تو فای بای هستی، دستیار هوشمند فارسی‌زبان.".into()),
            },
        )
        .unwrap();

        assert_eq!(res.conversations_exported, 1);
        assert_eq!(res.turns_exported, 2);
        let content = std::fs::read_to_string(&sharegpt_path).unwrap();
        assert!(content.contains("\"from\":\"human\""));
        assert!(content.contains("\"from\":\"gpt\""));
        assert!(content.contains("حافظ"));

        let chatml_path = tmp.path().join("sft_chatml.jsonl");
        let res2 = export_curated_jsonl(
            &db,
            &ExportDatasetRequest {
                format: DatasetFormat::ChatMl,
                starred_only: false,
                output_path: chatml_path.to_string_lossy().to_string(),
                default_system_prompt: None,
            },
        )
        .unwrap();
        assert_eq!(res2.conversations_exported, 2);
        let content2 = std::fs::read_to_string(&chatml_path).unwrap();
        assert!(content2.contains("\"role\":\"assistant\""));
    }
}
