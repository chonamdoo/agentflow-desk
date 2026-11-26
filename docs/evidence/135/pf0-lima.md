# PF-0 Evidence — Lima Ubuntu 24.04 Pre-Flight Check (Issue #135)

- **Date (KST / UTC)**: 2026-11-27 05:08–05:25 KST (2026-11-26 20:08–20:25 UTC)
- **Host**: macOS arm64 (Apple Silicon, 18 cores, 48 GiB RAM), `limactl version 2.2.0`
- **VM**: Lima instance `afdesk-pf`, `vmType: vz`, `arch: aarch64`, Ubuntu 24.04.4 LTS (`Linux lima-afdesk-pf 6.8.0-134-generic #134-Ubuntu SMP PREEMPT_DYNAMIC aarch64`), `systemd 255 (255.4-1ubuntu8.16)`, `cgroup2fs` (unified hierarchy)
- **Extra disk**: Lima raw disk `afdesk-pf-data` (5GiB, formatted `ext4`, mounted at `/mnt/lima-afdesk-pf-data`)
- **Core `af` source**: `/Users/namdoo/Developer/Aiproject/agentFlow` HEAD `4f9bf4e5713a32b7114e8276296bcb81210853b4` (mounted read-only at `/mnt/agentFlow-src`, exported via `git archive HEAD` into VM `/tmp/agentFlow`, built with Rust `1.97.0`, installed to `/usr/local/bin/af`; host repo completely untouched)
- **Spec references**: `design/SPEC/notes/cloud-desk-final.md` §1 D5, §6.3, §7.4, §11.2 (PF-0), §12 #2

---

## Summary Verdict: BLOCKED on Check (4) — Lima `vz` Disk Serial Empty

| Check | Description | Result | Key Observation |
|---|---|---|---|
| CI Pre-check | GitHub Actions workflow state across all 3 repos | **PASS** | Exit `0` for `agentflow-desk` (0 workflows), `agentflow-core` (3 `disabled_manually`), `app-qa` (0 workflows) |
| PF-0 (1) | User unit context `af doctor` (`systemd-run --user`) | **PASS** | `grade == "A"`, `recovery.timer == true`, `drift: false`, `oom_group_risk: false` (0 oomd warnings) |
| PF-0 (2) | SSH session context `af doctor` (`ssh afdesk@localhost`) | **PASS** | `grade == "A"`, exact same `.doctor.scope.root` as (1) (`.../user@1000.service/app.slice/afdesk-root.service/afdesk`), 0 oomd warnings |
| PF-0 (3) | SSH fake-worker cgroup, SSH disconnect survival, `disable-linger` fail-control | **PASS*** | Worker joined `.../afdesk-root.service/afdesk/run-<id>/worker-1`, survived SSH disconnect with `Linger=yes`, killed within 11s on SSH disconnect with `disable-linger`. **\*Caught Ubuntu 24.04 `umask 0002` bug (`0775` rejected by `control.rs:933`)** — see Finding A below |
| PF-0 (4) | `lsblk -o NAME,SERIAL,MOUNTPOINT` extra disk serial non-empty & distinct | **FAIL (BLOCKER)** | All disks (`vda`, `vdb`, `vdc`) report **empty `SERIAL` (`""`)** on Lima 2.2.0 `vmType: vz`; `/sys/block/vd*/serial` empty; `/dev/disk/by-id` does not exist |

---

## 1. GitHub CI Pre-Check (All 3 Repos)

### Command (`cloud-desk-final.md:838-843`)
```bash
set -euo pipefail
for R in chonamdoo/agentflow-desk chonamdoo/agentflow-core chonamdoo/app-qa; do
  echo "=== CI check: $R ==="
  states=$(gh api "repos/$R/actions/workflows" --jq '.workflows[].state')
  printf '%s\n' "$states"
  ! printf '%s\n' "$states" | grep -v '^disabled_manually$' | grep -q .
  echo "OK: $R"
done
```

### Verbatim Output (exit `0`)
```text
=== CI check: chonamdoo/agentflow-desk ===

OK: chonamdoo/agentflow-desk
=== CI check: chonamdoo/agentflow-core ===
disabled_manually
disabled_manually
disabled_manually
OK: chonamdoo/agentflow-core
=== CI check: chonamdoo/app-qa ===

OK: chonamdoo/app-qa
```

### Workflow Count Verification
```bash
for R in chonamdoo/agentflow-desk chonamdoo/agentflow-core chonamdoo/app-qa; do
  echo "$R: $(gh api "repos/$R/actions/workflows" --jq '{total_count, states: [.workflows[].state]}')"
done
```
```text
chonamdoo/agentflow-desk: {"states":[],"total_count":0}
chonamdoo/agentflow-core: {"states":["disabled_manually","disabled_manually","disabled_manually"],"total_count":3}
chonamdoo/app-qa: {"states":[],"total_count":0}
```

---

## 2. Lima VM Setup & `af` Linux arm64 Build

### Extra Disk & VM Creation
```bash
limactl disk create afdesk-pf-data --size 5GiB --format raw
limactl disk ls
```
```text
INFO[0000] Creating raw disk `afdesk-pf-data` with size 5GiB 
NAME              SIZE    FORMAT    DIR                                          IN-USE-BY
afdesk-pf-data    5GiB    raw       /Users/namdoo/.lima/_disks/afdesk-pf-data    
```

Lima config used (`afdesk-pf.yaml`, stored outside repo in scratch dir):
```yaml
minimumLimaVersion: 2.0.0
base:
  - template:_images/ubuntu-24.04
vmType: vz
arch: aarch64
cpus: 8
memory: 8GiB
disk: 30GiB
containerd:
  system: false
  user: false
mounts:
  - location: /Users/namdoo/Developer/Aiproject/agentFlow
    mountPoint: /mnt/agentFlow-src
    writable: false
additionalDisks:
  - name: afdesk-pf-data
    format: true
    fsType: ext4
```

VM boot result (`limactl start -y --name=afdesk-pf .../afdesk-pf.yaml`, exit `0`):
```text
INFO[0172] Downloaded the image from `https://cloud-images.ubuntu.com/releases/noble/release-20260705/ubuntu-24.04-server-cloudimg-arm64.img` 
INFO[0173] [hostagent] Mounting disk `afdesk-pf-data` on `/mnt/lima-afdesk-pf-data` 
INFO[0173] [hostagent] [VZ] - vm state change: running  
INFO[0186] READY. Run `limactl shell afdesk-pf` to open the shell. 
```

Guest OS & cgroup v2 check:
```text
Linux lima-afdesk-pf 6.8.0-134-generic #134-Ubuntu SMP PREEMPT_DYNAMIC Fri Jun 26 18:28:11 UTC 2026 aarch64 aarch64 aarch64 GNU/Linux
PRETTY_NAME="Ubuntu 24.04.4 LTS"
VERSION_ID="24.04"
systemd 255 (255.4-1ubuntu8.16)
... default-hierarchy=unified
cgroup2fs
```

### User Creation, Linger, and `af` Build
Created regular user `afdesk` (`uid=1000`), unlocked for pubkey SSH (`usermod -p '*' afdesk`), ran `loginctl enable-linger afdesk`, archived `/mnt/agentFlow-src` HEAD (`4f9bf4e5713a32b7114e8276296bcb81210853b4`) into `/tmp/agentFlow`, built with Rust `1.97.0`, and installed `/usr/local/bin/af`:
```text
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 21.82s
af 2.0.0-alpha.2
/usr/local/bin/af: ELF 64-bit LSB pie executable, ARM aarch64, version 1 (SYSV), dynamically linked, interpreter /lib/ld-linux-aarch64.so.1, BuildID[sha1]=3a4b45517592c481289948f9426e879849ac3bc0, for GNU/Linux 3.7.0, with debug_info, not stripped
```

### `af scope init --delegate` inside `afdesk` User Manager
```bash
limactl shell afdesk-pf -- sudo bash -lc '
AF_UID=$(id -u afdesk)
loginctl show-user afdesk -p Name -p UID -p Linger -p State
sudo -u afdesk env HOME=/home/afdesk XDG_RUNTIME_DIR="/run/user/$AF_UID" \
  systemd-run --user --wait --pipe --collect /usr/local/bin/af scope init --delegate
sudo -u afdesk env HOME=/home/afdesk XDG_RUNTIME_DIR="/run/user/$AF_UID" \
  systemctl --user --no-pager status afdesk-root.service
'
```
```text
UID=1000
Name=afdesk
State=lingering
Linger=yes
Running as unit: run-u0.service; invocation ID: afe9da08c5af4f639722fbab394f8774
Created symlink /home/afdesk/.config/systemd/user/default.target.wants/afdesk-root.service → /home/afdesk/.config/systemd/user/afdesk-root.service.
{"delegated":true,"grade":"A","root":"/sys/fs/cgroup/user.slice/user-1000.slice/user@1000.service/app.slice/afdesk-root.service/afdesk","schema":1,"systemd_oomd":{"drift":false,"oom_group_risk":false,"policy_preserved":true,"root_slice_policy":"auto","user_service_oom_group":false,"user_service_policy":"auto"}}
Finished with result: success
Main processes terminated with: code=exited/status=0

● afdesk-root.service - AgentFlow Desk Root Delegate Service
     Loaded: loaded (/home/afdesk/.config/systemd/user/afdesk-root.service; enabled; preset: enabled)
     Active: active (running) since Fri 2026-11-27 05:14:54 KST; 31ms ago
   Main PID: 5701 (af)
      Tasks: 1 (limit: 9420)
     CGroup: /user.slice/user-1000.slice/user@1000.service/app.slice/afdesk-root.service
             └─keeper
               └─5701 /usr/local/bin/af scope keeper
```

---

## 3. PF-0 Checks (1) & (2) — User Unit Context & SSH Session Context `af doctor`

Test git repo `/home/afdesk/pf0-repo` created as `afdesk` and registered via `/usr/local/bin/af project add /home/afdesk/pf0-repo` (`af: kit installed 2.0.0-alpha.2 (afdesk/1,afdesk/2,afdesk/3,afdesk/4)`). Localhost SSH tested using an ephemeral ed25519 key generated strictly inside VM `/tmp/pf0_id_ed25519`.

### Context Cgroups Confirmed
- **User unit context** (`systemd-run --user --wait --pipe --collect --quiet cat /proc/self/cgroup`):
  ```text
  0::/user.slice/user-1000.slice/user@1000.service/app.slice/run-u5.service
  ```
- **SSH session context** (`ssh afdesk@localhost "cat /proc/self/cgroup"`):
  ```text
  0::/user.slice/user-1000.slice/session-9.scope
  ```

### Check (1) — User Unit Context (`PASS`)
```bash
DOC1=$(sudo -u afdesk env HOME=/home/afdesk XDG_RUNTIME_DIR="/run/user/$AF_UID" \
  systemd-run --user --wait --pipe --collect --quiet --working-directory=/home/afdesk/pf0-repo \
  /usr/local/bin/af doctor)
printf "%s\n" "$DOC1" | jq '{scope: .doctor.scope, recovery: .doctor.recovery, warnings: .doctor.warnings, state_root: .doctor.state_root}'
printf "%s\n" "$DOC1" | jq -e '.doctor.scope.grade == "A" and .doctor.recovery.timer == true'
```
```json
{
  "scope": {
    "can_freeze": true,
    "can_kill": true,
    "containment": "landlock",
    "grade": "A",
    "lock_evidence": true,
    "root": "/sys/fs/cgroup/user.slice/user-1000.slice/user@1000.service/app.slice/afdesk-root.service/afdesk",
    "systemd_oomd": {
      "drift": false,
      "oom_group_risk": false,
      "root_slice_policy": "auto",
      "user_service_oom_group": false,
      "user_service_policy": "auto"
    }
  },
  "recovery": {
    "timer": true
  },
  "warnings": [
    "claude: reviewer degraded — not every host check measured (L-H); grades are display only and never block a run",
    "claude: session degraded — not every host check measured (L-H); grades are display only and never block a run",
    "claude: worker degraded — not every host check measured (L-H); grades are display only and never block a run",
    "reviewers available: 0 of 2 required (pin the claude and codex CLIs) — `done` is not reachable; the review node will block review_unavailable"
  ],
  "state_root": {
    "mismatch": false,
    "pinned": "/home/afdesk/.local/state/agent-flow",
    "resolved": "/home/afdesk/.local/state/agent-flow",
    "source": "home"
  }
}
```
```text
true
CHECK1_JQ_RC=0
```
*(Note: `af doctor` returned exit code `1` solely because no paid `claude`/`codex` CLIs are installed in PF-0; `scope`, `recovery`, and `systemd_oomd` have zero warnings.)*

### Check (2) — SSH Session Context (`PASS`)
```bash
DOC2=$(ssh $SSH_OPTS afdesk@localhost "cd /home/afdesk/pf0-repo && /usr/local/bin/af doctor")
printf "%s\n" "$DOC2" | jq '{scope: .doctor.scope, recovery: .doctor.recovery, warnings: .doctor.warnings, state_root: .doctor.state_root}'
printf "%s\n" "$DOC2" | jq -e '.doctor.scope.grade == "A"'
```
```json
{
  "scope": {
    "can_freeze": true,
    "can_kill": true,
    "containment": "landlock",
    "grade": "A",
    "lock_evidence": true,
    "root": "/sys/fs/cgroup/user.slice/user-1000.slice/user@1000.service/app.slice/afdesk-root.service/afdesk",
    "systemd_oomd": {
      "drift": false,
      "oom_group_risk": false,
      "root_slice_policy": "auto",
      "user_service_oom_group": false,
      "user_service_policy": "auto"
    }
  },
  "recovery": {
    "timer": true
  },
  "warnings": [
    "claude: reviewer degraded — not every host check measured (L-H); grades are display only and never block a run",
    "claude: session degraded — not every host check measured (L-H); grades are display only and never block a run",
    "claude: worker degraded — not every host check measured (L-H); grades are display only and never block a run",
    "reviewers available: 0 of 2 required (pin the claude and codex CLIs) — `done` is not reachable; the review node will block review_unavailable"
  ],
  "state_root": {
    "mismatch": false,
    "pinned": "/home/afdesk/.local/state/agent-flow",
    "resolved": "/home/afdesk/.local/state/agent-flow",
    "source": "home"
  }
}
```
```text
true
CHECK2_JQ_RC=0
ROOT1=/sys/fs/cgroup/user.slice/user-1000.slice/user@1000.service/app.slice/afdesk-root.service/afdesk
ROOT2=/sys/fs/cgroup/user.slice/user-1000.slice/user@1000.service/app.slice/afdesk-root.service/afdesk
ROOTS_MATCH=true
```
- Both contexts report `grade == "A"` and `recovery.timer == true`.
- `.doctor.scope.root` matches identically across both contexts and has the required shape `.../user@<uid>.service/.../afdesk-root.service/afdesk`.
- Zero `oomd` warnings in either context (`drift: false`, `oom_group_risk: false`, both policies `"auto"`).

---

## 4. PF-0 Check (3) — SSH Fake-Worker Run, Cgroup Membership, SSH Disconnect Survival & `disable-linger`

### Finding A (Ubuntu 24.04 `umask 0002` vs `af` Start Scope Pin Ownership Check)
When first invoking `af start` from SSH on `/home/afdesk/pf0-repo` (freshly created by `af project add`), `af start` failed:
```text
SSH_SESSION_CGROUP=0::/user.slice/user-1000.slice/session-11.scope
af: io: start scope pin: invalid start scope pin directory ownership
```
Diagnosis:
```text
SSH umask: 0002
User unit umask: 0002
775 afdesk:afdesk /home/afdesk/pf0-repo/.git/agent-flow
```
Ubuntu 24.04 defaults to `umask 0002` (`USERGROUPS_ENAB yes`), so `af project add` created `.git/agent-flow` as `0775` (`g+w`). `agentFlow`'s `crates/af-cli/src/control.rs:933` (`open_start_scope_dir`) enforces `st.st_mode & 0o022 != 0` and rejects `0775`.
After `chmod 0755 /home/afdesk/pf0-repo/.git/agent-flow`, `af start` succeeded immediately.
*(Action item for `CD-2` / core: core should create `<common>/agent-flow` with `0700`/`0755` explicitly, and `deploy/vm/provision.sh` should set `UMask=0022` in `afdesk` user units and shell profile.)*

### Operational Note B (`PR_SET_PDEATHSIG` on `af work`)
`af work` installs `PR_SET_PDEATHSIG(SIGTERM)` on itself (`crates/af-sandbox/src/supervise.rs:1687`). When launched directly as a background child of a short-lived SSH bash command (`nohup af work ... &`), exiting the SSH shell triggers `PR_SET_PDEATHSIG` on `af work`, which intentionally tears down its worker leaf. Launching `af work` via double-fork inside the SSH session (preserving `session-X.scope` before `exec`ing `af work`, so `af work` still runs its `systemd-run --user --scope` re-exec from `session-X.scope` while reparented to PID 1 / user subreaper) cleanly isolates the `Linger=yes` vs `Linger=no` test.

### Check (3a) — `Linger=yes`: Worker Joins Delegated Root & Survives SSH Disconnect (`PASS`)
```text
=== Check (3a): Start fake-worker from SSH with Linger=yes ===
State=lingering
Linger=yes
SSH_SESSION_CGROUP=0::/user.slice/user-1000.slice/session-21.scope
PREEXEC_AF_CGROUP=0::/user.slice/user-1000.slice/session-21.scope
PRE_DISCONNECT_ALIVE=true
PRE_DISCONNECT_CGROUP=0::/user.slice/user-1000.slice/user@1000.service/app.slice/afdesk-root.service/afdesk/run-01a21987-7cf2-7a7c-8c59-f4af0aa7de74/worker-1
RUN_A=01a21987-7cf2-7a7c-8c59-f4af0aa7de74
Worker A report: {"pid": 7350, "cgroup": "0::/user.slice/user-1000.slice/user@1000.service/app.slice/afdesk-root.service/afdesk/run-01a21987-7cf2-7a7c-8c59-f4af0aa7de74/worker-1"}
Active logind sessions after SSH disconnect:
5 501 namdoo - - active no -
WORKER_A_ALIVE_POST_SSH=true
WORKER_A_CGROUP_POST_SSH=0::/user.slice/user-1000.slice/user@1000.service/app.slice/afdesk-root.service/afdesk/run-01a21987-7cf2-7a7c-8c59-f4af0aa7de74/worker-1
    PID    PPID USER     STAT CMD
   7350    7342 afdesk   S    /usr/bin/python3 /tmp/pf0-fake-worker.py /tmp/pf0-
Aborting RUN_A cleanly...
{"action":"recorded","appended":[10],"claim_released":true,"run":"01a21987-7cf2-7a7c-8c59-f4af0aa7de74"}
POST_ABORT_WORKER_A_ALIVE=false
```

### Check (3b) — Disable-to-Fail (`loginctl disable-linger afdesk`): Worker Killed on SSH Disconnect (`PASS`)
```text
=== Check (3b): Disable-to-fail with loginctl disable-linger afdesk ===
Before SSH (linger=no): user@1000.service=inactive
SSH_SESSION_CGROUP=0::/user.slice/user-1000.slice/session-22.scope
PREEXEC_AF_CGROUP=0::/user.slice/user-1000.slice/session-22.scope
PRE_DISCONNECT_ALIVE=true
PRE_DISCONNECT_CGROUP=0::/user.slice/user-1000.slice/user@1000.service/app.slice/afdesk-root.service/afdesk/run-01a21988-0ee9-7cfd-a9ef-e0443bd10bef/worker-1
RUN_B=01a21988-0ee9-7cfd-a9ef-e0443bd10bef
Worker B report: {"pid": 7531, "cgroup": "0::/user.slice/user-1000.slice/user@1000.service/app.slice/afdesk-root.service/afdesk/run-01a21988-0ee9-7cfd-a9ef-e0443bd10bef/worker-1"}
Active logind sessions after SSH disconnect:
5 501 namdoo - - active no -
WORKER_B_ALIVE_POST_SSH=false (killed within 11s)
After SSH disconnect (linger=no): user@1000.service=deactivating
=== Re-enable linger and clean up RUN_B ===
State=lingering
Linger=yes
After re-enable linger: user@1000.service=active
afdesk-root.service=active
{"action":"recorded","appended":[10],"claim_released":true,"run":"01a21988-0ee9-7cfd-a9ef-e0443bd10bef"}
```

---

## 5. PF-0 Check (4) — `lsblk -o NAME,SERIAL,MOUNTPOINT` (**FAIL / BLOCKER**)

### Commands
```bash
limactl shell afdesk-pf -- lsblk -o NAME,SERIAL,MOUNTPOINT
limactl shell afdesk-pf -- lsblk -P -o NAME,TYPE,SERIAL,UUID,LABEL,MOUNTPOINT
limactl shell afdesk-pf -- bash -lc 'for d in vda vdb vdc; do echo "=== /sys/block/$d/serial ==="; cat /sys/block/$d/serial; echo ""; done; ls -la /dev/disk/by-id 2>&1 || true'
```

### Verbatim Output
```text
NAME    SERIAL MOUNTPOINT
vda            
├─vda1         /
├─vda15        /boot/efi
└─vda16        /boot
vdb            
└─vdb1         /mnt/lima-afdesk-pf-data
vdc            /mnt/lima-cidata
```
```text
NAME="vda" TYPE="disk" SERIAL="" UUID="" LABEL="" MOUNTPOINT=""
NAME="vda1" TYPE="part" SERIAL="" UUID="ce347aeb-963e-4e80-bee5-61b0a5774bae" LABEL="cloudimg-rootfs" MOUNTPOINT="/"
NAME="vda15" TYPE="part" SERIAL="" UUID="58FC-8767" LABEL="UEFI" MOUNTPOINT="/boot/efi"
NAME="vda16" TYPE="part" SERIAL="" UUID="8d2af26a-ef09-46e8-993f-096cd830adb0" LABEL="BOOT" MOUNTPOINT="/boot"
NAME="vdb" TYPE="disk" SERIAL="" UUID="" LABEL="" MOUNTPOINT=""
NAME="vdb1" TYPE="part" SERIAL="" UUID="f52aace4-af2f-44ed-a7cc-c2cbeb5c4397" LABEL="lima-afdesk-pf-d" MOUNTPOINT="/mnt/lima-afdesk-pf-data"
NAME="vdc" TYPE="disk" SERIAL="" UUID="2026-11-27-05-12-14-14" LABEL="cidata" MOUNTPOINT="/mnt/lima-cidata"
```
```text
=== /sys/block/vda/serial ===

=== /sys/block/vdb/serial ===

=== /sys/block/vdc/serial ===

ls: cannot access '/dev/disk/by-id': No such file or directory
```

### `udevadm` & `/dev/disk` Details on `vdb`
```text
E: DEVPATH=/devices/pci0000:00/0000:00:07.0/virtio3/block/vdb
E: ID_PATH=pci-0000:00:07.0
E: ID_PATH_TAG=pci-0000_00_07_0
E: ID_PART_TABLE_UUID=fc2abb68-970f-43cf-a79a-c9fd4f2886f7
E: ID_PART_TABLE_TYPE=gpt
```
`/dev/disk/` contains `by-diskseq`, `by-label`, `by-partuuid`, `by-path`, `by-uuid` — **no `by-id`**.

### Blocker Analysis & Options (per `AGENTS.md` §4 & `cloud-desk-final.md` §7.4 / §11.2 PF-0)
1. **What was attempted**: Verify PF-0 Check (4) — that an extra Lima disk attached to Ubuntu 24.04 arm64 (`vmType: vz`) exposes a non-empty, distinct block device `SERIAL` via `lsblk -o NAME,SERIAL,MOUNTPOINT` for boot-guard volume binding (`/var/lib/afdesk/binding.json` `dataVolumeSerial`).
2. **What blocked it**: Lima 2.2.0's `vz` driver does not populate Apple Virtualization.framework's `VZVirtioBlockDeviceConfiguration.blockDeviceIdentifier`, leaving `SERIAL=""` on all `vd*` devices and `/dev/disk/by-id` absent. Under §7.4 ("`quarantine` | 결속이 어긋남. 또는 결속을 읽을 수 없음, serial이 비어 있음"), boot-guard will always enter `quarantine` on Lima `vz`.
3. **Options and trade-offs**:
   - **Option 1 (Recommended — preserves §7.4 strict contract)**: Use `vmType: qemu` (install `qemu` via Homebrew, since `qemu-system-aarch64` is currently not installed on this host) for Lima rehearsal (`CD-2` / `EV-1`). Lima's QEMU driver passes `serial=lima-<diskname>` on `virtio-blk-pci`, exposing non-empty, distinct `SERIAL` values in `lsblk`, matching AWS EC2 NVMe EBS behavior where the hypervisor injects the distinct EBS Volume ID as NVMe `SERIAL`. Zero weakening of §7.4 boot-guard.
   - **Option 2**: Test Lima's `krunkit` driver (listed by `limactl start --list-drivers`) or a patched Lima `vz` setting `blockDeviceIdentifier` to see if `SERIAL` is populated without QEMU overhead.
   - **Option 3 (Requires explicit §8 design change)**: Keep `vmType: vz` and allow boot-guard on Lima to fall back to `ID_PART_TABLE_UUID` / `PARTUUID` / filesystem `UUID`. **Warning**: raw disk snapshots/clones copy GPT/FS UUIDs byte-for-byte unless explicitly regenerated, so this weakens same-host rollback detection on Lima compared to hypervisor-injected `SERIAL` and must NOT be done without explicit human design approval.
