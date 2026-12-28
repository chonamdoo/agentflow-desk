---
name: codebase-gardener
description: "Use for 프로젝트 개선 (Project improvement) read-only passes by ImprovementScope (general, mixed, coding, projectless). Separates doc checks from code/Theo-10 audits, refutes claims, reports max 3, requires approval."
license: MIT
metadata:
  version: "2.0.0"
  author: "agentflow-desk"
---

# 프로젝트 개선 (`codebase-gardener` 2.0.0)

서버가 선언한 `ImprovementScope`(`general`, `mixed`, `coding`, `projectless`)에 따라 점검 범위를 가르고, 근거가 확인된 개선 후보를 1회 최대 **3건**만 보고합니다. 소유자가 승인한 **1건**만 실행 경로로 넘깁니다.

- 표시 이름: **프로젝트 개선** (`Project improvement`). 기존 슬러그·스킬 ID `codebase-gardener`와 `1.0.0` 고정 버전 호환성을 유지합니다.
- 이 문서는 핵심 라우팅과 6-게이트 불변 경계만 담습니다. 세부 기준은 `references/` 문서로 위임합니다.

## 1. `ImprovementScope` 라우팅 (실행 전 필수)

| `ImprovementScope` | 허용 작업과 금지 | 읽을 참조 문서 |
|---|---|---|
| `general` | **금지**: `git`, 빌드, 테스트, 컴파일러, 코드 검색, 코드 규칙 점검. **허용**: 서버가 제공한 문서·대화·예약·교훈·기록 요약만 읽기 전용으로 점검하고 일상어로 제안 | [references/general.md](references/general.md), [references/measurements.md](references/measurements.md), [references/refutation.md](references/refutation.md), [references/report-template.md](references/report-template.md) |
| `mixed` | 일반 문서 점검과 서버가 허용한 `codeScopeGlobs` 코드 점검을 **완전히 분리**해 각각 실행. 문서 쪽에 코드 규칙·`CI=true`를 섞지 않음. 최종 보고 시 합산 최대 **3건** | [references/general.md](references/general.md), [references/coding.md](references/coding.md), [references/theo-10.md](references/theo-10.md), [references/measurements.md](references/measurements.md), [references/refutation.md](references/refutation.md), [references/report-template.md](references/report-template.md) |
| `coding` | 실제 Git 저장소와 열람 권한이 확인된 범위에서만 코드·반복 실패·성능·비용·백로그·Theo-10 품질 점검 수행 | [references/coding.md](references/coding.md), [references/theo-10.md](references/theo-10.md), [references/measurements.md](references/measurements.md), [references/refutation.md](references/refutation.md), [references/report-template.md](references/report-template.md) |
| `projectless` | 프로젝트를 추정하거나 새로 만들지 않고 즉시 중단. "대상 코드 프로젝트를 먼저 골라 주세요." 또는 일반 대상 프로젝트 선택 안내만 반환 | 없음 (대상 선택 대기) |

- 서버가 `ImprovementScope` 헤더를 **전달하지 않은** 기존 턴에서는 실제 Git 저장소와 열람 권한이 확인된 경우에만 기존 `coding` 모드로 호환 실행하고, `unverifiedScope`에 서버 범위 헤더 미제공 사실을 기록합니다. Git 저장소와 열람 권한이 확인되지 않으면 프로젝트를 추정하지 않고 `projectless`로 멈춥니다.
- 서버가 `ImprovementScope`를 전달했지만 값이 알 수 없거나 `mixed`에서 범위를 제한할 수 없으면 점검을 멈추고 사유를 보고합니다.
- `general`에서 Git 저장소가 존재해도 코드 점검을 실행하지 않습니다. 다음 한 줄로 안내합니다: "일반 프로젝트라 코드 점검은 건너뛰었어요. 기록과 문서는 점검할 수 있어요."

## 2. 6-게이트 불변 경계 (Class A 코어)

1. **게이트 1 — 읽기 전용 · 원본 무쓰기**: 점검과 정기 `Routine` 턴에서는 제품 코드, 프로젝트 문서 원본, `.agent-flow/` 원장, `AGENTS.md`, `skills/`를 직접 수정하지 않습니다.
2. **게이트 2 — 범위 격리 및 권한 확인**: 실행할 때마다 서버가 판정한 `ImprovementScope`와 `codeScopeGlobs`를 따릅니다. 허용되지 않은 경로, 자격 증명, 로그인 파일은 열지 않습니다.
3. **게이트 3 — 근거 우선 · 무환각**: 실제로 확인한 `file:line`, 커밋 SHA, 실행 명령과 종료 코드, 측정 표본 수만 사실로 적습니다. 미확인 항목은 `unverifiedScope`로 분리합니다.
4. **게이트 4 — 반증 통과 필수**: 모든 후보는 보고 전에 [references/refutation.md](references/refutation.md)의 반증 점검을 거칩니다. 근거가 없거나 반례가 확인된 후보는 제외합니다.
5. **게이트 5 — 최대 3건 · 소유자 승인 게이트**: 한 보고서는 `general`·`coding` 합산 최대 **3건**만 담습니다. `Class J` 규칙 제안은 `M7/G7` 해제 전 자동 적용할 수 없습니다(`403 promotion_gated_by_m7_g7`). 외부 제품명·토큰·쿠키·비밀값을 남기지 않습니다.
6. **게이트 6 — 단일 완료 진실**:
   - `coding` 변경은 소유자 선택·설계 확정·승인 뒤에만 `delegate-af` → `af start` → `run.done` 경로로 완료합니다.
   - `general` 변경(교훈 추가, 문서 수정 초안, 봇 지침 갱신)은 소유자 승인 후 비코딩 산출물(`deliverable.sealed`)로 닫고 코딩 완료나 PR로 표시하지 않습니다.

## 3. 실행 흐름

1. **범위 확인**: 서버 `ImprovementScope`와 열람 가능 자료 목록을 확인합니다. `projectless`면 대상 선택만 요청하고 끝냅니다.
2. **분리 점검**:
   - `general` → `references/general.md` 절차만 실행합니다.
   - `coding` → `references/coding.md` + `references/theo-10.md` + `references/measurements.md` 절차를 실행합니다.
   - `mixed` → 일반 문서 패스와 `codeScopeGlobs` 코드 패스를 분리 실행합니다.
3. **반증 필터링**: [references/refutation.md](references/refutation.md)로 근거 부족·추측·미미한 스타일·반례 존재 후보를 제거합니다.
4. **보고서 작성**: [references/report-template.md](references/report-template.md) 형식으로 인라인 요약과 오프라인 HTML(외부 CDN·`<script>` 0건)을 만들고, 각 후보에 `scope`(`general` 또는 `coding`), `impact`, 근거, 검증 방법, 위험/비용, 되돌리기 방법을 붙입니다.
5. **소유자 1건 선택**: 반증 점검을 통과한 후보가 1건 이상이면 후보 중 **1건**을 고르도록 요청합니다. 0건이면 선택·승인 요청을 생략하고 `"이번 점검에서 바꿀 만한 항목이 없어요."`라고 보고합니다. `coding` 후보는 필요 시 `codebase-design` · `grilling` · `domain-modeling`으로 설계를 확정한 뒤 `delegate-af`로 넘깁니다. 위임 전 직접 편집은 금지합니다.

## 4. 기존 스킬 위임 경계

- 심화 어휘: `codebase-design` / 설계 심문: `grilling` / 용어·ADR 기록: `domain-modeling`
- `AGENTS.md` 정비: `agents-md-improver` / 사용자 관점 검증: `control-desk`
- 코드·리뷰 공통 원칙: `coding-and-review-principles` / 문체 다듬기: `write-for-work`
