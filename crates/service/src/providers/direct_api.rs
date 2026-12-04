mod workspace_tools;

use super::{LaunchContext, Reporter, SessionOutcome};
use crate::new_id;
use deskbound_protocol::application::EndpointProtocol;
use serde_json::{Value, json};
use std::{future::Future, path::Path, time::Duration};

const MAXIMUM_STEPS: usize = 40;
const MAXIMUM_RESPONSE_TOKENS: u32 = 8_192;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(300);
const STOP_POLL: Duration = Duration::from_millis(500);
const ERROR_BODY_CHARACTERS: usize = 500;
const DESKBOUND_TOOL_PREFIX: &str = "deskbound_";
const ADAPTER_OWNED_TOOLS: [&str; 2] = ["finish_task", "report_message"];

struct ToolCall {
    id: String,
    name: String,
    arguments: Value,
}

struct ModelTurn {
    text: String,
    calls: Vec<ToolCall>,
}

struct Conversation<'a> {
    protocol: EndpointProtocol,
    base_url: &'a str,
    api_key: Option<&'a str>,
    model: &'a str,
    instructions: &'a str,
    tools: Vec<(String, String, Value)>,
    messages: Vec<Value>,
}

pub(super) async fn run(
    context: &LaunchContext<'_>,
    reporter: &Reporter<'_>,
) -> Result<SessionOutcome, String> {
    let resolved = context
        .endpoint
        .as_ref()
        .ok_or("Direct API profiles need a model endpoint")?;
    let configuration = &context.task.configuration;
    if configuration.model.is_empty() {
        return Err("Direct API profiles need a model name".into());
    }
    let client = reqwest::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .build()
        .map_err(|error| error.to_string())?;
    let mut tools =
        workspace_tools::definitions(configuration.allow_edits, configuration.allow_shell);
    tools.extend(deskbound_tools(&client, context).await?);
    let mut conversation = Conversation {
        protocol: resolved.endpoint.protocol,
        base_url: &resolved.endpoint.base_url,
        api_key: resolved.api_key.as_deref(),
        model: &configuration.model,
        instructions: &context.instructions,
        tools,
        messages: Vec::new(),
    };
    conversation.add_user_text(&context.task.spec.title);
    let root = Path::new(context.directory);
    for _ in 0..MAXIMUM_STEPS {
        let Some(turn) = until_stopped(conversation.next_turn(&client), reporter).await? else {
            return Ok(SessionOutcome::Cancelled);
        };
        let turn = turn?;
        if !turn.text.is_empty() {
            reporter.assistant(&new_id(), &turn.text, false).await?;
        }
        if turn.calls.is_empty() {
            return Ok(SessionOutcome::Completed {
                success: true,
                native_thread: None,
            });
        }
        let mut results = Vec::new();
        for call in &turn.calls {
            if reporter.should_stop().await? {
                return Ok(SessionOutcome::Cancelled);
            }
            let (output, exit_code) = match call.name.strip_prefix(DESKBOUND_TOOL_PREFIX) {
                Some(tool) => call_deskbound(&client, context, tool, &call.arguments).await,
                None => {
                    let result = workspace_tools::execute(
                        root,
                        &call.name,
                        &call.arguments,
                        configuration.allow_edits,
                        configuration.allow_shell,
                    )
                    .await;
                    (result.output, result.exit_code)
                }
            };
            reporter
                .tool(
                    &call.id,
                    &call.name,
                    Some(exit_code),
                    &format!("{}\n{output}", call.arguments),
                )
                .await?;
            results.push((call.id.clone(), output, exit_code != 0));
        }
        conversation.add_tool_results(results);
    }
    reporter
        .assistant(
            &new_id(),
            &format!("Stopped after {MAXIMUM_STEPS} model steps without finishing"),
            false,
        )
        .await?;
    Ok(SessionOutcome::Completed {
        success: false,
        native_thread: None,
    })
}

async fn until_stopped<T>(
    work: impl Future<Output = T>,
    reporter: &Reporter<'_>,
) -> Result<Option<T>, String> {
    tokio::pin!(work);
    loop {
        tokio::select! {
            value = &mut work => return Ok(Some(value)),
            _ = tokio::time::sleep(STOP_POLL) => {
                if reporter.should_stop().await? {
                    return Ok(None);
                }
            }
        }
    }
}

impl Conversation<'_> {
    fn add_user_text(&mut self, text: &str) {
        self.messages.push(json!({"role":"user","content":text}));
    }

    fn add_tool_results(&mut self, results: Vec<(String, String, bool)>) {
        match self.protocol {
            EndpointProtocol::AnthropicMessages => {
                let content: Vec<Value> = results
                    .into_iter()
                    .map(|(id, output, failed)| {
                        json!({"type":"tool_result","tool_use_id":id,"content":output,"is_error":failed})
                    })
                    .collect();
                self.messages.push(json!({"role":"user","content":content}));
            }
            EndpointProtocol::OpenaiChat | EndpointProtocol::OpenaiResponses => {
                for (id, output, _) in results {
                    self.messages
                        .push(json!({"role":"tool","tool_call_id":id,"content":output}));
                }
            }
        }
    }

    // shortcut: whole responses, no token streaming; stream when users need live text from direct runs.
    async fn next_turn(&mut self, client: &reqwest::Client) -> Result<ModelTurn, String> {
        let (url, body) = match self.protocol {
            EndpointProtocol::AnthropicMessages => (
                format!("{}/messages", self.base_url),
                json!({
                    "model": self.model,
                    "max_tokens": MAXIMUM_RESPONSE_TOKENS,
                    "system": self.instructions,
                    "messages": self.messages,
                    "tools": self.tools.iter().map(|(name, description, schema)| {
                        json!({"name":name,"description":description,"input_schema":schema})
                    }).collect::<Vec<_>>(),
                }),
            ),
            EndpointProtocol::OpenaiChat | EndpointProtocol::OpenaiResponses => {
                let mut messages = vec![json!({"role":"system","content":self.instructions})];
                messages.extend(self.messages.iter().cloned());
                (
                    format!("{}/chat/completions", self.base_url),
                    json!({
                        "model": self.model,
                        "messages": messages,
                        "tools": self.tools.iter().map(|(name, description, schema)| {
                            json!({"type":"function","function":{"name":name,"description":description,"parameters":schema}})
                        }).collect::<Vec<_>>(),
                    }),
                )
            }
        };
        let mut request = client.post(&url).json(&body);
        request = match (self.protocol, self.api_key) {
            (EndpointProtocol::AnthropicMessages, key) => {
                let request = request.header("anthropic-version", "2023-06-01");
                match key {
                    Some(key) => request.header("x-api-key", key),
                    None => request,
                }
            }
            (_, Some(key)) => request.bearer_auth(key),
            (_, None) => request,
        };
        let response = request
            .send()
            .await
            .map_err(|error| format!("Model endpoint request failed: {}", error.without_url()))?;
        let status = response.status();
        let text = response.text().await.map_err(|error| error.to_string())?;
        if !status.is_success() {
            let excerpt: String = text.chars().take(ERROR_BODY_CHARACTERS).collect();
            return Err(format!("Model endpoint returned {status}: {excerpt}"));
        }
        let reply: Value = serde_json::from_str(&text)
            .map_err(|error| format!("Model endpoint returned invalid JSON: {error}"))?;
        match self.protocol {
            EndpointProtocol::AnthropicMessages => self.read_anthropic(reply),
            EndpointProtocol::OpenaiChat | EndpointProtocol::OpenaiResponses => {
                self.read_openai_chat(reply)
            }
        }
    }

    fn read_anthropic(&mut self, reply: Value) -> Result<ModelTurn, String> {
        let content = reply["content"]
            .as_array()
            .ok_or("Model reply has no content")?
            .clone();
        let mut turn = ModelTurn {
            text: String::new(),
            calls: Vec::new(),
        };
        for block in &content {
            match block["type"].as_str() {
                Some("text") => turn.text.push_str(block["text"].as_str().unwrap_or("")),
                Some("tool_use") => turn.calls.push(ToolCall {
                    id: block["id"].as_str().unwrap_or_default().to_owned(),
                    name: block["name"].as_str().unwrap_or_default().to_owned(),
                    arguments: block["input"].clone(),
                }),
                _ => {}
            }
        }
        self.messages
            .push(json!({"role":"assistant","content":content}));
        Ok(turn)
    }

    fn read_openai_chat(&mut self, reply: Value) -> Result<ModelTurn, String> {
        let message = reply["choices"][0]["message"].clone();
        if !message.is_object() {
            return Err("Model reply has no message".into());
        }
        let calls = message["tool_calls"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|call| ToolCall {
                id: call["id"].as_str().unwrap_or_default().to_owned(),
                name: call["function"]["name"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
                arguments: call["function"]["arguments"]
                    .as_str()
                    .and_then(|arguments| serde_json::from_str(arguments).ok())
                    .unwrap_or(Value::Null),
            })
            .collect();
        let text = message["content"].as_str().unwrap_or_default().to_owned();
        self.messages.push(message);
        Ok(ModelTurn { text, calls })
    }
}

async fn deskbound_tools(
    client: &reqwest::Client,
    context: &LaunchContext<'_>,
) -> Result<Vec<(String, String, Value)>, String> {
    let listed = mcp_request(client, context, "tools/list", json!({})).await?;
    Ok(listed["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|tool| {
            let name = tool["name"].as_str()?;
            (!ADAPTER_OWNED_TOOLS.contains(&name)).then(|| {
                (
                    format!("{DESKBOUND_TOOL_PREFIX}{name}"),
                    tool["description"].as_str().unwrap_or_default().to_owned(),
                    tool["inputSchema"].clone(),
                )
            })
        })
        .collect())
}

async fn call_deskbound(
    client: &reqwest::Client,
    context: &LaunchContext<'_>,
    tool: &str,
    arguments: &Value,
) -> (String, i32) {
    if ADAPTER_OWNED_TOOLS.contains(&tool) {
        return (format!("Tool {tool} is not available to this profile"), 1);
    }
    match mcp_request(
        client,
        context,
        "tools/call",
        json!({"name":tool,"arguments":arguments}),
    )
    .await
    {
        Ok(result) => {
            let text = result["content"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|block| block["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n");
            (text, i32::from(result["isError"] == true))
        }
        Err(error) => (error, 1),
    }
}

async fn mcp_request(
    client: &reqwest::Client,
    context: &LaunchContext<'_>,
    method: &str,
    params: Value,
) -> Result<Value, String> {
    let reply: Value = client
        .post(&context.mcp_endpoint)
        .bearer_auth(&context.credential)
        .json(&json!({"jsonrpc":"2.0","id":new_id(),"method":method,"params":params}))
        .send()
        .await
        .map_err(|error| format!("DeskBound MCP request failed: {}", error.without_url()))?
        .json()
        .await
        .map_err(|error| format!("DeskBound MCP reply is invalid: {error}"))?;
    if let Some(error) = reply.get("error") {
        return Err(format!("DeskBound MCP error: {error}"));
    }
    Ok(reply["result"].clone())
}
