use crate::{Failure, Service};
use axum::{
    Json, Router,
    extract::{
        State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response as HttpResponse},
    routing::{get, post},
};
use deskbound_protocol::application::*;
use serde_json::{Value, json};
use std::{collections::HashSet, sync::Arc};

fn token(headers: &HeaderMap) -> &str {
    headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .unwrap_or("")
}

async fn dispatch(service: Arc<Service>, token: String, request: Request) -> Reply {
    service.dispatch_async(&token, request).await
}

async fn rpc(
    State(service): State<Arc<Service>>,
    headers: HeaderMap,
    Json(request): Json<Request>,
) -> Json<Reply> {
    Json(dispatch(service, token(&headers).into(), request).await)
}

async fn socket(
    State(service): State<Arc<Service>>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> HttpResponse {
    let credential = token(&headers).to_owned();
    let check = dispatch(
        service.clone(),
        credential.clone(),
        Request {
            command_id: crate::new_id(),
            command: Command::Snapshot,
        },
    )
    .await;
    if check.result.is_err() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    upgrade.on_upgrade(move |socket| stream_socket(socket, service, credential))
}

async fn stream_socket(mut socket: WebSocket, service: Arc<Service>, credential: String) {
    let mut changes = service.changes.subscribe();
    loop {
        let frame = tokio::select! {
            change=changes.recv()=>match change {
                Ok(sequence)=>ServerFrame::Changed{sequence},
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_))=>ServerFrame::Changed{sequence:0},
                Err(_)=>break,
            },
            message=socket.recv()=>match message {
                Some(Ok(Message::Text(text)))=>match serde_json::from_str::<Request>(&text){
                    Ok(request)=>ServerFrame::Reply{reply:dispatch(service.clone(),credential.clone(),request).await},
                    Err(_)=>break,
                },
                Some(Ok(Message::Ping(bytes)))=>{if socket.send(Message::Pong(bytes)).await.is_err(){break;}continue;},
                _=>break,
            }
        };
        let Ok(encoded) = serde_json::to_string(&frame) else {
            break;
        };
        if socket.send(Message::Text(encoded.into())).await.is_err() {
            break;
        }
    }
}

fn tools() -> Value {
    let definitions = [
        (
            "delegate_task",
            "delegate_task",
            "Create a child task in an isolated workspace",
        ),
        (
            "read_task",
            "snapshot",
            "Read scoped task and agent status; send command {\"type\":\"snapshot\"}",
        ),
        ("read_thread", "read_thread", "Read a permitted thread"),
        (
            "read_message_output",
            "read_message_output",
            "Read a bounded page of recorded message output",
        ),
        (
            "send_thread_message",
            "send_message",
            "Append a user message",
        ),
        (
            "cancel_task",
            "cancel_task",
            "Request cancellation of owned task or descendants",
        ),
        (
            "report_message",
            "report_message",
            "Record observed text or tool activity",
        ),
        (
            "finish_task",
            "finish_task",
            "Finalize a simulated task; native runs are finalized by the provider adapter",
        ),
        (
            "request_approval",
            "request_approval",
            "Ask the human to approve an action",
        ),
    ];
    json!({"tools":definitions.map(|(name,command_type,description)|json!({"name":name,"description":description,"inputSchema":{"type":"object","properties":{"command_id":{"type":"string","description":"Unique ID for this call"},"command":{"type":"object","description":format!("DeskBound command payload; its type field must be {command_type}"),"properties":{"type":{"type":"string","const":command_type}},"required":["type"]}},"required":["command_id","command"]}}))})
}

async fn mcp(
    State(service): State<Arc<Service>>,
    headers: HeaderMap,
    Json(message): Json<Value>,
) -> HttpResponse {
    let credential = token(&headers).to_owned();
    let authentication = dispatch(
        service.clone(),
        credential.clone(),
        Request {
            command_id: crate::new_id(),
            command: Command::Snapshot,
        },
    )
    .await;
    if authentication.result.is_err() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let id = message.get("id").cloned();
    let method = message.get("method").and_then(Value::as_str).unwrap_or("");
    if id.is_none() {
        return StatusCode::ACCEPTED.into_response();
    }
    let id = id.unwrap_or(Value::Null);
    let result = match method {
        "initialize" => {
            json!({"protocolVersion":"2025-03-26","capabilities":{"tools":{}},"serverInfo":{"name":"deskbound","version":"0.1.0"}})
        }
        "ping" => json!({}),
        "tools/list" => tools(),
        "tools/call" => {
            let params = &message["params"];
            let name = params["name"].as_str().unwrap_or("");
            let parsed = serde_json::from_value::<Request>(params["arguments"].clone());
            match parsed {
                Ok(request) => {
                    let valid = matches!(
                        (name, &request.command),
                        ("delegate_task", Command::DelegateTask { .. })
                            | ("read_task", Command::Snapshot)
                            | ("read_thread", Command::ReadThread { .. })
                            | ("read_message_output", Command::ReadMessageOutput { .. })
                            | ("send_thread_message", Command::SendMessage { .. })
                            | ("cancel_task", Command::CancelTask { .. })
                            | ("report_message", Command::ReportMessage { .. })
                            | ("finish_task", Command::FinishTask { .. })
                            | ("request_approval", Command::RequestApproval { .. })
                            | ("submit_delivery_plan", Command::SubmitDeliveryPlan { .. })
                            | (
                                "submit_delivery_evidence",
                                Command::SubmitDeliveryEvidence { .. }
                            )
                            | ("run_verification", Command::RunVerification { .. })
                            | ("list_verifications", Command::ListVerifications { .. })
                            | ("cancel_verification", Command::CancelVerification { .. })
                            | (
                                "read_verification_output",
                                Command::ReadVerificationOutput { .. }
                            )
                    );
                    if !valid {
                        json!({"isError":true,"content":[{"type":"text","text":"Tool and command do not match"}]})
                    } else {
                        let mut reply =
                            dispatch(service.clone(), credential.clone(), request).await;
                        if reply.result.is_ok() {
                            let audit_service = service.clone();
                            let audit_credential = credential.clone();
                            let audit_tool = name.to_owned();
                            match tokio::task::spawn_blocking(move || {
                                audit_service.record_mcp_call(&audit_credential, &audit_tool)
                            })
                            .await
                            {
                                Ok(Ok(())) => {}
                                Ok(Err(error)) => eprintln!("MCP audit failed: {error}"),
                                Err(error) => eprintln!("MCP audit worker failed: {error}"),
                            }
                        }
                        if let Ok(Response::TaskCreated { token, .. }) = &mut reply.result {
                            token.clear();
                        }
                        json!({"isError":reply.result.is_err(),"content":[{"type":"text","text":serde_json::to_string(&reply).unwrap_or_else(|_|"serialization failure".into())}]})
                    }
                }
                Err(error) => {
                    json!({"isError":true,"content":[{"type":"text","text":error.to_string()}]})
                }
            }
        }
        _ => {
            return Json(
                json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Unknown method"}}),
            )
            .into_response();
        }
    };
    Json(json!({"jsonrpc":"2.0","id":id,"result":result})).into_response()
}

pub async fn serve(
    listener: tokio::net::TcpListener,
    service: Arc<Service>,
) -> Result<(), Failure> {
    *service
        .endpoint
        .lock()
        .map_err(|_| "Endpoint lock poisoned")? =
        Some(format!("http://{}/mcp", listener.local_addr()?));
    let effects = service.clone();
    let mut changes = effects.changes.subscribe();
    let effect_task = tokio::spawn(async move {
        let mut launched = HashSet::new();
        loop {
            if effects
                .shutting_down
                .load(std::sync::atomic::Ordering::Relaxed)
            {
                break;
            }
            let work = effects.clone();
            let token = effects.admin_token.clone();
            if let Err(error) = tokio::task::spawn_blocking(move || {
                work.run_pending(&token)?;
                work.run_delivery_pending(&token)
            })
            .await
            {
                eprintln!("Effect worker failed: {error}");
            }
            if let Ok(snapshot) = effects.snapshot_async().await {
                for task in snapshot.tasks.into_iter().filter(|task| {
                    task.configuration.runtime != RuntimeKind::Simulated
                        && task.worktree_path.is_some()
                        && matches!(task.state, TaskState::Running { .. })
                }) {
                    if launched.insert(task.id.clone()) {
                        let service = effects.clone();
                        let admin = service.admin_token.clone();
                        tokio::spawn(async move {
                            let id = task.id.clone();
                            if let Err(error) =
                                crate::providers::launch(task, service.clone(), admin.clone()).await
                            {
                                service
                                    .dispatch_async(
                                        &admin,
                                        Request {
                                            command_id: crate::new_id(),
                                            command: Command::FinishTask {
                                                task_id: id,
                                                success: false,
                                                summary: error,
                                                revision: None,
                                            },
                                        },
                                    )
                                    .await;
                            }
                        });
                    }
                }
            }
            if changes.recv().await.is_err() {
                break;
            }
        }
    });
    let router = Router::new()
        .route("/rpc", post(rpc))
        .route("/ws", get(socket))
        .route("/mcp", post(mcp))
        .with_state(service.clone());
    let shutdown = service.clone();
    let result = axum::serve(listener, router)
        .with_graceful_shutdown(async move {
            #[cfg(unix)]
            {
                if let Ok(mut terminate) =
                    tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                {
                    tokio::select! {_ = tokio::signal::ctrl_c()=>{},_ = terminate.recv()=>{}}
                } else {
                    let _ = tokio::signal::ctrl_c().await;
                }
            }
            #[cfg(not(unix))]
            {
                let _ = tokio::signal::ctrl_c().await;
            }
            shutdown
                .shutting_down
                .store(true, std::sync::atomic::Ordering::Relaxed);
            let _ = shutdown.changes.send(0);
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        })
        .await;
    effect_task.abort();
    result.map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::tools;
    use deskbound_protocol::application::Request;

    #[test]
    fn tool_schemas_name_the_command_type_each_tool_accepts() -> Result<(), String> {
        let listed = tools();
        let read_task = listed["tools"]
            .as_array()
            .and_then(|tools| tools.iter().find(|tool| tool["name"] == "read_task"))
            .ok_or("read_task missing")?;
        let command_type =
            &read_task["inputSchema"]["properties"]["command"]["properties"]["type"]["const"];
        assert_eq!(command_type, "snapshot");
        serde_json::from_value::<Request>(serde_json::json!({
            "command_id": "probe",
            "command": {"type": command_type},
        }))
        .map_err(|error| error.to_string())?;
        Ok(())
    }
}
