#!/usr/bin/env bash
set -euo pipefail
umask 0022

SS_FILE=""
NFT_FILE=""
ALLOW_STOPPED=0

while [ "$#" -gt 0 ]; do
  case "$1" in
    --ss-file)
      shift
      SS_FILE="${1:-}"
      [ -n "$SS_FILE" ] || { echo "check-sockets.sh: --ss-file requires a path" >&2; exit 2; }
      ;;
    --nft-file)
      shift
      NFT_FILE="${1:-}"
      [ -n "$NFT_FILE" ] || { echo "check-sockets.sh: --nft-file requires a path" >&2; exit 2; }
      ;;
    --allow-stopped)
      ALLOW_STOPPED=1
      ;;
    *)
      echo "Usage: check-sockets.sh [--ss-file <path>] [--nft-file <path>] [--allow-stopped]" >&2
      exit 2
      ;;
  esac
  shift
done

TMP_SS=""
TMP_NFT=""
cleanup() {
  if [ -n "$TMP_SS" ]; then
    rm -f "$TMP_SS"
  fi
  if [ -n "$TMP_NFT" ]; then
    rm -f "$TMP_NFT"
  fi
}
trap cleanup EXIT

if [ -z "$SS_FILE" ]; then
  TMP_SS=$(mktemp)
  ss -H -tulnp > "$TMP_SS"
  SS_FILE="$TMP_SS"
fi

if [ -z "$NFT_FILE" ]; then
  TMP_NFT=$(mktemp)
  if ! nft list table inet afdesk_filter > "$TMP_NFT" 2>/dev/null; then
    echo "FAIL: nftables table inet afdesk_filter is missing" >&2
    exit 1
  fi
  NFT_FILE="$TMP_NFT"
fi

PEER_URLS=""
if [ -n "$TMP_SS" ] && command -v tailscale >/dev/null 2>&1; then
  PEER_URLS=$(tailscale status --json | jq -r '.Self.PeerAPIURL[]?')
fi

python3 - "$SS_FILE" "$NFT_FILE" "$ALLOW_STOPPED" "$PEER_URLS" <<'PY'
import ipaddress
import re
import sys

ss_path, nft_path, allow_stopped_raw, peer_urls = sys.argv[1:5]
peer_endpoints = set(peer_urls.splitlines())
allow_stopped = allow_stopped_raw == "1"

with open(nft_path, "r", encoding="utf-8") as fh:
    nft_text = fh.read()

errors = []

if "table inet afdesk_filter" not in nft_text:
    errors.append("firewall: missing 'table inet afdesk_filter'")
if not re.search(r"chain\s+input\s*\{[^}]*policy\s+drop\s*;", nft_text, re.S):
    errors.append("firewall: input chain does not have 'policy drop;'")
if not re.search(r'iifname\s+"lo"\s+accept', nft_text):
    errors.append("firewall: missing loopback accept rule")
if not re.search(r'iifname\s+"tailscale0"\s+tcp\s+dport\s+22\s+accept', nft_text):
    errors.append("firewall: missing tailscale0 tcp/22 accept rule")
for line in nft_text.splitlines():
    stripped = line.strip()
    if stripped.startswith("#"):
        continue
    if re.match(r"^tcp\s+dport\s+22\s+accept\b", stripped):
        errors.append(f"firewall: unrestricted tcp/22 accept rule: {stripped}")

TAILNET_V4 = ipaddress.ip_network("100.64.0.0/10")
TAILNET_V6 = ipaddress.ip_network("fd7a:115c:a1e0::/48")

def split_addr_port(raw):
    raw = raw.strip()
    raw = raw.replace("%tailscale0:", ":")
    if raw.startswith("["):
        end = raw.rfind("]:")
        if end == -1:
            return raw, ""
        addr = raw[1:end]
        port = raw[end + 2:]
    else:
        if ":" not in raw:
            return raw, ""
        addr, port = raw.rsplit(":", 1)
    if "%" in addr:
        addr = addr.split("%", 1)[0]
    return addr, port

def is_loopback(addr):
    if addr in ("127.0.0.1", "::1", "127.0.0.53", "127.0.0.54"):
        return True
    try:
        return ipaddress.ip_address(addr).is_loopback
    except ValueError:
        return False

def is_tailnet(addr):
    try:
        ip = ipaddress.ip_address(addr)
        return ip in TAILNET_V4 or ip in TAILNET_V6
    except ValueError:
        return False

def extract_procs(line):
    return set(re.findall(r'"([^"]+)"', line))

seen_main_4317 = False
seen_attach_4327 = False

with open(ss_path, "r", encoding="utf-8") as fh:
    for raw_line in fh:
        line = raw_line.strip()
        if not line:
            continue
        parts = line.split()
        if len(parts) < 5:
            continue
        proto = parts[0].lower()
        state = parts[1].upper()
        local = parts[4]
        if proto.startswith("tcp") and state != "LISTEN":
            continue
        addr, port = split_addr_port(local)
        procs = extract_procs(line)

        if proto.startswith("tcp"):
            if addr == "127.0.0.1" and port == "4317":
                seen_main_4317 = True
                continue
            if addr == "127.0.0.1" and port == "4327":
                seen_attach_4327 = True
                continue
            if is_loopback(addr):
                continue
            if addr in ("0.0.0.0", "::", "*") and port == "22":
                if procs and not (procs & {"sshd", "systemd"}):
                    errors.append(f"unexpected process on port 22: {line}")
                continue
            if is_tailnet(addr) and procs == {"tailscaled"} and "%tailscale0:" in local:
                host = f"[{addr}]" if ":" in addr else addr
                if f"http://{host}:{port}" in peer_endpoints:
                    continue
            if is_tailnet(addr) and port == "443":
                if procs and "tailscaled" not in procs:
                    errors.append(f"unexpected process on tailnet :443: {line}")
                continue
            errors.append(f"disallowed TCP listener (violates §3.6): {line}")
        elif proto.startswith("udp"):
            if is_loopback(addr):
                continue
            if procs and (procs <= {"tailscaled"} or (port == "68" and procs <= {"systemd-networkd", "systemd-network", "dhclient"})):
                continue
            if not procs and port == "41641":
                continue
            errors.append(f"disallowed UDP listener (violates §3.6): {line}")

if not allow_stopped:
    if not seen_main_4317:
        errors.append("missing required Nara main listener on 127.0.0.1:4317")
    if not seen_attach_4327:
        errors.append("missing required Nara ssh-attach listener on 127.0.0.1:4327")

if errors:
    for err in errors:
        print(f"FAIL: {err}", file=sys.stderr)
    sys.exit(1)

print("check-sockets.sh: PASS (sockets and firewall match §3.6)")
PY
