# 스킬 판정표

기준은 `CRITERIA.md`, 근거의 원문 인용과 참조는 `verdicts.json`, 평가 결과는 `RESULTS.md`에 있다. "일반 지식"은 검토자의 판단이며 실측이 아니다. 제거는 제안이며 소유자 승인 뒤에 한다. 이 판정에 따라 지금까지 삭제한 것은 코어 `grilling`과 `solid-architecture-review`뿐이다. Desk `grilling`과 `plan-reviewer`의 철회는 다음 PR에서 한다.

## 유지 (15)

| 저장소 | 스킬 | 옮길 곳 | 근거 | 이유 |
| --- | --- | --- | --- | --- |
| core | `agent-flow` | 코어 | E1, E3 | 거의 모든 줄이 `af` 계약이다. 28-29행만 고치고 둔다. |
| core | `app-shell-error-contract` | 코어 | E1 | 오류 소유권과 큐 상태 계약이 본문 중심이다. 참고 파일의 죽은 링크만 고친다. 실사용 기록은 없다. |
| core | `qa` | 코어 | E1 | 통과로 치지 않는 조건과 판정값 규칙이 본문 중심이다. Desk 1.1.0의 추가분과 합쳐 코어 원본으로 둔다. |
| core | `security-audit` | 코어 | E1 | 감사 절차의 파일 형식과 종료 조건이 본문 중심이다. 검사기 경로와 링크를 먼저 고친다. 공격 분류 참고 파일은 일반 보안 지식일 가능성이 있어 따로 읽고 줄여야 한다. |
| desk | `a2ui-express` | Desk | E1 | Desk 컴파일러의 닫힌 계약이 본문의 중심이다. 부품 서명, 허용 동작, 거부 목록을 a2ui_express.rs와 대조했고 일치했다. |
| desk | `app-qa` | Desk | E1 | 본문 중심이 Desk에만 있는 API와 한계다. 경로, 오류 코드, MCP 도구 세 개(qa_mobile_devices, qa_mobile_screenshot, qa_mobile_boot)가 현재 코드와 맞는 것을 확인했다. |
| desk | `app-shell-error-contract` | 코어 | E1 | 코어와 같은 계약이다. 코어 원본 하나로 옮기고 Desk 사본은 없앤다. |
| desk | `codebase-gardener` | Desk | E1, E4 | 중심이 서버의 범위 계약과 승인 계약이다. 서버 코드가 참고 파일을 이름으로 읽는다. |
| desk | `coding-and-review-principles` | 코어 | E1, E3 | 소유자가 고른 규칙이 본문의 절반을 넘는다. 20-42행의 일반 원칙은 짧게 둘 수 있다. 버그 재현 규칙 한 줄을 더하고 코어로 옮긴다. |
| desk | `control-desk` | Desk | E1, E3, E4 | 본문이 Desk의 진단 명령, 선택자, 경로로 이루어져 있고 CI가 참고 파일을 검사한다. 단축키 표는 새 버전에서 고쳐야 한다. |
| desk | `oncall-repro` | Desk | E1 | 본문이 Desk API 계약이다. 다만 #851의 실행 경로를 반영한 새 버전이 필요하다. |
| desk | `project-review` | Desk | E1 | 본문 전체가 Desk 평가 도구의 계약이다. |
| desk | `qa` | 코어 | E1, E3 | 코어와 같은 규칙에 실제 결함을 겨냥한 반례 절차가 더 있다. 코어로 옮길 때 이 버전을 기준으로 삼는다. |
| desk | `qa-summary` | Desk | E1 | 본문 전체가 Desk 전용 도구와 판정 규칙이다. |
| desk | `security-audit` | 코어 | E1, E4 | 스키마 파일을 실제 검사 명령이 읽으므로 E4가 있다. 형식과 종료 조건이 본문 중심이다. |

## 줄임 (10)

| 저장소 | 스킬 | 옮길 곳 | 근거 | 이유 |
| --- | --- | --- | --- | --- |
| core | `clean-architecture-core` | 코어 | E1 | 계층과 의존 방향 설명은 모델이 아는 내용이다. 이 저장소가 고른 예외와 역할 이름만 남긴다. |
| core | `diagnosing-bugs` | 코어 | E1 | 114-128행은 반드시 남긴다. 재현 방법 10가지, 가설 세우기, 계측 도구 설명은 일반 디버깅 절차라 줄인다. |
| core | `domain-modeling` | 코어 | E1 | 파일 형식 약속만 남긴다. 용어를 따지는 대화 방법과 ADR 조건 설명은 대부분 일반 지식이다. |
| desk | `android-clean-architecture` | 코어 | E1 | 대부분 Hilt 기본 사용법과 코어 안내문이다. 소유자 선택 몇 줄만 남기고 android-clean-presentation-architecture의 고유 줄을 받는 자리로 쓴다. |
| desk | `clean-architecture-core` | 코어 | E1 | 근거는 코어와 같고 확인 표식 35줄은 쓰이지 않는다. 고른 규칙과 플랫폼 스킬 이름표만 남긴다. |
| desk | `diagnosing-bugs` | 코어 | E1 | 코어와 같은 판정이다. 코어 원본 하나로 옮긴다. |
| desk | `domain-modeling` | 코어 | E1 | 코어와 같은 판정이다. |
| desk | `multi-platform-ui-design` | Desk | E1 | 대응표와 산출물 계약은 고유하지만 HIG, Material 3, WCAG 설명과 낡은 색 값이 절반을 넘는다. bots_platform.rs:66-67이 1.0.1을 디자인 봇 기본 스킬로 고정하므로 새 버전과 함께 바꿔야 한다. |
| desk | `react-tanstack-query` | Desk | E3 | 실제 실패 3건을 막는 줄이 있으나 나머지는 공개 사용법과 일반 원칙이다. 이 실패들은 스킬이 등록된 뒤(2026-12-02)에 고쳐졌으므로 스킬이 실제로 막아 주었다는 증거는 아니다. (일반 지식 판단은 실측이 아니라 검토자의 판단) |
| desk | `write-for-work` | 코어 | E1, E3 | 한국어 표와 소유자가 정한 경계는 근거가 있지만 영어 지침의 절반 이상이 일반 글쓰기 원칙이다. 옮길 때 최신 설치본을 원본으로 써야 한다. |

## 합침 (19)

| 저장소 | 스킬 | 옮길 곳 | 근거 | 이유 |
| --- | --- | --- | --- | --- |
| core | `code-generation-discipline` | coding-and-review-principles | E1 | 소유자가 정한 10항목과 8원칙이지만 대체본이 같은 내용을 더 구체적으로 가진다. 버그 재현 규칙과 작업 전후 절차만 옮긴다. |
| core | `comment-authoring-discipline` | coding-and-review-principles | E1 | 주석 금지 기본값은 대체본에 있다. 한국어 문장 규칙만 write-for-work 쪽으로 옮기고 허용 목록은 버린다. |
| core | `tdd` | coding-and-review-principles | E1 | 시험 먼저 쓰기는 일반 지식이지만 대체본에 빠졌다. 버그 재현 순서는 diagnosing-bugs에 남아 있으므로 기대값 출처와 시험 위치 합의만 옮긴다. |
| desk | `agent-flow-concise-output` | write-for-work | E1 | 고유한 내용이 세 줄이고 write-for-work의 기계 판독 표시 보존 규칙과 같은 상황에서 쓰인다. |
| desk | `android-appshell-error-handling` | app-shell-error-contract | E1 | 고유 규칙이 있지만 코어 계약과 늘 함께 쓰이고, 같은 문장이 코어 참고 파일에 이미 있다. |
| desk | `android-clean-presentation-architecture` | android-clean-architecture | E1 | 소유자 선택이 분명히 있지만 본문의 3분의 2는 공식 문서 지식이다. 고유 줄은 android-clean-architecture의 references/presentation.md로 옮긴다(코어 clean-architecture-core 20-21줄이 이미 그 자리를 가리킨다). |
| desk | `code-generation-discipline` | coding-and-review-principles | E1 | 핵심 규칙은 대체본에 있다. 빠진 내용 대부분은 지금 없는 예전 워크플로의 절차다. 19행과 92-139행(문서 작성, writing-for-agents 영역)만 옮길지 확인한다. |
| desk | `comment-authoring-discipline` | coding-and-review-principles | E1 | 코어와 같다. 79-87행 훅 계약은 코드에 있으므로 옮기지 않는다. |
| desk | `flutter-clean-presentation-architecture` | clean-architecture-core | E1 | 플랫폼 고유 부분은 Riverpod 일반 지식이다. 공통 용어만 코어의 Shared Presentation Invariants에 한 번 적으면 된다. |
| desk | `ios-app-shell-error-handling` | app-shell-error-contract | E1 | Android판·RN판과 구조와 규칙이 같고 코어 참고 파일에 이미 들어 있다. |
| desk | `ios-clean-presentation-architecture` | clean-architecture-core | E1 | SwiftUI 상태 소유와 DI 라이브러리 비교는 공개 지식이다. 남는 것은 네 플랫폼 공통 용어뿐이다. |
| desk | `python-development-guide` | coding-and-review-principles | E1 | 고유한 줄이 다른 스킬과 겹치고 나머지는 PEP 8 수준의 일반 지식이다. |
| desk | `react-app-shell-error-handling` | app-shell-error-contract (코어) | E1 | 고유 계약은 있으나 같은 상황에서 항상 app-shell-error-contract와 함께 읽고, 코어에 글자까지 거의 같은 참고 문서가 있다. |
| desk | `react-clean-architecture` | clean-architecture-core (React 참고 문서) | E1 | 코어가 항상 함께 읽으라고 정한 어댑터이고 고유한 줄은 약 15줄이다. 이 기본값이 소유자의 명시적 선택이라는 ADR은 찾지 못했다(미확인). |
| desk | `react-clean-presentation-architecture` | clean-architecture-core (React 참고 문서, react-clean-architecture와 함께) | E1 | 고유한 이름 규칙이 몇 줄 있으나 clean-architecture-core·react-clean-architecture와 항상 함께 쓰이고 본문 대부분은 일반 React 지식이다. |
| desk | `react-native-app-shell-error-handling` | app-shell-error-contract | E1 | Android판·iOS판과 규칙이 같고 코어 참고 파일에 이미 들어 있다. |
| desk | `react-native-clean-presentation-architecture` | clean-architecture-core | E1 | React와 RN 공개 지식이 대부분이다. 공통 용어와 `단순 화면 예외`만 코어로 옮긴다. |
| desk | `tdd` | coding-and-review-principles | E1 | 이미 폐기됐다. 대체본에 빠진 줄은 코어와 같다. |
| desk | `typescript-development-guide` | coding-and-review-principles | E1 | 고유한 것은 시험 정책 몇 줄뿐이고 코딩 작업마다 함께 적용되는 스킬에 이미 있다. 없애려면 verify.rs:1286의 `any` 검사 연결을 먼저 옮겨야 한다. |

## 보류 (7)

| 저장소 | 스킬 | 옮길 곳 | 근거 | 이유 |
| --- | --- | --- | --- | --- |
| core | `code-review` | 코어 | E1 | 합친 판이 새 버그 8건에서 스킬 없음보다 낫다는 근거가 없다(RESULTS.md 추가 확인). 지금 판을 쓴다. |
| core | `codebase-design` | 코어 | E1 | 일반 지식인지 팀이 고른 용어인지 본문만으로 확정할 수 없다. 확인법: 같은 모듈 설계 과제를 스킬 없이와 있이 각각 실행해 용어와 설계안이 달라지는지 비교한다. 이 작업에서는 모델 호출이 금지라 하지 않았다. |
| desk | `android-sdui-architecture` | 코어 | E1 | 고유 계약은 분명하지만 이 계약을 쓰는 제품이 지금 있는지 확인할 수 없다. 확인 방법: 소유자에게 이 계약(PART 1~11)을 쓰는 앱 저장소가 있는지 묻고, 있으면 그 저장소에서 `REFRESH_SECTIONS`를 검색한다. 있으면 적은 줄만 남겨 줄이고, 없으면 제거한다. |
| desk | `code-review` | 코어 | E1, E3 | 합친 판이 새 버그 8건에서 스킬 없음보다 낫다는 근거가 없다(RESULTS.md 추가 확인). 지금 판을 쓴다. |
| desk | `codebase-design` | 코어 | E1 | 코어와 같은 이유로 보류한다. 확인법도 같다. |
| desk | `edit-manuscript` | 코어 | E1 | 인용한 두 줄이 소유자의 선택인지 일반적인 편집 원칙인지 확신하지 못한다. 확인 방법: 글쓰기 봇에서 이 스킬을 켠 경우와 끈 경우로 네 과제(메모 정리, 첫 독자 검토, 맞춤법만, 전해 들은 말이 있는 회고)를 비교한다. 차이가 없으면 제거한다. |
| desk | `push-watch` | 코어 | E1 | 고유 규칙은 있지만 실행할 도구가 없다. 확인 방법: 소유자에게 v2 PR run을 만들지 묻는다. 만들면 새 명령에 맞춰 다시 쓰고, 만들지 않으면 68~70행의 순서 규칙만 REVIEW.md나 코어 진입 스킬로 옮기고 제거한다. |

## 제거 (50)

| 저장소 | 스킬 | 옮길 곳 | 근거 | 이유 |
| --- | --- | --- | --- | --- |
| core | `ddd-architecture` | - | 없음 | E1~E4에 해당하는 줄이 없다. |
| core | `grilling` | - | E1 | 처음 판정은 보류였다. 평가에서 스킬 없음보다 나은 점을 찾지 못해(RESULTS.md) 제거로 바꿨다. 소유자가 2027-01-01에 제거를 승인했다. 코어 프리셋 3개와 `ideation-partner`, `to-prd`의 참조는 삭제할 때 함께 정리했다. |
| core | `ideation-partner` | - | 없음 | E1~E4에 해당하는 줄이 없다. 일반 대화 모드용으로 소유자가 고른 말투라면 말투 규칙 12-15행만 프리셋에 옮길 수 있다. |
| core | `resolving-merge-conflicts` | - | 없음 | E1~E4에 해당하는 줄이 없다. |
| core | `solid-architecture-review` | - | 없음 | E1~E4에 해당하는 줄이 없다. |
| core | `to-prd` | - | 없음 | PRD 양식은 일반 지식이다. 스펙 작성은 agent-flow의 C0이 맞는 형식으로 맡는다. |
| desk | `agents-md-improver` | - | 없음 | E1~E4를 찾지 못했다. 일반 지식이라는 판단은 실측이 아니라 검토자의 판단이다. |
| desk | `android-code-review` | - | 없음 | 검토 순서와 관점은 일반 안드로이드 검토 지식이고, 남는 고유 줄은 쓰이지 않는 규약이다. 공통 code-review로 충분하다. |
| desk | `android-debugging` | - | 없음 | E1~E4가 없다. 일반 디버깅 절차와 안드로이드 증거 종류의 나열이다. |
| desk | `android-guides` | - | 없음 | 키, 수명 주기 수집, 취소 보존 같은 공개 지식의 짧은 목록이다. 여러 시험이 이름을 쓰는 것은 제거 순서에만 영향을 준다. |
| desk | `android-module-creator` | - | 없음 | E1~E4가 없다. Gradle 모듈 추가의 일반 지식이다. |
| desk | `backend-api-contract` | - | 없음 | E1로 볼 수 있는 줄은 없어진 v1 구조를 가리키는 12행뿐이다. 나머지는 일반 설계 원칙이다. |
| desk | `dart-development-guide` | - | 없음 | Effective Dart와 언어 문서 수준의 지식이다. 유일한 소유자 규칙은 공통 스킬에 있다. |
| desk | `database-design` | - | 없음 | E1~E4를 찾지 못했다. 일반 지식이라는 판단은 검토자의 판단이다. |
| desk | `datadog-rum-sourcemaps` | - | 없음 | 저장소 고유 계약이나 막은 실패가 없다. Desk 저장소(app/)는 이 라이브러리를 쓰지 않는다. 다른 사용자 프로젝트에서 쓴 기록은 미확인(E2). (일반 지식 판단은 실측이 아니라 검토자의 판단) |
| desk | `ddd-architecture` | - | 없음 | E1~E4에 해당하는 줄이 없다. |
| desk | `deep-research` | - | 없음 | 고유한 계약이나 실패 기록이 없다. 시장 조사 봇이 기본으로 연결하므로 봇 설정을 먼저 바꿔야 제거할 수 있다. |
| desk | `flutter-clean-architecture` | - | 없음 | Riverpod과 get_it의 일반 사용법에 코어 안내문을 더한 것이다. |
| desk | `flutter-development-guide` | - | 없음 | 저장소 고유 이름, 소유자 선택, 실행 자산이 없다. |
| desk | `ga4-ecommerce-events` | - | 없음 | 저장소 고유 계약이나 막은 실패가 없다. Desk 저장소(app/)는 이 라이브러리를 쓰지 않는다. 다른 사용자 프로젝트에서 쓴 기록은 미확인(E2). (일반 지식 판단은 실측이 아니라 검토자의 판단) |
| desk | `grilling` | - | E1 | 처음 판정은 보류였다. 평가에서 스킬 없음보다 나은 점을 찾지 못해(RESULTS.md) 제거로 바꿨다. 소유자가 2027-01-01에 제거를 승인했다. 아직 철회하지 않았고 다음 PR에서 한다. `auto_resolve.rs`의 자동 선택 항목과 `publish.config.json`의 발행 항목을 함께 빼야 한다. `codebase-gardener` 2.0.0과 `to-prd` 1.0.0이 이 스킬을 가리킨다. |
| desk | `ios-clean-architecture` | - | 없음 | E1~E4가 없다. 코어 계약을 읽으라는 안내와 일반 DI 지식이다. |
| desk | `kotlin-backend-development-guide` | - | 없음 | E1~E4를 찾지 못했다. 이 저장소에는 Kotlin 서버 코드도 없다. |
| desk | `kotlin-backend-hexagonal-architecture` | - | 없음 | E1~E4를 찾지 못했다. Exposed 1.x처럼 새로운 사실도 공개 문서의 사용법이라 근거로 세지 않았다. |
| desk | `ktor-development-guide` | - | 없음 | E1~E4를 찾지 못했다. |
| desk | `llm-tool-development` | - | 없음 | E1~E4를 찾지 못했다. 보안 원칙은 유용하지만 기준상 유용함은 근거가 아니다. |
| desk | `nextjs-api-routing` | - | 없음 | 저장소 고유 명령·경로·계약이나 막은 실패가 없다. Desk 저장소(app/)는 이 라이브러리를 쓰지 않는다. 다른 사용자 프로젝트에서 쓴 기록은 미확인(E2). (일반 지식 판단은 실측이 아니라 검토자의 판단) |
| desk | `nextjs-auth-session` | - | 없음 | 저장소 고유 규칙이나 실제 실패가 없다. Desk 저장소(app/)는 이 라이브러리를 쓰지 않는다. 다른 사용자 프로젝트에서 쓴 기록은 미확인(E2). (일반 지식 판단은 실측이 아니라 검토자의 판단) |
| desk | `plan-reviewer` | - | 없음 | 가리키는 단계가 없어졌고 남는 내용은 일반 점검 목록이다. |
| desk | `product-brief` | - | 없음 | E1~E4에 해당하는 줄이 없다. |
| desk | `python-api-clean-architecture` | - | 없음 | E1~E4를 찾지 못했다. 본문이 스스로 clean-architecture-core의 덧붙임이라고 하며 덧붙인 내용도 일반 원칙이다. |
| desk | `react-development-guide` | - | 없음 | E1~E4를 찾지 못했다. 제거하려면 verify.rs:1287의 `any` 검사 연결과 auto_resolve 순위 시험을 먼저 옮겨야 한다 (일반 지식 판단은 실측이 아니라 검토자의 판단) |
| desk | `react-fsd-architecture` | - | 없음 | 공개 문서로 알 수 있는 구조 규칙이고 Desk 웹은 FSD를 채택하지 않았다 (일반 지식 판단은 실측이 아니라 검토자의 판단) |
| desk | `react-hook-form-zod` | - | 없음 | 공개 라이브러리 사용법과 일반 폼 상태 원칙뿐이다. Desk 저장소(app/)는 이 라이브러리를 쓰지 않는다. 다른 사용자 프로젝트에서 쓴 기록은 미확인(E2). (일반 지식 판단은 실측이 아니라 검토자의 판단) |
| desk | `react-native-clean-architecture` | - | 없음 | Context와 TSyringe 일반 지식에 코어 안내문을 더한 것이다. 49줄도 RN이 요구하는 것이 아니라 Clean의 선택이라고 스스로 적었고 그 선택은 코어에 있다. |
| desk | `react-native-development-guide` | - | 없음 | E1~E4가 없다. 사용자 컴퓨터의 전역 react-native-best-practices 계열과 주제도 겹친다. |
| desk | `react-native-feature-architecture` | - | 없음 | 상태를 가까이 두고 필요할 때만 포트를 뽑으라는 일반 설계 지식이다. |
| desk | `react-native-operational-adoption` | - | 없음 | 공개된 RN 도입 지식이다. 소유자가 고른 라이브러리나 절차가 없고, 본문도 어떤 것도 필수가 아니라고 적었다. |
| desk | `react-runtime-i18n` | - | 없음 | 후보 실패로 19d120d438(#4764, 늦은 언어 응답)을 열어 봤다. 그 실패는 원격 번역 전달이 아니라 설정 저장 mutation의 순서 문제라 이 스킬의 적용 범위 밖이고 react-tanstack-query에 적었다 (일반 지식 판단은 실측이 아니라 검토자의 판단) |
| desk | `react-scroll-restoration` | - | 없음 | 후보 실패로 b0da511ab7(#4787, 줄 바꿈 전환 뒤 읽던 줄 유실)을 열어 봤다. 34줄의 "stable item plus an offset"과 해법은 비슷하지만 화면 이동 복원이 아니어서 스킬 설명(3줄)이 제외한 상황에 가깝다. E3로 세지 않았다 (일반 지식 판단은 실측이 아니라 검토자의 판단) |
| desk | `react-storybook` | - | 없음 | 저장소 고유 계약이나 막은 실패가 없다. Desk 저장소(app/)는 이 라이브러리를 쓰지 않는다. 다른 사용자 프로젝트에서 쓴 기록은 미확인(E2). (일반 지식 판단은 실측이 아니라 검토자의 판단) |
| desk | `react-tailwind-v4` | - | 없음 | 주 버전은 app/의 tailwindcss ^4.3.5와 맞지만 내용은 공개 사용법이다. 저장소에서 실제로 난 실패를 막는 줄이 없어 E3도 없다 (일반 지식 판단은 실측이 아니라 검토자의 판단) |
| desk | `react-tanstack-form` | - | 없음 | 공개 문서의 사용법은 E1이 아니라는 기준을 적용했다. `FormGroup`, `withFieldGroup`, `useSelector` 같은 최근 v1 API를 모델이 아는지는 확인하지 못했다. 확인하려면 스킬 없이 같은 과제를 시키는 비교 실행이 필요하다 (일반 지식 판단은 실측이 아니라 검토자의 판단) |
| desk | `react-web-seo` | - | 없음 | 저장소 고유 계약이나 막은 실패가 없고 Desk 웹은 로그인 뒤 쓰는 앱이라 검색 노출 대상이 아니다 (일반 지식 판단은 실측이 아니라 검토자의 판단) |
| desk | `react-zod-validation` | - | 없음 | 내용은 app/의 zod ^4.6.7과 어긋나지 않는다. 후보 실패 ba20eea7fa(Snapshot.parse가 providers를 버림)를 열어 봤으나 20줄은 알 수 없는 키 정책을 "확인하라"고만 해서 E3로 세지 않았다 (일반 지식 판단은 실측이 아니라 검토자의 판단) |
| desk | `resolving-merge-conflicts` | - | 없음 | E1~E4에 해당하는 줄이 없다. |
| desk | `solid-architecture-review` | - | 없음 | 이미 폐기됐고 고유 근거가 없다. |
| desk | `spring-boot-development-guide` | - | 없음 | E1~E4를 찾지 못했다. 버전별 사실(Spring 6.0, 6.1, 6.2)도 공개 문서의 내용이다. |
| desk | `to-prd` | - | 없음 | PRD 양식은 일반 지식이고 고유한 라벨은 없는 값이다. |
| desk | `webview-json-rpc-bridge` | - | 없음 | 저장소의 메서드 이름, 봉투 형식, 한도 같은 소유자 선택이 하나도 없다. 공개 규격 요약은 기준상 근거가 아니다. |
