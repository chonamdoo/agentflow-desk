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

## 2차 진행 — 연결 전 조건의 나머지 (같은 날, 사용자 "이어서 진행해 병합도 하고")

커밋은 `f01791a`(U1·R3·R4·R5)와 `a7e77b9`(U1 시험의 Darwin 빌드)입니다. 환경과 모델은 1차와 같습니다. 이번에도 독립 리뷰는 하지 않았습니다.

### R1 남은 조건 — EIO·ENOMEM 실주입
`strace -e inject=openat:error=<E>:when=N`으로 openat 1–60번째마다 한 번씩 주입했습니다(EIO와 ENOMEM 각각, 바이너리당 120회).

| 바이너리 | rc 0(거부 우회) | rc 2(거부) |
|---|---|---|
| 결합 `01cf2c0` | **26회**: parent·journal `Dir::open`의 모든 구성요소 N=13–25, EIO·ENOMEM 각각 | 94회 |
| 수정 `fafab66` | **0회** | 120회 |

- 우회된 경우 stdout은 등록 checkout을 `layout: leader`인 일반 저장소로 본 `af status` JSON이었습니다.
- strace로 추적한 실행에서는 수정 전에도 심어진 payload의 execve가 관측되지 않았습니다. 원인은 확인하지 못했습니다. 그래서 이 증거는 "거부 우회(일반 저장소로 오판)"로만 셉니다. payload 실행 증거는 1차의 fd·mode 000 관측입니다.
- 주의: openat 순번은 실행 방식(셸과 Python, trace 집합)에 따라 바뀝니다. 그래서 각 행마다 실제로 주입된 syscall 줄(`INJECTED`)을 함께 기록했습니다.

### U1 — 측정함, **재현됨**
- 시험: `worker_profile.rs::managed_worker_metadata_reach_on_controller_paths_is_measured`(실제 backend 전용).
- 실제 Landlock ABI 7, managed-worker profile, root와 비root.

| 동작 | 결과 | 부모의 독립 관측 |
|---|---|---|
| chmod(000) | **0(성공)** | journal 755→0, record 644→0, controller_common 755→0 |
| utimensat | **0(성공)** | mtime 변경 |
| setxattr | EACCES | xattr 없음 |
| chown | EPERM | uid 불변 |

- 측정 순서를 바로잡았습니다. 처음 실행에서는 journal을 먼저 000으로 바꾸는 바람에 record 결과(EACCES)가 오염됐고, 그 결과는 버렸습니다. 지금은 record를 먼저 측정하고 부모는 역순으로 관측합니다.
- **끝에서 끝까지 사슬**(비root, 보존된 등록 fixture를 그 자리에서 사용): Landlock으로 실제 제한된 같은 uid 프로세스(`af sandbox exec --profile verify`, `scope: true`)가 `chmod 000 journal`을 실행한 뒤 샌드박스 밖에서 `af status`를 돌렸습니다.
  - 수정 전: rc 0, **심어진 payload 실행**.
  - 수정 후: rc 2 `managed_task_workspace`, 실행 안 됨.
  - 가장 먼저 시도한 방식은 fixture를 복사한 것이었는데, 경로가 바뀌어 "다른 위치의 복사본 = 일반 폴더" 대조가 됐습니다. 사슬 증거로 세지 않았습니다.
- 처분: 정본 §7.2를 고쳤습니다. 메타데이터 동작은 worker가 닿을 수 있는 범위 안이고, 그 결과는 거부로 닫힙니다(가용성 손실이지 relay가 아님). F4의 "worker write 밖" 문구는 이동과 제거에만 남겼습니다.

### R4 — 정본 §7.2 처분 + 특성화 시험
- 처분: 경로만 맞춘 자기 주장 record는 경로 anchor로 인정합니다. 그 하위 경로는 `af status` rc 2, `af hook`은 판단 없음(rc 0)이 되고, relay와 실행은 일어나지 않습니다. 저장소 루트는 일반 dispatch를 유지합니다.
- 시험 `test_forged_path_only_record_refuses_its_subtree_without_relay`: 수정 전과 수정 후 모두 통과합니다. 기존 후보의 동작을 고정하는 시험입니다.
- **변형**(경로 anchor 제거, `af-mutant-r4-narrow`): 이 시험과 기존 `replaced_container` 거부 시험이 **함께 실패**했습니다. 경로 anchor를 좁히면 같은 경로 container 교체 시 심어진 kit을 거부하던 방어가 깨진다는 뜻이고, 이것이 처분의 근거입니다.
- 이 처분은 사용자의 "이어서 진행" 지시에 따라 구현자가 고른 권고안입니다. 별도 사용자 확인이나 독립 리뷰는 없었습니다.

### R3 — 수정
- RED(`fafab66` 상태): helper에서 SIGINT로 interrupted 상태를 만든 뒤 `run_admitted`를 호출했습니다. 결과는 `Ok(spawn_errno=125 ECANCELED)`였고, admit은 호출되지 않았으며 marker도 없었습니다.
- 수정: callback 전 분기에서 자식의 ECANCELED는 증상으로 보고 부모 쪽 원인(`Admission`)을 반환합니다.
- GREEN: `Err(EINTR)`. `launch_admission` 8/8 통과했고, 기존 chdir ENOENT(실제 자식 오류가 우선) 대조도 유지됩니다.

### F9 역변형 기록
- 원래 변형 ref(`mutants/3-observer-*`)는 이 환경에 없어서 같은 의미로 다시 만들었습니다.
- 기준 observer 시험은 통과했습니다.
- lock CREATE 변형: `task_launch.rs:650`에서 검출됐습니다(없는 lock을 다시 만듦).
- flock 변형: writer lease 때문에 `WouldBlock`(errno 11)이 나서 검출됐습니다.

### R5
원장 #314 guard에 6개를 추가했습니다.
- 리뷰가 지적한 3개: `test_unanchored_managed_name_keeps_ordinary_dispatch`, `test_external_loss_of_sibling_registration_is_a_documented_discovery_limit`, `launch_refuses_unregistered_layout_before_publishing_owner`
- 새로 쓴 R1·R4 guard 3개

`managed_registration_limit` 문구도 갱신했고 `regen.py`로 md를 다시 만들었습니다. `test_dev_config` 38/38은 static release로 통과했습니다. debug 바이너리에서 나온 strip·artifact 검사 실패 3개는 세지 않았습니다.

### 2차 검증 범위
- fmt 통과.
- clippy(`-D warnings`): Linux musl workspace 전체 + all-targets 통과, Darwin aarch64 `af-git`·`af-sandbox` 통과. Darwin은 컴파일 검사일 뿐입니다.
- crate 4개: 통과 211, 실패 1. 실패한 것은 root에서만 실패하는 기존 `task_git` 시험입니다.
- 실제 OS ignored 시험 4/4 통과(Landlock ABI 7): `task_launch` 후보 바이너리 시험, `worker_profile`의 confines·signal·metadata.
- 전체 pytest(비root, static release `f01791a`, sha256 `d106b345…`): 수집 2,107개 중 **통과 2,101, 실패 5, 건너뜀 1**. 실패 5개는 1차와 같은 집합이며, 기준 `62d3`에서도 똑같이 실패합니다.

### 2차 결론
- 리뷰가 정한 연결 전 조건은 **Linux에서는 충족**됩니다.
  - R1: RED/GREEN 기록. fd, mode 000, EIO·ENOMEM 주입, U1 사슬
  - R2: 수정한 signal 시험을 실제 backend에서 실행
  - U1: 실측 → 정본 수정 → R1이 거부로 닫음
  - R4: 정본 처분과 특성화 시험
  - 실제 worker OS 시험 기록
  - F9 역변형 2개 기록
  - blocking 아닌 R3·R5도 정리했습니다.
- **여전히 미측정**: Landlock ABI 3–5, macOS Seatbelt 전체(F7·U2), 재부팅·전원 상실·다른 PID namespace, 실제 managed CLI·stop·collection·adoption 연결(별도 미완료 작업).
- N1 primitive는 CLI에 연결되지 않은 library 수준입니다. 이 기록은 v2 전체 완료가 아닙니다.
