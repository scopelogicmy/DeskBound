mod keyring;

use crate::persistence::database::{Database, Value};
use deskbound_protocol::application::{Command, Response, SecretStatus};
pub(crate) use keyring::Keyring;
use keyring::Sealed;

const MAXIMUM_NAME_BYTES: usize = 128;
const MAXIMUM_VALUE_BYTES: usize = 65_536;
const HINT_MINIMUM_CHARACTERS: usize = 12;
const HINT_CHARACTERS: usize = 4;

pub(crate) fn execute(
    database: &mut Database,
    keyring: &Keyring,
    command: &Command,
) -> Result<Response, String> {
    match command {
        Command::SetSecret { name, value } => Ok(Response::Secret {
            secret: set(database, keyring, name, value.expose(), unix_seconds())?,
        }),
        Command::ClearSecret { name } => {
            clear(database, name)?;
            Ok(Response::Accepted)
        }
        Command::ListSecrets => Ok(Response::Secrets {
            secrets: list(database)?,
        }),
        Command::RotateSecrets => Ok(Response::SecretsRotated {
            rewritten: rotate(database, keyring)?,
        }),
        _ => Err("Unsupported secret command".into()),
    }
}

fn unix_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default()
}

pub(crate) fn set(
    database: &mut Database,
    keyring: &Keyring,
    name: &str,
    value: &str,
    now: u64,
) -> Result<SecretStatus, String> {
    validate_name(name)?;
    if value.is_empty() || value.len() > MAXIMUM_VALUE_BYTES {
        return Err(format!(
            "Secret value must be between 1 and {MAXIMUM_VALUE_BYTES} bytes"
        ));
    }
    let sealed = keyring.seal(name, value.as_bytes())?;
    let hint = hint(value);
    database.execute(
        "INSERT INTO secrets(name,key_id,nonce,ciphertext,hint,updated_at) VALUES(?1,?2,?3,?4,?5,?6)
         ON CONFLICT(name) DO UPDATE SET key_id=excluded.key_id, nonce=excluded.nonce,
         ciphertext=excluded.ciphertext, hint=excluded.hint, updated_at=excluded.updated_at",
        &[
            name.into(),
            sealed.key_id.into(),
            sealed.nonce.into(),
            sealed.ciphertext.into(),
            hint.clone().into(),
            Value::try_from(now)?,
        ],
    )?;
    Ok(SecretStatus {
        name: name.to_owned(),
        configured: true,
        hint,
        updated_at_unix_seconds: now,
    })
}

pub(crate) fn clear(database: &mut Database, name: &str) -> Result<(), String> {
    validate_name(name)?;
    database.execute("DELETE FROM secrets WHERE name=?1", &[name.into()])?;
    Ok(())
}

pub(crate) fn list(database: &mut Database) -> Result<Vec<SecretStatus>, String> {
    database
        .query(
            "SELECT name,hint,updated_at FROM secrets ORDER BY name",
            &[],
        )?
        .into_iter()
        .map(|row| {
            Ok(SecretStatus {
                name: row.text(0)?,
                configured: true,
                hint: row.optional_text(1)?,
                updated_at_unix_seconds: row.unsigned(2)?,
            })
        })
        .collect()
}

#[cfg(test)]
pub(crate) fn reveal(
    database: &mut Database,
    keyring: &Keyring,
    name: &str,
) -> Result<Option<String>, String> {
    let Some(row) = database.query_optional(
        "SELECT key_id,nonce,ciphertext FROM secrets WHERE name=?1",
        &[name.into()],
    )?
    else {
        return Ok(None);
    };
    let sealed = Sealed {
        key_id: row.text(0)?,
        nonce: row.bytes(1)?,
        ciphertext: row.bytes(2)?,
    };
    let plaintext = keyring.open(name, &sealed)?;
    String::from_utf8(plaintext)
        .map(Some)
        .map_err(|_| format!("Secret {name} is not valid UTF-8"))
}

pub(crate) fn rotate(database: &mut Database, keyring: &Keyring) -> Result<u64, String> {
    database.transaction(|database| {
        let rows = database.query(
            "SELECT name,key_id,nonce,ciphertext FROM secrets WHERE key_id<>?1 ORDER BY name",
            &[keyring.current_id().into()],
        )?;
        let mut rewritten = 0u64;
        for row in rows {
            let name = row.text(0)?;
            let sealed = Sealed {
                key_id: row.text(1)?,
                nonce: row.bytes(2)?,
                ciphertext: row.bytes(3)?,
            };
            let resealed = keyring.seal(&name, &keyring.open(&name, &sealed)?)?;
            database.execute(
                "UPDATE secrets SET key_id=?2, nonce=?3, ciphertext=?4 WHERE name=?1",
                &[
                    name.into(),
                    resealed.key_id.into(),
                    resealed.nonce.into(),
                    resealed.ciphertext.into(),
                ],
            )?;
            rewritten += 1;
        }
        Ok::<_, String>(rewritten)
    })
}

pub(crate) fn verify_keys(database: &mut Database, keyring: &Keyring) -> Result<(), String> {
    for row in database.query("SELECT DISTINCT key_id FROM secrets", &[])? {
        if !keyring.knows(&row.text(0)?) {
            return Err(
                "Stored secrets were encrypted with a key that is not configured; set DESKBOUND_ENCRYPTION_KEY or DESKBOUND_PREVIOUS_ENCRYPTION_KEY to that key".into(),
            );
        }
    }
    Ok(())
}

fn validate_name(name: &str) -> Result<(), String> {
    let mut characters = name.chars();
    let valid = name.len() <= MAXIMUM_NAME_BYTES
        && characters
            .next()
            .is_some_and(|first| first.is_ascii_lowercase() || first.is_ascii_digit())
        && characters.all(|character| {
            character.is_ascii_lowercase()
                || character.is_ascii_digit()
                || matches!(character, '.' | '_' | '-')
        });
    if valid {
        Ok(())
    } else {
        Err("Secret name must be 1 to 128 lowercase letters, digits, '.', '_' or '-', starting with a letter or digit".into())
    }
}

fn hint(value: &str) -> Option<String> {
    let count = value.chars().count();
    (count >= HINT_MINIMUM_CHARACTERS)
        .then(|| value.chars().skip(count - HINT_CHARACTERS).collect())
}

#[cfg(test)]
mod tests {
    use super::{Keyring, clear, list, reveal, rotate, set, verify_keys};
    use crate::persistence::database::{Backend, Database, postgres_testing};
    use base64::{Engine, engine::general_purpose::STANDARD};

    type TestResult = Result<(), Box<dyn std::error::Error + Send + Sync>>;

    fn key(byte: u8) -> String {
        STANDARD.encode([byte; 32])
    }

    fn keyring(current: u8, previous: Option<u8>) -> Result<Keyring, String> {
        Keyring::from_encoded(&key(current), previous.map(key).as_deref())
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

    #[test]
    fn set_then_reveal_round_trips() -> TestResult {
        for_each_backend(|database| {
            let keys = keyring(1, None)?;
            set(database, &keys, "provider.openai", "sk-round-trip-value", 7)?;
            assert_eq!(
                reveal(database, &keys, "provider.openai")?.as_deref(),
                Some("sk-round-trip-value")
            );
            set(database, &keys, "provider.openai", "replaced-value-1234", 8)?;
            assert_eq!(
                reveal(database, &keys, "provider.openai")?.as_deref(),
                Some("replaced-value-1234")
            );
            clear(database, "provider.openai")?;
            assert_eq!(reveal(database, &keys, "provider.openai")?, None);
            Ok(())
        })
    }

    #[test]
    fn ciphertext_is_bound_to_its_name() -> TestResult {
        for_each_backend(|database| {
            let keys = keyring(1, None)?;
            set(database, &keys, "first", "first-secret-value", 1)?;
            set(database, &keys, "second", "second-secret-value", 1)?;
            database.execute(
                "UPDATE secrets SET nonce=(SELECT nonce FROM secrets WHERE name='first'), ciphertext=(SELECT ciphertext FROM secrets WHERE name='first') WHERE name='second'",
                &[],
            )?;
            assert!(reveal(database, &keys, "second").is_err());
            Ok(())
        })
    }

    #[test]
    fn list_reports_only_status() -> TestResult {
        for_each_backend(|database| {
            let keys = keyring(1, None)?;
            set(database, &keys, "long", "abcdefgh-wxyz", 5)?;
            set(database, &keys, "short", "tiny", 6)?;
            let statuses = list(database)?;
            assert_eq!(statuses.len(), 2);
            assert_eq!(statuses[0].name, "long");
            assert_eq!(statuses[0].hint.as_deref(), Some("wxyz"));
            assert_eq!(statuses[0].updated_at_unix_seconds, 5);
            assert_eq!(statuses[1].hint, None);
            let encoded = serde_json::to_string(&statuses)?;
            assert!(!encoded.contains("abcdefgh"), "{encoded}");
            assert!(!encoded.contains("tiny"), "{encoded}");
            Ok(())
        })
    }

    #[test]
    fn rotation_re_encrypts_every_row_under_the_current_key() -> TestResult {
        for_each_backend(|database| {
            let old = keyring(1, None)?;
            set(database, &old, "alpha", "alpha-secret-value", 1)?;
            set(database, &old, "beta", "beta-secret-value", 1)?;
            let rotating = keyring(2, Some(1))?;
            assert_eq!(rotate(database, &rotating)?, 2);
            assert_eq!(rotate(database, &rotating)?, 0);
            let new = keyring(2, None)?;
            verify_keys(database, &new)?;
            assert_eq!(
                reveal(database, &new, "alpha")?.as_deref(),
                Some("alpha-secret-value")
            );
            assert_eq!(
                reveal(database, &new, "beta")?.as_deref(),
                Some("beta-secret-value")
            );
            Ok(())
        })
    }

    #[test]
    fn rotation_without_the_old_key_changes_nothing() -> TestResult {
        for_each_backend(|database| {
            let old = keyring(1, None)?;
            set(database, &old, "alpha", "alpha-secret-value", 1)?;
            let new = keyring(2, None)?;
            set(database, &new, "beta", "beta-secret-value", 1)?;
            assert!(rotate(database, &new).is_err());
            assert_eq!(
                reveal(database, &old, "alpha")?.as_deref(),
                Some("alpha-secret-value")
            );
            Ok(())
        })
    }

    #[test]
    fn unknown_key_is_refused_at_verification() -> TestResult {
        for_each_backend(|database| {
            set(
                database,
                &keyring(1, None)?,
                "alpha",
                "alpha-secret-value",
                1,
            )?;
            assert!(verify_keys(database, &keyring(2, None)?).is_err());
            verify_keys(database, &keyring(2, Some(1))?)?;
            Ok(())
        })
    }

    #[test]
    fn invalid_names_and_values_are_rejected() -> TestResult {
        for_each_backend(|database| {
            let keys = keyring(1, None)?;
            for name in ["", "Upper", "-leading", "has space", &"a".repeat(129)] {
                assert!(set(database, &keys, name, "value", 1).is_err(), "{name}");
            }
            assert!(set(database, &keys, "empty", "", 1).is_err());
            assert!(set(database, &keys, "large", &"x".repeat(65_537), 1).is_err());
            assert!(list(database)?.is_empty());
            Ok(())
        })
    }
}
