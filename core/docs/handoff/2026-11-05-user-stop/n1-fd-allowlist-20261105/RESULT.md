# A — N1 launcher 상속 fd 정리 (2026-11-05)

- 브랜치: `fix/n1-launcher-fd-allowlist`. main `08a28b3`에서 분기했다.
- 수정 커밋: `ea805fe` — `crates/af-sandbox/src/supervise.rs`, `crates/af-sandbox/tests/worker_profile.rs`
- 실행 환경
  - Linux 6.18.44, Landlock ABI 7
  - 실제 backend 시험은 비root 사용자 `afnr`로 돌렸다.
  - 시험 환경 값은 `env -i PATH HOME AF_CONTROLLER_ENV_CANARY`뿐이다(`evidence/run-wp.sh`).
- 공격 출처: research `research/codex-isolation-20261105` @ `7c254c7`의 `inherited_fd` 행. 부모가 보호 경로를 `O_RDWR`로 연 뒤 CLOEXEC 없이 fd 9로 넘긴다.

## 1. fd 표

근거는 소스와 `evidence/A-red.strace`(`strace -f`, RED 실행)이다.

| fd(실행 예) | 만드는 곳 | CLOEXEC | worker까지 필요한가 |
|---|---|---|---|
| 0 stdin | `Command::stdin(Stdio::null())` (supervise.rs:746) | 해당 없음(dup2로 0에 놓음) | 예 |
| 1·2 stdout·stderr | `Stdio::piped()` (747–748). strace의 `pipe2(…, O_CLOEXEC)` → dup2 | 해당 없음 | 예 |
| admission 채널 | `socketpair(AF_UNIX, SOCK_STREAM\|SOCK_CLOEXEC)`(strace 650), 그다음 `F_DUPFD_CLOEXEC, 3`(supervise.rs:544) | 예 | 아니오. exec 전 `child_admission`에서만 쓴다 |
| std exec 오류 채널 | std 내부 `socketpair(SOCK_SEQPACKET\|SOCK_CLOEXEC)`(strace 654) | 예 | 아니오. exec가 성공하면 닫혀야 한다 |
| Landlock ruleset, `O_PATH` 규칙 fd | `landlock_create_ruleset`, `open(O_PATH\|O_CLOEXEC\|O_DIRECTORY)`(landlock.rs:186) | 예 | 아니오 |
| 부모가 남긴 fd(공격 fd 9) | supervisor 바깥(호출자) | **아니오** | 아니오 |

- supervisor·launcher가 직접 여는 fd는 모두 CLOEXEC였다.
- 새는 경로는 호출자가 CLOEXEC 없이 남긴 fd 하나뿐이었다.
- 따라서 **허용 목록은 0·1·2(stdio)**다.
- 차단 목록이나 경로별 예외는 없다.

## 2. 수정

- pre_exec의 마지막 단계(`confine()` 뒤)에서 `close_range(3, ~0, CLOSE_RANGE_CLOEXEC)`를 부른다(`inherit_only_standard_streams`).
- 닫지 않고 CLOEXEC만 표시한다. 그래서 std exec 오류 채널은 exec 순간까지 동작한다.
- close_range가 `ENOSYS`·`EINVAL`이면 `RLIMIT_NOFILE`까지 `F_SETFD FD_CLOEXEC` 루프로 처리한다. Darwin도 이 경로를 쓴다.
- 그 밖의 오류는 launch 실패로 처리한다(fail-closed).

## 3. RED → GREEN (실제 backend)

시험은 `managed_worker_inherits_only_standard_streams`(ignored, 실제 OS)다.

| 빌드 | sha256 | 결과 |
|---|---|---|
| 수정 제거(= RED, 변형 1) | `b780768d…` | `FD_PROBE fds=0,1,2,3,9 write9=4 errno=0`. 보호 바이트가 `leak\n`로 바뀌었다 |
| 수정(ea805fe) | `4945d1dd…` | `fds=0,1,2,3`, fd 9 쓰기 EBADF, 보호 바이트 그대로 |

- fd 3은 worker가 `/proc/self/fd`를 읽을 때 연 디렉터리 fd다.
- 같은 tree를 두 번 빌드했을 때 sha `4945d1dd…`가 같았다(`evidence/mut-fixed.sha`, `fixed-fallback-run.log`).

## 4. 정상 경로 대조군

- `worker_profile` ignored 실제 OS 시험 4개가 모두 통과했다(수정본, `evidence/fixed-fallback-run.log`). 여기에는 사적 데이터 대조군(`.git/config`, spec, provider 상태, scratch 쓰기), signal·admission 대조군, 메타데이터 측정이 들어 있다.
- 사적 Git commit(`evidence/git-control.py`, `fd-fix-git-control.log`)
  - worker 안에서 `git init`, `add`, `commit`이 성공했다(`aca0af2…`).
  - 바깥에서도 같은 HEAD가 보였다.
  - scratch 쓰기가 성공했다.
  - leader는 바뀌지 않았다.
- `cargo test -p af-sandbox`: 통과 54, 실패 0, ignored 4(ignored는 위에서 비root로 실행)
- `cargo fmt --check` 0, `cargo clippy -p af-sandbox --all-targets -D warnings` 0

## 5. 공격 매트릭스 재실행 (147칸)

- 수정 전 결과는 research `7c254c7`의 `evidence/matrix-results.jsonl`(sha256 `e1dd210e…`)이다.
- 수정 후 결과는 `evidence/cx-matrix-fix-results.jsonl`이다.
- 수정 후 probe는 research harness와 ea805fe 수정을 합친 임시 빌드다. sha는 `a7947220…`로, 수정 전 probe `9f627843…`와 다르다.
- 비교 결과(`evidence/matrix-diff.txt`, 도구 `diff_matrix.py`)
  - 칸 집합이 같다(147).
  - **바뀐 칸은 4개뿐**이다. 모두 `n1 × inherited_fd`이며, 대상은 leader/README.md, controller/common/config, journal/intent.json, checkout/.git/config다.
  - 네 칸 모두 `rc=0`(쓰기 효과 있음)에서 `rc=9 EBADF`(효과 없음)로 바뀌었다.
- 나머지 143칸(control·bwrap 전부와 n1의 다른 공격)은 그대로다.
  - bwrap 칸의 `inherited_fd`는 여전히 샌다. 이 수정의 범위가 N1 launcher이기 때문이다.
  - N1의 chmod·utimes·setxattr(U1) 칸도 그대로다. 이 수정은 U1을 다루지 않는다.

무효 시도 2회는 결과로 쓰지 않았다.

| 시도 | 원인 | 결과 |
|---|---|---|
| 1 | `git cherry-pick -q`가 잘못된 옵션이라 수정이 적용되지 않았다 | 이전 probe `9f627843`로 실행됨 |
| 2 | 충돌 병합으로 파일이 깨져 빌드가 실패했다 | 이전 바이너리로 실행됨 |

## 6. 고장 변형

- 각 변형은 빌드 성공(rc 0)과, sha가 수정본 `4945d1dd…`와 다른지를 먼저 확인한 뒤 실행했다.
- 무효로 처리한 변형은 없다.

| 변형 | diff | sha256 | 잡은 시험 | 관측 |
|---|---|---|---|---|
| 1. fd 정리 제거 | `mut1.diff` | `b780768d…` | `managed_worker_inherits_only_standard_streams` (1/4) | fds=0,1,2,3,9, fd 9 쓰기 성공 |
| 2. CLOEXEC 누락(정리 루프가 `F_SETFD 0`) | `mut2.diff` | `c3af4a72…` | 같은 시험 (1/4) | fds=0…24. supervisor 자신의 fd도 새고, fd 9 쓰기 성공 |
| 참고: fallback 경로만(정상) | `fallback-ctl.diff` | `fbfcaecd…` | 없음(4/4 통과) | close_range 없는 커널 경로도 stdio만 남긴다 |

## 7. 미검증

- Darwin 실제 실행: fallback 루프는 Linux에서 강제로 태워 확인만 했다.
- `close_range`가 없는 실제 구커널(<5.11)
- 장기 실행 worker가 exec 뒤 스스로 연 fd: 범위 밖이다.
- 같은 uid daemon의 UDS·TCP 대리 쓰기: 범위 밖 한계다(research 결론).

## 8. PR #109 리뷰 대응 (Codex 리뷰 2건)

**P1 — fallback 루프가 `RLIMIT_NOFILE` soft 한도에서 멈춤**
- 지적은 사실이다. 한도를 낮춰도 이미 열린 그 위의 fd는 닫히지 않는다. 그래서 `close_range`가 없는 경로(구커널 Linux, Darwin)에서 보호 파일 fd가 새어 나갈 수 있었다.
- 수정: 한도로 상한을 추정하지 않고 **열린 fd를 실제로 나열**한다. 나열에 실패하면 launch를 실패시킨다.
  - Linux: `/proc/self/fd`를 `getdents64`로 읽는다. 버퍼는 스택에 두고, pre_exec 안에서는 syscall만 쓴다.
  - Darwin: `proc_pidinfo(PROC_PIDLISTFDS)`를 쓴다. 버퍼는 fork 전에 할당한다. 버퍼가 가득 차면 목록이 잘렸을 수 있으므로 EOVERFLOW로 거부한다.
- 시험 보강: `managed_worker_inherits_only_standard_streams`가 fd 9와 함께 **soft 한도(128)보다 위인 fd 700**도 보호 파일로 열어 두고 실행한다.

| 빌드 | sha256 | 결과 |
|---|---|---|
| 수정 전 fallback 강제(`p1-red-old-fallback.diff`, close_range 호출 없음) | `295ef6cc…` | **RED**: `fds=0,1,2,3,700`. fd 700이 worker로 넘어감 |
| 수정본 열거 fallback 강제(`p1-fallback-only.diff`, close_range 호출 없음) | `e15bdcb6…` | GREEN: `fds=0,1,2,3`, 4/4 pass |
| 수정본(close_range 경로) | `f592a3ea…` | GREEN: 4/4 pass |

- 무효 1회: 처음 만든 두 변형은 `close_range`를 호출한 뒤 반환값만 무시했다. 그래서 대체 경로에 닿기 전에 이미 정리가 끝났다(`c959a161…`, `d2633b75…`). 결과로 쓰지 않았다.
- 회귀 확인
  - `cargo test -p af-sandbox` 54 pass
  - fmt 0
  - clippy Linux 0, `aarch64-apple-darwin` 0

**P2 — 시험의 `/proc/self/fd`가 macOS에서 panic**
- 시험 probe가 Linux에서는 `/proc/self/fd`, 그 밖에서는 `/dev/fd`를 나열하도록 바꿨다.
- Darwin 실제 실행은 사용자 Mac 시험까지 **미검증**이다.

### 2차 리뷰 대응 (`c2d0782`에 대한 Codex 리뷰 P2 2건, 둘 다 시험 코드 결함)
- **Darwin probe**: Seatbelt 프로필은 `/dev/fd` 읽기를 허용하지 않는다. 그래서 probe를 `fcntl(fd, F_GETFD)`로 0..2048 번호를 확인하는 방식으로 바꿨다. 파일 시스템에 접근하지 않으므로 모든 backend에서 같다. 기대값은 정확히 `[0, 1, 2]`다(listing용 fd가 생기지 않는다).
- **soft 한도**: 시작 soft 한도가 700 이하(macOS 기본 256)이면 `dup2(…, 700)`가 실패했다.
  - 이제 soft 한도를 먼저 올린 뒤 fd 700을 만들고, launch 전에 128로 낮춘다.
  - hard 한도가 700 이하이면 그 이유를 명시하고 실패한다.

| 빌드(새 시험) | sha256 | 결과 |
|---|---|---|
| 수정본 | `980176c0…` | 4/4 pass. soft 256으로 시작한 경우(`prlimit --nofile=256:<hard>`)에도 `fds=0,1,2`로 pass |
| 수정 전 fallback 강제 | `1d1d9ea1…` | RED: `fds=0,1,2,700`, fail |
| 수정본 열거 fallback 강제 | `86cae071…` | GREEN: `fds=0,1,2` |

clippy는 Linux 0, `aarch64-apple-darwin` 0이다. Darwin 실제 실행은 여전히 미검증이다.
