use crate::EncryptionKeys;
use aes_gcm::{
    Aes256Gcm, KeyInit, Nonce,
    aead::{Aead, AeadCore, OsRng, Payload},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};
use std::{io::Write, path::Path};

const KEY_BYTES: usize = 32;
const NONCE_BYTES: usize = 12;
const KEY_FILE_NAME: &str = "encryption.key";

pub(crate) struct Keyring {
    current: Key,
    previous: Option<Key>,
}

struct Key {
    id: String,
    cipher: Aes256Gcm,
}

pub(crate) struct Sealed {
    pub(crate) key_id: String,
    pub(crate) nonce: Vec<u8>,
    pub(crate) ciphertext: Vec<u8>,
}

impl Keyring {
    pub(crate) fn load(keys: &EncryptionKeys, data_dir: &Path) -> Result<Self, String> {
        match keys {
            EncryptionKeys::Provided { current, previous } => {
                Self::from_encoded(current, previous.as_deref())
            }
            EncryptionKeys::DataDirectoryFile => {
                Self::from_encoded(&data_directory_key(data_dir)?, None)
            }
        }
    }

    pub(crate) fn from_encoded(current: &str, previous: Option<&str>) -> Result<Self, String> {
        let current = Key::decode(current, "DESKBOUND_ENCRYPTION_KEY")?;
        let previous = previous
            .map(|encoded| Key::decode(encoded, "DESKBOUND_PREVIOUS_ENCRYPTION_KEY"))
            .transpose()?
            .filter(|previous| previous.id != current.id);
        Ok(Self { current, previous })
    }

    pub(crate) fn current_id(&self) -> &str {
        &self.current.id
    }

    pub(crate) fn knows(&self, key_id: &str) -> bool {
        self.key(key_id).is_some()
    }

    pub(crate) fn seal(&self, name: &str, plaintext: &[u8]) -> Result<Sealed, String> {
        let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
        let ciphertext = self
            .current
            .cipher
            .encrypt(
                &nonce,
                Payload {
                    msg: plaintext,
                    aad: name.as_bytes(),
                },
            )
            .map_err(|_| format!("Secret {name} cannot be encrypted"))?;
        Ok(Sealed {
            key_id: self.current.id.clone(),
            nonce: nonce.to_vec(),
            ciphertext,
        })
    }

    pub(crate) fn open(&self, name: &str, sealed: &Sealed) -> Result<Vec<u8>, String> {
        let key = self.key(&sealed.key_id).ok_or_else(|| {
            format!("Secret {name} was encrypted with a key that is not configured")
        })?;
        if sealed.nonce.len() != NONCE_BYTES {
            return Err(format!("Secret {name} has a malformed nonce"));
        }
        key.cipher
            .decrypt(
                Nonce::from_slice(&sealed.nonce),
                Payload {
                    msg: &sealed.ciphertext,
                    aad: name.as_bytes(),
                },
            )
            .map_err(|_| format!("Secret {name} cannot be decrypted"))
    }

    fn key(&self, key_id: &str) -> Option<&Key> {
        std::iter::once(&self.current)
            .chain(self.previous.as_ref())
            .find(|key| key.id == key_id)
    }
}

impl Key {
    fn decode(encoded: &str, variable: &str) -> Result<Self, String> {
        let bytes = STANDARD
            .decode(encoded.trim())
            .map_err(|_| format!("{variable} must be base64"))?;
        if bytes.len() != KEY_BYTES {
            return Err(format!("{variable} must decode to {KEY_BYTES} bytes"));
        }
        let cipher = Aes256Gcm::new_from_slice(&bytes)
            .map_err(|_| format!("{variable} is not a valid AES-256 key"))?;
        let digest = Sha256::digest(&bytes);
        let id = digest[..8]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        Ok(Self { id, cipher })
    }
}

fn data_directory_key(data_dir: &Path) -> Result<String, String> {
    let path = data_dir.join(KEY_FILE_NAME);
    match std::fs::read_to_string(&path) {
        Ok(encoded) => return Ok(encoded),
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            return Err(format!("Encryption key file cannot be read: {error}"));
        }
        Err(_) => {}
    }
    let encoded = STANDARD.encode(Aes256Gcm::generate_key(&mut OsRng));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&path)
        .map_err(|error| format!("Encryption key file cannot be created: {error}"))?;
    file.write_all(encoded.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|error| format!("Encryption key file cannot be written: {error}"))?;
    Ok(encoded)
}

#[cfg(test)]
mod tests {
    use super::{KEY_FILE_NAME, Keyring};
    use crate::EncryptionKeys;

    #[test]
    fn data_directory_key_is_private_and_stable() -> Result<(), String> {
        let directory =
            std::env::temp_dir().join(format!("deskbound-keyring-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
        let first = Keyring::load(&EncryptionKeys::DataDirectoryFile, &directory)?;
        let second = Keyring::load(&EncryptionKeys::DataDirectoryFile, &directory)?;
        assert_eq!(first.current_id(), second.current_id());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(directory.join(KEY_FILE_NAME))
                .map_err(|error| error.to_string())?
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(&directory);
        Ok(())
    }

    #[test]
    fn malformed_provided_key_is_rejected() {
        for encoded in ["not base64!", "c2hvcnQ="] {
            let outcome = Keyring::from_encoded(encoded, None);
            let Err(message) = outcome else {
                panic!("malformed key {encoded} was accepted");
            };
            assert!(message.contains("DESKBOUND_ENCRYPTION_KEY"), "{message}");
            assert!(!message.contains(encoded), "{message}");
        }
    }
}
