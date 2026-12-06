# 이 저장소에서 일하는 에이전트를 위한 지침

1. **개발 착수 시 가장 먼저 확인한다.** `design/SPEC/IMPLEMENTER-GUIDE.md` → `design/SPEC/CONTRACTS.md` → 맡은 단계의 `design/SPEC/M<n>.md` → `docs/adr/0001-coding-and-design-principles.md`(10항목·8원칙·주석 금지·레이아웃 실측·`write-for-work`) → `docs/adr/0002-deletable-harness-working-bots-and-rust-core.md`(삭제 가능한 하네스 Class A/B 경계) → `docs/adr/0008-design-system-ssot-and-shared-components.md`(SSOT 토큰·외부 경쟁 제품명 0건) → `docs/adr/0023-large-codebase-context-scoping-and-harness-boundaries.md`(대규모 코드베이스 스코핑·CLI 위임·주기적 Unship) → `docs/adr/0029-end-to-end-wiring-gates.md`(UI–서버 배선·계약·설정 효과·릴리스 관문 G1–G5) → `REVIEW.md`(최대 3라운드). 배경이 필요할 때만 `design/DESIGN.md`를 본다. 커밋 전에는 반드시 변경분만 `sh tools/lint-diff.sh --staged`로 0 위반을 확인한다.
2. **일은 이슈 단위로 한다.** 에픽 이슈의 하위 이슈 하나 = 패키지 하나 = 브랜치 하나 = PR 하나. 하위 이슈 본문의 "수락 명령"과 그 출력을 PR에 붙인다.
3. **절대 규칙**(전체는 IMPLEMENTER-GUIDE §3에 있다)
   - 상태를 바꾸는 것은 `af` 동사뿐이다. 원장 파일을 직접 고치지 않는다. TypeScript 쪽에 두 번째 코어를 만들지 않는다.
   - 완료는 `run.done`뿐이다. 자기 신고는 완료가 아니다.
   - 시험을 약하게 만들거나 skip·xfail로 통과시키지 않는다. 미실행은 통과가 아니다.
   - 장치를 끄면 실패하지 않는 시험을 쓰지 않는다.
   - 비밀(로그인 파일, 토큰, 서명 인증서)을 읽거나 옮기거나 커밋하지 않는다.
   - 남의 프로세스를 cgroup에 넣거나 신호를 보내지 않는다. 특히 root로 실험할 때 PID 1을 건드리지 않는다.
   - 유료 모델 호출 시험을 쓰지 않는다.
   - `CONTRACTS.md`와 다르게 구현해야 할 것 같으면 멈추고 묻는다.
4. **멈추고 묻는 조건**은 IMPLEMENTER-GUIDE §5를 따른다. 묻는 글에는 세 가지를 쓴다: 하려던 것, 막는 것(명령과 출력), 고를 수 있는 길과 각각의 영향.
5. 중단 절차를 바꿔야 할 것 같으면 코드보다 먼저 `design/model/src/bin/abort_model.rs`를 고치고 다시 돌려(`cargo run --release --manifest-path design/model/Cargo.toml --bin abort_model`) 반례가 없는 것을 본다.
6. **코드 리뷰 수렴 상한 (`REVIEW.md`, `MAX_REVIEW_ROUNDS = 3`)**: 자체 개발(self-dev), PR, 스웜(swarm)의 모든 리뷰 루프는 `REVIEW.md`를 따르며 최대 3라운드(초기 리뷰 1회 + 재리뷰 2회)를 넘길 수 없다. 2라운드 이후 재리뷰는 새 diff만 점검하고, 3라운드에서도 차단·주요 결함이 남으면 4라운드를 열지 않고 패치 루프를 중단한 뒤 **step back and reconsider the approach**(접근 방식을 다시 검토하고 사람에게 에스컬레이션)하도록 지시한다.
7. **삭제를 전제한 하네스 설계 (`ADR-0002 §2.3`)**: 모델·프로바이더 CLI가 진화하면 하네스 스캐폴딩을 통째로 걷어낼 수 있도록 **Class A 영구 코어**(권한·격리·예산·정확한 원장·단일 소유권)와 **Class B 삭제 가능한 하네스**(CLI 우회 캐시·프롬프트 중복 보완·호스트 임시 컴팩션 등)를 명확히 분리한다. Class B 보완은 코어 상태 머신에 얽히지 않는 단일 경계로 격리하고, 보류 항목과 삭제 조건(Unship Trigger)은 ADR에 기록한다.
8. **조사·제안 시 추론 금지 및 영향/장단점 비교**: 조사·감사 보고에서는 직접 확인한 `파일:라인`·커밋·실측 출력만 사실로 쓰고 미확인 항목은 `[미확인]`으로 분리한다. 억지로 단일 제안을 강제하지 않으며, 대안을 제시할 때는 반드시 **영향 범위·장점·단점**을 관측 근거로 비교한다. 최종 추천에는 근거(관측 출처)와 그 선택의 이유를 함께 쓴다.
9. **듀얼 병렬 코드 리뷰 & 작업 후 정리**: 주요 변경의 코드 리뷰는 로컬 `claude` CLI(`claude-opus-5-5`, `--model opus --effort high`)와 현재 모델의 **병렬 듀얼 리뷰**로 수행하며 `REVIEW.md`의 **최대 3라운드**를 엄수한다(3라운드 미수렴 시 4라운드를 열지 않고 즉시 중단해 사람 승인을 요청한다). 로컬 듀얼 리뷰의 구조화 제출(`coverage`, `findings` v2 필드, `responses`, `requested_at`/`submitted_at` 타임스탬프 및 1단계 `observe` 비차단 규칙)은 `REVIEW.md` §3을 따른다. 릴리스·QA·검증이 끝나면 실행한 에뮬레이터/시뮬레이터·임시 서버·`/tmp/af-*`·무거운 빌드 캐시(`target/`, `dist/`, `.build/`, Android `build/`)를 정리한다.
   - 개발 완료 후 및 릴리스 전 회귀 점검은 `docs/qa/regression-scenarios.md`를 확인한다.
10. **대규모 코드베이스 컨텍스트 스코핑 · CLI 위임 · 주기적 Unship (`ADR-0023`)**: 루트 공통 지침은 포인터와 핵심 규칙만 얇게 유지하고 전문 워크플로는 작업 유형별 읽기 전용 스킬로 점진적 공개(Progressive Disclosure)한다. 프로바이더 CLI(Claude·Codex·Antigravity)가 이미 네이티브로 제공하는 기능(하위 지침 탐색·런타임 훅·LSP·`.ignore`/`permissions.deny`)은 호스트에 중복 구현하지 않고 위임하며, 결정적 규칙(린트·권한·완료 근거)은 프롬프트가 아니라 코드·CI·원장으로 강제한다. 모노레포 스킬 스캔은 작업 `cwd` 기준으로 오염을 막고, 메이저 모델·CLI 출시 시 또는 3~6개월 주기로 낡은 Class B 보완 하네스를 점검해 삭제(Unship)한다.
