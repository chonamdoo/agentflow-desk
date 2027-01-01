# 이 저장소에서 일하는 에이전트를 위한 지침

1. **착수 시 맡은 영역의 하위 지침과 해당 정본 §만 읽는다(전체 일괄 선행 읽기 금지).** `CLAUDE.md`는 `@AGENTS.md`로 위임한다.
   - **Nara 화면·기능·설계**: [개발 시작점](docs/design/nara/START.md)에서 맡은 항목과 피처맵, 부품별 상태, 미확인 근거를 찾는다.
   - **공통 기준**: [`docs/adr/0001-coding-and-design-principles.md`](docs/adr/0001-coding-and-design-principles.md)(10항목·8원칙·주석 금지·과잉 테스트 금지·레이아웃 실측·`write-for-work`) · [`docs/adr/0002-deletable-harness-working-bots-and-rust-core.md`](docs/adr/0002-deletable-harness-working-bots-and-rust-core.md)(Class A/B 경계·테스트 퇴역) · [`docs/adr/0008-design-system-ssot-and-shared-components.md`](docs/adr/0008-design-system-ssot-and-shared-components.md)(SSOT 토큰·경쟁 제품명 0건·[§3.5 UI 변경 운영 절차](docs/adr/0008-design-system-ssot-and-shared-components.md#35-ui-변경-운영-절차)) · [`docs/adr/0023-large-codebase-context-scoping-and-harness-boundaries.md`](docs/adr/0023-large-codebase-context-scoping-and-harness-boundaries.md)(스코핑·CLI 위임·Unship) · [`docs/adr/0029-end-to-end-wiring-gates.md`](docs/adr/0029-end-to-end-wiring-gates.md)(`G1`–`G5`) · [`REVIEW.md`](REVIEW.md)(최대 3라운드·과잉 테스트 차단).
   - **영역별 하위 지침 (`CLAUDE.md` `@AGENTS.md`)**: [`core/AGENTS.md`](core/AGENTS.md)(실행 코어 `af`, 별도 툴체인 1.97.0·자체 린트, 통합 결정 `docs/adr/0045-core-workspace-in-one-repository.md`) · [`server-rs/AGENTS.md`](server-rs/AGENTS.md)(Rust 37크레이트) · [`app/AGENTS.md`](app/AGENTS.md)(Vite React·Zod) · [`experiments/desk-gpui/AGENTS.md`](experiments/desk-gpui/AGENTS.md)(Mac GPUI) · [`mobile/AGENTS.md`](mobile/AGENTS.md)(Android·iOS).
   - **정본 `§` 색인**: [`design/SPEC/IMPLEMENTER-GUIDE.md`](design/SPEC/IMPLEMENTER-GUIDE.md)(`§3` 금지·`§4` 작업·`§5` 중단·`§6` 용어·`§8` 설계 변경) · [`design/SPEC/CONTRACTS.md`](design/SPEC/CONTRACTS.md)(`§0`–`§6` 원장·`af`·`§7.6:703` tailnet·`§9`/`§20` DB·`§11` 오류·`§16`/`§18`/`§19` 동사·`§26` 봇·`§27` 모바일 QA·`§28` `capabilities`) · `design/SPEC/M<n>.md`(맡은 단계만) · [`design/DESIGN.md`](design/DESIGN.md)(배경용).
   - 커밋 전 `sh tools/lint-diff.sh --staged` 0 위반을 확인하고, 색인·ADR·Class B 보완은 [`ADR-0023`](docs/adr/0023-large-codebase-context-scoping-and-harness-boundaries.md)에 따라 3~6개월마다 재검토한다.
2. **이슈 단위 작업**: 하위 이슈 1개 = 패키지 1개 = 브랜치 1개 = PR 1개. 하위 이슈 본문의 수락 명령과 출력을 PR에 붙인다.
3. **절대 규칙 (전체: `IMPLEMENTER-GUIDE §3`)**:
   - 상태 변경은 `af` 동사만 사용하고 원장을 직접 수정하지 않는다. 완료 판정은 `run.done`뿐이며 자기 신고는 완료가 아니다.
   - 장치를 끄면 통과하는 시험, 유료 모델 호출 시험, 남의 프로세스 `cgroup`/신호 전송(특히 root 실험 시 PID 1)을 금지한다. 예외는 이슈에 소유자 승인이 기록된 실측 검증뿐이다(설치된 구독 CLI, 칸마다 1회, 자동 시험·CI 제외, `IMPLEMENTER-GUIDE §3` 10).
   - `CONTRACTS.md`와 어긋나면 멈추고 묻는다. 주석·린트 억제·스킵·비밀 파일·TS 이중 코어·경쟁 제품명 금지는 아래 기계 강제 린트가 차단한다.
4. **멈추고 묻는 조건 (`IMPLEMENTER-GUIDE §5`)**: 하려던 것, 막는 것(명령·출력), 선택지와 각각의 영향을 함께 적는다.
5. **중단 절차 변경**: 코드보다 먼저 `design/model/src/bin/abort_model.rs`를 고치고 `cargo run --release --manifest-path design/model/Cargo.toml --bin abort_model`로 반례 0건을 확인한다.
6. **리뷰 수렴 상한 (`REVIEW.md`, `MAX_REVIEW_ROUNDS = 3`)**: 모든 리뷰 루프는 최대 3라운드(초기 1 + 재리뷰 2)로 제한하며(예외는 `REVIEW.md` §11 하나), 3라운드 미수렴 시 패치를 멈추고 **step back and reconsider the approach**로 사람에게 에스컬레이션한다.
7. **삭제 전제 하네스 (`ADR-0002 §2.3`)**: 영구 코어(Class A)와 삭제 가능 보완(Class B)을 분리해 단일 경계로 격리하고 Unship 조건을 ADR에 남긴다.
8. **추론 금지 · 대안 비교**: 확인한 `파일:라인`·커밋·실측 출력만 사실로 쓰고 미확인 항목은 `[미확인]`으로 분리하며, 대안은 영향 범위·장단점·근거와 함께 비교한다.
9. **듀얼 병렬 리뷰 & 정리**: 코드나 계약이 바뀌는 모든 PR은 구현하지 않은 에이전트 둘(Opus 5.6과 Antigravity Neon)이 병렬로 리뷰한다(`REVIEW.md` §3, 최대 3라운드). 검증 후 임시 서버·에뮬레이터·`/tmp/af-*`·빌드 캐시를 정리하고 회귀 점검은 [`docs/qa/regression-scenarios.md`](docs/qa/regression-scenarios.md)를 확인한다.
10. **컨텍스트 스코핑 · CLI 위임 · 주기적 Unship (`ADR-0023`)**: 루트 지침은 포인터만 유지하고 절차는 읽기 전용 스킬과 프로바이더 CLI 네이티브 기능(하위 지침·훅·LSP·`.ignore`/`permissions.deny`)에 위임하며, 스킬 스캔은 작업 `cwd` 기준으로 분리한다.

11. **로컬 병렬 개발**: [개발 빌드와 선별 시험](README.md#local-dev-check)의 `python3 tools/dev-check.py`를 최상위에서 한 번만 호출한다. 외부 `lockf`와 중첩하지 않는다. 병렬 Rust 편집 검증 기준과 일별 로컬 기록 조회 명령은 해당 절을 정본으로 따른다. 서버 전체 검증(`bash tools/server-tests.sh`), 에뮬레이터와 공유 자원 사용은 단독 실행한다.

## 기계 강제 린트 포인터

| 금지·불변식 영역 | 대체된 산문 규칙 | 강제 도구·게이트 위치 |
|---|---|---|
| 주석·`#[allow]`·`#[ignore]`·경쟁 제품명·매니페스트·토큰 | 주석·억제·스킵·외부 제품명 금지 | `sh tools/lint-diff.sh --staged` (`af-adr-lint`, `tools/check-adr-ci.sh` Stage 2/7) |
| TS 단일 코어·`af` 경계·문서 포인터 | TS 이중 코어·하위 `AGENTS.md` 깨짐 금지 | `sh tools/lint-diff.sh --check-repo-guards` (`af-adr-lint`), `app/scripts/lint-{electron-boundaries,renderer-memory}.mjs`, `tools/test-g6-docs-structure.sh` |
| 비밀 접두사·자격증명 I/O·macOS 테스트·`control-desk`·가드너 배선·과잉 테스트 가드 | 비밀 파일·`56e44dba4`·`680ca6c0e`·배선 누락·서버 테스트 바이너리 증식·저가치 테스트 금지 | `.agent-flow/arch-rules.toml` (`af-arch-lint check`, `tools/check-adr-ci.sh` Stage 9), 사용자 CLI `desk-skills verify` (`no_low_value_test_antipattern`, 막지 않고 경고만) |
| 스킬 다이제스트·MCP 중복·Feature Map 셀렉터 | 스킬 락 불일치·중복 설명·유령 셀렉터 금지 | `tools/check-skills-ci.sh`, `af-feature-map-check` |
| 어댑터 밖 프로바이더 이름 비교 | 이름 대신 설명자나 서버 값으로 판단 | `sh tools/lint-diff.sh --staged` (`af-adr-lint` `provider-name-shrink-only`, 목록 `tools/provider-name-branch-pending.txt`, `ADR-0013 §2.8`) |
| 문서 `파일:줄` 참조(저장소 경로·`agentflow-core:`·`external:` 접두사) | 사라진 파일·줄 수를 넘는 참조 금지 | `sh tools/lint-diff.sh --staged` (`af-adr-lint` `doc-ref-shrink-only`, 목록 `tools/doc-ref-pending.txt`, `ADR-0029 §3.2`) |
| 서버 시험 시간 회귀 가드(#3152) | 새 단독 `af-desk-server/tests/*.rs`·새 `cargo` 호출 시험·목록 증가·낡은 항목 금지 | `sh tools/lint-diff.sh --staged` / `--check-repo-guards` (`af-adr-lint` `server-standalone-test-shrink-only`·`server-nested-cargo-test-shrink-only`, 목록 `tools/server-{standalone,nested-cargo}-tests-pending.txt`, 끄기 `AF_TEST_TIME_GUARD_OFF=1`·`AFDESK_B_OFF=1`·`AF_B_OFF=1`) |
| 공용 디자인 부품 SSOT 정적 가드(`ADR-0008`) | 미마운트 공용 부품·화면별 중복 컴포넌트 선언·목록 증가·낡은 항목 금지 | `sh tools/lint-diff.sh --staged` / `--check-repo-guards` (`af-adr-lint` `ds-part-must-be-mounted`·`ds-shared-parts-shrink-only`, 원본 `design/tokens/shared-parts.json`, 목록 `tools/ds-shared-parts-pending.txt`, 끄기 `AF_DS_GUARD_OFF=1`·`AFDESK_B_OFF=1`·`AF_B_OFF=1`) |
