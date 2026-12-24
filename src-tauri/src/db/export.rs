use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::error::AppError;
use crate::normalization::tts_preprocess::strip_thinking_blocks;

use super::{atomic_write_bytes, Database, ExportMessageRow};

const MAX_ACTIVE_BRANCH_DEPTH: usize = 4000;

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

/// Reconstructs the active branch from root to `active_leaf_id` (falling back to the latest
/// message in `(created_at ASC, rowid ASC)` order when `active_leaf_id` is absent or missing),
/// matching `Database::get_active_branch_messages` with cycle protection and a 4,000-message cap.
fn reconstruct_active_branch(
    active_leaf_id: Option<&str>,
    conv_msgs: Vec<ExportMessageRow>,
) -> Vec<ExportMessageRow> {
    if conv_msgs.is_empty() {
        return Vec::new();
    }

    let latest_id = conv_msgs.last().map(|m| m.id.clone());
    let mut by_id: HashMap<String, ExportMessageRow> = HashMap::with_capacity(conv_msgs.len());
    for msg in conv_msgs {
        by_id.insert(msg.id.clone(), msg);
    }

    let start_id = active_leaf_id
        .filter(|id| by_id.contains_key(*id))
        .map(str::to_owned)
        .or(latest_id);

    let Some(mut cur_id) = start_id else {
        return Vec::new();
    };

    let mut chain = Vec::new();
    let mut visited = HashSet::new();
    while visited.insert(cur_id.clone()) && chain.len() < MAX_ACTIVE_BRANCH_DEPTH {
        let Some(msg) = by_id.remove(&cur_id) else {
            break;
        };
        let next_parent = msg.parent_id.clone();
        chain.push(msg);
        match next_parent {
            Some(pid) => cur_id = pid,
            None => break,
        }
    }

    chain.reverse();
    chain
}

/// Exports curated Farsi conversations directly from SQLite into Unsloth-ready
/// ShareGPT or ChatML `.jsonl` datasets while preserving ZWNJ and edited replies.
pub fn export_curated_jsonl(
    db: &Database,
    req: &ExportDatasetRequest,
) -> Result<ExportDatasetResult, AppError> {
    let (conversations, all_messages) = db.load_export_dataset_rows(req.starred_only)?;
    let mut messages_by_conv: HashMap<String, Vec<ExportMessageRow>> =
        HashMap::with_capacity(conversations.len());
    for msg in all_messages {
        messages_by_conv
            .entry(msg.conversation_id.clone())
            .or_default()
            .push(msg);
    }

    let out_path = Path::new(&req.output_path);
    let mut output_buf: Vec<u8> = Vec::with_capacity(4096);

    let mut conversations_exported = 0usize;
    let mut turns_exported = 0usize;

    for conv in conversations {
        let Some(conv_msgs) = messages_by_conv.remove(&conv.id) else {
            continue;
        };
        let msgs = reconstruct_active_branch(conv.active_leaf_id.as_deref(), conv_msgs);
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

    /// Reference implementation reproducing the original `1 + 3C` exporter verbatim
    /// for byte-for-byte parity verification in tests.
    fn export_curated_jsonl_legacy(
        db: &Database,
        req: &ExportDatasetRequest,
    ) -> Result<(ExportDatasetResult, Vec<u8>), AppError> {
        let conversations = db.list_conversations(true)?;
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
                    json!({ "id": conv.id, "conversations": entries })
                }
                DatasetFormat::ChatMl => {
                    let mut entries = Vec::new();
                    if let Some(sys) = system_prompt {
                        entries.push(json!({ "role": "system", "content": sys }));
                    }
                    for (role, content) in &cleaned_msgs {
                        entries.push(json!({ "role": role, "content": content }));
                    }
                    json!({ "id": conv.id, "messages": entries })
                }
            };
            writeln!(output_buf, "{}", serde_json::to_string(&line_value)?)?;
            conversations_exported += 1;
            turns_exported += cleaned_msgs.len();
        }

        Ok((
            ExportDatasetResult {
                output_path: req.output_path.clone(),
                conversations_exported,
                turns_exported,
                format: req.format,
            },
            output_buf,
        ))
    }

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

    #[test]
    fn bulk_export_matches_legacy_byte_for_byte_across_edge_cases() {
        let db = Database::open_in_memory().unwrap();

        // 1. Branched conversation with active branch pinned, plus trailing unstarred turns
        //    after last starred message (tests branch reconstruction + last_star_idx truncation).
        let c_branch = db
            .create_conversation(
                Some("Branched".into()),
                None,
                Some("Custom override prompt".into()),
            )
            .unwrap();
        db.set_conversation_pinned(&c_branch.id, true).unwrap();
        let b_u1 = db
            .insert_message(&c_branch.id, None, "user", "Root question", None, 2, 0.0)
            .unwrap();
        let _b_a1_inactive = db
            .insert_message(
                &c_branch.id,
                Some(&b_u1.id),
                "assistant",
                "Inactive reply",
                None,
                2,
                10.0,
            )
            .unwrap();
        let b_a1_active = db
            .insert_message(
                &c_branch.id,
                Some(&b_u1.id),
                "assistant",
                "<think>internal reasoning</think>Active starred answer",
                None,
                4,
                10.0,
            )
            .unwrap();
        db.toggle_star_message(&b_a1_active.id, true).unwrap();
        let b_u2 = db
            .insert_message(
                &c_branch.id,
                Some(&b_a1_active.id),
                "user",
                "Follow-up after star",
                None,
                3,
                0.0,
            )
            .unwrap();
        let _b_a2 = db
            .insert_message(
                &c_branch.id,
                Some(&b_u2.id),
                "assistant",
                "Unstarred follow-up reply",
                None,
                3,
                10.0,
            )
            .unwrap();

        // 2. Conversation with a starred message ONLY on an inactive branch.
        let c_inactive_star = db
            .create_conversation(Some("Inactive Star".into()), None, None)
            .unwrap();
        let is_u1 = db
            .insert_message(&c_inactive_star.id, None, "user", "Prompt", None, 1, 0.0)
            .unwrap();
        let is_a1_starred_inactive = db
            .insert_message(
                &c_inactive_star.id,
                Some(&is_u1.id),
                "assistant",
                "Starred on old branch",
                None,
                4,
                10.0,
            )
            .unwrap();
        db.toggle_star_message(&is_a1_starred_inactive.id, true)
            .unwrap();
        let _is_a1_active = db
            .insert_message(
                &c_inactive_star.id,
                Some(&is_u1.id),
                "assistant",
                "Active unstarred branch",
                None,
                3,
                10.0,
            )
            .unwrap();

        // 3. Archived conversation with a starred assistant reply (must NOT be dropped).
        let c_archived = db
            .create_conversation(Some("Archived".into()), None, None)
            .unwrap();
        let ar_u1 = db
            .insert_message(&c_archived.id, None, "user", "Archived Q", None, 2, 0.0)
            .unwrap();
        let ar_a1 = db
            .insert_message(
                &c_archived.id,
                Some(&ar_u1.id),
                "assistant",
                "Archived A",
                None,
                2,
                10.0,
            )
            .unwrap();
        db.toggle_star_message(&ar_a1.id, true).unwrap();
        db.set_conversation_archived(&c_archived.id, true).unwrap();

        // 4. Dangling active_leaf_id fallback to latest (created_at ASC, rowid ASC) message.
        let c_dangling = db
            .create_conversation(Some("Dangling Leaf".into()), None, None)
            .unwrap();
        let d_u1 = db
            .insert_message(&c_dangling.id, None, "user", "Dangling Q", None, 2, 0.0)
            .unwrap();
        let d_a1 = db
            .insert_message(
                &c_dangling.id,
                Some(&d_u1.id),
                "assistant",
                "Dangling A",
                None,
                2,
                10.0,
            )
            .unwrap();
        db.toggle_star_message(&d_a1.id, true).unwrap();
        db.exec_batch_for_test(&format!(
            "UPDATE conversations SET active_leaf_id = 'missing-leaf-id' WHERE id = '{}';",
            c_dangling.id
        ));

        // 5. Assistant message completely stripped by strip_thinking_blocks -> excluded.
        let c_think_only = db
            .create_conversation(Some("Think Only".into()), None, None)
            .unwrap();
        let t_u1 = db
            .insert_message(&c_think_only.id, None, "user", "Think Q", None, 2, 0.0)
            .unwrap();
        let t_a1 = db
            .insert_message(
                &c_think_only.id,
                Some(&t_u1.id),
                "assistant",
                "<think>only hidden thoughts here</think>   ",
                None,
                4,
                10.0,
            )
            .unwrap();
        db.toggle_star_message(&t_a1.id, true).unwrap();

        // 6. Empty conversation (0 messages).
        let _c_empty = db
            .create_conversation(Some("Empty".into()), None, None)
            .unwrap();

        let tmp = tempfile::tempdir().unwrap();
        for format in [DatasetFormat::ShareGpt, DatasetFormat::ChatMl] {
            for starred_only in [true, false] {
                let out_path = tmp
                    .path()
                    .join(format!("parity_{format:?}_{starred_only}.jsonl"));
                let req = ExportDatasetRequest {
                    format,
                    starred_only,
                    output_path: out_path.to_string_lossy().to_string(),
                    default_system_prompt: Some("Default system prompt".into()),
                };

                let new_res = export_curated_jsonl(&db, &req).unwrap();
                let new_bytes = std::fs::read(&out_path).unwrap();
                let (legacy_res, legacy_bytes) = export_curated_jsonl_legacy(&db, &req).unwrap();

                assert_eq!(
                    new_res.conversations_exported, legacy_res.conversations_exported,
                    "conversations_exported mismatch for format={format:?} starred_only={starred_only}"
                );
                assert_eq!(
                    new_res.turns_exported, legacy_res.turns_exported,
                    "turns_exported mismatch for format={format:?} starred_only={starred_only}"
                );
                assert_eq!(
                    new_bytes, legacy_bytes,
                    "JSONL bytes mismatch for format={format:?} starred_only={starred_only}"
                );

                let text = String::from_utf8(new_bytes).unwrap();
                if starred_only {
                    // Branched + Archived + Dangling exported; Inactive Star + Think Only + Empty skipped.
                    assert_eq!(new_res.conversations_exported, 3);
                    assert!(text.contains(&c_branch.id));
                    assert!(text.contains(&c_archived.id));
                    assert!(text.contains(&c_dangling.id));
                    assert!(!text.contains(&c_inactive_star.id));
                    assert!(!text.contains(&c_think_only.id));
                    assert!(!text.contains("Inactive reply"));
                    assert!(!text.contains("Unstarred follow-up reply"));
                    assert!(!text.contains("<think>"));
                } else {
                    // Branched + Inactive Star + Archived + Dangling exported; Think Only + Empty skipped.
                    assert_eq!(new_res.conversations_exported, 4);
                    assert!(text.contains(&c_inactive_star.id));
                    assert!(text.contains("Active unstarred branch"));
                    assert!(!text.contains("Starred on old branch"));
                    assert!(!text.contains(&c_think_only.id));
                }
            }
        }
    }

    #[test]
    fn reconstruct_active_branch_guards_against_cycles() {
        let rows = vec![
            ExportMessageRow {
                id: "m1".into(),
                conversation_id: "c1".into(),
                parent_id: Some("m2".into()),
                role: "user".into(),
                content: "hello".into(),
                starred: false,
            },
            ExportMessageRow {
                id: "m2".into(),
                conversation_id: "c1".into(),
                parent_id: Some("m1".into()),
                role: "assistant".into(),
                content: "world".into(),
                starred: true,
            },
        ];

        let branch = reconstruct_active_branch(Some("m2"), rows);
        assert_eq!(branch.len(), 2);
        assert_eq!(branch[0].id, "m1");
        assert_eq!(branch[1].id, "m2");
    }

    #[test]
    fn export_executes_at_most_two_sqlite_queries_regardless_of_conversation_count() {
        let db = Database::open_in_memory().unwrap();
        let conv_count = 60usize;

        for i in 0..conv_count {
            let conv = db
                .create_conversation(Some(format!("Conv {i}")), None, None)
                .unwrap();
            let u = db
                .insert_message(&conv.id, None, "user", "سلام", None, 1, 0.0)
                .unwrap();
            let a = db
                .insert_message(&conv.id, Some(&u.id), "assistant", "درود", None, 1, 10.0)
                .unwrap();
            if i % 5 == 0 {
                db.toggle_star_message(&a.id, true).unwrap();
            }
        }

        let tmp = tempfile::tempdir().unwrap();
        for starred_only in [true, false] {
            let out_path = tmp.path().join(format!("query_count_{starred_only}.jsonl"));
            let req = ExportDatasetRequest {
                format: DatasetFormat::ShareGpt,
                starred_only,
                output_path: out_path.to_string_lossy().to_string(),
                default_system_prompt: None,
            };

            let (query_count, res) = db.count_select_queries(|d| export_curated_jsonl(d, &req));
            let res = res.unwrap();
            assert!(
                query_count <= 2,
                "expected at most 2 SQLite SELECT queries for {conv_count} conversations (starred_only={starred_only}), got {query_count}"
            );
            let expected_convs = if starred_only {
                conv_count / 5
            } else {
                conv_count
            };
            assert_eq!(res.conversations_exported, expected_convs);
        }

        // Verify query plan uses idx_messages_conv_starred for starred_only Query 1.
        let plan_q1 = db.explain_query_plan_for_test(
            "SELECT c.id, c.system_prompt_override, c.active_leaf_id
             FROM conversations c
             WHERE EXISTS (
                 SELECT 1 FROM messages m
                 WHERE m.conversation_id = c.id AND m.starred = 1
             )
             ORDER BY c.pinned DESC, c.updated_at DESC",
        );
        assert!(
            plan_q1
                .iter()
                .any(|line| line.contains("idx_messages_conv_starred")),
            "expected Query 1 to use idx_messages_conv_starred, got plan: {plan_q1:?}"
        );
    }

    #[test]
    #[ignore = "Performance benchmark — run with --ignored --nocapture"]
    fn benchmark_bulk_export_vs_legacy() {
        use std::time::Instant;

        fn median_ms(mut samples: Vec<f64>) -> f64 {
            samples.sort_by(|a, b| a.total_cmp(b));
            samples[samples.len() / 2]
        }

        let tmp = tempfile::tempdir().unwrap();
        let out_path = tmp.path().join("bench.jsonl");
        let out_str = out_path.to_string_lossy().to_string();

        for conv_count in [100usize, 500, 1000] {
            let db = Database::open_in_memory().unwrap();
            // Seed conv_count conversations x 20 messages (10% starred) in one transaction for fast setup.
            let mut sql = String::with_capacity(conv_count * 2048);
            sql.push_str("BEGIN;\n");
            for c in 0..conv_count {
                let cid = format!("c{c:04}");
                let leaf = format!("m{c:04}_19");
                let ts = format!("2026-01-01T00:{:02}:{:02}Z", (c / 60) % 60, c % 60);
                sql.push_str(&format!(
                    "INSERT INTO conversations (id, title, active_leaf_id, pinned, archived, created_at, updated_at) \
                     VALUES ('{cid}', 'Conv {c}', '{leaf}', 0, 0, '{ts}', '{ts}');\n"
                ));
                let is_starred_conv = c % 10 == 0;
                for m in 0..20usize {
                    let mid = format!("m{c:04}_{m:02}");
                    let parent = if m == 0 {
                        "NULL".to_string()
                    } else {
                        format!("'m{c:04}_{:02}'", m - 1)
                    };
                    let role = if m % 2 == 0 { "user" } else { "assistant" };
                    let starred = if is_starred_conv && m == 19 { 1 } else { 0 };
                    let mts = format!("2026-01-01T00:00:{m:02}Z");
                    sql.push_str(&format!(
                        "INSERT INTO messages (id, conversation_id, parent_id, role, content, normalized_content, starred, edited, token_count, tokens_per_sec, created_at, updated_at) \
                         VALUES ('{mid}', '{cid}', {parent}, '{role}', 'Message {m} content for conversation {c}', 'message {m}', {starred}, 0, 10, 20.0, '{mts}', '{mts}');\n"
                    ));
                }
            }
            sql.push_str("COMMIT;\n");
            db.exec_batch_for_test(&sql);

            for starred_only in [true, false] {
                let req = ExportDatasetRequest {
                    format: DatasetFormat::ShareGpt,
                    starred_only,
                    output_path: out_str.clone(),
                    default_system_prompt: None,
                };

                let (legacy_queries, (_, legacy_bytes)) =
                    db.count_select_queries(|d| export_curated_jsonl_legacy(d, &req).unwrap());
                let (bulk_queries, _) =
                    db.count_select_queries(|d| export_curated_jsonl(d, &req).unwrap());
                let bulk_bytes = std::fs::read(&out_path).unwrap();
                assert_eq!(
                    bulk_bytes, legacy_bytes,
                    "parity mismatch at conv_count={conv_count}"
                );
                assert!(bulk_queries <= 2);

                let runs = 5usize;
                let mut legacy_ms = Vec::with_capacity(runs);
                let mut bulk_ms = Vec::with_capacity(runs);
                for _ in 0..runs {
                    let t0 = Instant::now();
                    let _ = export_curated_jsonl_legacy(&db, &req).unwrap();
                    legacy_ms.push(t0.elapsed().as_secs_f64() * 1000.0);

                    let t1 = Instant::now();
                    let _ = export_curated_jsonl(&db, &req).unwrap();
                    bulk_ms.push(t1.elapsed().as_secs_f64() * 1000.0);
                }

                let legacy_med = median_ms(legacy_ms);
                let bulk_med = median_ms(bulk_ms);
                println!(
                    "BENCH convs={conv_count} starred_only={starred_only}: \
                     legacy={legacy_queries} queries / {legacy_med:.2} ms | \
                     bulk={bulk_queries} queries / {bulk_med:.2} ms | \
                     speedup={:.2}x",
                    legacy_med / bulk_med.max(0.001)
                );
            }
        }
    }
}
