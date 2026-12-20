use std::time::{Duration, Instant};

use futures_util::StreamExt;
use tokio_util::sync::CancellationToken;

use crate::error::AppError;

use super::{CompletionStats, StreamDelta};

const MIN_DECODE_SPAN: Duration = Duration::from_millis(5);

pub(super) struct SseState {
    pub(super) started: Instant,
    pub(super) first_token_at: Option<Instant>,
    pub(super) last_token_at: Option<Instant>,
    pub(super) total_tokens: usize,
    pub(super) finish_reason: Option<String>,
    pub(super) in_reasoning: bool,
    pub(super) server_predicted_per_second: Option<f64>,
    pub(super) server_prompt_ms: Option<f64>,
}

impl SseState {
    pub(super) fn new(started: Instant) -> Self {
        Self {
            started,
            first_token_at: None,
            last_token_at: None,
            total_tokens: 0,
            finish_reason: None,
            in_reasoning: false,
            server_predicted_per_second: None,
            server_prompt_ms: None,
        }
    }

    pub(super) fn record_token(&mut self) {
        let now = Instant::now();
        if self.first_token_at.is_none() {
            self.first_token_at = Some(now);
        }
        self.last_token_at = Some(now);
    }

    pub(super) fn build_stats(
        &self,
        cancelled: bool,
        finish_reason: Option<String>,
    ) -> CompletionStats {
        if self.first_token_at.is_none() && self.total_tokens == 0 {
            return CompletionStats {
                total_tokens: 0,
                tokens_per_sec: 0.0,
                ttft_ms: None,
                cancelled,
                finish_reason,
            };
        }

        let ttft_ms = self.server_prompt_ms.or_else(|| {
            self.first_token_at
                .map(|first| first.saturating_duration_since(self.started).as_secs_f64() * 1000.0)
        });

        let tokens_per_sec = if let Some(pps) = self.server_predicted_per_second {
            pps
        } else if let (Some(first), Some(last)) = (self.first_token_at, self.last_token_at) {
            let decode_span = last.saturating_duration_since(first);
            if self.total_tokens > 1 && decode_span >= MIN_DECODE_SPAN {
                ((self.total_tokens - 1) as f64) / decode_span.as_secs_f64()
            } else {
                let fallback_secs = last
                    .saturating_duration_since(self.started)
                    .as_secs_f64()
                    .max(0.001);
                (self.total_tokens as f64) / fallback_secs
            }
        } else {
            0.0
        };

        CompletionStats {
            total_tokens: self.total_tokens,
            tokens_per_sec,
            ttft_ms,
            cancelled,
            finish_reason,
        }
    }
}

/// Shared SSE byte-stream driver for OpenAI and Anthropic responses.
///
/// Buffers raw bytes up to `b'\n'` BEFORE UTF-8 decoding so multi-byte Persian
/// characters and ZWNJ (`E2 80 8C`) split across TCP chunks never turn into `U+FFFD`.
/// Uses cursor-based scanning to process complete lines in `O(chunk_len)` without
/// per-line front-draining or `Vec<u8>` allocations.
pub(super) async fn drive_sse_stream_with_started<F>(
    resp: reqwest::Response,
    started: Instant,
    cancel: CancellationToken,
    idle_timeout: Duration,
    eof_finish_reason: Option<&str>,
    on_delta: &mut (dyn FnMut(StreamDelta) + Send),
    mut on_line: F,
) -> Result<CompletionStats, AppError>
where
    F: FnMut(&str, &mut SseState, &mut (dyn FnMut(StreamDelta) + Send)) -> Result<bool, AppError>,
{
    let mut byte_stream = resp.bytes_stream();
    let mut raw_buf: Vec<u8> = Vec::with_capacity(4096);
    let mut state = SseState::new(started);

    loop {
        let next_chunk = tokio::select! {
            _ = cancel.cancelled() => {
                // Dropping `byte_stream` immediately aborts the upstream HTTP connection
                // so `llama-server` halts slot generation cleanly.
                return Ok(state.build_stats(true, Some("cancelled".to_string())));
            }
            res = tokio::time::timeout(idle_timeout, byte_stream.next()) => {
                match res {
                    Ok(chunk_opt) => chunk_opt,
                    Err(_) => return Err(AppError::StreamTimeout),
                }
            }
        };

        let Some(chunk_res) = next_chunk else {
            break;
        };

        let chunk = chunk_res?;
        raw_buf.extend_from_slice(&chunk);

        let mut cursor = 0;
        while let Some(rel_pos) = raw_buf[cursor..].iter().position(|&b| b == b'\n') {
            let line_end = cursor + rel_pos;
            let line_cow = String::from_utf8_lossy(&raw_buf[cursor..=line_end]);
            let trimmed = line_cow.trim();
            cursor = line_end + 1;

            if on_line(trimmed, &mut state, on_delta)? {
                return Ok(finish_stream(&mut state, Some("stop"), on_delta));
            }
        }

        if cursor > 0 {
            if cursor == raw_buf.len() {
                raw_buf.clear();
            } else {
                raw_buf.drain(..cursor);
            }
        }
    }

    // Flush any final line without trailing newline
    if !raw_buf.is_empty() {
        let line_cow = String::from_utf8_lossy(&raw_buf);
        let trimmed = line_cow.trim();
        if on_line(trimmed, &mut state, on_delta)? {
            return Ok(finish_stream(&mut state, Some("stop"), on_delta));
        }
    }

    Ok(finish_stream(&mut state, eof_finish_reason, on_delta))
}

fn finish_stream(
    state: &mut SseState,
    default_finish_reason: Option<&str>,
    on_delta: &mut (dyn FnMut(StreamDelta) + Send),
) -> CompletionStats {
    if state.in_reasoning {
        state.in_reasoning = false;
        on_delta(StreamDelta {
            text: "</think>\n".to_string(),
            finish_reason: None,
        });
    }

    let reason = state
        .finish_reason
        .take()
        .or_else(|| default_finish_reason.map(str::to_string));
    state.build_stats(false, reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_stats_uses_inter_token_span_and_ignores_post_token_stall() {
        let started = Instant::now();
        let first = started + Duration::from_millis(200);
        let last = first + Duration::from_millis(500);

        let mut state = SseState::new(started);
        state.first_token_at = Some(first);
        state.last_token_at = Some(last);
        state.total_tokens = 11;

        // Even if build_stats runs later (e.g., cancelled after a mid-stream stall),
        // decode throughput uses (total_tokens - 1) / (last - first) = 10 / 0.5 = 20.0 tok/s.
        let stats = state.build_stats(true, Some("cancelled".to_string()));
        assert!((stats.ttft_ms.unwrap() - 200.0).abs() < 1e-6);
        assert!((stats.tokens_per_sec - 20.0).abs() < 1e-6);
        assert!(stats.cancelled);
    }

    #[test]
    fn build_stats_single_token_and_batched_chunk_fall_back_to_started_window() {
        let started = Instant::now();
        let at_250ms = started + Duration::from_millis(250);

        // Single token after 250ms prefill -> 1 / 0.25 = 4.0 tok/s (not 1000 tok/s!)
        let mut single = SseState::new(started);
        single.first_token_at = Some(at_250ms);
        single.last_token_at = Some(at_250ms);
        single.total_tokens = 1;
        let stats = single.build_stats(false, Some("stop".to_string()));
        assert!((stats.ttft_ms.unwrap() - 250.0).abs() < 1e-6);
        assert!((stats.tokens_per_sec - 4.0).abs() < 1e-6);

        // 5 tokens batched within 1ms (< 5ms threshold) after 250ms prefill -> 5 / 0.251 ~= 19.92 tok/s
        let mut batched = SseState::new(started);
        batched.first_token_at = Some(at_250ms);
        batched.last_token_at = Some(at_250ms + Duration::from_millis(1));
        batched.total_tokens = 5;
        let b_stats = batched.build_stats(false, Some("stop".to_string()));
        assert!((b_stats.tokens_per_sec - (5.0 / 0.251)).abs() < 1e-6);
    }
}
