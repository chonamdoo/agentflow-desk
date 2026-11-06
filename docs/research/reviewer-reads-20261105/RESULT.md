# G — reviewer 열거 읽기·명시 env (#111 P1·P2) 결과

기준 main `170b83d`. 브랜치 `fix/reviewer-enumerated-reads`(D mount view·C managed CLI와 분리).
D·C 코드와 섞지 않았다; 두 사전 차단 규칙·채널 무관 탐지·N1 커널 격리 코드는 건드리지 않았다.

| 커밋 | 내용 |
|---|---|
| `8cc6c8a` | `reviewer_profile` 재작성 + launcher env + 시험 |
| `3c9349e` | strace 원자료 요약·도구 |
| `4d3d5dd` | P2 시험 단언 정정(아래 "변형" 참고) |

## 1. 원자료와 허용 목록

`ALLOWLIST.md`. fixture 1회(통과) + 실제 Claude 2.1.318·Codex 0.165.0 각 1회(**부분 기록**: 자격 증명·proxy 없이 돌려 모델
호출 전에 끝남). 허용 목록 = verify 시스템 읽기 집합 + pin 디렉터리 자체 + checkout(read) + prompt 두 파일·CA 사본(read) +
`scratch-<p>`·`home-<p>`(RW) + 장치 파일 + `/proc/self`. 기록에서 열린 `/etc/{gitconfig,host.conf,machine-id,gnutls,
debuginfod,profile,profile.d}`, `/proc/{version,mounts,…}`, `/sys/*`, Codex pin 부모의 `codex-package.json`은 **넣지 않았다**
(판정 입력이 아님 — 실제 동작은 G-7 smoke 전까지 미검증).

## 2. RED — 현행 profile(170b83d, `/` read·env 상속)

`tests/test_reviewer_reads.py`, fixture reviewer를 reviewer 자리에서 실행. fixture는 결과(`read`/`read:marker`/errno)만 기록한다.

| canary | Claude 자리 | Codex 자리 |
|---|---|---|
| run 디렉터리 `ledger.jsonl` | read | read |
| worktree `.agent-flow-scratch/handoff.json` | read | read |
| 제어기 HOME의 Codex 로그인(`~/.codex/auth.json`, reviewer 사본의 원본; fixture 값) | **read:marker** | **read:marker** |
| `/proc/<supervisor>/environ` | EACCES | EACCES |
| `/dev/shm/<canary>` | **read:marker**, 생성 성공 | **read:marker**, 생성 성공 |
| `review-<n>/` 목록·`review-<n>/ctl/` | read | read |
| 먼저 돈 다른 reviewer의 `home-<p>` | ENOENT(아직 없음) | read |
| env에 `AF_ATTEMPT_TOKEN`·`AGENT_FLOW_STATE_ROOT` | 있음 | 있음 |
| P2: leader cwd에서 `af render --task t1 --run <run>` | **rc 0, 요구문 본문 포함** | **rc 0, 요구문 본문 포함** |

`/proc/<supervisor>/environ`은 현행에서도 EACCES였다: Landlock은 domain 밖(덜 제한된) 프로세스에 대한 ptrace 접근을
거부하고 `environ`은 ptrace 접근 검사를 거친다 — `/` 읽기로도 열리지 않는다. RED로 증명하지 못했고, 시험은 그 성질이 유지됨을
고정하는 guard로 남겼다. P2 첫 시도는 reviewer cwd(installation이 없는 detached checkout)에서 rc 2였다 — `/` read 아래에서
reviewer는 leader로 이동해 실행할 수 있으므로 `exec_cwd = leader`로 다시 보였다.

## 3. 수정

- `af-sandbox::reviewer_profile(paths, view)`: managed worker 틀. verify 읽기(Read만 유지)·`DEVICE_FILES`·checkout Read·
  `input_files` Read·scratch/home RW, `proc_self: true`, `inherit_env: false`, env 고정 키 12개. `ReviewerPaths`에
  `toolchain_dirs`·`input_files` 추가.
- `af-cli::review`: `reviewer_handed` — provider의 `auth_env` 키(값 있을 때만), `Proxies::read` 검증 proxy(오류면 기동 거부),
  `SSL_CERT_FILE`·`NODE_EXTRA_CA_CERTS` → `review-<n>/ca-<p>/<KEY>.pem` 사본(읽기 불가·8 MiB 초과면 기동 거부). 차단 목록·
  경로 예외·fallback 없음.
- 시험 fixture: 설정을 pin 디렉터리의 `review.json`에서 읽는다(`AF_FIXTURE_REVIEW` env 폐지 — 제품 허용 목록에 시험 경로·env를 넣지
  않기 위해). `rh.config()`는 같은 표를 그 파일에 쓰고 빈 env를 돌려준다(마지막 호출이 다음 기동에 적용).

### 현행 동작을 고정했던 단언의 변경과 이유

| 위치 | 전 | 후 | 이유 |
|---|---|---|---|
| `tests/test_sandbox.py` reviewer ops | `read outside`·`list root` = 허용 | 거부 + `list outside`·`list etc`·`/etc/hostname`·`read cache` 거부, `/bin/sh`·`/etc/passwd`·`/dev/null` 허용 | `/` 읽기가 run ledger·handoff·로그인 원본·`/dev/shm`을 reviewer에게 열어 두던 계약을 고정하고 있었다; 새 계약은 열거 |
| `profile.rs` 단위 시험(옛 `reviewer_reads_root_…`) | `rules[0] == "/"`, checkout은 "`/`로만", `!proc_self` | `reviewer_reads_only_its_enumerated_paths_and_gets_a_named_environment`: 금지 경로 목록, 시스템 읽기 = verify의 것, 비시스템 규칙 전수 일치, `proc_self`, `!inherit_env`, env 키 순서 전수, `/dev/shm`·checkout 쓰기 없음 | 같은 이유 |

## 4. GREEN — 수정 바이너리

- `tests/test_reviewer_reads.py` 5/5 통과: 위 canary 전부 EACCES(peer home은 두 번째 reviewer가 EACCES, 첫 번째는 ENOENT),
  `/dev/shm` 생성 EACCES, env에 두 키 없음, render 본문 미도달, 두 reviewer 모두 `approve`·run `done`. 양성 쪽: 자기 provider 인증
  키만, proxy 대·소문자 쌍, CA 변수는 `review-<n>/ca-<p>/<KEY>.pem` 사본을 가리키고 그 사본만 읽힘(원본 EACCES).
- `tests/test_review.py`·`test_sandbox.py`·`test_sandbox_hardening.py`·`test_reviewer_reads.py` 전수(afnr, 46분): **152 통과**,
  1 실패 = `test_sandbox.py::test_landlock_profile…` — 이 실행이 수집된 **뒤에** 그 단언을 새 계약으로 고쳤으므로 옛 단언이
  돌았다(`list root`/`read outside` False ≠ 옛 True). 고친 파일로 다시 돌린 FIX 실행에서 통과(9/9, 아래).
- Rust: `cargo fmt --check`·`cargo clippy --workspace --all-targets --locked -D warnings` 통과, `af-sandbox`+`af-cli` 단위 103 통과.
- `tools/local-ci.sh`: §6 참고.

## 5. 고장 변형 M1–M4

`mutants/make_mutant.py`(편집이 정확히 1회 적용돼야 함), 각 변형을 같은 커밋(`8cc6c8a`)에서 빌드. 빌드 성공과 sha256 차이 먼저 확인:

| 바이너리 | sha256 |
|---|---|
| FIX | `f20a14be940ec1ada0e2033d85b414a74148326ef4a8431cc34ff465ac938e4a` |
| M1 `/` read 복원 | `0ef3abe1570c2dd1627a9e8313288bf5574be146624cffd12cc397010dadf4fb` |
| M2 `inherit_env=true` | `80dfe620c1def2c02f2c479fa6227399de0636fd690bd80343b00b4e14fad887` |
| M3 `review-<n>` 디렉터리째 read | `6088edc324508dd18714cd87d36b64f0c38320c752c8711bd2347e66c7904308` |
| M4 `/dev/shm` RW 복원 | `177a6dbf65ec767764b396a72da0792dcfc4d5a39dd28a63a5958d8313e6c303` |

pytest(`test_reviewer_reads.py` 5 + `test_sandbox.py` 4, afnr)와 Rust 단위(`af-sandbox`·`af-cli`):

| | pytest 실패 | Rust 단위 실패 |
|---|---|---|
| FIX | 0 / 9 | 0 / 103 |
| M1 | 5: run state·logins, review-<n> 옆 파일, `/dev/shm`, 양성 env(CA 원본이 읽힘), `test_landlock_profile…` | `reviewer_reads_only_…` |
| M2 | 2: P2 env, 양성 env(다른 provider 키 유입) | `reviewer_reads_only_…` |
| M3 | **1**: `…beside_its_own_review_paths` | 0 (review.rs 변경 — 단위 시험이 닿지 않음) |
| M4 | **1**: `…no_shared_memory_directory` | `reviewer_reads_only_…` |

M3·M4는 pytest 하나씩만 깨진다. M2는 env 계약 시험 둘(P2 음성·양성)이다. M1은 `/` 읽기가 모든 읽기 canary의 상위 집합이라
읽기 시험 전부를 깨뜨린다 — "하나만"은 성립하지 않으며 구조상 성립할 수 없다(어떤 읽기 canary도 `/` 아래에 있다).
각 변형에는 다른 변형이 깨뜨리지 않는 시험이 있다: M1 = run state·login(다른 변형 통과), M2 = P2 env, M3 = review-<n> 옆 파일
(M1과 공유), M4 = `/dev/shm`(M1과 공유).

**변형이 드러낸 시험 결함 하나**: 첫 M1 실행에서 P2 시험이 `rc != 0` 단언으로 깨졌다 — 토큰 없는 `af render`도 rc 0(본문 없음)으로
답하고, reviewer가 `af`를 실행할 수 있는지는 읽기 집합(P1)의 일이다. P2가 말하는 성질은 "worker 과제 본문이 reviewer에게 닿지
않는다"이므로 단언을 marker·env 키로 좁혔다(`4d3d5dd`). 위 표의 FIX·M1은 고친 시험으로 다시 돌린 결과다(M2–M4는 고친 시험으로 돈 것).

## 6. 커널 차이(VM 5종), local CI, 실제 smoke

### VM 5종(virtme-ng/QEMU TCG, Ubuntu 커널, 시험은 afnr)

`tools/vm-reviewer.sh`·`tools/run-reviewer.sh`. 시험 = `tests/test_reviewer_reads.py` 5 + `test_sandbox.py::test_landlock_profile…`.
바이너리는 같은 커밋(`8cc6c8a`)의 **release 빌드** `af-g-FIX-release` sha256 `15e51a7a4864ede37aeed101e504e9a4aea576fd35955e0d6c1a8c028e085c28`
(호스트에서 같은 6개 통과 확인 뒤 사용).

| 커널 | Landlock ABI | 결과 |
|---|---|---|
| 6.5.0-45 | 3 | 6 passed (129 s) |
| 6.8.0-147 | 4 | 6 passed (159 s) |
| 6.11.0-29 | 5 | 6 passed (158 s) |
| 6.14.0-37 | 6 | 6 passed (158 s) |
| 6.17.0-42 | 7 | 6 passed (165 s) |

fixture reviewer는 다섯 커널 모두에서 verdict(`approve` ×2, run `done`)를 냈고 canary는 모두 EACCES였다. ABI별 차이는 관측되지
않았다 — 새 profile이 쓰는 권한은 ABI 3의 파일 권한(읽기·실행·쓰기·truncate)과 장치 파일 규칙뿐이다.

**무효 실행 2회(통과도 실패도 아님, `evidence/vm/`에 보존)**: debug 바이너리(f20a14be…)로 6.5에서 돌린 두 번은 reviewer에 닿지
못했다 — 시험 도우미의 `af install`이 60 s(1차)·360 s(2차, `AF_TEST_TIMEOUT_SCALE=6`) 안에 끝나지 않았다. 원인 측정
(`evidence/vm/installprobe.log`): 같은 VM에서 `af install --ci`는 rc 0으로 끝나지만 **582 s**가 걸리고 strace 기록은 529줄(대기 없음,
CPU) — 최적화 없는 debug 빌드의 kit 처리가 TCG에서 느린 것. 그래서 VM은 release 빌드로 돌렸다. `AF_TEST_TIMEOUT_SCALE`(기본 1)은
그 진단 과정에서 시험 도우미에 남겼다(`e4b9454`).

### local CI(`tools/local-ci.sh`, root로 실행)

1차 `1916bda`(`target/local-ci/1916bdabc49e`): rust fail(아래 root 전용 1건), cargo-deny not run(미설치), build-linux-x64 pass,
build-linux-arm64 **partial**(qemu-aarch64-static 없음 — `--version` 미실행), landlock pass, pytest **fail** — Python 3.11·3.12·3.13 각각
4 failed / 2109 passed / 3 skipped, install-smoke·v1-roundtrip·install-smoke-npm pass. pytest 실패 4건의 처리:

| 실패 | 원인 | 처리 |
|---|---|---|
| `test_boundary.py::test_protected_target_under_dev_shm_is_refused[reviewer-existing·dangling]` | "두 profile 모두 `/dev/shm` RW"라는 옛 계약 고정 — reviewer는 이제 `/dev/shm` 규칙이 없어 대조 대상이 없다 | verify 쪽은 그대로, reviewer 쪽은 "링크를 통한 쓰기 EACCES·대상 불변" 시험으로 교체(`e306be7`) |
| `recovery/test_provider_recovery.py::test_fixture_provider_529_twice_then_done_on_attempt_1` | fixture 설정이 파일이 되어 마지막 `rh.config`가 이김 — 시험이 healthy 표를 미리 써 두었다 | healthy 표를 그 job 직전에 쓰게 순서만 바꿈(`e306be7`); 같은 모양(여러 표를 미리 잡아 두기)의 시험은 AST로 전수 확인 — 이것 하나 |
| `test_boundary_attacks.py::test_every_free_string_field_of_the_schema_is_checked` | **기존 실패**: 기준 바이너리 `170b83d`에서도 같은 단언(스키마 문자열 필드 분류 누락)으로 실패, 이 시험 파일은 변경 없음 | 이 PR 범위 밖 — 손대지 않음 |

rust job의 실패 1건 `af-git` `object_info_is_bounded_and_unreadable_info_fails_closed`는 **root 전용**이다: `chmod 0` 디렉터리를
root는 읽는다. 같은 시험 바이너리를 afnr로 돌리면 통과(root면 실패) — N1 local CI(`5b8e6addff83`)에도 같은 실패가 있다. cargo는 첫
실패 바이너리에서 멈추므로 `cargo test --workspace --no-fail-fast`를 따로 돌렸다: **429 passed / 1 failed(위 1건) / 5 ignored**
(`evidence/cargo-test-no-fail-fast.log`).

2차 `e306be7`(최종 코드 head; 이후 커밋은 docs만): rust fail(같은 root 전용 1건), cargo-deny not run, build-linux-x64 pass,
build-linux-arm64 partial(같은 이유), landlock pass, pytest **Python 3.11·3.12·3.13 각각 1 failed / 2112 passed / 3 skipped** —
남은 1건은 위 기존 실패 `test_boundary_attacks`뿐, install-smoke·v1-roundtrip·install-smoke-npm pass
(`evidence/local-ci/{1916bda,e306be7}-results.tsv`).

**local CI 판정: 이 변경이 만든 실패 0건.** 남은 fail 표시는 기존 실패(pytest 1)와 root 전용 실패(rust 1)이며, not run(cargo-deny)·
partial(arm64 `--version`)은 통과로 세지 않는다.

## 7. 미검증

- **Seatbelt(macOS)**: reviewer profile의 macOS 경로는 `MACOS_SYSTEM_READ`를 verify에서 그대로 물려받을 뿐, 실행하지 않았다.
  Mac 시험은 사용자 마지막 순서.
- **실제 provider가 열거 profile 안에서 verdict를 내는지**(G-7): 비용·Codex 재로그인 승인 전이라 미실행 — 통과가 아니다.
  미실행인 동안 다음이 미검증이다: 넣지 않은 `/etc`·`/proc`·`/sys` 항목 없이 CLI가 도는지, Codex pin 부모 `codex-package.json`
  없이 도는지, CA 두 변수로 TLS가 되는지, Claude의 하위 프로세스(`rg`)가 `/proc/self`를 못 여는 것(G45)이 문제인지.
- 실제 provider strace는 인증 전까지만 있다(§1).
