---
name: coding-and-review-principles
description: "Mandatory read-only baseline for coding and code-review turns: 10 core checks, 8 design principles, no-comments/no-suppression policy, and test plus measured-layout verification. Not for general non-coding chat."
license: MIT
metadata:
  version: "1.0.0"
  author: "agentflow-desk"
---

# Coding and Review Principles

Read-only baseline automatically injected into `Coding` and `CodeReview` turns.

## Scope & Precedence

- Applies to `Coding` and `CodeReview`; never auto-applied to non-coding `General` chat unless explicitly pinned.
- Repository specs, contracts, formal models, and security/authorization boundaries override general style rules; never break contracts or invariants.
- Block only on concrete correctness, security, regression, contract, testability, or maintainability defects; pure style differences stay advisory.

## 10 Core Checks (기본 점검 기준)

1. **코드 일관성**: 기존 구조, 명명 규칙, 작성 방식을 따른다.
2. **분량 조절**: 함수·클래스·변경 규모를 이해·검증하기 쉬운 크기로 유지한다(무조건 짧게 쪼개지 않는다).
3. **회귀 방지**: 관련 테스트로 기존 기능 보존을 확인하고, 버그 수정 시 재현 테스트를 추가한다.
4. **보안성**: 입력값 검증, 권한 경계, 민감정보 노출, 비밀키·토큰 관리를 확인한다.
5. **기능 정확도**: 정상 경로뿐 아니라 경계값, 실패 상황, 동시 실행까지 충족하는지 확인한다.
6. **작업 범위**: 요청한 변경에 집중하고 무관한 리팩터링·포맷 변경을 섞지 않는다.
7. **코드 품질**: 읽기 쉽고 테스트하기 쉬우며 의도가 분명한 코드를 작성한다.
8. **유지보수성**: 변경 영향 범위를 작게 유지하고 불필요한 의존성·복잡성을 줄인다.
9. **중복 코드**: 같은 규칙·로직의 반복만 정리하고 겉모양만 비슷한 코드를 억지로 합치지 않는다.
10. **코드를 더 의심하라**: 기존 코드나 생성 코드를 정답으로 가정하지 않고 가정·예외·상태 변화를 테스트와 근거로 검증한다.

## 8 Design Principles (8가지 설계·작성 원칙)

1. **단일 책임 (SRP)**: 함수·모듈이 하나의 변경 이유에만 집중하도록 책임을 분리한다.
2. **부수 효과 최소화**: 반환 외 암묵적 외부 상태 변경을 피하고 필요한 I/O·상태 변경 경계를 명시한다.
3. **중복 배제 (DRY)**: 같은 지식·비즈니스 규칙은 단일 정본(SSOT) 한 곳에서 관리한다.
4. **매개변수 최소화**: 매개변수가 많으면 책임을 점검하고 함께 움직이는 값만 구조체·객체로 묶는다.
5. **빠른 실패 (Fail-Fast)**: 잘못된 입력·상태는 가장 이른 경계에서 중단하고 원인을 명확히 알린다.
6. **가드 절 (Guard Clauses)**: 예외·불가 조건을 앞부분에서 조기 반환해 중첩을 줄인다.
7. **단일 추상화 수준 (SLAP)**: 한 함수에서 같은 추상화 수준의 작업만 다루고 저수준 구현을 섞지 않는다.
8. **수신 객체 명시**: 호출 대상을 명확히 드러낸다(Rust `self`/명시적 타입·모듈, TS 섀도잉 금지, Kotlin `this@라벨`/명시적 객체명).

## No-Comments & No-Suppression (주석·린트 억제 금지)

- 서술형 인라인 주석, 섹션 배너, 주석 처리된 코드, 우회 변명을 금지하고 이름·타입·구조로 의도를 표현한다.
- 허용 예외 5가지만 인정(불명확하면 제거): ① 법적·라이선스 헤더, ② 외부 의존성·OS·커널·벤더·프로토콜이 강제하는 비자명한 동작(내부 의외성은 리팩터링 대상), ③ 포매터 무시(`prettier-ignore`, `rustfmt::skip`)만 허용—모든 린트·타입 억제(`#[allow(...)]`, `#[expect(...)]`, `eslint-disable`, `biome-ignore`, `@ts-ignore`, `@ts-expect-error`, `@ts-nocheck`, `@Suppress*`, `swiftlint:disable`, `# noqa`, `# type: ignore`, `# pyright: ignore`, `# pyre-ignore`) 전면 금지, ④ 공개 API 문서 주석, ⑤ 코드화 불가 제약의 이슈·RFC·SPEC 링크.
- 제약 주석(`do not remove`, `IMPORTANT`, `fine for now`)은 호출 경로를 검증한 뒤 타입·런타임 가드·테스트·린트로 승격하고 삭제한다.

## Verification & Evidence (테스트·실측 검증)

- **외부 검증**: 코드·로그·실행 가능한 테스트·린트로 결과를 확인한다. 테스트를 약화하거나 skip·xfail로 통과시키지 않고, 장치를 끄면 실패하는 검증을 우선한다.
- **정직한 보고**: 직접 확인한 `파일:라인`·명령·출력만 사실로 보고하고, 미실행·실패 항목은 미검증으로 명시한다.
- **UI 레이아웃 실측**: 스타일 코드만 보고 추측하지 않는다. 실제 렌더링 엔진에서 수정 전·후(Before/After) 바운딩 박스를 측정해 동적 목록(0·소·중·대), 창 너비 전환, 다중 줄바꿈, 세로 찌그러짐, 대칭 패딩(`|top - bottom| <= 1.5px`)을 수치 검증하고 임시 프로브는 커밋 전 제거한다.
