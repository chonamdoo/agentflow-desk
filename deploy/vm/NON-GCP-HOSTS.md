# 비-GCP 호스트 확장 · GCP 서울 운영 가이드

이 문서는 Nara 서버를 GCP 외 호스트(베어메탈 Linux 미니서버, AWS EC2, Mac Mini)로 확장하는 절차와 GCP 서울 VM 운영·비용 제어 방법을 정리한다. 모든 원격 호스트는 사설 tailnet 안의 `127.0.0.1` 루프백 바인딩과 공인 인바운드 0 원칙(`CONTRACTS.md` §7.6, §28)을 유지한다.

- 공통 프로비저닝·부팅 가드·릴리스 규칙: [`README.md`](README.md)
- GCP 서울 VM 상세 런북: [`gcp/README.md`](gcp/README.md)
- 백업 복구 리허설(BK-1 / EV-3): [`RESTORE-DRILL.md`](RESTORE-DRILL.md)
- 원격 진입·기능 표지 계약 정본: [`design/SPEC/CONTRACTS.md`](../../design/SPEC/CONTRACTS.md) (§7.6, §28)

---

## 1. 지원 호스트 유형 비교

서버는 `GET /api/snapshot`의 `capabilities`로 각 호스트의 실행 능력을 알린다(`CONTRACTS.md` §28). 데스크톱 클라이언트는 `~/.agentflow-desk/cloud-hosts.json`(`0600`)에 등록한 `provider`와 호스트별 기능 표지를 기준으로 작업을 배정한다.

| 호스트 유형 | OS | `provider` 값 | `ssh-attach` 활성화 방식 | `host.managed_coding_worker` | `host.mobile_qa` | 추천 용도 |
|---|---|---|---|---|---|---|
| Local Mac | macOS | `-` (`activeTarget: "local"`) | 기본 꺼짐 (필요 시 `--enable-ssh-attach`) | 불가 (`unsupported_platform`) | 지원 (`adb` 또는 `xcrun --find simctl` 필수) | 로컬 대화형 CLI, 코드 리뷰, 로컬 모바일 QA |
| GCP Seoul VM (`asia-northeast3`) | Ubuntu 24.04 | `gcp` | `--headless-host` (`AFDESK_HEADLESS_HOST=1`) | 지원 (Linux Landlock ABI ≥ 6 + `af` 필수) | 불가 (`unsupported_platform`) | 탄력적 클라우드 관리형 코딩 워커, 공장 루프 |
| AWS EC2 (`ap-northeast-2`) | Ubuntu 24.04 | `aws` | `--headless-host` (`AFDESK_HEADLESS_HOST=1`) | 지원 (Linux Landlock ABI ≥ 6 + `af` 필수) | 불가 (`unsupported_platform`) | 상시 클라우드 관리형 코딩 워커, EBS DLM 백업 |
| 베어메탈 Linux 미니서버 (예: Ryzen 5800H·6800H, 32GB, 1TB) | Ubuntu 24.04 | `linux-host` | `--headless-host` (`AFDESK_HEADLESS_HOST=1`) | 지원 (Linux Landlock ABI ≥ 6 + `af` 필수) | 불가 (`unsupported_platform`) | 고정비 상시 관리형 코딩 워커, 장기 원장·세션 보관 |
| Mac Mini (Apple Silicon) | macOS | `macos-host` | `--enable-ssh-attach` (`AFDESK_ENABLE_SSH_ATTACH=1`) | 불가 (`unsupported_platform`) | 지원 (`adb` 또는 `xcrun --find simctl` 필수) | 상시 iOS Simulator / Android Emulator QA 노드, 대화형 CLI·리뷰 |

- **`host.managed_coding_worker` 판정 규칙**: Linux에서 `af` CLI가 실행 가능하고 커널 Landlock ABI `>= 6`을 확인하면 `available`이다. Linux에서 둘 중 하나가 빠지면 `missing_dependency`, 비-Linux 호스트는 `unsupported_platform`이다.
- **`host.mobile_qa` 판정 규칙**: macOS에서 `adb`가 실행 가능하거나 `xcrun --find simctl`이 성공하면 `available`이다. macOS에서 둘 다 없으면 `missing_dependency`, 비-macOS 호스트는 `unsupported_platform`이다.
- **공통 G9 진입 경계 (`CONTRACTS.md` §7.6)**: `--headless-host`와 `--enable-ssh-attach` 모두 `127.0.0.1:4327` 루프백에만 바인딩한다. `ssh-attach`는 `desktop:attach` 범위 기기 세션 쿠키만 수락하고 설치 토큰, LAN `0.0.0.0` 바인딩, Tailscale Funnel을 허용하지 않는다.

---

## 2. 시나리오 1: 베어메탈 Linux 미니서버 (Ubuntu 24.04)

가정·사무실에 상시 켜 두는 미니서버(예: Ryzen 5800H·6800H, RAM 32GB, NVMe 1TB)에 GCP·AWS와 동일한 `provision.sh`와 `afdesk-boot-guard`를 적용한다.

### 2.1 디스크·프로비저닝·Tailscale 설정

1. **별도 `/data` 블록 장치 확인**: 루트 볼륨과 분리된 데이터 디스크(또는 별도 NVMe 디스크)를 준비하고 `lsblk -ndo SERIAL <dev>`가 비어 있지 않은지 확인한다. `afdesk-boot-guard`는 시리얼이 비어 있으면 `quarantine`으로 잠근다.
2. **파일시스템 생성(최초 1회)**:
   ```bash
   sudo mkfs.ext4 -L afdesk-data /dev/disk/by-id/<data-disk-id>
   ```
3. **`provision.sh` 실행 (`--gcp-iap-ssh` 제외)**:
   - 저장소의 `deploy/vm` 디렉터리를 `/opt/afdesk`로 복사하고, `af-desk-server`·`af-desk-host`·`af` 바이너리를 배치한 뒤 아래 명령을 실행한다.
   - `--gcp-iap-ssh`를 넘기지 않으므로 [`firewall/nftables-afdesk.conf`](firewall/nftables-afdesk.conf)가 `lo`, `established,related`, `tailscale0` TCP `22`/`443`, WireGuard UDP `41641`만 허용하는 규칙을 그대로 유지한다.
   ```bash
   sudo /opt/afdesk/provision.sh --init-binding --data-device /dev/disk/by-id/<data-disk-id>
   ```
4. **SSH 키 설치**: 운영자 Mac에서 전용 키 2종(`id_ed25519_attach`, `id_ed25519_cli`)을 만든 뒤 [`ssh/authorized_keys.template`](ssh/authorized_keys.template) 형식으로 `/etc/ssh/authorized_keys.d/afdesk`(`root:root 0644`)에 넣는다. `desktop:attach` 키는 반드시 `restrict,port-forwarding,permitopen="127.0.0.1:4327",command="/usr/local/bin/af-desk-host session issue --scope desktop:attach --json"`으로 제한한다.
5. **Tailscale 가입 및 검증**:
   ```bash
   sudo tailscale up --ssh=false
   sudo /opt/afdesk/provision.sh --check
   sudo /opt/afdesk/check-scope.sh
   sudo /opt/afdesk/check-sockets.sh
   sudo /opt/afdesk/check-state-root.sh
   sudo -n /usr/local/sbin/afdesk-hostctl resume
   ```
   - Tailscale Admin Console에는 [`tailnet-acl.hujson`](tailnet-acl.hujson)을 적용해 소유자만 `22`/`443`에 접근하게 닫는다.

### 2.2 `cloud-hosts.json` 예시 (`linux-host`)

운영자 Mac의 `~/.agentflow-desk/cloud-hosts.json`(`0600`)에 아래 항목을 추가한다.

```json
{
  "activeTarget": "local",
  "hosts": [
    {
      "id": "home-linux-mini",
      "label": "베어메탈 Linux 미니서버",
      "destination": "afdesk@100.x.y.z",
      "sshKey": "/Users/<you>/.agentflow-desk/cloud-hosts/home-linux-mini/id_ed25519_attach",
      "attachPort": 4327,
      "provider": "linux-host",
      "region": "home-lan",
      "instanceName": "ryzen-mini-01"
    }
  ]
}
```

### 2.3 `/data` 1TB 공유 `CARGO_TARGET_DIR` 및 `cargo-sweep` 관리

1TB `/data` 공간에 공유 빌드 캐시를 두면 여러 워크트리의 Rust 증분 빌드 시간과 중복 디스크 사용량을 크게 줄일 수 있다.

1. **캐시 디렉터리 분리**: `/data/cache/cargo-target`을 만들고 `/data/repos`, `/data/af-state`, `/data/desk-home`과 구분한다. 외부 백업·스냅샷 작업에서는 `/data/cache/`를 제외한다.
   ```bash
   sudo install -d -m 0755 -o afdesk -g afdesk /data/cache/cargo-target
   ```
2. **환경 변수 지정**: 빌드 셸이나 CI/사용자 프로파일에서 `export CARGO_TARGET_DIR=/data/cache/cargo-target`을 설정한다.
3. **주기적 `cargo-sweep` 정리**: 오래된 아티팩트가 디스크를 잠식하지 않도록 주 1회 정리한다.
   ```bash
   CARGO_TARGET_DIR=/data/cache/cargo-target cargo sweep --time 14
   df -h / /data
   ```
   - `cargo sweep --time 14`는 최근 14일간 쓰지 않은 빌드 산출물만 지우며, `/opt/afdesk/releases/`의 배포 바이너리와 `/data/af-state`·`/data/desk-home`은 건드리지 않는다.

### 2.4 에이전트·원장·세션 기록 6개월 이상 유지 정책 (`Q5`)

베어메탈 미니서버와 클라우드 VM 모두 **에이전트 원장과 세션 대화 기록을 시간 경과로 자동 삭제하지 않는다.** 운영자는 자동 정리 대상과 장기 보관 대상을 아래 기준으로 구분해 관리한다.

| 데이터 종류 | 위치 | 자동 삭제 여부 | 6개월+ 운영 정책 |
|---|---|---|---|
| `af` 코딩 실행 원장 | `/data/af-state`, 각 저장소 `.git/agent-flow/runs/<run>/ledger.jsonl` · `control.jsonl` | **없음 (영구 보존)** | 라이브 `/data`에 그대로 유지. `af gc`는 끝난 워크트리만 정리하며 원장을 지우지 않는다. |
| 서버 DB 세션·메시지·턴·봇·공장 장부 | `/data/desk-home/agentflow.db` | **없음 (영구 보존)** | 사용자가 명시적으로 삭제·정리를 요청한 경우만 제거(`server-rs/crates/af-desk-server/src/storage_maintenance_task.rs`). |
| 실시간 스트림 `events` 테이블 | `agentflow.db` 내 `events` | 단기 정리 | 최소 7일(`EVENTS_MIN_RETAIN_DAYS = 7`)과 최소 10,000행(`EVENTS_MIN_RETAIN_ROWS = 10_000`)을 남기고 소비 완료된 오래된 스트림 이벤트만 정리(`server-rs/crates/af-desk-db-base/src/storage_maintenance.rs`). 대화·원장 원본은 유지. |
| 임시 첨부·봇 스크린샷 | `/data/desk-home` 하위 임시 디렉터리 | 단기 정리 | 임시 첨부 24시간(`TEMP_ATTACHMENT_TTL_MS`), 봇 스크린샷 14일(`BOT_SCREENSHOT_TTL_MS`, `estop` 시 보류). |
| OS·서비스 로그 | `systemd-journald` | 로테이션 권장 | `SystemMaxUse=2G`, `MaxRetentionSec=30day` 등으로 로테이션해도 원장·세션 DB 기록은 사라지지 않는다. |
| 장애 복구 스냅샷·오프사이트 백업 | AWS DLM / GCP 스냅샷 / 외부 백업 저장소 | 주기별 순환 | 스냅샷 보관 주기(28일)는 "시점 복구 창"이지 라이브 DB 삭제 주기가 아니다. 6개월 이상 과거 시점 복구가 필요하면 월 1회 SQLite `VACUUM INTO` 사본과 `/data/af-state` 암호화 아카이브를 6~12개월 별도 보관한다. |

- **루트 볼륨 제외 원칙 유지**: 월간 아카이브나 스냅샷에는 `/data/af-state`와 `/data/desk-home/agentflow.db`만 포함하고, 루트 볼륨의 `/etc/afdesk/git-credential`·`/etc/ssh/authorized_keys.d/afdesk`·`/var/lib/afdesk/binding.json`·`/var/lib/afdesk/profiles`·`/var/lib/afdesk/agy-gated`는 제외한다. 기본 `/home/afdesk/.agentflow-desk/profiles`와 `/home/afdesk/.agentflow-desk/agy-gated`는 부팅 시 루트 볼륨 `/var/lib/afdesk/{profiles,agy-gated}`(`0700`)에서 바인드 마운트되므로 N-계정 CLI 자격증명이 `/data` 스냅샷에 포함되지 않는다. 사용자 정의 `profileDir`을 `/data` 하위로 지정하면 스냅샷에 포함되므로 기본 경로 밖 `/data` 지정은 금지한다. 기존 VM의 `/data/desk-home/{profiles,agy-gated}`가 비어 있지 않으면 `afdesk-hostctl`이 마운트를 거부하므로 `afdesk-server.service`를 중지한 뒤 파일을 `/var/lib/afdesk/{profiles,agy-gated}`(`afdesk:afdesk 0700`)로 옮기고 `/data/desk-home/{profiles,agy-gated}`를 비운 다음 `provision.sh`를 재실행하며, 기존 28일 `/data` 스냅샷에 남아 있을 수 있는 자격증명은 폐기·재로그인한다.

---

## 3. 시나리오 2: AWS EC2 (Ubuntu 24.04, `ap-northeast-2` 서울)

AWS 서울 리전(`ap-northeast-2`)에 단일 소유자 Ubuntu 24.04 EC2 인스턴스를 띄우고 EBS `/data` 볼륨과 DLM 28일 스냅샷을 연결한다.

### 3.1 네트워크·IAM·스토리지 경계

1. **인바운드 0 Security Group**: 인바운드 규칙을 **0개**로 비우고 아웃바운드만 허용한다. 접속은 Tailscale(`tailscale0` TCP `22`/`443`)으로만 받는다.
2. **IAM Instance Profile 미부착**: VM에 IAM 역할을 붙이지 않고 `~/.aws`·`AWS_*` 환경 변수도 두지 않는다(VM 내부 AWS 자격증명 0건).
3. **EBS `/data` 볼륨 분리**:
   - 루트 볼륨: 30GB 암호화 `gp3` (OS, `systemd`, `/etc/afdesk/`, `/var/lib/afdesk/profiles`, `/var/lib/afdesk/agy-gated`, SSH 키 — 스냅샷 제외).
   - 데이터 볼륨(`/data`): 100GB 이상 암호화 `gp3`, 태그 `AgentFlowDeskRole=data-volume` 부착(인스턴스 종료 시 유지).
4. **DLM 28일 스냅샷 정책 연결**: 운영자 워크스테이션에서 [`aws/dlm-iam-policy.json`](aws/dlm-iam-policy.json) 전용 서비스 역할을 만들고 [`aws/dlm-snapshot-policy.json`](aws/dlm-snapshot-policy.json)(일 7회 + 주 4회 = 28일 보관)을 적용한다.

### 3.2 프로비저닝 및 검증

1. 데이터 볼륨 장치(`/dev/nvme1n1` 등)의 `lsblk -ndo SERIAL`을 확인하고 최초 1회 ext4로 포맷한다.
   ```bash
   sudo mkfs.ext4 -L afdesk-data /dev/nvme1n1
   ```
2. `provision.sh`를 `--gcp-iap-ssh` 없이 실행한다.
   ```bash
   sudo /opt/afdesk/provision.sh --init-binding --data-device /dev/nvme1n1
   ```
3. VM 내부 무자격증명과 소켓·스코프를 검증하고 `boot-hold`를 해제한다.
   ```bash
   sudo /opt/afdesk/backup-status.sh --check-vm-no-aws-creds --check-imds
   sudo /opt/afdesk/provision.sh --check
   sudo /opt/afdesk/check-scope.sh
   sudo /opt/afdesk/check-sockets.sh
   sudo /opt/afdesk/check-state-root.sh
   sudo -n /usr/local/sbin/afdesk-hostctl resume
   ```
4. 운영자 워크스테이션에서 스냅샷 RPO(`<= 24h`)를 확인한다.
   ```bash
   deploy/vm/backup-status.sh --region ap-northeast-2 --max-age-hours 24 --json
   ```

### 3.3 `cloud-hosts.json` 예시 (`aws`)

```json
{
  "activeTarget": "local",
  "hosts": [
    {
      "id": "aws-seoul",
      "label": "서울 클라우드 (AWS)",
      "destination": "afdesk@100.x.y.z",
      "sshKey": "/Users/<you>/.agentflow-desk/cloud-hosts/aws-seoul/id_ed25519_attach",
      "attachPort": 4327,
      "provider": "aws",
      "region": "ap-northeast-2a",
      "accountOrProject": "<aws-account-id>",
      "instanceName": "afdesk-ec2-seoul"
    }
  ]
}
```

---

## 4. 시나리오 3: Mac Mini (macOS Apple Silicon)

Mac Mini는 Linux `afdesk-boot-guard` 없이 `--enable-ssh-attach`만 단독으로 켜 원격 데스크톱 연결과 모바일 QA 노드를 제공한다.

### 4.1 `--enable-ssh-attach` 단독 활성화

- `af-desk-server`는 기본 상태에서 `ssh-attach`를 닫아 둔다. Mac Mini에서는 `--headless-host`나 `--host-mode-file`을 넘기지 않고 `--enable-ssh-attach`(또는 환경 변수 `AFDESK_ENABLE_SSH_ATTACH=1`)만 켠다.
- 비헤드리스 `normal` 호스트에서도 G9 경계는 동일하게 적용된다.
  - 리스너는 `127.0.0.1:4327` 루프백에만 연다(`--attach-port`로 변경 가능).
  - `desktop:attach` 범위 기기 세션 쿠키만 수락하며 설치 토큰은 거절한다.
  - `/mcp`, `/api/shutdown`, `/api/secrets`, `/api/files`, `/api/directories`, `/api/fs`, `/api/lsp/*`는 차단 상태를 유지한다.
- 실행 예:
  ```bash
  AFDESK_ENABLE_SSH_ATTACH=1 /usr/local/bin/af-desk-server \
    --port 4317 \
    --attach-port 4327 \
    --home "$HOME/.agentflow-desk" \
    --enable-ssh-attach
  ```
- macOS 원격 로그인(SSH)을 켤 때는 비밀번호 로그인(`PasswordAuthentication no`)과 루트 로그인(`PermitRootLogin no`)을 끄고, `~/.ssh/authorized_keys`의 `desktop:attach` 키에 아래 제한을 둔다.
  ```text
  restrict,port-forwarding,permitopen="127.0.0.1:4327",command="/usr/local/bin/af-desk-host session issue --scope desktop:attach --json" ssh-ed25519 <ATTACH_PUBKEY> afdesk-desktop-attach
  ```

### 4.2 `cloud-hosts.json` 예시 (`macos-host`)

```json
{
  "activeTarget": "local",
  "hosts": [
    {
      "id": "mac-mini-qa",
      "label": "Mac Mini (모바일 QA)",
      "destination": "<mac-user>@100.x.y.z",
      "sshKey": "/Users/<you>/.agentflow-desk/cloud-hosts/mac-mini-qa/id_ed25519_attach",
      "attachPort": 4327,
      "provider": "macos-host",
      "region": "office-mac",
      "instanceName": "mac-mini-m4"
    }
  ]
}
```

### 4.3 `af-qa-node` 페어링으로 iOS Simulator / Android Emulator 연동

Linux 호스트(GCP/AWS/베어메탈)가 실행한 코딩 작업의 모바일 QA를 Mac Mini에 위임하려면 `af-qa-node`(`qa-node` 바이너리)를 페어링한다.

1. **사전 도구 확인**: Mac Mini에 Xcode(`xcrun --find simctl`) 및 Android SDK(`adb`)를 설치한다.
2. **Tailscale ACL 확인**: [`tailnet-acl.hujson`](tailnet-acl.hujson)에서 `tag:qa-node`는 대상 서버(`tag:afdesk-vm:443`)의 HTTPS 경로(`/api/qa-node/*`, `GET /api/health`)만 허용한다(`CONTRACTS.md` §7.6).
3. **페어링 및 실행**: 대상 Desk 서버에서 페어링 코드를 발급받은 뒤 Mac Mini에서 아래 순서로 실행한다.
   ```bash
   qa-node pair \
     --url https://<desk-tailnet-host> \
     --code <pair-code> \
     --node-id mac-mini-qa \
     --platform ios \
     --platform android
   qa-node status
   qa-node run
   ```

### 4.4 macOS에서 `--managed` 워커가 비활성인 이유와 역할 분담

- **비활성 사유 (`unsupported_platform`)**: 관리형 코딩 워커(`--managed`)는 Linux 커널의 cgroup v2 프로세스 트리 격리와 Landlock ABI `>= 6` 파일시스템 쓰기 제약을 전제로 동작한다. macOS 커널은 이 격리를 제공하지 않으므로 서버는 `host.managed_coding_worker`를 항상 `{"state": "unavailable", "reason": "unsupported_platform"}`로 보고한다.
- **권장 역할 분담**:
  - **Mac Mini (`macos-host`)**: 대화형 CLI 세션, 코드 리뷰, iOS Simulator / Android Emulator 모바일 QA(`host.mobile_qa: available`), `qa-node` 실행.
  - **Linux 호스트 (`gcp` / `aws` / `linux-host`)**: `--managed` 코딩 워커, 공장 루프, 장시간 자율 빌드·검증.

---

## 5. GCP 서울 운영 · 비용 제어 팁

GCP 서울 VM(`asia-northeast3-a`)의 초기 구축과 배포 명령은 [`gcp/README.md`](gcp/README.md)를 따르고, 일상 운영에서는 아래 네 가지로 비용과 복구 시간을 줄인다.

### 5.1 공유 `CARGO_TARGET_DIR=/var/cache/afdesk/target` 유지

[`gcp/cloud-host.sh`](gcp/cloud-host.sh)는 원격 빌드(`up`·`deploy`) 시 `CARGO_TARGET_DIR=/var/cache/afdesk/target`을 기본으로 지정한다. 이 디렉터리를 유지하면 서버 업데이트(`cloud-host.sh deploy`) 때 전체 재컴파일 대신 증분 빌드만 수행해 빌드 시간과 vCPU 사용량을 줄인다.

### 5.2 `cargo-sweep`으로 루트 볼륨 디스크 관리

`/var/cache/afdesk/target`은 루트 볼륨(기본 30GB)에 위치하므로, 여러 번 배포한 뒤에는 오래된 아티팩트를 정리해 디스크 부족을 막는다.

```bash
sudo env CARGO_TARGET_DIR=/var/cache/afdesk/target cargo sweep --time 14
df -h / /data
```

- 릴리스 바이너리는 `/opt/afdesk/releases/<version>-<sha8>/`에 별도 보관되므로 `cargo-sweep`을 실행해도 가동 중인 `afdesk-server.service`에는 영향이 없다.

### 5.3 유휴 시 VM 중지 및 재개

작업이 없는 야간·주말에 VM을 중지하면 컴퓨트 과금이 멈추고 `/data` 영구 디스크(`auto-delete=no`)의 저장소·원장·DB는 그대로 보존된다.

```bash
# 중지 (cloud-host.sh 래퍼 또는 직접 gcloud 실행)
deploy/vm/gcp/cloud-host.sh stop --project <gcp-project>
# 동일 명령: gcloud compute instances stop afdesk-vm --project=<gcp-project> --zone=asia-northeast3-a

# 재개
deploy/vm/gcp/cloud-host.sh start --project <gcp-project>
# 동일 명령: gcloud compute instances start afdesk-vm --project=<gcp-project> --zone=asia-northeast3-a
```

- VM이 다시 켜지면 `afdesk-boot-guard`가 안전을 위해 `boot-hold` 모드로 시작한다. `af-desk-host host status --json`으로 상태를 확인한 뒤 `af-desk-host host resume`(또는 `sudo -n /usr/local/sbin/afdesk-hostctl resume`)으로 `normal`로 전환한다.

### 5.4 첫 `cloud-host.sh up` 중 Tailscale 승인 타임아웃 복구 (1분 재개)

최초 `cloud-host.sh up` 실행 중 `tailscale up --ssh=false --qr=false --timeout=20m` 승인 대기에서 20분이 지나 중단되면, VM에는 `/var/lib/afdesk/init-binding-pending`(`0600`)에 `serial=<SERIAL>`과 `uuid=<UUID>`가 기록된 상태로 남는다. 재시도 시 `cloud-host.sh`는 기존 디스크의 데이터 보호를 위해 자동 포맷을 거부한다.

아래 3단계로 1분 안에 안전하게 재개한다.

1. **pending 파일에서 `serial`과 `uuid` 확인**:
   ```bash
   sudo cat /var/lib/afdesk/init-binding-pending
   ```
2. **ext4 파일시스템 상태 확인 및 미포맷 시 기록된 UUID로 포맷**:
   ```bash
   sudo blkid /dev/disk/by-id/google-afdesk-data
   # 출력에 TYPE="ext4"가 없을 때만, 위 파일의 <UUID> 그대로 포맷:
   sudo mkfs.ext4 -L afdesk-data -U <UUID> /dev/disk/by-id/google-afdesk-data
   ```
   - 이미 같은 `<UUID>`의 `ext4` 파일시스템이 있다면 포맷 단계를 건너뛴다.
3. **Tailscale 승인 후 `cloud-host.sh up` 재실행**:
   - VM에서 미리 `sudo tailscale up --ssh=false`로 웹 승인을 마치거나(또는 운영자 워크스테이션에 `AFDESK_TAILSCALE_AUTHKEY` 설정), 운영자 워크스테이션에서 아래 명령을 다시 실행한다.
   ```bash
   deploy/vm/gcp/cloud-host.sh up --project <gcp-project>
   ```
   - `cloud-host.sh`가 `/var/lib/afdesk/init-binding-pending`의 `(serial, uuid)`와 `/dev/disk/by-id/google-afdesk-data`의 일치를 확인하면 `--init-binding`으로 `/var/lib/afdesk/binding.json`을 생성하고 pending 파일을 자동 삭제한다.
