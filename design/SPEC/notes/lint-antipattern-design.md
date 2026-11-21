# 안티패턴 실측 감사 및 재발 방지 린트·정적 게이트 아키텍처 설계

- **작성 기준일**: 2026-11-21
- **규범 기준 문서**:
  - `docs/adr/0001-coding-and-design-principles.md` (기본 점검 기준 10항목 · 8가지 설계·작성 원칙 · 주석 5대 예외)
  - `AGENTS.md`, `design/SPEC/IMPLEMENTER-GUIDE.md`, `design/SPEC/CONTRACTS.md`
  - `design/DESIGN.md` (§5.1 `S-1..S-4`, §9.3), `design/SPEC/M0.md`, `M1.md`, `M2.md` (`C16 no-role-input-outside-wake`), `M3.md`
  - Cursor `pstack` `no-comments` (`skills/no-comments/SKILL.md`, `agents/comment-sicko.md`)
- **읽기 전용 실측 대상 (`git --no-optional-locks -C /Users/namdoo/Developer/Aiproject/agentFlow`)**:
  - `42d85f39` (`42d85f39040e06989b7ad9df6a8297c298e6bb13`): `origin/main` (M0 분기 기준선)
  - `7d1e088c` (`7d1e088ca4d608aea0c994643eedb31e614b95b8`): `feat/afdesk-m0-integrated` (`42d85f39..7d1e088c` 53커밋)
  - `30f3ae00` (`30f3ae003d6e00e42ad894f921ecbb13cec4106f`): `feat/afdesk-m0-k56-reconcile-continue-fixes` 기준 스냅샷 (`7d1e088c..30f3ae00` +4커밋, 누적 57커밋; 감사 종료 시점 최신 팁 `b6a86efd4e46a8a6b98be422c091a76e79cadffb` 추가 대조 완료 — `#[allow]` 73건 동일, `cleanup_converged_abort_actors_for_abort` 비공개 `///` 3줄 추가 및 병렬 시험 `fork()`/`O_CLOEXEC` 창 완화 1건 확인)
  - `f277e68c` (`f277e68ca477857f51b73f4b2322e7e6ec498123`): `feat/afdesk-m0-k9-matrix` (`cbf7997e` 분기 후 +2커밋, `tests/afdesk/matrix/` 3,045줄 추가)
- **측정 원칙**: 본 문서의 모든 정량 수치와 `commit:file:line` 인용은 읽기 전용 `git cat-file`/`git log`/`git grep` 및 Python `tokenize`·렉서/AST 전수 스캔으로 직접 확인한 값이다. 직접 실행·확인하지 않은 항목은 `## 4. 미확인 — 추론 제외`에 분리한다.

---

## 1. 지금까지 개발된 코드 기준 안티패턴 실측 감사

### 1.0 현행 정적 게이트 설정의 공백 실측 (`7d1e088c`)

M0 통합 브랜치(`7d1e088c`) 기준 `agentFlow`의 정적 검사 장치는 아래 수준에 머물러 있어, M0 개발 중 억제 속성과 거대 함수·오류 삼킴·해설 주석이 제동 없이 누적되었다.

1. **Rust 워크스페이스 린트 공백 (`7d1e088c:Cargo.toml:34-41`)**:
   - `[workspace.lints.rust]`에는 `unsafe_op_in_unsafe_fn = "deny"`와 `unexpected_cfgs` 2개뿐이며, `[workspace.lints.clippy]`에는 **`dbg_macro = "deny"` 단 1개**만 설정되어 있다.
   - 10개 크레이트(`af-boundary`, `af-cli`, `af-core`, `af-decl`, `af-evidence`, `af-git`, `af-host`, `af-install`, `af-review`, `af-sandbox`) 모두 `[lints] workspace = true`(`edition = "2024"`, `rust-version = "1.97"`)로 연결되어 있으나, 정작 루트 규칙이 비어 있고 `clippy.toml`·`rustfmt.toml`도 존재하지 않는다.
2. **로컬 CI 스크립트 공백 (`7d1e088c:tools/local-ci.sh:1-225`)**:
   - `cargo fmt --all -- --check`, 기본 `cargo clippy --workspace --all-targets --locked -- -D warnings`(및 3개 크레이트 `--features test-seams`), `cargo test`, `cargo doc`, `pytest`만 실행한다.
   - Python 정적 린터(`ruff`), `#[allow]`/`# noqa` 증가 차단, `pytest.mark.skip`/`xfail` 정적 차단, `P6` 원장 무쓰기 독립 정적 검사, `no-comments` diff 게이트가 모두 없다.
3. **기존 주석 검사기(`crates/af-boundary/src/comment.rs`)의 사각지대 및 정책 역전 (`7d1e088c:crates/af-boundary/src/comment.rs:40-92`)**:
   - 호스트 `PostToolUse` 훅용 주석 검사기가 이미 구현되어 있으나, `CODE_EXTENSIONS`(`:43-45`)에 `py, java, kt, kts, ts, tsx, js, jsx, swift, css, scss, sass, less`만 있고 **`"rs"`가 빠져 있어 Rust 코드는 단 한 줄도 검사하지 않았다.**
   - `REASON_WORDS`(`:40, 62-92`)가 `"why"`, `"because"`, `"workaround"`, `"lifecycle"`, `"business rule"`이 들어간 주석을 면제하는 반면 외부 표준/이슈 링크(`external_reference`, `document_number`)는 무조건 차단하여, **우회 변명·자체 코드 산문 설명을 금지하고 코드로 표현 불가능한 외부/설계 제약의 이슈·명세 링크만 예외로 인정하는 ADR-0001 주석 예외 5번 및 `comment-sicko` 기준과 정반대로 동작**한다.

---

### 1.A 주석·린트 억제 안티패턴 (`no-comments` / `comment-sicko` + ADR-0001 기준)

#### 1.A.1 4개 기준 커밋 전수 정량 집계

| 측정 지표 (문자열 리터럴 내부 토큰 제외) | `42d85f39` (`main`) | `7d1e088c` (`m0-int`) | `30f3ae00` (`k56`) | `f277e68c` (`k9`) | M0 증감 (`main`→`k56`) |
| --- | ---: | ---: | ---: | ---: | ---: |
| **Rust 파일 수** (`crates/**/*.rs`) | 161 | 172 | 172 | 171 | +11 |
| **Rust `#[allow(...)]` / `#[cfg_attr(..., allow)]` 합계** | **18** (prod 17 / test 1) | **69** (prod 50 / test 19) | **73** (prod 54 / test 19) | **37** (prod 34 / test 3) | **+55 (+305.6%)** |
| └─ `clippy::too_many_arguments` 억제 | 11 | 27 | **30** | 15 | **+19** |
| └─ `dead_code` 억제 (직접 20 + `cfg_attr` 6) | **0** | 25 | **26** | 10 | **+26** |
| └─ 타깃 간 캐스트 억제 (`unnecessary_cast` 등) | 3 | 11 | **11** | 7 | +8 |
| └─ `clippy::large_enum_variant` 억제 | 4 | 4 | **4** | 4 | 0 |
| └─ 기타 (`unreachable_code` 1, `unused_mut` 1) | 0 | 2 | **2** | 1 | +2 |
| **Rust `#[expect(...)]` 사용 건수** | **0** | **0** | **0** | **0** | **0 (전무)** |
| **Rust 일반 줄 주석 (`//`)** | 2,646 (prod 1,968) | 3,346 (prod 2,359) | 3,372 (prod 2,374) | 3,137 (prod 2,334) | **+726 (prod +406)** |
| └─ 외부 표준·`§` 참조 없는 prod `//` 줄 수 | 1,931 | 2,234 | **2,248** | 2,218 | +317 |
| **Rust 비공개(non-`pub`) 항목의 `///` 문서 주석 줄** | 2,794 | 3,130 | **3,147** | 3,057 | **+353** |
| **Rust 섹션 배너 / `// Step N:` 주석** | **0** | 55 | **58** | 26 | **+58** |
| **Rust 4줄 이상 연속 산문 주석 블록 (prod)** | 80 | 92 | **94** | 91 | +14 |
| **Rust 제약/안전 표지 주석 합계** | 72 | 127 | **127** | 120 | +55 |
| └─ `// SAFETY:` (`unsafe` 불변식) | 59 | 106 | **106** | 103 | +47 |
| └─ 산문형 제약 경고 (`MUST NOT`, `CRITICAL` 등) | 13 | 21 | **21** | 17 | +8 |
| **Rust 주석 처리된 코드 (Commented-out code)** | 0 | 0 | **0** | 0 | 0 |
| **Python 파일 수** (`tests/`, `tools/`) | 138 | 150 | 150 | 153 | +12 (`k9` +15) |
| **Python `#` 주석 줄 수 합계** | 1,526 | 2,151 (`afdesk` 622) | 2,167 (`afdesk` 638) | 1,880 (`afdesk` 353) | **+641** |
| **Python 린트/타입/커버리지 억제 합계** | 67 | 72 | **72** | **79** | +5 (`k9` +12) |
| └─ `tests/afdesk/` 내 무사유 `# noqa: E402` | — | **5** | **5** | **12** | `k56` +5 / `k9` +12 |

> **Diff 기준 순증**: `42d85f39..7d1e088c` 구간에서만 Rust 주석 1,985줄(`///`/`//!`/`//` 포함), Python 주석 600줄, 직접/조건부 `allow` 속성 51건이 순증했고, 이후 `7d1e088c..30f3ae00` 단 4커밋 만에 `#[allow(clippy::too_many_arguments)]` 3건(`reconcile.rs:2790, 2813, 3132`)이 추가되었다.

#### 1.A.2 Rust `#[allow(...)]` 남용 실측 사례

1. **실제로 위반조차 없는 함수에 복사·붙여넣기된 유령 억제(Unfulfilled Suppression)**:
   - `30f3ae00:crates/af-cli/src/reconcile.rs:2790-2811`의 `reconcile_one_run_no_actor_cleanup`은 인자가 **7개**(`leader`, `common`, `rid`, `end_workers`, `dl`, `done_out`, `pending_out`)로 Clippy 기본 임계치(`>7`)를 넘지 않는데도 `#[allow(clippy::too_many_arguments)]`가 붙어 있다. `#[expect(...)]`였다면 즉시 컴파일 거부되었을 전형적 복붙 안티패턴이다.
2. **구조 분해 대신 래퍼 함수마다 `#[allow(clippy::too_many_arguments)]` 중첩 부착**:
   - `30f3ae00:crates/af-cli/src/reconcile.rs:2766, 2790, 2813` (`reconcile_one_run` → `reconcile_one_run_no_actor_cleanup` → `reconcile_one_run_with_actor_cleanup` 9인자) 및 `reconcile.rs:3100, 3132` (`finish_aborted_post_lock` 12인자/4 bool → `finish_aborted_post_lock_with_guard` 13인자/5 bool).
   - `30f3ae00:crates/af-cli/src/scope.rs:4147` (`execute_in_run_leaf` **15인자**), `control.rs:986, 1013, 1221, 1238` (`kill_lock_holder*` 9~10인자).
3. **죽은 래퍼(Dead Wrapper) 은폐용 `#[allow(dead_code)]`**:
   - `crates/` 전체 호출처 전수 검색 결과 **프로덕션 호출처가 0건**인데 삭제 대신 `#[allow(dead_code)]`로 경고를 끈 함수 7건:
     - `30f3ae00:crates/af-cli/src/reconcile.rs:2338` `pub fn sweep_current_repo_capped` (유일한 정의 1곳, 호출 0건)
     - `30f3ae00:crates/af-cli/src/control.rs:1529` `pub(crate) fn lock_file_has_flock_holder_pid` (정의 1곳, 호출 0건)
     - `30f3ae00:crates/af-cli/src/control.rs:1522` `pub(crate) fn kill_lock_holder_on_file` (프로덕션은 `kill_lock_holder_on_file_checked_in`만 사용)
     - `30f3ae00:crates/af-cli/src/verify.rs:2928, 3329, 3337, 3342` `run_root`, `remove_run_dirs`, `remove_run_dirs_by_id_for`, `remove_run_dirs_by_id` (모두 pinned 후속 함수로 대체된 구 래퍼, 호출 0건)
     - `30f3ae00:crates/af-cli/src/leader_ff.rs:714` `pub fn fast_forward` (`leader_ff.rs:1153-1182` 단위 시험에서만 호출됨)
4. **이미 연결 완료된 심볼에 방치된 스캐폴딩 `#[allow(dead_code)]`**:
   - `30f3ae00:crates/af-cli/src/seams.rs:13, 58, 540, 552, 557, 563, 599, 605, 611` 9건은 K8 도입 당시 `// Wired incrementally across K1-K7` 사유로 `#[allow(dead_code)]`를 달았으나, 현재 `seams::disabled` 67회, `seams::fault` 41회, `lock_deadline` 21회, `DISABLE_DEVICES` 12회 등 활발히 호출됨에도 억제가 방치되어 향후 실제 미사용 회귀가 발생해도 컴파일러가 잡지 못한다(`control.rs:1281, 3402, 3741`도 동일).

#### 1.A.3 주석 유형별 실측 판정표 (ADR-0001 5대 예외 및 `comment-sicko` 코드 승격 기준)

ADR-0001은 **(1) 라이선스·파일 헤더, (2) `SAFETY:` 등 불변식 증명, (3) 린트 억제의 구체적 이유, (4) 공개 API 계약 문서, (5) 코드로 표현 불가능한 외부·플랫폼 제약의 이슈/표준 링크** 5가지만 예외로 허용한다. 실측된 주석 유형별 판정은 다음과 같다.

| 주석/억제 유형 | 실측 건수 (`30f3ae00` / `f277e68c`) | 대표 실측 위치 (`commit:file:line`) | ADR-0001 5대 예외 해당 여부 | 판정 및 승격(Encoding) 처방 |
| --- | ---: | --- | --- | --- |
| **섹션 배너 · `Step N` 내레이션** | Rust **58건**, Python 다수 (`main`은 Rust 0건) | `30f3ae00:crates/af-cli/src/reconcile.rs:209, 882-884, 1358, 2642`; `lifecycle.rs:3831, 4019, 4124, 4536`; `f277e68c:tests/afdesk/matrix/scenario.py:485-715` | **비해당 (위반)** | **제거 + 함수 추출 승격**: 300~780줄 함수를 `step1_arm_guard_and_timer()`, `step8_cleanup_stale_files()` 등 SLAP 단위 함수로 분리하면 배너가 불필요함 |
| **비공개(non-`pub`) 항목의 `///` 문서 주석** | Rust **3,147줄** (`main` 대비 +353줄) | `7d1e088c:crates/af-boundary/src/comment.rs:200, 221, 244`; `30f3ae00:crates/af-cli/src/reconcile.rs:3099` | **비해당** (예외 4는 **공개 API** 한정) | **제거 + 식별자/타입 승격**: 모듈 내부 private 헬퍼의 동작 복창 `///` 차단, 함수명·매개변수 타입으로 의미 전달 |
| **산문형 제약 경고 (`MUST NOT`, `CRITICAL`)** | Rust **21건**, Python **20건** | `30f3ae00:crates/af-cli/src/principal.rs:295-296` (`CRITICAL ... MUST NOT set error_detail`); `main.rs:1377`; `scope.rs:2285`; `start.rs:5148` | **비해당** (`comment-sicko` "Constraint Comments" 위반) | **타입/린트/시험 승격 후 산문 제거**: `OpenScopeOnly`(mkdir 불가 타입), 회귀 시험 `assert`, 정적 린트로 강제해 누군가 주석을 안 읽어도 깨지지 않게 승격 |
| **리뷰 라운드·이슈 번호 변명 주석** | Rust `reconcile.rs`·`control.rs` 전반 | `30f3ae00:crates/af-cli/src/reconcile.rs:883` (`#184 B7/M14`), `:3099` (`#51 M1`), `:3750` (`#185 M1, #184 B3`), `seams.rs:13` | **비해당** (`git blame`/커밋 메시지 영역) | **제거**: 과거 버그·리뷰 라운드 이력은 커밋 로그와 회귀 시험에 남기고 코드 주석에서 제거. 설계서 참조가 꼭 필요하면 `// CONTRACTS.md §6.2: <이유>` 단일 형식으로만 제한 |
| **`// SAFETY:` `unsafe` 불변식 증명** | Rust **106건** (미기재 `unsafe` **4건**) | 유지: `30f3ae00:crates/af-sandbox/src/supervise.rs:2905`; 누락: `landlock.rs:760, 766`, `supervise.rs:215, 706` | **예외 2 해당 (필수 유지)** | **유지 + 누락 4건 보완**: `clippy::undocumented_unsafe_blocks = "deny"`로 `unsafe` 블록과 `// SAFETY:` 1:1 강제 |
| **크로스 타깃(`libc::stat`/`statfs`) 캐스트 억제** | Rust **11건** | `30f3ae00:crates/af-cli/src/lifecycle.rs:1290`, `store.rs:546`, `crates/af-sandbox/src/cgroup.rs:369, 2092` | **예외 3·5 조건부 해당** | **코드 집약 + `#[expect(..., reason = "...")]` 전환**: 산재한 `as u64` 대신 타깃 공용 변환 헬퍼 1곳으로 모으고 `reason` 메타데이터 의무화 |
| **`dead_code` / `too_many_arguments` 무사유 `#[allow]`** | Rust **56건** (26 + 30) | `30f3ae00:crates/af-cli/src/reconcile.rs:2338, 2766, 2790, 2813, 3100, 3132`; `verify.rs:3329-3342` | **비해당 (위반)** | **원칙적 금지**: 죽은 코드는 즉시 삭제, 플랫폼 전용 심볼은 정확히 `#[cfg(target_os = "linux")]`로 게이트, 인자 과다는 Context/Options 구조체로 승격 |
| **Python 무사유 `# noqa: E402` / `# noqa: E731`** | `7d1e088c` 56건 (`afdesk` 5건), `f277e68c` `afdesk` **12건** | `7d1e088c:tests/afdesk/fake_worker.py:19`, `test_harness.py:18`; `f277e68c:tests/afdesk/matrix/scenario.py:31`, `test_matrix_run.py:21-22` | **비해당 (위반)** (`BLE001` 사유 명시 5건만 예외 3 부합) | **설정 승격 후 전량 제거**: `tests/pyproject.toml`에 `pythonpath = ["tests"]`를 선언하면 `sys.path.insert` + `# noqa: E402`가 구조적으로 불필요함 |

---

### 1.B ADR-0001 위반 안티패턴 실측 (기본 점검 기준 10항목 + 8가지 설계·작성 원칙)

#### 1.B.1 ADR-0001 기준별 전수 실측 요약표

| ADR-0001 기준 / 설계 원칙 | 정량 지표 | `42d85f39` (`main`) | `7d1e088c` (`m0-int`) | `30f3ae00` (`k56`) | `f277e68c` (`k9`) | 핵심 실측 진단 |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| **점검 2·3 / 원칙 2(SLAP)·4(작은 단위)** | 3,000줄 초과 prod `.rs` 파일 수 | 7 | 12 | **12** | 11 | 신규 `reconcile.rs`(5,439줄)·`scope.rs`(5,306줄)·`control.rs`(4,356줄)·`cgroup.rs`(3,103줄) 단일 파일 비대화 |
| **점검 3 / 원칙 4(작고 집중된 단위)** | Clippy 코드 줄 수 `>100` prod 함수 (`>200`) | 77 (16) | 120 (32) | **122 (32)** | 100 (24) | 200줄 초과 거대 함수 **2배 증가** (`abort_cmd_with_opts_with_owner` 627줄, `execute_gated` 593줄) |
| **점검 2 / 원칙 3·4 (인자·플래그 복잡도)** | 총 인자 `>7` prod 함수 (`bool` 인자 `>3`) | 11 (1) | 26 (3) | **28 (4)** | 13 (1) | `execute_in_run_leaf` **15인자**, `finish_aborted_post_lock_with_guard` **13인자(5 bool)** |
| **점검 2 / 원칙 2 (중첩 복잡도)** | 중괄호 최대 중첩 깊이 `>=5` (`>=6`) | 103 (47) | 156 (75) | **156 (75)** | 132 (64) | 최대 깊이 **11** (`reconcile.rs:4668 fn run_cmd`), 깊이 **10** 3곳 |
| **점검 4·7 / 원칙 5 (Fail-Fast · 무음 무시 금지)** | Rust prod `let _ =` 결과 폐기 | 157 | 408 | **407** | 310 | **2.6배 폭증** (`fsync`, `.owner` 기록, `kill_scope`, `reconcile_one_run`, `seams::fault` 포함) |
| **점검 4·7 / 원칙 5 (Fail-Fast)** | Rust prod `.ok();`/`.ok()` 오류 소거 | 12 | 20 | **20** | 18 | `scope.rs:4546` `dir.lock_timeout(lock_wait).ok()` 등 잠금 실패 소거 포함 |
| **점검 4·7 / 원칙 5 (Fail-Fast — Python)** | Python `except Exception:` 무음 `pass` | 1 | 5 | **7** (`afdesk` 6) | 1 | `test_abort.py:105, 156`, `test_reconcile.py:87, 2647, 2742`, `test_verify_scope.py:103` |
| **점검 4 (비정상 경로 패닉 금지)** | 진짜 비테스트 prod `.unwrap()` (`#[cfg(test)] mod` 제외) | 1 | 3 | **3** | 3 | `start.rs:1790` 외에 M0에서 `supervise.rs:2565, 2600` 2건 신규 유입 |
| **점검 4 (불변식 단언 경로)** | 비테스트 prod `.expect(` / `panic!` / `unreachable!` | 141 / 0 / 18 | 146 / 0 / 20 | **146 / 0 / 20** | 142 / 0 / 20 | `panic!`·`todo!`·`unimplemented!`는 비테스트 0건 유지, `supervise.rs:1650, 2775` `unreachable!` +2 |
| **점검 8 (메모리·FFI 안전 경계)** | prod `unsafe` 블록 (인접 `SAFETY:` 누락) | 55 (1) | 102 (5*) | **102 (5*)** | 96 (4*) | M0 커널 연동으로 `unsafe` 1.85배 증가; 인접 `SAFETY:` 누락 4건(`landlock.rs:760, 766`, `supervise.rs:215, 706`) |
| **점검 3 / 원칙 3 (명시적 범위 · 섀도잉 지양)** | 변수 섀도잉 있는 prod 함수 수 (바인딩 수) | 220 (459) | 275 (615) | **275 (616)** | 257 (560) | 단일 함수 내 18회(`lifecycle.rs:3825`)·15회(`scope.rs:4148`) 재바인딩으로 상태 추적 혼란 |
| **원칙 3 (Explicit Receivers)** | 비테스트 와일드카드 임포트 (`use ...::*;`) | 9 | 9 | **9** | 9 | `command.rs:2`, `leader_ff.rs:796`, `recovery.rs:110`, `caps.rs:163, 227, 263` 등 |
| **원칙 1 (DRY — 핵심 지식 단일 표현)** | 커널 `/proc` 파서 및 원자적 쓰기 분산 파일 수 | — | — | **3~15개 파일 중복** | — | `/proc/locks` 3파일, `/proc/<pid>/stat` 5파일(16곳), `/proc/.../cgroup` 6파일(17곳), 원자적 쓰기 15파일(35곳) |
| **점검 8 (수치 변환 안전성)** | prod 수치 `as` 캐스트 건수 | 168 | 196 | **196** | 190 | `meta.pid as i32` (`reconcile.rs:2108`) 등 부호·절단 무검증 캐스트 산재 |
| **점검 9·10 / AGENTS 절대 규칙 3** | Python `skip`/`xfail` (`tests/afdesk/` / 레거시) | — / 22 | **0** / 22 | **0** / 22 | **0** / 22 | `tests/afdesk/`는 0건 엄수; 레거시 `tests/test_skill_sources.py:794`에 `#150` `xfail` 1건 잔존(M0 C10 대상) |

*(\*주: `supervise.rs:2912` `unsafe`는 7줄 위 `:2905`에 `// SAFETY:` 블록이 있으나 중간 줄 간격이 있고, 나머지 4건은 `SAFETY:` 주석 자체가 없음.)*

#### 1.B.2 세부 안티패턴 분석 및 대표 실측 코드

1. **거대 모듈·거대 함수와 SLAP(단일 추상화 수준) 혼재 (원칙 2·4 위반)**:
   - M0에서 신설·확장된 핵심 제어 모듈이 모두 3,000~6,300줄 단일 파일로 비대화되었다(`30f3ae00` 기준 `start.rs` 6,365줄, `reconcile.rs` 5,439줄, `scope.rs` 5,306줄, `lifecycle.rs` 5,126줄, `verify.rs` 4,537줄, `control.rs` 4,356줄, `supervise.rs` 3,425줄, `cgroup.rs` 3,103줄).
   - `30f3ae00:crates/af-cli/src/lifecycle.rs:3825-4604` `abort_cmd_with_opts_with_owner`(코드 627줄, 스팬 780줄, 섀도잉 18회)와 `scope.rs:2276-3021` `execute_gated`(코드 593줄, 스팬 746줄), `scope.rs:4148-4691` `execute_in_run_leaf`(코드 420줄, **15인자**, 깊이 6, 섀도잉 15회), `reconcile.rs:4668-4968` `run_cmd`(코드 237줄, **중첩 깊이 11**)는 고수준 복구 정책 흐름과 저수준 `openat`/`statat`/`poll`/`/proc` 바이트 파싱을 한 함수 안에 섞고 있어 섹션 배너 주석(`// Step 1..8`)에 의존하는 악순환을 낳았다.
   - Python 시험에서도 단일 시험 함수가 200~430줄까지 비대화되었다(`7d1e088c:tests/afdesk/test_abort.py:1388` `test_done_vs_intent` 430줄, `test_scope_exec.py:1689` `test_inscope_pin_verbs_refused` 256줄; `100줄 초과` Python 함수가 `main` 2개 → `k56` 42개로 증가).

2. **불리언 플래그 조합 폭발 (점검 기준 2 · 원칙 6 타입과 불변식 위반)**:
   - `30f3ae00:crates/af-cli/src/reconcile.rs:3133-3147` `finish_aborted_post_lock_with_guard`는 13개 매개변수 중 **5개가 `bool`**(`can_run_steps_3_to_7`, `empty_ok`, `allow_stop_timer`, `run_step8`, `from_guard`)이다. 호출부(`reconcile.rs:3122-3126`)에서 `true, false, true, false, false` 형태의 위치 인자로 전달되어 잘못된 상태 조합을 타입 시스템이 전혀 막지 못한다(`principal.rs:195` `inspect_scope_with_cgroup`도 8인자 중 4 bool).

3. **Fail-Fast 위반 — `let _ =` 결과 폐기 407건의 4대 위험 유형 (점검 기준 4·7 · 원칙 5 위반)**:
   - **유형 ① 영속성·잠금·프로세스 종료 결과 무시**:
     - `30f3ae00:crates/af-cli/src/control.rs:3034` `let _ = write_owner_atomic_in_dir(dir_fd, owner_name, &owner);` (`.owner` 기록 실패 무시)
     - `30f3ae00:crates/af-cli/src/control.rs:3379` `let _ = fsync(dir_fd);` (디렉터리 영속화 실패 무시)
     - `30f3ae00:crates/af-cli/src/reconcile.rs:2227` `let _ = write_file_in_dirfd_atomic(&dir_fd, "guard.pid", &bytes);`
     - `30f3ae00:crates/af-cli/src/lifecycle.rs:4141` `let _ = crate::scope::kill_scope(&pre_sc, &w.common, &run, kill_dl);`
     - `30f3ae00:crates/af-cli/src/reconcile.rs:2261, 2463` `let _ = reconcile_one_run(...);`
     - `30f3ae00:crates/af-cli/src/scope.rs:4546` `let cleanup_lock = dir.lock_timeout(lock_wait).ok();`
   - **유형 ② 장애 주입 이음새(`seams::fault`) 반환값 삼킴**:
     - `30f3ae00:crates/af-cli/src/reconcile.rs:2229` `let _ = seams::fault("guard.started");` (및 `:3427, 3476` — `:hang`/`:kill`은 프로세스 내부에서 작동하지만 `:fail` 주입 시 반환된 `Err((msg, code))`가 조용히 버려짐!).
   - **유형 ③ 비-Linux 미사용 매개변수 경고 회피용 `let _ = (a, b);`**:
     - `30f3ae00:crates/af-cli/src/control.rs:3735, 3809, 3831, 3988`, `reconcile.rs:714, 922, 1685, 1782`, `principal.rs:305, 348` — 실제 함수 본문에서 실수로 인자를 안 써도 미사용 경고가 영구히 가려진다.
   - **유형 ④ Python 시험 정리부의 무음 `except Exception: pass`**:
     - `30f3ae00:tests/afdesk/test_abort.py:105, 156`, `test_reconcile.py:87, 2647, 2742`, `test_verify_scope.py:103` — `ProcessLookupError`만 잡아야 할 자리에 광범위 `Exception`을 삼켜 하네스 버그나 타입 오류까지 은폐한다.

4. **비테스트 프로덕션 `.unwrap()` 유입 (점검 기준 4 위반)**:
   - `#[cfg(test)] mod revision_interleavings`(`next.rs`) 및 `repoid.rs:481` 테스트 모듈 내부를 제외하고 정확히 분류하면, `42d85f39`에서 유일했던 비테스트 `.unwrap()`(`start.rs:1790`) 외에 M0에서 **`30f3ae00:crates/af-sandbox/src/supervise.rs:2565, 2600`** (`channel.as_ref().unwrap()`, `channel.as_mut().unwrap()`) 2건이 추가되어 총 3건이 되었다.

5. **DRY 위반 — 보안·커널 파싱 로직의 다중 복제 (원칙 1 위반)**:
   - `/proc/locks` 파싱: **3개 파일 5곳** (`control.rs:3073, 3140`, `scope.rs:3102`, `cgroup.rs:1707, 1760`)
   - `/proc/<pid>/stat` 파싱: **5개 파일 16곳** (`control.rs`, `managed.rs`, `scope.rs`, `cgroup.rs`, `supervise.rs`)
   - `/proc/.../cgroup` 읽기: **6개 파일 17곳** (`control.rs`, `main.rs`, `principal.rs`, `reconcile.rs`, `scope.rs`, `cgroup.rs`)
   - `boot_id` 읽기: **3개 파일** (`control.rs:730`, `scope.rs:471`, `af-sandbox/src/epoch.rs:79`)
   - `pidfd_open`: **4개 파일** (`control.rs:1096`, `managed.rs:2504`, `reconcile.rs:2110`, `seams.rs:21`)
   - 임시 파일 원자적 쓰기 + `fsync` + `rename`: **15개 파일 35곳** (`store.rs`, `control.rs`, `scope.rs`, `leader_ff.rs`, `lifecycle.rs`, `cgroup.rs` 등)

6. **보안·불변식 정적 검사기(`P6`) 자체의 사각지대와 실제 누수 사례 (점검 기준 8·9 · AGENTS 절대 규칙 3 위반)**:
   - `7d1e088c:tests/afdesk/harness.py:1119`의 `_P6_FORBIDDEN_TOKENS`에 `".agent-flow/runs"`라고 **앞에 점(`.`)이 잘못 찍혀** 있어, 실제 경로 `<common>/agent-flow/runs/<run>`(점 없음)을 조립하는 `ctx.common / "agent-flow" / "runs" / ...` 변수가 오염(taint) 추적에서 누락되었다. 또한 `".owner"`, `"claims"`, `"scopes"`, `"pause.request"`, `"project.json"`, `"tools.lock.json"` 토큰도 빠져 있었다.
   - 그 결과 **`30f3ae00:tests/afdesk/test_reconcile.py:1707`**에서 시험 코드가 직접 `(run_dir / "test.lock.owner").write_text(...)`로 `<common>/agent-flow/runs/<run>/` 내부 제어 부수파일을 생성했음에도 `p6_harness_no_direct_writes()`가 이를 적발하지 못하고 통과시켰다.

---

### 1.C M0 리뷰 이력 반복 결함 패턴 (`git log 42d85f39..30f3ae00` 57커밋 + `f277e68c`)

`42d85f39..30f3ae00` 구간 57개 커밋을 전수 분류한 결과, 초기 기능 구현·병합 커밋 15개를 제외한 **42개 커밋(73.7%)이 리뷰 수정(`r2/3`, `r3/3`, `post-r3`, `fix(...)`)**에 소비되었다. 패키지(K1~K8, K20, DC-1a)가 달라져도 동일한 5가지 구조적 결함이 반복 재발했다.

| 반복 결함 패턴 | 관련 커밋 수 (`42d85f39..30f3ae00`) | 대표 이력 및 코드 증거 (`commit` / `file:line`) | 근본 원인 (왜 반복되었는가) |
| --- | ---: | --- | --- |
| **1. Dead Wrapper + `#[allow(dead_code)]` / 인자 누적** | `dead_code` 변경 **13커밋**, `clippy`/Darwin cfg 수정 **12커밋** | `ff043a5b`, `7b7ba23f`, `842bca1b`, `42f89804`, `05309ced`, `30f3ae00` (`reconcile.rs:2338, 2790, 2813, 3132`, `verify.rs:3329-3342`, `control.rs:1522-1530`) | 리뷰 수정 시 기존 함수를 고치는 대신 `*_with_policy`, `*_with_guard`, `*_with_actor_cleanup` 래퍼를 덧대고 구 함수에 `#[allow(dead_code)]`·신규 함수에 `#[allow(clippy::too_many_arguments)]`를 부착함. `allow_attributes` 차단 부재 |
| **2. 파서 차분 (Parser Differential)** | **23커밋** | ① CLI 인자 게이트 차분: `cccdf086`→`463074a1`→`bd3660ac`→`e11aee55` (`main.rs:435-485, 1377` `--project`, `"help"`, `-h` 위치별 해석 불일치)<br>② `/proc/self/mountinfo` 바이트·8진 이스케이프: `86e35b03`→`0d10ae1a`→`fd3642bf` (`landlock.rs` vs `cgroup.rs`)<br>③ `/proc/self/cgroup` `0::/`·` (deleted)`: `8e717f08`→`d8bebc6e`→`77254914`→`463074a1`<br>④ `/proc/<pid>/stat` `)` 경계: `supervise.rs`, `control.rs`, `scope.rs` | 동일 입력 형식(CLI argv, 커널 `/proc` 의사 파일)을 모듈마다 별도 문자열 파서로 중복 작성(DRY 위반). 단일 정규 파서(SSOT) 강제 부재 |
| **3. `O_CLOEXEC` 누락 및 fork/spawn 잠금·FD 누수** | 핵심 수정 **10커밋** (`CLOEXEC` 언급 **30커밋**) | `9bdc9a9b` (`--status-fd` `F_DUPFD_CLOEXEC`), `fd3642bf` (pre-exec `CLOEXEC` 소켓), `7b7ba23f`·`42f89804`·`4b4f5195`·`30f3ae00` (detached guard/`systemctl`/자식 프로세스의 부모 `flock`·dirfd 상속 차단). 현재도 `30f3ae00` 내 `DIR_FLAGS` 상수 **8곳**(`store.rs:63`, `cgroup.rs:73`, `leader_ff.rs:91`, `cost.rs:255`, `staging.rs:263`, `task.rs:21`, `fsutil.rs:156`, `repoid.rs:76,93`)에 `OFlags::CLOEXEC` 미포함 | 원시 `rustix::fs::openat` 플래그 조합을 호출부마다 수동 작성하여 `OFlags::CLOEXEC` 누락이 컴파일 타임에 잡히지 않음 |
| **4. `umask`·권한(`0o600`/`0o700`)·심볼릭 링크(`O_NOFOLLOW`)·부모 `fsync` 누락** | **25커밋** | `77254914` (`open_dir_nofollow`: 끝 `/`·`/.`의 커널 `O_NOFOLLOW` 우회 봉쇄), `d8bebc6e`·`9bdc9a9b`·`42f89804` (`mkdirat`/`renameat` 직후 부모 dirfd `fsync` 누락), `161d9926` (실제 `$HOME` 오염 차단 및 `0o700` 격리), `0o600` 수정 19커밋 | 원자적 파일 생성·교체 패턴이 15개 파일 35곳에 복제되어 있어 한 곳에서 잡은 TOCTOU·`fsync`·`Mode` 결함을 다른 패키지에서 반복 재발시킴 |
| **5. 실행 범위(`in-scope` vs `outside`) 오판 및 P6 부수파일 직접 쓰기** | **19커밋** | `6cfabbf7`→`cb995985` (`self_in_scope`가 무관한 손상 `scope.json` 때문에 오판 — `principal.rs:295`에서 재발), `4b4f5195`→`05309ced`→`30f3ae00` (`caller_is_spawner` 가드 종료 우회 결함), `30f3ae00:tests/afdesk/test_reconcile.py:1707` (`test.lock.owner` 직접 쓰기) | 호출자 문맥(범위 안/밖)이 원시 `bool` 인자로 전달되고, `P6` 정적 검사기에 오타(`".agent-flow/runs"`)가 있어 부수파일 직접 쓰기를 놓침 |

---

## 2. 재발 방지 린트·정적 게이트 아키텍처 설계

모든 정적 게이트는 **외부 유료 서비스나 GitHub Actions에 의존하지 않고 100% 로컬 명령(`sh tools/local-ci.sh`, `pnpm lint`)으로 2초 이내에 즉시 판정**되도록 계층화한다.

```mermaid
flowchart LR
  subgraph Core["agentflow-core (Rust + Python)"]
    LC["tools/local-ci.sh lint-static"]
    R1["Cargo.toml [workspace.lints] + clippy.toml"]
    R2["tools/lint-rust-invariants.py (CLOEXEC / let _ = / /proc SSOT / #[expect])"]
    NC["tools/lint-no-comments.py + af-boundary comment.rs (.rs/.py/.ts diff)"]
    P1["ruff check (ruff.toml)"]
    P2["tools/lint-python-guards.py (skip·xfail=0 / P6 보강 / silent-except)"]
    LC --> NC
    LC --> R2
    LC --> P1
    LC --> P2
    LC --> R1
  end

  subgraph Desk["agentflow-desk M1+ (TS / React / Electron)"]
    PL["pnpm lint"]
    B1["Biome 2.6 (biome.json) + tsc --noEmit (strict)"]
    D1["tools/lint-desk-architecture.mjs (S-1..S-4 + M2 C16 wake + 억제 차단)"]
    NC2["tools/lint-no-comments.py --lang ts,tsx"]
    PL --> B1
    PL --> D1
    PL --> NC2
  end
```

---

### 2.1 Rust (`agentflow-core`) 정적 게이트 설계

#### 2.1.1 `Cargo.toml` (`[workspace.lints]`) + `clippy.toml` 구체 규칙표

10개 크레이트 모두 이미 `[lints] workspace = true`를 선언하고 있으므로(`7d1e088c:crates/*/Cargo.toml`), 루트 `Cargo.toml`과 `clippy.toml`만 갱신하면 전 크레이트에 일괄 적용된다.

| 계층 · 규칙명 | 목표 수준 (`clippy.toml` 설정) | 방지하는 안티패턴 | ADR-0001 매핑 | `30f3ae00` 실측 위반 건수 및 오탐 평가 | 도입 단계 |
| --- | --- | --- | --- | --- | --- |
| `rust.unsafe_op_in_unsafe_fn` | `"deny"` | `unsafe fn` 내부 암묵적 불안전 연산 | 점검 8 | **0건** (기적용 유지, 오탐 0) | Phase 1 (유지) |
| `rust.unfulfilled_lint_expectations` | `"deny"` | 이미 해소되었거나 위반이 없는 유령 린트 억제 (`reconcile.rs:2790`, `seams.rs`) | 점검 5 · 주석 예외 3 | **0건** (`#[expect]` 도입 즉시 작동, 오탐 0) | **Phase 1 즉시** |
| `rust.unused_must_use` | `"deny"` | `Result` 반환값 미처리 | 점검 4·7 · 원칙 5 | **0건** (오탐 0) | **Phase 1 즉시** |
| `clippy.dbg_macro` | `"deny"` | 디버그 출력 잔류 | 점검 6 | **0건** (기적용 유지) | Phase 1 (유지) |
| `clippy.todo` / `clippy.unimplemented` | `"deny"` | 미완성 스텁 커밋 | 점검 1·4 | **0건** (`30f3ae00` 전수 0건 확인, 오탐 0) | **Phase 1 즉시** |
| `clippy.panic` | Phase 1: `R-INV-5` 정적 게이트(`tools/lint-rust-invariants.py`) → Phase 2: `Cargo.toml` `"deny"` | 비테스트 경로 `panic!` | 점검 4 · 원칙 5 | 비테스트 0건이나 `origin/main`의 `crates/af-git/tests/{task_journal,task_launch}.rs`가 `panic!`을 사용해 `--all-targets`에서 걸리므로 Phase 1은 `R-INV-5`로 차단 (`allow-panic-in-tests` 7개 항목만 `clippy.toml` 적용) | **Phase 1(`R-INV-5`) → Phase 2(`Cargo.toml`)** |
| `clippy.allow_attributes` | Phase 1: `R-INV-4` 신규 차단 → Phase 2: `"deny"` | 영구 방치되는 `#[allow(...)]` (대신 `#[expect(...)]` 강제) | 점검 5 · 주석 예외 3 | 기존 **`#[allow]` 73건** (오탐 0 — `#[expect]` 일괄 치환 시 유령 억제 자동 적발) | Phase 1(신규 diff 차단) → Phase 2(`deny`) |
| `clippy.allow_attributes_without_reason` | Phase 1: `R-INV-4` (`#[expect]` 사유 공백 금지) → Phase 2: `"deny"` | 사유 없는 `#[expect(lint)]` (반드시 `reason = "..."` 요구) | 주석 예외 3 | 기존 **73건 중 인라인 사유 없는 70건** (오탐 0) | Phase 1(신규 diff 차단) → Phase 2(`deny`) |
| `clippy.undocumented_unsafe_blocks` | Phase 1: `R-INV-5` (`// SAFETY:` 검증) → Phase 2: `"deny"` | `// SAFETY:` 불변식 증명이 빠진 `unsafe` 블록 | 점검 8 · 주석 예외 2 | **4건** (`landlock.rs:760,766`, `supervise.rs:215,706`) + 간격 불일치 1건(`:2912`). 오탐 0 | Phase 1(diff/신규 차단) → Phase 2(`deny`) |
| `clippy.unwrap_used` | Phase 1: `R-INV-5` 신규 차단 → Phase 2: `"deny"` (`allow-unwrap-in-tests = true`) | 비테스트 프로덕션 `.unwrap()` 패닉 | 점검 4 · 원칙 5 | **비테스트 단 3건** (`start.rs:1790`, `supervise.rs:2565, 2600`). 오탐 0 | Phase 1(`R-INV-5`) → Phase 2(3건 수정 즉시 `deny`) |
| `clippy.fn_params_excessive_bools` | `clippy.toml` `max-fn-params-bools = 3` → Phase 2: `"deny"` | 위치 기반 `bool` 플래그 조합 폭발 | 점검 2 · 원칙 6 | **비테스트 4건** (`reconcile.rs:3101, 3133`, `principal.rs:195`, `status.rs:395`). 오탐 낮음 | Phase 1(임계값 구성) → Phase 2(`deny`) |
| `clippy.too_many_arguments` | `"warn"` + `-D warnings` (`too-many-arguments-threshold = 7`) | 8개 이상 인자 나열 | 점검 2 · 원칙 4 | **28건** (기존 30건 `allow`로 은폐 중). 신규 함수 억제 금지 래칫과 결합 | Phase 1(신규 억제 금지) → Phase 2 감축 |
| `clippy.too_many_lines` | `"warn"` (`too-many-lines-threshold = 100`) | 100줄 초과 거대 함수 및 SLAP 혼재 | 점검 3 · 원칙 2·4 | **122건** (`>200`줄 32건). 기존 함수 리팩터 강제 시 작업 범위 위반이므로 diff/baseline 래칫 적용 | Phase 1(신규 함수 `<=100`줄) → Phase 2 |
| `clippy.cognitive_complexity` | `"warn"` (`cognitive-complexity-threshold = 25`) | 깊은 분기·루프 중첩 (`depth >= 6` 75건) | 점검 2 · 원칙 2 | 정적 중첩 `>=6` **75건** (정확 수치는 `cargo clippy` 확인 후 baseline 고정) | Phase 2 baseline 래칫 |
| `clippy.wildcard_imports` | `"deny"` | `use ...::*;`로 인한 출처 모호화 | 원칙 3 (명시적 수신자) | **비테스트 9건** (`command.rs:2`, `leader_ff.rs:796` 등). 오탐 0 (`#[cfg(test)]` 내 `use super::*;`만 예외 설정 가능) | Phase 2(9건 정리 후 `deny`) |
| `clippy.let_underscore_must_use` / `let_underscore_untyped` | `"warn"` | `let _ = fallible_call();` 무음 오류 폐기 | 점검 4·7 · 원칙 5 | prod `let _ =` **407건** 중 상당수 해당. stderr 출력 등 정당 사례가 있어 아래 `lint-rust-invariants.py` 위험 함수 차단과 병행 | Phase 1(위험 호출 즉시 차단) → Phase 2 |
| `clippy.shadow_unrelated` | `"warn"` | 무관한 의미의 변수명 재바인딩 | 점검 3 · 원칙 3 | prod 섀도잉 **275함수(616건)** 중 일부(`?`/형변환 재바인딩은 `shadow_reuse`로 분리해 오탐 배제) | Phase 2 점진 도입 |
| `clippy.cast_lossless` / `cast_possible_truncation` / `cast_sign_loss` | `"warn"` | 무검증 `as` 수치 캐스트 (`meta.pid as i32` 등) | 점검 4·8 · 원칙 6 | prod 수치 `as` **196건**. `try_from` 전환 대상 | Phase 2 크레이트별 래칫 |
| `clippy.disallowed_methods` (`clippy.toml`) | `"deny"` (보안 경계 모듈 적용) | `std::fs::File::open`/`create`, `OpenOptions::open` 직접 호출로 `O_CLOEXEC`/`O_NOFOLLOW`/권한 누락 | 점검 8 · §1.C 패턴 3·4 | 신규 코드 오탐 0 (`store`/`control`/`scope`/`cgroup`에서는 검증된 dirfd 헬퍼만 사용하도록 유도) | Phase 2 |

적용된 `clippy.toml` (`agentflow-core#172`, Rust `1.97.0`은 `allow-wildcard-imports-in-tests` 키를 거부하므로 제외):

```toml
allow-unwrap-in-tests = true
allow-expect-in-tests = true
allow-panic-in-tests = true
too-many-arguments-threshold = 7
too-many-lines-threshold = 100
cognitive-complexity-threshold = 25
max-fn-params-bools = 3
```

#### 2.1.2 도메인 불변식 정적 검사기 (`tools/lint-rust-invariants.py`)

표준 Clippy만으로는 §1.C에서 실측된 **커널 FD 누수·파서 차분·장애점 삼킴**을 잡을 수 없으므로, 외부 의존성 없는 Python 표준 라이브러리 스크립트로 아래 5개 규칙(`R-INV-1..5`)을 `tools/local-ci.sh` 최상단에서 강제한다.

1. **`R-INV-1` (`require-oflags-cloexec`)**: `rustix::fs::open` / `openat` 호출, `libc::O_*` 플래그, 및 `OFlags` 상수 정의에서 열기 모드(`RDONLY | WRONLY | RDWR | DIRECTORY | CREATE | PATH`)가 쓰일 때 동일 식/상수에 `OFlags::CLOEXEC`(`O_CLOEXEC`)가 없으면 실패한다.
2. **`R-INV-2` (`ban-critical-let-underscore`)**: `let _ = <expr>`, `_ = <expr>` 또는 `<expr>.ok();` / `fsync*` / `sync_all*` discard 대상이 `seams::fault*`, `fsync`, `sync_all`, `write_*_atomic*`, `kill_scope`, `reconcile_one_run*`, `lock_timeout`, `confirm_durable`이면 즉시 실패한다. 또한 비-Linux 미사용 인자 회피용 `let _ = (a, b);` 패턴을 금지한다(`_param` 접두사 또는 플랫폼 모듈 분리 강제).
3. **`R-INV-3` (`single-proc-parser-ssot`)**: `/proc/locks`, `/proc/self/mountinfo`, `/proc/self/cgroup`, `/proc/<pid>/stat`, `/proc/sys/kernel/random/boot_id` 문자열 리터럴을 지정된 단일 정규 파서 모듈 외의 신규 파일에서 직접 여는 것을 차단하여 §1.C 파서 차분 재발을 원천 봉쇄한다.
4. **`R-INV-4` (`no-new-allow-or-dead-code-suppression`)**: `#[allow(...)]` 및 안전·정확성/린트 그룹(`unused`, `warnings`, `clippy::all`, `clippy::correctness`, `clippy::suspicious`, `clippy::restriction`, `dead_code`, `clippy::unwrap_used` 등) 억제, 그리고 공백/빈 `reason = "..."`을 diff 기준으로 차단한다(플랫폼 차이는 정확한 `#[cfg(target_os = "linux")]`로만 분기).
5. **`R-INV-5` (`no-prod-unwrap-panic-or-bad-safety`)**: Phase 1에서는 `#[cfg(test)]` / `#[test]` / `#[*::test]`(구조체/열거형/매치 암 비누출 경계 추적 포함) 밖 프로덕션 코드의 `.unwrap()`, `panic!()`, `// SAFETY:` 미기재·인라인 혼재·`>1`빈줄 이격 `unsafe {` / `unsafe impl`을 diff 기준으로 차단한다. (함수 100줄·중첩 > 5 래칫은 Phase 2에서 추가한다.)

#### 2.1.3 `no-comments` 게이트 (`tools/lint-no-comments.py`) 및 `crates/af-boundary/src/comment.rs` 정합화

1. **`crates/af-boundary/src/comment.rs` 개정 설계**:
   - `CODE_EXTENSIONS`에 `"rs"`, `"mjs"`, `"cjs"`, `"mts"`, `"cts"`를 추가하여 호스트 에이전트가 Rust/ESM 파일을 편집할 때도 동일하게 `no-comments` 경계가 작동하게 한다.
   - `REASON_WORDS`에서 `"why"`, `"because"`, `"workaround"`, `"lifecycle"`, `"business rule"` 면제를 제거하고, ADR-0001 5대 예외만 정확히 통과하도록 규칙을 정렬한다:
     - 예외 1: 파일 최상단 SPDX/라이선스 헤더, 스크립트 `#!` shebang
     - 예외 2: `unsafe` 직전의 `// SAFETY: <불변식>`
     - 예외 3: `#[expect(lint, reason = "...")]`, `# noqa: <CODE> — <사유>`, `// biome-ignore <style/complexity rule>: <사유>`
     - 예외 4: `pub` 아이템(`pub fn`, `pub struct`, `pub enum`, `pub trait`, `pub type`, 모듈 최상단 `//!`)의 계약 문서(단, 함수 이름만 그대로 복창하는 1줄 동어반복은 거부)
     - 예외 5: 코드로 표현 불가능한 외부/커널/명세 제약에 한해 `// SPEC <CONTRACTS.md §X.Y | RFC NNNN | Issue #N>: <코드로 표현 불가한 이유>` 정형 포맷만 허용
2. **`tools/lint-no-comments.py` (`tools/local-ci.sh` 연동)**:
   - `--diff <base>..HEAD` 모드(Phase 1)와 `--files`(전체 감사 모드)를 모두 지원하며 `.rs`, `.py`, `.sh`, `.ts`, `.tsx`의 추가된 주석 줄을 렉서 기반으로 정밀 스캔한다:
     - `NC-1`: 섹션 배너(`// ----`, `# ====`, `// Step 1:`) 즉시 차단
     - `NC-2`: 비공개(non-`pub`) Rust 아이템 위의 `///` 문서 주석 차단
     - `NC-3`: 주석 처리된 코드(`// let `, `// fn `, `// if ... {`, `# assert `, `{/* <Component */}`) 차단
     - `NC-4`: 산문형 제약 경고(`MUST NOT`, `IMPORTANT`, `CRITICAL`, `DO NOT REMOVE`, `주의:`, `절대 `) 차단 → 오류 메시지에 *"주석 대신 타입 불변식, 정적 린트, 또는 회귀 단언문(assert)으로 승격하세요 (`comment-sicko`)"* 출력
     - `NC-5`: 리뷰 라운드·이력 변명(`#184 B7`, `r2/3`, `workaround for`, `hack:`) 차단

---

### 2.2 Python (`agentflow-core` `tests/`, `tools/`) 정적 게이트 설계

#### 2.2.1 `ruff.toml` 규칙 집합 및 `pyproject.toml` 정비

1. **`tests/pyproject.toml` / `pytest.ini` 정비**: `pythonpath = [".", "tests"]`를 선언하여 `sys.path.insert(0, ...)`와 그로 인한 무사유 `# noqa: E402`(레거시 42건 + M0 `afdesk` 5~12건)의 발생 원인을 제거한다.
2. **`ruff.toml` 핵심 활성화 규칙**:

| Ruff 규칙 코드 | 방지하는 안티패턴 | ADR-0001 / AGENTS 매핑 | `30f3ae00` 실측치 |
| --- | --- | --- | --- |
| `E722`, `BLE001`, `S110` | bare `except:`, 광범위 `except Exception:`, `try-except-pass` 무음 삼킴 | 점검 4·7 · 원칙 5 (Fail-Fast) | bare `except` 0건, 무음 `except Exception` **7건**(`afdesk` 6건) |
| `PGH004`, `RUF100` | 규칙 코드 없는 `# noqa` 및 더 이상 위반이 없는 유령 `# noqa` | 점검 5 · 주석 예외 3 | 코드 없는 `# noqa` 0건 |
| `F401`, `F841`, `ERA001` | 미사용 임포트·미사용 지역변수·주석 처리된 죽은 코드 | 점검 6 · 원칙 4 · `no-comments` | 신규 파일 즉시 `error` |
| `B006`, `B007`, `B023` | 가변 기본 인자, 루프 클로저 바인딩 버그 | 점검 4 | 가변 기본 인자 0건 확인 |
| `PLW1510` | `subprocess.run(...)`에서 `check=` 명시 누락 (`tools/` 스크립트) | 원칙 5 (Fail-Fast) | `tools/` 내 미지정 0건 확인 (재발 방지) |
| `PLR0913`, `PLR0915`, `C901` | 인자 `>7`개(`17건`), 과도한 문장 수/분기 복잡도 | 점검 2·3 · 원칙 2·4 | 신규 헬퍼/스크립트에 적용 (`tests/` 픽스처 주입 함수는 예외 분리) |
| `PT` (`flake8-pytest-style`) | 모호한 `pytest.raises` 매칭(메시지 정규식 없는 광범위 예외 단언 등) | 점검 9 (실제 동작 검증) | 점진 적용 |

#### 2.2.2 커스텀 Python AST 게이트 (`tools/lint-python-guards.py`)

`ruff`가 도메인 의미를 알 수 없는 `AGENTS.md` 절대 규칙 3가지와 §1.B.6에서 발견한 `P6` 결함을 AST 수준에서 직접 차단한다.

1. **`PY-GUARD-1` (`ban-pytest-skip-xfail` — AGENTS.md 절대 규칙 3 / M0 C10)**:
   - `ast.walk`로 `@pytest.mark.skip`, `@pytest.mark.skipif`, `@pytest.mark.xfail`, `pytest.skip(...)`, `pytest.xfail(...)`, `pytest.importorskip(...)`, `unittest.skip*` 호출·데코레이터를 전수 탐지한다(단, `tests/test_ci_policy.py:347`처럼 문자열 출력 파서를 시험하는 리터럴은 AST상 호출이 아니므로 오탐 0).
   - `tests/afdesk/**/*.py`: **허용 건수 0건 고정(절대 차단)**.
   - 레거시 `tests/*.py`: M0 C10에서 `#150`(`tests/test_skill_sources.py:794`) 해소 후 허용 목록을 동결하여 **신규 `skip`/`xfail` 추가 시 즉시 종료 코드 1 반환**.
2. **`PY-GUARD-2` (`p6-no-direct-ledger-or-sidecar-writes` — `harness.py:1119` 결함 4종 완전 보강)**:
   - **결함 수정 ① (점 오타 수정)**: `_P6_FORBIDDEN_TOKENS`의 `".agent-flow/runs"`를 `"agent-flow/runs"` 및 `"agent-flow/control.jsonl"`로 바로잡고 기존 `".agent-flow"`도 함께 유지한다.
   - **결함 수정 ② (부수 제어 파일 토큰 추가)**: `".owner"`, `"claims"`, `"scopes"`, `"pause.request"`, `"project.json"`, `"tools.lock.json"`, `"requests.guard"`, `"guard.pid"`, `"timer.unit"`, `"leader_ff.pending"`을 금지 토큰 집합에 추가한다 → 이로써 `30f3ae00:tests/afdesk/test_reconcile.py:1707`의 `(run_dir / "test.lock.owner").write_text(...)`가 즉시 적발된다.
   - **결함 수정 ③ (자식 인라인 스크립트 재귀 스캔)**: `[sys.executable, "-c", code_str]` 또는 `python3 -c`에 전달되는 문자열 상수/f-string을 추출해 `ast.parse`로 재귀 `check_p6_source` 검사를 수행하고, `sh -c` 내 금지 토큰 대상 리다이렉션(`>`, `>>`, `rm`, `mv`, `cp`, `touch`, `chmod`)을 차단한다.
   - **결함 수정 ④ (독립 CI 게이트화)**: 개별 시험 파일이 `harness.p6_harness_no_direct_writes()` 호출을 빠뜨려도 우회되지 않도록 `tools/local-ci.sh`가 `tools/lint-python-guards.py`를 직접 실행한다.
3. **`PY-GUARD-3` (`require-reason-on-noqa-and-pragma`)**:
   - `# noqa`·`# type: ignore`·`# pragma: no cover` 사용 시 `# noqa: <RULE> — <구체적 사유>` 형식이 아니면 거부한다.

---

### 2.3 TypeScript / React / Electron (`agentflow-desk` M1+ — Biome 2.6 + TS strict + 커스텀 구조 린트)

`agentflow-desk`는 M1 C1에서 CodeDen(`9115511`)을 포크해 반입할 때 **첫 커밋부터** 아래 3중 정적 게이트(`tsc --noEmit` + `biome check` + `node tools/lint-desk-architecture.mjs`)를 `pnpm lint`로 묶어 “TypeScript 쪽 두 번째 코어”의 탄생을 컴파일/린트 단계에서 원천 차단한다.

#### 2.3.1 TypeScript Strict & Biome 2.6 기본 규칙 매핑 (`DESIGN.md §9.3` + `ADR-0001`)

| 도구 · 설정/규칙 | 강제 수준 | 방지하는 안티패턴 | ADR-0001 매핑 |
| --- | --- | --- | --- |
| `tsconfig`: `strict`, `noUncheckedIndexedAccess`, `exactOptionalPropertyTypes`, `noImplicitOverride`, `noPropertyAccessFromIndexSignature`, `noUnusedLocals`, `noUnusedParameters`, `verbatimModuleSyntax` | 컴파일 오류 | `undefined` 인덱스 누락, 선택 필드 암묵 오염, 죽은 변수/인자, 타입/값 임포트 혼재 | 점검 4·6 · 원칙 3·6 |
| `biome`: `suspicious/noExplicitAny`, `style/noNonNullAssertion` | `"error"` | `any` 우회 및 `!` 단언 런타임 크래시 (`unwrap` 동치물) | 점검 4·8 · 원칙 6 |
| `biome`: `correctness/noUnusedVariables`, `correctness/noUnusedImports`, `correctness/noUnusedPrivateClassMembers` | `"error"` | 미사용 래퍼·변수 방치 (`dead_code` 동치물) | 점검 6 · 원칙 4 |
| `biome`: `nursery/noFloatingPromises` (및 `suspicious/useAwait`) | `"error"` | `Promise` 결과/오류 무음 폐기 (Rust `let _ =` 동치물) | 점검 4·7 · 원칙 5 (Fail-Fast) |
| `biome`: `suspicious/noEmptyBlockStatements`, `complexity/noUselessCatch` | `"error"` | 빈 `catch {}` 블록으로 오류 삼킴 | 점검 4·7 · 원칙 5 (Fail-Fast) |
| `biome`: `complexity/noExcessiveCognitiveComplexity` (`maxAllowedComplexity: 15`) | `"error"` | 깊은 중첩·거대 컴포넌트/라우트 핸들러 | 점검 2·3 · 원칙 2 (SLAP) |
| `biome`: `style/noParameterAssign`, `style/useConst` | `"error"` | 매개변수 재할당 및 불필요한 가변 바인딩 | 점검 3 · 원칙 6 |
| `biome`: `suspicious/noConsole` (`apps/server/**`, `apps/desktop/src/main/**`) | `"error"` | 구조화 로거 우회 `console.log` 및 민감 인자 노출 | 점검 8 (보안 경계) |

#### 2.3.2 아키텍처 불변식 커스텀 AST 게이트 (`tools/lint-desk-architecture.mjs`)

외부 ESLint 생태계를 중복 도입하지 않고(`DESIGN.md §9.3` Biome 2.6 단일 도구 원칙 준수), 이미 워크스페이스에 존재하는 `typescript` 표준 컴파일러 AST(`ts.createSourceFile`)로 0.5초 내 실행되는 정적 게이트 `tools/lint-desk-architecture.mjs`를 구현한다.

| 게이트 ID | 설계 근거 | 검사 대상 범위 (허용 파일) | 정적 차단 조건 (위반 시 즉시 실패) | ADR-0001 / AGENTS 매핑 |
| --- | --- | --- | --- | --- |
| **`DESK-S1`** (`no-af-outside-invoker`) | `DESIGN.md §5.1 S-1`, `M1.md C2` | `apps/**`, `packages/**` 전체<br>**유일 허용**: `apps/server/src/af/invoke.ts` | 1) 허용 파일 밖에서 `node:child_process`/`child_process`(`spawn`, `exec`, `execFile`, `fork`, `*Sync`), `Bun.spawn`, Electron `utilityProcess` 임포트·호출 금지<br>2) 허용 파일 밖에서 `'af'`, `'agent-flow'`, `'afx'` 실행 인자 배열/경로 참조 금지<br>3) `invoke.ts` 내부에서도 `exec(`/`execSync(` 및 `{ shell: true }` 옵션 사용 금지(반드시 `execFile`/`spawn` + `shell: false` 배열 argv 강제 — 커맨드 인젝션 원천 차단) | AGENTS 절대 규칙 3 · 점검 8(보안 경계) · 원칙 1(DRY) |
| **`DESK-S2`** (`declarative-routes-table-only`) | `DESIGN.md §4.8, §5.1 S-2`, `M1.md C4` | `apps/server/src/**` | 1) `apps/server/src/af/routes-table.ts` 파일에 함수 선언·화살표 함수·`if`·`switch`·삼항 연산자·루프가 존재하면 실패(오직 리터럴 선언표 `as const`만 허용)<br>2) 선언표의 액션 키가 M1 허용 집합(`start`, `abortCard`, `reconcile`, `publish`; M3 확장 시 `CONTRACTS.md` 명시 동사만 추가)을 벗어나면 실패<br>3) 서버 전 경로에서 인간 전용/코어 판단 토큰(`'--approve'`, `'--override'`, `'--take-over'`, `'spec'`, `'decision'`) 문자열을 argv에 조립하면 실패 | AGENTS 절대 규칙 3 · 원칙 2·6 |
| **`DESK-S3`** (`no-ledger-or-state-fs-write`) | `DESIGN.md §5.1 S-3`, `AGENTS.md` | `apps/server/src/**`, `apps/desktop/src/**` | 1) `apps/server/src/af/**` 및 라우트/워처 모듈에서 `node:fs`·`fs/promises`의 변이 API(`writeFile*`, `appendFile*`, `rename*`, `unlink*`, `rm*`, `mkdir*`, `chmod*`, `truncate*`, `createWriteStream`, 쓰기 모드 `open*`) 임포트·호출 전면 금지(`watch.ts`는 읽기 전용 `fs.watch`/`stat`/`readFile`만 허용)<br>2) 어느 모듈에서든 경로 식에 `agent-flow`, `AGENT_FLOW_STATE_ROOT`, `ledger.jsonl`, `control.jsonl`, `abort.intent`, `aborted.json`, `.owner`, `scope.json`, `claims`, `scopes`가 결합된 파일 쓰기·삭제 호출 차단 | AGENTS 절대 규칙 3 · 원칙 6 |
| **`DESK-S4`** (`no-second-core-db-columns`) | `DESIGN.md §4.9, §5.1 S-4`, `M1.md C2` | `apps/server/src/db/**`, `drizzle/**/*.sql`, 전 SQL 문자열 | Drizzle 테이블/컬럼 정의(`sqliteTable`, 컬럼 빌더 키 및 DB 컬럼 문자열)와 SQL 마이그레이션 DDL의 식별자에 금지 어휘 정규식 `/(abort\|cancel\|pause\|hold\|card_state\|approval_answer\|desired\|run_status\|attempt_state)/i`가 매칭되면 즉시 실패. 허용 도메인은 UI 배치·환경설정(`project_order`, `panel_layout`, `terminal_font`, `recent_filter` 등)에 한정 | AGENTS 절대 규칙 3("TS에 두 번째 코어를 만들지 않는다") · 원칙 1(DRY) |
| **`DESK-C16`** (`no-role-input-outside-wake`) | `M2.md C16`, `CONTRACTS.md §8.2` | `apps/**`, `packages/**` 전체<br>**자동 입력 유일 허용**: `apps/server/src/af/wake.ts` (사용자 키보드 패스스루 핸들러 1곳 별도 명시) | 1) `wake.ts`(및 사용자 원시 키 입력 브리지 1곳) 밖에서 역할 세션 PTY `write(...)` / `stdin.write(...)` 호출 금지<br>2) `wake.ts` 내부 AST 검사: 전달 문자열이 고정 1줄 깨우기 명령 상수(`<= 80`자, 개행 1개)여야 하며, 원장 레코드·렌더 본문·사용자 프롬프트 변수를 템플릿 보간(`${...}`)하거나 `+` 결합하면 즉시 실패 | `CONTRACTS.md §8.2` · `M2.md C16` · 점검 8 |
| **`DESK-SUPP`** (`no-unapproved-ts-biome-ignore`) | `ADR-0001` 점검 5 · 주석 예외 3, `no-comments` | `apps/**`, `packages/**` 전체 | 1) `@ts-ignore`, `@ts-nocheck`, `eslint-disable*` 전면 금지(`@ts-expect-error: <사유>`는 `*.test-d.ts` 부정 타입 시험에서만 허용)<br>2) 사유 없는 `// biome-ignore` 금지, 그리고 사유가 있더라도 `correctness/*`, `suspicious/noExplicitAny`, `suspicious/noEmptyBlockStatements`, `nursery/noFloatingPromises`, `security/*` 억제 전면 금지 | 점검 5 · 주석 예외 3 |

---

## 3. 단계적 도입(Ratchet) 및 검증 계획

### 3.1 단계별 도입 로드맵 (ADR-0001 점검 기준 6 "작업 범위" 준수)

ADR-0001 기본 점검 기준 6번(*"요청받지 않은 주변 코드 정리나 리팩터링을 섞지 않았는가"*)과 `AGENTS.md` 규칙 2번(*"하위 이슈 하나 = 패키지 하나 = 브랜치 하나 = PR 하나"*)을 엄격히 지키기 위해, 기존 코드 대규모 일괄 수정 없이 **신규 유입 즉시 차단(Diff Gate) → 수치 고정(Ratchet) → 소단위 이슈 소각** 3단계로 도입한다.

#### Phase 1: M0 종료 직후 즉시 활성화 (`agentflow-core#172`, 기존 프로덕션 로직 변경 0줄)
- **적용 대상**: `agentFlow` (`Cargo.toml`, `clippy.toml`, `tools/local-ci.sh`, `tools/lint-diff.sh`, `tools/lint_diff_lib.py`, `tools/lint-no-comments.py`, `tools/lint-rust-invariants.py`, `tools/lint_rust_lex.py`, `tools/lint-python-guards.py`, `tests/test_lint_gates.py`).
- **즉시 `deny` 전환 린트 (기존 위반 0건 실측 완료)**:
  - Rust (`Cargo.toml`): `unsafe_op_in_unsafe_fn`, `unfulfilled_lint_expectations`, `unused_must_use`, `dbg_macro`, `todo`, `unimplemented`. (`panic!`은 `origin/main` `af-git/tests` 호환을 위해 Phase 1에서 `R-INV-5` 정적 게이트로 집행한다.)
  - Python (`lint-python-guards.py`): `PY-GUARD-1` (`tests/afdesk/` 내 `skip`/`xfail` = 0 강제), `PY-GUARD-2` (`--diff`/`--staged` 시 변경 줄 + 변조 바인딩 범위로 한정해 기존 부채 `test_reconcile.py:1707` 오탐 없이 신규 P6 직접 변조 즉시 차단), `PY-GUARD-3` (무사유 `noqa`/`type: ignore`/`pragma` 및 무음 `except Exception` 차단).
- **Diff 게이트 즉시 활성화 (`sh tools/lint-diff.sh origin/main...HEAD` / `sh tools/local-ci.sh lint-static`)**:
  - `tools/lint-no-comments.py`: `--diff <merge-base>..HEAD` (기본값 `origin/main...HEAD`) 및 `--staged` 지원 — 신규/수정 줄에서 섹션 배너, 비공개 `///`, 산문 제약 주석, `biome-ignore` non-style/complexity·공백 사유·우회 변명 즉시 차단(기존 3,372줄 `//` 주석은 건드리지 않음).
  - `tools/lint-rust-invariants.py`: 신규 추가 줄/블록 기준으로 `[R-INV-1..5]`(`OFlags::CLOEXEC`, 위험 discard `let _ =` / `_ =`, `/proc` 파서 SSOT, 금지 억제·공백 `reason`, 비테스트 `.unwrap()`/`panic!()`/`SAFETY:`) 즉시 차단. (`lint-baseline.json` 전체 파일 래칫과 Phase 2 잔여 항목(`NamedExpr`/컴프리헨션 `P6`, `(( ))`/`cat<<EOF`, `panic!{}`/`Option::unwrap`)은 Phase 2에서 추가한다.)

#### Phase 2: 실측 부채의 패키지/이슈 단위 Ratchet 소각
`tools/lint-baseline.json`에 파일·규칙별 상한선(`max_count`)을 기록하고, **현재 건수가 기준선보다 줄어들면 기준선을 하향 갱신하되 단 1건이라도 증가하면 `local-ci.sh`가 즉시 실패**한다. 소각은 아래 우선순위의 독립 소형 이슈로 분리한다:

1. **소각 이슈 2-A (즉시 소각 가능한 소수 고위험 부채 — 총 18곳)**:
   - 비테스트 `.unwrap()` **3건**(`start.rs:1790`, `supervise.rs:2565, 2600`) 제거 → `clippy::unwrap_used = "deny"` 승격.
   - `SAFETY:` 누락/이격 `unsafe` **5건**(`landlock.rs:760,766`, `supervise.rs:215,706,2912`) 보완 → `clippy::undocumented_unsafe_blocks = "deny"` 승격.
   - 유령 억제 `reconcile.rs:2790` 1건 및 이미 연결된 `seams.rs` `#[allow(dead_code)]` **9건** 제거.
2. **소각 이슈 2-B (`P6` 결함 수정 및 Python 억제 정리)**:
   - `tests/afdesk/harness.py:1119` `".agent-flow/runs"` 오타 수정 + `.owner` 등 금지 토큰 보강 + `tests/afdesk/test_reconcile.py:1707` 직접 쓰기 제거(실제 프로세스/이음새로 대체).
   - `tests/pyproject.toml` `pythonpath = [".", "tests"]` 설정으로 `tests/afdesk/` 무사유 `# noqa: E402` 제거 및 `tests/afdesk/` 무음 `except Exception:` 6건을 구체적 OS 예외로 축소.
3. **소각 이슈 2-C (`OFlags::CLOEXEC` 및 죽은 래퍼 정리)**:
   - `DIR_FLAGS` 상수 **8곳**에 `.union(OFlags::CLOEXEC)` 일괄 반영 → `R-INV-1` baseline **0건** 달성.
   - 프로덕션 호출 0건 죽은 래퍼 **7건**(`reconcile.rs:2338`, `control.rs:1522,1529`, `verify.rs:2928,3329,3337,3342`) 삭제 및 잔여 `#[allow]`를 사유 명시 `#[expect(..., reason = "...")]`로 전환 → `clippy::allow_attributes = "deny"` 승격.
4. **소각 이슈 2-D (장기 래칫 — 만지는 파일에서만 점진 감축)**:
   - `too_many_arguments`(28건), `fn_params_excessive_bools`(4건), `too_many_lines > 100`(122건), 일반 `let _ =`(407건), `/proc` 파서 단일화는 기능 이슈에서 해당 함수를 수정할 때만 함께 감축한다.

#### Phase 3: `agentflow-desk` M1 포크 첫 커밋(`M1 C1`) Day-1 강제
- `M1 C1`(`fork-strip`) 수락 조건에 아래 4가지를 묶어 첫 커밋부터 예외 없이 작동시킨다:
  1. 포크 원본의 `.github/workflows/` 디렉터리 전량 삭제(`M1.md §2`).
  2. `biome.json`(Biome 2.6) + `tsconfig.base.json`(strict 플래그 세트) 설치.
  3. `tools/lint-desk-architecture.mjs`(`DESK-S1..S4`, `DESK-C16`, `DESK-SUPP`) 및 `tools/lint-no-comments.py --lang ts,tsx`를 루트 `package.json`의 `"lint"` 스크립트에 연결.
  4. 포크 원본(CodeDen) 기존 UI 파일에 스타일 경고가 존재할 경우, 수정하지 않은 원본 UI 경로에만 읽기 전용 baseline을 걸고 **`apps/server/src/af/**`, `apps/server/src/db/**` 및 M1 이후 생성·수정되는 모든 파일에는 baseline 면제 0건**을 적용한다.

---

### 3.2 린트 변이 검증 설계 ("위반 시 실패" — Mutate-to-Fail)

`AGENTS.md` 절대 규칙 3번(*"장치를 끄면 실패하지 않는 시험을 쓰지 않는다"*)을 린트 게이트 자체에도 그대로 적용한다. §1.B.6에서 확인했듯 `harness.py`의 `P6` 검사기는 `".agent-flow/runs"` 점 하나 오타 때문에 실제 위반(`test_reconcile.py:1707`)을 놓쳤다. 따라서 모든 정적 게이트는 **최소 양성(위반) 샘플과 최소 음성(정당 예외) 샘플을 주입하는 자동 자가 시험**을 동반해야 한다.

- **구현 위치**:
  - `agentflow-core`: `tests/test_lint_gates.py` (`tests/test_dev_config.py`와 동일하게 빠른 무상태 단위 시험으로 `local-ci.sh`에서 상시 실행)
  - `agentflow-desk`: `tools/__tests__/lint-desk-architecture.test.ts` (`pnpm test` 및 `pnpm lint`에서 상시 실행)

| 대상 규칙 ID | 최소 위반 변이 샘플 (반드시 `rc != 0` + 해당 규칙 코드 출력 증명) | 최소 정당 통과 샘플 (반드시 `rc == 0` 증명) |
| --- | --- | --- |
| `R-INV-1` (`CLOEXEC`) | `openat(&dir, "x", OFlags::RDONLY \| OFlags::NOFOLLOW, Mode::empty())` | `openat(&dir, "x", OFlags::RDONLY \| OFlags::NOFOLLOW \| OFlags::CLOEXEC, Mode::empty())` |
| `R-INV-2` (`let _ =`) | `let _ = seams::fault("guard.started");` 및 `let _ = fsync(fd);` | `seams::fault("guard.started")?;` 및 `let _ = writeln!(io::stderr(), "err");` |
| `R-INV-3` (`/proc` SSOT) | 비허용 모듈 `crates/af-cli/src/foo.rs` 내 `fs::read_to_string("/proc/locks")` | 지정된 단일 파서 모듈 내 `/proc/locks` 읽기 |
| `R-INV-4` (`#[allow]`) | `#[allow(dead_code)] fn unused() {}` 및 사유 없는 `#[expect(clippy::too_many_arguments)]` | `#[expect(clippy::unnecessary_cast, reason = "Darwin st_dev is i32 while Linux is u64")]` |
| `NC-1..5` (`no-comments`) | ① `// ---- Step 1 ----`<br>② `fn helper() {}` 위 `/// helper docs`<br>③ `// IMPORTANT: must not call before lock`<br>④ `// workaround for #184` | ① `// SAFETY: fd is valid and owned by this stack frame.`<br>② `pub fn api()` 위 계약 `///`<br>③ `// SPEC CONTRACTS.md §6.2: kernel kernfs returns ENODEV as well as ENOENT` |
| `PY-GUARD-1` (`skip`/`xfail`) | `@pytest.mark.skip("flaky")` 및 `pytest.xfail("todo")` | `pytest.mark.parametrize` 내 일반 문자열 `"... 1 xfailed ..."` |
| `PY-GUARD-2` (`P6`) | ① `(ctx.common / "agent-flow" / "runs" / rid / "test.lock.owner").write_text("{}")` (**실제 누수 재현 샘플!**)<br>② `[sys.executable, "-c", "open(p + '/ledger.jsonl', 'a').write('x')"]` | `(tmp_path / "work" / "notes.txt").write_text("ok")` 및 `harness.run_af(["abort", "--run", rid], ...)` |
| `PY-GUARD-3` (`# noqa`·`except`) | 무사유 `# noqa: E402` 및 `except Exception: pass` | `# noqa: BLE001 — hook boundary must never emit raw traceback` |
| `DESK-S1` (`S-1`) | `apps/server/src/routes/cards.ts`에서 `import { spawn } from 'node:child_process'` 또는 `invoke.ts`에서 `spawn('af', args, { shell: true })` | `apps/server/src/af/invoke.ts`에서 `execFile(afBin, argv, { shell: false })` |
| `DESK-S2` (`S-2`) | ① `routes-table.ts` 안에 `if (cond)` 분기 삽입<br>② 라우트에서 `['continue', '--approve', token]` 조립 | `routes-table.ts`의 순수 `as const` 선언 객체 (`start`, `abortCard`, `reconcile`, `publish`) |
| `DESK-S3` (`S-3`) | `apps/server/src/af/watch.ts`에서 `fs.writeFile(path.join(common, 'agent-flow/control.jsonl'), ...)` 또는 `fs.unlink(ownerPath)` | `watch.ts`에서 `fs.watch` + 읽기 전용 `fs.readFile` |
| `DESK-S4` (`S-4`) | `schema.ts`에 `cardState: text('card_state')` 또는 `desired: text('desired')` 또는 `holdGen: integer('hold_gen')` 컬럼 선언 | `schema.ts`에 `panelLayout: text('panel_layout')`, `projectOrder: integer('project_order')` 선언 |
| `DESK-C16` (`wake`) | ① `apps/server/src/routes/wake.ts`에서 `pty.write('af continue\n')`<br>② `wake.ts` 내부에서 ``pty.write(`af continue ${ledgerLine}\n`)`` | `apps/server/src/af/wake.ts`에서 고정 상수 `const WAKE_LINE = 'af continue\n'` 단일 전송 |
| `DESK-SUPP` (억제 차단) | `// @ts-ignore` 또는 `// biome-ignore suspicious/noExplicitAny: temp` | `*.test-d.ts` 내 `// @ts-expect-error: verifying invalid action key is rejected` |

---

### 3.3 2026-12-02 전 GitHub CI 비활성 준수 및 로컬 실행 구성

`AGENTS.md` 절대 규칙 3번에 따라 **2026-12-02 이전에는 GitHub Actions 워크플로를 추가하거나 실행하지 않는다.** 모든 게이트는 개발자·에이전트 로컬 환경과 리뷰 수락 명령에서만 돈다.

1. **`agentflow-core` (`tools/local-ci.sh`) 연동**:
   - `tools/local-ci.sh`의 `rust)` 블록 직전에 `lint-static)` 단계를 신설하고 기본 전체 실행 및 `sh tools/local-ci.sh lint-static` 단독 실행(실행 시간 `< 2초`)을 지원한다:
     ```sh
     python3 tools/lint-no-comments.py --diff "${LINT_BASE:-origin/main}...HEAD"
     python3 tools/lint-rust-invariants.py --baseline tools/lint-baseline.json
     python3 tools/lint-python-guards.py --baseline tools/lint-baseline.json
     ruff check tests tools
     pytest -q -p no:cacheprovider tests/test_lint_gates.py
     ```
2. **`agentflow-desk` (`package.json` `pnpm lint`) 연동**:
   - 루트 `package.json`의 `pnpm lint`가 단일 진입점으로 아래 4단계를 직렬 실행한다:
     ```json
     {
       "scripts": {
         "lint": "biome check . && tsc -b --noEmit && node tools/lint-desk-architecture.mjs && python3 tools/lint-no-comments.py --lang ts,tsx --diff origin/main...HEAD"
       }
     }
     ```
3. **PR 생성 전 워크플로 비활성 검증 자동화**:
   - PR 제출 전 수락 점검에 `gh api repos/<owner>/<repo>/actions/workflows --jq '.workflows[].state'`의 모든 줄이 `disabled_manually`(또는 워크플로 0개 — `agentflow-desk` M1 C1에서 `.github/workflows/` 삭제 시 빈 출력)임을 확인하는 검사를 유지한다.

---

## 4. 미확인 — 추론 제외

추론 금지 원칙에 따라, 작업 격리 규칙 또는 현재 저장소 상태로 인해 직접 실행·확인하지 못한 항목을 아래와 같이 분리한다.

1. **CodeDen 포크 원본(`911551159b30ae44367c1cea5f2ba3fa9f755346`)의 기존 코드 상태 미확인**:
   - 현재 `/Users/namdoo/Developer/Aiproject/agentflow-desk` 저장소에는 `AGENTS.md`, `docs/adr/0001-coding-and-design-principles.md`, `design/**` 문서만 존재하며 CodeDen 포크 소스는 M1 C1 이슈에서 반입될 예정이다. 따라서 포크 원본 TypeScript/React 코드 내 기존 주석·`any`·린트 억제 건수는 추정하지 않고 M1 C1 반입 직후 실측 대상으로 남긴다.
2. **`cargo clippy` / `rustc` 컴파일러 실실행 진단 수치 미확인**:
   - 진행 중인 M0 병렬 작업과의 충돌을 막기 위한 격리 규칙(`cargo` 빌드·클리피 실행 절대 금지)을 준수하여 `cargo clippy` 바이너리를 직접 호출하지 않았다. 본 문서의 Rust 실측 수치는 모두 `git cat-file` 원문에 대한 렉서·구문 분석으로 확정된 값이며, 타입 추론과 매크로 확장이 필요한 컴파일러 전용 린트(`clippy::implicit_clone`, `clippy::needless_pass_by_value`, 정확한 `clippy::cognitive_complexity` 점수, Linux 전용 타깃 조건부 컴파일 경고 등)의 실제 건수는 M0 종료 후 단독 환경에서 `cargo clippy` 실행으로 확정해야 한다.
3. **Colima Linux VM 및 `/var/tmp/afdesk` 내부 상태 미확인**:
   - 격리 규칙에 따라 `colima` 명령 및 `/var/tmp/afdesk` 경로에는 일절 접근하지 않았다.
4. **`ruff` 및 `biome` 바이너리 실실행 결과 미확인**:
   - 현재 `agentFlow`에 `ruff.toml`이 없고 `agentflow-desk`에 `package.json`/`biome.json`이 아직 없으므로 외부 린터 바이너리 실행 출력 대신 Python 표준 `tokenize`/`ast` 전수 파싱 결과만 정량 근거로 사용했다.
