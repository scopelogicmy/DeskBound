use super::database::{DatabaseFailure, Row, Value};
use postgres::{
    Client, Config, NoTls, Statement,
    config::{Host, SslMode},
    types::{ToSql, Type},
};
use std::{sync::mpsc, thread};
use tokio_postgres_rustls::MakeRustlsConnect;

pub(super) const BEGIN_SERIALIZED_WRITE: &str = "BEGIN; SELECT pg_advisory_xact_lock(4379001);";

pub(super) fn connect(url: &str) -> Result<Client, DatabaseFailure> {
    let mut config: Config = url
        .parse()
        .map_err(|_| DatabaseFailure::new("DATABASE_URL is not a valid PostgreSQL URL"))?;
    let location = describe(&config);
    let explicit_mode = url.contains("sslmode=");
    let connected =
        if config.get_ssl_mode() == SslMode::Disable || (is_local(&config) && !explicit_mode) {
            config.connect(NoTls)
        } else {
            if !explicit_mode {
                config.ssl_mode(SslMode::Require);
            }
            config.connect(tls_connector())
        };
    connected.map_err(|error| {
        DatabaseFailure::new(format!(
            "PostgreSQL connection to {location} failed: {}",
            describe_error(&error)
        ))
    })
}

pub(super) fn describe_error(error: &postgres::Error) -> String {
    match error.as_db_error() {
        Some(server) => format!("{error}: {}: {}", server.code().code(), server.message()),
        None => error.to_string(),
    }
}

fn describe(config: &Config) -> String {
    let host = config.get_hosts().first().map_or_else(
        || "localhost".to_owned(),
        |host| match host {
            Host::Tcp(name) => name.clone(),
            #[cfg(unix)]
            Host::Unix(path) => path.display().to_string(),
        },
    );
    let port = config.get_ports().first().copied().unwrap_or(5432);
    let database = config.get_dbname().unwrap_or("postgres");
    format!("{host}:{port}/{database}")
}

fn is_local(config: &Config) -> bool {
    config.get_hosts().iter().all(|host| match host {
        Host::Tcp(name) => matches!(name.as_str(), "localhost" | "127.0.0.1" | "::1"),
        #[cfg(unix)]
        Host::Unix(_) => true,
    })
}

// shortcut: trusts only public web PKI roots, so a provider CA such as ApsaraDB RDS's fails verification; add sslrootcert support before connecting to one.
fn tls_connector() -> MakeRustlsConnect {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    MakeRustlsConnect::new(config)
}

const INSTANCE_LOCK_KEY: i64 = 4379000;

pub(crate) enum InstanceLockOutcome {
    Acquired(InstanceLock),
    HeldElsewhere,
}

pub(crate) struct InstanceLock {
    _release: mpsc::Sender<()>,
}

pub(crate) fn acquire_instance_lock(url: &str) -> Result<InstanceLockOutcome, DatabaseFailure> {
    let url = url.to_owned();
    let (outcome_sender, outcome_receiver) = mpsc::sync_channel(1);
    let (release_sender, release_receiver) = mpsc::channel::<()>();
    thread::Builder::new()
        .name("deskbound-database-lock".into())
        .spawn(move || {
            let acquired = connect(&url).and_then(|mut client| {
                let acquired: bool = client
                    .query_one("SELECT pg_try_advisory_lock($1)", &[&INSTANCE_LOCK_KEY])?
                    .try_get(0)?;
                Ok((client, acquired))
            });
            match acquired {
                Ok((client, true)) => {
                    let _ = outcome_sender.send(Ok(true));
                    let _ = release_receiver.recv();
                    drop(client);
                }
                Ok((_, false)) => {
                    let _ = outcome_sender.send(Ok(false));
                }
                Err(failure) => {
                    let _ = outcome_sender.send(Err(failure));
                }
            }
        })
        .map_err(|error| DatabaseFailure::new(error.to_string()))?;
    match outcome_receiver.recv() {
        Ok(Ok(true)) => Ok(InstanceLockOutcome::Acquired(InstanceLock {
            _release: release_sender,
        })),
        Ok(Ok(false)) => Ok(InstanceLockOutcome::HeldElsewhere),
        Ok(Err(failure)) => Err(failure),
        Err(_) => Err(DatabaseFailure::new(
            "Database lock thread stopped unexpectedly",
        )),
    }
}

pub(super) fn execute(
    client: &mut Client,
    sql: &str,
    values: &[Value],
) -> Result<u64, DatabaseFailure> {
    let statement = client.prepare(&numbered_placeholders(sql))?;
    let bound = bind(&statement, values)?;
    Ok(client.execute(&statement, &references(&bound))?)
}

pub(super) fn query(
    client: &mut Client,
    sql: &str,
    values: &[Value],
) -> Result<Vec<Row>, DatabaseFailure> {
    let statement = client.prepare(&numbered_placeholders(sql))?;
    let bound = bind(&statement, values)?;
    client
        .query(&statement, &references(&bound))?
        .iter()
        .map(read_row)
        .collect()
}

fn numbered_placeholders(sql: &str) -> String {
    let mut rewritten = String::with_capacity(sql.len());
    let mut quoted = false;
    let mut characters = sql.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\'' => quoted = !quoted,
            '?' if !quoted && characters.peek().is_some_and(char::is_ascii_digit) => {
                rewritten.push('$');
                continue;
            }
            _ => {}
        }
        rewritten.push(character);
    }
    rewritten
}

type Bound = Box<dyn ToSql + Sync>;

fn bind(statement: &Statement, values: &[Value]) -> Result<Vec<Bound>, DatabaseFailure> {
    let types = statement.params();
    if types.len() != values.len() {
        return Err(DatabaseFailure::new(format!(
            "Statement expects {} values but received {}",
            types.len(),
            values.len()
        )));
    }
    types
        .iter()
        .zip(values)
        .enumerate()
        .map(|(index, (kind, value))| bind_value(index + 1, kind, value))
        .collect()
}

fn bind_value(position: usize, kind: &Type, value: &Value) -> Result<Bound, DatabaseFailure> {
    let out_of_range =
        || DatabaseFailure::new(format!("Value {position} is out of range for {kind}"));
    let bound: Bound = match (kind, value) {
        (&Type::INT8, Value::Integer(number)) => Box::new(*number),
        (&Type::INT8, Value::Null) => Box::new(None::<i64>),
        (&Type::INT4, Value::Integer(number)) => {
            Box::new(i32::try_from(*number).map_err(|_| out_of_range())?)
        }
        (&Type::INT4, Value::Null) => Box::new(None::<i32>),
        (&Type::INT2, Value::Integer(number)) => {
            Box::new(i16::try_from(*number).map_err(|_| out_of_range())?)
        }
        (&Type::INT2, Value::Null) => Box::new(None::<i16>),
        (&Type::BOOL, Value::Integer(number)) => Box::new(*number != 0),
        (&Type::BOOL, Value::Null) => Box::new(None::<bool>),
        (
            &Type::TEXT | &Type::VARCHAR | &Type::BPCHAR | &Type::NAME | &Type::UNKNOWN,
            Value::Text(text),
        ) => Box::new(text.clone()),
        (
            &Type::TEXT | &Type::VARCHAR | &Type::BPCHAR | &Type::NAME | &Type::UNKNOWN,
            Value::Null,
        ) => Box::new(None::<String>),
        (&Type::BYTEA, Value::Bytes(bytes)) => Box::new(bytes.clone()),
        (&Type::BYTEA, Value::Text(text)) => Box::new(text.as_bytes().to_vec()),
        (&Type::BYTEA, Value::Null) => Box::new(None::<Vec<u8>>),
        _ => {
            return Err(DatabaseFailure::new(format!(
                "Value {position} cannot be bound as {kind}"
            )));
        }
    };
    Ok(bound)
}

fn references(bound: &[Bound]) -> Vec<&(dyn ToSql + Sync)> {
    bound.iter().map(|value| value.as_ref()).collect()
}

fn read_row(row: &postgres::Row) -> Result<Row, DatabaseFailure> {
    row.columns()
        .iter()
        .enumerate()
        .map(|(index, column)| {
            let value = match *column.type_() {
                Type::INT8 => row.try_get::<_, Option<i64>>(index)?.map(Value::Integer),
                Type::INT4 => row
                    .try_get::<_, Option<i32>>(index)?
                    .map(|number| Value::Integer(number.into())),
                Type::INT2 => row
                    .try_get::<_, Option<i16>>(index)?
                    .map(|number| Value::Integer(number.into())),
                Type::BOOL => row
                    .try_get::<_, Option<bool>>(index)?
                    .map(|flag| Value::Integer(flag.into())),
                Type::TEXT | Type::VARCHAR | Type::BPCHAR | Type::NAME => {
                    row.try_get::<_, Option<String>>(index)?.map(Value::Text)
                }
                Type::BYTEA => row.try_get::<_, Option<Vec<u8>>>(index)?.map(Value::Bytes),
                ref other => {
                    return Err(DatabaseFailure::new(format!(
                        "Column {} has unsupported type {other}",
                        column.name()
                    )));
                }
            };
            Ok(value.unwrap_or(Value::Null))
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Row)
}

#[cfg(test)]
mod tests {
    use super::numbered_placeholders;

    #[test]
    fn placeholders_outside_literals_become_numbered() {
        assert_eq!(
            numbered_placeholders("SELECT ?1, '?2', 'it''s ?3', ?12 WHERE a=?2"),
            "SELECT $1, '?2', 'it''s ?3', $12 WHERE a=$2"
        );
        assert_eq!(
            numbered_placeholders("SELECT 'a?b' ? 1"),
            "SELECT 'a?b' ? 1"
        );
    }
}
