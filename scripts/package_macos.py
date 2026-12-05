import argparse
import hashlib
import json
import os
import plistlib
import shutil
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
APP_NAME = "DeskBound"
BUNDLE_IDENTIFIER = "com.deskbound.desktop"
BUNDLE_VERSION = "1"
DESKTOP_EXECUTABLE = "deskbound-desktop"
SERVICE_EXECUTABLE = "deskbound-service"
UPDATER_EXECUTABLE = "deskbound-updater"
MINIMUM_SYSTEM_VERSION = "11.0"
BUILD_PACKAGES = (DESKTOP_EXECUTABLE, SERVICE_EXECUTABLE)
BUNDLED_EXECUTABLES = (*BUILD_PACKAGES, UPDATER_EXECUTABLE)
DEFAULT_TARGET_DIR = ROOT / "target"
DEFAULT_OUTPUT = ROOT / "artifacts" / f"{APP_NAME}.app"


class PackagingError(RuntimeError):
    pass


def workspace_version(root=ROOT):
    document = tomllib.loads((root / "Cargo.toml").read_text())
    version = document.get("workspace", {}).get("package", {}).get("version")
    if not version:
        raise PackagingError("workspace package version is unavailable")
    return str(version)


def binary_path(target_dir, executable):
    return Path(target_dir) / "release" / executable


def build_release(target_dir, offline):
    command = ["cargo", "build", "--release", "--target-dir", str(target_dir)]
    if offline:
        command.append("--offline")
    for package in BUILD_PACKAGES:
        command.extend(["-p", package])
    completed = subprocess.run(command, cwd=ROOT)
    if completed.returncode != 0:
        raise PackagingError(f"cargo build exited with {completed.returncode}")
    return command


def require_binaries(target_dir):
    binaries = {name: binary_path(target_dir, name) for name in BUNDLED_EXECUTABLES}
    for name, path in binaries.items():
        if not path.is_file():
            raise PackagingError(f"{name} is missing at {path}; build the release workspace first")
        if not os.access(path, os.X_OK):
            raise PackagingError(f"{path} is not executable")
    return binaries


def info_plist(version):
    return {
        "CFBundleDevelopmentRegion": "en",
        "CFBundleDisplayName": APP_NAME,
        "CFBundleExecutable": DESKTOP_EXECUTABLE,
        "CFBundleIdentifier": BUNDLE_IDENTIFIER,
        "CFBundleInfoDictionaryVersion": "6.0",
        "CFBundleName": APP_NAME,
        "CFBundlePackageType": "APPL",
        "CFBundleShortVersionString": version,
        "CFBundleSignature": "????",
        "CFBundleVersion": BUNDLE_VERSION,
        "LSMinimumSystemVersion": MINIMUM_SYSTEM_VERSION,
        "NSHighResolutionCapable": True,
        "NSPrincipalClass": "NSApplication",
    }


def notice_text(version):
    return (
        f"{APP_NAME} {version}\n"
        "\n"
        f"This bundle contains the {APP_NAME} desktop executable and its sibling\n"
        f"{SERVICE_EXECUTABLE} and {UPDATER_EXECUTABLE} executables. The desktop launches the service from\n"
        "Contents/MacOS; application data, credentials, and logs live outside the\n"
        "bundle in the user's application-support directory.\n"
        "\n"
        "License: MIT (see the DeskBound repository).\n"
        "Signing: not performed by the packaging script.\n"
        "Notarization: not performed.\n"
    )


def write_file(path, data, mode):
    path.write_bytes(data)
    os.chmod(path, mode)


def assemble(output, binaries, version, force):
    output = Path(output)
    if output.exists():
        if not force:
            raise PackagingError(f"{output} already exists; pass --force to replace it")
        shutil.rmtree(output)
    contents = output / "Contents"
    macos = contents / "MacOS"
    resources = contents / "Resources"
    macos.mkdir(parents=True)
    resources.mkdir(parents=True)
    for executable in BUNDLED_EXECUTABLES:
        shutil.copy2(binaries[executable], macos / executable)
        os.chmod(macos / executable, 0o755)
    write_file(
        contents / "Info.plist",
        plistlib.dumps(info_plist(version), fmt=plistlib.FMT_XML, sort_keys=True),
        0o644,
    )
    write_file(contents / "PkgInfo", b"APPL????", 0o644)
    write_file(resources / "NOTICE.txt", notice_text(version).encode(), 0o644)
    return output


def verify_bundle(bundle, version):
    bundle = Path(bundle)
    contents = bundle / "Contents"
    problems = []
    executables = {}
    for executable in BUNDLED_EXECUTABLES:
        path = contents / "MacOS" / executable
        if not path.is_file():
            problems.append(f"{path} is missing")
            continue
        mode = path.stat().st_mode & 0o777
        if mode & 0o111 == 0:
            problems.append(f"{path} is not executable (mode {mode:o})")
        executables[executable] = {"path": str(path), "mode": f"{mode:o}"}
    plist_path = contents / "Info.plist"
    if not plist_path.is_file():
        problems.append(f"{plist_path} is missing")
    else:
        try:
            plist = plistlib.loads(plist_path.read_bytes())
        except plistlib.InvalidFileException as error:
            problems.append(f"{plist_path} is not a property list: {error}")
            plist = {}
        for key, expected in (
            ("CFBundleIdentifier", BUNDLE_IDENTIFIER),
            ("CFBundleExecutable", DESKTOP_EXECUTABLE),
            ("CFBundleName", APP_NAME),
            ("CFBundleShortVersionString", version),
        ):
            if plist.get(key) != expected:
                problems.append(f"Info.plist {key} is {plist.get(key)!r}, expected {expected!r}")
    notice = contents / "Resources" / "NOTICE.txt"
    if not notice.is_file():
        problems.append(f"{notice} is missing")
    if problems:
        raise PackagingError("; ".join(problems))
    return {"executables": executables, "bundle_identifier": BUNDLE_IDENTIFIER}


def signature_details(path):
    completed = subprocess.run(
        ["codesign", "--display", "--verbose=2", str(path)],
        capture_output=True,
        text=True,
    )
    detail = f"{completed.stderr}{completed.stdout}"
    if "Signature=adhoc" in detail:
        kind = "adhoc"
    elif "Authority=" in detail:
        kind = "signed"
    else:
        kind = "unsigned"
    authorities = [
        line.split("=", 1)[1]
        for line in detail.splitlines()
        if line.startswith("Authority=")
    ]
    return {
        "kind": kind,
        "authorities": authorities,
        "linker_signed": "linker-signed" in detail,
    }


def signing_state(bundle):
    bundle = Path(bundle)
    completed = subprocess.run(
        ["codesign", "--verify", "--strict", "--deep", str(bundle)],
        capture_output=True,
        text=True,
    )
    detail = (completed.stderr or completed.stdout).strip()
    return {
        "bundle_signed": (bundle / "Contents" / "_CodeSignature").is_dir(),
        "bundle_verification_exit_code": completed.returncode,
        "bundle_verification_detail": detail or "verified",
        "binaries": {
            executable: signature_details(bundle / "Contents" / "MacOS" / executable)
            for executable in BUNDLED_EXECUTABLES
        },
        "packaged_signing": "not performed",
        "notarization": "not performed",
        "note": (
            "The binaries carry the linker's ad-hoc signature. The app bundle has no "
            "Developer ID signature and is not notarized, so bundle code-signature "
            "verification fails and Gatekeeper distribution checks would reject it."
        ),
    }


def binary_hashes(bundle):
    return {
        executable: hashlib.sha256(
            (Path(bundle) / "Contents" / "MacOS" / executable).read_bytes()
        ).hexdigest()
        for executable in BUNDLED_EXECUTABLES
    }


def write_report(path, document):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(document, indent=2) + "\n")


def package(target_dir, output, force=False, build=True, offline=False, version=None):
    target_dir = Path(target_dir)
    version = version or workspace_version()
    build_command = build_release(target_dir, offline) if build else None
    binaries = require_binaries(target_dir)
    bundle = assemble(output, binaries, version, force)
    layout = verify_bundle(bundle, version)
    signing = signing_state(bundle)
    return {
        "bundle_path": str(bundle),
        "bundle_identifier": BUNDLE_IDENTIFIER,
        "bundle_name": APP_NAME,
        "version": version,
        "binaries": layout["executables"],
        "binary_sha256": binary_hashes(bundle),
        "resources": [str(bundle / "Contents" / "Resources" / "NOTICE.txt")],
        "build": {"performed": build, "command": build_command, "offline": offline},
        "signing": signing,
        "runtime_requirements": {
            "python": False,
            "source_checkout": False,
            "deskbound_token": False,
        },
    }


def main():
    parser = argparse.ArgumentParser(description="Assemble DeskBound.app for macOS")
    parser.add_argument("--target-dir", type=Path, default=DEFAULT_TARGET_DIR)
    parser.add_argument("--output", type=Path, default=DEFAULT_OUTPUT)
    parser.add_argument("--version")
    parser.add_argument("--report", type=Path)
    parser.add_argument("--force", action="store_true")
    parser.add_argument("--no-build", action="store_true")
    parser.add_argument("--offline", action="store_true")
    arguments = parser.parse_args()
    if sys.platform != "darwin":
        parser.error("macOS app bundles require a macOS host")
    try:
        report = package(
            target_dir=arguments.target_dir,
            output=arguments.output,
            force=arguments.force,
            build=not arguments.no_build,
            offline=arguments.offline,
            version=arguments.version,
        )
    except PackagingError as error:
        print(f"package_macos: {error}", file=sys.stderr)
        return 1
    if arguments.report:
        write_report(arguments.report, report)
    print(f"bundle: {report['bundle_path']}")
    print(f"version: {report['version']}")
    print(f"desktop: {report['binaries'][DESKTOP_EXECUTABLE]['path']}")
    print(f"service: {report['binaries'][SERVICE_EXECUTABLE]['path']}")
    print(f"signing: {report['signing']['packaged_signing']}; notarization: {report['signing']['notarization']}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
