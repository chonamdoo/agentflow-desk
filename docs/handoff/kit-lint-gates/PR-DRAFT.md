# PR 초안 — kit 제공 lint gate: diff-check·size-limits·secret-scan (설계 v2.10.32, §32.x feat/kit-lint-gates)

이 파일은 초안이다. PR은 열지 않았다(푸시도 없음). 열기 전 `AGENTS.md` 절대 규칙: `gh api repos/chonamdoo/agentflow-core/actions/workflows --jq '.workflows[].state'`의 결과가 전부 `disabled_manually`인지 확인하고, 아니면 PR을 열지 않고 사람에게 묻는다(2026-12-02 전).

## 제목

`feat(verify): kit 제공 lint gate — profile lint: 선언이 있을 때만 af가 직접 판정 (v2.10.32, §32.x feat/kit-lint-gates)`

## 변경한 설계 §번호

`docs/design/agent-flow-v2-design.md`(한 파일, 다른 줄 reflow 없음).

| § | 위치 | 변경 |
|---|---|---|
| 헤더(상태) | 4행 | v2.10.32 항목 추가(직전 v2.10.31 이하 이력 보존) |
| §9 `evidence.verify` | 관찰 게이트(K30) 바로 아래 | kit 제공 lint gate 한 항목 — 같은 verify 패스·receipt·`mode: observe`, 선언 없으면 바이트 동일 |
| §13 공급망 | v2.9 보강 바로 아래 | `lint.*`는 등급 (i)의 한 용례(새 등급·새 실행 파일 없음), 사전 차단 규칙이 아님 |
| §31 | `178-managed-user-skills` 행 뒤 5행 | 활성화(opt-in)·`diff-check` 구현·"필수 gate 0" 불산입·입력 불가 = error·findings 상한 |
| §32.x `feat/kit-lint-gates`(신규) | `feat/178-managed-user-skills` 뒤 | 8항: 선언, 등급·입력, 규칙, 결과·완료 의미, 비밀·출력, pin·결정성, 한계, 코드·guard·원장 |

## 요약

moru-core 비교(§22, `agentflow-desk#174` 코멘트 7303974912)에서 코어에 없던 스타일·구조·비밀 lint를, §22가 "불채택"한 이유(`npx @latest`·텍스트 파싱·에이전트 우회 플래그) 없이 더한다.

- 선언: profile 최상위 `lint:`(닫힌 스키마) — `diff-check`·`size-limits`·`secret-scan`. 배포 profile 11개는 선언하지 않는다(원칙 6: 측정 없이는 기본값이 아니다). `.local.yaml` 병합은 종류별이라 `gates` 목록을 다시 쓰지 않고 lint만 켠다. 정규형은 기본값을 풀어 쓰고, `lint:`가 없는 profile의 정규형·digest는 불변이다.
- 실행: `af` 안의 순수 Rust(§13 (i)) — gate 프로세스·PATH·네트워크 없음. 입력은 pin된 git이 이미 §9 integrity에 내는 고정 옵션 `diff -U0 … <base> <sha>` 한 번이고 `git diff --check`는 부르지 않는다.
- 판정: run diff의 추가 줄만 — 후행 공백·space-before-tab·충돌 표지·끝 개행 없음·CRLF / 파일당·총 추가 줄·파일 줄 수·줄 길이 / `secret_shaped()`(같은 함수, 규칙 복제 없음). receipt에는 `path`·`line`·규칙 id뿐이고 걸린 원문은 어디에도 없다(경로가 비밀 모양이면 `<redacted:secret_shaped>`).
- 완료 의미: 필수 lint `fail` = 필수 command gate `fail`(스택 `fail`, `done` 불가); 입력을 못 읽으면 `error`(→ `@blocked`, 통과 아님); `required: false`는 기록만; `mode: observe`는 K30 그대로(측정 후 `enforce`로). 우회 플래그·env·새 비활성화 스위치 없음.
- pin: `start`가 profile 원문을 bundle로 복사해 pin(§32.7) — run 중 leader·worker가 profile을 고쳐도 이 run의 gate는 그대로(INV-2·INV-8).
- 코드 지도: `af-core::lint`(이름 상수) · `af-decl::profile`(`lint:` 스키마) · `af-evidence::lint`(파서·규칙·보고서) · `af-cli::lint_gate`(diff 읽기·파일 줄 수·판정) · `af-cli::verify`(`Gate.builtin`·`run_builtin`).
- 한계: 줄 단위 규칙, `secret_shaped()` 휴리스틱의 거짓 양성(→ `exclude`·`observe`), `.agent-flow/spec.md`도 diff에 든다(필요하면 `exclude`), findings 본문의 worker 전달은 후속(§34 (iii)).

## 회귀 원장 (`LEDGER.md` 참조)

원장 #96 — 유지
원장 #102 — 유지
원장 #193 — 유지
원장 #378 — 유지
원장 #119 — 유지
원장 #127 — 유지
원장 #130 — 유지
원장 #14 — 유지
원장 #131 — 유지
원장 #133 — 유지
원장 #300 — 유지
원장 #325 — 유지
원장 #57 — 유지(의미 이관: 실행 파일 해석 자체가 없음)
원장 #320 — 유지(의미 이관)
원장 #222 — 유지(사전 차단 2규칙·lifecycle 면제 불변; verify 시점 증거 gate)
원장 #236 — 변경 없음(기존 처분 그대로 — pin만)

## 수락 명령과 출력

(아래 "검증" 절을 구현 후 채웠다.)
