#!/usr/bin/env bash
set -euo pipefail
umask 0022

PROJECT="${GCP_PROJECT:-}"
NETWORK="default"
NETWORK_TAG="afdesk-vm"
RULE_NAME="afdesk-deny-all-ingress"
RULE_NAME_EXPLICIT=0
PRIORITY="100"
INCLUDE_IPV6=0
CHECK_ONLY=0
FIREWALL_JSON=""
JSON_OUT=0
DRY_RUN=0

usage() {
  cat >&2 <<'EOF'
Usage:
  firewall-zero-ingress.sh [--project <gcp-project>] [--network <default>]
                           [--tag <afdesk-vm>] [--rule-name <afdesk-deny-all-ingress>]
                           [--priority <100>] [--include-ipv6] [--dry-run]
  firewall-zero-ingress.sh --check [--project <gcp-project>] [--network <default>]
                           [--tag <afdesk-vm>] [--include-ipv6] [--firewall-json <file>] [--json]
EOF
  exit 2
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --project)       shift; PROJECT="${1:-}"; [ -n "$PROJECT" ] || usage ;;
    --network)       shift; NETWORK="${1:-}"; [ -n "$NETWORK" ] || usage ;;
    --tag)           shift; NETWORK_TAG="${1:-}"; [ -n "$NETWORK_TAG" ] || usage ;;
    --rule-name)     shift; RULE_NAME="${1:-}"; RULE_NAME_EXPLICIT=1; [ -n "$RULE_NAME" ] || usage ;;
    --priority)      shift; PRIORITY="${1:-}"; [ -n "$PRIORITY" ] || usage ;;
    --include-ipv6)  INCLUDE_IPV6=1 ;;
    --check)         CHECK_ONLY=1 ;;
    --firewall-json) shift; FIREWALL_JSON="${1:-}"; [ -n "$FIREWALL_JSON" ] || usage ;;
    --json)          JSON_OUT=1 ;;
    --dry-run)       DRY_RUN=1 ;;
    -h|--help)       usage ;;
    *)               usage ;;
  esac
  shift
done

if [ "${USER:-}" = "afdesk" ] && [ "$CHECK_ONLY" -eq 0 ]; then
  echo "FAIL: firewall-zero-ingress.sh apply mode must run from operator workstation, never as afdesk on the VM" >&2
  exit 1
fi

validate_gcp_name() {
  local label="$1"
  local value="$2"
  if ! printf '%s' "$value" | grep -Eq '^[a-z]([-a-z0-9]{0,61}[a-z0-9])?$'; then
    echo "FAIL: invalid ${label} '${value}'" >&2
    exit 2
  fi
}

validate_gcp_name "network" "$NETWORK"
validate_gcp_name "tag" "$NETWORK_TAG"
if [ "$NETWORK_TAG" != "afdesk-vm" ] && [ "$RULE_NAME_EXPLICIT" -eq 0 ]; then
  if command -v sha256sum >/dev/null 2>&1; then
    RULE_HASH=$(printf '%s' "$NETWORK_TAG" | sha256sum | cut -c1-8)
  else
    RULE_HASH=$(printf '%s' "$NETWORK_TAG" | shasum -a 256 | cut -c1-8)
  fi
  RULE_SHORT=$(printf '%s' "$NETWORK_TAG" | cut -c1-35 | sed -E 's/-+$//')
  RULE_NAME="afdesk-deny-${RULE_SHORT}-${RULE_HASH}"
fi
validate_gcp_name "rule-name" "$RULE_NAME"

if ! printf '%s' "$PRIORITY" | grep -Eq '^[0-9]+$' || [ "$PRIORITY" -gt 65535 ]; then
  echo "FAIL: --priority must be 0..65535 (got '${PRIORITY}')" >&2
  exit 2
fi

resolve_project() {
  if [ -n "$PROJECT" ]; then
    return 0
  fi
  if [ "$DRY_RUN" -eq 1 ]; then
    PROJECT="REPLACE_GCP_PROJECT"
    return 0
  fi
  if ! command -v gcloud >/dev/null 2>&1; then
    echo "FAIL: gcloud CLI not found" >&2
    exit 1
  fi
  PROJECT=$(gcloud config get-value project 2>/dev/null || true)
  if [ -z "$PROJECT" ] || [ "$PROJECT" = "(unset)" ]; then
    echo "FAIL: --project is required (or set gcloud default project)" >&2
    exit 2
  fi
}

TMP_JSON=""
cleanup() {
  if [ -n "$TMP_JSON" ]; then
    rm -f "$TMP_JSON"
  fi
}
trap cleanup EXIT

audit_firewall_json() {
  local json_file="$1"
  python3 - "$json_file" "$NETWORK" "$NETWORK_TAG" "$INCLUDE_IPV6" "$JSON_OUT" <<'PY'
import json
import sys

path, network, tag, include_ipv6_raw, json_out_raw = sys.argv[1:6]
include_ipv6 = include_ipv6_raw == "1"
json_out = json_out_raw == "1"

with open(path, "r", encoding="utf-8") as fh:
    rules = json.load(fh)

if not isinstance(rules, list):
    print("FAIL: firewall JSON must be a list of rule objects", file=sys.stderr)
    sys.exit(2)

def matches_network(rule):
    net = rule.get("network", "")
    return not net or net == network or net.endswith(f"/{network}")

enabled_ingress = [
    r for r in rules
    if matches_network(r)
    and r.get("direction") == "INGRESS"
    and r.get("disabled") is not True
]

deny_v4_rules = []
deny_v6_rules = []
for r in enabled_ingress:
    if tag not in (r.get("targetTags") or []):
        continue
    denied = r.get("denied") or []
    sources = r.get("sourceRanges") or []
    if not any(d.get("IPProtocol") == "all" for d in denied):
        continue
    if "0.0.0.0/0" in sources:
        deny_v4_rules.append(r)
    if "::/0" in sources:
        deny_v6_rules.append(r)

explicit_tag_allows = [
    r.get("name", "<unnamed>")
    for r in enabled_ingress
    if r.get("allowed") and tag in (r.get("targetTags") or [])
]

min_deny_v4_priority = min((int(r.get("priority", 1000)) for r in deny_v4_rules), default=None)
min_deny_v6_priority = min((int(r.get("priority", 1000)) for r in deny_v6_rules), default=None)
unshadowed_wide_allows = []
shadowed_wide_allows = []

for r in enabled_ingress:
    if not r.get("allowed"):
        continue
    if (r.get("targetTags") or []) or (r.get("targetServiceAccounts") or []):
        continue
    prio = int(r.get("priority", 1000))
    name = r.get("name", "<unnamed>")
    sources = r.get("sourceRanges") or []
    has_v6 = any(":" in str(s) for s in sources)
    has_v4 = not sources or any(":" not in str(s) for s in sources)
    blocked_v4 = (not has_v4) or (min_deny_v4_priority is not None and prio > min_deny_v4_priority)
    blocked_v6 = (not has_v6) or (not include_ipv6) or (min_deny_v6_priority is not None and prio > min_deny_v6_priority)
    if blocked_v4 and blocked_v6:
        shadowed_wide_allows.append(f"{name}@priority={prio}")
    else:
        unshadowed_wide_allows.append(f"{name}@priority={prio}")

errors = []
if min_deny_v4_priority is None:
    errors.append(f"missing enabled DENY INGRESS all 0.0.0.0/0 rule targeting tag '{tag}'")
if include_ipv6 and min_deny_v6_priority is None:
    errors.append(f"missing enabled DENY INGRESS all ::/0 rule targeting tag '{tag}'")
if explicit_tag_allows:
    errors.append(f"enabled ALLOW INGRESS rules target tag '{tag}': {', '.join(explicit_tag_allows)}")
if unshadowed_wide_allows:
    errors.append(
        "unshadowed network-wide ALLOW INGRESS rules beat or lack tag deny: "
        + ", ".join(unshadowed_wide_allows)
    )

ok = len(errors) == 0
report = {
    "ok": ok,
    "network": network,
    "tag": tag,
    "includeIpv6": include_ipv6,
    "denyRuleCount": len(deny_v4_rules),
    "denyV6RuleCount": len(deny_v6_rules),
    "minDenyPriority": min_deny_v4_priority,
    "minDenyV6Priority": min_deny_v6_priority,
    "explicitTagAllowRules": explicit_tag_allows,
    "unshadowedWideAllowRules": unshadowed_wide_allows,
    "shadowedWideAllowRules": shadowed_wide_allows,
    "errors": errors,
}

if json_out:
    print(json.dumps(report, sort_keys=True))
else:
    if ok:
        print(
            f"OK: zero public ingress enforced on tag={tag} network={network} "
            f"(denyPriority={min_deny_v4_priority}, denyV6Priority={min_deny_v6_priority}, shadowedWide={len(shadowed_wide_allows)})"
        )
    else:
        for err in errors:
            print(f"FAIL: {err}", file=sys.stderr)

sys.exit(0 if ok else 1)
PY
}

if [ "$CHECK_ONLY" -eq 1 ]; then
  if [ -z "$FIREWALL_JSON" ]; then
    resolve_project
    if ! command -v gcloud >/dev/null 2>&1; then
      echo "FAIL: gcloud CLI not found (pass --firewall-json for offline audit)" >&2
      exit 1
    fi
    TMP_JSON=$(mktemp)
    gcloud compute firewall-rules list \
      --project="$PROJECT" \
      --filter="network~/${NETWORK}$" \
      --format=json > "$TMP_JSON"
    FIREWALL_JSON="$TMP_JSON"
  fi
  if [ ! -f "$FIREWALL_JSON" ]; then
    echo "FAIL: firewall JSON file not found: $FIREWALL_JSON" >&2
    exit 1
  fi
  audit_firewall_json "$FIREWALL_JSON"
  exit 0
fi

resolve_project

CREATE_V4_ARGS=(
  gcloud compute firewall-rules create "$RULE_NAME"
  --project="$PROJECT"
  --network="$NETWORK"
  --direction=INGRESS
  --action=DENY
  --rules=all
  --source-ranges=0.0.0.0/0
  --target-tags="$NETWORK_TAG"
  --priority="$PRIORITY"
  --description="Nara zero public ingress (Tailscale only)"
)

CREATE_V6_ARGS=(
  gcloud compute firewall-rules create "${RULE_NAME}-v6"
  --project="$PROJECT"
  --network="$NETWORK"
  --direction=INGRESS
  --action=DENY
  --rules=all
  --source-ranges=::/0
  --target-tags="$NETWORK_TAG"
  --priority="$PRIORITY"
  --description="Nara zero public IPv6 ingress (Tailscale only)"
)

if [ "$DRY_RUN" -eq 1 ]; then
  echo "[dry-run] Enforce 0 inbound public IPv4 rules on tag '${NETWORK_TAG}' (Tailscale UDP 41641/outbound only):"
  printf '%q ' "${CREATE_V4_ARGS[@]}"
  printf '\n'
  if [ "$INCLUDE_IPV6" -eq 1 ]; then
    echo "[dry-run] Enforce 0 inbound public IPv6 rules on tag '${NETWORK_TAG}':"
    printf '%q ' "${CREATE_V6_ARGS[@]}"
    printf '\n'
  fi
  exit 0
fi

if ! command -v gcloud >/dev/null 2>&1; then
  echo "FAIL: gcloud CLI not found" >&2
  exit 1
fi

apply_deny_rule() {
  local name="$1"
  local src_range="$2"
  local desc="$3"
  if gcloud compute firewall-rules describe "$name" --project="$PROJECT" >/dev/null 2>&1; then
    gcloud compute firewall-rules update "$name" \
      --project="$PROJECT" \
      --rules=all \
      --source-ranges="$src_range" \
      --target-tags="$NETWORK_TAG" \
      --priority="$PRIORITY" \
      --no-disabled \
      --description="$desc"
  else
    gcloud compute firewall-rules create "$name" \
      --project="$PROJECT" \
      --network="$NETWORK" \
      --direction=INGRESS \
      --action=DENY \
      --rules=all \
      --source-ranges="$src_range" \
      --target-tags="$NETWORK_TAG" \
      --priority="$PRIORITY" \
      --description="$desc"
  fi
}

apply_deny_rule "$RULE_NAME" "0.0.0.0/0" "Nara zero public ingress (Tailscale only)"
if [ "$INCLUDE_IPV6" -eq 1 ]; then
  apply_deny_rule "${RULE_NAME}-v6" "::/0" "Nara zero public IPv6 ingress (Tailscale only)"
fi

TMP_JSON=$(mktemp)
gcloud compute firewall-rules list \
  --project="$PROJECT" \
  --filter="network~/${NETWORK}$" \
  --format=json > "$TMP_JSON"
audit_firewall_json "$TMP_JSON"
