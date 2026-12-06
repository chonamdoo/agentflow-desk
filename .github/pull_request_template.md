## 바꾼 것

- 변경 요약:
- 관련 이슈 / 패키지:
- 계약(`design/SPEC/CONTRACTS.md`)과 다른 점: 없음 (차이가 있으면 즉시 중단하고 결정 요청 제출)

## 완료 정의 확인 (`REVIEW.md` §8 · `ADR-0029` G4)

- [ ] 사용자에게 보이는 기능 변경이면 실제 `af-desk-server` 프로세스(격리된 임시 `AFDESK_HOME`)와 실제 클라이언트 경로를 구동하는 여정(journey) 시험(`server-rs/crates/af-journey-runner` / `af-desk-tools journey`)을 통과했다 (또는 `snapshot.capabilities` 뒤에 숨김/비활성화됨을 증명했다).
- [ ] 가짜(fake/stub)는 외부 프로바이더 CLI·외부 서비스에만 사용했고, 여정·수락 시험에서 자체 `af-desk-server`나 우리 클라이언트를 대체하지 않았다.
- [ ] 자체 서버를 모의한 단위 시험을 완료 수락 근거로 제출하지 않았다(순수 로직·경계값 보조 검증으로만 사용).
- [ ] 시험 약화·`skip`·`xfail`·유료 모델 호출·신규 코드 주석·외부 경쟁 제품명이 없다.

## 수락 및 여정 시험 증거 (실제 서버 + 실제 클라이언트)

아래에서 해당 플랫폼의 실행 명령과 실제 관측 출력을 붙인다.

- **여정 러너 (`af-journey-runner` / `af-desk-tools journey`):**
  - 명령: `cargo run --locked --manifest-path server-rs/Cargo.toml -p af-desk-tools --bin af-desk-tools -- journey self-test` (또는 해당 여정 시험 명령)
  - 출력:
- **Web (`app/apps/web/e2e/`, Playwright):**
  - 명령: `pnpm --dir app/apps/web run e2e`
  - 출력:
- **GPUI (`experiments/desk-gpui`, `tools/gallery-gate.sh`):**
  - 명령: `sh tools/gallery-gate.sh` / `cargo test --locked --manifest-path experiments/desk-gpui/Cargo.toml --tests`
  - 출력:
- **Mobile (Android Robolectric / iOS XCTest):**
  - Android 명령: `./mobile/android/gradlew -p mobile/android :app:testDebugUnitTest`
  - iOS 명령: `(cd mobile/ios/Packages/AgentFlowKit && swift test)`
  - 출력:

## 보조 단위 · 경계값 시험 (비수락 참고용)

자체 서버를 모의한 단위 시험이나 순수 로직·경계값 시험을 돌렸다면 여기에 적는다(기능 완료 수락 증거를 대체하지 않음).

- 명령 및 출력:

## 변이 증명 (Disable-to-Fail, 관문·불변식 도입 시 필수)

- 주입한 결함 → 실패 확인 출력 → 복구 → 통과 확인 출력:

## 로컬 린트 · 아키텍처 검사

- `sh tools/lint-diff.sh --staged`:
- `af-arch-lint check --repo-root . --config .agent-flow/arch-rules.toml`:
- `git merge-tree --write-tree origin/main HEAD`:

## 미실행 항목과 사유

실행하지 못한 항목은 반드시 `미실행(사유)`로 적는다. 미실행은 통과가 아니다.

- 없음 (또는 `미실행(사유): ...`)
