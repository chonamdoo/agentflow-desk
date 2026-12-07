#!/bin/sh
set -eu
export LC_ALL=C

strict=0
while [ "$#" -gt 0 ]; do
  case "$1" in
    --strict-gardener-wiring)
      strict=1
      shift
      ;;
    --)
      shift
      break
      ;;
    -*)
      echo "gardener-wiring-parity.sh: unknown option '$1'" >&2
      exit 2
      ;;
    *)
      break
      ;;
  esac
done

target="${1:-.}"
exec python3 -I - "$strict" "$target" <<'PYEOF'
import hashlib
import json
import os
import re
import sys
from pathlib import Path

SKILL_ID = "codebase-gardener"
ALT_ID = "codebase_gardener"


def sha256_hex(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def classify_skill_role(rel_path: str) -> str:
    if rel_path == "SKILL.md":
        return "skill_md"
    if rel_path.startswith("references/"):
        return "reference"
    if rel_path.startswith("scripts/"):
        return "script"
    return "asset"


def compute_desk_tree_v1(entries: list) -> str:
    items = sorted(entries, key=lambda x: x[0])
    parts = [
        json.dumps([rel, classify_skill_role(rel), digest, size], separators=(",", ":"))
        for rel, size, digest in items
    ]
    raw = ("[" + ",".join(parts) + "]").encode("utf-8")
    return sha256_hex(raw)


def parse_semver(ver: str):
    base = ver.split("-", 1)[0]
    nums = []
    for part in base.split("."):
        try:
            nums.append(int(part))
        except ValueError:
            nums.append(0)
    while len(nums) < 3:
        nums.append(0)
    is_pre = 0 if "-" in ver else 1
    return (tuple(nums[:3]), is_pre, ver)


def emit(violations: list, rule_id: str, path: str, line: int, suffix: str, msg: str):
    violations.append(
        {
            "ruleId": rule_id,
            "path": path,
            "line": max(1, line),
            "fingerprint": f"{path}:{max(1, line)}:{suffix}",
            "message": msg,
        }
    )


def web_has_gardener(web_src: Path) -> bool:
    if not web_src.is_dir():
        return False
    for cur, dirs, files in os.walk(web_src):
        dirs[:] = sorted(d for d in dirs if d not in ("node_modules", "dist", ".git", "generated"))
        for fname in sorted(files):
            if not fname.endswith((".ts", ".tsx")):
                continue
            p = Path(cur) / fname
            txt = p.read_text(encoding="utf-8", errors="replace")
            if SKILL_ID in txt or ALT_ID in txt:
                return True
    return False


def main():
    strict = sys.argv[1] == "1"
    target = Path(sys.argv[2] if len(sys.argv) > 2 else ".").resolve()
    rule_id = os.environ.get("AF_ARCH_RULE_ID") or "gardener-wiring-parity"

    lock_rel = "skills/skills.lock.json"
    skill_root_rel = f"skills/desk/{SKILL_ID}"
    pub_rel = "server-rs/crates/af-skills-mcp/publish.config.json"
    auto_rel = "server-rs/crates/af-skill-bundle/src/auto_resolve.rs"
    bots_rel = "server-rs/crates/af-desk-server/src/routes_batch3/bots_platform.rs"
    gpui_rel = "experiments/desk-gpui/crates/desk-gpui/src/add_bot_modal/templates.rs"
    web_rel = "app/apps/web/src"

    lock_path = target / lock_rel
    skill_root = target / skill_root_rel
    pub_path = target / pub_rel
    auto_path = target / auto_rel
    bots_path = target / bots_rel
    gpui_path = target / gpui_rel
    web_src = target / web_rel

    lock_data = None
    lock_entry = None
    if lock_path.is_file():
        try:
            lock_data = json.loads(lock_path.read_text(encoding="utf-8"))
            lock_entry = next(
                (s for s in lock_data.get("skills", []) if s.get("id") == SKILL_ID), None
            )
        except Exception:
            lock_data = None

    pub_text = pub_path.read_text(encoding="utf-8", errors="replace") if pub_path.is_file() else ""
    auto_text = auto_path.read_text(encoding="utf-8", errors="replace") if auto_path.is_file() else ""
    bots_text = bots_path.read_text(encoding="utf-8", errors="replace") if bots_path.is_file() else ""
    gpui_text = gpui_path.read_text(encoding="utf-8", errors="replace") if gpui_path.is_file() else ""
    web_present = web_has_gardener(web_src)

    any_surface = (
        (lock_entry is not None)
        or skill_root.is_dir()
        or (f"{SKILL_ID}@" in pub_text)
        or (SKILL_ID in auto_text)
        or (SKILL_ID in bots_text or "is_codebase_gardener_bot" in bots_text)
        or (SKILL_ID in gpui_text)
        or web_present
    )

    violations = []
    if not strict and not any_surface:
        print(json.dumps({"schemaVersion": "af-arch-check/1", "violations": violations}))
        return

    latest_ver = None
    if lock_entry is None:
        emit(
            violations,
            rule_id,
            lock_rel,
            1,
            "missing_lock_entry",
            f"missing '{SKILL_ID}' entry in {lock_rel}",
        )
    else:
        active = []
        for rel in lock_entry.get("releases", []):
            if rel.get("purged"):
                continue
            ver = rel.get("version", "")
            src_rel = rel.get("source", {}).get("path", "")
            src_dir = target / src_rel
            if not src_rel or not src_dir.is_dir():
                emit(
                    violations,
                    rule_id,
                    src_rel or lock_rel,
                    1,
                    f"missing_release_dir:{ver}",
                    f"{SKILL_ID}@{ver} source dir '{src_rel}' missing",
                )
                continue
            tree_entries = []
            for fentry in rel.get("files", []):
                frel = fentry.get("relPath", "")
                full_file = src_dir / frel
                rel_from_root = f"{src_rel}/{frel}"
                if full_file.is_symlink() or not full_file.is_file():
                    emit(
                        violations,
                        rule_id,
                        rel_from_root,
                        1,
                        f"missing_file:{ver}:{frel}",
                        f"locked file '{rel_from_root}' missing",
                    )
                    continue
                raw_bytes = full_file.read_bytes()
                actual_sha = sha256_hex(raw_bytes)
                actual_bytes = len(raw_bytes)
                tree_entries.append((frel, actual_bytes, actual_sha))
                if actual_bytes != fentry.get("bytes") or actual_sha != fentry.get("sha256"):
                    emit(
                        violations,
                        rule_id,
                        rel_from_root,
                        1,
                        f"digest_mismatch:{ver}:{frel}",
                        f"file_digest_mismatch for {SKILL_ID}@{ver} '{rel_from_root}'",
                    )
                if frel == "SKILL.md":
                    txt = raw_bytes.decode("utf-8", errors="replace")
                    if txt.startswith("---\n") and "\n---\n" in txt[4:]:
                        body_md = txt[4:].split("\n---\n", 1)[1].strip().encode("utf-8")
                        body_spec = rel.get("body", {})
                        if (
                            len(body_md) != body_spec.get("bytes")
                            or sha256_hex(body_md) != body_spec.get("sha256")
                        ):
                            emit(
                                violations,
                                rule_id,
                                rel_from_root,
                                1,
                                f"body_digest_mismatch:{ver}",
                                f"SKILL.md body digest mismatch for {SKILL_ID}@{ver}",
                            )
            if tree_entries and compute_desk_tree_v1(tree_entries) != rel.get("tree", {}).get("sha256"):
                emit(
                    violations,
                    rule_id,
                    lock_rel,
                    1,
                    f"tree_digest_mismatch:{ver}",
                    f"desk-tree-v1 digest mismatch for {SKILL_ID}@{ver}",
                )
            if not rel.get("revoked", False):
                active.append((parse_semver(ver), ver))
        if not active:
            emit(
                violations,
                rule_id,
                lock_rel,
                1,
                "no_active_release",
                f"no active non-revoked {SKILL_ID} release in {lock_rel}",
            )
        else:
            active.sort(key=lambda x: x[0])
            latest_ver = active[-1][1]

    if not pub_path.is_file():
        emit(violations, rule_id, pub_rel, 1, "missing_publish_config", f"missing {pub_rel}")
    else:
        try:
            pub = json.loads(pub_text)
            rels = pub.get("releases", [])
            pinned = [r for r in rels if isinstance(r, str) and r.startswith(f"{SKILL_ID}@")]
            if latest_ver is not None:
                expected = f"{SKILL_ID}@{latest_ver}"
                if expected not in pinned:
                    emit(
                        violations,
                        rule_id,
                        pub_rel,
                        1,
                        "missing_mcp_publish",
                        f"{pub_rel} must pin '{expected}' (found {pinned})",
                    )
            elif not pinned:
                emit(
                    violations,
                    rule_id,
                    pub_rel,
                    1,
                    "missing_mcp_publish",
                    f"{pub_rel} is missing '{SKILL_ID}@<ver>'",
                )
        except Exception as exc:
            emit(violations, rule_id, pub_rel, 1, "invalid_publish_config", f"invalid JSON in {pub_rel}: {exc}")

    if not auto_path.is_file() or not re.search(rf'id:\s*"{SKILL_ID}"', auto_text):
        emit(
            violations,
            rule_id,
            auto_rel,
            1,
            "missing_auto_resolve",
            f"{auto_rel} is missing SkillAffinity for '{SKILL_ID}'",
        )

    has_bots_fn = "is_codebase_gardener_bot" in bots_text
    has_bots_skill = f'"{SKILL_ID}"' in bots_text
    if not bots_path.is_file() or not (has_bots_fn and has_bots_skill):
        emit(
            violations,
            rule_id,
            bots_rel,
            1,
            "missing_bots_platform_autopin",
            f"{bots_rel} is missing is_codebase_gardener_bot / '{SKILL_ID}' default_skill_spec_for_bot wiring",
        )

    has_gpui_presets = "BOT_QUICK_PRESETS" in gpui_text
    has_gpui_gardener = f'"{SKILL_ID}"' in gpui_text
    if not gpui_path.is_file() or not (has_gpui_presets and has_gpui_gardener):
        emit(
            violations,
            rule_id,
            gpui_rel,
            1,
            "missing_gpui_quick_preset",
            f"{gpui_rel} BOT_QUICK_PRESETS is missing '{SKILL_ID}'",
        )

    if not web_present:
        emit(
            violations,
            rule_id,
            web_rel,
            1,
            "missing_web_preset",
            f"{web_rel} is missing '{SKILL_ID}' / '{ALT_ID}' preset or i18n wiring",
        )

    print(json.dumps({"schemaVersion": "af-arch-check/1", "violations": violations}))


if __name__ == "__main__":
    main()
PYEOF
