# server-rs/: Rust 서버·DB·도구·린트 작업 안내

> 저장소 공통 불변식(`run.done`, `af` 단일 코어, 리뷰 최대 3라운드, `lint-diff`)은 루트 [`../AGENTS.md`](../AGENTS.md)를 먼저 따른다. 이 파일은 `server-rs/` 아래 34개 Rust 크레이트(`af-desk-server`, `af-desk-db`, `af-desk-db-core`, `af-desk-db-base`, `af-desk-db-sessions`, `af-desk-db-bots`, `af-desk-db-usage`, `af-desk-db-access`, `af-desk-db-delivery`, `af-protocol`, `af-desk-tools`, `af-adr-lint`, `af-arch-lint`, `af-journey-runner` 등)를 다룰 때만 본다.

## 범위와 정본 `§` 포인터

- **서버·DB·프로토콜 계약**: [`../design/SPEC/CONTRACTS.md`](../design/SPEC/CONTRACTS.md) `§0`–`§3`(고장·원장·`af`), `§7`(데스크톱·`§7.6:703` 사설 tailnet 진입), `§9`·`§20`(DB·투영), `§11`(오류 코드), `§26`(비코딩 봇), `§27`(모바일 QA), `§28`(`capabilities`)
- **금지 규칙·중단·설계 변경**: [`../design/SPEC/IMPLEMENTER-GUIDE.md`](../design/SPEC/IMPLEMENTER-GUIDE.md) `§3`, `§5`, `§8`
- **아키텍처·게이트**: [`../docs/adr/0014-declarative-architecture-ci-and-self-improvement-rules.md`](../docs/adr/0014-declarative-architecture-ci-and-self-improvement-rules.md)(`.agent-flow/arch-rules.toml`), [`../docs/adr/0023-large-codebase-context-scoping-and-harness-boundaries.md`](../docs/adr/0023-large-codebase-context-scoping-and-harness-boundaries.md), [`../docs/adr/0027-desk-capability-flags-and-fail-closed-gate.md`](../docs/adr/0027-desk-capability-flags-and-fail-closed-gate.md), [`../docs/adr/0029-end-to-end-wiring-gates.md`](../docs/adr/0029-end-to-end-wiring-gates.md)

## 수락 명령 (저장소 루트 기준)

| 검증 대상 | 명령 |
|---|---|
| 포맷 검사 (`edition = "2024"`) | `rustfmt --edition 2024 --check <변경된_.rs_파일>` |
| 워크스페이스 정적 분석 | `cargo clippy --locked --manifest-path server-rs/Cargo.toml --workspace --tests --features af-desk-server/test-support -- -D warnings` |
| 대상 크레이트 시험 | `cargo test --locked --manifest-path server-rs/Cargo.toml -p <크레이트>` (`af-desk-server`는 `--features test-support`를 붙인다) |
| 계약 생성물 드리프트 검사 | `cargo run --locked --manifest-path server-rs/Cargo.toml -p af-desk-tools --bin af-desk-tools -- gen-ts-contracts --out app/apps/web/src/generated/contracts --check` |
| 아키텍처·메타 정책 게이트 | `cargo run --quiet --manifest-path server-rs/Cargo.toml -p af-arch-lint --bin af-arch-lint -- check --repo-root . --config .agent-flow/arch-rules.toml` |
| 커밋 전 diff 린트 · 전체 CI 게이트 | `sh tools/lint-diff.sh --staged` · `bash tools/check-adr-ci.sh` |

## 지역 규칙

- `Cargo.toml`·`Cargo.lock` 변경, TS 계약 드리프트, `CONTRACTS.md` 불일치 시 임의 우회하지 않고 루트 `AGENTS.md` §4 절차로 멈추고 묻는다.
- 신규 코드 주석·`allow(clippy::...)`·`allow(dead_code)`·`#[ignore]` 추가는 `af-adr-lint`가 차단한다.
