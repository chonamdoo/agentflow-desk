# Disaster Recovery & Restore Drill Runbook (BK-1 / EV-3)

Spec reference: `design/SPEC/notes/cloud-desk-final.md` (§5.5, §7.1–7.4, §11.2 BK-1, §11.3 EV-3).

## Security Boundary: Zero AWS Credentials on the VM

- Snapshots are managed by AWS Data Lifecycle Manager (`aws/dlm-snapshot-policy.json`) with a dedicated DLM service role (`aws/dlm-iam-policy.json`).
- The Nara EC2 VM MUST have **no IAM instance profile** (or zero EC2/EBS/DLM/KMS permissions) and **no `~/.aws` or `AWS_*` variables**.
- Always run `backup-status.sh` and `restore-volume.sh` from the **operator workstation**, never from the VM.
- Verify on the VM:
  ```bash
  sudo /opt/afdesk/backup-status.sh --check-vm-no-aws-creds --check-imds
  ```

## 1. Snapshot Policy & RPO Check (§7.2, §5.5)

1. Tag the encrypted `/data` gp3 EBS volume (and **never** the root volume) with `AgentFlowDeskRole=data-volume`.
2. Create the DLM service role from `aws/dlm-iam-policy.json` (restricting KMS key access to account admins and DLM grants) and apply `aws/dlm-snapshot-policy.json` (daily 24h retain 7 + weekly 168h retain 4).
3. Check RPO from the operator workstation (exits `1` if the last completed encrypted snapshot is older than 24h or missing):
   ```bash
   deploy/vm/backup-status.sh --region ap-northeast-2 --max-age-hours 24 --json
   ```

## 2. Pre-Drill Baseline Preparation (EV-3)

Before taking the drill snapshot on the source VM, establish three states in the test repository:
1. One **completed** run (`run.done`) — record its `<common>/agent-flow/runs/<run>/ledger.jsonl` SHA-256 hash.
2. One **live** run (with fake worker).
3. One **cancelled** run (`run.aborted`).

Take a point-in-time encrypted snapshot of the `/data` volume, record the snapshot ID and elapsed time, then trigger one **estop** and open one **post-snapshot PR** on the original VM so post-snapshot divergence is verified during restore.

## 3. Drill A — New-Instance Restore

1. From the operator workstation, create an encrypted gp3 volume from the drill snapshot:
   ```bash
   deploy/vm/restore-volume.sh \
     --mode new-instance \
     --snapshot-id <snap-id> \
     --availability-zone ap-northeast-2a \
     --kms-key-id <kms-key-arn>
   ```
2. Launch a fresh Ubuntu 24.04 arm64 EC2 instance (new root volume, new `/etc/machine-id`, Security Group with 0 inbound rules, no IAM role), attach the restored volume at `/dev/sdf`, and provision with `sudo /opt/afdesk/provision.sh` (without `--init-binding`).
3. Confirm the instance boots into **`quarantine`**:
   - `cat /run/afdesk/mode` == `quarantine`
   - `/run/afdesk/start-ok` does NOT exist
   - `findmnt -n -o OPTIONS /data` contains `ro`
   - `afdesk-server.service`, `afdesk-reconcile-all.timer` are inactive
   - `tailscale serve status` is empty (reset)
   - `ps -u afdesk` shows 0 workers
4. Read-only integrity verification (before any write):
   - Compare completed run `ledger.jsonl` via `cmp` and `sha256sum` against the pre-snapshot baseline.
   - Re-hash after reading (`af status --all --board`) to confirm zero bytes changed on the read-only restored volume.

## 4. Drill B — Same-Instance Same-Period Volume Rollback

1. From the operator workstation, replace the original instance's `/data` volume with a volume created from the same-period snapshot:
   ```bash
   deploy/vm/restore-volume.sh \
     --mode same-instance-rollback \
     --snapshot-id <snap-id> \
     --availability-zone ap-northeast-2a \
     --instance-id <instance-id> \
     --kms-key-id <kms-key-arn>
   ```
2. Because the new volume has a distinct NVMe EBS `SERIAL`, verify `afdesk-boot-guard.service` rejects the binding mismatch and boots into **`quarantine`** (`/data` read-only, 0 services/workers, Serve reset).

## 5. Drill C — Controlled Adoption (`adopt`), ENOSPC Recovery & Resume

1. **Retire original first (operator action — cannot be verified automatically by the VM):**
   - Terminate the original EC2 instance.
   - Revoke the original instance's GitHub publish token and remove its Tailscale node.
   - Record evidence that the revoked GitHub token returns HTTP `401`.
2. **Enter `adopting` mode** on the restored VM (as `afdesk`):
   ```bash
   af-desk-host host adopt --original-retired <original-instance-id>
   ```
   Confirm `/run/afdesk/mode` == `adopting`, `/run/afdesk/start-ok` is absent, `/data` is `rw`, and server/timer remain stopped.
3. **Place global hold** (human-only verb):
   ```bash
   af hold --global --pause
   af status --all --board   # confirm global.hold == {"mode": "pause", "drained": true}
   ```
4. **ENOSPC fault injection & idempotent retry:**
   - Fill free space on `/data` (or inject staging ENOSPC) and run `af-desk-host host adopt --commit`.
   - Confirm command fails non-zero, mode stays `adopting`, and original `agentflow.db` is untouched (atomic staging rename did not corrupt DB).
   - Free space and re-run:
     ```bash
     af-desk-host host adopt --commit
     ```
   - Confirm `adopt` completes idempotently:
     - Unfinished QA attempts -> `unknown`, pending QA approvals voided, leases cleared.
     - `install-token` and `runner.json` reissued; all desktop/mobile/QA-node sessions wiped.
     - `/var/lib/afdesk/binding.json` updated to the new `(machineId, dataVolumeSerial)`.
     - `/run/afdesk/mode` == `boot-hold` (**never** `normal` directly) and `/run/afdesk/start-ok` created.
5. **Start/reboot into `boot-hold` and verify safety:**
   - Confirm 0 workers, 0 scheduled/bot/QA dispatches, 0 GitHub writes.
   - Confirm old `install-token`, old phone bearer session, and old GitHub token are all rejected.
   - Confirm personal assistant post-restore safety (`PA19`, `#2017`):
     - `GET /api/personal-connections/host/status` reports `lease.restorePaused == true` and `lease.activeHostId == null`.
     - **0 active `personal_web_sessions`** (`PA12`) restored (all prior web sessions transitioned to `revoked` and `<home>/personal-web-sessions/` removed).
     - **0 resurrected revoked connections/tokens** (`PA03`/`PA08`; live revocations carried forward as `removed` with permissions deleted; on a fresh instance with no prior live DB, operator must explicitly re-verify revoked connections and tokens before calling `resume-after-restore`).
     - **0 unused `personal_action_approvals`** (`PA13`; `proposed`/`pending_approval` voided as `restore_voided`, `claimed` marked `outcome_uncertain`).
     - **0 unapproved external mutations** and **0 scheduled read dispatches** while `restore_paused` is active.
   - Record how the post-snapshot PR (present on GitHub, absent in the restored ledger) appears in `af status --all --board`.
6. **Reconcile uncertain effects & human resume to `normal`:**
   - Reconcile any `outcome_uncertain` external actions (`PA13`) and in-flight runs (`POST /api/personal-connections/host/reconcile`).
   - Resume host mode to `normal`:
     ```bash
     af-desk-host host resume
     ```
     While `afdesk-server.service` is running in `boot-hold`, this calls `POST /api/host/resume`, which executes the unit's `--resume-cmd` (`/usr/bin/sudo -n /usr/local/sbin/afdesk-hostctl resume`) and restarts the server into `normal`. If the server is stopped, run `sudo -n /usr/local/sbin/afdesk-hostctl resume` directly (or let `af-desk-host host resume` invoke it).
   - Confirm server restarts into `normal` mode (personal scheduled reads remain `restore_paused` until owner explicitly confirms).
   - Explicitly confirm and resume only selected read-only scheduled jobs:
     ```bash
     POST /api/personal-connections/host/resume-after-restore
     # body: { "hostId": "<vm-id>", "hostKind": "dedicated_vm", "confirmOwner": true, "resumeJobIds": ["<job-id>"] }
     ```
     Verify unselected jobs remain `job_restore_paused` and revoked-connection jobs are rejected (`409 connection_revoked`).

## 6. Evidence Capture Checklist (EV-3)

Record in `docs/evidence/135/`, keeping **static contract checks** strictly separate from **live restore measurements**:
- **Static / offline contract checks** (seconds, no cloud I/O): `bash deploy/vm/test-static.sh`, `bash deploy/vm/test-bk1.sh`, `python3 tools/dev-check.py --parallel server -p af-desk-server --test s8_bundle_5 -- personal_host_recovery::`.
- **Live restore drill elapsed timings** (wall-clock minutes on real VM/EBS): snapshot creation, volume creation, boot to `quarantine`, read-only `cmp`, `adopt --commit`, `host resume`, and `resume-after-restore`.
- Output of `deploy/vm/backup-status.sh --json` (last successful snapshot timestamp).
- Output of `sudo /opt/afdesk/backup-status.sh --check-vm-no-aws-creds --check-imds`.
- First-week actual AWS billing breakdown vs §5.5 estimate (`t4g.xlarge`, 30GB root gp3, 100GB data gp3, incremental snapshot GB).
