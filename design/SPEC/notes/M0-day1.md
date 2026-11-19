# M0 첫날 확인 및 환경 준비 결과 (`M0-day1`)

- 일시: 2026-11-19 (KST)
- 환경: Colima Linux VM (`Linux colima 6.8.0-117-generic #117-Ubuntu SMP PREEMPT_DYNAMIC aarch64`), ext4 `/var/tmp/afdesk` (`19G` 중 `13G` 여유), `uid=501(namdoo) gid=1000(namdoo)`
- 기준 저장소: `chonamdoo/agentFlow`
  - `origin/main` (`base-42d85f39`): `42d85f39040e06989b7ad9df6a8297c298e6bb13`
  - 기준 커밋 (`AF_OLD_BIN`): `4543c89fe4902c541be3e45b2d6d5f356f7e63f6`
  - macOS 작업 트리(`/Users/namdoo/Developer/Aiproject/agentFlow`, `HEAD=e4426127`)는 `git fetch origin` 외 무변경 확인.

---

## 1. 공유 Colima Linux Grade A 환경 준비

1. **apt 패키지 설치**: `strace`, `file`, `util-linux`, `git`, `nodejs`, `npm`, `build-essential`, `musl-tools`, `curl`, `ca-certificates`, `jq`, `ripgrep` 설치 완료.
2. **ext4 저장소 및 워크트리**:
   - 베어 저장소: `/var/tmp/afdesk/agentFlow.git` (`base-42d85f39` 및 `main` → `42d85f39040e06989b7ad9df6a8297c298e6bb13`, `4543c89fe4902c541be3e45b2d6d5f356f7e63f6` 포함)
   - 기준 워크트리: `/var/tmp/afdesk/base-main` (`detached HEAD 42d85f39`)
3. **툴체인 (`sh tools/dev-setup.sh`)**:
   - Rust `1.97.0` (`rustc 1.97.0 (2d8144b78 2026-07-07)`, `cargo 1.97.0`, `rustup default 1.97.0` 설정)
   - 설치된 타깃: `aarch64-unknown-linux-gnu`, `aarch64-unknown-linux-musl`, `x86_64-unknown-linux-musl`, `aarch64-apple-darwin`
   - `cargo-deny 0.20.2`
   - `uv 0.11.32 (aarch64-unknown-linux-gnu)`, Python `3.11.15`, `3.12.3`, `3.13.14` (`tests/.venv` synced)
   - Landlock probe: `landlock_abi=4 required>=2 kernel=6.8.0-117-generic`
4. **메모리/스왑 주의사항**:
   - Colima VM 총 RAM은 `3.8 GiB`(기존 실행 중인 컨테이너들이 약 `2.4 GiB` 사용, 스왑 `0B`).
   - `[profile.release]`의 `lto = true, codegen-units = 1` 링크 시 `rustc` 단독 RSS가 약 `1.65 GiB`까지 올라 초기 빌드에서 OOM-kill 발생.
   - `/var/afdesk.swap`(`4.0 GiB`)을 생성·활성화하여 해결. 병렬 빌드 시 `CARGO_BUILD_JOBS=1` 권장.
5. **`AF_OLD_BIN` 빌드**:
   - 임시 워크트리 `/var/tmp/afdesk/wt-old` (`4543c89f`)에서 `CARGO_BUILD_JOBS=1 cargo build --release --locked` 성공 → `/var/tmp/afdesk/bin/af-4543c89` 복사 후 `wt-old` 제거.
   - 확인: `/var/tmp/afdesk/bin/af-4543c89 --version` → `af 2.0.0-alpha.0` (`ELF 64-bit LSB pie executable, ARM aarch64`).
6. **위임 cgroup v2 뿌리**:
   - `/sys/fs/cgroup/afdesk-dev` 생성, `namdoo:namdoo`로 디렉터리 및 `cgroup.procs`, `cgroup.subtree_control`, `cgroup.threads` 위임(`+pids +memory` 활성화).
   - 기존 프로세스나 PID 1·시스템 슬라이스 일절 무변경.
7. **`umask` 주의사항**:
   - Colima 기본 `umask`가 `0002`여서 새 디렉터리가 group-writable(`0775`)로 생성되며, 이 경우 `af continue`의 verify가 `unsafe verify root: ... is writable by group or others`로 거부함.
   - 하네스(`tests/afdesk/harness.py`)와 테스트 실행 시 `umask 022` 또는 상태 뿌리 `0700` 보장이 필요함.

---

## 2. 기준선 검사 (`/var/tmp/afdesk/base-main`)

### 2.1 `git diff --stat 4543c89 base-42d85f39 -- crates tests`

```text
 crates/af-boundary/src/binding.rs   |    1 +
 crates/af-boundary/src/judge.rs     |   82 ++
 crates/af-boundary/src/snapshot.rs  |  123 +-
 crates/af-cli/src/export.rs         | 2660 ++++++++++++++++++++++++++++++++++-
 crates/af-cli/src/main.rs           |    9 +-
 crates/af-cli/src/managed.rs        |  264 +++-
 crates/af-cli/src/observe.rs        |    7 +
 crates/af-cli/src/routing.rs        |  137 +-
 crates/af-cli/src/stack_staging.rs  |  229 ++-
 crates/af-cli/src/start.rs          |  893 +++++++++++-
 crates/af-core/src/ledger.rs        |   19 +
 crates/af-core/src/secret.rs        |  471 ++++++-
 tests/boundary_policy.py            |  349 +++++
 tests/test_auto_assemble.py         |  769 ++++++++++
 tests/test_ci_policy.py             |  148 ++
 tests/test_export.py                |  457 ++++++
 tests/test_managed_timeout_exit0.py |   62 +-
 tests/test_package.py               |  299 ++++
 tests/test_release.py               |   23 +
 tests/test_skill_sources.py         |  126 ++
 tests/test_skills.py                |   83 +-
 tests/test_uninstall.py             |   48 +-
 22 files changed, 7170 insertions(+), 89 deletions(-)
```

### 2.2 `cargo test --workspace --locked`

- 결과: **660 passed; 0 failed; 6 ignored** (`af-boundary` 32, `af-cli` 156 + 1 ignored, `af-core` 153, `af-decl` 31+4, `af-evidence` 47+5, `af-git` 2+25+8+7+1 ignored, `af-host` 44, `af-install` 66, `af-review` 19, `af-sandbox` 51+8+2+4 ignored).

### 2.3 `sh tools/local-ci.sh rust pytest`

```text
[local-ci] rust               pass     599s
[local-ci] pytest             not run  no /var/tmp/afdesk/base-main/target/x86_64-unknown-linux-musl/release/af (run build-linux-x64 first)
```

- `rust` job: **pass** (`cargo fmt --check`, `cargo clippy --workspace`, `cargo clippy -p af-cli --features test-seams`, `cargo test --workspace --locked`, `cargo test -p af-cli --locked --features test-seams` 전부 통과).
- `pytest` job (`local-ci.sh`): Colima가 `aarch64` Linux인 반면 `tools/local-ci.sh`는 `target/x86_64-unknown-linux-musl/release/af`를 하드코딩하고 `build-linux-x64`가 `rust-lld`를 지정하지 않아 호스트 `cc`(`aarch64-linux-gnu-gcc`)에서 `-m64` 오류로 실패함.
- 네이티브 `aarch64` pytest 검증(`umask 022`, `AF_BIN=/var/tmp/afdesk/base-main/target/release/af uv run --python 3.13 --project tests --locked pytest -q -p no:cacheprovider tests/test_verify_done.py tests/test_test_seams.py`): **5 passed in 2.14s**.

---

## 3. 첫날 확인 결과 (`M0.md` §3)

| # | 항목 | 결과 | 요약 |
|---|---|---|---|
| S9 | cgroup v2 & `/proc/locks` | **PASS** (주의사항 있음) | `/sys/fs/cgroup/afdesk-dev` 하위 디렉터리 `mkdir`/`rmdir` 및 `cgroup.kill`, `cgroup.freeze`, `cgroup.events`, `/proc/locks` 읽기 확인. 단, 아래 cgroup v2 공통 조상 규칙 및 뿌리 파일 소유권 주의. |
| S20 | Landlock cgroup2 쓰기 차단 + verify + 공식 CLI | **PARTIAL / GAP** (`멈추고 묻는다`) | `af-sandbox` `landlock.rs` ABI 4로 `/proc/self/mountinfo`의 모든 `cgroup2` 마운트 제외 쓰기 차단, 파일 편집·명령 실행·`cgroup2` `EACCES`·`mount(2)` `EPERM` 및 `af continue` verify 게이트 실행 모두 **PASS**. 단, **공식 `claude`/`codex` CLI가 Colima에 미설치**되어 공식 CLI 및 자체 샌드박스 동작은 미실행. |
| S13 | `strace` ptrace & fault injection | **PASS** | `strace -f -e trace=none true` 및 `strace -f -e trace=linkat -e inject=linkat:error=EIO` 정상 동작 (`ptrace_scope=1`). |
| S19 | `systemd-run --user` | **PASS** | `systemd-run --user --quiet --on-active=1 true` 및 `--collect --unit` 모두 성공 → `recovery.timer: true`. |
| S2 | `af start` 인자 및 라우팅 | **PASS** | `af start` 사용법, `--composition`/`--flow --reason`, `af composition list --routing`, `af sandbox probe` 확인. |
| S14 | `af work` + 공식 CLI 스킬/훅 | **DEFERRED** | `M0.md` §3대로 K3 구현 뒤 확인. |
| S6 | 리뷰어 두 슬롯 인증 (C10 전제) | **FAIL / GAP** (`멈추고 묻는다`) | Colima에 `claude`/`codex` 바이너리 미설치 및 `auth_env` 토큰 미설정 (`af doctor`: `reviewers available: 0 of 2 required`). |
| S37 | 세션 방식 `run.done` 기준 시험 | **PASS** | `tests/test_verify_done.py` (`rh.setup` + `sh.ok_start` + `sh.to_work` + `rh.to_review`) 확인. |
| S11 | verify 영수증 결정성 | **PASS** | 동일 커밋 2회 실행 결과 영수증 JSON 바이트 완전 일치 (`cmp` 0, 비결정 필드 0). |
| S38 | 시작 범위 `start-<id>` + `post-checkout` `setsid` 후손 종료 | **PASS** | `git worktree add`의 `post-checkout` 훅 `setsid sleep 600`이 `start-s38test`에 담기고 `cgroup.kill` 1회로 `populated 0` 종료 확인. |
| S39 | `/proc/<pid>/stat` `T`/`t` + `/proc/locks` 보유자 조회 | **PASS** | `SIGSTOP` 보유자 `state=T`, `PTRACE_TRACEME` 정지 `state=t`, `/proc/locks` `<major>:<minor>:<inode>` 정확 일치 확인. |

---

### 상세 기록

#### S9 — cgroup v2 & `/proc/locks`
- `/sys/fs/cgroup/afdesk-dev` 하위에 생성한 `s9-probe`와 `s9-probe/leaf-1`의 파일 권한:
  ```text
  -r--r--r-- 1 namdoo namdoo 0 cgroup.events    # populated 0 / frozen 0
  -rw-r--r-- 1 namdoo namdoo 0 cgroup.freeze
  --w------- 1 namdoo namdoo 0 cgroup.kill
  -rw-r--r-- 1 namdoo namdoo 0 cgroup.procs
  ```
- `/proc/locks`: 일반 사용자(`namdoo`)로 읽기 가능 (`1: FLOCK  ADVISORY  WRITE ...`).
- **중요한 커널 동작 (K1/K8 구현 참고)**:
  1. 위임된 최상위 디렉터리(`/sys/fs/cgroup/afdesk-dev` 및 systemd의 `user@501.service`) 자체의 `cgroup.kill`과 `cgroup.freeze`는 `root:root` 소유이며, 그 **하위**에 `mkdir`한 cgroup(`run-*`, `leaf-*`)의 파일들이 `namdoo:namdoo` 소유다. 따라서 `Root::init`은 뿌리 자체의 `cgroup.kill`을 열지 말고 임시 하위 디렉터리를 `mkdir`해 검사해야 한다.
  2. Linux cgroup v2 위임 규칙상 비특권 프로세스가 `echo 0 > <dst>/cgroup.procs`로 이동하려면 원본 cgroup과 대상 cgroup의 **공통 조상** `cgroup.procs`에 쓰기 권한이 있어야 한다.
     - 기본 `colima ssh` 셸(`/user.slice/user-501.slice/session-4.scope`)에서 `/sys/fs/cgroup/afdesk-dev/.../cgroup.procs`로 비특권 쓰기는 공통 조상이 `/sys/fs/cgroup`(`root:root`)이므로 `EACCES`.
     - 호출 프로세스가 이미 `/sys/fs/cgroup/afdesk-dev/_runner` 안에 있거나(`UNPRIV_MOVE_INSIDE_AFDESK_DEV_OK`), `systemd-run --user --scope` 안에서 `user@501.service` 하위 뿌리를 쓰거나(`FROM_USER_SCOPE_TO_USER_SERVICE_OK`), `root`로 실행하면 `join_self`가 정상 동작한다(`M0.md` §3 S9: *"root로 돌리거나 위임된 범위 안에서 돌린다"*).

#### S20 — Landlock 쓰기 차단 (`CONTRACTS.md` §5.4) & verify
- `/proc/self/mountinfo`의 `cgroup2` 마운트:
  ```text
  35 29 0:30 / /sys/fs/cgroup rw,nosuid,nodev,noexec,relatime shared:8 - cgroup2 cgroup2 rw,nsdelegate,memory_recursiveprot
  ```
- `af-sandbox`의 `landlock::probe()` + `landlock::prepare()` + `Prepared::confine_in_child()`로 `/`에 `Read`, `/sys/fs/cgroup`을 제외한 `/`→`/sys/fs/cgroup` 경로의 형제 37개 항목에 `ReadWrite` 규칙을 걸어 자식 셸 실행:
  ```text
  backend=Landlock { abi: 4 } excluded=["/sys/fs/cgroup"] writable_count=37
  EDIT_OK
  CMD_OK
  CGROUP_WRITE_BLOCKED errno=EACCES
  MOUNT_BLOCKED rc=-1 errno=EPERM
  child_exit=exit status: 0
  ```
- `af continue`의 `verify` 게이트(`python3 gate.py`) 역시 Colima Landlock ABI 4 아래에서 정상 실행·`green` 통과 확인(S11 실행 참조).
- **미실행 격차 (`멈추고 묻는다`)**: Colima 안에 공식 `claude`/`codex` CLI 바이너리가 설치되어 있지 않아, Landlock 쓰기 차단 아래에서 공식 프로바이더 CLI와 그 자체 샌드박스를 실행하는 부분은 아직 검증하지 못함.

#### S13 — `strace` ptrace & 오류 주입
- `/proc/sys/kernel/yama/ptrace_scope` = `1`.
- `strace -f -e trace=none true` → `+++ exited with 0 +++` (rc=0).
- `strace -f -e trace=linkat -e inject=linkat:error=EIO ln .../src .../dst`:
  ```text
  linkat(AT_FDCWD, "/var/tmp/afdesk/s13-probe/src", AT_FDCWD, "/var/tmp/afdesk/s13-probe/dst", 0) = -1 EIO (Input/output error) (INJECTED)
  +++ exited with 1 +++
  S13_INJECT_RC=1 (dst exists: no)
  ```

#### S19 — `systemd-run --user`
- `systemctl --user is-system-running` → `running`.
- `systemd-run --user --quiet --on-active=1 true` → rc=0 (`S19_TRUE_OK`).
- `systemd-run --user --quiet --collect --on-active=1 --unit afdesk-s19-probe --working-directory=/var/tmp/afdesk /bin/true` → rc=0 (`S19_COLLECT_OK`).
- 따라서 이 환경은 **`recovery.timer: true`**.

#### S2 — `af start` 인자 및 라우팅
- 설치된 저장소 안에서 실행해야 `start` 및 `composition list`가 동작함(미설치 저장소에서는 `rc=2`, `installation could not be found`).
- `af start` 사용법 (`crates/af-cli/src/start.rs` `USAGE`):
  ```text
  usage: af start (--composition <id>[@<version>] [--route <file>] | --flow <id>@<version> --reason <text>) [--spec <file>] [--profile <id>[:<root>]] [--model <role>=<name>]… [--allow-dirty] [--reuse-existing-worktree] [--no-approval] [--budget <USD>] [--managed]
  ```
- `af composition list --routing` 내장 그래프: `core-stage1@1` (`ends_in: pr`), `bugfix@1` (`ends_in: pr`), `refactor@1` (`ends_in: pr`), `figure-out@1` (`ends_in: report`).
- `af sandbox probe`:
  ```json
  {"abi": 4, "backend": "landlock", "launchable_profiles": ["reviewer", "verify"], "required_abi": 3, "scope": false}
  ```

#### S6 — 리뷰어 두 슬롯 인증 (C10 전제)
- 코드 요구사항 (`crates/af-core/src/graph.rs:1725`, `crates/af-cli/src/review.rs:1037`, `crates/af-review/src/launch.rs`):
  - PR 그래프는 `min_approvals < 2`를 거부(V10)하며, `review.rs`는 `claude`·`codex` 두 슬롯을 요구.
  - 리뷰어는 격리된 `HOME`(`review-<n>/home-<provider>`)에서 실행되므로 `~/.claude*`·`~/.codex*` 로그인 파일을 읽지 않으며, `auth_env` 환경 변수(`claude`: `ANTHROPIC_API_KEY`/`ANTHROPIC_AUTH_TOKEN`/`CLAUDE_CODE_OAUTH_TOKEN` 또는 호스트 관리형 `CLAUDE_CODE_PROVIDER_MANAGED_BY_HOST`+`CLAUDE_SESSION_INGRESS_TOKEN_FILE`; `codex`: `OPENAI_API_KEY`/`CODEX_API_KEY`)만 전달받음.
- 환경 확인 (비밀 파일/값 일절 미조회):
  - **Colima Linux**: `claude`, `codex`, `gh` 모두 미설치. 위 6개 `auth_env` 변수 모두 `UNSET`. 합성 저장소에서 `af doctor` 결과:
    `reviewers available: 0 of 2 required (pin the claude and codex CLIs) — done is not reachable; the review node will block review_unavailable`.
  - **macOS 호스트**: `/Users/namdoo/.local/bin/claude`, `/Users/namdoo/.nvm/versions/node/v24.14.1/bin/codex`, `/opt/homebrew/bin/gh`(`chonamdoo` 로그인됨) 존재하나, 비대화형 환경에서 위 6개 `auth_env` 변수는 모두 `UNSET`이며 macOS 바이너리는 Colima Linux에서 실행 불가.
- **영향**: M0 패키지 K1–K9·K20은 fixture reviewer(`tests/review_helpers.py` 방식)를 쓰므로 막히지 않으나, **C10(실제 작업 PR)** 착수 전 사람에게 확인 필요 (`멈추고 묻는다`).

#### S37 — `af run-tasks` 없이 세션 방식으로 `run.done`에 닿는 기준 시험
- `rg -l 'run\.done' tests` 중 `launch\(\)|run-tasks`가 없는 파일 22개 가운데, 원장을 직접 쓰지 않고 실제 `af` 동사로 `run.done`에 도달하는 기준 시험:
  - **`tests/test_verify_done.py::test_verify_done_is_rc_0_only_for_a_done_run_and_writes_nothing`** (및 `tests/test_spec_revision_workflow.py`, `tests/test_bugfix_test_first.py`).
- 동사열 (`tests/review_helpers.py` + `tests/start_helpers.py` + `tests/verify_helpers.py`):
  1. 두 개의 독립 실행 파일(`claude`, `codex` fixture reviewer)을 `af install --toolchain claude=<path> --toolchain codex=<path>`로 고정.
  2. `af start --composition core-stage1 --profile <fixture> --spec <spec.md>` (필요 시 `--request-id`, `--origin`).
  3. 통합 워크트리에서 `.agent-flow/spec.md` 커밋 → `af continue --run <run>` (`spec` → `plan`).
  4. `af plan submit <plan.json> --run <run>` → `af continue --run <run>` (`plan` → `work`).
  5. 통합 워크트리에서 작업 파일(예: `flag.txt`) 커밋 + `.agent-flow-scratch/handoff.json`(`schema: 1`, `binding{invocation, attempt, spec_rev, plan_rev, sha}`, `open_decisions: []`) 작성.
  6. `af continue --run <run>` → controller verify(`green`) + fixture reviewer 2슬롯(`verdict: approve`) + `spec_check` → `run.done` 기록(`decision: {"decision": "done"}`, managed 레코드 0건).

#### S11 — verify 영수증 JSON 결정성
- 동일 커밋(`sha=7a609ca945f86e122496a6932518e61e60764646`, `tree_hash=ca7d21db301210ae3ea26a3c40527e2abcc70f92`)에 대해 1초 간격으로 별도 run 2회(`r1`, `r2`) verify 실행 후 `.git/agent-flow/runs/<run>/verify/21.json` 비교:
  - `cmp receipt-r1.json receipt-r2.json` → **완전 일치 (`S11_RAW_BYTE_IDENTICAL`)**
  - `diff -u <(jq -S . receipt-r1.json) <(jq -S . receipt-r2.json)` → **차이 없음 (`S11_RECEIPTS_IDENTICAL`)**
- 영수증 JSON에는 실행 시간·벽시계 타임스탬프 등 비결정 필드가 없으며, K8에서 verify 영수증에 별도 시험 시계 치환이 필요하지 않음.

#### S38 — 시작 범위 `start-<id>` + `post-checkout` 훅 `setsid` 후손 종료
- `post-checkout` 훅이 `setsid sleep 600 >/dev/null 2>&1 </dev/null &`를 띄우게 설정한 뒤, `/sys/fs/cgroup/afdesk-dev/start-s38test`에 가입한 비특권(`uid=501`) starter가 `git worktree add` 실행:
  - 종료 전: `hook_child_pid=2732230` (`PPID=1, PGID=2732230, SID=2732230, STAT=Ss, COMMAND=sleep`)가 `start-s38test/cgroup.procs`에 존재, `cgroup.events` = `populated 1`.
  - `echo 1 > /sys/fs/cgroup/afdesk-dev/start-s38test/cgroup.kill` 실행 후: `cgroup.events` = `populated 0`, `kill -0 2732230` 실패(`S38_HOOK_CHILD_DEAD`), `rmdir` 성공.

#### S39 — `/proc/<pid>/stat` 상태 `T`/`t` 및 `/proc/locks` 보유자 조회
- `flock(LOCK_EX)` 보유 프로세스를 `SIGSTOP`으로 정지:
  ```text
  lockfile dev_ino=fd:01:801862 pid=2732245 state=T
  /proc/locks matched=['1: FLOCK  ADVISORY  WRITE 2732245 fd:01:801862 0 EOF']
  ```
- `PTRACE_TRACEME` + `SIGSTOP` 프로세스의 `/proc/<pid>/stat`:
  ```text
  ptrace_stopped pid=2732353 state=t
  ```
- `T`와 `t` 모두 정확히 구분 가능하며 `/proc/locks`의 `<major>:<minor>:<inode>`로 보유자 PID를 조회해 읽을 수 있음.

---

## 4. "멈추고 묻는다" 해당 항목 요약 (`IMPLEMENTER-GUIDE.md` §5)

1. **`S6` (C10 전제 — 리뷰어 두 슬롯 인증)**:
   - 하려던 것: Colima Linux Grade A 환경에서 `claude`·`codex` 두 리뷰어 슬롯의 인증 및 사용 가능 여부 확인.
   - 막는 것: Colima에 `claude`·`codex` 바이너리가 설치되어 있지 않고(`af doctor`: `0 of 2 required`), `af-review`가 격리된 `HOME`에서 요구하는 `auth_env` 환경 변수(`ANTHROPIC_API_KEY`/`ANTHROPIC_AUTH_TOKEN`/`CLAUDE_CODE_OAUTH_TOKEN`, `OPENAI_API_KEY`/`CODEX_API_KEY`)도 미설정.
   - 선택지와 영향:
     - (A) M0 구현 패키지(K1–K9, K20)는 fixture reviewer로 진행하고, C10 착수 전 사람이 Colima에 Linux용 `claude`·`codex` CLI 설치 및 `auth_env` 토큰 제공.
     - (B) C10의 리뷰어/실행 환경을 별도 Linux 호스트로 전환.
2. **`S20` (공식 프로바이더 CLI의 Landlock 하위 동작)**:
   - 하려던 것: 계약 §5.4의 `cgroup2` 제외 Landlock 쓰기 차단 아래에서 공식 `claude`/`codex` CLI 및 자체 샌드박스 실행 확인.
   - 막는 것: Colima에 공식 `claude`/`codex` CLI 미설치(단, `af-sandbox` `landlock.rs` 규칙·파일 편집·명령 실행·`cgroup2` `EACCES`·`mount(2)` `EPERM`·`af continue` verify 게이트는 모두 통과 확인됨).
   - 선택지와 영향:
     - (A) K1–K9·K20은 가짜 워커·fixture reviewer로 진행하고, Colima에 공식 CLI 설치 후 `S20` 공식 CLI 항목 및 `S14`(K3 뒤)를 보강 확인.
     - (B) 공식 CLI 자체 샌드박스가 Landlock과 충돌할 경우 `M0.md` §3 후보(읽기 전용 cgroupfs mount 이름공간) 검토.
