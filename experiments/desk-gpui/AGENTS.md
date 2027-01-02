# experiments/desk-gpui/: Mac GPUI 데스크톱 클라이언트 작업 안내

> 저장소 공통 불변식(`run.done`, `af` 단일 코어, 리뷰 최대 3라운드, `lint-diff`)은 루트 [`../../AGENTS.md`](../../AGENTS.md)를 먼저 따른다. 이 파일은 `experiments/desk-gpui/` 아래 `desk-protocol`, `desk-ui-kit`, `desk-pane-chat`, `desk-pane-bots`, `desk-pane-ops`, `desk-gpui` 크레이트를 다룰 때만 본다.

## 범위와 정본 `§` 포인터

- **데스크톱 계약·기능 표지**: [`../../design/SPEC/CONTRACTS.md`](../../design/SPEC/CONTRACTS.md) `§7`(데스크톱·`af`), `§7.6`(`ssh-attach` tailnet 전용), `§28`(`capabilities`)
- **금지 규칙·중단 조건**: [`../../design/SPEC/IMPLEMENTER-GUIDE.md`](../../design/SPEC/IMPLEMENTER-GUIDE.md) `§3`, `§5`
- **디자인 토큰·갤러리·배선**: [`../../docs/adr/0008-design-system-ssot-and-shared-components.md`](../../docs/adr/0008-design-system-ssot-and-shared-components.md)(외부 경쟁 제품명 0건·SSOT 토큰), [`../../docs/adr/0026-gpui-screen-gallery-and-layout-gate.md`](../../docs/adr/0026-gpui-screen-gallery-and-layout-gate.md), [`../../docs/adr/0027-desk-capability-flags-and-fail-closed-gate.md`](../../docs/adr/0027-desk-capability-flags-and-fail-closed-gate.md), [`../../docs/adr/0029-end-to-end-wiring-gates.md`](../../docs/adr/0029-end-to-end-wiring-gates.md)

## 수락 명령 (저장소 루트 기준)

| 검증 대상 | 명령 |
|---|---|
| 포맷 검사 (`edition = "2024"`) | `rustfmt --edition 2024 --check <변경된_.rs_파일>` |
| `desk-protocol` 린트 | `cargo clippy --locked --manifest-path experiments/desk-gpui/Cargo.toml -p desk-protocol --tests -- -D warnings` |
| 워크스페이스 전체 시험 | `cargo test --locked --manifest-path experiments/desk-gpui/Cargo.toml -p desk-protocol -p desk-ui-kit -p desk-pane-chat -p desk-pane-bots -p desk-pane-ops -p desk-gpui --features desk-gpui/test-support` |
| 화면 갤러리·레이아웃 게이트 | `sh tools/gallery-gate.sh` |
| 커밋 전 diff 린트 | `sh tools/lint-diff.sh --staged` |

## 지역 규칙

- 새 UI 부품을 만들기 전에 저장소 루트의 `design/tokens/shared-parts.json`을 확인하고 `docs/design/nara/template-slot.html`로 만든 시안을 먼저 승인받는다.
- 디자인 시안은 [Nara 작업 지침](../../docs/design/nara/AGENTS.md)을 따른다.
- UI 색·여백·글꼴 직입력 금지(`design-token-baseline.json`과 공유 `theme`/컴포넌트 SSOT만 사용).
- `desk-protocol`에 서버 응답 DTO를 중복 선언하지 않고 `af-protocol`을 재사용한다(`ADR-0029` §2.2).
