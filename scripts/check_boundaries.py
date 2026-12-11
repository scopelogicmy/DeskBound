from pathlib import Path
import re
import tomllib

ROOT = Path(__file__).resolve().parents[1]
FORBIDDEN = {
    "protocol": {"bevy", "bevy_egui", "tokio", "rusqlite", "postgres", "deskbound-desktop", "deskbound-service"},
    "desktop": {"deskbound-service", "rusqlite", "postgres"},
    "service": {"bevy", "bevy_egui", "deskbound-desktop"},
}
violations = []
for crate, forbidden in FORBIDDEN.items():
    manifest = ROOT / "crates" / crate / "Cargo.toml"
    if not manifest.exists():
        continue
    document = tomllib.loads(manifest.read_text())
    dependencies = set(document.get("dependencies", {})) | set(document.get("build-dependencies", {}))
    for target in document.get("target", {}).values():
        dependencies |= set(target.get("dependencies", {}))
    for dependency in sorted(dependencies & forbidden):
        violations.append(f"{manifest.relative_to(ROOT)} cannot depend on {dependency}")
for path in (ROOT / "crates").rglob("*.rs"):
    source = path.read_text()
    if re.search(r"\.(unwrap|expect)\(", source):
        violations.append(f"{path.relative_to(ROOT)} uses unwrap/expect")
if violations:
    raise SystemExit("\n".join(violations))
print("Crate boundaries and unwrap/expect checks passed")
