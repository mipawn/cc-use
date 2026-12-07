use serde::{Deserialize, Serialize};

const MAX_SSE_LINE_BUFFER_BYTES: usize = 1024 * 1024;

/// Token usage from API response
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TokenUsage {
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_creation_tokens: i64,
}

/// Parse usage from a non-streaming JSON response
pub fn parse_usage_from_response(body: &str) -> (Option<TokenUsage>, Option<String>) {
    let json: serde_json::Value = match serde_json::from_str(body) {
        Ok(v) => v,
        Err(_) => return (None, None),
    };

    let model = json
        .get("model")
        .or_else(|| json.get("response").and_then(|r| r.get("model")))
        .or_else(|| json.get("modelVersion"))
        .and_then(|m| m.as_str())
        .map(|s| s.to_string());
    let usage = parse_usage_from_json(&json);

    (usage, model)
}

fn parse_usage_from_json(json: &serde_json::Value) -> Option<TokenUsage> {
    if let Some(meta) = json
        .get("usageMetadata")
        .and_then(parse_gemini_usage_metadata)
    {
        return Some(meta);
    }
    let usage = json
        .get("usage")
        .or_else(|| json.get("response").and_then(|r| r.get("usage")))
        .or_else(|| find_usage_value(json))?;
    parse_usage_value(usage)
}

fn parse_gemini_usage_metadata(usage: &serde_json::Value) -> Option<TokenUsage> {
    let prompt = usage
        .get("promptTokenCount")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let cached = usage
        .get("cachedContentTokenCount")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let candidates = usage
        .get("candidatesTokenCount")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let thoughts = usage
        .get("thoughtsTokenCount")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let has_any = usage.get("promptTokenCount").is_some()
        || usage.get("candidatesTokenCount").is_some()
        || usage.get("thoughtsTokenCount").is_some()
        || usage.get("cachedContentTokenCount").is_some();
    if !has_any {
        return None;
    }
    Some(TokenUsage {
        input_tokens: prompt.saturating_sub(cached),
        output_tokens: candidates + thoughts,
        cache_read_tokens: cached,
        cache_creation_tokens: 0,
    })
}

fn find_usage_value(json: &serde_json::Value) -> Option<&serde_json::Value> {
    match json {
        serde_json::Value::Object(map) => {
            if let Some(usage) = map.get("usage") {
                if usage.get("input_tokens").is_some()
                    || usage.get("output_tokens").is_some()
                    || usage.get("prompt_tokens").is_some()
                    || usage.get("completion_tokens").is_some()
                {
                    return Some(usage);
                }
            }
            map.values().find_map(find_usage_value)
        }
        serde_json::Value::Array(items) => items.iter().find_map(find_usage_value),
        _ => None,
    }
}

fn parse_usage_value(usage: &serde_json::Value) -> Option<TokenUsage> {
    let cache_read_tokens = usage
        .get("cache_read_input_tokens")
        .or_else(|| usage.get("prompt_cache_hit_tokens"))
        .or_else(|| {
            usage
                .get("input_tokens_details")
                .and_then(|details| details.get("cached_tokens"))
        })
        .or_else(|| {
            usage
                .get("prompt_tokens_details")
                .and_then(|details| details.get("cached_tokens"))
        })
        .and_then(|v| v.as_i64())
        .unwrap_or(0);

    // Claude / OpenAI Responses format
    if usage.get("input_tokens").is_some() || usage.get("output_tokens").is_some() {
        let total_input_tokens = usage
            .get("input_tokens")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let input_includes_cache = usage.get("input_tokens_details").is_some();
        return Some(TokenUsage {
            input_tokens: if input_includes_cache {
                total_input_tokens.saturating_sub(cache_read_tokens)
            } else {
                total_input_tokens
            },
            output_tokens: usage
                .get("output_tokens")
                .and_then(|v| v.as_i64())
                .unwrap_or(0),
            cache_read_tokens,
            cache_creation_tokens: usage
                .get("cache_creation_input_tokens")
                .and_then(|v| v.as_i64())
                .unwrap_or(0),
        });
    }

    // OpenAI format
    if usage.get("prompt_tokens").is_some() || usage.get("completion_tokens").is_some() {
        let total_input_tokens = usage
            .get("prompt_tokens")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let input_tokens = usage
            .get("prompt_cache_miss_tokens")
            .and_then(|v| v.as_i64())
            .unwrap_or_else(|| total_input_tokens.saturating_sub(cache_read_tokens));
        return Some(TokenUsage {
            input_tokens,
            output_tokens: usage
                .get("completion_tokens")
                .and_then(|v| v.as_i64())
                .unwrap_or(0),
            cache_read_tokens,
            cache_creation_tokens: 0,
        });
    }

    None
}

/// Accumulate usage from SSE streaming chunks.
///
/// Handles cross-chunk line splitting by buffering incomplete lines.
pub struct StreamUsageAccumulator {
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_creation_tokens: i64,
    pub model: Option<String>,
    /// True once the stream carried its protocol-level terminal marker
    /// (`message_stop`, `response.completed`, a non-null `finish_reason`, or
    /// `[DONE]`). A 200 stream that ends without this was cut short.
    completed: bool,
    output_event_count: usize,
    data_event_count: usize,
    invalid_json_count: usize,
    event_types: Vec<String>,
    top_level_keys: Vec<String>,
    /// Raw bytes for an incomplete SSE line spanning transport chunks.
    /// Bytes preserve JSON when a UTF-8 codepoint is split across chunks.
    line_buffer: Vec<u8>,
    discarding_oversized_line: bool,
}

impl StreamUsageAccumulator {
    pub fn new() -> Self {
        Self {
            input_tokens: 0,
            output_tokens: 0,
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
            model: None,
            completed: false,
            output_event_count: 0,
            data_event_count: 0,
            invalid_json_count: 0,
            event_types: Vec::new(),
            top_level_keys: Vec::new(),
            line_buffer: Vec::new(),
            discarding_oversized_line: false,
        }
    }

    pub fn completed(&self) -> bool {
        self.completed
    }

    pub fn process_chunk(&mut self, chunk: &str) {
        self.process_bytes(chunk.as_bytes());
    }

    pub fn process_bytes(&mut self, chunk: &[u8]) {
        let chunk = if self.discarding_oversized_line {
            let Some(line_end) = chunk.iter().position(|byte| *byte == b'\n') else {
                return;
            };
            self.discarding_oversized_line = false;
            &chunk[line_end + 1..]
        } else {
            chunk
        };
        self.line_buffer.extend_from_slice(chunk);

        while let Some(line_end) = self.line_buffer.iter().position(|byte| *byte == b'\n') {
            if line_end > MAX_SSE_LINE_BUFFER_BYTES {
                self.line_buffer.drain(..=line_end);
                self.invalid_json_count += 1;
                continue;
            }
            let mut line = self.line_buffer.drain(..=line_end).collect::<Vec<_>>();
            if line.last() == Some(&b'\n') {
                line.pop();
            }
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            let line = String::from_utf8_lossy(&line);
            self.process_sse_line(&line);
        }

        if self.line_buffer.len() > MAX_SSE_LINE_BUFFER_BYTES {
            self.line_buffer.clear();
            self.discarding_oversized_line = true;
            self.invalid_json_count += 1;
        }
    }

    fn process_sse_line(&mut self, line: &str) {
        let Some(json_str) = line.strip_prefix("data:") else {
            return;
        };
        // The SSE grammar permits both `data:{...}` and `data: {...}`.
        // Remove at most the optional separator space; JSON itself may start
        // with additional insignificant whitespace.
        let json_str = json_str.strip_prefix(' ').unwrap_or(json_str);
        if json_str == "[DONE]" {
            self.completed = true;
            return;
        }
        self.data_event_count += 1;

        let data: serde_json::Value = match serde_json::from_str(json_str) {
            Ok(v) => v,
            Err(_) => {
                self.invalid_json_count += 1;
                return;
            }
        };

        if data
            .get("type")
            .and_then(|value| value.as_str())
            .is_some_and(|kind| matches!(kind, "message_stop" | "response.completed"))
        {
            self.completed = true;
        }
        if data
            .get("choices")
            .and_then(|value| value.as_array())
            .is_some_and(|choices| {
                choices.iter().any(|choice| {
                    choice
                        .get("finish_reason")
                        .is_some_and(|reason| !reason.is_null())
                })
            })
        {
            self.completed = true;
        }
        if data
            .get("candidates")
            .and_then(|value| value.as_array())
            .is_some_and(|candidates| {
                candidates.iter().any(|candidate| {
                    candidate
                        .get("finishReason")
                        .and_then(|reason| reason.as_str())
                        .is_some_and(|reason| {
                            !reason.is_empty() && reason != "FINISH_REASON_UNSPECIFIED"
                        })
                })
            })
        {
            self.completed = true;
        }

        if contains_generated_output(&data) {
            self.output_event_count += 1;
        }

        if let Some(obj) = data.as_object() {
            for key in obj.keys() {
                push_limited_unique(&mut self.top_level_keys, key);
            }
        }

        // Extract model
        if let Some(msg) = data.get("message") {
            if let Some(m) = msg.get("model").and_then(|v| v.as_str()) {
                self.model = Some(m.to_string());
            }
        }
        if self.model.is_none() {
            if let Some(m) = data.get("model").and_then(|v| v.as_str()) {
                self.model = Some(m.to_string());
            }
        }
        let event_type = data.get("type").and_then(|v| v.as_str());
        if let Some(event_type) = event_type {
            push_limited_unique(&mut self.event_types, event_type);
        }

        // Claude message_start — input tokens
        if event_type == Some("message_start") {
            if let Some(usage) = data.get("message").and_then(|m| m.get("usage")) {
                self.input_tokens = usage
                    .get("input_tokens")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0);
                self.cache_read_tokens = usage
                    .get("cache_read_input_tokens")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0);
                self.cache_creation_tokens = usage
                    .get("cache_creation_input_tokens")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0);
            }
        }

        // Claude message_delta — output tokens (final cumulative value)
        if event_type == Some("message_delta") {
            if let Some(usage) = data.get("usage") {
                if let Some(v) = usage.get("output_tokens").and_then(|v| v.as_i64()) {
                    self.output_tokens = v;
                }
            }
        }

        // OpenAI format — full usage in final chunk
        if let Some(usage) = data.get("usage") {
            if usage.get("prompt_tokens").is_some() {
                if let Some(parsed) = parse_usage_value(usage) {
                    self.input_tokens = parsed.input_tokens;
                    self.output_tokens = parsed.output_tokens;
                    self.cache_read_tokens = parsed.cache_read_tokens;
                    self.cache_creation_tokens = parsed.cache_creation_tokens;
                }
            }
        }

        // OpenAI Responses streaming format — final events often wrap usage
        // under `response.usage` instead of putting it at the top level.
        if let Some(usage) = data
            .get("response")
            .and_then(|response| response.get("usage"))
            .or_else(|| {
                if event_type
                    .map(|event_type| event_type.starts_with("response."))
                    .unwrap_or(false)
                {
                    find_usage_value(&data)
                } else {
                    None
                }
            })
        {
            if let Some(parsed) = parse_usage_value(usage) {
                self.input_tokens = parsed.input_tokens;
                self.output_tokens = parsed.output_tokens;
                self.cache_read_tokens = parsed.cache_read_tokens;
                self.cache_creation_tokens = parsed.cache_creation_tokens;
            }
        }
        if let Some(parsed) = data
            .get("usageMetadata")
            .and_then(parse_gemini_usage_metadata)
        {
            self.input_tokens = parsed.input_tokens;
            self.output_tokens = parsed.output_tokens;
            self.cache_read_tokens = parsed.cache_read_tokens;
            self.cache_creation_tokens = parsed.cache_creation_tokens;
        }
        if self.model.is_none() {
            if let Some(m) = data
                .get("response")
                .and_then(|response| response.get("model"))
                .or_else(|| data.get("modelVersion"))
                .and_then(|v| v.as_str())
            {
                self.model = Some(m.to_string());
            }
        }
    }

    /// Flush any remaining buffered line (call when stream ends)
    pub fn flush(&mut self) {
        if !self.line_buffer.is_empty() {
            let line = std::mem::take(&mut self.line_buffer);
            let line = String::from_utf8_lossy(&line);
            self.process_sse_line(&line);
        }
    }

    /// Metadata, usage summaries and heartbeat events are not generated output.
    pub fn has_output(&self) -> bool {
        self.output_event_count > 0
    }

    pub fn output_event_count(&self) -> usize {
        self.output_event_count
    }

    pub fn get_usage(&self) -> Option<TokenUsage> {
        if self.input_tokens == 0
            && self.output_tokens == 0
            && self.cache_read_tokens == 0
            && self.cache_creation_tokens == 0
        {
            return None;
        }
        Some(TokenUsage {
            input_tokens: self.input_tokens,
            output_tokens: self.output_tokens,
            cache_read_tokens: self.cache_read_tokens,
            cache_creation_tokens: self.cache_creation_tokens,
        })
    }

    pub fn diagnostics_summary(&self) -> String {
        format!(
            "data_events={}, invalid_json={}, event_types=[{}], top_level_keys=[{}], model_seen={}",
            self.data_event_count,
            self.invalid_json_count,
            self.event_types.join(","),
            self.top_level_keys.join(","),
            self.model.as_deref().unwrap_or("")
        )
    }
}

fn contains_generated_output(data: &serde_json::Value) -> bool {
    let nonempty = |value: Option<&serde_json::Value>| {
        value
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.is_empty())
    };
    match data.get("type").and_then(|v| v.as_str()) {
        Some("content_block_delta") => {
            let delta = &data["delta"];
            ["text", "thinking", "partial_json"]
                .iter()
                .any(|key| nonempty(delta.get(key)))
        }
        Some("content_block_start") => {
            let block = &data["content_block"];
            nonempty(block.get("text"))
                || nonempty(block.get("thinking"))
                || (block["type"] == "tool_use" && nonempty(block.get("name")))
        }
        Some(
            "response.output_text.delta"
            | "response.refusal.delta"
            | "response.reasoning_text.delta"
            | "response.reasoning_summary_text.delta"
            | "response.function_call_arguments.delta",
        ) => nonempty(data.get("delta")),
        Some("response.output_item.added") => {
            let item = &data["item"];
            item["type"] == "function_call" && nonempty(item.get("name"))
        }
        _ => {
            data["choices"].as_array().is_some_and(|choices| {
                choices.iter().any(|choice| {
                    let delta = &choice["delta"];
                    ["content", "reasoning_content", "reasoning", "refusal"]
                        .iter()
                        .any(|key| nonempty(delta.get(key)))
                        || delta["tool_calls"].as_array().is_some_and(|calls| {
                            calls.iter().any(|call| {
                                nonempty(call["function"].get("name"))
                                    || nonempty(call["function"].get("arguments"))
                            })
                        })
                        || nonempty(delta["function_call"].get("name"))
                        || nonempty(delta["function_call"].get("arguments"))
                })
            }) || data["candidates"].as_array().is_some_and(|candidates| {
                candidates.iter().any(|candidate| {
                    candidate["content"]["parts"]
                        .as_array()
                        .is_some_and(|parts| {
                            parts.iter().any(|part| {
                                nonempty(part.get("text"))
                                    || nonempty(part["functionCall"].get("name"))
                            })
                        })
                })
            })
        }
    }
}

fn push_limited_unique(values: &mut Vec<String>, value: &str) {
    if values.len() >= 16 || values.iter().any(|existing| existing == value) {
        return;
    }
    values.push(value.to_string());
}

/// Parse usage from collected response data (handles both SSE and JSON)
pub fn parse_usage_from_response_data(
    response_text: &str,
    content_type: &str,
) -> (Option<TokenUsage>, Option<String>, bool) {
    let is_sse = content_type
        .to_ascii_lowercase()
        .contains("text/event-stream")
        || response_text.trim_start().starts_with("data:");

    if is_sse {
        let mut acc = StreamUsageAccumulator::new();
        acc.process_chunk(response_text);
        acc.flush();
        (acc.get_usage(), acc.model.clone(), true)
    } else {
        let (usage, model) = parse_usage_from_response(response_text);
        (usage, model, false)
    }
}
