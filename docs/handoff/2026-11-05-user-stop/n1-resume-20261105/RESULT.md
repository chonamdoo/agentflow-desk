# N1 재개 — R1/R2 재현·수정·검증 기록 (2026-11-05)

이 기록의 범위는 N1 경계의 R1과 R2뿐입니다. v2 전체 개발이 끝났거나, N1의 보안 수용이 끝났다는 뜻이 아닙니다. 판정 계약은 [CONTRACT.md](CONTRACT.md)에 있습니다.

## 출발점과 계보

| 이름 | SHA | 비고 |
|---|---|---|
| 인계 브랜치 `handoff/claude-20261105` | `737bb2e53a1b4c155b07726caa5e7c1334378d3c` | 원격과 일치. 이동 없음 |
| 실행 코드 기준 | `62d3f0c2cc4253971ad14637da62b584a40222ec` | 737bb2e의 조상. 그 뒤에는 문서만 있음 |
| N1 후보 `handoff/n1-candidate-4834974` | `4834974723ca4e5005a903f16ba7e9100a085852` | 원격과 일치. 737bb2e의 조상이 아님 |
| 공통 조상 | `299dcbd` | 299dcbd..62d3에는 T13 커밋 4개가 있음 |
| 결합(로컬 merge) | `01cf2c0` | 파일별 차이가 299dcbd..4834974와 정확히 같다(20개 파일). T13 파일은 그대로다 |
| 수정 | `fafab66`, `f8154b4` | 로컬 브랜치 `n1/verify-20261105`. push하지 않음 |

기준 `62d3`에는 `managed_cwd`도, managed worker signal 시험도 없습니다. 따라서 같은 시험을 62d3에서 돌려 통과·실패를 비교할 수 없습니다. 이 기록의 수정 전 결과는 모두 결합 `01cf2c0`에서 나온 것이고, 원본 후보 `4834974`의 해당 코드와 바이트 단위로 같습니다.

## 환경·도구·모델

- 실행 환경: Claude Code 클라우드 컨테이너, Linux 6.18.44, x86_64, 4 CPU, 15 GiB.
- Landlock: `landlock_create_ruleset(NULL,0,VERSION)`를 직접 syscall로 호출해 **ABI 7**을 확인했습니다. 즉 실제 backend이며, 이전 환경처럼 ENOSYS가 아닙니다. `unshare -Ur`도 동작했습니다.
- 툴체인: rustc·cargo 1.97.0(`rust-toolchain.toml`과 일치), Python 3.13.17, pytest 9.1.1, git 2.43.0.
- Cargo target: 새로 만든 `/home/user/n1-target`을 썼고, 다른 worktree와 공유하지 않았습니다. 변경마다 바이너리 사본과 sha256을 남겼습니다.
- 비root 실행: 일회용 로컬 사용자 `afnr`로 실행했습니다. 자격 증명은 쓰지 않았습니다.
- 모델: 이번 작업은 Claude Code 세션 하나가 직접 구현하고 시험했습니다. 독립 리뷰는 **하지 않았습니다**. Fable, Astra, Opus 리뷰어나 다른 유료 모델도 호출하지 않았습니다.
- 인계된 전체 원시 증거는 **이 환경에 없습니다**: `/tmp/agentFlow-v2-audit`, guest image, `/tmp/af-v2-*`, Git bundle. 저장소의 선별 기록만 읽었습니다. 이전 pytest94 fixture와 부분 archive는 복원하지 않았으며 복원했다고 주장하지도 않습니다.

## R1 — `managed_cwd`가 관측 실패를 부재로 처리하던 문제

**경로(코드에서 확인)**
1. `af-cli` `main()`과 `af_install::relay()`가 `managed_cwd`를 호출합니다.
2. 결합 버전의 `journal.rs`에서 `Dir::open(parent|journal)` 오류는 모두 `continue`로 처리되고, `read_registration` 오류는 모두 `false`(미고정)로 처리됩니다.
3. 그 결과 `Ok(None)`이 반환되고, 일반 relay가 checkout의 `.git/agent-flow/kit/bin/af`를 exec합니다.

**관측기**: 시험 fixture는 Python으로 독립 직렬화한 등록입니다. 판정은 심어진 native payload(`touch`)를 실제로 exec했을 때 생기는 효과, 즉 cwd의 `status` 파일 생성 여부로 합니다. 제품 판정 로직을 복사하지 않았습니다.

**주입한 최소 오류**
- (a) 비root에서 journal 디렉터리를 mode 000으로 만들어 EACCES를 냅니다.
- (b) 비root에서 기록 3개를 mode 000으로 만듭니다.
- (c) root에서 `RLIMIT_NOFILE`을 4–95 사이로 낮춰 EMFILE을 냅니다. 등록 checkout과 일반 대조 저장소를 각각 92회씩 실행했습니다.

ENOMEM과 EIO는 주입하지 않았습니다. 수정 후 코드는 ENOENT를 뺀 모든 errno를 같은 분기에서 처리하므로, 같은 분기임을 코드로 확인했을 뿐 실측하지는 않았습니다.

| 바이너리(sha256 앞부분) | (a) journal 000 | (b) records 000 | (c) fd 92회: 등록 우회 / 일반 대조 실행 / 일반 대조의 managed 오류 |
|---|---|---|---|
| 결합 `01cf2c0` debug (`6989be92`) | **kit 실행(RED)** | **kit 실행(RED)** | **21번 우회**(nofile 4–24) / 92 / 0 |
| 수정 `fafab66` debug (`8f68b821`) | rc 2 거부, kit 미실행 | rc 2 거부, kit 미실행 | **0** / 92 / 0 (Err 37, 정상 거부 55) |
| M-R1a: 디렉터리 open 오류 → 부재 (`13aba22f`) | **kit 실행** | 거부 | **21번 우회** / 92 / 0 |
| M-R1b: 기록 오류 → 미고정 (`9327dc4c`) | 거부 | **kit 실행** | 실행하지 않음 |
| M-R1c: 이름만으로 판정(과차단 방향) (`a113c3fe`) | 실행하지 않음 | 실행하지 않음 | F1 대조 `file`·`symlink`가 **일반 dispatch에서 차단됨**. `empty`·`garbage`·복사본은 통과(이 변형의 영향 밖) |

- 비root에서 수정 바이너리로 relay 시험 파일 전체를 돌렸습니다. 시험 24개 중 23개가 통과했습니다. 기존 18개, F1 대조 4개, 발견 한계 2개가 여기에 포함됩니다.
- 남은 1개인 `[records]` 실패는 **제 시험 코드의 결함**이었습니다. 원래 mode가 0644인데 0600으로 복원해 `tree_state` 비교가 깨졌습니다. 효과 판정(kit 미실행, rc 2)은 그 줄보다 먼저 통과했습니다. 이 결함을 `f8154b4`에서 고친 뒤 위 표의 (a)·(b)를 네 바이너리 모두 다시 실행했습니다.
- M-R1a의 첫 실행에서 `[records]`도 실패했는데, 같은 시험 결함 때문이었습니다. 이것은 변형 검출로 **세지 않았습니다**.

**최소 수정** (`journal.rs`, 제품 diff는 `managed_cwd`와 새 함수 `registration_shaped`뿐입니다)
- 모양은 메타데이터로 먼저 정합니다.
  - 디렉터리: lstat 결과가 디렉터리이고, 자기 uid 소유이며, parent도 자기 uid 소유여야 합니다.
  - 기록: `statat(NOFOLLOW)` 결과가 자기 uid 소유의 일반 파일이고, nlink=1이며, 크기가 상한 이내여야 합니다.
- 모양이 맞은 뒤 open/read에서 ENOENT 외의 오류가 나면 `Err`입니다. JSON 파싱 실패는 그대로 미고정입니다.
- `launch_owner`, `observe_launch`, Git 검사 경로는 바꾸지 않았습니다(I5).

## R2 — signal sentinel이 supervisor 자신의 자식이던 문제

**RED(결합 `01cf2c0`, 실제 Landlock ABI 7)**
- 실패 위치는 `worker_profile.rs:381`의 `try_wait().unwrap()`이고, 오류는 `Os { code: 10, "No child processes" }`(ECHILD)입니다.
- 원인: supervisor가 정리 단계의 `kill_remaining_children`(`supervise.rs:89–126`, ppid == self)에서 sentinel을 이미 SIGKILL하고 reap했습니다.
- 따라서 이 결과는 signal 격리 증거가 아닙니다. fixture root도 남았습니다.

**시험 수정**(제품 코드 변경 없음)
- 시험 프로세스(owner)가 sentinel을 만들고 reap합니다.
- `execute_admitted`는 별도로 re-exec한 helper 프로세스에서 실행합니다. 이렇게 하면 helper가 "supervisor에게 다른 자식이 없다"는 전제를 지킵니다.
- 실제 OS 시험 두 개는 `SERIAL`로 직렬화하고, 성공하면 fixture root를 지웁니다.
- owner는 다음을 판정합니다.
  - sentinel의 ppid가 owner pid와 같은지
  - helper pid가 다른 프로세스인지
  - worker 출력의 errno
  - helper outcome의 `escaped=false`, `unreaped=false`
  - owner가 직접 확인한 sentinel 생존 여부와, owner 자신의 kill에서 나온 종료 signal

| 실행 | 원시 관측 | 결과 |
|---|---|---|
| 수정 시험, 3회 + 묶음 실행 1회 | 예: OWNER 3213 / sentinel 3215 (ppid 3213) / HELPER 3216 / worker 3219. 값은 `zero=-1 errno=1 term=-1 errno=1`, `escaped=false`, `unreaped=false`. sentinel은 살아 있었고 owner의 SIGKILL로만 끝남 | 4/4 통과 |
| M-R2a: 제품 `landlock.rs`의 scope 제거 | worker `zero=0 term=0` | 실패: EPERM 판정에서 검출 |
| M-R2b: scope 제거 + worker가 가짜 EPERM 문구 출력 | 문구는 EPERM이지만 sentinel이 SIGTERM(15)으로 끝남 | 실패: owner의 생존 판정에서 검출 |

ABI 3–5 분기(`zero=0 term=0`, sentinel이 SIGTERM으로 끝남)는 이 커널이 ABI 7이라 **실측하지 못했습니다**. Seatbelt(Mac)도 실측하지 못했습니다.

## 그 밖의 검사

- `cargo fmt --all --check`: 통과.
- `cargo clippy --workspace --all-targets --target x86_64-unknown-linux-musl -D warnings`: 통과.
- `cargo clippy -p af-git -p af-sandbox --all-targets --target aarch64-apple-darwin -D warnings`: 통과. 컴파일 검사일 뿐 Mac에서 실행한 것은 아닙니다.
- `af-git`, `af-sandbox`, `af-install`, `af-cli` 시험(root): 통과 210, 실패 1, ignored 3.
  - 실패 1개 `task_git::object_info_is_bounded_and_unreadable_info_fails_closed`는 mode 000을 쓰는 기존 시험입니다. root에서만 실패하고 비root에서는 통과했습니다. 해당 파일은 62d3과 같아 이번 변경과 무관합니다.
- 실제 OS ignored 시험:
  - `task_launch::admitted_registered_child_observes_controller_entry_refusal`: `AF_MANAGED_TEST_BIN`을 수정 바이너리로 지정하고 통과.
  - `worker_profile::managed_worker_profile_confines_private_data_and_owner_first`: `AF_CONTROLLER_ENV_CANARY` 지정, ABI 7에서 통과.
  - 첫 실행 두 번은 환경 변수 누락(제 실행 실수)으로 실패했습니다. 통과나 실패로 세지 않았습니다.
- 전체 pytest를 비root로 실행했습니다. 바이너리는 static-pie musl release `f8154b4`(sha256 `d64993c1…`)입니다.
  - 수집 2,106개: **통과 2,100, 실패 5, 건너뜀 1**.
    - 최상위 `tests/test_*.py`를 3개 shard로 나눈 2,066개
    - 하위 디렉터리 `tests/concurrency`·`tests/recovery`의 40개
  - 실패 5개는 기준 `62d3` 트리와 기준 release 바이너리(`0b5982a0…`)로 같은 조건에서 다시 돌렸고, **똑같이 실패했습니다**. 따라서 이번 변경으로 생긴 실패가 아닙니다. 통과로도 세지 않습니다.

    | 시험 | 원인 |
    |---|---|
    | `test_boundary_attacks::test_every_free_string_field_of_the_schema_is_checked` | schema 문자열 필드 분류 누락(`ActionRef`, `CommandApplied`). 기준에 이미 있던 실패 |
    | `test_stack_verify::test_verify_runs_each_affected_stack…` | 비root 사용자의 PATH에 `uv`가 없음(환경) |
    | `test_verify_review::test_provisioning_that_rewrites_tracked_sources…` | 비root 사용자의 PATH에 `uv`가 없음(환경) |
    | `test_stop_gate::test_project_tool_runs_in_checkout_environment` | 같은 계열의 환경 의존 실패. 기준에서도 같은 결과 |
    | `test_verify_jvm::test_opt_in_real_jdk…` | `/root/.gradle/caches`를 비root가 읽을 수 없음(환경) |

  - 건너뜀 1개: `test_install_integrity::…restored_by_recover[owner]`. foreign owner 단계에 CAP_CHOWN이 필요합니다.
  - 디스크 한계 때문에 이 광범위 실행은 `tmp_path_retention_policy=failed`로 돌렸습니다. **실패한 시험의 fixture만 보존**했고, 로그와 JUnit은 모두 보존했습니다. R1·R2 재현에 쓴 fixture는 전부 보존했습니다(아래 경로).
  - 첫 shard 실행은 디스크가 줄어들어 중단하고 버렸습니다. 그 결과는 세지 않았습니다.
- 원시 자료 위치: 이 컨테이너의 `/home/user/n1-evidence/`와 `/home/afnr/n1-evidence/`(pytest `--basetemp`, 로그, JUnit, 바이너리 사본, 변형 diff, sweep JSON). 저장소에는 넣지 않았습니다. 컨테이너가 회수되면 함께 사라집니다.
- 시험은 모두 프로세스 단위 실행입니다. 전원 상실, 재부팅, 다른 PID namespace 시험은 하지 않았습니다.

## 결론

- **R1: 조건부 수용.** 실제 RED → 최소 수정 → GREEN이 나왔고, 고장 변형 3개를 각각 의도한 시험이 검출했습니다. 남은 조건은 둘입니다.
  - ENOMEM과 EIO는 같은 분기임을 코드로만 확인했습니다.
  - 자기 소유의 `.af-managed-task` 디렉터리를 일부러 읽을 수 없게 만든 일반 폴더는 이제 `Err`로 차단됩니다. 판정표 #7의 의도한 Unknown이며, 정본 §7.2에 이 처분을 적는 일이 남았습니다.
- **R2: 시험 측정 능력은 수용.** ABI ≥ 6 Landlock에서 worker의 signal scope가 독립 sentinel에 EPERM을 돌려주고, sentinel이 살아남는 것을 실측했습니다. ABI 3–5와 Seatbelt는 **미측정**입니다.
- **아직 열린 것**: R3, R4(정본 결정), R5, U1(Unknown 유지), F9 역변형 기록, 그리고 실제 cancel·stop·collection·adoption·CLI 연결. 이번 작업은 연결 전 조건 가운데 R1·R2만 다뤘습니다.

**결론을 뒤집을 관측**
- 수정 바이너리에서 등록 checkout의 `status`가 생기는 errno 또는 rlimit 조합이 나오는 경우.
- `.af-managed-task` 이름이 없는 일반 저장소에서 `managed_task_workspace`가 나오는 경우.
- F1 대조군(`empty`·`file`·`garbage`·`symlink`·복사본)이 차단되는 경우.
- 수정한 signal 시험에서 sentinel의 부모가 helper로 바뀌거나, scope 제거 변형이 통과하는 경우.
