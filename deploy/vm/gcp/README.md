# Nara GCP Compute Engine Deployment (`asia-northeast3` Seoul)

Provisioning, VPC zero-ingress firewall, encrypted `/data` snapshot scheduling, RPO checks, and snapshot-to-disk restore scripts for running Nara on a single Ubuntu 24.04 Compute Engine VM in Seoul (`asia-northeast3`), reusing [`../provision.sh`](../provision.sh), [`../afdesk-hostctl`](../afdesk-hostctl), [`../systemd/`](../systemd/), and [`../firewall/nftables-afdesk.conf`](../firewall/nftables-afdesk.conf).

Spec reference: [`design/SPEC/notes/cloud-desk-final.md`](../../../design/SPEC/notes/cloud-desk-final.md) (§3.3–3.6, §5.1–5.3, §6.3, §7.1–7.4, §11.2 BK-1, §11.3 EV-3).

## 1. Google Developer Program Credit & Cost Guidance

- **Billing budget & alerts first:** Before creating any GCE resources, set a GCP Billing Budget on the Developer Program credit billing account with 50% / 80% / 100% alerts so compute, disk, and egress never overshoot the credit tier.
- **Recommended Seoul (`asia-northeast3-a`) sizing:**
  - Machine type: `e2-standard-4` (4 vCPU, 16 GB RAM, `ubuntu-2404-lts-amd64`) for concurrent builds/tests, or `e2-standard-2` during initial setup/rehearsal. For arm64 (`t2a-standard-4`), check zone capacity first (`create-vm.sh` auto-selects `ubuntu-2404-lts-arm64` for `t2a-*` / `c4a-*`).
  - Storage: `30GB` `pd-balanced` boot disk (`auto-delete=yes`) + `100GB` `pd-balanced` `/data` persistent disk (`auto-delete=no`, labeled `agentflow-desk-role=data-volume`).
  - Avoid unnecessary static external IP reservations when ephemeral outbound or Cloud NAT (`--no-address`) suffices, and stop the VM during prolonged idle windows (the `/data` persistent disk retains repos, SQLite DB, and ledgers across VM stops).
- **Zero-cost offline verification:** Test all script changes locally with `--dry-run` and `bash deploy/vm/test-gcp.sh` before running any live `gcloud` provisioning.

## 2. Security Boundaries

1. **Zero public ingress (`firewall-zero-ingress.sh` + `nftables-afdesk.conf`):**
   - `firewall-zero-ingress.sh` creates a priority-`100` VPC `INGRESS` `DENY` (`rules=all`, `0.0.0.0/0`) targeting network tag `afdesk-vm` (overriding default VPC rules like `default-allow-ssh` at priority `65534`), and `--check` audits that zero unshadowed `ALLOW` ingress rules reach `afdesk-vm`.
   - Inside the guest, `firewall/nftables-afdesk.conf` stays vendor-neutral (`lo`, `established,related`, `tailscale0` TCP `22`/`443`, and WireGuard UDP `41641`). On GCP, pass `--gcp-iap-ssh` to `provision.sh` to add `ip saddr 35.235.240.0/20 tcp dport 22 accept` inside the guest; the VPC priority-`100` `DENY` blocks IAP SSH at all times except during the temporary priority-`90` window in `cloud-host.sh up` and `deploy`.
2. **Zero GCP credentials on the VM (`--no-service-account --no-scopes`):**
   - `create-vm.sh` attaches no service account and no OAuth scopes to the VM.
   - `snapshot-schedule.sh`, `backup-status.sh`, and `restore-volume.sh` run only from the **operator workstation**, never on the VM as `afdesk`.
   - Verify on the VM with `sudo /opt/afdesk/gcp/backup-status.sh --check-vm-no-gcp-creds --check-metadata`.
3. **Volume separation & `lsblk SERIAL` binding (`device-name=afdesk-data`):**
   - `create-vm.sh` attaches the `/data` disk with `device-name=afdesk-data`, exposing `/dev/disk/by-id/google-afdesk-data` and a non-empty `lsblk -ndo SERIAL` for `afdesk-boot-guard`.
   - On `same-instance-rollback`, GCE derives `lsblk SERIAL` from the attachment `device-name`, so `restore-volume.sh` defaults `--device-name` to the restored disk name (distinct from `afdesk-data`) to guarantee `afdesk-boot-guard` enters `quarantine` until `af-desk-host host adopt` runs.

## 3. UD2 API-Key Auth Checklist (Remote VM)

Per `design/DESIGN.md` §0.5 (UD2) and `design/SPEC/notes/cloud-desk-final.md` §5.1:

- [ ] **Workers use provider API keys (`ANTHROPIC_API_KEY`, OpenAI API key)** with dedicated prepaid / hard spending caps — never personal subscription logins unless the operator explicitly accepts provider ToS.
- [ ] **Never copy Mac subscription OAuth/session files** (`~/.claude*`, `~/.codex/auth.json`) onto the VM or commit any API keys/tokens to git.
- [ ] **Keep all credentials on the root volume** (excluded from `/data` snapshots) and never store API keys or tokens inside `/data` or `agentflow-desk` git repositories.
- [ ] **GitHub write token** lives only in `/etc/afdesk/git-credential` (`afdesk:afdesk`, `0400`, root volume) and is injected only into `af publish` child processes (never `process.env`, worker envs, or `.git/config`).
- Fresh GCP hosts without that file start without publish credentials. To enable publishing, install the scoped credential first, remove `/etc/systemd/user/afdesk-server.service.d/no-publish.conf`, then run `systemctl --user daemon-reload` and `systemctl --user restart afdesk-server` as `afdesk`. A missing or invalid configured credential still stops startup.
- [ ] **Zero GCP credentials on the VM:** no `~/.config/gcloud`, no `GOOGLE_APPLICATION_CREDENTIALS`, and no attached GCE service account.

## 4. Provisioning & Backup Workflow

```bash
# 0. Offline dry-run & contract suite (zero cloud calls)
sh deploy/vm/test-gcp.sh
deploy/vm/gcp/firewall-zero-ingress.sh --project <gcp-project> --dry-run
deploy/vm/gcp/create-vm.sh --project <gcp-project> --dry-run
deploy/vm/gcp/snapshot-schedule.sh --project <gcp-project> --dry-run

# One-command end-to-end launcher (provisions VM, builds pure-Rust server via IAP,
# joins Tailscale, locks down zero public ingress, and registers <desk-home>/cloud-hosts.json
# for the desktop app 로컬 / 클라우드 target switcher):
deploy/vm/gcp/cloud-host.sh up --project <gcp-project>
deploy/vm/gcp/cloud-host.sh stop --project <gcp-project>
deploy/vm/gcp/cloud-host.sh start --project <gcp-project>
deploy/vm/gcp/cloud-host.sh status --project <gcp-project>
# Update the server on a registered VM (see "Updating the server" below)
deploy/vm/gcp/cloud-host.sh deploy --project <gcp-project> --dry-run
deploy/vm/gcp/cloud-host.sh deploy --project <gcp-project>
# 1. Operator workstation: enforce 0 public ingress on tag afdesk-vm
deploy/vm/gcp/firewall-zero-ingress.sh --project <gcp-project> --network default --tag afdesk-vm

# 2. Operator workstation: create /data disk + Ubuntu 24.04 VM in asia-northeast3-a
deploy/vm/gcp/create-vm.sh --project <gcp-project> --zone asia-northeast3-a

# 3. GCE supports one schedule per disk. Keep daily /data snapshots for 28 days.
deploy/vm/gcp/snapshot-schedule.sh --project <gcp-project> --region asia-northeast3 --zone asia-northeast3-a --disk afdesk-vm-data

# 4. Inside the VM (first boot only when /data is unformatted):
sudo mkfs.ext4 -L afdesk-data /dev/disk/by-id/google-afdesk-data
lsblk -ndo SERIAL /dev/disk/by-id/google-afdesk-data
sudo /opt/afdesk/provision.sh --gcp-iap-ssh --init-binding --data-device /dev/disk/by-id/google-afdesk-data
# Existing GCP VM one-time migration (copy full deploy/vm directory over Tailscale first):
tar -C deploy/vm -cf - . | ssh <user>@<tailscale-ip> 'rm -rf /tmp/afdesk-vm && mkdir -p /tmp/afdesk-vm && tar -C /tmp/afdesk-vm -xf - && sudo cp -a /tmp/afdesk-vm/. /opt/afdesk/ && sudo chown -R root:root /opt/afdesk && sudo chmod 0755 /opt/afdesk/provision.sh && sudo /opt/afdesk/provision.sh --gcp-iap-ssh && rm -rf /tmp/afdesk-vm'
sudo /opt/afdesk/gcp/backup-status.sh --check-vm-no-gcp-creds --check-metadata
sudo /opt/afdesk/provision.sh --check
sudo /opt/afdesk/check-scope.sh
sudo /opt/afdesk/check-sockets.sh
sudo /opt/afdesk/check-state-root.sh

# 5. Operator workstation: verify RPO <= 24h and practice restore drill
deploy/vm/gcp/backup-status.sh --project <gcp-project> --region asia-northeast3 --max-age-hours 24 --json
deploy/vm/gcp/restore-volume.sh --dry-run --mode new-instance --snapshot <snap-name> --zone asia-northeast3-a --project <gcp-project>
```

## 5. Updating the server

`cloud-host.sh deploy` builds the checked-out commit on the VM and passes the bundle to `afdesk-hostctl deploy`. Release rules, exit codes, and recovery are in [`../README.md`](../README.md). Existing VMs with a custom `--instance` name that still use network tag `afdesk-vm` must pass `--tag afdesk-vm` explicitly to `cloud-host.sh`.

1. Check out a commit that is on the first-parent history of `origin/main`, in a full clone. Any other commit is refused.
2. Run with `--dry-run` first. It makes no cloud call.
3. The command opens the IAP SSH firewall rule, builds, deploys, deletes the rule, and then runs `firewall-zero-ingress.sh --check`. If the command is killed before it deletes the rule, delete it by hand and run the check again.
4. The exit code is the one from `afdesk-hostctl deploy`: `3` means the previous release is running again, `4` means the server is stopped and waits for a person. `5` means the deploy succeeded but the firewall rule could not be deleted or checked: delete the rule by hand and run the check again. When both fail, the exit code is the one from the deploy and the output has a `FAIL:` line about the rule.

Use `--init-layout` once, on a VM that was installed before releases existed. It runs `provision.sh` before the deploy. `provision.sh` refuses when a run is active.
