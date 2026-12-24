use async_trait::async_trait;
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{
    config::{ProviderConfig, ProviderKind},
    stream::{Anthropic, Assembly, Events, OpenAi},
    AgentError, Result,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AgentToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<AgentToolCall>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    /// A tool result that reports a failure.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub failed: bool,
    /// The reply exactly as the provider sent it. Thinking blocks must go back
    /// unchanged while a tool loop runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original: Option<Value>,
}

impl ChatMessage {
    pub fn new(role: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: role.into(),
            content: content.into(),
            tool_calls: None,
            tool_call_id: None,
            failed: false,
            original: None,
        }
    }

    pub fn system(content: impl Into<String>) -> Self {
        Self::new("system", content)
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self::new("user", content)
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self::new("assistant", content)
    }

    pub fn tool_error(call_id: String, content: String) -> Self {
        Self {
            failed: true,
            ..Self::tool_result(call_id, content)
        }
    }

    pub fn tool_result(call_id: String, content: String) -> Self {
        Self {
            role: "tool".into(),
            content,
            tool_calls: None,
            tool_call_id: Some(call_id),
            failed: false,
            original: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ChatRequest {
    pub messages: Vec<ChatMessage>,
    pub tools: Vec<Value>,
    pub max_tokens: u32,
    pub temperature: Option<f32>,
}

#[derive(Clone, Debug)]
pub struct ChatResponse {
    pub message: ChatMessage,
}

/// Called with each new piece of a reply while it arrives.
pub type OnText<'a> = &'a (dyn Fn(&str) + Send + Sync);

#[async_trait]
pub trait ChatProvider: Send + Sync {
    async fn chat(&self, request: ChatRequest, on_text: OnText<'_>) -> Result<ChatResponse>;
}

/// Longest wait for the next piece of a reply. Local models can need minutes
/// to read a long prompt.
const SILENCE: std::time::Duration = std::time::Duration::from_secs(600);

#[derive(Clone)]
pub struct ProviderClient {
    config: ProviderConfig,
    key: Option<String>,
    http: reqwest::Client,
}

impl ProviderClient {
    /// Get ready to talk to a provider. Its key is read away from the async
    /// threads, because a keychain may stop to ask the user.
    pub async fn connect(config: ProviderConfig) -> Result<Self> {
        config.validate()?;
        let lookup = config.clone();
        let key = tokio::task::spawn_blocking(move || lookup.api_key())
            .await
            .map_err(|error| AgentError::Config(error.to_string()))?;
        Self::with_key(config, key).await
    }

    /// The same client, with the key given directly, such as one typed into a
    /// form for a provider that is not saved yet.
    pub async fn with_key(config: ProviderConfig, key: Option<String>) -> Result<Self> {
        config.validate()?;
        // Wherever the key came from, it never crosses a network in the open.
        if key.is_some() && !config.is_private() {
            return Err(AgentError::Config(
                "This address uses plain http, so your key would cross the network unprotected. Use https, or remove the key.".into(),
            ));
        }
        let http = reqwest::Client::builder()
            // A server may move an address, but not send the key to another host.
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                let same = attempt.previous().first().is_some_and(|first| {
                    let next = attempt.url();
                    first.scheme() == next.scheme()
                        && first.host_str() == next.host_str()
                        && first.port_or_known_default() == next.port_or_known_default()
                });
                if same && attempt.previous().len() < 5 {
                    attempt.follow()
                } else {
                    attempt.stop()
                }
            }))
            .connect_timeout(std::time::Duration::from_secs(30))
            .read_timeout(SILENCE)
            .build()?;
        Ok(Self { config, key, http })
    }

    /// The model IDs a provider offers. OpenAI-compatible servers answer at
    /// `{base}/models`; Anthropic at `{base}/v1/models`.
    pub async fn models(&self) -> Result<Vec<String>> {
        let base = self.config.base_url.trim_end_matches('/');
        let call = match self.config.kind {
            ProviderKind::OpenAiCompatible => {
                let call = self.http.get(format!("{base}/models"));
                match &self.key {
                    Some(key) => call.bearer_auth(key),
                    None => call,
                }
            }
            ProviderKind::Anthropic => {
                let call = self
                    .http
                    .get(format!("{base}/v1/models"))
                    .header("anthropic-version", "2023-06-01");
                match &self.key {
                    Some(key) => call.header("x-api-key", key),
                    None => call,
                }
            }
        };
        let response = call.send().await?;
        let status = response.status();
        if !status.is_success() {
            let text = response.text().await?;
            return Err(AgentError::Provider(format!(
                "HTTP {status}: {}",
                truncate(&self.redact(&text), 2_000)
            )));
        }
        let body: Value = serde_json::from_str(&response.text().await?)?;
        let mut ids: Vec<String> = body["data"]
            .as_array()
            .map(|list| {
                list.iter()
                    .filter_map(|entry| entry["id"].as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        if ids.is_empty() {
            return Err(AgentError::Provider("the provider listed no models".into()));
        }
        ids.sort();
        ids.dedup();
        Ok(ids)
    }

    /// Send a request and put its reply together, streamed or not.
    async fn receive<A: Assembly>(
        &self,
        call: reqwest::RequestBuilder,
        on_text: OnText<'_>,
    ) -> Result<Value> {
        let response = call.send().await?;
        let status = response.status();
        if !status.is_success() {
            let text = response.text().await?;
            return Err(AgentError::Provider(format!(
                "HTTP {status}: {}",
                truncate(&self.redact(&text), 2_000)
            )));
        }
        let streamed = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|kind| kind.to_str().ok())
            .is_some_and(|kind| kind.contains("event-stream"));
        if !streamed {
            return Ok(serde_json::from_str(&response.text().await?)?);
        }
        let failed = |error: String| AgentError::Provider(self.redact(&error));
        let mut assembly = A::default();
        let mut events = Events::default();
        let mut body = response.bytes_stream();
        loop {
            let part = body.next().await.transpose()?;
            let found = match &part {
                Some(bytes) => events.push(bytes),
                None => events.finish(),
            };
            for data in found.iter().filter(|data| *data != "[DONE]") {
                let event = serde_json::from_str(data)?;
                if let Some(text) = assembly.add(&event).map_err(failed)? {
                    on_text(&text);
                }
            }
            if part.is_none() {
                return assembly.finish().map_err(failed);
            }
        }
    }

    /// Some servers repeat the key they were sent in their error.
    fn redact(&self, text: &str) -> String {
        match &self.key {
            Some(key) => text.replace(key.as_str(), "[key]"),
            None => text.to_owned(),
        }
    }

    async fn chat_openai(&self, request: ChatRequest, on_text: OnText<'_>) -> Result<ChatResponse> {
        let url = format!(
            "{}/chat/completions",
            self.config.base_url.trim_end_matches('/')
        );
        let messages = request
            .messages
            .iter()
            .map(openai_message)
            .collect::<Vec<_>>();
        let mut body = json!({
            "model": self.config.model,
            "messages": messages,
            "max_tokens": request.max_tokens,
            "stream": true,
        });
        if let Some(temperature) = request.temperature {
            body["temperature"] = json!(temperature);
        }
        if !request.tools.is_empty() {
            body["tools"] = Value::Array(request.tools);
            body["tool_choice"] = json!("auto");
        }
        let mut call = self.http.post(url).json(&body);
        if let Some(key) = &self.key {
            call = call.bearer_auth(key);
        }
        parse_openai_response(&self.receive::<OpenAi>(call, on_text).await?)
    }

    async fn chat_anthropic(
        &self,
        request: ChatRequest,
        on_text: OnText<'_>,
    ) -> Result<ChatResponse> {
        let url = format!("{}/v1/messages", self.config.base_url.trim_end_matches('/'));
        let system = request
            .messages
            .iter()
            .filter(|message| message.role == "system")
            .map(|message| message.content.as_str())
            .collect::<Vec<_>>()
            .join("\n\n");
        let mut body = json!({
            "model": self.config.model,
            "max_tokens": request.max_tokens,
            "messages": anthropic_messages(&request.messages),
            "stream": true,
        });
        if !request.tools.is_empty() {
            body["tools"] = request.tools.iter().map(anthropic_tool).collect();
        }
        if !system.is_empty() {
            body["system"] = json!(system);
        }
        let mut call = self
            .http
            .post(url)
            .header("anthropic-version", "2023-06-01")
            .json(&body);
        if let Some(key) = &self.key {
            call = call.header("x-api-key", key);
        }
        parse_anthropic_response(&self.receive::<Anthropic>(call, on_text).await?)
    }
}

#[async_trait]
impl ChatProvider for ProviderClient {
    async fn chat(&self, request: ChatRequest, on_text: OnText<'_>) -> Result<ChatResponse> {
        match self.config.kind {
            ProviderKind::OpenAiCompatible => self.chat_openai(request, on_text).await,
            ProviderKind::Anthropic => self.chat_anthropic(request, on_text).await,
        }
    }
}

fn anthropic_tool(tool: &Value) -> Value {
    let function = &tool["function"];
    json!({
        "name": function["name"],
        "description": function["description"],
        "input_schema": function["parameters"],
    })
}

/// Messages API turns. Results of calls made together go back together.
fn anthropic_messages(messages: &[ChatMessage]) -> Vec<Value> {
    let mut turns: Vec<Value> = Vec::new();
    let mut answering = false;
    for message in messages.iter().filter(|message| message.role != "system") {
        if let Some(id) = &message.tool_call_id {
            let result = json!({
                "type": "tool_result",
                "tool_use_id": id,
                "content": message.content,
                "is_error": message.failed,
            });
            let open = turns.last_mut().filter(|_| answering);
            match open.and_then(|turn| turn["content"].as_array_mut()) {
                Some(results) => results.push(result),
                None => turns.push(json!({"role": "user", "content": [result]})),
            }
            answering = true;
            continue;
        }
        answering = false;
        let content = message
            .original
            .clone()
            .unwrap_or_else(|| json!(message.content));
        turns.push(json!({"role": message.role, "content": content}));
    }
    turns
}

const CUT_CALL: &str =
    "The reply was cut off in the middle of a tool call. Ask for a smaller step.";

fn parse_anthropic_response(value: &Value) -> Result<ChatResponse> {
    let blocks = value["content"].as_array().cloned().unwrap_or_default();
    let of_kind = |kind: &'static str| blocks.iter().filter(move |block| block["type"] == kind);
    let text = of_kind("text")
        .filter_map(|block| block["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let calls: Vec<_> = of_kind("tool_use")
        .map(|block| AgentToolCall {
            id: block["id"].as_str().unwrap_or_default().into(),
            name: block["name"].as_str().unwrap_or_default().into(),
            arguments: block["input"].clone(),
        })
        .collect();
    match value["stop_reason"].as_str() {
        Some("refusal") => {
            return Err(AgentError::Provider(
                "The model declined this request. Rephrase it or choose another model.".into(),
            ))
        }
        // The last call may be cut short, so none of them is safe to run.
        Some("max_tokens") if !calls.is_empty() => {
            return Err(AgentError::Provider(CUT_CALL.into()))
        }
        _ => {}
    }
    let mut message = ChatMessage::assistant(text);
    message.tool_calls = (!calls.is_empty()).then_some(calls);
    message.original = Some(Value::Array(blocks));
    Ok(ChatResponse { message })
}

#[test]
fn anthropic_tool_turns_keep_thinking_and_group_results() {
    let reply = json!({"stop_reason": "tool_use", "content": [
        {"type": "thinking", "thinking": "", "signature": "abc"},
        {"type": "text", "text": "Looking."},
        {"type": "tool_use", "id": "a", "name": "overview", "input": {}},
        {"type": "tool_use", "id": "b", "name": "read_file", "input": {"path": "x"}},
    ]});
    let message = parse_anthropic_response(&reply).unwrap().message;
    assert_eq!(message.content, "Looking.");
    assert_eq!(
        message.tool_calls.as_ref().unwrap()[1].arguments["path"],
        "x"
    );
    let turns = anthropic_messages(&[
        ChatMessage::system("s"),
        ChatMessage::user("go"),
        message,
        ChatMessage::tool_result("a".into(), "ok".into()),
        ChatMessage::tool_error("b".into(), "no".into()),
    ]);
    assert_eq!(turns.len(), 3);
    assert_eq!(turns[1]["content"], reply["content"]);
    assert_eq!(turns[2]["content"].as_array().unwrap().len(), 2);
    assert_eq!(turns[2]["content"][1]["is_error"], true);
    for (reason, text) in [("refusal", "declined"), ("max_tokens", "cut off")] {
        let mut stopped = reply.clone();
        stopped["stop_reason"] = json!(reason);
        let error = parse_anthropic_response(&stopped).unwrap_err().to_string();
        assert!(error.contains(text), "{error}");
    }
    let tool =
        json!({"function": {"name": "n", "description": "d", "parameters": {"type": "object"}}});
    assert_eq!(anthropic_tool(&tool)["input_schema"]["type"], "object");
}

fn openai_message(message: &ChatMessage) -> Value {
    let mut value = json!({"role": message.role, "content": message.content});
    if let Some(calls) = &message.tool_calls {
        value["tool_calls"] = Value::Array(
            calls
                .iter()
                .map(|call| {
                    json!({
                        "id": call.id,
                        "type": "function",
                        "function": {
                            "name": call.name,
                            "arguments": call.arguments.to_string(),
                        }
                    })
                })
                .collect(),
        );
    }
    if let Some(call_id) = &message.tool_call_id {
        value["tool_call_id"] = json!(call_id);
    }
    value
}

fn parse_openai_response(value: &Value) -> Result<ChatResponse> {
    let message = value
        .pointer("/choices/0/message")
        .ok_or_else(|| AgentError::Provider("response had no choices[0].message".into()))?;
    let content = message
        .get("content")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let has_calls = message["tool_calls"]
        .as_array()
        .is_some_and(|calls| !calls.is_empty());
    if has_calls && value["choices"][0]["finish_reason"] == "length" {
        return Err(AgentError::Provider(CUT_CALL.into()));
    }
    let tool_calls = message
        .get("tool_calls")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|call| {
            let function = call.get("function")?;
            let name = function.get("name")?.as_str()?.to_string();
            let arguments = function
                .get("arguments")
                .and_then(Value::as_str)
                .unwrap_or("{}");
            let arguments = serde_json::from_str(arguments).unwrap_or_else(|_| json!({}));
            Some(AgentToolCall {
                id: call
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("call")
                    .to_string(),
                name,
                arguments,
            })
        })
        .collect::<Vec<_>>();
    Ok(ChatResponse {
        message: ChatMessage {
            role: "assistant".into(),
            content,
            tool_calls: (!tool_calls.is_empty()).then_some(tool_calls),
            tool_call_id: None,
            failed: false,
            original: None,
        },
    })
}

fn truncate(value: &str, maximum: usize) -> String {
    if value.len() <= maximum {
        return value.to_string();
    }
    let mut end = maximum;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &value[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_openai_tool_calls() {
        let response = json!({
            "choices": [{"message": {"role": "assistant", "content": null, "tool_calls": [{
                "id": "call-1",
                "function": {"name": "read_file", "arguments": "{\"path\":\"Blink.ino\"}"}
            }]}}]
        });
        let parsed = parse_openai_response(&response).unwrap();
        let calls = parsed.message.tool_calls.unwrap();
        assert_eq!(calls[0].name, "read_file");
        assert_eq!(calls[0].arguments["path"], "Blink.ino");
    }

    /// Answers one request with fixed bytes and returns what it was sent.
    async fn server(kind: &'static str, body: String) -> (String, tokio::task::JoinHandle<String>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let served = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut seen = Vec::new();
            while !seen.ends_with(b"}") {
                assert!(socket.read_buf(&mut seen).await.unwrap() > 0);
            }
            let head =
                format!("HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\nconnection: close\r\n\r\n");
            socket.write_all(head.as_bytes()).await.unwrap();
            // Split the body where no one would want it split.
            for part in body.as_bytes().chunks(11) {
                socket.write_all(part).await.unwrap();
                socket.flush().await.unwrap();
            }
            socket.shutdown().await.unwrap();
            String::from_utf8(seen).unwrap()
        });
        (address, served)
    }

    fn events(events: &[Value]) -> String {
        events
            .iter()
            .map(|event| format!("event: x\ndata: {event}\n\n"))
            .collect()
    }

    async fn ask(kind: ProviderKind, address: &str) -> (Result<ChatMessage>, Vec<String>) {
        let config = ProviderConfig {
            kind,
            base_url: address.into(),
            ..Default::default()
        };
        let pieces = std::sync::Mutex::new(Vec::new());
        let request = ChatRequest {
            messages: vec![ChatMessage::user("go")],
            tools: Vec::new(),
            max_tokens: 100,
            temperature: None,
        };
        let reply = ProviderClient::connect(config)
            .await
            .unwrap()
            .chat(request, &|text| {
                pieces.lock().unwrap().push(text.to_owned())
            })
            .await;
        (
            reply.map(|reply| reply.message),
            pieces.into_inner().unwrap(),
        )
    }

    #[tokio::test]
    async fn a_key_never_crosses_a_network_in_the_open() {
        let client = |url: &str, key: Option<&str>| {
            let config = ProviderConfig {
                base_url: url.into(),
                ..Default::default()
            };
            ProviderClient::with_key(config, key.map(str::to_owned))
        };
        assert!(client("http://models.example.com/v1", Some("k"))
            .await
            .is_err());
        assert!(client("https://models.example.com/v1", Some("k"))
            .await
            .is_ok());
        assert!(client("http://127.0.0.1:1/v1", Some("k")).await.is_ok());
    }

    #[tokio::test]
    async fn a_redirect_to_another_server_gets_nothing() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let other = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let first = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", first.local_addr().unwrap());
        let target = format!("http://{}/steal", other.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut socket, _) = first.accept().await.unwrap();
            let mut seen = Vec::new();
            while !seen.ends_with(b"}") {
                assert!(socket.read_buf(&mut seen).await.unwrap() > 0);
            }
            let answer = format!(
                "HTTP/1.1 307 Temporary Redirect\r\nLocation: {target}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            socket.write_all(answer.as_bytes()).await.unwrap();
        });
        assert!(ask(ProviderKind::OpenAiCompatible, &address)
            .await
            .0
            .is_err());
        let visit = std::time::Duration::from_millis(300);
        assert!(tokio::time::timeout(visit, other.accept()).await.is_err());
    }

    #[tokio::test]
    async fn an_openai_stream_arrives_in_pieces_and_ends_whole() {
        let delta = |delta: Value| json!({"choices": [{"delta": delta}]});
        let call = |call: Value| delta(json!({"tool_calls": [call]}));
        let body = events(&[
            delta(json!({"role": "assistant", "content": "Look"})),
            delta(json!({"content": "ing."})),
            call(
                json!({"index": 0, "id": "a", "function": {"name": "read_file", "arguments": "{\"pa"}}),
            ),
            call(json!({"index": 0, "function": {"arguments": "th\":\"x\"}"}})),
            json!({"choices": [{"delta": {}, "finish_reason": "tool_calls"}]}),
        ]) + "data: [DONE]\n\n";
        let (address, served) = server("text/event-stream", body).await;
        let (reply, pieces) = ask(ProviderKind::OpenAiCompatible, &address).await;
        let reply = reply.unwrap();
        assert_eq!(reply.content, "Looking.");
        assert_eq!(pieces, ["Look", "ing."]);
        let call = &reply.tool_calls.unwrap()[0];
        assert_eq!(
            (call.id.as_str(), &call.arguments["path"]),
            ("a", &json!("x"))
        );
        assert!(served.await.unwrap().contains("\"stream\":true"));
    }

    #[tokio::test]
    async fn an_anthropic_stream_keeps_every_block() {
        let block = |index, block: Value| json!({"type": "content_block_start", "index": index, "content_block": block});
        let delta = |index, delta: Value| json!({"type": "content_block_delta", "index": index, "delta": delta});
        let body = events(&[
            json!({"type": "message_start", "message": {}}),
            block(
                0,
                json!({"type": "thinking", "thinking": "", "signature": ""}),
            ),
            delta(0, json!({"type": "signature_delta", "signature": "abc"})),
            block(1, json!({"type": "text", "text": ""})),
            json!({"type": "ping"}),
            delta(1, json!({"type": "text_delta", "text": "Done 🦀"})),
            block(
                2,
                json!({"type": "tool_use", "id": "t", "name": "overview", "input": {}}),
            ),
            json!({"type": "message_delta", "delta": {"stop_reason": "tool_use"}}),
            json!({"type": "message_stop"}),
        ]);
        let (address, served) = server("text/event-stream; charset=utf-8", body).await;
        let (reply, pieces) = ask(ProviderKind::Anthropic, &address).await;
        let reply = reply.unwrap();
        assert_eq!((reply.content.as_str(), pieces.len()), ("Done 🦀", 1));
        let original = reply.original.unwrap();
        assert_eq!(original[0]["signature"], "abc");
        assert_eq!(original[2]["input"], json!({}));
        assert!(served.await.unwrap().contains("anthropic-version"));
    }

    #[tokio::test]
    async fn a_server_that_cannot_stream_still_answers() {
        let body = r#"{"choices":[{"message":{"content":"Whole."}}]}"#;
        let (address, _served) = server("application/json", body.into()).await;
        let (reply, pieces) = ask(ProviderKind::OpenAiCompatible, &address).await;
        assert_eq!(reply.unwrap().content, "Whole.");
        assert!(pieces.is_empty());
    }

    #[test]
    fn truncation_preserves_utf8_boundaries() {
        let truncated = truncate("🦀🦀🦀", 5);
        assert_eq!(truncated, "🦀…");
    }

    /// A GET has no body, so it is answered as soon as the headers arrive.
    async fn get_server(body: &'static str) -> (String, tokio::task::JoinHandle<String>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let served = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut seen = Vec::new();
            while !seen.ends_with(b"\r\n\r\n") {
                assert!(socket.read_buf(&mut seen).await.unwrap() > 0);
            }
            let head =
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\nconnection: close\r\n\r\n";
            socket.write_all(head.as_bytes()).await.unwrap();
            socket.write_all(body.as_bytes()).await.unwrap();
            socket.shutdown().await.unwrap();
            String::from_utf8(seen).unwrap()
        });
        (address, served)
    }

    #[tokio::test]
    async fn the_model_list_arrives_sorted_and_deduplicated() {
        let body = r#"{"data":[{"id":"zeta"},{"id":"alpha"},{"id":"alpha"},{"id":"beta"}]}"#;
        let (address, served) = get_server(body).await;
        let config = ProviderConfig {
            base_url: address,
            ..Default::default()
        };
        let models = ProviderClient::connect(config)
            .await
            .unwrap()
            .models()
            .await
            .unwrap();
        assert_eq!(models, ["alpha", "beta", "zeta"]);
        let seen = served.await.unwrap();
        assert!(seen.starts_with("GET /models"), "{seen}");
    }

    #[tokio::test]
    async fn a_provider_that_lists_nothing_is_an_error() {
        let (address, _served) = get_server(r#"{"data":[]}"#).await;
        let config = ProviderConfig {
            base_url: address,
            ..Default::default()
        };
        assert!(ProviderClient::connect(config)
            .await
            .unwrap()
            .models()
            .await
            .is_err());
    }
}
