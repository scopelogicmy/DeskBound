use crate::{Failure, Service};
use axum::{
    Json, Router,
    extract::{
        DefaultBodyLimit, State, WebSocketUpgrade,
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
                    Ok(request)=>ServerFrame::Reply{reply:Box::new(dispatch(service.clone(),credential.clone(),request).await)},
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

fn tools(role: Option<deskbound_protocol::AgentRole>) -> Value {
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
        (
            "run_verification",
            "run_verification",
            "Run a recorded verification in the assigned test workspace. command={type:run_verification,task_id,program,arguments:[string]}. Returns verification ID and exact candidate revision.",
        ),
        (
            "list_verifications",
            "list_verifications",
            "Read actual recorded checks. command={type:list_verifications,task_id}. Never infer success from a started process.",
        ),
        (
            "read_verification_output",
            "read_verification_output",
            "Read bounded raw check output. command={type:read_verification_output,verification_id,offset,limit}.",
        ),
        (
            "cancel_verification",
            "cancel_verification",
            "Cancel an owned recorded check. command={type:cancel_verification,verification_id}.",
        ),
    ];
    let mut definitions: Vec<Value> = definitions.map(|(name,command_type,description)|json!({"name":name,"description":description,"inputSchema":{"type":"object","properties":{"command_id":{"type":"string","description":"Unique ID for this call"},"command":{"type":"object","description":format!("DeskBound command payload; its type field must be {command_type}"),"properties":{"type":{"type":"string","const":command_type}},"required":["type"]}},"required":["command_id","command"]}})).into();
    definitions.extend(workflow_tools());
    definitions.push(json!({
        "name":"compose_evidence",
        "description":"Run 1 to 8 scoped read-only steps server-side and return only return_step. Intermediate results stay outside model context. A query step is {type:query,command:{type:search_evidence,objective_id,query,offset,limit}} or another read workflow command. A dependent read is {type:read_search_hit,search_step:0,hit:0,offset:0,limit:4096}. Every step retains authorization. Failure reports failed_step and stops. No mutation, shell, SQL, approvals, or arbitrary scripts.",
        "inputSchema":{"type":"object","properties":{
            "command_id":{"type":"string"},"steps":{"type":"array","minItems":1,"maxItems":8,"items":{"type":"object"}},
            "return_step":{"type":"integer","minimum":0},"output_limit":{"type":"integer","minimum":256,"maximum":32768}
        },"required":["command_id","steps","return_step","output_limit"],"additionalProperties":false}
    }));
    if let Some(role) = role {
        use deskbound_protocol::AgentRole;
        definitions.retain(|tool| {
            let name = tool["name"].as_str().unwrap_or("");
            if matches!(
                name,
                "read_board"
                    | "get_job"
                    | "read_handoff"
                    | "search_evidence"
                    | "read_artifact"
                    | "compose_evidence"
                    | "request_approval"
            ) {
                return true;
            }
            match role {
                AgentRole::Chief => matches!(
                    name,
                    "record_spec"
                        | "create_job"
                        | "ready_job"
                        | "start_job"
                        | "accept_handoff"
                        | "accept_job"
                        | "rework_job"
                        | "cancel_job"
                ),
                AgentRole::Spec => matches!(
                    name,
                    "record_spec" | "store_artifact" | "submit_handoff" | "accept_handoff"
                ),
                AgentRole::Breaker => matches!(
                    name,
                    "store_artifact"
                        | "submit_handoff"
                        | "accept_handoff"
                        | "run_verification"
                        | "list_verifications"
                        | "read_verification_output"
                        | "cancel_verification"
                ),
                _ => matches!(name, "store_artifact" | "submit_handoff" | "accept_handoff"),
            }
        });
    }
    json!({"tools": definitions})
}

fn workflow_tools() -> Vec<Value> {
    let string = json!({"type":"string"});
    let object = json!({"type":"object"});
    let integer = json!({"type":"integer","minimum":0});
    let entries = [
        (
            "read_board",
            "Read the scoped internal job board. offset and limit bound results.",
            json!({"objective_id":{"type":["string","null"]},"offset":integer,"limit":integer}),
            vec!["offset", "limit"],
        ),
        (
            "get_job",
            "Read one permitted job, owner, spec revision, attempt and state.",
            json!({"job_id":string}),
            vec!["job_id"],
        ),
        (
            "record_spec",
            "Chief or assigned Spec records an immutable spec: id, objective_id, criteria [{id,requirement}], out_of_scope [string], supersedes string or null.",
            json!({"spec":object}),
            vec!["spec"],
        ),
        (
            "create_job",
            "Chief creates a backlog job. draft: objective_id,title,role (gatekeeper/scout/spec/builder/breaker/operator),dependencies [job IDs],spec_revision string or null,instructions,review_of string or null. Breaker review_of cites a submitted Builder job before it is Done.",
            json!({"draft":object}),
            vec!["draft"],
        ),
        (
            "ready_job",
            "Chief authorizes dependency-ready work against its recorded criteria.",
            json!({"job_id":string}),
            vec!["job_id"],
        ),
        (
            "start_job",
            "Chief dispatches a Ready job to an existing role-matched profile in its own workspace. Returns compact job identity, not child credentials.",
            json!({"job_id":string,"agent_id":string}),
            vec!["job_id", "agent_id"],
        ),
        (
            "submit_handoff",
            "Submit a protocol-shaped HandoffPackage v1. Every nested object uses the fields shown by inputSchema. decisions[].evidence and artifacts[] contain ArtifactReference objects {id,sha256,revision}, not prose. producer and recipient require both role and task_id. verification is [] unless citing an actual service-owned run_verification record; never invent a verification_id. open_questions and blockers are arrays of {question,owner,required_input}. Store raw artifacts first; cite exact criterion proof and locator; unknowns are explicit; no done claims.",
            json!({"package":handoff_package_schema()}),
            vec!["package"],
        ),
        (
            "read_handoff",
            "Retrieve one permitted immutable handoff package.",
            json!({"handoff_id":string}),
            vec!["handoff_id"],
        ),
        (
            "accept_handoff",
            "Recipient accepts ownership of the handoff; does not mark the job Done.",
            json!({"handoff_id":string}),
            vec!["handoff_id"],
        ),
        (
            "accept_job",
            "Chief accepts criterion-bound independent evidence; provider completion is insufficient.",
            json!({"job_id":string,"handoff_id":string}),
            vec!["job_id", "handoff_id"],
        ),
        (
            "rework_job",
            "Chief records a failed criterion and a bounded new attempt.",
            json!({"job_id":string,"reason":string}),
            vec!["job_id", "reason"],
        ),
        (
            "cancel_job",
            "Chief requests cancellation of queued or running job execution.",
            json!({"job_id":string}),
            vec!["job_id"],
        ),
        (
            "store_artifact",
            "Persist immutable raw evidence. upload: objective_id,job_id,title,revision,source,text. Returns id/sha256/revision. Max 4 MiB.",
            json!({"upload":object}),
            vec!["upload"],
        ),
        (
            "search_evidence",
            "Search scoped raw evidence with ranked bounded snippets. Retrieve exact artifact pages only when needed.",
            json!({"objective_id":string,"query":string,"offset":integer,"limit":integer}),
            vec!["objective_id", "query", "offset", "limit"],
        ),
        (
            "read_artifact",
            "Read an exact immutable artifact reference {id,sha256,revision}. UTF-8 byte cursor, max 32768 bytes.",
            json!({"artifact":object,"offset":integer,"limit":integer}),
            vec!["artifact", "offset", "limit"],
        ),
    ];
    entries.into_iter().map(|(name,description,mut properties,mut required)| {
        properties["command_id"] = json!({"type":"string","description":"Stable idempotency key for retries"});
        required.push("command_id");
        json!({"name":name,"description":description,"inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false}})
    }).collect()
}

fn handoff_package_schema() -> Value {
    let string = json!({"type":"string"});
    let reference = json!({
        "type":"object",
        "properties":{"id":string,"sha256":string,"revision":string},
        "required":["id","sha256","revision"],
        "additionalProperties":false
    });
    let participant = json!({
        "type":"object",
        "properties":{
            "role":{"type":"string","enum":["chief","gatekeeper","scout","spec","builder","breaker","operator"]},
            "task_id":string
        },
        "required":["role","task_id"],
        "additionalProperties":false
    });
    let question = json!({
        "type":"object",
        "properties":{"question":string,"owner":string,"required_input":string},
        "required":["question","owner","required_input"],
        "additionalProperties":false
    });
    let defined_spec = json!({
        "type":"object",
        "properties":{"status":{"const":"defined"},"revision":string},
        "required":["status","revision"],
        "additionalProperties":false
    });
    let undefined_spec = json!({
        "type":"object",
        "properties":{"status":{"const":"not_yet_defined"},"reason":string},
        "required":["status","reason"],
        "additionalProperties":false
    });
    let criterion_proof = json!({
        "oneOf":[
            {
                "type":"object",
                "properties":{"status":{"const":"verified"},"criterion_id":string,"artifact":reference,"locator":string},
                "required":["status","criterion_id","artifact","locator"],
                "additionalProperties":false
            },
            {
                "type":"object",
                "properties":{"status":{"const":"unknown"},"criterion_id":string,"reason":string},
                "required":["status","criterion_id","reason"],
                "additionalProperties":false
            },
            {
                "type":"object",
                "properties":{"status":{"const":"not_applicable"},"criterion_id":string,"reason":string},
                "required":["status","criterion_id","reason"],
                "additionalProperties":false
            }
        ]
    });
    let boundary = json!({
        "type":"object",
        "properties":{
            "budget_units":{"type":"integer","minimum":0},
            "deadline":{"type":["string","null"]},
            "approval_rules":{"type":"array","items":string},
            "correction_limit":{"type":"integer","minimum":0,"maximum":255}
        },
        "required":["budget_units","deadline","approval_rules","correction_limit"],
        "additionalProperties":false
    });
    let evidence_source = json!({
        "type":"object",
        "properties":{"location":string,"checked_at":string,"revision":{"type":["string","null"]}},
        "required":["location","checked_at","revision"],
        "additionalProperties":false
    });
    let supported_decision = json!({
        "type":"object",
        "properties":{"claim":string,"evidence":{"type":"array","items":reference}},
        "required":["claim","evidence"],
        "additionalProperties":false
    });
    let verification = json!({
        "type":"object",
        "properties":{
            "verification_id":string,
            "program":string,
            "arguments":{"type":"array","items":string},
            "environment":string,
            "input_revision":string,
            "exit_code":{"type":["integer","null"]},
            "output":reference
        },
        "required":["verification_id","program","arguments","environment","input_revision","exit_code","output"],
        "additionalProperties":false
    });
    json!({
        "type":"object",
        "properties":{
            "schema_version":{"const":1},
            "handoff_id":string,
            "objective_id":string,
            "job_id":string,
            "attempt":{"type":"integer","minimum":0,"maximum":255},
            "run_id":string,
            "producer":participant,
            "recipient":participant,
            "created_at":string,
            "spec":{"oneOf":[defined_spec,undefined_spec]},
            "goal_scope":string,
            "boundary":boundary,
            "sources":{"type":"array","items":evidence_source},
            "decisions":{"type":"array","items":supported_decision},
            "artifacts":{"type":"array","items":reference},
            "criterion_proof":{"type":"array","items":criterion_proof},
            "verification":{"type":"array","items":verification},
            "open_questions":{"type":"array","items":question},
            "blockers":{"type":"array","items":question},
            "next_action":string,
            "stop_conditions":{"type":"array","items":string},
            "outcome":{"type":"string","enum":["submitted","blocked","failed","cancelled"]},
            "supersedes":{"type":["string","null"]}
        },
        "required":[
            "schema_version","handoff_id","objective_id","job_id","attempt","run_id",
            "producer","recipient","created_at","spec","goal_scope","boundary","sources",
            "decisions","artifacts","criterion_proof","verification","open_questions","blockers",
            "next_action","stop_conditions","outcome","supersedes"
        ],
        "additionalProperties":false
    })
}

fn workflow_tool_matches(name: &str, command: &Command) -> bool {
    let Command::Workflow { command } = command else {
        return false;
    };
    serde_json::to_value(command)
        .ok()
        .and_then(|value| value["type"].as_str().map(str::to_owned))
        .as_deref()
        == Some(name)
}

fn parse_tool_request(name: &str, mut arguments: Value) -> Result<Request, serde_json::Error> {
    if !arguments.is_object() {
        return serde_json::from_value(arguments);
    }
    if name == "compose_evidence" {
        let command_id = arguments
            .as_object_mut()
            .and_then(|arguments| arguments.remove("command_id"))
            .unwrap_or(Value::Null);
        arguments["type"] = json!("compose_evidence");
        return serde_json::from_value(json!({"command_id":command_id,"command":arguments}));
    }
    if workflow_tools().iter().any(|tool| tool["name"] == name) {
        let command_id = arguments
            .as_object_mut()
            .and_then(|arguments| arguments.remove("command_id"))
            .unwrap_or(Value::Null);
        arguments["type"] = json!(name);
        serde_json::from_value(
            json!({"command_id":command_id,"command":{"type":"workflow","command":arguments}}),
        )
    } else {
        serde_json::from_value(arguments)
    }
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
        "tools/list" => {
            let lookup_service = service.clone();
            let lookup_credential = credential.clone();
            match tokio::task::spawn_blocking(move || {
                lookup_service.workflow_role(&lookup_credential)
            })
            .await
            {
                Ok(Ok(role)) => tools(role),
                _ => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
            }
        }
        "tools/call" => {
            let params = &message["params"];
            let name = params["name"].as_str().unwrap_or("");
            let parsed = parse_tool_request(name, params["arguments"].clone());
            match parsed {
                Ok(request) => {
                    let valid = workflow_tool_matches(name, &request.command)
                        || matches!(
                            (name, &request.command),
                            ("compose_evidence", Command::ComposeEvidence { .. })
                                | ("delegate_task", Command::DelegateTask { .. })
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
                        if let Ok(Response::TaskCreated { token, .. }) = &mut reply.result {
                            token.clear();
                        }
                        let response_bytes = serde_json::to_vec(&reply)
                            .map(|bytes| bytes.len() as u64)
                            .unwrap_or(0);
                        if reply.result.is_ok() {
                            let audit_service = service.clone();
                            let audit_credential = credential.clone();
                            let audit_tool = name.to_owned();
                            match tokio::task::spawn_blocking(move || {
                                audit_service.record_mcp_call(
                                    &audit_credential,
                                    &audit_tool,
                                    response_bytes,
                                )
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
            let pass = tokio::task::spawn_blocking(move || -> Result<bool, String> {
                if work.update_preparing()? {
                    return Ok(true);
                }
                work.run_pending(&token)?;
                work.run_delivery_pending(&token)?;
                crate::chief::run_pending(&work, &token)?;
                work.update_preparing()
            })
            .await;
            let updating = match pass {
                Ok(Ok(updating)) => updating,
                Ok(Err(error)) => {
                    eprintln!("Effect worker failed: {error}");
                    false
                }
                Err(error) => {
                    eprintln!("Effect worker failed: {error}");
                    true
                }
            };
            if updating {
                if changes.recv().await.is_err() {
                    break;
                }
                continue;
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
        .layer(DefaultBodyLimit::max(5 * 1024 * 1024))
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
    use super::*;
    use deskbound_protocol::workflow::{
        ArtifactReference, CriterionProof, EvidenceSource, GoverningSpec, HandoffOutcome,
        HandoffPackage, Participant, SupportedDecision, WorkBoundary, WorkflowRole,
    };

    #[test]
    fn submit_handoff_advertises_protocol_shaped_nested_values() {
        let reference = ArtifactReference {
            id: "artifact-1".into(),
            sha256: "a".repeat(64),
            revision: "report-v1".into(),
        };
        let fixture = HandoffPackage {
            schema_version: 1,
            handoff_id: "handoff-1".into(),
            objective_id: "objective-1".into(),
            job_id: "job-1".into(),
            attempt: 1,
            run_id: "run-1".into(),
            producer: Participant {
                role: WorkflowRole::Scout,
                task_id: "scout-task".into(),
            },
            recipient: Participant {
                role: WorkflowRole::Chief,
                task_id: "chief-task".into(),
            },
            created_at: "2026-12-04T00:00:00Z".into(),
            spec: GoverningSpec::Defined {
                revision: "spec-1".into(),
            },
            goal_scope: "Read the session report".into(),
            boundary: WorkBoundary::default(),
            sources: vec![EvidenceSource {
                location: "session-expiry-report.md".into(),
                checked_at: "2026-12-04T00:00:00Z".into(),
                revision: Some("fixture-1".into()),
            }],
            decisions: vec![SupportedDecision {
                claim: "The session expires after thirty seconds".into(),
                evidence: vec![reference.clone()],
            }],
            artifacts: vec![reference.clone()],
            criterion_proof: vec![CriterionProof::Verified {
                criterion_id: "expiry".into(),
                artifact: reference.clone(),
                locator: "line 1".into(),
            }],
            verification: Vec::new(),
            open_questions: Vec::new(),
            blockers: Vec::new(),
            next_action: "Chief reviews the evidence".into(),
            stop_conditions: vec!["Do not publish".into()],
            outcome: HandoffOutcome::Submitted,
            supersedes: None,
        };
        let Ok(fixture_value) = serde_json::to_value(&fixture) else {
            panic!("protocol fixture serialization failed")
        };
        assert_eq!(fixture_value["producer"]["role"], "scout");
        assert_eq!(
            fixture_value["decisions"][0]["evidence"][0]["id"],
            "artifact-1"
        );
        assert!(
            fixture_value["verification"]
                .as_array()
                .is_some_and(Vec::is_empty)
        );

        let Some(advertised) = workflow_tools()
            .into_iter()
            .find(|tool| tool["name"] == "submit_handoff")
        else {
            panic!("submit_handoff is not advertised")
        };
        let schema = &advertised["inputSchema"]["properties"]["package"];
        let Some(required) = schema["required"].as_array() else {
            panic!("required fields not advertised")
        };
        for field in [
            "producer",
            "recipient",
            "decisions",
            "verification",
            "open_questions",
        ] {
            assert!(
                required.iter().any(|required| required == field),
                "missing required {field}"
            );
        }
        assert_eq!(
            schema["properties"]["producer"]["properties"]["role"]["type"],
            "string"
        );
        assert!(
            schema["properties"]["producer"]["required"]
                .as_array()
                .is_some_and(|required| required.iter().any(|field| field == "role"))
        );
        assert_eq!(
            schema["properties"]["decisions"]["items"]["properties"]["evidence"]["items"]["properties"]
                ["id"]["type"],
            "string"
        );
        assert_eq!(
            schema["properties"]["verification"]["items"]["properties"]["arguments"]["items"]["type"],
            "string"
        );
        assert_eq!(
            schema["properties"]["verification"]["items"]["properties"]["output"]["required"][0],
            "id"
        );
        assert_eq!(
            schema["properties"]["open_questions"]["items"]["required"][0],
            "question"
        );
    }

    #[test]
    fn tool_schemas_name_the_command_type_each_tool_accepts() -> Result<(), String> {
        let listed = tools(None);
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
