import argparse
import base64
import hashlib
import json
import plistlib
import re
import subprocess
import tempfile
import tomllib
from pathlib import Path
from urllib.parse import urlparse


ROOT = Path(__file__).resolve().parents[1]
APPLICATION_NAME = "DeskBound"
APPLICATION_BUNDLE = f"{APPLICATION_NAME}.app"
MAXIMUM_PACKAGE_BYTES = 128 * 1024 * 1024
SPKI_PREFIX = bytes.fromhex("302a300506032b6570032100")


class ReleaseError(RuntimeError):
    pass


def run(command):
    result = subprocess.run(command, capture_output=True, text=True)
    if result.returncode:
        detail = result.stderr.strip() or result.stdout.strip()
        raise ReleaseError(f"{command[0]} failed: {detail}")
    return result.stdout + result.stderr


def require_https_package_url(value):
    parsed = urlparse(value)
    if parsed.scheme != "https" or not parsed.hostname or parsed.username or parsed.password or parsed.query or parsed.fragment:
        raise ReleaseError("Package URL must use HTTPS without credentials, query parameters, or a fragment")
    return value


def workspace_version(root=ROOT):
    document = tomllib.loads((root / "Cargo.toml").read_text())
    version = document.get("workspace", {}).get("package", {}).get("version")
    if not version:
        raise ReleaseError("Workspace package version is missing")
    return str(version)


def inspect_signed_bundle(bundle, team_identifier):
    bundle = Path(bundle).resolve(strict=True)
    if bundle.name != APPLICATION_BUNDLE or not bundle.is_dir():
        raise ReleaseError(f"Expected a {APPLICATION_BUNDLE} bundle")
    codesign = run(["codesign", "--verify", "--strict", "--deep", str(bundle)])
    details = run(["codesign", "--display", "--verbose=4", str(bundle)])
    actual_team = next(
        (line.split("=", 1)[1] for line in details.splitlines() if line.startswith("TeamIdentifier=")),
        None,
    )
    if actual_team != team_identifier:
        raise ReleaseError("Application team identifier does not match the requested release team")
    run(["spctl", "--assess", "--type", "execute", "--verbose=4", str(bundle)])
    plist_path = bundle / "Contents" / "Info.plist"
    try:
        plist = plistlib.loads(plist_path.read_bytes())
    except (OSError, plistlib.InvalidFileException) as error:
        raise ReleaseError(f"Application Info.plist is invalid: {error}") from error
    version = str(plist.get("CFBundleShortVersionString", ""))
    if not re.fullmatch(r"\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?", version):
        raise ReleaseError("Application bundle version must be semantic version format")
    desktop = bundle / "Contents" / "MacOS" / "deskbound-desktop"
    service = bundle / "Contents" / "MacOS" / "deskbound-service"
    if not desktop.is_file() or not service.is_file():
        raise ReleaseError("Application bundle must include both desktop and service executables")
    if version != workspace_version():
        raise ReleaseError("Application version does not match the workspace service version")
    return version, codesign


def public_key_hex(private_key):
    with tempfile.TemporaryDirectory(prefix="deskbound-release-key-") as temporary:
        public_path = Path(temporary) / "public.pem"
        run(["openssl", "pkey", "-in", str(private_key), "-pubout", "-out", str(public_path)])
        encoded = "".join(
            line for line in public_path.read_text().splitlines() if not line.startswith("-----")
        )
    try:
        der = base64.b64decode(encoded, validate=True)
    except ValueError as error:
        raise ReleaseError("Private key did not produce a valid public key") from error
    if not der.startswith(SPKI_PREFIX) or len(der) != len(SPKI_PREFIX) + 32:
        raise ReleaseError("Release signing key must be Ed25519")
    return der[-32:].hex()


def create_package(bundle, output_path):
    output_path.parent.mkdir(parents=True, exist_ok=True)
    run(["ditto", "-c", "-k", "--sequesterRsrc", "--keepParent", str(bundle), str(output_path)])
    size = output_path.stat().st_size
    if size <= 0 or size > MAXIMUM_PACKAGE_BYTES:
        output_path.unlink(missing_ok=True)
        raise ReleaseError("Release package must be between 1 byte and 128 MiB")
    digest = hashlib.sha256()
    with output_path.open("rb") as package:
        while chunk := package.read(1024 * 1024):
            digest.update(chunk)
    return size, digest.hexdigest()


def signed_manifest(payload, private_key, output_directory):
    payload_bytes = json.dumps(payload, sort_keys=True, separators=(",", ":")).encode("utf-8")
    with tempfile.TemporaryDirectory(prefix="deskbound-release-sign-") as temporary:
        payload_path = Path(temporary) / "payload.json"
        signature_path = Path(temporary) / "payload.sig"
        public_path = Path(temporary) / "public.pem"
        payload_path.write_bytes(payload_bytes)
        run(["openssl", "pkey", "-in", str(private_key), "-pubout", "-out", str(public_path)])
        run([
            "openssl", "pkeyutl", "-sign", "-rawin", "-inkey", str(private_key),
            "-in", str(payload_path), "-out", str(signature_path),
        ])
        run([
            "openssl", "pkeyutl", "-verify", "-rawin", "-pubin", "-inkey",
            str(public_path), "-sigfile", str(signature_path),
            "-in", str(payload_path),
        ])
        signature = signature_path.read_bytes().hex()
    wrapper = {"payload": payload_bytes.decode("utf-8"), "signature": signature}
    output_path = output_directory / "manifest.json"
    output_path.write_text(json.dumps(wrapper, sort_keys=True, separators=(",", ":")) + "\n")
    return output_path


def prepare_release(arguments):
    bundle = Path(arguments.app).expanduser()
    version, _ = inspect_signed_bundle(bundle, arguments.team_identifier)
    package_url = require_https_package_url(arguments.package_url)
    private_key = Path(arguments.signing_key).expanduser().resolve(strict=True)
    output_directory = Path(arguments.output).expanduser().resolve()
    output_directory.mkdir(parents=True, exist_ok=True)
    key_hex = public_key_hex(private_key)
    package_name = f"DeskBound-{version}-macos-{arguments.architecture}.zip"
    package_path = output_directory / package_name
    package_bytes, package_sha256 = create_package(bundle.resolve(strict=True), package_path)
    protocol_source = (ROOT / "crates" / "protocol" / "src" / "lib.rs").read_text()
    protocol_match = re.search(r"pub const PROTOCOL_VERSION: u32 = (\d+);", protocol_source)
    schema_match = re.search(r"pub const DATABASE_SCHEMA_VERSION: u32 = (\d+);", protocol_source)
    if not protocol_match or not schema_match:
        raise ReleaseError("Protocol or database schema version is unavailable")
    schema_version = int(schema_match.group(1))
    payload = {
        "schema_version": 1,
        "version": version,
        "service_version": workspace_version(),
        "protocol_version": int(protocol_match.group(1)),
        "database_schema_min": 1,
        "database_schema_max": schema_version,
        "channel": arguments.channel,
        "platform": "macos",
        "architecture": arguments.architecture,
        "package_url": package_url,
        "package_bytes": package_bytes,
        "package_sha256": package_sha256,
        "team_identifier": arguments.team_identifier,
    }
    signed_manifest(payload, private_key, output_directory)
    trust_path = output_directory / "release-trust.txt"
    trust_path.write_text(f"DESKBOUND_RELEASE_PUBLIC_KEY={key_hex}\nDESKBOUND_RELEASE_TEAM_ID={arguments.team_identifier}\n")
    package_path.chmod(0o644)
    return {
        "manifest": str(output_directory / "manifest.json"),
        "package": str(package_path),
        "public_key_hex": key_hex,
        "team_identifier": arguments.team_identifier,
    }


def parser():
    result = argparse.ArgumentParser(description="Prepare a signed DeskBound macOS release; does not publish it")
    result.add_argument("--app", required=True)
    result.add_argument("--channel", choices=("stable", "nightly"), required=True)
    result.add_argument("--architecture", choices=("arm64", "x86_64"), required=True)
    result.add_argument("--package-url", required=True)
    result.add_argument("--team-identifier", required=True)
    result.add_argument("--signing-key", required=True, help="Path to an Ed25519 PEM private key")
    result.add_argument("--output", required=True)
    return result


def main():
    try:
        print(json.dumps(prepare_release(parser().parse_args()), indent=2))
    except ReleaseError as error:
        raise SystemExit(str(error)) from error


if __name__ == "__main__":
    main()
