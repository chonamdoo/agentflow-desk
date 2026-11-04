# 실행 가능한 작업 명세 — 2026-11-04 인계

GitHub 이슈를 읽지 못하는 환경(Codex 클라우드 등)에서도 이 파일만으로 다음 작업을 시작할 수 있게 쓴다. 추적의 정본은 에픽 #105다. 작업을 끝내면 **이 파일과 #105 체크리스트를 둘 다** 갱신한다.

## 모든 작업에 공통

1. 시작 전에 `AGENTS.md`(루트)를 읽는다. 특히 다음을 지킨다.
   - 회귀 원장 대조: `references/v1@b421c977/README.md` 절차, `docs/regression-ledger/v2-mapping.{jsonl,md}`.
   - 설계를 먼저 고친다: `docs/design/agent-flow-v2-design.md`. PR에 §번호를 적는다.
   - guard(pytest, `tests/`)를 먼저 RED로 쓴다.
2. 환경을 준비한다.

```bash
sh tools/dev-setup.sh
```

3. 기준선을 확인한다.

```bash
sh tools/local-ci.sh
```

4. 빌드와 시험(잦은 반복용).

```bash
cargo build --release --locked --target x86_64-unknown-linux-musl -p af-cli
```

```bash
uv run --project tests --locked pytest -q -p no:cacheprovider tests/<file>.py
```

   - pytest는 `target/x86_64-unknown-linux-musl/release/af`를 쓴다. Rust를 고친 뒤에는 **항상 release를 다시 빌드한다.**
   - 실행 뒤 `rm -rf /tmp/pytest-of-$(id -un)`. 지우지 않으면 디스크가 찬다.
5. 끝나기 전에 `sh tools/local-ci.sh`가 fail 0이어야 한다. macOS 관련을 고쳤다면 darwin-check 통과도 확인한다.
6. 커밋 메시지·PR에 모델 식별자를 넣지 않는다. PR 본문에 `원장 #N — 유지|변경(사유)`를 적는다. **Stage C v2 pin 파일**(`evals/skills/stage_c_v2_pins.json`이 나열하는 파일)은 건드리지 않는다.

표기: 🧑 = 사람·Mac·비공개 자원이 필요해 Codex 혼자 끝낼 수 없음 · 🤖 = 이 저장소만으로 실행 가능 · ❓ = 먼저 사용자 결정 필요(추천안 포함)

---

## P0

### T1 🧑 macOS 실기기 검증
- **어디서**: 사용자 Mac(Apple Silicon), 브랜치 `claude/friendly-maxwell-jg5b1z`, 명령 `sh tools/local-ci.sh`. `rust`·`cargo-deny`·`build-darwin-arm64`가 돈다.
- **보는 것**:
  - `crates/af-sandbox/src/lib.rs`의 `seatbelt_confines_reads_writes_protected_names_and_network`가 통과하는가.
  - `af sandbox probe`가 `"backend": "seatbelt"`를 내는가.
  - `crates/af-sandbox/src/supervise.rs`의 `an_unreaped_exited_child_is_no_longer_running`이 통과하는가.
- **실패하면 고칠 곳**: 둘 다 `[추정]`이다.
  - `crates/af-sandbox/src/seatbelt.rs`의 `MACH_SERVICES`(허용 mach 서비스)
  - `crates/af-sandbox/src/profile.rs`의 `MACOS_SYSTEM_READ`(verify 읽기 집합)
  - 거부 로그는 `log show --predicate 'sender == "Sandbox"' --last 5m`로 본다. 보정 내용은 설계 §32.x `feat/1b-darwin-port`에 실측으로 기록한다.

### T2 🧑 macOS에서 실제 run 1회
- reviewer CLI 2개를 pin한다. claude·codex CLI가 로그인된 상태여야 한다.

```bash
af install --toolchain claude=<path> --toolchain codex=<path>
```

- 웹앱(npm) 또는 Android 저장소에서 `af start` → plan → work → verify → review → `run.done`까지 간다. 막히면 `af status` 출력과 ledger(`.git/agent-flow/runs/<run>/ledger.jsonl`)를 남긴다.

### T3 ❓ PR #104 처리
- 범위는 12개 커밋이다(npm ci, #102, #103, macOS 포트, 로컬 CI, 인계).
- 추천: T1이 통과한 뒤 한 번에 머지한다. 커밋이 영역별로 나뉘어 있어 리뷰는 커밋 단위로 할 수 있다. 쪼개려면 `cfe5394`(npm ci), `eb90b7a..78a9abe`(#102), `aace8b6..6f67e45`(#103), `0d891ad..dae06ce`(darwin), 나머지(로컬 CI·인계) 순으로 cherry-pick한다.

## P1

### T4 🤖 #99-1 `af install` exclude 경고 오탐
- **증상**: 새 저장소에서 `af install`이 kit 블록 자신의 `!` 예외 줄(`!/.agent-flow/team.yaml`, `!/.agent-flow/spec.md`)을 "exclude hides a team-tracked path"로 경고한다.
- **원인**: `crates/af-install/src/install.rs` 약 2661행이 `git check-ignore --no-index -v`의 출력 줄을 전부 경고로 낸다. `-v`는 `!`(negated) 패턴에 매칭된 경로도 출력한다.
- **RED guard 먼저**(`tests/test_install.py`):
  1. 새 저장소 `af install` 출력에 `exclude hides a team-tracked path`가 0줄이다.
  2. 음성 대조: 사용자가 kit 블록 **뒤에** `/.agent-flow/spec.md`를 무시하는 줄을 넣으면, 그 줄을 지목하는 경고가 정확히 1줄이다.
- **수정 방향**: 출력 줄의 pattern 필드가 `!`로 시작하면 건너뛴다. 또는 `-v` 없이 실제로 무시되는 경로만 얻은 뒤 그 경로에만 `-v`로 위치를 붙인다.
- **원장**: 관련 항목을 `v2-mapping.md`에서 `exclude`로 찾아 유지·변경을 적는다.

### T5 ❓ #99-2 `af render --task` 무토큰 빈 출력 안내
- **현재**: 토큰이 없으면 stdout·stderr가 모두 비고 rc 0이다(`crates/af-cli/src/render_cmd.rs`, #232 계약).
- **추천**: stderr에 한 줄만 낸다. 예: `render: no attempt token (AF_ATTEMPT_TOKEN) — output withheld (#232)`. stdout은 계속 비우고 rc 0을 유지하며, 내용·digest는 노출하지 않는다.
- 채택하면 설계 §6 `render` 행을 먼저 고친다. guard는 `tests/test_render.py`에 둔다.

### T6 🤖 #98 사이클 결함 guard (B1–B4)
- **B4**(먼저): verify 실행 중 worker ws의 tracked·untracked 파일을 바꿔도 그 verify 결과(`green`/`fail`, `tree_hash`)가 바뀌지 않고 `invalid`도 나지 않는다.
  - guard 위치는 `tests/test_verify_review.py` 근처다.
  - 느린 gate fixture(`vh.gate_script`로 sleep)를 띄운 동안 ws를 수정한다.
- **B3**: 서로 다른 두 run의 `continue`(verify)를 동시에 돌려도 각 결과가 단독 실행과 같다. `tests/concurrency/`를 참고한다.
- **B2**: 사전 차단 규칙을 우회한 쓰기(리터럴을 쪼갠 경로, 간접 실행)도 sandbox가 거부하는지 확인하는 guard를 찾고, 없으면 추가한다. **사전 차단 규칙 자체는 늘리지 않는다**(AGENTS.md).
- **B1** ❓: 리뷰가 bundle pin 자산(profile gate, composition, 스킬 본문, review 템플릿) 변경을 요구할 때의 처분을 설계 §14.1에 적는다. 추천은 abort-only로 열거(INV-9)하고 사용자에게 비용을 안내하는 것이다.

### T7 🤖 Robolectric 런타임 jar — 선언 경로로 정식화 (#103 이관)
- **현재**: 사용자가 init script에 `robolectric.offline=true`·`robolectric.dependency.dir=<RO 캐시 아래 디렉터리>`를 넣어야 한다. 설정 예는 `README.md` §4.2.
- **설계안**: `provision.gradle.robolectric_jars: <절대경로|~/…>` 키를 추가한다.
  - 검사는 `ro_dep_cache`와 같은 규칙이다(`crates/af-decl/src/profile.rs`의 `gradle()` 닫힌 키 목록).
  - verify가 그 디렉터리를 읽기 집합에 넣는다(`crates/af-cli/src/verify.rs` `jvm_setup`).
  - 제어기 init script(`GRADLE_INIT_BODY`)가 Test task에 두 system property를 준다.
  - 설계 §32.x `feat/1a-gradle-home-provision`에 먼저 쓴다.
- **guard**(`tests/test_verify_jvm.py`):
  - 선언하면 Test JVM이 두 property를 받는다. fake gradlew가 init script 내용을 확인하는 방식이다.
  - 선언이 없으면 `W-ROBOLECTRIC` 경고가 그대로다.
- `W-ROBOLECTRIC`(`crates/af-cli/src/start.rs` `gradle_offline_banners`)은 이 키가 있으면 내지 않게 바꾼다.

### T8 🧑 prefetch 실제 내려받기 확인 (#103 이관)
- 직접 인터넷이 되는 기계(Mac)에서 `provision.gradle.prefetch: true`로, RO 캐시를 비운 채 verify를 1회 돌린다.
- receipt `provisioning.gradle.prefetch.result == "ran"`이고 gate가 `green`이면 통과다.
- 재현 스크립트: `docs/handoff/2026-11-04/drive_verify.sh`.

### T9 🤖 `af skill attach --dry-run` · `af skill check`에 형식 미리보기와 W-HOOK (#102 이관)
- **현재**: 노드별 `budget`만 보인다(`crates/af-cli/src/skill_cmd.rs` 약 719·786행). index/inline 형식과 hook 상한 초과 여부는 `start`에서만 보인다.
- **할 것**: 같은 계산을 공유해 노드별 `form: inline|index`와 `hook_estimate_bytes`를 출력에 더한다.
  - 형식 판정은 `crate::skillset::Set::forms`, index 바이트는 `start.rs`의 `index_floor`를 쓴다.
  - 바닥이 10,000 B를 넘으면 `W-HOOK` warning을 낸다. 경고만 내고 차단하지 않는다.
- **설계**: §32.x `feat/1b-skill-index`의 "넘긴 것"에서 이 항목을 옮겨 적는다.
- **guard**: `tests/test_skill_attach.py`. 4 KB 넘는 attach는 `form: index`가 나오고, 작은 attach는 `inline`이다.

### T10 🧑 실 모델 smoke — index 형식 준수 측정 (#102 이관)
- **필요한 것**: 비공개 `chonamdoo/agent-flow-evals-private`의 lumi-app(B0 `f133c98`, F1–F3 과제), v1 스킬(`chonamdoo/agent-flow@b421c97`), 모델 호출 예산.
- **잴 것**: run마다 `skill.read` 비율(`af status`의 `skills_read`), rework 원인 분류, `render.submitted.scope`.
- **준비**: `docs/handoff/2026-11-04/v1_skills_to_project.py`, 기준선 `evidence/baseline-B.md`.

## P2

- **T11** 🤖 Codex·OMP 읽기 관측(셸 `cat` 경로 추출). 휴리스틱이라 보류했다. 착수 전에 설계 결정이 필요하다.
- **T12** ❓ §6.3 inline vs pointer 실험, B′ 후보. **Stage C v2가 끝난 뒤에** 한다. 근거는 `evidence/issue-102-final-r4.md` §6.
- **T13** 🤖 provisioning proxy 전달. verify env allowlist는 `af-evidence::env`이고, `HTTPS_PROXY`와 JVM proxy 속성이 대상이다. 비밀 검사가 필수다.
- **T14** 🤖 macOS subreaper 부재의 대안 검토(`setsid` 자손 관측). 설계 §32.x `feat/1b-darwin-port`의 "알려진 약화".
- **T15** ❓ macOS 서명·공증, `installer/install.sh`의 Darwin 허용, npm `darwin-arm64` 패키지(packaging P4).
- **T16** 🤖 로컬 CI의 arm64 `--version`을 qemu로 실행하는 단계(`qemu-user-static`).

## 근거 자료 (`evidence/`)

- `baseline-A.md`·`baseline-B.md`: #102 3번 전후 실측(모델 호출 0).
- `issue-102-final-r4.md`: #102 최종안 본문(r4).
- `research/`: 스킬 전달 조사(39개 하네스), 하네스·유사 시스템 딥리서치, 주장 검증 G1–G3. 외부 저장소는 고정 sha에서 정적으로 읽기만 했다.
- `reviews/`: 적대적 리뷰 원문(Fable 5.1 r1, GPT-6 Astra r1). **Fable은 2026-11-04부터 쓰지 않는다**(사용자 결정). 기록용으로만 둔다.
