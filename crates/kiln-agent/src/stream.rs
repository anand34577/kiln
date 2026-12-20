//! Replies that arrive piece by piece. Pieces are put back together into the
//! same JSON a whole reply has, so one parser reads both.

use serde_json::{json, Value};

/// Splits a byte stream into the `data:` payloads of server-sent events.
#[derive(Default)]
pub(crate) struct Events {
    pending: Vec<u8>,
    data: String,
}

impl Events {
    pub fn push(&mut self, bytes: &[u8]) -> Vec<String> {
        self.pending.extend_from_slice(bytes);
        let mut found = Vec::new();
        while let Some(end) = self.pending.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = self.pending.drain(..=end).collect();
            self.line(&String::from_utf8_lossy(&line), &mut found);
        }
        found
    }

    /// What is left when the stream ends without a final blank line.
    pub fn finish(&mut self) -> Vec<String> {
        let rest = std::mem::take(&mut self.pending);
        let mut found = Vec::new();
        self.line(&String::from_utf8_lossy(&rest), &mut found);
        self.line("", &mut found);
        found
    }

    fn line(&mut self, line: &str, found: &mut Vec<String>) {
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            if !self.data.is_empty() {
                found.push(std::mem::take(&mut self.data));
            }
        } else if let Some(data) = line.strip_prefix("data:") {
            if !self.data.is_empty() {
                self.data.push('\n');
            }
            self.data.push_str(data.strip_prefix(' ').unwrap_or(data));
        }
    }
}

fn append(target: &mut Value, text: &str) {
    match target {
        Value::String(existing) => existing.push_str(text),
        other => *other = json!(text),
    }
}

/// Rebuilds a whole reply from its pieces.
pub(crate) trait Assembly: Default + Send {
    /// Take one event and return any new visible text, or the server's error.
    fn add(&mut self, event: &Value) -> Result<Option<String>, String>;
    /// The whole reply, or why it cannot be trusted.
    fn finish(self) -> Result<Value, String>;
}

const CUT_OFF: &str = "The connection ended before the reply was complete. Try again.";
const DISORDER: &str = "The reply arrived out of order. Try again.";

fn error_text(event: &Value) -> Option<String> {
    let error = event.get("error").filter(|error| !error.is_null())?;
    let text = error["message"].as_str().or_else(|| error.as_str());
    Some(text.map_or_else(|| error.to_string(), str::to_owned))
}

#[derive(Default)]
pub(crate) struct OpenAi {
    content: String,
    calls: Vec<Value>,
    finish: Option<String>,
}

impl Assembly for OpenAi {
    fn add(&mut self, event: &Value) -> Result<Option<String>, String> {
        if let Some(error) = error_text(event) {
            return Err(error);
        }
        let choice = &event["choices"][0];
        if let Some(reason) = choice["finish_reason"].as_str() {
            self.finish = Some(reason.to_owned());
        }
        for piece in choice["delta"]["tool_calls"]
            .as_array()
            .into_iter()
            .flatten()
        {
            // Some servers leave the index out and send each call whole.
            let index = piece["index"]
                .as_u64()
                .map_or(self.calls.len(), |index| index as usize);
            if index > 255 {
                return Err("The reply asks for too many tools at once.".into());
            }
            while self.calls.len() <= index {
                self.calls
                    .push(json!({"id": "", "function": {"name": "", "arguments": ""}}));
            }
            let call = &mut self.calls[index];
            if let Some(id) = piece["id"].as_str().filter(|id| !id.is_empty()) {
                call["id"] = json!(id);
            }
            for field in ["name", "arguments"] {
                match &piece["function"][field] {
                    Value::String(text) => append(&mut call["function"][field], text),
                    whole @ Value::Object(_) => {
                        call["function"][field] = json!(whole.to_string());
                    }
                    _ => {}
                }
            }
        }
        let text = choice["delta"]["content"].as_str().unwrap_or_default();
        self.content.push_str(text);
        Ok((!text.is_empty()).then(|| text.to_owned()))
    }

    fn finish(self) -> Result<Value, String> {
        if self.finish.is_none() {
            return Err(CUT_OFF.into());
        }
        Ok(json!({"choices": [{
            "finish_reason": self.finish,
            "message": {"content": self.content, "tool_calls": self.calls},
        }]}))
    }
}

#[derive(Default)]
pub(crate) struct Anthropic {
    blocks: Vec<Value>,
    /// Tool input arrives as pieces of JSON text.
    inputs: Vec<String>,
    stop: Option<String>,
    ended: bool,
}

impl Assembly for Anthropic {
    fn add(&mut self, event: &Value) -> Result<Option<String>, String> {
        let index = event["index"].as_u64().unwrap_or_default() as usize;
        match event["type"].as_str().unwrap_or_default() {
            "error" => {
                return Err(error_text(event).unwrap_or_else(|| "The provider failed.".into()))
            }
            "content_block_start" => {
                if index != self.blocks.len() {
                    return Err(DISORDER.into());
                }
                let block = event["content_block"].clone();
                // Two paragraphs, not one run-on sentence.
                let gap = block["type"] == "text"
                    && self.blocks.iter().any(|block| block["type"] == "text");
                self.blocks.push(block);
                self.inputs.push(String::new());
                return Ok(gap.then(|| "\n".to_owned()));
            }
            "content_block_delta" => {
                let block = self.blocks.get_mut(index).ok_or(DISORDER)?;
                let delta = &event["delta"];
                let piece = |field: &str| delta[field].as_str().unwrap_or_default();
                match delta["type"].as_str().unwrap_or_default() {
                    "text_delta" => {
                        append(&mut block["text"], piece("text"));
                        return Ok(Some(piece("text").to_owned()));
                    }
                    "thinking_delta" => append(&mut block["thinking"], piece("thinking")),
                    "signature_delta" => append(&mut block["signature"], piece("signature")),
                    "input_json_delta" => self.inputs[index].push_str(piece("partial_json")),
                    _ => {}
                }
            }
            "message_delta" => {
                if let Some(reason) = event["delta"]["stop_reason"].as_str() {
                    self.stop = Some(reason.to_owned());
                }
            }
            "message_stop" => self.ended = true,
            _ => {}
        }
        Ok(None)
    }

    fn finish(mut self) -> Result<Value, String> {
        if !self.ended {
            return Err(CUT_OFF.into());
        }
        let cut = matches!(self.stop.as_deref(), Some("max_tokens" | "refusal"));
        for (block, input) in self.blocks.iter_mut().zip(&self.inputs) {
            if block["type"] == "tool_use" && !input.is_empty() {
                block["input"] = match serde_json::from_str(input) {
                    Ok(input) => input,
                    // The stop reason already says why, and nothing will run.
                    Err(_) if cut => Value::Null,
                    Err(_) => return Err("The model sent a tool call that is not valid.".into()),
                };
            }
        }
        Ok(json!({"stop_reason": self.stop, "content": self.blocks}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_survive_any_split() {
        let stream =
            "event: a\r\ndata: {\"x\":\"🦀\"}\r\n\r\n: note\n\ndata: one\ndata: two\n\ndata: end";
        for size in [1, 3, 7, 1000] {
            let mut events = Events::default();
            let mut found = Vec::new();
            for part in stream.as_bytes().chunks(size) {
                found.extend(events.push(part));
            }
            found.extend(events.finish());
            assert_eq!(found, ["{\"x\":\"🦀\"}", "one\ntwo", "end"]);
        }
    }

    #[test]
    fn a_reply_that_stops_halfway_is_an_error() {
        let mut open = OpenAi::default();
        open.add(&json!({"choices": [{"delta": {"content": "Hel"}}]}))
            .unwrap();
        assert!(open.finish().is_err());
        let mut claude = Anthropic::default();
        claude
            .add(&json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}))
            .unwrap();
        assert!(claude.finish().is_err());
        assert_eq!(
            OpenAi::default().add(&json!({"error": {"message": "full"}})),
            Err("full".into())
        );
    }

    #[test]
    fn invalid_tool_input_is_never_run() {
        let mut claude = Anthropic::default();
        for event in [
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "tool_use", "id": "a", "name": "upload", "input": {}}}),
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "input_json_delta", "partial_json": "{\"po"}}),
            json!({"type": "message_delta", "delta": {"stop_reason": "tool_use"}}),
            json!({"type": "message_stop"}),
        ] {
            claude.add(&event).unwrap();
        }
        assert!(claude.finish().is_err());
    }
}
