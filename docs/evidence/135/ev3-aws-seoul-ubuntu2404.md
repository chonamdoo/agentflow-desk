# EV-3 Rehearsal & PF-0 Evidence (EV-3 Incomplete) — AWS Seoul (`ap-northeast-2`) Ubuntu 24.04 arm64 EC2 (Issues #135 / #171)

- **Date (KST / UTC)**: 2026-12-03 17:55–18:27 KST (2026-12-03 08:55–09:27 UTC, ~31.3 min EC2 wall-clock lifetime)
- **Status**: **Rehearsal complete, EV-3 incomplete** (partial EV-3 coverage under zero-credentials / zero-paid-LLM safety constraints; see EV-3 Checklist Matrix below)
- **AWS Region / AZ**: `ap-northeast-2` (Seoul) / `ap-northeast-2a`
- **Instance**: `t4g.medium` (2 vCPU Graviton2 arm64, 3.7 GiB usable RAM), IMDSv2 enforced (`HttpTokens=required`), default public subnet (`MapPublicIpOnLaunch=True`, ephemeral public IPv4 assigned for outbound internet/SSM without NAT Gateway)
- **AMI**: Official Canonical Ubuntu 24.04 LTS arm64 (`ami-00e541cefd6641692`, `ubuntu/images/hvm-ssd-gp3/ubuntu-noble-24.04-arm64-server-20261202`)
- **OS / Kernel / Init**: `Ubuntu 24.04.5 LTS`, `Linux ip-<PRIVATE_IP_DASHED> 7.0.0-1018-aws #19~24.04.1-Ubuntu SMP PREEMPT aarch64`, `systemd 255 (255.4-1ubuntu8.19)`, `cgroup2fs` (unified hierarchy)
- **Storage**:
  - Root volume (`<ROOT_VOL_ID>`): 16 GiB `gp3`, `Encrypted=true`, `DeleteOnTermination=true`
  - Original `/data` volume (`<DATA_VOL_ID>`): 30 GiB `gp3`, `Encrypted=true`, `DeleteOnTermination=false` (explicitly deleted at teardown)
  - Restored `/data` volume (`<RESTORED_VOL_ID>`): 30 GiB `gp3`, `Encrypted=true`, created from `<SNAP_ID>` (explicitly deleted at teardown)
- **Network & Access Control**:
  - Temporary Security Group (`<SG_ID>`): **0 inbound rules**, 1 default outbound rule
  - Remote execution exclusively via **AWS SSM `send-command`** using a temporary least-privilege IAM role (`afdesk-ev3-rehearsal-ssm-role`, managed policy `AmazonSSMManagedInstanceCore` only) and instance profile (`afdesk-ev3-rehearsal-ssm-profile`) — both deleted at teardown
  - Zero SSH keys, GitHub tokens, Claude/Codex credentials, or AWS static keys uploaded to the VM; zero paid LLM calls
- **Source Revisions Tested**:
  - `agentflow-desk`: `edee263d502b732b12d6299ebb1223ac32f39500` (`deploy/vm/`, `server-rs/crates/af-desk-server`, `app/apps/server/drizzle`)
  - `agentflow-core` (`af`): `7860e26591d08101326eac97712acdaadfc56c39` (`af 2.0.0-alpha.2`)
- **Redaction Policy**: Account-specific AWS identifiers (`<AWS_ACCOUNT_ID>`, `<VPC_ID>`, `<SUBNET_ID>`, `<SG_ID>`, `<INSTANCE_ID>`, `<ROOT_VOL_ID>`, `<DATA_VOL_ID>`, `<RESTORED_VOL_ID>`, `<SNAP_ID>`, `<IAM_ROLE_ID>`, `<IAM_PROFILE_ID>`), private IP (`<PRIVATE_IP>`), and `/etc/machine-id` (`<MACHINE_ID>`) are redacted. Public Canonical AMI ID, git commit SHAs, and deterministic test sentinel SHA-256 are preserved verbatim.
- **Spec References**: `design/SPEC/notes/cloud-desk-final.md` (§3.6, §4.1, §5.5, §6.3, §7.1–7.4, §11.2 PF-0/CD-2/BK-1, §11.3 EV-3, §12), `deploy/vm/README.md`, `deploy/vm/RESTORE-DRILL.md`

---

## Summary Verdict: REHEARSAL COMPLETE (EV-3 INCOMPLETE) — 6 Real Ubuntu 24.04 Script/Packaging Defects Found, 100% AWS Teardown Verified

| Check | Scope | Result | Key Observation |
|---|---|---|---|
| AWS Provision & Security Boundary | `t4g.medium`, encrypted gp3 root+`/data`, 0-inbound SG, SSM Online | **PASS** | `instance-running` in 17s, SSM `Online` in 24s; SG `IngressCount: 0`; both volumes `Encrypted=true` |
| PF-0 Check (4) NVMe EBS `SERIAL` | AWS EC2 Nitro NVMe EBS serial visibility (contrasts Lima `vz` on `origin/feat/135-pf0-lima-evidence` @ `b99486d03`) | **PASS (AWS EC2)** | `nvme0n1` (`<ROOT_VOL_SERIAL>`) and `nvme1n1` (`<DATA_VOL_SERIAL>`) report unique non-empty `vol<17-hex>` serials. Lima `vmType: vz` remains blocked; accepting AWS EC2 for PF-0 Check (4) is a human decision (§12) |
| `provision.sh --init-binding` & `--check` | First-run provisioning on clean Ubuntu 24.04.5 EC2 | **FAIL (stock) / PASS (after VM workarounds + `af` install)** | Stock first run failed on **F1** (`invalid group 'afdesk'`) and **F2** (`Missing /run/sshd`). Pre-`af` `--check` failed 1/26 (`afdesk-root.service`). Post-`af` idempotent re-run passed all 26/26 checks (25 `OK:` lines printed; line 133 redirects stdout) |
| Reboot `boot-hold` -> `resume` (`normal`) | Real EC2 reboot + `afdesk-boot-guard.service` + `afdesk-hostctl` | **PASS** | 31s reboot; entered `boot-hold` with `/data` `rw` and `nftables` active; `afdesk` passwordless sudo `resume` -> `normal`; second `resume` refused (`exit 1`) |
| Native arm64 Rust Build & Live `af-desk-server` | Build `af` + `af-desk-server` on `t4g.medium`, `/api/health`, restart | **FAIL (stock deploy) / PASS (after `drizzle/` deploy)** | `af` built in 155s (7.6 MiB); `af-desk-server` built in 458s (48 MiB, 520 KiB swap). Stock systemd startup failed on **F4** (`drizzle migrations directory not found`). After deploying `app/apps/server/drizzle` to `/usr/local/drizzle`: `127.0.0.1:4317` & `4327` `HTTP 200`, `hostMode: "normal"`, RSS 7.9 MiB, survived restart |
| `check-state-root.sh` & `af state-root` | State-root resolution across SSH, user-timer, and server env | **FAIL (script) / PASS (direct `af state-root`)** | `check-state-root.sh` exited `1` due to **F5** (raw string compare vs JSON output). Direct `af state-root` across SSH, timer, and clean server env all resolved identically to `/home/afdesk/.local/state/agent-flow` |
| `check-scope.sh` & cgroup v2 delegation | `af doctor` (user-unit & SSH) + fake-worker isolation/survival | **FAIL (script) / PARTIAL (direct `af doctor` only)** | `check-scope.sh` exited `1` due to **F6**. Direct `af doctor` inside a registered git repo passed **Grade A** in both user-unit and SSH contexts (`can_freeze`, `can_kill`, `landlock`, 0 `oomd` drift, `recovery.timer: true`). **NOT RUN**: `check-scope.sh:92-148` fake-worker cgroup placement under `afdesk-root.service/afdesk/` and worker/runner survival across `afdesk-server` stop (`af scope exec` rejected uninitialized run ID; no `af start` run executed) |
| `check-sockets.sh` & Firewall Hygiene (§3.6) | `ss -H -tulnp`, `nft list table inet afdesk_filter`, `check-sockets.sh` | **FAIL (script) / PASS (direct `ss` + `nft` audit)** | `check-sockets.sh` exited `1` solely on **F3** (`"systemd-network"` 15-char comm truncation on DHCP `UDP :68`). Direct `ss -H -tulnp` & `nft list` confirmed 0 public `af-desk-server` listeners (`127.0.0.1:4317`, `127.0.0.1:4327` only) and `afdesk_filter` input `policy drop`. **NOT RUN**: external port 22/443 closed probe |
| VM Zero-AWS-Creds Guard (BK-1) | `backup-status.sh --check-vm-no-aws-creds` (+ `--check-imds`) | **PASS** | `--check-vm-no-aws-creds` PASSED (0 `~/.aws` / env vars); `--check-imds` actively detected temporary rehearsal SSM role via IMDSv2 (proving negative guard works) |
| EV-3 Encrypted Snapshot & RPO | `create-snapshot`, `backup-status.sh --json`, `create-volume` | **PASS** | 30 GiB encrypted snapshot completed in 46s; `backup-status.sh --json` returned `ok: true, encrypted: true, reason: "within_rpo"`; restored encrypted gp3 volume available in 17s |
| EV-3 Drill B (`quarantine` -> `adopt` -> `normal`) | Real EC2 `/data` volume swap -> NVMe `SERIAL` mismatch | **PARTIAL** | Boot guard rejected mismatched NVMe serial into `quarantine` (`/data` `ro`, `start-ok` absent, 0 server/timer procs, `EROFS` on write); sentinel SHA-256 matched byte-for-byte; `afdesk-hostctl` `adopt-begin -> adopt-commit -> boot-hold -> resume` succeeded in 1s and served `HTTP 200` on restored DB. **NOT RUN**: Tailscale Serve reset (`tailscale` not installed), `af-desk-host host adopt --commit` DB-reissue/session-wipe |
| Full AWS Teardown & Audit | Terminate EC2, delete 2 `/data` volumes, snapshot, SG, IAM role/profile | **PASS** | Completed in 44s; all read-only AWS CLI queries confirmed **0 leftover resources** (`[]` / `NoSuchEntity` / `InvalidVolume.NotFound`) |

### EV-3 Spec Checklist Coverage Matrix (`cloud-desk-final.md:975-983`)

| EV-3 Spec Item | Status | Rehearsal Evidence / Reason Not Run |
|---|---|---|
| Pre-migration: region capacity, instance type (`t4g.medium`), arm64 build toolchain | **Partial** | `ap-northeast-2a` capacity, `t4g.medium`, and native arm64 Rust builds (`af`, `af-desk-server`) verified. **Not run**: 2 concurrent runs load test; §5.5 monthly projection formula |
| SG 0 inbound, external port 22/443 closed check, `check-sockets.sh` exit 0 | **Partial** | SG `IngressCount: 0` verified; `afdesk_filter` + loopback-only `4317`/`4327` verified directly. **Not run**: external port 22/443 probe. **Failed**: `check-sockets.sh` exited `1` (F3) |
| Re-run EV-1 on EC2 (including 30-min Mac sleep with live worker progress) | **Not run** | Deferred (no Tailscale/Mac attach or live paid worker in this rehearsal) |
| Baseline 3 runs (done / live / cancelled) + snapshot + post-snapshot estop & PR | **Not run** | Substituted deterministic sentinel + live `agentflow.db` to avoid GitHub credentials and paid LLM runs |
| Drill A: restored volume on fresh second EC2 -> `quarantine`, read-only ledger `cmp`, read-only `af status --all --board` (§7.4), Tailscale Serve reset | **Not run** | Deferred (single-instance rehearsal; no Tailscale or baseline run ledger) |
| Drill B: same-instance volume swap -> `quarantine` (`/data` `ro`, 0 services/workers, read-only integrity) | **Partial** | NVMe `SERIAL` mismatch -> `quarantine`, `/data` `ro`, `EROFS`, 0 server/timer procs, sentinel SHA-256 verified. **Not run**: Tailscale Serve reset (`tailscale` not installed) and read-only `af status --all --board` |
| Drill C: retire original + GitHub token revoke (`HTTP 401`) + Tailscale node removal + `af hold --global --pause` + ENOSPC fault injection + `af-desk-host host adopt --commit` + old token/session rejection | **Partial** | `afdesk-hostctl adopt-begin -> adopt-commit -> boot-hold -> resume` state machine and atomic `binding.json` update verified on restored volume. **Not run**: GitHub token revocation, Tailscale node removal, `af hold --global --pause`, ENOSPC injection, `af-desk-host` DB reissue / old token rejection |
| Post-snapshot PR appearance on restored volume | **Not run** | Deferred (no GitHub credentials / live PRs in rehearsal) |
| Elapsed timings (snapshot, volume, boot, compare, adopt), last snapshot timestamp, first-week actual AWS billing | **Partial** | All rehearsal timings and `backup-status.sh --json` timestamp recorded. **Not run**: first-week actual AWS billing breakdown |

---

## 1. AWS Setup & Instance Launch (`ap-northeast-2a`)

### Resolved AMI & Created Temporary Resources
- SSM parameter `/aws/service/canonical/ubuntu/server/24.04/stable/current/arm64/hvm/ebs-gp3/ami-id` resolved to `ami-00e541cefd6641692` (`ubuntu/images/hvm-ssd-gp3/ubuntu-noble-24.04-arm64-server-20261202`, `arm64`, root `/dev/sda1`).
- Every created resource was tagged `AgentFlowTest=ev3-rehearsal` and `Name=afdesk-ev3-rehearsal`.
- Temporary Security Group `<SG_ID>` verified zero inbound rules:
  ```json
  {
      "GroupId": "<SG_ID>",
      "IngressCount": 0,
      "EgressCount": 1
  }
  ```
- Temporary IAM role `afdesk-ev3-rehearsal-ssm-role` (`<IAM_ROLE_ID>`) trusted only `ec2.amazonaws.com` with only `arn:aws:iam::aws:policy/AmazonSSMManagedInstanceCore` attached; instance profile `afdesk-ev3-rehearsal-ssm-profile` (`<IAM_PROFILE_ID>`) waited 10s for propagation before `run-instances`.

### Launch & SSM Readiness Output (Sanitized)
```text
LAUNCH_START_UTC=2026-12-03T08:55:58Z
INSTANCE_ID=<INSTANCE_ID>
INSTANCE_RUNNING_ELAPSED_SEC=17
ROOT_VOL_ID=<ROOT_VOL_ID>
DATA_VOL_ID=<DATA_VOL_ID>
<DATA_VOL_ID>	30	gp3	True	ap-northeast-2a
<ROOT_VOL_ID>	16	gp3	True	ap-northeast-2a
SSM_ONLINE_ELAPSED_SEC=24
<INSTANCE_ID>	Online	Ubuntu	24.04	3.3.4793.0
```

---

## 2. Host Baseline & PF-0 Check (4) NVMe EBS `SERIAL` Verification

### Observed Host Inspection (via SSM `send-command`)
```text
PRETTY_NAME="Ubuntu 24.04.5 LTS"
VERSION_ID="24.04"
Linux ip-<PRIVATE_IP_DASHED> 7.0.0-1018-aws #19~24.04.1-Ubuntu SMP PREEMPT Thu Nov 12 17:51:09 UTC 2026 aarch64 aarch64 aarch64 GNU/Linux
systemd 255 (255.4-1ubuntu8.19)
cgroup2fs

=== Default login.defs umask / USERGROUPS_ENAB ===
UMASK		022
USERGROUPS_ENAB yes

=== Preinstalled tools ===
nft       : /usr/sbin/nft
jq        : /usr/bin/jq
python3   : /usr/bin/python3
git       : /usr/bin/git
curl      : /usr/bin/curl
sshd      : /usr/sbin/sshd
ss        : /usr/bin/ss
lsblk     : /usr/bin/lsblk

=== Block devices & SERIAL ===
NAME         TYPE  SIZE MODEL                      SERIAL               MOUNTPOINT
nvme0n1      disk   16G Amazon Elastic Block Store <ROOT_VOL_SERIAL>
├─nvme0n1p1  part   15G                                                 /
├─nvme0n1p15 part   99M                                                 /boot/efi
└─nvme0n1p16 part  923M                                                 /boot
nvme1n1      disk   30G Amazon Elastic Block Store <DATA_VOL_SERIAL>
```

Key observations:
1. **PF-0 Finding A confirmed on real AWS AMI**: `/etc/login.defs` ships with `USERGROUPS_ENAB yes`, yielding default login `umask 0002` until `provision.sh` overrides it.
2. **PF-0 Check (4) PASSED on AWS EC2**: Unlike Lima `vmType: vz` (empty `SERIAL`, recorded on branch `origin/feat/135-pf0-lima-evidence` @ `b99486d03`), AWS Nitro NVMe EBS devices expose non-empty, unique 20-character serials (`vol<17-hex>`, matching the EBS volume ID without the hyphen) via both `lsblk -ndo SERIAL` and `/dev/disk/by-id/nvme-Amazon_Elastic_Block_Store_<VOL_SERIAL>`. The Lima `vz` blocker itself remains unchanged; deciding whether AWS EC2 evidence suffices for PF-0 Check (4) belongs to the human operator (`cloud-desk-final.md` §12).
3. All required CLI utilities (`nft`, `jq`, `python3`, `git`, `curl`, `sshd`, `ss`, `lsblk`) are preinstalled on the stock Ubuntu 24.04.5 AWS AMI.

---

## 3. Provisioning (`deploy/vm/provision.sh`) & Reboot `boot-hold` -> `normal` Transition

`deploy/vm/` was transferred as a base64 gzip archive over SSM (no GitHub credentials on the VM). `/dev/nvme1n1` was formatted `ext4` (`-L afdesk-data`, UUID `130d45d1-ab19-4431-b6be-252597505d97`) and passed via `--data-device "UUID=130d45d1-ab19-4431-b6be-252597505d97"`. Using `UUID=` in `/etc/fstab` is immune to Nitro NVMe enumeration reordering and automatically mounts a snapshot-restored volume during Drill B.

### First-Run Failures Caught (Findings 1 & 2)
1. First execution of `/opt/afdesk/provision.sh --init-binding --data-device "UUID=..."` failed at `install -d -m 0750 -o root -g afdesk /etc/afdesk`:
   ```text
   install: invalid group 'afdesk'
   ```
   Diagnostic on VM: `uid=1001(afdesk) gid=100(users) groups=100(users)` (no group `afdesk` because `provision.sh` set `USERGROUPS_ENAB no` prior to `useradd` without `-U`). Rehearsal workaround applied on VM: `groupadd afdesk && usermod -g afdesk afdesk && chown -R afdesk:afdesk /home/afdesk`.
2. Second execution failed at `sshd -t`:
   ```text
   Missing privilege separation directory: /run/sshd
   failed to run commands: exit status 255
   ```
   Diagnostic on VM: `ssh.socket` was `active`, `ssh.service` was `inactive`, and `/run/sshd` did not exist. Rehearsal workaround applied on VM: `install -d -m 0755 -o root -g root /run/sshd` (and re-applied after reboot because `/run` is `tmpfs`).

### Provisioning Result & Pre-`af` Check Output
```text
provision.sh: complete (mode=boot-hold)

/var/lib/afdesk/binding.json:
{"dataVolumeSerial": "<DATA_VOL_SERIAL>", "machineId": "<MACHINE_ID>"}

afdesk-hostctl status --json:
{"mode": "boot-hold", "startOk": true, "bindingPresent": true, "modeFile": "/run/afdesk/mode"}

Mounts:
/data                                /dev/nvme1n1            ext4 rw,noatime
/home/afdesk/.local/state/agent-flow /dev/nvme1n1[/af-state] ext4 rw,noatime
/home/afdesk/.agentflow-desk         /dev/nvme1n1[/desk-home] ext4 rw,noatime

su - afdesk -c "umask" => 0022
provision.sh --check (before /usr/local/bin/af installed):
  FAIL: afdesk-root.service installed in user home
  provision.sh --check: 1 check(s) failed

backup-status.sh --check-vm-no-aws-creds => PASS (zero AWS credentials on VM)
backup-status.sh --check-vm-no-aws-creds --check-imds =>
  FAIL: EC2 IMDS reports attached IAM instance profile role(s): afdesk-ev3-rehearsal-ssm-role
  (Expected negative verification during SSM rehearsal; production EC2 uses Tailscale SSH with 0 IAM role.)
```

### Real EC2 Reboot -> `boot-hold` -> `afdesk-hostctl resume` -> `normal`
```text
BOOT_ID_BEFORE=f277b169-d216-478c-b910-7966b4f79ad8
BOOT_ID_AFTER=5a9fcac7-7dce-4fbf-b47f-feb8f347c181
REBOOT_ELAPSED_SEC=31

systemctl is-active afdesk-boot-guard.service => active
/run/afdesk/mode => boot-hold
/run/afdesk/start-ok => present
systemctl is-active nftables.service => active
nft list table inet afdesk_filter => PRESENT (input policy drop)

su - afdesk -c "sudo -n /usr/local/sbin/afdesk-hostctl resume"
=> {"mode": "normal", "startOk": true, "bindingPresent": true, "modeFile": "/run/afdesk/mode"}

Negative check (second resume from normal):
afdesk-hostctl: resume refused in mode 'normal' (requires boot-hold)
EXPECTED_EXIT=1
```

---

## 4. Native arm64 Build & Live Smoke Test (`af` & `af-desk-server`)

A temporary 4 GiB swapfile (`/swapfile`) was added on the root volume alongside `build-essential`, `pkg-config`, `libssl-dev`, `libsqlite3-dev`, and `rustup` (`rustc 1.100.1` `aarch64-unknown-linux-gnu`). Both minimal source tarballs (`agentflow-core` and `server-rs` + `skills/`) were transferred over SSM and verified by SHA-256.

### Native `t4g.medium` Build Timing & Memory
- **`af` (`agentflow-core` `7860e2659`, `--bin af -j 2`, `lto=false`, `codegen-units=4`)**: **155s**, installed `/usr/local/bin/af` (7.6 MiB, `af 2.0.0-alpha.2`).
- **`af-desk-server` (`server-rs` `edee263d5`, `--release -p af-desk-server -j 2`)**: **458s (7m 38s)**, installed `/usr/local/bin/af-desk-server` (48 MiB). Peak swap usage observed after build: **520 KiB** (`Mem: 3.7Gi total, 3.2Gi available`).

### Post-`af` Idempotent Provisioning & Verbatim `provision.sh --check`
Re-running `/opt/afdesk/provision.sh` (after recreating `/run/sshd` per F2) ran `af scope init --delegate` (`grade: "A"`, `delegated: true`) and caused all **26** `check_item` checks in `provision.sh:103-139` to pass (note: `provision.sh:133` applies `>/dev/null 2>&1` to the `check_item` call itself, silencing the `nftables afdesk_filter table loaded` `OK:` line so 25 `OK:` lines print while all 26 checks execute):
```text
OK: user home on root volume
OK: loginctl linger enabled
OK: login.defs UMASK 022
OK: login.defs USERGROUPS_ENAB no
OK: profile.d umask 0022
OK: hostctl installed (0755 root:root)
OK: sudoers installed and valid
OK: sudoers allows only afdesk-hostctl
OK: sshd drop-in installed
OK: sshd AuthorizedKeysFile for afdesk ignores home
OK: sshd AcceptEnv empty for afdesk
OK: authorized_keys.d/afdesk root-owned 0644
OK: boot-guard system unit matches
OK: user@uid drop-in matches
OK: user unit afdesk-runner.service matches
OK: user unit afdesk-server.service matches
OK: user unit afdesk-reconcile-all.service matches
OK: user unit afdesk-reconcile-all.timer matches
OK: afdesk-root.service installed in user home
OK: /data mounted
OK: af-state bind mounted
OK: desk-home bind mounted
OK: /run/afdesk/mode present
OK: data volume serial non-empty
OK: binding.json present
provision.sh --check: all checks passed
```

### Startup Guards Verified & Finding 4
1. **CD-5 fail-closed credential guard verified**: Without `/etc/afdesk/git-credential`, `af-desk-server` refused to start (`Publish credential file "/etc/afdesk/git-credential" is not accessible: No such file or directory`). Placing an inert synthetic placeholder (`https://rehearsal-placeholder:inert-dummy-not-a-secret@example.invalid`, `afdesk:afdesk 0400`) passed the guard.
2. **Finding 4 caught**: `af-desk-server` then exited `1` with `drizzle migrations directory not found` because `af-desk-db` expects `drizzle/` on disk and `provision.sh` does not deploy `app/apps/server/drizzle`. Extracting `app/apps/server/drizzle` to `/usr/local/drizzle` matched `migrate.rs:148` (`exe.parent().join("../drizzle")`) and resolved startup with zero systemd unit edits.

### Live `af-desk-server` Health, Restart Survival, & Loopback-Only Sockets
```text
● afdesk-server.service - AgentFlow Desk Server (headless host)
     Active: active (running)
     Memory: 7.9M (peak: 8.0M)
     CGroup: /user.slice/user-1001.slice/user@1001.service/app.slice/afdesk-server.service
             └─8746 /usr/local/bin/af-desk-server --port 4317 --home /home/afdesk/.agentflow-desk --headless-host --host-mode-file /run/afdesk/mode --attach-port 4327

GET http://127.0.0.1:4317/api/health => HTTP 200
{"ok":true,"name":"agentflow","version":"0.7.10","uptimeSec":1.766167572,"instanceId":"50f8d14b78817cdcd260d79553910aad","hostMode":"normal"}

GET http://127.0.0.1:4327/api/health => HTTP 200
{"ok":true,"name":"agentflow","version":"0.7.10","uptimeSec":1.7742863899999999,"instanceId":"50f8d14b78817cdcd260d79553910aad","hostMode":"normal"}

Restart survival (systemctl --user restart afdesk-server.service):
PID_BEFORE=8746 -> PID_AFTER=8769
GET http://127.0.0.1:4317/api/health => HTTP 200 (hostMode: "normal")

/data/desk-home/ (bind-mounted to /home/afdesk/.agentflow-desk):
-rw-r--r-- afdesk:afdesk 1703936 agentflow.db (SQLite WAL mode)
-rw------- afdesk:afdesk       5 desk.server.lock
-rw------- afdesk:afdesk      64 install-token
drwx------ afdesk:afdesk    4096 qa-browser-profiles
-rw------- afdesk:afdesk     130 server.json

Listening sockets (ss -H -tulnp, sanitized):
udp UNCONN 0 0 127.0.0.54:53         0.0.0.0:* users:(("systemd-resolve",...))
udp UNCONN 0 0 127.0.0.53%lo:53      0.0.0.0:* users:(("systemd-resolve",...))
udp UNCONN 0 0 <PRIVATE_IP>%ens5:68  0.0.0.0:* users:(("systemd-network",...))
udp UNCONN 0 0 127.0.0.1:323         0.0.0.0:* users:(("chronyd",...))
udp UNCONN 0 0 [::1]:323                [::]:* users:(("chronyd",...))
tcp LISTEN 0 4096 127.0.0.54:53      0.0.0.0:* users:(("systemd-resolve",...))
tcp LISTEN 0 4096 127.0.0.53%lo:53   0.0.0.0:* users:(("systemd-resolve",...))
tcp LISTEN 0 4096 0.0.0.0:22         0.0.0.0:* users:(("systemd",pid=1,...))
tcp LISTEN 0 128  127.0.0.1:4317     0.0.0.0:* users:(("af-desk-server",...))
tcp LISTEN 0 128  127.0.0.1:4327     0.0.0.0:* users:(("af-desk-server",...))
tcp LISTEN 0 4096 [::]:22               [::]:* users:(("systemd",pid=1,...))
```

### Verification Scripts (`check-state-root.sh`, `check-scope.sh`, `check-sockets.sh`) & Direct Checks
Using an ephemeral loopback-only Ed25519 key (generated and deleted inside the VM):
- `check-state-root.sh` **FAILED (exit `1`)** due to **F5** (raw string comparison vs JSON output). Direct verification across all 3 execution contexts proved identical resolution:
  ```text
  SSH:    {"resolved":"/home/afdesk/.local/state/agent-flow","source":"home"}
  TIMER:  {"resolved":"/home/afdesk/.local/state/agent-flow","source":"home"}
  SERVER: {"resolved":"/home/afdesk/.local/state/agent-flow","source":"home"}
  ```
- `check-scope.sh` **FAILED (exit `1`)** due to **F6** (`af doctor` invoked outside a git repo; script also assumes legacy `afdesk-runner.service` and bare `af scope exec -- ...`).
  - Direct `af doctor` inside a temporary registered git repository in both user-unit and SSH contexts returned identical Grade A delegation (excerpted from the full verbatim `{"doctor": {...}}` JSON output; top-level `.doctor` wrapper matches `check-scope.sh:47,53`):
    ```json
    {
      "doctor": {
        "recovery": {"timer": true},
        "scope": {
          "can_freeze": true,
          "can_kill": true,
          "containment": "landlock",
          "grade": "A",
          "lock_evidence": true,
          "root": "/sys/fs/cgroup/user.slice/user-1001.slice/user@1001.service/app.slice/afdesk-root.service/afdesk",
          "systemd_oomd": {
            "drift": false,
            "oom_group_risk": false,
            "root_slice_policy": "auto",
            "user_service_oom_group": false,
            "user_service_policy": "auto"
          }
        },
        "state_root": {
          "mismatch": false,
          "pinned": "/home/afdesk/.local/state/agent-flow",
          "resolved": "/home/afdesk/.local/state/agent-flow",
          "source": "home"
        }
      }
    }
    ```
  - **Not run in this rehearsal**: `check-scope.sh:92-148` fake-worker cgroup placement under `.../afdesk-root.service/afdesk/` and worker/runner survival across `afdesk-server.service` stop (direct `af scope exec --run <uuidv7> --role worker --attempt 1` exited `1` with `af: no_scope: run ... was started without scope configuration` because no `af start` run was initialized).
- `check-sockets.sh` **FAILED (exit `1`)** solely due to **F3** (`"systemd-network"` 15-char truncation on DHCP `UDP :68`). Zero disallowed TCP listeners existed; `af-desk-server` bound exclusively to `127.0.0.1:4317` and `127.0.0.1:4327`.

---

## 5. EV-3 Encrypted `/data` EBS Snapshot, Restore, & Real §7.4 `quarantine` Drill

### Phase 1: Sentinel, Encrypted Snapshot, RPO Check, & Volume Restore
1. Wrote deterministic sentinel `/data/af-state/ev3-sentinel.txt` and flushed (`sync`):
   - Pre-snapshot SHA-256: `1c6bb7a72df1f6180dc074144c285dc6239564f9090dab3e33bb82fd36dd81f1`
   - `/data/desk-home/agentflow.db` size: `1,703,936` bytes
   - Original binding: `{"dataVolumeSerial": "<DATA_VOL_SERIAL>", "machineId": "<MACHINE_ID>"}`
2. Tagged `<DATA_VOL_ID>` with `AgentFlowDeskRole=data-volume` and created encrypted snapshot `<SNAP_ID>`:
   - **`SNAPSHOT_COMPLETED_ELAPSED_SEC=46`** (`State: "completed"`, `Encrypted: true`, `VolumeSize: 30`)
3. Ran operator-side `deploy/vm/backup-status.sh --region ap-northeast-2 --max-age-hours 24 --json`:
   ```json
   {"ageHours": 0.013, "completedCount": 1, "encrypted": true, "latestSnapshotId": "<SNAP_ID>", "latestStartTime": "2026-12-03T09:23:28.907000+00:00", "maxAgeHours": 24.0, "ok": true, "reason": "within_rpo"}
   ```
4. Created new encrypted gp3 volume `<RESTORED_VOL_ID>` from `<SNAP_ID>` in `ap-northeast-2a`:
   - **`RESTORED_VOLUME_AVAILABLE_ELAPSED_SEC=17`** (`Encrypted: true`, `SnapshotId: "<SNAP_ID>"`, `VolumeType: "gp3"`, `Size: 30`, `State: "available"`)

### Phase 2: Same-Instance Volume Swap -> Real §7.4 `quarantine` Proof -> Controlled Adoption
Stopped `<INSTANCE_ID>` (32s), detached `<DATA_VOL_ID>`, attached `<RESTORED_VOL_ID>` at `/dev/sdf`, and booted `<INSTANCE_ID>` (21s to SSM Online).

```text
--- lsblk SERIAL (restored volume has a distinct NVMe serial) ---
nvme0n1      disk   16G <ROOT_VOL_SERIAL>
nvme1n1      disk   30G <RESTORED_VOL_SERIAL> /data

--- binding.json (still bound to original volume) ---
{"dataVolumeSerial": "<DATA_VOL_SERIAL>", "machineId": "<MACHINE_ID>"}

--- afdesk-boot-guard.service journal ---
afdesk-hostctl[483]: afdesk-hostctl: entered quarantine (binding mismatch)

--- afdesk-hostctl status --json ---
{"mode": "quarantine", "startOk": false, "bindingPresent": true, "modeFile": "/run/afdesk/mode"}

--- /run/afdesk/ contents ---
mode  (start-ok ABSENT)

--- Mount options (all strictly read-only) ---
/data                                /dev/nvme1n1             ro,noatime
/home/afdesk/.local/state/agent-flow /dev/nvme1n1[/af-state]  ro,noatime
/home/afdesk/.agentflow-desk         /dev/nvme1n1[/desk-home] ro,noatime

--- User units & server process (all blocked) ---
afdesk-server: inactive
afdesk-reconcile-all.timer: inactive
af-desk-server procs: NONE

--- Read-only sentinel integrity & EROFS enforcement ---
1c6bb7a72df1f6180dc074144c285dc6239564f9090dab3e33bb82fd36dd81f1  /data/af-state/ev3-sentinel.txt
touch: cannot touch '/data/af-state/.ro-probe': Read-only file system (RO_WRITE_EXIT=1)
```

### Phase 3: Controlled Adoption (`quarantine -> adopting -> boot-hold -> normal`)
```text
adopt-begin --original-retired i-rehearsal-retired:
  {"mode": "adopting", "startOk": false, "bindingPresent": true, "modeFile": "/run/afdesk/mode"}
  /data remounted rw,noatime

adopt-commit:
  {"mode": "boot-hold", "startOk": true, "bindingPresent": true, "modeFile": "/run/afdesk/mode"}
  binding.json atomically updated -> {"dataVolumeSerial": "<RESTORED_VOL_SERIAL>", "machineId": "<MACHINE_ID>"}
  (Verified: adopt-commit enters boot-hold, NEVER normal directly.)

resume:
  {"mode": "normal", "startOk": true, "bindingPresent": true, "modeFile": "/run/afdesk/mode"}
ADOPT_AND_RESUME_ELAPSED_SEC=1

Start afdesk-server.service on restored volume:
GET http://127.0.0.1:4317/api/health => HTTP 200
{"ok":true,"name":"agentflow","version":"0.7.10","uptimeSec":1.7640289359999999,"instanceId":"efc48219a8e517216165199535769e59","hostMode":"normal"}
1c6bb7a72df1f6180dc074144c285dc6239564f9090dab3e33bb82fd36dd81f1  /data/af-state/ev3-sentinel.txt
```

---

## 6. Full AWS Teardown & Zero-Leftover Verification

Teardown ran immediately after Phase 3 (`TEARDOWN_START_UTC=2026-12-03T09:26:42Z` to `TEARDOWN_COMPLETE_UTC=2026-12-03T09:27:26Z`, **44 seconds total**):
1. Terminated `<INSTANCE_ID>` and waited for `instance-terminated` (32s; auto-deleted `<ROOT_VOL_ID>`).
2. Explicitly deleted both `<DATA_VOL_ID>` and `<RESTORED_VOL_ID>` and waited for `volume-deleted`.
3. Deleted snapshot `<SNAP_ID>`.
4. Deleted temporary Security Group `<SG_ID>`.
5. Detached `AmazonSSMManagedInstanceCore`, removed role from instance profile, deleted `afdesk-ev3-rehearsal-ssm-profile` and `afdesk-ev3-rehearsal-ssm-role`.

### Read-Only Zero-Leftover Verification Outputs (Sanitized)
```text
# Non-terminated EC2 instances (tag AgentFlowTest=ev3-rehearsal):
[]

# All EC2 instances (tag AgentFlowTest=ev3-rehearsal):
<INSTANCE_ID>	terminated

# Root volume check:
InvalidVolume.NotFound: The volume '<ROOT_VOL_ID>' does not exist.

# EBS volumes (tag AgentFlowTest=ev3-rehearsal):
[]

# EBS volumes (tag AgentFlowDeskRole=data-volume):
[]

# EBS snapshots (owner self, tag AgentFlowTest=ev3-rehearsal):
[]

# EBS snapshots (owner self, tag AgentFlowDeskRole=data-volume):
[]

# Security groups (tag AgentFlowTest=ev3-rehearsal):
[]

# IAM instance profile check:
NoSuchEntity: Instance Profile afdesk-ev3-rehearsal-ssm-profile cannot be found. (exit=254)

# IAM role check:
NoSuchEntity: The role with name afdesk-ev3-rehearsal-ssm-role cannot be found. (exit=254)
```

---

## 7. Real Ubuntu 24.04 / AWS EC2 Findings (Follow-Up Action Items)

Running `deploy/vm/` untouched against a fresh AWS Seoul Ubuntu 24.04.5 arm64 AMI surfaced **6 concrete operational defects** that offline static tests (`test-static.sh`) and pre-seeded Lima VMs did not catch:

| # | Location | Observed Failure on Fresh AWS Ubuntu 24.04.5 EC2 | Root Cause | Recommended Fix |
|---|---|---|---|---|
| **F1** | `deploy/vm/provision.sh:160-182` | `install: invalid group 'afdesk'` on first run | Sets `USERGROUPS_ENAB no` in `/etc/login.defs` before calling `useradd` without `--user-group` (`-U`), leaving `afdesk` in `gid=100(users)` with no `afdesk` group. On re-runs, `provision.sh:169-171` skips `useradd` when the user already exists | Ensure `getent group "$AFDESK_USER" >/dev/null \|\| groupadd "$AFDESK_USER"`, pass `-g "$AFDESK_USER"` to `useradd`, and for pre-existing users run `usermod -g "$AFDESK_USER" "$AFDESK_USER"` if primary group differs |
| **F2** | `deploy/vm/provision.sh:209` | `sshd -t` exits `255` (`Missing privilege separation directory: /run/sshd`) on fresh boot AND after every reboot | Ubuntu 24.04 uses socket-activated `ssh.socket`; `/run/sshd` does not exist on `tmpfs` `/run` until the first SSH connection starts `sshd.service` | Add `install -d -m 0755 -o root -g root /run/sshd` right before `sshd -t` in `provision.sh` |
| **F3** | `deploy/vm/check-sockets.sh:164` | `FAIL: disallowed UDP listener ... users:(("systemd-network",pid=...,fd=...))` on DHCP `UDP :68` | Linux `TASK_COMM_LEN` (15 chars) truncates `systemd-networkd` to `"systemd-network"` in `/proc/<pid>/comm` and `ss -H -tulnp` | Allow `"systemd-network"` alongside `"systemd-networkd"` and `"dhclient"` for UDP port `68` |
| **F4** | `server-rs/crates/af-desk-db/src/migrate.rs:125-162` & `deploy/vm/systemd/user/afdesk-server.service` | `af-desk-server` exits `1`: `drizzle migrations directory not found` | Standalone `/usr/local/bin/af-desk-server` looks for `drizzle/` on disk (including `exe.parent().join("../drizzle")` at `migrate.rs:148`), which `provision.sh` does not deploy and `af-desk-db` does not embed | Embed SQL migrations at compile time in `af-desk-db` (preferred single-binary deploy), or have `provision.sh` install `app/apps/server/drizzle` to `/usr/local/drizzle` (matches `migrate.rs:148` with no systemd unit change) |
| **F5** | `deploy/vm/check-state-root.sh:60-77` | `FAIL: SSH af state-root='{"resolved":"/home/afdesk/.local/state/agent-flow","source":"home"}' != '/home/afdesk/.local/state/agent-flow'` | `af state-root` outputs JSON (`{"resolved":...,"source":...}`), whereas script compares raw stdout string | Parse `.resolved` with `jq -r '.resolved'` (with plain-string fallback if needed) |
| **F6** | `deploy/vm/check-scope.sh:45,65,89,120` | `af: doctor: not inside a git repository`; `afdesk-runner.service` inactive; `af scope exec` requires `--run <uuidv7> --role worker --attempt <n>` for an initialized run | Script drifted from `af 2.0.0-alpha.2` CLI contract and pure-Rust `af-desk-server` (where legacy `afdesk-runner.service` is conditionally skipped when `runner.js` is absent) | Create/register a temp git repo before `af doctor`; skip `afdesk-runner.service` cgroup check when `ConditionPathExists` skips it; update fake-worker probe to initialize a real scope run or match current `af scope exec` contract |

---

## 8. Timing & Estimated Cost Breakdown

### Measured Elapsed Timings
| Operation | Elapsed |
|---|---|
| `run-instances` -> `instance-running` (`t4g.medium`) | 17 s |
| `run-instances` -> SSM `Online` | 24 s |
| Normal EC2 reboot -> `boot-hold` | 31 s |
| Native arm64 build: `af` (`agentflow-core`) | 155 s |
| Native arm64 build: `af-desk-server` (`--release -j 2`) | 458 s |
| Encrypted 30 GiB `/data` EBS snapshot (`snapshot-completed`) | 46 s |
| Encrypted 30 GiB gp3 volume creation from snapshot (`volume-available`) | 17 s |
| Instance stop (before volume swap) | 32 s |
| Instance start -> `quarantine` + SSM `Online` | 21 s |
| `adopt-begin` -> `adopt-commit` -> `resume` | 1 s |
| Full AWS teardown (terminate + 2 vols + snap + SG + IAM) | 44 s |

### Estimated AWS Cost (`ap-northeast-2` On-Demand)
Note on Public IPv4 (`cloud-desk-final.md:1587`): the instance launched in the default subnet (`MapPublicIpOnLaunch=True`), so an ephemeral public IPv4 was attached during the 31.3-minute rehearsal (~$0.005/hr = ~$0.003; ~$3.65/month for a 24/7 host without IPv6-only/NAT).

| Line Item | Usage | Estimated Cost (USD) |
|---|---|---|
| EC2 `t4g.medium` On-Demand (~$0.0416/hr) | 31.3 min (0.522 hr) | ~$0.022 |
| Public IPv4 address ($0.005/hr) | 31.3 min (0.522 hr) | ~$0.003 |
| EBS `gp3` (16 GB root + 30 GB data + 30 GB restored, ~$0.0912/GB-mo) | 3–32 min | <$0.004 |
| EBS encrypted snapshot (~$0.05/GB-mo, incremental used blocks) | ~4 min | <$0.001 |
| AWS SSM Run Command (Standard tier) & EC2 API calls | ~100 commands | $0.000 |
| **Total Rehearsal Cost** | | **~$0.03 USD (< $0.20 budget)** |
