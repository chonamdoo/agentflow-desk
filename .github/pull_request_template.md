## 바꾼 것

- 변경 요약:
- 관련 이슈 / 패키지:
- 계약(`design/SPEC/CONTRACTS.md`)과 다른 점: 없음 (차이가 있으면 즉시 중단하고 결정 요청 제출)

## UI 변경 기록 (해당할 때만)

[ADR-0008 §3.5](https://github.com/chonamdoo/agentflow-desk/blob/main/docs/adr/0008-design-system-ssot-and-shared-components.md#35-ui-변경-운영-절차)에 따라 이슈의 같은 기록은 링크로 대신한다. 아래 병합 전 확인에 원본과 `evidence_sha`를 한 번만 적는다.

- 사용자 문제·목표·비목표·완료 기준을 적은 이슈와 선행 PR
- 기존 기준 구현·결함 수정 또는 설계 변경 / 화면·상태·공용 부품과 호출자
- 부품 추가·교체 시 기존 부품의 한계 / 대체 방법과 남은 호출자·담당 PR
- Nara 경로와 승인 SHA / 설계 변경 시 시안 전체 검사 결과와 구현 전 소유자 승인 링크 / 승인본 이후 차이와 재승인
- 구현자 / 독립 리뷰어 / 병합 승인자와 판단 링크

| 플랫폼 | 영향·예외 사유 | 시안·빌드·단위·실제 조작·설치본별 결과와 증거 위치 또는 미실행 사유 |
|---|---|---|
| Web | | |
| Mac GPUI | | |
| Android Compose | | |
| iOS SwiftUI | | |

- 승인본 대비 전후 캡처·실측 / 해당 경로의 화면 깊이·키보드·초점·접근성·첫 표시 확인
- 동작 변경 시 입력·기대·관측·서버 효과 / 목록은 종류별 개수와 필터 대조 / 필요한 영상
- 리뷰어가 확인한 승인본과의 차이·남은 결함·미검증 범위
- 공통 기능의 출시 여부 / 미완성 경로의 숨김·잠금 증거와 남은 PR

## 리뷰 요약 (위험 중심)

이 칸은 리뷰어가 먼저 볼 위험과 판단 지점을 빠르게 짚는 **보조 안내**다. `AGENTS.md` §3에 따라 이 요약은 `run.done`이나 실제 검증 증거를 대신하지 않는다.

- 되돌리기 어려운 변경 (데이터·권한·계약·호환성 영향): 없음 (있으면 되돌리기 방법과 영향 범위를 적는다)
- 사람이 알아야 할 임의 결정 (선택한 이유와 대안): 없음 (있으면 고른 이유와 버린 대안을 적는다)
- 확인한 내용: 아래 `## 병합 전 확인`과 `## 수락 및 여정 시험 증거` 참조 (중복 기재하지 않음)
- 확인하지 못한 내용: 아래 `## 미실행 항목과 사유` 참조 (중복 기재하지 않음)

## 완료 정의 확인 (`REVIEW.md` §8 · `ADR-0029` G4)

- [ ] 사용자에게 보이는 기능 변경이면 실제 `af-desk-server` 프로세스(격리된 임시 `AFDESK_HOME`)와 실제 클라이언트 경로를 구동하는 여정(journey) 시험(`server-rs/crates/af-journey-runner` / `af-desk-tools journey` 또는 실서버 기반 E2E)을 통과했다 (또는 `snapshot.capabilities` 뒤에 숨김/비활성화됨을 증명했다).
- [ ] 가짜(fake/stub)는 외부 프로바이더 CLI·외부 서비스에만 사용했고, 여정·수락 시험에서 자체 `af-desk-server`나 우리 클라이언트를 대체하지 않았다.
- [ ] 자체 서버를 모의한 단위·통합 시험(`MockServerState`, 모의 `TcpListener`, `Fake*Repo`, `Mock*URLProtocol` 등)을 완료 수락 근거로 제출하지 않았다(아래 보조 비수락 검증 항목에만 기재).
- [ ] 시험 약화·`skip`·`xfail`·유료 모델 호출·신규 코드 주석·외부 경쟁 제품명이 없다.

## 병합 전 확인 (`REVIEW.md` §9)

실제 화면 표시·동작·권한 세 칸은 근거를 적거나 `해당 없음(사유)`로 닫는다. 연관 경로 회귀 칸은 `해당 없음`을 쓸 수 없고 항상 근거를 적는다. 빈 칸이 있으면 병합하지 않는다.

칸마다 근거를 실행한 커밋(`evidence_sha`)을 적는다. 근거는 `merge-base < evidence_sha <= head`일 때만 인정한다. `evidence_sha`가 `head`가 아니면 `evidence_sha..head` 사이 커밋이 그 칸에 영향을 주지 않아야 한다. 수정 커밋 뒤에는 연관 경로 회귀를 항상 다시 실행한다. 공통 계약·경로·저장소·토큰·서버 동작을 고친 수정은 영향받는 칸을 모두 다시 실행한다.

- PR head SHA:
- [ ] 실제 화면 표시 (`evidence_sha`: ): 바꾼 화면별 실제 빌드 캡처·실측(레이아웃 변경은 두 테마와 가장 좁은 너비) 또는 `해당 없음(사유)`
- [ ] 동작 (`evidence_sha`: ): 바꾼 사용자 경로를 끝까지 구동한 실서버 여정·E2E 출력 또는 `해당 없음(사유)`
- [ ] 권한 (`evidence_sha`: ): 바꾼 인증·자격증명·토큰·`snapshot.capabilities`·TCC·봇 쓰기 범위의 허용·거부 사례 출력 또는 `해당 없음(사유)`
- [ ] 연관 경로 회귀 (`evidence_sha`: ): `docs/qa/regression-scenarios.md` 해당 행과 바꾼 계약·경로·저장소·공통 토큰의 호출자 시험 출력. 찾아본 호출자 목록을 결과가 "없음"이어도 적는다. `해당 없음` 불가

## 수락 및 여정 시험 증거 (실제 `af-desk-server` + 실제 클라이언트 경로)

실제 `af-desk-server` 프로세스를 구동한 여정·수락 시험 명령과 관측 출력만 적는다.

- **여정 러너 (`af-journey-runner` / `af-desk-tools journey`):**
  - 명령: `cargo run --locked --manifest-path server-rs/Cargo.toml -p af-desk-tools --bin af-desk-tools -- journey self-test` (또는 해당 기능의 실서버 여정 시험 명령)
  - 출력:
- **Web 실서버 Playwright E2E (`app/apps/web/e2e/`, `app/package.json` `e2e`):**
  - 명령: `pnpm --dir app run e2e`
  - 출력:
- **GPUI / Mobile 실서버 여정 시험 (해당 플랫폼 사용자 가시 변경 시):**
  - 명령 (실제 `af-desk-server` 구동 경로):
  - 출력:

## 클라이언트 UI · 레이아웃 · 기능 표지 검증 (비수락 UI 증명, `ADR-0026`/`0027`/`0029` §2.1)

오프라인 픽스처·레이아웃·렌더링·`snapshot.capabilities` 숨김/비활성화 검증 결과다(실제 `af-desk-server` 여정 시험을 대체하지 않는다).

- **GPUI 화면 갤러리 (`tools/gallery-gate.sh`):**
  - 명령: `sh tools/gallery-gate.sh`
  - 출력:
- **Mobile UI 렌더링/컴포즈 검증 (Android Robolectric / iOS XCTest UI):**
  - Android 명령: `./mobile/android/gradlew -p mobile/android :app:testDebugUnitTest`
  - iOS 명령: `xcodebuild -project mobile/ios/AgentFlow.xcodeproj -scheme AgentFlow -destination 'platform=iOS Simulator,name=iPhone 18 Pro' test` (또는 해당 UI 검증 명령)
  - 출력:

## 보조 단위 · 경계값 · 모의 서버 시험 (비수락 참고용)

순수 로직·경계값 검증이나 자체 서버를 모의한 단위 시험(`experiments/desk-gpui/crates/desk-protocol/tests/protocol_integration.rs`, `experiments/desk-gpui/crates/desk-gpui/tests/factory_incidents_layout.rs`, `mobile/android/app/src/test/`, `mobile/ios/Packages/AgentFlowKit/Tests/` 등)은 여기에 적는다. 기능 완료 수락 근거로 인정되지 않는다.

- 명령 및 출력:
- 새 단위 테스트 추가 시 1줄 결함 근거 (`REVIEW.md` §8 — 7대 불변식·버그 재현·순수 알고리즘/파서/정책 계약 외 추가 금지; 없으면 `해당 없음`):

## 변이 증명 (Disable-to-Fail, 관문·불변식 도입 시 필수)

- 주입한 결함 → 실패 확인 출력 → 복구 → 통과 확인 출력:

## 로컬 린트 · 아키텍처 검사

- `sh tools/lint-diff.sh --staged`:
- `cargo run --locked --manifest-path server-rs/Cargo.toml -p af-arch-lint --bin af-arch-lint -- check --repo-root . --config .agent-flow/arch-rules.toml --base origin/main`:
- `git merge-tree --write-tree origin/main HEAD`:

## 미실행 항목과 사유

실행하지 못한 항목은 반드시 `미실행(사유)`로 적는다. 미실행은 통과가 아니다.

- 없음 (또는 `미실행(사유): ...`)
