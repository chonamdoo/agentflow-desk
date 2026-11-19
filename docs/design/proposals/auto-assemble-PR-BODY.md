# PR 본문 초안 — `/agent-flow` 자동 조립 (브랜치 `claude/agent-flow-auto-assemble`, head `96d4a794`)

> 이 파일은 PR 본문 초안이다. PR은 사용자 승인 뒤에만 연다. 설계 정본은 `docs/design/proposals/auto-assemble.md`(r2–r6, §3.6–§3.9가 앞 절을 대체).

## 요약

사용자는 `/agent-flow`를 부르고 하고 싶은 일을 말하기만 한다. 에이전트가 명세(C0)를 쓰고, 흐름을 하나 골라 이유 한 줄과 함께 명세 확인 메시지에 보여 주고, 확인 한 번 뒤 `af start` 하나를 부른다. 흐름 id·profile·route 파일 형식·명령을 사용자가 알 필요가 없다. 결정적인 단계(route 기록 생성·검사, 스택 탐지, 거부 뒤 다음 명령 조립)는 제어기가 하고, 에이전트의 판단은 "흐름 하나 + 이유 한 줄"과 제어기가 건넨 질문을 사용자에게 옮기는 일뿐이다.

## 바뀌는 것

**제어기**
- `af start --flow <id>@<v> --reason "<why>"`: 제어기가 route 기록 `{schema 1, choice, considered: [], reason, supersedes: null}`을 메모리에서 만들어 기존 `--composition … --route` 경로와 같은 검사·거부 코드로 처리한다(`selected_by: agent`, `route.recorded`). `--composition`·`--route`와 배타. 기존 `--composition`·`--route` 동작은 불변.
- `af composition list --routing --brief`: 표 항목마다 `<id>\t<ends_in>\t<use_when>` 한 줄(348 B). `--routing` 출력은 바이트 불변.
- start 거부 안내 필드(제안일 뿐, 실행된 명령은 다시 제어기 검사를 거친다):
  - `team_pin {label, routable}`(팀 pin 충돌 두 코드), `select_options`(모호 스택).
  - `retry: [argv]`: 코드↔코드 팀 pin 충돌을 `--flow`로 시작했을 때, 파싱된 Options에서 재구성.
  - `ask {question, choices[{key,label,options,recommended}], then: [[argv…]…]}`: 모호 스택(루트마다 choice, 추천은 루트 안 신호 최다, `then` = `stack confirm --from-detect --each-root …` + 원래 start), 팀 pin report↔code 전환(선택지 `[pin, "stop"]`, 추천 `stop`). 치환 표지는 객체 원소 `{"answer_of": key}`.
  - 안내가 붙는 거부 3종은 보고의 모든 문자열을 재귀 비밀 검사하고, 걸리면 안내·후보를 빼고 값 없는 생략문을 낸다.
- **D8 근본 수정**: 더러운 경로가 원시 `git status` 항목 정확히 하나(비UTF-8 없음)이고 그것이 고정 경로 `.agent-flow/spec.md`이며 `--spec`이 어휘상 그 경로일 때만 같은 snapshot 안에서 더러움 검사를 면제한다. 명세는 leader fd에서 구성요소마다 `openat(O_NOFOLLOW)`로 한 번(1 MiB 상한) 읽고, 그 sha256이 같은 snapshot의 status 값과 다르면 거부한다. 원장 스키마는 바뀌지 않는다(면제 사실은 genesis `leader.observed.status_paths`와 `report_digest`·`spec.baselined.artifact_digest`에서 도출).
- `af stack confirm --from-detect --each-root`: 감지된 모든 루트가 정확히 한 번씩 선택되어야 한다(플래그 없으면 기존 동작). `stack confirm`의 모든 출력은 한 경계에서 비밀 검사를 거치고, 성공(rc 0)은 성공으로 보고한다.
- af-boundary snapshot: 원시 status 항목 수·비UTF-8 여부(메모리 필드, 직렬화·비교 불변), 파일 digest를 스트리밍 sha256으로(출력 hex 동일).

**진입 스킬 `SKILL.md`**
- C0: 흐름은 `--routing --brief`에서 에이전트가 고르고 사용자에게 흐름 id·profile을 묻지 않는다. 명세와 흐름·이유를 한 번에 확인받은 뒤 start 하나(opt-in 승인 시 `--composition <id>@1 --managed`, 아니면 `--flow`). 거부는 `ask`(질문 한 번 → `then` 차례로, 첫 실패에서 멈춤) / `retry` / 메시지 순. 시작 뒤 처음 요청이 계속 진행 요청이다.
- opt-in 흐름(`parallel@1`·`orchestrate@1`)은 자동 선택하지 않는다. managed·모델은 묻지 않는다.
- 규칙 4 의미 보존(설치는 제안만).

## 바이트 (매 run 주입 텍스트)

| | main | 이 PR |
|---|---|---|
| `SKILL.md` 전체 | 8,239 B | 8,209 B(≤ 8,239 시험 고정) |
| 규칙 부분(압축 뒤 재부착) | 7,297 B | **8,012 B(+715 B)** |
| C0 | 1,313 B | 2,485 B |
| 흐름 선택 표 | (스킬이 읽지 않음; 전체 표 3,158 B) | `--brief` 348 B |
| 매 run 합 | 8,239 B | 8,557 B(+318 B) |

규칙 부분이 늘어난 만큼 C2·C4·C6·C7·C9–C11·규칙 1–4·9 문장을 압축하고 frontmatter·Reference 일부를 줄였다(시험이 요구하는 문장과 규칙 의미는 보존 — Codex cx-auto3·4 확인). 거부 시에만 보고 JSON에 안내 필드(수백 B)가 더해진다.

## 결정 (설계 §5)

| # | 결정 | 상태 |
|---|---|---|
| D1 | 설계안 (d) 제어기 플래그·안내 필드 | 조정 세션 결정(위임) |
| D2 | 흐름은 명세 확인 메시지에 같이, 확인 1회 | 사용자 결정(2026-11-18, 추천안 수용) |
| D3 | opt-in 흐름 자동 제외, 명시 요청 시 managed(유료) 질문 1회 | 사용자 결정(2026-11-18, 추천안 수용) |
| D4 | managed·모델 묻지 않음(host 세션 기본) | 사용자 결정(2026-11-18, 추천안 수용) |
| D5 | #149 `judge_inputs` 선언은 C11 모양 선언 동사로, 에이전트 직접 작성 금지 | 추천 — #149에서 확정 |
| D6 | 팀 pin: 코드↔코드는 `retry`, report↔code는 `ask`(추천 stop) | 조정 세션 결정(r3) |
| D7 | 라우터 사용 빈도 증가 위험 수용(성질 P로 최악 = 현행 `core-stage1@1`) | 사용자 결정(2026-11-18, 추천안 수용). need-analysis는 "현재 데이터로는 만들지 않는다"였다 |
| D8 | 명세 파일만 더러운 leader: 근본 수정(고정 경로·같은 snapshot·원장 불변) | 조정 세션 결정(r4) |
| D9 | 추적된 `.agent-flow/spec.md`를 고쳐 시작하는 경로 | 이번 범위 밖(아래 이슈 후보 1) |

## 검토 이력

설계·리뷰 Opus, 코드·시험 Sonnet(high), 독립 리뷰 Codex 4회.
- cx-auto1(`0de16b77`) blocking 3 → r3: canonicalize symlink 오판, `--allow-dirty` 재시도 범위, 모호 스택 확정 후보 누락.
- cx-auto2(`4810210a`) blocking 3 → r4: 손실 UTF-8 경로 병합, 판정과 읽기 사이 교체, `then` 뒤 start 재실행. 원장 필드 제거.
- cx-auto3(`2a3c189b`) blocking 0, should-fix 4 → r5.
- cx-auto4(`ef47866b`) blocking 0, should-fix 2 → r6(+ Opus 리뷰에서 confirm 성공 rc 오보고 수정).

## 검증 (로컬, GitHub CI 미사용)

head `96d4a794`, 재빌드한 기본·`test-seams` release musl 바이너리:
- `cargo fmt --check` OK, `cargo clippy --workspace --all-targets -D warnings` clean, `cargo clippy -p af-cli --features test-seams -D warnings` clean.
- `cargo test --workspace` 604 passed / 0 failed, `cargo test -p af-cli --features test-seams` 105 passed / 0 failed.
- 전체 pytest(`AF_BIN`+`AF_SEAM_BIN`) 2,668 passed / 5 skipped / 0 failed. skip은 환경 사유(root라 mode 000 거부 안 됨 4건, `/opt/android-sdk` 없음 1건).
- 매 라운드 RED를 먼저 직전 바이너리에서 확인했다.
- 모델 호출 0회(가짜 에이전트 = 시험 코드).

**미실행**: macOS(Seatbelt·darwin 빌드), cargo-deny, linux-arm64 빌드, GitHub CI(2026-12-02 전 금지).

## 남은 위험

- 라우터는 candidate이고 선택 정확도는 측정 전이다. 자동 조립은 모든 `/agent-flow` 시작을 라우터 경유로 만든다(D7, 사용자가 이 위험을 수용함). 코드 그래프 사이 오선택은 성질 P로 조건을 더할 뿐이지만, 잘못된 `bugfix@1`·`refactor@1`은 `rework_cap`까지 비용을 쓴다.
- 스킬 절차는 문장 존재 검사와 가짜 에이전트 시나리오로만 시험했다. 실제 에이전트가 따르는지는 측정 대상이다.
- 규칙 부분(재부착 텍스트)이 715 B 늘었다.
- `ask.recommended`(신호 최다)는 결정적 휴리스틱이다(사용자 답 없이 적용되지 않음).
- 면제 판정 중 "읽기 사이 symlink 교체"와 "경로 중간 디렉터리 symlink"는 CLI로 재현할 수 없어 Rust 단위 시험으로만 덮는다.
- `--spec`이 leader 밖으로 풀리거나 cwd 철자가 다르면 면제 없이 기존 거부다(fail-closed).
- 사용자가 직접 `--allow-dirty`를 준 run과 면제 run은 원장에서 구별되지 않는다(효과는 같다).
- #149 `judge_inputs` 거부와의 연결(K3)은 예약만 했고 #149 구현 때 붙는다.

## 이슈 후보 (이번 PR 범위 밖)

1. **D9**: 커밋된 `.agent-flow/spec.md`를 고쳐 새 작업을 시작하는 반복 경로가 integration workspace 예외("spec.md already exists and is never overwritten", 내용이 같을 때만 통과)에서 rc 1로 멈춘다. main에서도 막혀 있던 경로다(회귀 아님).
2. **fanout flake**: `tests/test_fanout_revision.py::test_r1_a_plan_revision_during_fan_out_waits_for_the_running_generation_before_a_new_attempt`가 간헐 실패(blocked 대신 verify 결정). main 바이너리 + main 시험 파일에서도 6회 중 2회 재현했다. 이 PR이 공용 snapshot digest를 스트리밍으로 바꿨으므로 영향을 배제하지는 못한다.
3. **drift lossy 비교**: 기존 drift 관측 경로(`af-boundary/src/snapshot.rs`)가 비UTF-8 경로를 손실 변환 뒤 map 키로 합친다. 두 경로가 한 키가 되면 한 파일의 변화를 놓칠 수 있다(이 PR은 면제 판정에서만 원시 항목 수로 막았다).
4. `stack confirm` 외 `af stack` 동사(list·check·apply·set·remove)의 출력 비밀 경계 확장.

🤖 Generated with [Claude Code](https://claude.com/claude-code)

https://claude.ai/code/session_017LU5EfHZaPnBRB4gjc5vwD
