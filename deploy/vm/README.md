# Nara Headless VM Deployment (`deploy/vm/`)

Provisioning, host-mode guard, systemd units, firewall, SSH key policies, and verification scripts for running Nara on a single Linux arm64 VM (Lima rehearsal or AWS Seoul EC2 Ubuntu 24.04).

Spec reference: `design/SPEC/notes/cloud-desk-final.md` (§3.3, §3.4, §3.6, §5.2, §6.3, §7.1–7.4, §11.2 CD-2).

Non-GCP host expansion (bare-metal Linux, AWS EC2, Mac Mini), 6-month history retention, and GCP Seoul operational tips: [`NON-GCP-HOSTS.md`](NON-GCP-HOSTS.md).

## Layout & Volume Separation (§7.1)

| Volume | Paths | Notes |
|---|---|---|
| Root volume | `/home/afdesk` (`~/.config/systemd/user/afdesk-root.service`), `/etc/afdesk/git-credential` (`afdesk:afdesk 0400`), `/var/lib/afdesk/binding.json`, `/var/lib/afdesk/profiles` (`afdesk:afdesk 0700`), `/var/lib/afdesk/agy-gated` (`afdesk:afdesk 0700`), `/etc/ssh/authorized_keys.d/afdesk`, `/etc/systemd/`, `/var/lib/tailscale` | Excluded from `/data` snapshots so restored volumes cannot reintroduce old SSH keys, units, or credentials. `/home/afdesk/.agentflow-desk/profiles` and `/home/afdesk/.agentflow-desk/agy-gated` are bind-mounted from `/var/lib/afdesk/{profiles,agy-gated}` (`0700`, with private mount propagation on `/home/afdesk/.agentflow-desk`) so N-account CLI credentials never enter `/data` snapshots. |
| Data volume (`/data`) | `/data/repos`, `/data/af-state`, `/data/desk-home` | Bind-mounted onto `/home/afdesk/.local/state/agent-flow` and `/home/afdesk/.agentflow-desk` by `afdesk-boot-guard.service` (with `/home/afdesk/.agentflow-desk/profiles` and `/home/afdesk/.agentflow-desk/agy-gated` overlaid from root-volume `/var/lib/afdesk/{profiles,agy-gated}`). |

- **Custom `profileDir` boundary:** Only the default `/home/afdesk/.agentflow-desk/profiles` and `/home/afdesk/.agentflow-desk/agy-gated` directories are root-volume bound. Never configure a custom `profileDir` under `/data`, because paths outside those two mountpoints remain inside `/data` snapshots.
- **Upgrading an existing VM with legacy `/data` credentials:** `afdesk-hostctl` refuses to mount over non-empty `/data/desk-home/profiles` or `/data/desk-home/agy-gated`. Stop `afdesk-server.service`, move existing files from `/data/desk-home/{profiles,agy-gated}` into `/var/lib/afdesk/{profiles,agy-gated}` (`afdesk:afdesk 0700`), confirm the `/data/desk-home/{profiles,agy-gated}` directories are empty, re-run `sudo /opt/afdesk/provision.sh`, and revoke/re-login any OAuth tokens that may still reside in prior 28-day `/data` snapshots.

No `AGENT_FLOW_STATE_ROOT` or `XDG_STATE_HOME` environment variables are set anywhere; SSH sessions, user timers, and `afdesk-server.service` all resolve `/home/afdesk/.local/state/agent-flow`.

## Version Pinning (`versions.env`)

`versions.env` pins exact 40-character commits for `agentflow-core` (`AF_CORE_SHA`) and `app-qa` (`APP_QA_SHA`). Never use `"latest"`.

## Provisioning & Verification

```bash
# First-time provisioning (creates user, linger, umask 0022, units, firewall, sshd, initial binding.json):
sudo /opt/afdesk/provision.sh --init-binding

# On GCP VMs only, pass --gcp-iap-ssh so temporary IAP SSH is permitted inside the guest:
sudo /opt/afdesk/provision.sh --gcp-iap-ssh --init-binding

# Idempotent re-run (preserves existing authorized_keys, git-credential, binding.json):
sudo /opt/afdesk/provision.sh

# Read-only verification:
sudo /opt/afdesk/provision.sh --check
sudo /opt/afdesk/check-scope.sh
sudo /opt/afdesk/check-sockets.sh
sudo /opt/afdesk/check-state-root.sh
```

Local offline static & functional contract test suite:

```bash
bash deploy/vm/test-static.sh
```

## Host Modes & `afdesk-hostctl` (§7.4)

`afdesk-boot-guard.service` (system unit, `Before=user@<uid>.service`, required via `user@<uid>.service.d/afdesk-boot-guard.conf`) mounts `/data` **read-only first** and compares `/etc/machine-id` + `lsblk SERIAL` of the `/data` block device against `/var/lib/afdesk/binding.json`.

| Mode (`/run/afdesk/mode`) | `/run/afdesk/start-ok` | `/data` | User units | Transition |
|---|---|---|---|---|
| `boot-hold` | Present | `rw` | Started (reduced startup path) | Boot default on valid binding; `sudo -n /usr/local/sbin/afdesk-hostctl resume` transitions to `normal`. |
| `normal` | Present | `rw` | Started (full path) | After operator resume. |
| `quarantine` | Absent | `ro` | Blocked (`ConditionPathExists`) | Missing/unreadable binding, empty `lsblk SERIAL`, or binding mismatch. Runs `tailscale serve reset`. |
| `adopting` | Absent | `rw` | Blocked | `adopt-begin --original-retired <id>` -> `af hold --global --pause` -> `af-desk-host host adopt --commit` (`adopt-commit` writes new binding and enters `boot-hold`, never `normal`). |

`/etc/sudoers.d/afdesk-hostctl` grants `afdesk` passwordless sudo **only** for `/usr/local/sbin/afdesk-hostctl` (`status`, `resume`, `adopt-begin`, `adopt-commit`) with `env_reset` and `!env_keep`. `deploy`, `rollback`, and `deploy-recover` are root-only and must stay out of sudoers: agents run as `afdesk`.

## Server Releases: `deploy`, `rollback`, `deploy-recover` (`CONTRACTS.md` §23.1)

| Path | Content |
|---|---|
| `/opt/afdesk/releases/<version>-<sha8>/` | One release: `af-desk-server`, `af-desk-host`, `drizzle/`, `release.json`. Never deleted automatically. |
| `/opt/afdesk/current` | Link to the selected release. `/usr/local/bin/af-desk-server` and `/usr/local/bin/af-desk-host` link through it. |
| `/var/lib/afdesk/deploy/record.json` | The last deploy: phase, result, reason, and the release to return to. |
| `/var/lib/afdesk/deploy/server-hold` | While it exists, `afdesk-server.service` does not start. Other units keep running. |
| `/data/deploy-backups/<deploy id>.db` | Database copy made before the new release starts. It holds secrets (`0600`). |

```bash
sudo afdesk-hostctl deploy --release <bundle.tar.gz> --sha256 <value>
sudo afdesk-hostctl rollback
sudo afdesk-hostctl rollback --restore-db
sudo afdesk-hostctl deploy-recover
sudo afdesk-hostctl status --json
```

| Exit code | Meaning |
|---|---|
| `0` | The requested release is selected. |
| `1` | Refused or cancelled. The selected release did not change. |
| `2` | Usage error. |
| `3` | The new release failed. The previous release is selected again. |
| `4` | Halted. The server stays stopped until a person chooses. |

- `deploy` refuses to start while a run is unfinished, while the host mode is not `normal`, or when the new release does not know a migration that is already in the database.
- The new release is confirmed only after `/readyz`, the version, the process, and the port agree three times in a row within 120 seconds.
- The return is automatic only when both releases have the same migrations **and** the database schema did not change. Otherwise the deploy halts, because the previous release may not read the new database.
- From a halt, deploy a fixed release, or run `rollback --restore-db`. **`--restore-db` discards everything written after the backup.** The restored host starts in `boot-hold`: check it, then run `resume`.
- After a release is confirmed, its backup is gone and `--restore-db` is refused. Use `RESTORE-DRILL.md` for older data.
- The deploy unit calls `deploy-recover --only <deploy id>` when it ends. It touches only the deploy that this unit started, so a refused command changes nothing. Run `deploy-recover` without arguments by hand.
- Running turns are cut off by a deploy, like in any restart. No mobile notification is sent while the server is down.

**First switch of an existing VM.** `deploy` answers `layout_not_initialized` until `provision.sh` has moved the installed server into a first release. With zero active runs, run `provision.sh`: it stops the server, moves the files, and starts the server from the new path. It refuses when a run is active. If the server is not running, pass `--server-version <version>`, because the version cannot be read. The first release has no known commit, so the first `deploy` cannot tell whether the bundle is newer. Check that yourself.

## Systemd Units & Safe Deployment Rule (§6.3)

- System unit: `afdesk-boot-guard.service` + drop-in `user@<uid>.service.d/afdesk-boot-guard.conf`.
- User units (under `afdesk`'s lingering user manager, all gated by `ConditionPathExists=/run/afdesk/start-ok` and `UMask=0022`):
  - `afdesk-root.service` (installed by `af scope init --delegate` into `~/.config/systemd/user/`)
  - `afdesk-server.service` (pure-Rust `af-desk-server` embeds the runner hub; `/opt/afdesk/current/af-desk-server --port 4317 --home /home/afdesk/.agentflow-desk --headless-host --host-mode-file /run/afdesk/mode --attach-port 4327 --resume-cmd "/usr/bin/sudo -n /usr/local/sbin/afdesk-hostctl resume" --migrations-dir /opt/afdesk/current/drizzle`, `ConditionPathExists=!/var/lib/afdesk/deploy/server-hold`, `AFDESK_HEADLESS_HOST=1`, `AFDESK_TAILSCALE_MOBILE=1`, `CODEDEN_GIT_CREDENTIAL_FILE=/etc/afdesk/git-credential`)
  - `afdesk-reconcile-all.timer` (`OnBootSec=30s`, `OnUnitActiveSec=10s`, `AccuracySec=1s`) + `afdesk-reconcile-all.service` (`af reconcile --all --timeout 5`)

**Unit update safety rule:** Never reload or replace systemd units (`daemon-reload`, user manager restart, or `afdesk-root.service` restart) while unfinished runs exist. Check `af status --all --board` and wait until active runs == 0 before applying unit changes, because restarting `afdesk-root.service` terminates all worker cgroups (`KillMode=control-group`).

## SSH Keys & Firewall (§3.3, §3.6)

- `/etc/ssh/sshd_config.d/99-afdesk.conf` enforces `AuthorizedKeysFile /etc/ssh/authorized_keys.d/%u` for `afdesk` (ignoring `/home/afdesk/.ssh/authorized_keys`), disables password/keyboard-interactive/root auth, and disables `AcceptEnv`.
- Populate `/etc/ssh/authorized_keys.d/afdesk` (`root:root 0644`) from `ssh/authorized_keys.template` with separate desktop-attach (`restrict,port-forwarding,permitopen="127.0.0.1:4327",command="/usr/local/bin/af-desk-host session issue --scope desktop:attach --json"`) and operator CLI keys.
- `firewall/nftables-afdesk.conf` drops all inbound traffic except `lo`, `established,related`, `tailscale0` TCP 22/443, and WireGuard UDP 41641. EC2 Security Group must have **0 inbound rules**. For GCP VMs, `provision.sh --gcp-iap-ssh` adds guest rule `ip saddr 35.235.240.0/20 tcp dport 22 accept`, which stays blocked by the VPC priority-`100` `DENY` except during the temporary priority-`90` rule opened by `cloud-host.sh up`/`deploy`. Existing GCP VMs migrate once over Tailscale by copying the full `deploy/vm` directory into `/opt/afdesk` and running `sudo /opt/afdesk/provision.sh --gcp-iap-ssh` (see [`gcp/README.md`](gcp/README.md)).
- Apply `tailnet-acl.hujson` in Tailscale Admin Console: owner -> `tag:afdesk-vm:22,443`, `tag:qa-node` -> `tag:afdesk-vm:443` only, `tag:afdesk-vm` -> none.

## PF-0 Operational Findings

1. **Ubuntu 24.04 `umask 0002`:** Ubuntu defaults to `USERGROUPS_ENAB yes` (`umask 0002`), causing `af project add` to create `.git/agent-flow` as `0775`, which `af start` rejects. `provision.sh` sets `UMASK 022` + `USERGROUPS_ENAB no` in `/etc/login.defs`, `/etc/profile.d/99-afdesk-umask.sh`, and `UMask=0022` in every systemd unit.
2. **Lima `vmType: vz` empty `lsblk SERIAL`:** Lima 2.2.0 `vmType: vz` leaves `lsblk SERIAL` empty on virtio-blk disks. §7.4 strictly requires empty serial -> `quarantine` and is never weakened. `lima.yaml` therefore uses `vmType: qemu` (requires `qemu-system-aarch64` on macOS: `brew install qemu`) so `lsblk SERIAL` matches EC2 NVMe EBS behavior.

## Disaster Recovery Backups & Restore Drill (BK-1)

- Encrypted `/data` EBS snapshot lifecycle policy: `aws/dlm-snapshot-policy.json` (daily 7 + weekly 4) and `aws/dlm-iam-policy.json` (zero AWS credentials on the VM).
- Check RPO (`<= 24h`) from operator workstation: `deploy/vm/backup-status.sh --region ap-northeast-2`.
- Restore or roll back `/data` volume and run EV-3 drill: `deploy/vm/restore-volume.sh` and `RESTORE-DRILL.md`.
- Offline BK-1 contract test suite: `bash deploy/vm/test-bk1.sh`.

## GCP Compute Engine (`asia-northeast3` Seoul)

Reuses `provision.sh`, `afdesk-hostctl`, `systemd/*`, and `firewall/nftables-afdesk.conf` on Ubuntu 24.04 in `asia-northeast3` (see [`gcp/README.md`](gcp/README.md) for the full runbook):

- Provisioning & zero-ingress VPC lockdown (run from operator workstation):
  - `deploy/vm/gcp/firewall-zero-ingress.sh` (priority-100 `DENY` `INGRESS` `all` on `afdesk-vm`, `--check` audit, `--dry-run`)
  - `deploy/vm/gcp/create-vm.sh` (Ubuntu 24.04 in `asia-northeast3-a`, `device-name=afdesk-data`, `--no-service-account --no-scopes`, `--dry-run`)
- Encrypted `/data` snapshots & EV-3 restore drill (zero GCP credentials on VM):
  - `deploy/vm/gcp/snapshot-schedule.sh` (one GCE schedule for `/data` only, daily snapshots retained for 28 days)
  - `deploy/vm/gcp/backup-status.sh` (operator RPO `<= 24h` check + `--check-vm-no-gcp-creds --check-metadata`)
  - `deploy/vm/gcp/restore-volume.sh` (`new-instance` and `same-instance-rollback` snapshot-to-disk drills)
- **Google Developer Program credit guidance:** Configure billing budget alerts before creating resources, default to `e2-standard-4` (or `e2-standard-2` for initial tests) + `pd-balanced` (`30GB` boot + `100GB` `/data` with `auto-delete=no`), and stop the VM when idle while keeping `/data` intact.
- **UD2 API-key auth checklist:** Remote VM workers must use provider API keys (`ANTHROPIC_API_KEY`, OpenAI API key) with spending caps; never copy Mac subscription login files (`~/.claude*`, `~/.codex/auth.json`) onto the VM, and keep all VM secrets on the root volume outside `/data` snapshots.
- Offline GCP static + mocked-`gcloud` test suite: `sh deploy/vm/test-gcp.sh`.

## Personal Assistant Dedicated Server Operations (`PA19`, `#2017`)

Single-owner dedicated Linux VM deployment for always-on personal assistant scheduled reads, pause, and recovery. Multi-tenant shared hosting is prohibited.

### Deployment Prerequisites

- **Single active automation host**: Only one host (either the owner's Mac OR this dedicated Linux VM) may hold the active personal automation lease at a time. Never run the same scheduled read concurrently on both hosts.
- **OS keystore & zero plaintext fallback**: Provision an unlocked OS-protected keystore (Linux Secret Service over D-Bus). Never copy Mac Keychain items or Mac credential files onto the VM, and never set `AFDESK_VAULT_KEY` as a plaintext environment fallback (`plaintext_env_fallback_forbidden`). On headless Linux hosts without an unlocked Secret Service keyring, persisted credentials and scheduled reads fail closed (`keystore_unavailable` / `keystore_locked`) while status inspection and local revocation remain available.
- **Headless Chrome (optional, feature-scoped)**: Required only if `web.read` or `web.handoff` is enabled. When Chrome is missing (`chrome_missing`), only `personal_assist.web_read` and `personal_assist.web_handoff` fail closed while connector reads remain available.
- **Bind scope & storage permissions**: Server binds strictly to loopback (`127.0.0.1` / `::1`, reachable only via `tailscale0` TCP 443/22). `/data` must be non-world-writable (`0700`/`0750`) with at least 256 MiB free for scheduled reads (and >= 2 GiB free for QA artifact uploads).

### Always-On Cost Items

| Item | Typical Configuration | Notes |
|---|---|---|
| Compute VM | AWS `t4g.xlarge` (or GCP `e2-standard-2` / `e2-standard-4`) | Always-on single-owner host; stop when unused if only ad-hoc runs are needed. |
| Root volume | 30 GB gp3 / `pd-balanced` | Holds OS, systemd units, SSH keys, and `/etc/afdesk/` (excluded from `/data` snapshots). |
| Data volume (`/data`) | 100 GB encrypted gp3 / `pd-balanced` | Holds repositories, ledgers, and `agentflow.db`. |
| Encrypted snapshots | Daily 7 + weekly 4 (AWS DLM) or 28d schedule (GCP) | Incremental storage billed per changed GB. |
| Network & API | Tailscale personal plan + optional provider API usage | Set provider spending caps before enabling always-on workflows. |

### Status Observability

- **Personal host boundary & lease status**: `GET /api/personal-connections/host/status` reports `hostMode`, `lease` (`activeHostId`, `hostKind`, `hostEpoch`, `restorePaused`), `boundaries` (`chrome`, `keystore`, `network`, `storage` with structured `reasonCode`), `features`, `reconcile` (`inFlightRuns`, `uncertainEffects`), and `scheduledJobs`.
- **Host mode & backup health**: `sudo -n /usr/local/sbin/afdesk-hostctl status --json`, `af status --all --board`, and operator workstation `deploy/vm/backup-status.sh --region ap-northeast-2 --json`.

### Single Active Host Switch (Mac <-> Dedicated VM)

1. Reconcile all in-flight scheduled runs (`POST /api/personal-connections/host/reconcile`) and any `outcome_uncertain` external actions (`PA13`) before switching hosts. Switching while in-flight runs or uncertain effects exist is rejected (`409 host_handoff_reconcile_required`).
2. Transfer the single active lease via `POST /api/personal-connections/host/claim` with `{ "hostId": "<new-host>", "hostKind": "dedicated_vm" }`.
3. The server increments `hostEpoch` and immediately fences the previous host (`409 host_lock_mismatch`). Per-slot `(job_id, slot_key)` deduplication guarantees at-most-once execution (0 duplicate runs).

### Missed-Run Policy (Disk Full / Sleep / Reboot)

- **Default (`skip`)**: Missed schedule slots during sleep, reboot, `boot-hold`, or disk-full windows are skipped; the server never bursts backlogged runs on wake.
- **Optional (`run_once_on_wake`)**: Runs at most one catch-up execution for the latest slot, guarded by `(job_id, slot_key)` uniqueness.
- **Disk full (`storage_low_space`)**: Scheduled reads fail closed (`503 storage_low_space`) until free space is restored above 256 MiB.
- **Auth & handoff expiry**: Scheduled jobs run only approved read-only operations (`mail.list`, `calendar.availability`, `channel.history`, `web.read`). Any authentication or handoff request delegates to the owner and terminates cleanly on expiry without silent retries.

### Emergency Stop (`estop`), Rollback & Data Deletion

- **Emergency stop**: Trigger Nara `estop` (`POST /api/bots/estop`) to halt all personal scheduled reads immediately (`409 estop_active`) without aborting in-flight coding `af` runs; use `af hold --global --pause` separately to pause coding `af` runs.
- **Rollback**: Use `deploy/vm/restore-volume.sh --mode same-instance-rollback` (boots into `quarantine` -> `adopting` -> `boot-hold` with `restore_paused = true`). Follow `RESTORE-DRILL.md` to reconcile uncertain effects and explicitly confirm selected jobs via `POST /api/personal-connections/host/resume-after-restore`.
- **Data deletion**:
  - Per-connection local revocation: `DELETE /api/personal-connections/revoke/{connectionId}` immediately clears permissions, active web sessions, caches, and connection-scoped vault secrets while preserving action dedup audit records.
  - Provider-side revocation: run `POST /api/connectors/{id}/oauth/revoke` (`PA03`) with explicit preview confirmation.
  - Full host decommission: stop `afdesk-*` units, shred `/etc/afdesk/*`, `/var/lib/afdesk/binding.json`, `/var/lib/afdesk/profiles/*`, and `/var/lib/afdesk/agy-gated/*`, delete the `/data` volume and snapshots, and remove the Tailscale node.

### Static Checks vs Live Restore Measurements

- **Static / offline contract checks** (`bash deploy/vm/test-static.sh`, `bash deploy/vm/test-bk1.sh`, `python3 tools/dev-check.py --parallel server -p af-desk-server --test s8_bundle_5 -- personal_host_recovery::`): run locally in seconds with no cloud API or EBS I/O; they verify unit policies, host-mode state machine, startup protection boundaries, single-host fencing, and offline DB sanitization.
- **Live restore drill measurements** (`RESTORE-DRILL.md` EV-3): measure real cloud snapshot creation, encrypted volume creation/attach, `quarantine` boot, read-only `cmp`, `adopt --commit`, and `resume-after-restore` end-to-end wall-clock duration (typically several minutes) and record actual timings in `docs/evidence/135/`. Never report offline test durations as live restore timings.
