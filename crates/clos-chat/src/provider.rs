//! How to talk to each AI service: what a request looks like and what the pieces
//! of an answer mean.

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use alloc::{format, vec};

use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    Claude,
    ChatGpt,
}

/// A model that can be chosen with `/model`.
#[derive(Debug, PartialEq, Eq)]
pub struct Model {
    /// What to type to choose it.
    pub name: &'static str,
    pub id: &'static str,
    pub description: &'static str,
}

const CLAUDE_MODELS: &[Model] = &[
    Model {
        name: "opus",
        id: "claude-opus-5-6",
        description: "for demanding questions",
    },
    Model {
        name: "sonnet",
        id: "claude-sonnet-5-6",
        description: "half the price of opus",
    },
    Model {
        name: "haiku",
        id: "claude-haiku-5-5",
        description: "the cheapest and fastest",
    },
];

const CHATGPT_MODELS: &[Model] = &[
    Model {
        name: "astra",
        id: "gpt-6.3-astra",
        description: "for demanding questions",
    },
    Model {
        name: "sol",
        id: "gpt-6.2-sol",
        description: "for everyday work, a quarter of the price",
    },
    Model {
        name: "luna",
        id: "gpt-6-luna",
        description: "the cheapest and fastest",
    },
];

const MAX_TOKENS: u32 = 16_000;

const INSTRUCTIONS: &str = "\
You are chatting with a person through the text terminal of CLOS, a small \
experimental operating system with its own kernel. Answer in the language of the \
person. The terminal shows plain text only: write short paragraphs, use no \
Markdown, tables or emoji, and only characters of Western European languages. You \
cannot see or change anything on the machine, run programs or browse the web. If \
asked to, say so and explain what the person can do instead. CLOS is not Linux: \
its commands are listed by typing help after leaving this chat with /exit.";

impl Provider {
    pub const fn name(self) -> &'static str {
        match self {
            Provider::Claude => "Claude",
            Provider::ChatGpt => "ChatGPT",
        }
    }

    pub const fn host(self) -> &'static str {
        match self {
            Provider::Claude => "api.anthropic.com",
            Provider::ChatGpt => "api.openai.com",
        }
    }

    pub const fn path(self) -> &'static str {
        match self {
            Provider::Claude => "/v1/messages",
            Provider::ChatGpt => "/v1/responses",
        }
    }

    /// Where a person gets a key.
    pub const fn console(self) -> &'static str {
        match self {
            Provider::Claude => "https://platform.claude.com",
            Provider::ChatGpt => "https://platform.openai.com",
        }
    }

    /// The first one is the default.
    pub const fn models(self) -> &'static [Model] {
        match self {
            Provider::Claude => CLAUDE_MODELS,
            Provider::ChatGpt => CHATGPT_MODELS,
        }
    }

    pub fn headers(self, key: &str) -> Vec<(&'static str, String)> {
        let mut headers = vec![
            ("Content-Type", "application/json".to_string()),
            ("Accept", "text/event-stream".to_string()),
        ];
        match self {
            Provider::Claude => {
                headers.push(("x-api-key", key.to_string()));
                headers.push(("anthropic-version", "2026-10-21".to_string()));
                headers.push((
                    "anthropic-beta",
                    "server-side-fallback-2026-07-01".to_string(),
                ));
            }
            Provider::ChatGpt => headers.push(("Authorization", format!("Bearer {key}"))),
        }
        headers
    }

    /// The body of a request that continues a conversation.
    pub fn body(self, model: &Model, messages: &[Value]) -> Value {
        match self {
            Provider::Claude => {
                let mut body = json!({
                    "model": model.id,
                    "max_tokens": MAX_TOKENS,
                    "stream": true,
                    "system": INSTRUCTIONS,
                    "output_config": {"effort": "medium"},
                    "cache_control": {"type": "ephemeral"},
                    "messages": messages,
                });
                // If a safety filter stops the model, another one may answer.
                // There is none for Haiku.
                if model.name != "haiku" {
                    body["fallbacks"] = json!("default");
                }
                body
            }
            Provider::ChatGpt => {
                let mut input = vec![json!({"role": "developer", "content": INSTRUCTIONS})];
                input.extend_from_slice(messages);
                json!({
                    "model": model.id,
                    "max_output_tokens": MAX_TOKENS,
                    "stream": true,
                    "store": false,
                    "input": input,
                })
            }
        }
    }
}

/// Tokens that an answer used, as counted by the service.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
}

/// How an answer ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    Complete,
    /// It reached the limit of tokens.
    TooLong,
    /// The service declined to answer.
    Refused,
}

/// Puts an answer together from its events.
pub struct Answer {
    provider: Provider,
    /// Content blocks of Claude, or a single string for ChatGPT.
    blocks: Vec<Value>,
    pub usage: Usage,
    pub ending: Option<Ending>,
}

impl Answer {
    pub fn new(provider: Provider) -> Self {
        Self {
            provider,
            blocks: Vec::new(),
            usage: Usage::default(),
            ending: None,
        }
    }

    /// Takes the data of an event and returns the text to show. An error is a
    /// message from the service.
    pub fn add(&mut self, data: &str) -> Result<String, String> {
        // Services may add events, and none of them has to be understood.
        let Ok(event) = serde_json::from_str::<Value>(data) else {
            return Ok(String::new());
        };
        match self.provider {
            Provider::Claude => self.add_claude(&event),
            Provider::ChatGpt => self.add_chatgpt(&event),
        }
    }

    fn add_claude(&mut self, event: &Value) -> Result<String, String> {
        let kind = event["type"].as_str().unwrap_or("");
        match kind {
            "message_start" => self.count(&event["message"]["usage"]),
            "content_block_start" => {
                let block = event["content_block"].clone();
                let text = block["text"].as_str().unwrap_or("").to_string();
                self.blocks.push(block);
                return Ok(text);
            }
            "content_block_delta" => {
                let delta = &event["delta"];
                let field = match delta["type"].as_str().unwrap_or("") {
                    "text_delta" => "text",
                    "thinking_delta" => "thinking",
                    "signature_delta" => "signature",
                    _ => return Ok(String::new()),
                };
                let more = delta[field].as_str().unwrap_or("");
                if let Some(block) = self.blocks.last_mut() {
                    let mut value = block[field].as_str().unwrap_or("").to_string();
                    value.push_str(more);
                    block[field] = Value::String(value);
                }
                if field == "text" {
                    return Ok(more.to_string());
                }
            }
            "message_delta" => {
                self.count(&event["usage"]);
                self.ending = match event["delta"]["stop_reason"].as_str() {
                    None => self.ending,
                    Some("max_tokens" | "model_context_window_exceeded") => Some(Ending::TooLong),
                    Some("refusal") => Some(Ending::Refused),
                    Some(_) => Some(Ending::Complete),
                };
            }
            "error" => return Err(error_message(event)),
            _ => {}
        }
        Ok(String::new())
    }

    fn add_chatgpt(&mut self, event: &Value) -> Result<String, String> {
        let kind = event["type"].as_str().unwrap_or("");
        match kind {
            "response.output_text.delta" | "response.refusal.delta" => {
                let more = event["delta"].as_str().unwrap_or("");
                let mut text = self.plain_text();
                text.push_str(more);
                self.blocks = vec![Value::String(text)];
                return Ok(more.to_string());
            }
            "response.completed" => {
                self.count(&event["response"]["usage"]);
                self.ending = Some(Ending::Complete);
            }
            "response.incomplete" => {
                self.count(&event["response"]["usage"]);
                let reason = event["response"]["incomplete_details"]["reason"].as_str();
                self.ending = Some(match reason {
                    Some("content_filter") => Ending::Refused,
                    _ => Ending::TooLong,
                });
            }
            "response.failed" => return Err(error_message(&event["response"])),
            "error" => return Err(error_message(event)),
            _ => {}
        }
        Ok(String::new())
    }

    fn count(&mut self, usage: &Value) {
        let sum = |fields: &[&str]| {
            fields
                .iter()
                .filter_map(|field| usage[*field].as_u64())
                .sum()
        };
        let input = sum(&[
            "input_tokens",
            "cache_creation_input_tokens",
            "cache_read_input_tokens",
        ]);
        // Later events repeat the total, some of them without the input.
        self.usage.input = self.usage.input.max(input);
        self.usage.output = self.usage.output.max(sum(&["output_tokens"]));
    }

    fn plain_text(&self) -> String {
        self.blocks
            .iter()
            .filter_map(|block| block.as_str().or_else(|| block["text"].as_str()))
            .collect()
    }

    /// The message to add to the conversation. There is none if the answer is
    /// not worth keeping.
    pub fn into_message(self) -> Option<Value> {
        if self.ending? == Ending::Refused || self.plain_text().trim().is_empty() {
            return None;
        }
        let content = match self.provider {
            Provider::ChatGpt => Value::String(self.plain_text()),
            Provider::Claude => {
                // After another model took over, what the first one thought must
                // not be sent back. Everything else has to stay unchanged.
                let is = |block: &Value, kind: &str| block["type"] == kind;
                let takeover = self.blocks.iter().rposition(|block| is(block, "fallback"));
                let blocks = self
                    .blocks
                    .into_iter()
                    .enumerate()
                    .filter(|(index, block)| {
                        let is_before = takeover.is_some_and(|takeover| *index < takeover);
                        !is_before || is(block, "text") || is(block, "fallback")
                    });
                Value::Array(blocks.map(|(_, block)| block).collect())
            }
        };
        Some(json!({"role": "assistant", "content": content}))
    }
}

/// Finds the message in an error of either service.
pub fn error_message(error: &Value) -> String {
    [&error["error"]["message"], &error["message"]]
        .into_iter()
        .find_map(Value::as_str)
        .unwrap_or("the service reported an error without a message")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(provider: Provider, events: &[&str]) -> (String, Answer) {
        let mut answer = Answer::new(provider);
        let text = events
            .iter()
            .map(|event| answer.add(event).unwrap())
            .collect();
        (text, answer)
    }

    #[test]
    fn claude_answers_keep_their_thinking_blocks() {
        let (text, answer) = answer(
            Provider::Claude,
            &[
                r#"{"type":"message_start","message":{"usage":{"input_tokens":10,"cache_read_input_tokens":5,"output_tokens":1}}}"#,
                r#"{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"","signature":""}}"#,
                r#"{"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"abc"}}"#,
                r#"{"type":"content_block_stop","index":0}"#,
                r#"{"type":"ping"}"#,
                r#"{"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}}"#,
                r#"{"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"¡Ho"}}"#,
                r#"{"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"la!"}}"#,
                r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":12}}"#,
                r#"{"type":"message_stop"}"#,
            ],
        );
        assert_eq!(text, "¡Hola!");
        assert_eq!(
            answer.usage,
            Usage {
                input: 15,
                output: 12
            }
        );
        assert_eq!(answer.ending, Some(Ending::Complete));
        let expected = json!({"role": "assistant", "content": [
            {"type": "thinking", "thinking": "", "signature": "abc"},
            {"type": "text", "text": "¡Hola!"},
        ]});
        assert_eq!(answer.into_message(), Some(expected));
    }

    #[test]
    fn thinking_before_a_fallback_is_dropped() {
        let (_, answer) = answer(
            Provider::Claude,
            &[
                r#"{"type":"content_block_start","content_block":{"type":"thinking","thinking":"","signature":"1"}}"#,
                r#"{"type":"content_block_start","content_block":{"type":"text","text":"a"}}"#,
                r#"{"type":"content_block_start","content_block":{"type":"fallback","from":{"model":"x"},"to":{"model":"y"}}}"#,
                r#"{"type":"content_block_start","content_block":{"type":"thinking","thinking":"","signature":"2"}}"#,
                r#"{"type":"content_block_start","content_block":{"type":"text","text":"b"}}"#,
                r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"}}"#,
            ],
        );
        let message = answer.into_message().unwrap();
        let kinds: Vec<&str> = message["content"]
            .as_array()
            .unwrap()
            .iter()
            .map(|block| block["type"].as_str().unwrap())
            .collect();
        assert_eq!(kinds, ["text", "fallback", "thinking", "text"]);
        assert_eq!(message["content"][2]["signature"], "2");
    }

    #[test]
    fn chatgpt_answers() {
        let (text, answer) = answer(
            Provider::ChatGpt,
            &[
                r#"{"type":"response.created","response":{"id":"r"}}"#,
                r#"{"type":"response.output_text.delta","delta":"Hel"}"#,
                r#"{"type":"response.output_text.delta","delta":"lo"}"#,
                r#"{"type":"response.completed","response":{"usage":{"input_tokens":3,"output_tokens":2}}}"#,
                "[DONE]",
            ],
        );
        assert_eq!(text, "Hello");
        assert_eq!(
            answer.usage,
            Usage {
                input: 3,
                output: 2
            }
        );
        let expected = json!({"role": "assistant", "content": "Hello"});
        assert_eq!(answer.into_message(), Some(expected));
    }

    #[test]
    fn refused_empty_and_unfinished_answers_are_not_kept() {
        let text = r#"{"type":"content_block_start","content_block":{"type":"text","text":"a"}}"#;
        let refused = r#"{"type":"message_delta","delta":{"stop_reason":"refusal"}}"#;
        let done = r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"}}"#;
        for events in [&[text, refused][..], &[done], &[text]] {
            assert_eq!(answer(Provider::Claude, events).1.into_message(), None);
        }
    }

    #[test]
    fn errors_are_shown_with_their_message() {
        for (provider, event) in [
            (
                Provider::Claude,
                r#"{"type":"error","error":{"type":"overloaded_error","message":"busy"}}"#,
            ),
            (Provider::ChatGpt, r#"{"type":"error","message":"busy"}"#),
            (
                Provider::ChatGpt,
                r#"{"type":"response.failed","response":{"error":{"message":"busy"}}}"#,
            ),
        ] {
            assert_eq!(Answer::new(provider).add(event), Err("busy".to_string()));
        }
    }

    #[test]
    fn unexpected_events_are_harmless() {
        for provider in [Provider::Claude, Provider::ChatGpt] {
            let mut answer = Answer::new(provider);
            for event in [
                "",
                "null",
                "[]",
                "7",
                "{",
                r#"{"type":5}"#,
                r#"{"type":"content_block_delta"}"#,
                r#"{"type":"content_block_delta","delta":{"type":"text_delta","text":"x"}}"#,
                r#"{"type":"content_block_start"}"#,
                r#"{"type":"message_delta"}"#,
            ] {
                answer.add(event).unwrap();
            }
        }
    }

    #[test]
    fn requests_contain_the_conversation() {
        let messages = [json!({"role": "user", "content": "hi"})];
        let claude = Provider::Claude.body(&CLAUDE_MODELS[0], &messages);
        assert_eq!(claude["model"], "claude-opus-5-6");
        assert_eq!(claude["messages"][0]["content"], "hi");
        assert_eq!(claude["fallbacks"], "default");
        assert!(Provider::Claude.body(&CLAUDE_MODELS[2], &messages)["fallbacks"].is_null());
        let chatgpt = Provider::ChatGpt.body(&CHATGPT_MODELS[0], &messages);
        assert_eq!(chatgpt["input"][0]["role"], "developer");
        assert_eq!(chatgpt["input"][1]["content"], "hi");
        assert_eq!(chatgpt["store"], false);
    }
}
