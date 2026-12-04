use crate::persistence::database::{Database, Row, Value};
use crate::secrets::{self, Keyring};
use deskbound_protocol::application::{
    Command, EndpointProtocol, ModelEndpoint, ModelEndpointStatus, ModelEntry, ModelSource,
    PairingVerification, Response, RuntimeKind,
};
use std::time::Duration;

const MAXIMUM_NAME_BYTES: usize = 100;
const MAXIMUM_MODEL_ID_BYTES: usize = 200;
const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(15);
const ANTHROPIC_VERSION: &str = "2023-06-01";

pub(crate) struct ResolvedEndpoint {
    pub(crate) endpoint: ModelEndpoint,
    pub(crate) api_key: Option<String>,
}

pub(crate) fn execute(
    database: &mut Database,
    keyring: &Keyring,
    command: &Command,
) -> Result<Response, String> {
    match command {
        Command::SaveModelEndpoint { endpoint } => save(database, endpoint)?,
        Command::RemoveModelEndpoint { endpoint_id } => remove(database, endpoint_id)?,
        Command::ListModelEndpoints => {}
        Command::DiscoverModels { endpoint_id } => discover(database, keyring, endpoint_id)?,
        Command::AddModel {
            endpoint_id,
            model_id,
            display_name,
        } => add_model(database, endpoint_id, model_id, display_name)?,
        Command::RemoveModel {
            endpoint_id,
            model_id,
        } => {
            database.execute(
                "DELETE FROM models WHERE endpoint_id=?1 AND model_id=?2",
                &[endpoint_id.into(), model_id.into()],
            )?;
        }
        _ => return Err("Unsupported model endpoint command".into()),
    }
    Ok(Response::ModelEndpoints {
        endpoints: list(database)?,
        verifications: verifications(database)?,
    })
}

pub(crate) fn supported_protocols(runtime: RuntimeKind) -> &'static [EndpointProtocol] {
    match runtime {
        RuntimeKind::Simulated => &[],
        RuntimeKind::Codex => &[EndpointProtocol::OpenaiResponses],
        RuntimeKind::ClaudeCode => &[EndpointProtocol::AnthropicMessages],
        RuntimeKind::QwenCode => &[EndpointProtocol::OpenaiChat],
        RuntimeKind::DirectApi => &[
            EndpointProtocol::OpenaiChat,
            EndpointProtocol::AnthropicMessages,
        ],
    }
}

pub(crate) fn api_key_secret_name(endpoint_id: &str) -> String {
    format!("model_endpoint.{endpoint_id}.api_key")
}

pub(crate) fn check_pairing(
    database: &mut Database,
    runtime: RuntimeKind,
    endpoint_id: Option<&str>,
) -> Result<Option<ModelEndpoint>, String> {
    let Some(endpoint_id) = endpoint_id else {
        return Ok(None);
    };
    if runtime == RuntimeKind::Simulated {
        return Err("A simulated profile does not use a model endpoint".into());
    }
    let endpoint = find(database, endpoint_id)?
        .ok_or_else(|| format!("Model endpoint {endpoint_id} does not exist"))?;
    if !supported_protocols(runtime).contains(&endpoint.protocol) {
        return Err(format!(
            "Model endpoint {endpoint_id} speaks {}, which this runtime cannot drive",
            protocol_name(endpoint.protocol)
        ));
    }
    Ok(Some(endpoint))
}

pub(crate) fn resolve(
    database: &mut Database,
    keyring: &Keyring,
    runtime: RuntimeKind,
    endpoint_id: Option<&str>,
) -> Result<Option<ResolvedEndpoint>, String> {
    let Some(endpoint) = check_pairing(database, runtime, endpoint_id)? else {
        return Ok(None);
    };
    if !endpoint.enabled {
        return Err(format!("Model endpoint {} is disabled", endpoint.id));
    }
    let api_key = secrets::reveal(database, keyring, &api_key_secret_name(&endpoint.id))?;
    Ok(Some(ResolvedEndpoint { endpoint, api_key }))
}

pub(crate) fn record_verification(
    database: &mut Database,
    verification: &PairingVerification,
) -> Result<(), String> {
    database.execute(
        "INSERT INTO pairing_verifications(agent_id,runtime,runtime_version,endpoint_id,model,configuration_revision,verified_at)
         VALUES(?1,?2,?3,?4,?5,?6,?7)
         ON CONFLICT(agent_id) DO UPDATE SET runtime=excluded.runtime, runtime_version=excluded.runtime_version,
         endpoint_id=excluded.endpoint_id, model=excluded.model,
         configuration_revision=excluded.configuration_revision, verified_at=excluded.verified_at",
        &[
            verification.agent_id.as_str().into(),
            encode(&verification.runtime)?.into(),
            verification.runtime_version.as_str().into(),
            verification.endpoint_id.clone().into(),
            verification.model.as_str().into(),
            verification.configuration_revision.as_str().into(),
            Value::try_from(verification.verified_at_unix_seconds)?,
        ],
    )?;
    Ok(())
}

fn save(database: &mut Database, endpoint: &ModelEndpoint) -> Result<(), String> {
    secrets::validate_name(&endpoint.id)?;
    if endpoint.name.trim().is_empty() || endpoint.name.len() > MAXIMUM_NAME_BYTES {
        return Err(format!(
            "Endpoint name must be 1 to {MAXIMUM_NAME_BYTES} bytes"
        ));
    }
    validate_base_url(&endpoint.base_url)?;
    database.execute(
        "INSERT INTO model_endpoints(id,name,protocol,base_url,enabled) VALUES(?1,?2,?3,?4,?5)
         ON CONFLICT(id) DO UPDATE SET name=excluded.name, protocol=excluded.protocol,
         base_url=excluded.base_url, enabled=excluded.enabled",
        &[
            endpoint.id.as_str().into(),
            endpoint.name.trim().into(),
            protocol_name(endpoint.protocol).into(),
            endpoint.base_url.trim_end_matches('/').into(),
            i64::from(endpoint.enabled).into(),
        ],
    )?;
    Ok(())
}

fn remove(database: &mut Database, endpoint_id: &str) -> Result<(), String> {
    let secret = api_key_secret_name(endpoint_id);
    database.transaction(|database| {
        database.execute(
            "DELETE FROM models WHERE endpoint_id=?1",
            &[endpoint_id.into()],
        )?;
        database.execute(
            "DELETE FROM model_endpoints WHERE id=?1",
            &[endpoint_id.into()],
        )?;
        database.execute("DELETE FROM secrets WHERE name=?1", &[secret.into()])?;
        Ok::<_, String>(())
    })
}

fn add_model(
    database: &mut Database,
    endpoint_id: &str,
    model_id: &str,
    display_name: &str,
) -> Result<(), String> {
    find(database, endpoint_id)?
        .ok_or_else(|| format!("Model endpoint {endpoint_id} does not exist"))?;
    validate_model_id(model_id)?;
    let display_name = match display_name.trim() {
        "" => model_id,
        name => name,
    };
    database.execute(
        "INSERT INTO models(endpoint_id,model_id,display_name,source,last_seen) VALUES(?1,?2,?3,'manual',?4)
         ON CONFLICT(endpoint_id,model_id) DO UPDATE SET display_name=excluded.display_name, source='manual'",
        &[
            endpoint_id.into(),
            model_id.into(),
            display_name.into(),
            Value::try_from(unix_seconds())?,
        ],
    )?;
    Ok(())
}

fn discover(database: &mut Database, keyring: &Keyring, endpoint_id: &str) -> Result<(), String> {
    let endpoint = find(database, endpoint_id)?
        .ok_or_else(|| format!("Model endpoint {endpoint_id} does not exist"))?;
    let api_key = secrets::reveal(database, keyring, &api_key_secret_name(endpoint_id))?;
    let discovered = fetch_models(&endpoint, api_key.as_deref())?;
    let now = unix_seconds();
    database.transaction(|database| {
        database.execute(
            "DELETE FROM models WHERE endpoint_id=?1 AND source='discovered'",
            &[endpoint_id.into()],
        )?;
        for (model_id, display_name) in &discovered {
            database.execute(
                "INSERT INTO models(endpoint_id,model_id,display_name,source,last_seen) VALUES(?1,?2,?3,'discovered',?4)
                 ON CONFLICT(endpoint_id,model_id) DO UPDATE SET last_seen=excluded.last_seen",
                &[
                    endpoint_id.into(),
                    model_id.as_str().into(),
                    display_name.as_str().into(),
                    Value::try_from(now)?,
                ],
            )?;
        }
        Ok::<_, String>(())
    })
}

fn fetch_models(
    endpoint: &ModelEndpoint,
    api_key: Option<&str>,
) -> Result<Vec<(String, String)>, String> {
    let host = host_of(&endpoint.base_url);
    let failure = |detail: String| format!("Model discovery at {host} failed: {detail}");
    let client = reqwest::blocking::Client::builder()
        .timeout(DISCOVERY_TIMEOUT)
        .build()
        .map_err(|error| failure(error.to_string()))?;
    let mut request = client.get(format!("{}/models", endpoint.base_url));
    request = match (endpoint.protocol, api_key) {
        (EndpointProtocol::AnthropicMessages, key) => {
            let request = request
                .header("anthropic-version", ANTHROPIC_VERSION)
                .query(&[("limit", "1000")]);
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
        .map_err(|error| failure(error.without_url().to_string()))?;
    let status = response.status();
    if !status.is_success() {
        return Err(failure(format!("HTTP {status}")));
    }
    let body: serde_json::Value = response
        .json()
        .map_err(|_| failure("the response is not a model list".into()))?;
    let models = body["data"]
        .as_array()
        .ok_or_else(|| failure("the response has no data list".into()))?;
    models
        .iter()
        .map(|model| {
            let model_id = model["id"]
                .as_str()
                .ok_or_else(|| failure("a model has no id".into()))?;
            validate_model_id(model_id).map_err(failure)?;
            let display_name = model["display_name"].as_str().unwrap_or(model_id);
            Ok((model_id.to_owned(), display_name.to_owned()))
        })
        .collect()
}

fn list(database: &mut Database) -> Result<Vec<ModelEndpointStatus>, String> {
    let keys = secrets::list(database)?;
    let mut statuses = Vec::new();
    for row in database.query(
        "SELECT id,name,protocol,base_url,enabled FROM model_endpoints ORDER BY id",
        &[],
    )? {
        let endpoint = endpoint_from_row(&row)?;
        let models = database
            .query(
                "SELECT endpoint_id,model_id,display_name,source,last_seen FROM models WHERE endpoint_id=?1 ORDER BY model_id",
                &[endpoint.id.as_str().into()],
            )?
            .iter()
            .map(model_from_row)
            .collect::<Result<Vec<_>, _>>()?;
        let secret_name = api_key_secret_name(&endpoint.id);
        let api_key = keys.iter().find(|key| key.name == secret_name).cloned();
        statuses.push(ModelEndpointStatus {
            endpoint,
            api_key,
            models,
        });
    }
    Ok(statuses)
}

fn verifications(database: &mut Database) -> Result<Vec<PairingVerification>, String> {
    database
        .query(
            "SELECT agent_id,runtime,runtime_version,endpoint_id,model,configuration_revision,verified_at FROM pairing_verifications ORDER BY agent_id",
            &[],
        )?
        .iter()
        .map(|row| {
            Ok(PairingVerification {
                agent_id: row.text(0)?,
                runtime: decode(&row.text(1)?)?,
                runtime_version: row.text(2)?,
                endpoint_id: row.optional_text(3)?,
                model: row.text(4)?,
                configuration_revision: row.text(5)?,
                verified_at_unix_seconds: row.unsigned(6)?,
            })
        })
        .collect()
}

fn find(database: &mut Database, endpoint_id: &str) -> Result<Option<ModelEndpoint>, String> {
    database
        .query_optional(
            "SELECT id,name,protocol,base_url,enabled FROM model_endpoints WHERE id=?1",
            &[endpoint_id.into()],
        )?
        .as_ref()
        .map(endpoint_from_row)
        .transpose()
}

fn endpoint_from_row(row: &Row) -> Result<ModelEndpoint, String> {
    Ok(ModelEndpoint {
        id: row.text(0)?,
        name: row.text(1)?,
        protocol: decode(&row.text(2)?)?,
        base_url: row.text(3)?,
        enabled: row.integer(4)? != 0,
    })
}

fn model_from_row(row: &Row) -> Result<ModelEntry, String> {
    Ok(ModelEntry {
        endpoint_id: row.text(0)?,
        model_id: row.text(1)?,
        display_name: row.text(2)?,
        source: match row.text(3)?.as_str() {
            "manual" => ModelSource::Manual,
            _ => ModelSource::Discovered,
        },
        last_seen_unix_seconds: row.unsigned(4)?,
    })
}

fn validate_base_url(base_url: &str) -> Result<(), String> {
    let url = reqwest::Url::parse(base_url).map_err(|_| "Endpoint base URL is not a URL")?;
    let local = matches!(
        url.host_str(),
        Some("localhost" | "127.0.0.1" | "[::1]" | "::1")
    );
    let secure = url.scheme() == "https" || (url.scheme() == "http" && local);
    if !secure {
        return Err("Endpoint base URL must use https (http is allowed only on localhost)".into());
    }
    if !url.username().is_empty() || url.password().is_some() || url.query().is_some() {
        return Err("Endpoint base URL must not contain credentials or a query; store the API key as a secret".into());
    }
    Ok(())
}

fn validate_model_id(model_id: &str) -> Result<(), String> {
    if model_id.is_empty()
        || model_id.len() > MAXIMUM_MODEL_ID_BYTES
        || model_id.chars().any(char::is_control)
    {
        return Err(format!(
            "Model id must be 1 to {MAXIMUM_MODEL_ID_BYTES} bytes without control characters"
        ));
    }
    Ok(())
}

fn host_of(base_url: &str) -> String {
    reqwest::Url::parse(base_url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_else(|| "the endpoint".into())
}

fn protocol_name(protocol: EndpointProtocol) -> &'static str {
    match protocol {
        EndpointProtocol::OpenaiResponses => "openai_responses",
        EndpointProtocol::OpenaiChat => "openai_chat",
        EndpointProtocol::AnthropicMessages => "anthropic_messages",
    }
}

fn encode<T: serde::Serialize>(value: &T) -> Result<String, String> {
    match serde_json::to_value(value).map_err(|error| error.to_string())? {
        serde_json::Value::String(text) => Ok(text),
        other => Err(format!("Unexpected encoded value {other}")),
    }
}

fn decode<T: serde::de::DeserializeOwned>(text: &str) -> Result<T, String> {
    serde_json::from_value(serde_json::Value::String(text.to_owned()))
        .map_err(|error| error.to_string())
}

fn unix_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::{api_key_secret_name, check_pairing, execute};
    use crate::persistence::database::{Backend, Database, postgres_testing};
    use crate::secrets::{self, Keyring};
    use axum::{Json, Router, http::HeaderMap, routing::get};
    use base64::{Engine, engine::general_purpose::STANDARD};
    use deskbound_protocol::application::{
        Command, EndpointProtocol, ModelEndpoint, ModelEndpointStatus, ModelSource, Response,
        RuntimeKind,
    };
    use serde_json::json;

    type TestResult = Result<(), Box<dyn std::error::Error + Send + Sync>>;
    const API_KEY: &str = "sk-discovery-probe-31d7";

    fn keyring() -> Result<Keyring, String> {
        Keyring::from_encoded(&STANDARD.encode([4u8; 32]), None)
    }

    fn for_each_backend(check: impl Fn(&mut Database) -> TestResult) -> TestResult {
        let mut sqlite = Database::open(&Backend::Sqlite {
            path: ":memory:".into(),
        })?;
        crate::persistence::initialize(&mut sqlite)?;
        check(&mut sqlite)?;
        if let Some(admin_url) = postgres_testing::test_database_url() {
            let temporary = postgres_testing::TemporaryDatabase::create(&admin_url)?;
            let mut postgres = Database::open(&temporary.backend())?;
            crate::persistence::initialize(&mut postgres)?;
            check(&mut postgres)?;
        }
        Ok(())
    }

    fn endpoint(id: &str, protocol: EndpointProtocol, base_url: &str) -> ModelEndpoint {
        ModelEndpoint {
            id: id.into(),
            name: format!("{id} endpoint"),
            protocol,
            base_url: base_url.into(),
            enabled: true,
        }
    }

    fn run(database: &mut Database, command: Command) -> Result<Vec<ModelEndpointStatus>, String> {
        match execute(database, &keyring()?, &command)? {
            Response::ModelEndpoints { endpoints, .. } => Ok(endpoints),
            other => Err(format!("unexpected response {other:?}")),
        }
    }

    fn stub_server() -> Result<String, String> {
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let Ok(runtime) = tokio::runtime::Runtime::new() else {
                return;
            };
            runtime.block_on(async move {
                let openai = get(|headers: HeaderMap| async move {
                    let authorized = headers
                        .get("authorization")
                        .is_some_and(|value| value == &format!("Bearer {API_KEY}")[..]);
                    if authorized {
                        Ok(Json(json!({"data":[{"id":"qwen-plus"},{"id":"deepseek-chat"}]})))
                    } else {
                        Err(axum::http::StatusCode::UNAUTHORIZED)
                    }
                });
                let anthropic = get(|headers: HeaderMap| async move {
                    let authorized = headers.get("x-api-key").is_some_and(|value| value == API_KEY)
                        && headers
                            .get("anthropic-version")
                            .is_some_and(|value| value == "2023-06-01");
                    if authorized {
                        Ok(Json(json!({"data":[{"id":"claude-sonnet-5-5","display_name":"Claude Sonnet 5.5"}]})))
                    } else {
                        Err(axum::http::StatusCode::UNAUTHORIZED)
                    }
                });
                let broken = get(|| async { "not json" });
                let router = Router::new()
                    .route("/openai/v1/models", openai)
                    .route("/anthropic/v1/models", anthropic)
                    .route("/broken/v1/models", broken);
                let Ok(listener) = tokio::net::TcpListener::bind("127.0.0.1:0").await else {
                    return;
                };
                let Ok(address) = listener.local_addr() else {
                    return;
                };
                let _ = sender.send(format!("http://{address}"));
                let _ = axum::serve(listener, router).await;
            });
        });
        receiver
            .recv_timeout(std::time::Duration::from_secs(5))
            .map_err(|_| "Stub server did not start".into())
    }

    #[test]
    fn endpoint_round_trips_and_validates() -> TestResult {
        for_each_backend(|database| {
            let saved = run(
                database,
                Command::SaveModelEndpoint {
                    endpoint: endpoint(
                        "dashscope",
                        EndpointProtocol::OpenaiChat,
                        "https://dashscope-intl.aliyuncs.com/compatible-mode/v1/",
                    ),
                },
            )?;
            assert_eq!(saved.len(), 1);
            assert_eq!(
                saved[0].endpoint.base_url,
                "https://dashscope-intl.aliyuncs.com/compatible-mode/v1"
            );
            assert_eq!(saved[0].api_key, None);
            for (id, base_url) in [
                ("Bad Id", "https://example.com/v1"),
                ("plain-http", "http://example.com/v1"),
                ("credentials", "https://user:pass@example.com/v1"),
                ("query", "https://example.com/v1?key=1"),
            ] {
                let outcome = run(
                    database,
                    Command::SaveModelEndpoint {
                        endpoint: endpoint(id, EndpointProtocol::OpenaiChat, base_url),
                    },
                );
                assert!(outcome.is_err(), "{id} {base_url}");
            }
            run(
                database,
                Command::RemoveModelEndpoint {
                    endpoint_id: "dashscope".into(),
                },
            )?;
            assert!(run(database, Command::ListModelEndpoints)?.is_empty());
            Ok(())
        })
    }

    #[test]
    fn discovery_reads_models_from_a_live_http_endpoint() -> TestResult {
        let base = stub_server()?;
        for_each_backend(|database| {
            let keys = keyring()?;
            for (id, protocol, path) in [
                ("compatible", EndpointProtocol::OpenaiChat, "openai"),
                (
                    "anthropic",
                    EndpointProtocol::AnthropicMessages,
                    "anthropic",
                ),
            ] {
                run(
                    database,
                    Command::SaveModelEndpoint {
                        endpoint: endpoint(id, protocol, &format!("{base}/{path}/v1")),
                    },
                )?;
                secrets::set(database, &keys, &api_key_secret_name(id), API_KEY, 1)?;
                run(
                    database,
                    Command::DiscoverModels {
                        endpoint_id: id.into(),
                    },
                )?;
            }
            let listed = run(database, Command::ListModelEndpoints)?;
            let anthropic = &listed[0];
            assert_eq!(anthropic.models[0].model_id, "claude-sonnet-5-5");
            assert_eq!(anthropic.models[0].display_name, "Claude Sonnet 5.5");
            assert_eq!(anthropic.models[0].source, ModelSource::Discovered);
            assert_eq!(
                anthropic
                    .api_key
                    .as_ref()
                    .and_then(|key| key.hint.clone())
                    .as_deref(),
                Some("31d7")
            );
            let compatible: Vec<_> = listed[1]
                .models
                .iter()
                .map(|model| model.model_id.as_str())
                .collect();
            assert_eq!(compatible, ["deepseek-chat", "qwen-plus"]);
            let encoded = serde_json::to_string(&listed)?;
            assert!(!encoded.contains(API_KEY));
            Ok(())
        })
    }

    #[test]
    fn discovery_failure_keeps_existing_models_and_hides_the_key() -> TestResult {
        let base = stub_server()?;
        for_each_backend(|database| {
            let keys = keyring()?;
            run(
                database,
                Command::SaveModelEndpoint {
                    endpoint: endpoint(
                        "gateway",
                        EndpointProtocol::OpenaiChat,
                        &format!("{base}/openai/v1"),
                    ),
                },
            )?;
            secrets::set(database, &keys, &api_key_secret_name("gateway"), API_KEY, 1)?;
            run(
                database,
                Command::DiscoverModels {
                    endpoint_id: "gateway".into(),
                },
            )?;
            for broken_url in [
                format!("{base}/broken/v1"),
                "http://127.0.0.1:1/v1".to_owned(),
            ] {
                run(
                    database,
                    Command::SaveModelEndpoint {
                        endpoint: endpoint("gateway", EndpointProtocol::OpenaiChat, &broken_url),
                    },
                )?;
                let Err(message) = run(
                    database,
                    Command::DiscoverModels {
                        endpoint_id: "gateway".into(),
                    },
                ) else {
                    return Err("discovery against a broken endpoint succeeded".into());
                };
                assert!(message.contains("127.0.0.1"), "{message}");
                assert!(!message.contains(API_KEY), "{message}");
            }
            let listed = run(database, Command::ListModelEndpoints)?;
            assert_eq!(listed[0].models.len(), 2);
            Ok(())
        })
    }

    #[test]
    fn manual_models_survive_rediscovery() -> TestResult {
        let base = stub_server()?;
        for_each_backend(|database| {
            let keys = keyring()?;
            run(
                database,
                Command::SaveModelEndpoint {
                    endpoint: endpoint(
                        "gateway",
                        EndpointProtocol::OpenaiChat,
                        &format!("{base}/openai/v1"),
                    ),
                },
            )?;
            secrets::set(database, &keys, &api_key_secret_name("gateway"), API_KEY, 1)?;
            run(
                database,
                Command::AddModel {
                    endpoint_id: "gateway".into(),
                    model_id: "qwen3-coder-plus".into(),
                    display_name: String::new(),
                },
            )?;
            run(
                database,
                Command::DiscoverModels {
                    endpoint_id: "gateway".into(),
                },
            )?;
            run(
                database,
                Command::DiscoverModels {
                    endpoint_id: "gateway".into(),
                },
            )?;
            let listed = run(database, Command::ListModelEndpoints)?;
            let manual: Vec<_> = listed[0]
                .models
                .iter()
                .filter(|model| model.source == ModelSource::Manual)
                .map(|model| model.model_id.as_str())
                .collect();
            assert_eq!(manual, ["qwen3-coder-plus"]);
            assert_eq!(listed[0].models.len(), 3);
            Ok(())
        })
    }

    #[test]
    fn pairing_requires_an_existing_compatible_endpoint() -> TestResult {
        for_each_backend(|database| {
            run(
                database,
                Command::SaveModelEndpoint {
                    endpoint: endpoint(
                        "openai",
                        EndpointProtocol::OpenaiResponses,
                        "https://api.openai.com/v1",
                    ),
                },
            )?;
            assert!(check_pairing(database, RuntimeKind::Codex, Some("openai"))?.is_some());
            assert!(check_pairing(database, RuntimeKind::ClaudeCode, Some("openai")).is_err());
            assert!(check_pairing(database, RuntimeKind::QwenCode, Some("openai")).is_err());
            assert!(check_pairing(database, RuntimeKind::Codex, Some("missing")).is_err());
            assert!(check_pairing(database, RuntimeKind::Simulated, Some("openai")).is_err());
            assert!(check_pairing(database, RuntimeKind::Codex, None)?.is_none());
            Ok(())
        })
    }
}
