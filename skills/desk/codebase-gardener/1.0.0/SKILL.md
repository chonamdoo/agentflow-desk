---
name: codebase-gardener
description: "Use when running periodic repo gardening passes to mine recurring git revert and PR fix patterns, propose paired-fixture af-arch-lint rules, trim redundant prompt prose, and emit offline HTML deepening reports before delegating fixes to af."
license: MIT
metadata:
  version: "1.0.0"
  author: "agentflow-desk"
---

# 코드 정원사 (`codebase-gardener`)

저장소의 반복 실수와 얕은 모듈 결합을 정기 채굴해 4단계 승격 사다리로 규칙·심화·검증·산문 정리 후보(1회 최대 **3건**)를 보고하고, 소유자가 고른 **1건**만 설계 확정 후 `af` 코딩 코어(`delegate-af`)로 넘깁니다.

## 불변 경계 (Class A 코어)

1. **루틴 중 `ReadOnly` + 저장소 무쓰기**: 정기 `Routine` 턴(`ResolvedPermission::for_bot_turn`, `ADR-0024`)에서는 제품 코드, `.agent-flow/` 원장, `AGENTS.md`, `skills/`를 수정하지 않습니다.
2. **자동 규칙 승격 금지**: `Class J` 규칙 제안은 `M7/G7` 해제 전 자동 적용할 수 없습니다(`403 promotion_gated_by_m7_g7`, `ADR-0014`).
3. **기존 스킬 비복제 원칙**: 심화 어휘는 `codebase-design`, 설계 심문은 `grilling`, 용어/ADR 기록은 `domain-modeling`, `AGENTS.md` 정비는 `agents-md-improver`, 사용자 관점 검증은 `control-desk`에 위임합니다.
4. **외부 제품명 0건 & 시크릿 마스킹**: 보고서와 HTML에 외부 제품명·토큰·쿠키·자격 증명을 남기지 않습니다(`ADR-0008`).
5. **단일 완료 진실**: 실제 코드·규칙 변경은 소유자 선택과 설계 확정 뒤 `delegate-af` → `af start` → `run.done` 경로로만 완료합니다(`ADR-0025`).

## 4단계 정원 가꾸기 루프

### 1단계: 채굴 (Mine)

1. 최근 100개 커밋 이력을 읽기 전용으로 조회합니다:
   - `git log -n 100 --stat`로 변경 빈도가 높은 핫스팟 모듈과 동반 수정 쌍을 추출합니다.
   - 리버트(`revert`), 리뷰 후속 수정, 회귀 패치 등 **2회 이상 반복된 실수 패턴**을 묶습니다.
2. 반복 실수와 핫스팟을 `docs/adr/` 및 `.agent-flow/arch-rules.toml`과 대조해 경계 누락·문서 드리프트를 선별합니다.
3. 백테스트 기준을 맞출 때는 `af-arch-lint`의 0-LLM 결정론 예산(`N=100`, 총 diff `16 MiB` / 커밋당 `2 MiB`)을 참고합니다.

### 2단계: 4단계 승격 사다리 (Promotion Ladder)

발견한 문제는 아래 4단계 중 **가장 높은 강제 계층**(`ADR-0001`: `Codebase / Types > Static Analysis / Lint / CI > Rules > Skills`)으로 분류합니다.

| 단계 | 승격 대상 | 필수 근거 및 연계 자산 |
|---|---|---|
| **1. 아키텍처 심화** | 얕은 래퍼·파편화 모듈 통합 또는 경계(seam) 재배치 | `codebase-design`의 **삭제 시험**(deletion test)으로 제거/병합 시 복잡도 감소 확인 |
| **2. 타입 / `af-arch-lint` 어댑터** | 컴파일 타임 타입 가드 또는 `.agent-flow/arch-rules.toml` + `.agent-flow/checks/*` 규칙 | `af-arch-graph/1` 또는 `af-arch-check/1` 초안 + **쌍 픽스처 필수**(`positive` 위반 0건, `negative` 동일 `rule_id` 위반 1건 이상, 미충족 시 `exit 2`) |
| **3. 동작 · 형식 검증** | 회귀 테스트, `control-desk` User-POV 시나리오, 형식 상태 모델 검증 | `design/model/src/bin/abort_model.rs`, `check_model_drift --strict`, disable-to-fail 변이 검사(`exit 101`) |
| **4. 산문 정리** | 1~3단계 기계 강제로 대체된 `AGENTS.md` / 프롬프트 문장 삭제 | `agents-md-improver` · `coding-and-review-principles` · `comment-authoring-discipline` 기준, **바이트 절감량 표**(`beforeBytes`, `afterBytes`, `savedBytes`) 작성 |

### 3단계: 리포트 출력 (Report, 최대 3건)

1. 한 번의 점검에서는 우선순위가 높은 후보를 **최대 3건**만 고릅니다.
2. [references/report-template.md](references/report-template.md) 형식에 따라 아래 두 산출물을 함께 만듭니다:
   - **대화창 인라인 요약**: 간결한 Markdown 표 + Mermaid 그래프(`write-for-work` 평문 원칙).
   - **자체 완결 오프라인 HTML + 인라인 SVG 리포트**: 작업 폴더 또는 지정 아티팩트 경로에 저장합니다.
3. HTML 리포트 보안·품질 불변식:
   - **외부 CDN 0건, `<script>` 태그 0건, 외부 네트워크 요청 0건**(인라인 `<style>` + 인라인 `<svg>`만 사용, `default-src 'none'; sandbox` CSP 호환).
   - 각 후보에 근거 강도 배지(`Strong` / `Worth exploring` / `Speculative`)를 반드시 붙입니다.
   - `verifiedScope`(실제 실행한 명령·커밋 SHA·종료 코드)와 `unverifiedScope`(미실행·환경 제약 범위)를 분리합니다.
   - 4단계 산문 정리 후보가 있으면 `beforeBytes` / `afterBytes` / `savedBytes` 표를 포함합니다.

### 4단계: 소유자 선택 후 심화 · `af` 위임 (Pick 1 -> Design -> `delegate-af`)

1. 리포트를 제시하고 소유자가 이번 주기에 진행할 후보 **1건만** 고르도록 요청합니다.
2. 소유자가 고른 **1건**에 한해 다음 순서로 설계를 확정합니다:
   - 모듈 경계·인터페이스 재설계: `codebase-design`으로 Before/After 경계 비교.
   - 미결 설계 결정 해소: `grilling`으로 질문 프론티어가 빌 때까지 라운드 인터뷰.
   - 도메인 용어·불가역 결정 기록: 필요 시 `domain-modeling`으로 `GLOSSARY.md` · `docs/adr/` 초안 정리.
3. 설계에 대한 소유자 최종 승인 뒤에만 단일 `af` 코딩 위임 경로(`delegate-af` → `af start` → `run.done`, `ADR-0025`)로 구현을 넘깁니다.
4. `af` 위임 전까지는 코드·어댑터·락파일을 직접 편집하지 않습니다.
