use deskbound_desktop::updater::{
    ReleaseManifest, ReleaseTrust, SignedManifest, verify_release_archive,
};
use deskbound_protocol::{PROTOCOL_VERSION, settings::UpdateChannel};
use ed25519_dalek::{Signer, SigningKey};
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf};

struct TemporaryDirectory(PathBuf);

impl TemporaryDirectory {
    fn new() -> Result<Self, Box<dyn std::error::Error>> {
        let path = std::env::temp_dir().join(format!("deskbound-updater-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&path)?;
        Ok(Self(path))
    }
}

impl Drop for TemporaryDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn signed_manifest_authenticates_exact_payload_bytes() -> Result<(), Box<dyn std::error::Error>> {
    let signing_key = SigningKey::from_bytes(&[19; 32]);
    let trust = ReleaseTrust {
        public_key_hex: hex(&signing_key.verifying_key().to_bytes()),
        team_identifier: "AB12CDE345".into(),
    };
    let payload = serde_json::to_string(&release_manifest(1, "a".repeat(64)))?;
    let signature = signing_key.sign(payload.as_bytes());
    let mut signed = SignedManifest {
        payload,
        signature: hex(&signature.to_bytes()),
    };
    assert_eq!(signed.verify(&trust)?.version, "2.0.0");
    signed
        .verify(&trust)?
        .validate_for_install(UpdateChannel::Stable, &trust, 6)?;
    assert!(
        signed
            .verify(&trust)?
            .validate_for_install(UpdateChannel::Nightly, &trust, 6)
            .is_err()
    );
    assert!(
        signed
            .verify(&trust)?
            .validate_for_install(UpdateChannel::Stable, &trust, 7)
            .is_err()
    );
    signed.payload.push(' ');
    assert!(signed.verify(&trust).is_err());
    Ok(())
}

#[test]
fn verified_release_archive_checks_digest_and_rejects_traversal()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = TemporaryDirectory::new()?;
    let signing_key = SigningKey::from_bytes(&[27; 32]);
    let trust = ReleaseTrust {
        public_key_hex: hex(&signing_key.verifying_key().to_bytes()),
        team_identifier: "AB12CDE345".into(),
    };
    let safe_archive = zip_with_entry("DeskBound.app/Contents/MacOS/deskbound-desktop");
    let safe_path = directory.0.join("safe.zip");
    fs::write(&safe_path, &safe_archive)?;
    let manifest = release_manifest(safe_archive.len() as u64, digest(&safe_archive));
    let signed = sign(&manifest, &signing_key)?;
    let verified = verify_release_archive(&safe_path, &signed, &trust, UpdateChannel::Stable, 6)?;
    assert_eq!(verified.version, "2.0.0");

    let changed_path = directory.0.join("changed.zip");
    let mut changed_archive = safe_archive;
    changed_archive.push(0);
    fs::write(&changed_path, changed_archive)?;
    assert!(
        verify_release_archive(&changed_path, &signed, &trust, UpdateChannel::Stable, 6,).is_err()
    );

    let traversal_archive = zip_with_entry("DeskBound.app/../../outside");
    let traversal_path = directory.0.join("traversal.zip");
    fs::write(&traversal_path, &traversal_archive)?;
    let traversal_manifest =
        release_manifest(traversal_archive.len() as u64, digest(&traversal_archive));
    let traversal_signed = sign(&traversal_manifest, &signing_key)?;
    assert!(
        verify_release_archive(
            &traversal_path,
            &traversal_signed,
            &trust,
            UpdateChannel::Stable,
            6,
        )
        .is_err()
    );
    Ok(())
}

fn release_manifest(package_bytes: u64, package_sha256: String) -> ReleaseManifest {
    ReleaseManifest {
        schema_version: 1,
        version: "2.0.0".into(),
        service_version: "2.0.0".into(),
        protocol_version: PROTOCOL_VERSION,
        database_schema_min: 6,
        database_schema_max: 6,
        channel: UpdateChannel::Stable,
        platform: "macos".into(),
        architecture: match std::env::consts::ARCH {
            "aarch64" => "arm64",
            _ => "x86_64",
        }
        .into(),
        package_url: "https://releases.example/DeskBound.zip".into(),
        package_bytes,
        package_sha256,
        team_identifier: "AB12CDE345".into(),
    }
}

fn sign(
    manifest: &ReleaseManifest,
    signing_key: &SigningKey,
) -> Result<SignedManifest, serde_json::Error> {
    let payload = serde_json::to_string(manifest)?;
    let signature = signing_key.sign(payload.as_bytes());
    Ok(SignedManifest {
        payload,
        signature: hex(&signature.to_bytes()),
    })
}

fn zip_with_entry(name: &str) -> Vec<u8> {
    let name = name.as_bytes();
    let body = b"signed application payload";
    let crc = crc32(body);
    let mut archive = Vec::new();
    push_u32(&mut archive, 0x0403_4b50);
    push_u16(&mut archive, 20);
    push_u16(&mut archive, 0x0800);
    push_u16(&mut archive, 0);
    push_u16(&mut archive, 0);
    push_u16(&mut archive, 0);
    push_u32(&mut archive, crc);
    push_u32(&mut archive, body.len() as u32);
    push_u32(&mut archive, body.len() as u32);
    push_u16(&mut archive, name.len() as u16);
    push_u16(&mut archive, 0);
    archive.extend_from_slice(name);
    archive.extend_from_slice(body);

    let central_offset = archive.len() as u32;
    push_u32(&mut archive, 0x0201_4b50);
    push_u16(&mut archive, 0x0314);
    push_u16(&mut archive, 20);
    push_u16(&mut archive, 0x0800);
    push_u16(&mut archive, 0);
    push_u16(&mut archive, 0);
    push_u16(&mut archive, 0);
    push_u32(&mut archive, crc);
    push_u32(&mut archive, body.len() as u32);
    push_u32(&mut archive, body.len() as u32);
    push_u16(&mut archive, name.len() as u16);
    push_u16(&mut archive, 0);
    push_u16(&mut archive, 0);
    push_u16(&mut archive, 0);
    push_u16(&mut archive, 0);
    push_u32(&mut archive, 0o100644 << 16);
    push_u32(&mut archive, 0);
    archive.extend_from_slice(name);

    let central_size = archive.len() as u32 - central_offset;
    push_u32(&mut archive, 0x0605_4b50);
    push_u16(&mut archive, 0);
    push_u16(&mut archive, 0);
    push_u16(&mut archive, 1);
    push_u16(&mut archive, 1);
    push_u32(&mut archive, central_size);
    push_u32(&mut archive, central_offset);
    push_u16(&mut archive, 0);
    archive
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0_u32;
    for byte in bytes {
        crc ^= *byte as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (0_u32.wrapping_sub(crc & 1)));
        }
    }
    !crc
}

fn push_u16(bytes: &mut Vec<u8>, value: u16) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn hex(bytes: &[u8]) -> String {
    let mut result = String::new();
    for byte in bytes {
        result.push_str(&format!("{byte:02x}"));
    }
    result
}
