# 설계 동결 결정표 (2026-10-30)

**상태: 사용자 승인 2026-10-30 — "다 너의 추천안으로 진행해". 아래 모든 행은 권고안으로 확정된다.** 기본값을 바꾸는 행(K3·O2·V4·S8)은 동결 PR `feat/1b-freeze-defaults`로 구현하고, ⚠외부 행은 권고대로(P1: 11월 1일 CI green 확인 뒤 보호 적용, P2·P3: 게시는 확증 Stage C 뒤 별도 결정) 집행한다.

기준: `main` 64d77ae. 출처는 설계 정본 `agent-flow-v2-design.md` §31(잠정 기본값), §32.x 각 PR의 "구현 확정"에 있는 열린 질문·사용자 결정점, §34·§35, 그리고 앞선 세션에서 남은 항목이다. 기본값은 모두 코드나 설계 본문과 대조했다. 이 표는 결정을 위한 요약이므로, 확정되면 정본 §31 행과 해당 절을 같은 PR에서 고친다(AGENTS.md 규칙).

## 먼저 볼 것 (5줄)

1. ~~**`main`이 보호되지 않은 상태다**~~ **해소(2026-11-02, P1 집행)** — 당시 GitHub API에서 branch protection은 404, rulesets는 `[]`였다. CI green 확인 뒤 `ci.yml` 머리의 required check 8개로 보호를 켰다(P1 행).
2. **외부 게시(npm·GitHub Release·이름 선점)는 지금 하지 않는다.** 현재 코드에는 게시 잡이 없다. 확증 Stage C가 끝난 뒤 이름 확인과 함께 따로 결정하는 것을 권한다(P2·P3, 되돌릴 수 없음).
3. **확증 Stage C 승인이 필요하다** — 봉인 코퍼스 v2, 가설 재등록, 예산이다. 그 전에 treatment 바이트를 바꾸는 S행(S2–S9)을 지금 값으로 동결해야 한다. Stage C 뒤에 바꾸면 새 treatment가 되어 다시 측정해야 한다.
4. **abort 뒤 에이전트가 run을 다시 시작한 문제는 entry 스킬에 막는 규칙이 없다**(`assets/skills/agent-flow/SKILL.md` C8은 `af abort`까지만 다룬다). 이 규칙도 treatment를 바꾸므로 동결 전에 한 줄 추가하는 것을 권한다(S8).
5. 파괴적 기본값(`uninstall --purge-state`·`gc`·편집본 처리)은 모두 dry run이거나 보존이라 일괄 승인해도 된다. 기본값을 바꾸자고 권하는 것은 세 곳뿐이다: 팀 tarball의 `--sha256` 없는 첫 pin(K3), `managed_hooks_present`의 `false`(O2), 재사용 run의 SPEC baseline(V4).

표기: **⚠외부** = 밖으로 공개되거나 저장소 설정을 바꾸는 항목이라 되돌릴 수 없거나 되돌리기 어렵다. **⚠삭제** = 데이터 삭제와 관련된 항목이다. "Stage C" 열에서 Y는 확증 Stage C 전에 정해야 한다는 뜻이고, N은 동결 뒤에 정해도 된다는 뜻이다.

## P. 공개·저장소 설정·환경

| id | 질문 | 현재 보수 기본값 | 대안 | 권고 (이유) | Stage C |
|---|---|---|---|---|---|
| P1 ⚠외부 | `main` 보호와 required check를 언제 켜나 | **보호 없음**(API 404, rulesets 0). Actions 쿼터는 11월 1일까지 소진 상태라 그동안 로컬 검증 뒤 머지(§20.3). `fuzz-kani.yml`은 한 번도 돌지 않음(`docs/fuzzing.md`) | 지금 켜기 / 계속 없음 | 11월 1일 CI 첫 run(arm64 qemu·darwin 포함)이 green인지 본 뒤, required 8개(rust·build-linux-x64·python-minimum·landlock·install-smoke·build-linux-arm64·install-smoke-npm·v1-roundtrip)와 PR 필수로 켠다 (동결 commit이 CI 검증을 받아야 Stage C가 pin하는 kit을 믿을 수 있다). **집행(2026-11-02)**: pytest 3 job의 userns 실패를 #78로 고친 뒤 required 8개 green 확인, 보호 적용 — required 8개, `strict: false`, admin 포함, 승인 0명, force push·삭제 금지. darwin은 required 밖(P4) | Y |
| P2 ⚠외부 | npm·GitHub Release 게시 | 하지 않음. `release.yml`은 `workflow_dispatch` dry run으로 tarball 아티팩트만 만들고 게시 잡은 없음(§32.x packaging) | 확인 뒤 게시 잡 PR(플랫폼 3개 → wrapper, `--provenance`) | Stage C 뒤까지 하지 않음 (게시한 버전은 회수할 수 없고, 아직 측정 전 제품이다) | N |
| P3 ⚠외부 | npm 이름과 prerelease dist-tag | `agent-flow-kit`(major 2)과 `agent-flow-kit-{linux-x64,linux-arm64,darwin-arm64}`, 이름 가용성은 `[추정]`. prerelease는 `next` | scope 패키지 `@<org>/…` / `latest` | 게시를 결정할 때 가용성을 확인하고 unscoped와 `next`를 유지한다 (v1 계보와 이어지고, `latest`가 prerelease에 덮이지 않는다) | N |
| P4 | darwin-arm64 | 빌드 정의만 있음(비required, 미서명). 소스 이식은 `feat/1b-darwin-port`로 따로 하고, 그 전까지 install.sh·release에 darwin 없음. 공증은 이후(P4 §31) | 이식 없이 1b 종료 / 지금 이식 | 이식 없이 1b를 끝내고 이식은 Stage C 뒤로 미룬다 (Stage C와 CI는 Linux 전용이다). **2026-11-02**: CI `build-darwin-arm64`에 `continue-on-error: true`(#81) — Landlock·`libc` Linux 전용 API로 늘 실패해 run 결론을 깨던 것을 막는다. 이식 PR이 이 줄을 지운다 | N |
| P5 | AGENTS.md 환경 줄에 Node를 넣나 | 넣지 않음. 그런데 npm guard·`install-smoke-npm`은 Node ≥ 18이 없으면 skip이 아니라 실패한다(§32.x packaging) | 추가 | "Node ≥ 18 + npm(packaging guard 전용, 제품 런타임 아님)"을 추가한다 (이미 guard의 전제 조건이므로 문서를 실제에 맞춘다). **집행**: 정본 §32.x packaging과 `AGENTS.md` 환경 절에 반영했다. 제품·treatment 바이트 변경 없음 | N |
| P6 | "v1 재설치 가능"을 실제 v1로 확인하나 | V1–V8 fixture 판정(`tools/v1-roundtrip.sh`)만 함. 이 저장소는 v1을 실행하지 않음 | 사용자가 v1 설치본으로 `v1 install → v1 status`를 1회 실행 | 1b 종료 전에 사용자가 1회 확인한다 (에이전트가 할 수 없는 유일한 확인이다) | N |

## D. 삭제·되돌릴 수 없는 로컬 동작

| id | 질문 | 현재 보수 기본값 | 대안 | 권고 (이유) | Stage C |
|---|---|---|---|---|---|
| D1 ⚠삭제 | `uninstall --purge-state`의 실행과 범위 | 플래그만 주면 전체 dry run(쓰기 0), `--purge-state --apply`일 때만 실행(`--force`·TTY 확인 없음). 대상은 종결되고 깨끗한 ledger이면서 ws가 디스크·git 어디에도 없는 run뿐이고, ledger를 `archive/`에 봉인한 뒤 runtime에서 제거. **ws·int 브랜치·archive는 지우지 않음.** 종결 run의 stale claim은 제거 | `--purge-state`만으로 실행 / §7.5 판정으로 ws까지 제거 | 유지한다 (ws 삭제는 3단계 정리 계약과 함께 다뤄야 한다) | N |
| D2 ⚠삭제 | 사용자가 편집한 kit 자산 | install의 은퇴 자산 편집본은 보존하고 1회 알림. uninstall은 편집본·git 추적 자산을 보존하고 매번 보고. kit 소유 원본 바이트는 byte-exact 백업(`backups/<G>/`) 뒤 삭제. `--force-managed`는 명시했을 때만 백업 뒤 되돌림 | v1처럼 백업 뒤 삭제 / 백업 없이 삭제 | 유지한다 (사용자 바이트를 암묵적으로 잃는 경로가 0이다) | N |
| D3 ⚠삭제 | `af gc`와 활성 run의 지난 attempt binding 줄 | `gc`는 기본 dry run(`--apply`일 때만 삭제). 종결 run 로그만 수거. 활성 run의 `.superseded` 줄은 보고만 하고 수거 0(install-maint·multi 공통) | 기본 삭제 / 압축 재작성 | 유지한다 (append-only 로그를 다시 쓰면 owner·usage 기록이 gc 시점에 따라 달라진다) | N |
| D4 | 정확히 일치하지 않는 v1 잔재 | 등록 항목 잔재는 지우지 않고 install 거부를 유지(사람이 지움). 파일 잔재는 보고만 하고 차단하지 않음 | 휴리스틱 제거 / 파일 잔재도 차단 | 유지한다 (모르는 바이트를 지우지 않는다) | N |

## X. 기계를 떠나는 데이터(export)

| id | 질문 | 현재 보수 기본값 | 대안 | 권고 (이유) | Stage C |
|---|---|---|---|---|---|
| X1 ⚠외부 | 무엇이 기계를 떠나도 되나, 그리고 표지 digest·identity·레지스트리 | `--support`는 `--redact-free-text`를 강제하고 render·review·verify·plan·handoff 바이트를 빼며 digest만 남김. 기본 export(같은 팀 감사용)는 원문 포함. 표지 digest는 평문 sha256. identity redaction을 끄는 플래그 없음. 통제 필드의 식별자·절대 경로는 그대로 | support 원문 opt-in / run 비밀 키 HMAC / 끄기 플래그 / 레지스트리 확장 | 전부 유지한다 (support 번들은 제3자에게 가는 것이 기본 경로다. 비밀은 append 전 `secret_shaped()`가 막고, HMAC은 받는 쪽 대조를 막는다) | N |

## S. 확증 Stage C의 treatment·측정에 직접 닿는 것

| id | 질문 | 현재 보수 기본값 | 대안 | 권고 (이유) | Stage C |
|---|---|---|---|---|---|
| S1 | 확증 Stage C 실행 승인 | 봉인 v1은 소진(탐색 120 run, $117.4). §20.3 순서는 설계 동결 → 봉인 코퍼스 v2 → 가설 재등록 → 1회(사용자 확인). 실행 규약 예산은 약 $600, §17 상한은 $2,000 | 1b 종료 조건을 더 채운 뒤 / S7 실험 먼저 | P1·S2–S9를 동결한 뒤 v2를 봉인하고 상한 $2,000 안에서 1회 실행한다 (봉인 v2는 한 번만 쓸 수 있으므로 treatment를 먼저 고정해야 한다) | Y |
| S2 | 열린 결정·반박 상한(§35) | `decisions{max_open: 2, max_total: 8}`(override 상한 12), handoff당 `open_decisions` ≤ 4·`rebuttals` ≤ 6, `USER_DECISIONS_MAX` 3 KiB·`WORKER_NOTES_MAX` 4 KiB·`REVIEW_SHOW_MAX` 24 KiB(`af-decl/src/policy.rs` 일치). 하네스는 답하지 않고 `waiting_user_decision`을 별도 결과로 집계(2026-10-29 확정) | 다른 수치 | 유지한다 (smoke에서 상한에 닿은 run이 0이다. 바꾸면 treatment가 바뀐다) | Y |
| S3 | render 예산과 재작업 사유 상한 | `policy.render.max_tokens` 8,000, per_skill 32 KiB(오류)·per_node 128 KiB(경고) `[추정]`. Rework reasons는 reviewer당 2 KiB·전체 3 KiB(kit 상수). envelope 상한은 `render.max_tokens` 32,000 `[잠정]` | 1a 실측 뒤 다른 수치 | 지금 값으로 동결한다 (최악 rework golden이 2,062 est_tokens로 8,000 안에 들고, "C-skill 뒤 고정"의 그 시점이 지금이다) | Y |
| S4 | stop-gate가 막는 범위 | 한 stop 연쇄에 1회(`stop_hook_active`가 true이거나 없으면 막지 않음, 상태 쓰기 0). 막는 상태는 제어기 단계 대기와 보고되지 않은 work commit뿐이고, 사람·attestation 대기와 blocked는 알림만 **(2026-11-10 정정: 2026-11-08 개정(#12 O-12, 9cc039d)부터 이 세션의 plan·work 단계 render(새 commit 없음)도 1회 막는다 — 설계 §32.x `feat/1b-hooks-3`, `af-cli` `stopgate.rs`. Stage 3b(af 8719bc5)는 이 행의 이전 규칙으로 돌았다)** | attempt당 N회 / `handoff_pending`도 막기 | 유지한다 (Stage C on arm의 "세션 뒤 정리"를 제품이 대신하며, 루프 위험이 0이다) | Y |
| S5 | session-render: 상태 블록과 R14 참조 줄 억제 | render가 아닌 상태에서도 owner 세션에 live state 블록만 냄. 참조 줄 억제는 Claude만, 같은 sha256 전문 제출이 확인될 때만 | 출력 0(§33.10 r0) / 억제하지 않음 | 유지한다 (S3 compact 세그먼트가 재는 대상이다. 바꾸면 treatment가 바뀐다) | Y |
| S6 | `prompt-context`(H2 미판정) | 채택하지 않음. 기본 등록 0, `af install --prompt-context`(Claude만)로만 등록하고 플래그 없는 재설치에서 사라짐. ≤ 1,024 B. `--registration shared`와 함께 쓸 수 없음 | 기본 등록 / `kit.json`에 남김 | Stage C에서는 미등록으로 둔다. C-mid H2(Stage A 약 $250)는 Stage C 뒤에 따로 승인한다 (측정 없이는 기본값이 아니다, 원칙 6) | Y |
| S7 | 실행 0과 결과 파일 없음의 판정 | 전부 skipped인 JUnit은 `fail(no_tests)`(route `fail`). Gradle test gate의 결과 파일이 없으면 `fail(no_tests)`. 하네스 `cskill_gate`는 실행 1건으로 셈 | 결과 파일 없음은 `error(no_receipt)` → `@blocked` | 유지한다 (테스트 없는 통과를 막는다. Stage C의 done 정의가 cskill_gate에 기대고 있다) | Y |
| S8 | abort 뒤 에이전트가 run을 다시 시작함(앞선 세션 관찰, 저장소에는 기록 없음) | entry 스킬에 금지 규칙 없음. "explicitly requested run"이라는 description과 C8 "`af abort` after the user confirms"만 있음 | 그대로(사용자 지시에 맡김) / 제품이 거부(abort 직후 `start`에 확인 요구) | SKILL.md C8에 "abort 뒤에는 사용자가 새 run을 명시하기 전까지 `af start`를 부르지 않는다" 한 줄을 넣고 동결한다 (제품 거부는 lifecycle 면제·INV를 건드리지만 스킬 문장은 그렇지 않다. 다만 treatment가 바뀌므로 지금 해야 한다) | Y |
| S9 | reviewer pool과 그 편향 | Claude와 구독 로그인 Codex, 두 독립 reviewer의 approve가 done 전제. 탐색 실행에서 request-changes는 Codex 13/41, Claude 4/41이었고 재검토는 미룸(§34 후속 (ii)) | 한 계열만 / pool 교체 | pool을 유지하고, 사전등록 보고에 reviewer별 verdict 분리를 넣는다 (지금 바꾸면 탐색 결과와 비교할 수 없다) | Y |
| S10 | 실행 수치 묶음 | `provider_retry{max 3, backoff [30,120,600]}`, `verify.rerun_on_fail: 1`, `attempt.max_turns: 60`, `model.fallback: forbid`, `subagents: read_only`(override 키 아님), `stale_lock_min_age_s: 30`, `stale_run_days: 7`(`af-decl/src/policy.rs` 일치) | 각 대안(§31) | 일괄 유지한다 (Stage C 환경을 고정하는 값이고, 탐색에서 문제가 된 값이 없다) | Y |
| S11 | §31의 2026-10-28 이전 잠정 행 일괄 처리(D15 무강제 + 배너, D-M1·D-M4·D-M11·D-M15·D-M16, R15 D-P1–D-P8, G-P5·G-P6·G-P12·G-P13, verify 읽기 집합, `secret_shaped()` 패턴) | 정본에 적용됨 | 행별로 다시 논의 | 일괄 승인한다 (Stage C 탐색과 1b 구현을 거치며 반박된 행이 없다. 바꾸고 싶은 행만 골라 따로 연다) | Y |

## V. verify·스택

| id | 질문 | 현재 보수 기본값 | 대안 | 권고 (이유) | Stage C |
|---|---|---|---|---|---|
| V1 | 다중 스택 충돌 | 스택마다 `branching`·`pr`·`execution`이 다르면 `start` rc 2 `stack_conflict`. 표지 2종 + JVM build tool gate면 rc 2(override가 `gates`를 선언하면 통과). 미리보기 tree는 leader `HEAD` | 첫 스택 우선 + 배너 / 경고만 / 작업 트리 | 유지한다 (pin은 `start` 1회이고 암묵적으로 고르지 않는다) | N |
| V2 | 다중 스택 provisioning·spec 판정 | 같은 `provision_root`는 한 verify 묶음 안에서만 공유(HOME·JUnit·Gradle 홈은 스택별). spec test는 영향 스택 전부가 green/fail이 된 뒤 testcase 합집합으로 1회 판정. host probe는 python·node | verify 사이 재사용 / 스택별 판정 / uv·git probe | 유지한다 (캐시가 Decision 입력이 되지 않는다) | N |
| V3 | Gradle 자격 증명 | `read_dirs`에 자격 증명 파일이 있으면 거부. 비밀이 든 init script는 `start` 거부. 자격 증명이 필요한 미러는 넘김 | 허용(사용자 책임) / 별도 전달 설계 | 유지하고, 앱 파일럿 재개 때 미러 자격 증명 설계를 따로 연다 (verify 읽기 집합에 자격 증명을 넣지 않는다) | N |
| V4 | 재사용 run의 SPEC baseline(`--reuse-existing-worktree`) | 지금대로: artifact가 있으면 `--spec`은 "never overwritten"으로 거부되고 baseline은 없음. `W-SPEC-DELTA` 배너만(거부 0) | 기존 artifact를 baseline으로 / 같은 바이트의 `--spec` 허용 | **같은 바이트의 `--spec` 허용**으로 바꾼다 (무승인 baseline 없이 재사용 경로를 열 수 있는 가장 작은 변경이다) | N |
| V5 | 네트워크 격리 | 미지원 host는 `inherit`로 degrade + `W-NET`. 모드는 `start` 1회 pin. 격리 netns에서 `lo`는 up. 비특권은 user namespace 항등 사상 fallback | `start` 거부 / verify마다 판정 / lo down / CAP_SYS_ADMIN만 | 유지한다 (§9 그대로이고 사실이 기록·배너에 남는다) | N |

## H. host·등록·다중 사용자

| id | 질문 | 현재 보수 기본값 | 대안 | 권고 (이유) | Stage C |
|---|---|---|---|---|---|
| H1 | host 등급 표시 | `full` = delta ∅ ∧ measured(L-H 전부 n ≥ 3) ∧ `complete`(deferred check 0). `run.created.host_compat.grade`는 가용 역할의 최솟값. `doctor` warning은 rc 1 | r1 식 그대로 / 역할별 맵 / rc 0 | 유지한다 (주장이 증거 단계를 넘지 않는다, §33.1) | N |
| H2 | 실 host 측정 범위·비용 | 지금까지 smoke만(n < 3은 `conformance.json`에 넣지 않음). 카탈로그 전수 L-H n ≥ 3(약 250 run `[추정]`)과 C-multi Stage A는 예산 확인 뒤 | 지금 전수 측정 / smoke 행 기록 | Stage C 뒤 별도 예산으로 한다 (Stage C 판정과 무관하고, 지금 등급은 보수 쪽 `degraded`다) | N |
| H3 | Codex·OMP·Pi adapter 동작 | untracked를 보장할 수 없는 host만 등록 0 + `degraded`(Claude는 rc 2 유지). `--hosts auto`는 `claude`. Codex post hook·comment-checker는 exit 0 + `additionalContext`. bind 증거는 stdout `continue_receipt:`. int ws hook carry 없음. OMP·Pi usage는 `unobserved`. int ws 사본 drift는 기록만 | 전부 rc 2 / PATH의 CLI 전부 등록 / exit 2 / `hook_integrity` 판정 | 유지한다 (실측 근거가 있는 값이고, 캡처 전에 모양을 추측하지 않는다) | N |
| H4 | 공유 등록(`--registration shared`) | 동료가 커밋한 공유 등록이 있을 때 무플래그 install은 rc 2 쓰기 0 + 두 선택지 안내. uninstall도 추적 파일이면 rc 2. apply 사본은 `cwd` scope host만 int ws로 carry | 무플래그가 채택 / uninstall이 편집 | 유지한다 (한 clone 한 파일 원칙을 지키며 조용한 중복 등록이 0이다) | N |
| H5 ⚠외부 | `leader_ff: on_done`(leader 브랜치를 앞으로 이동) | 1단계 로컬 opt-in, 기본 `never`. 전제는 `done`뿐이고 #225 PR·CI 증명 결속은 6단계에서 재판정 | 6단계까지 거부 | 기본 `never` + opt-in을 유지한다 (사용자가 켜는 로컬 ff이고 PR이 없는 1단계에서 유일한 편의 경로다) | N |

## K. 스킬·스택 적용과 팀 source

| id | 질문 | 현재 보수 기본값 | 대안 | 권고 (이유) | Stage C |
|---|---|---|---|---|---|
| K1 | `skill`/`stack apply` 의미 | `--drop`과 `skill add <name>@<source>`는 설치 등급(활성 run 0). 순서가 바뀌면 허용 + `W-SKILL-ORDER`/`W-STACK-ORDER`. 팀이 허용하지 않는 scope는 `apply_mismatch` 거부. `team.yaml`이 없으면 `schema: 1`로 만듦. sugar `profile:`은 `stacks:`로 바꿈. journal은 skill과 stack 분리 | staging 층 / 순서 변경 거부 / 사람이 먼저 만듦 / journal 공유 | 유지한다 (run 중 pin이 바뀌는 경로가 0이고, 공유는 사용자 commit으로만 일어난다) | N |
| K2 | host export 대상과 선택기 | 붙은 모든 스킬(kit 포함, entry 제외)을 SKILL.md 하나로 export. Pi는 `.agents/skills/`를 Codex와 공유. TTY 선택기는 다중 선택이고, TTY가 아니거나 CI면 rc 2 | kit 외 tier만 / Pi 전용 경로 / 단일 선택 | 유지한다 | N |
| K3 | 팀 source 신뢰 | 허용 트리 밖 파일이 있으면 스킬 전체 거부. 트리 digest에서 mode 제외. 평문 `http://`는 tarball loopback만. **tarball에 `--sha256`이 없으면 받은 digest를 pin하고 `first fetch`로 표시** | `--sha256` 필수 / 건너뛰고 경고 / mode 포함 / https만 | **원격 https tarball은 `--sha256`을 필수로** 하고 나머지는 유지한다 (첫 다운로드 바이트가 무검증으로 `team.yaml` pin이 되어 팀 전원에게 퍼진다) | N |
| K4 | 팀 source 네트워크 | 명시 pin한 curl(`--toolchain curl=<abs>`, PATH 탐색 없음, 바이너리에 TLS 없음). `sync`는 캐시에 없는 pin 객체만 선언 URL에서 받음. `doctor --refresh`는 opt-in이고 쓰기 0 | PATH curl / 내장 TLS / 오프라인 전용 / 캐시 저장 | 유지한다 (네트워크가 pin을 바꾸지 않는다) | N |

## O. 관측·doctor

| id | 질문 | 현재 보수 기본값 | 대안 | 권고 (이유) | Stage C |
|---|---|---|---|---|---|
| O1 | `status --watch`와 OTel | `--timeout 3600`·`--max-events 1000`(`watch.rs` 일치), 500 ms `fstatat` 감지, token 없음. OTel은 `af-events/1` stdout까지만, reviewer env 0 | 무제한 / inotify / reviewer `OTEL_RESOURCE_ATTRIBUTES` | 유지한다 (무제한이면 하네스 turn을 막는다) | N |
| O2 | `managed_hooks_present`의 값 | 로컬 managed 파일이 없으면 `false`(원격 관리 설정은 관측하지 않음). Codex는 `null` | 양성 관측만 bool, 그 밖은 `null` | **양성 관측만 bool**로 바꾼다 (원격 설정을 보지 못했는데 `false`라고 하는 것은 "미관측은 null" 측정 규칙과 어긋난다) | N |
| O3 | doctor severity | 팀 pin과 탐지가 불일치하는 W-P2만 warning이고 다른 스택 배너는 info. host toolchain digest 변화는 info, provider CLI digest 변화는 warning. 편집본은 info, stale origin은 warning. 네트워크 점검 없음 | 전부 warning / 전부 info | 유지한다 (새 저장소가 늘 rc 1이 되지 않는다) | N |
| O4 | 은퇴 모델 처리 | 창은 30일 이내·은퇴 뒤 warning. 내장 세 모델은 출처 있는 날짜가 없어 `null`. **run 중 모델을 바꾸는 override 키는 없음**(`OVERRIDE_KEYS` = provider_retry.max·max_schema_errors·render.max_tokens·decisions.max_total). doctor 안내는 활성 run worker는 `af abort` 뒤 `af start --model worker=<다른 모델>`, 리뷰어 후보는 profile `execution.reviewers` 교체 뒤 `af stack check` | `model.<role>` override 키 추가 / 추정 날짜 | 유지한다 (pin 레코드 불변. 은퇴는 드물고 abort·재시작으로 충분하다) | N |

## 동결 후 후보 — 외부 글 적대적 리뷰(2026-10-30, 사용자 지시 "추천대로 진행")

출처: Anthropic "Redesigning source control"(2026-10-13), Addy Osmani "Software Factories, Light and Dark". 두 글 모두 같은 잣대(주장 → 근거 종류 → 공격 → agentFlow 대조)로 리뷰했다. 생존한 공백은 두 개다. 하나는 리뷰어 과잉 방어로, Stage C v1에서 request-changes가 Codex 13/41, Claude 4/41이었고 S5 dev smoke는 `review_cap`에서 막혔다. 다른 하나는 사람 외곽 루프의 경계가 증거여야 한다는 점이다. **전부 Stage C v2 뒤**에 다루며, 동결 중에는 제품·treatment 바이트를 바꾸지 않는다.

| 순위 | 후보 | 권고 | 영향 범위 | 핵심 근거·위험 |
|---|---|---|---|---|
| 1 | **P1 reviewer 보정 벤치**: Stage C의 (sha, oracle, 규칙 판정, reviewer verdict)를 재사용해 reviewer만 재실행한다. reviewer별로 "oracle과 어긋난 request-changes" 상한, miss율, 일치율, 반박 뒤 전환율을 잰다. **개정(2026-11-02, `docs/reviews/code-review-gap-2026-11-02.md`)**: 데이터 원천은 Stage C v2 `--retain` 보존물(on run의 `af export` tar + leader git bundle, §17 v2 8)이다 — 수집은 Stage C v2 동안, 분석은 그 뒤. 지표 정의: (i) 반박 뒤 전환은 ledger 순서·대상 sha·handoff `rebuttals[]`로 `code-change → approve`·`rebuttal-only → approve`·`unattributed`를 나눈다(현 보고의 `approve_after_request_changes_runs`는 같은 run의 verdict 공존만 센다), (ii) 표본에 독립 판정 label(`valid-in-oracle`·`valid-outside-oracle`·`false-positive`·`unknown`)을 두고 작성자 반응을 진위 label로 쓰지 않는다, (iii) round ≥ 2 must-fix 인용 줄이 첫 리뷰 sha·`integration_base_oid`부터 있었는지(블로그 59%의 agentFlow판, diff-only·Pre-existing A/B 근거) | do | evals 하네스 모드와 §17 사전등록만 바뀐다. 제품 코드는 그대로다. 보존 코드는 Stage C v2 전에 들어가고 분석 digest를 재기록한다 | 거절률을 옳음과 대조하는 유일한 경로다. oracle 밖의 정당한 지적도 있으므로 지표는 상한으로만 읽고 보고 전용으로 둔다. 실행은 비공개 저장소 안에서만 한다 |
| 2 | **P4 사람용 done 증거 카드**(`status --summary`): ledger에서만 계산하고 포인터·digest 중심으로 보여준다. 내용은 sha, 경로, gate digest, reviewer verdict와 출력 사본, 열린 결정, 비용, round 수다. 자기 신고는 "claims"로 표기한다. **집행(2026-11-02)**: 정본 §6 `status --summary` 행 — 끝난 run만(진행 중 run은 rc 2, #232 경계), reviewer 출력은 digest·크기만 | do(소형) | af-cli 표시만 바뀐다. ledger와 Decision은 그대로다. status v1 키 집합도 그대로 두고 새 플래그를 쓴다. guard 2–3개 | 머지하는 사람이 검증 증거를 한 화면에서 본다. 요약을 읽고 다 봤다고 착각할 위험이 있어 서술은 넣지 않는다. #232 경계는 사람 principal과 run 종결 뒤로만 연다 |
| 3 | **P2 `review_cap` 사람 출구**: `review_rounds_max`를 `af policy override` 키로 만들어 human만 쓰게 한다. round만 늘리고 통과 조건은 그대로 둔다 | defer(P1 뒤) | af-decl policy, af-core next, §6 해소표, §31, guard | 감으로 연장하는 경로가 생기므로 P1 결과로 정당화한 뒤에 넣는다 |
| 4 | **P3 reviewer 템플릿 "가상적 우려 금지" 문구** | don't(P1 A/B 전) | treatment 바이트 | 측정 없는 프롬프트 튜닝이다 |

기각(한 줄씩):
- post-merge 테스트 전환: `done` 전 검증이라는 정의(§9)와 충돌한다.
- "의도만 리뷰": SPEC 대조를 약화시킨다.
- 사람 승인 필수 경로 gate·경로별 lit/dark 스위치: 이미 spec approve·open decision·write_scope·`composition_changed`가 있고, run 단위 스위치(`leader_ff`, principal ci)도 있다.
- plan 사람 승인 기본화: spec 승인이 이미 상류 지점이고, 측정 없는 기본값 변경은 원칙 6에 어긋난다.
- loop 길이 상한: S3·S5 측정과 어긋난다.
- 제어기의 아키텍처 강제: 팀 스킬과 stack gate의 몫이다.
- reviewer 축소: 완료 증거의 독립성을 잃는다.
- findings 파싱으로 강등: §35 12 위반이다.
- 이해 부채 지표: 측정할 수 없다.

### 동결 후 후보 추가 — v1 agent-flow #473(Gradle wrapper 증거)과 비교(2026-10-31, 사용자 지시 "추천대로")

v1 #473은 에이전트가 실행한 명령 기록에서 테스트 증거를 판정하다가 wrapper(`gradle_run.py … -- ./gradlew test`)와 모듈 task(`:module:test`)를 놓쳐 정상 실행을 막던 버그다. v2는 에이전트 명령을 관측하지 않는다. 하네스가 커밋 sha의 clean checkout에서 profile gate를 직접 실행하고 JUnit을 수집하므로(원칙 1·§9) 같은 버그는 없다. 모듈 task와 `testDebugUnitTest`는 `verify.rs::is_gradle_test_gate`가, 하위 모듈 `test-results/**/TEST-*.xml`은 Gradle 수집이 이미 다룬다. 성격이 비슷한 공백은 두 곳이며 둘 다 fail-closed다. 거짓 완료는 없고 완료가 막힌다.

| 순위 | 후보 | 권고 | 영향 범위 | 근거·위험 |
|---|---|---|---|---|
| G1-a | spec `verify: test <대상>`이 JUnit `classname`과 정확히 같으면 그 클래스 케이스가 1개 이상이고 전부 passed일 때 met으로 본다 | do | `af-evidence/src/spec.rs::test_met` 한 함수와 guard 2–3개. ledger·스키마는 그대로다 | 지금은 `name`, `classname.name`, `classname::name`만 인정한다. 그래서 JVM 관례인 클래스 FQCN(`--tests FQCN`과 같은 표기)을 쓰면 테스트가 통과해도 spec_check가 끝까지 미충족이다. 위험은 클래스 하나가 여러 요구를 덮어 판정이 느슨해지는 것이지만, 케이스 ≥1과 전부 pass 조건이 있어 거짓 통과는 아니다 |
| G1-b | entry skill에 대상 형식(case name / `classname.name` / G1-a 뒤 classname)을 명시한다 | G1-a와 함께 | skill 바이트(render token baseline 재측정) | 문서 보강만 한다 |
| G2 | wrapper gate는 인식하지 않는다. docs와 doctor에 "Gradle gate argv는 `gradlew`/`gradle`로 시작해야 JUnit 수집이 켜진다"를 명시하고, 감싼 gate는 doctor 경고로 알린다 | do(소형) | 문서와 doctor 경고 1개 | 감싼 gate는 Gradle 수집이 꺼져 no_tests(red)가 된다. #473처럼 wrapper마다 문법을 늘리지 않는다 |

**집행(2026-11-02)**: G1-a(`test_met`이 `classname` 단독을 받는다), G1-b(entry skill C0 문장), G2(doctor `gate.gradle_wrapped`)를 구현했다. 정본 §31 결정표 2026-11-02 행. Stage C v2는 등록 pin의 동결 바이너리(`4cb0eb9`)로 돌므로 이 변경은 treatment에 들어가지 않는다.
