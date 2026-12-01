# 인계: #178 Skills over MCP 마무리와 #174 측정 준비 (2026-12-01)

이 문서는 다음 작업자(agy 등 로컬 코딩 에이전트)가 바로 이어받도록 작성했다. **인계 시점에 진행 중이던 작업을 중단했다.** 아래 "상태"는 각 작업자의 마지막 보고 기준이며, 인계 시점에 시험을 다시 돌리지 않았다. 첫 작업은 각 브랜치의 수락 명령을 직접 다시 돌려 상태를 확인하는 것이다.

## 1. 관련 이슈

- chonamdoo/agentflow-desk#178 — Skills over MCP: 서명된 중앙 배포와 자동 업데이트
- chonamdoo/agentflow-desk#174 — qa-summary 스킬 측정(부분 재설계됨, 이슈 코멘트 4건 참고)
- chonamdoo/agentflow-desk#179 — agy 약관 §6 위험 경로(기록용, 미착수)
- chonamdoo/agentflow-core#238 — 훅 경유 스킬 전달 결함

설계 정본: Desk `docs/adr/0010-skills-over-mcp-central-distribution.md`, 코어 `docs/design/agent-flow-v2-design.md` §32.x `feat/178-managed-user-skills`, §8·§13·§33.15 (agy host, v2.10.32).

## 2. 끝난 것 (main에 머지됨)

| 저장소 | PR | 내용 |
| --- | --- | --- |
| agentflow-desk | #180 | ADR-0010, P0a(SEP-2640 응답·로컬 HTTP), P0b(불변 릴리스 저장소·채널) |
| agentflow-desk | #181 | #174 B군 합성 판정 시험 9개 |
| agentflow-desk | #182 | P0c(서명·철회·원자적 다중 게시·`channel prune`) |
| agentflow-desk | #183 | P1 Desk 동기화기(`af-skills-sync`, 상태·제안·trust-key API) |
| agentflow-core | #237 | managed 사용자 계층 설계(v2.10.30–31) |
| agentflow-core | #239 | agy host adapter 설계(v2.10.32) |
| agent-flow-evals-private | 브랜치 `eval/desk-qa-summary-v3-rust` (a4a3d80) | #174 평가 도구 Rust 이전(Python 제거). 이 저장소는 평가 도구를 브랜치별로 둔다 |

서명 교차 검증 벡터(시드 32×0x01, qa-summary 1.0.0, `SKILL.md`="hello\n", `references/a.md`="a\n"): 공개 키 `8a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c`, 키 ID `34750f98bd59fcfc`. Desk 구현·독립 Python 재계산·코어 시험이 일치했다(Desk `server-rs/crates/af-skill-bundle/tests/vectors/af-skill-release-1.json`).

## 3. 남은 브랜치 (agentflow-core, 모두 푸시됨, PR 없음)

| 브랜치 | HEAD | 기준 | 상태 | 다음 단계 |
| --- | --- | --- | --- | --- |
| `feat/178-managed-user-skills-impl` | 678c823 | e2fc2c8 | **구현 완료 보고 전 중단.** 커밋 5개(서명 릴리스 형식·상태 기계, `af skill user put/remove/trust-key`, 블랙박스 guard 28개). 변이 검사 도중 중단. **리뷰 0회** | main 3162774 위로 rebase → 수락 명령 → 리뷰 → 머지 → #178 닫기 |
| `feat/kit-lint-gates` | f5ee6fc | e2fc2c8 | **구현 거의 완료.** 설계(§32.x)·선언 스키마·판정 엔진(diff-check·size-limits·secret-scan)·verify 연결·guard 13개. 전체 clippy 도중 중단. **리뷰 0회** | rebase → 수락 명령 → 리뷰 → 머지 |
| `fix/238-hook-delivery` | 976e789 | e2fc2c8 | **구현 완료.** stop-gate·golden 시험 수정, `spec_elided` 단계(스킬 본문 우선 보존), `status --diagnostics`, run 행 `hook_diagnostics`. 보고: 훅 시험 216 통과/1 skip, `cargo test -p af-cli` 2 실패(기존/부하 의심), 넓은 실행 14 실패(무관 주장, 3건만 확인). **리뷰 1라운드 도중 중단** | rebase → 16건 실패가 main에서도 나는지 확인 → 리뷰 1라운드부터 |
| `feat/agy-host-adapter-b1` | b05d952 | 3162774 | **구현 중.** `Host::Agy`, agy 훅 그룹 등록, 결정 출력, fixture·적합성 행, guard. 마지막 보고 직전에 **시험 실패가 있었다**(내용 미확인). **리뷰 0회** | 수락 명령으로 실패 확인·수정 → 리뷰 → 머지 → P-b2(ACP 런처, `AGY_SPAWN_ENABLED=false` 유지) |

**rebase 주의:** lint·#238 브랜치는 설계 문서 버전 헤더에 각자 `v2.10.32` 항목을 넣었는데 main은 이미 agy 설계로 v2.10.32를 썼다. rebase할 때 다음 번호(v2.10.33, v2.10.34 …)로 바꾸고, 다른 줄은 재정렬하지 않는다. 머지 순서 권장: P2 → #238 → lint → agy P-b1.

각 브랜치의 `docs/handoff/<이름>/PR-DRAFT.md`·`LEDGER.md`에 § 목록, guard 목록, 회귀 원장 처분, 열린 질문이 있다.

## 4. 수락 명령

코어(각 브랜치 체크아웃에서):
```
sh tools/dev-setup.sh            # 처음 한 번
cargo build --release --locked
AF_BIN=$PWD/target/release/af python3 -m pytest -q -p no:cacheprovider tests
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
sh tools/lint-diff.sh --staged   # 커밋마다
```
시간이 오래 걸리면 `sh tools/local-ci.sh rust pytest`. 변이 검사 뒤에는 반드시 `cargo clean -p <crate>` 후 다시 빌드한다(변이 산출물이 남아 거짓 결과를 낸 사례가 있었다).

Desk:
```
cargo test --locked --manifest-path server-rs/Cargo.toml -p af-skills-mcp -p af-skill-bundle -p af-skills-sync
cargo test --locked --manifest-path server-rs/Cargo.toml -p af-desk-server --test skills_sync_e2e --test qa_arm_b_synthetic_verdicts
```
af-desk-server 전체 실행의 기존 실패 9건은 main에서도 실패한다(이번 작업과 무관).

평가 저장소(`desk-qa-summary/rust`):
```
cargo test --locked
DESK_SKILLS_BIN=<desk-skills> QA_SKILL_SRC=<desk>/server-rs/crates/af-skill-bundle/skills/desk/qa-summary/1.0.0 cargo test --locked --test transport -- --ignored
```

## 5. 절대 규칙 (어기면 작업 무효)

- **설계 문서 먼저.** 코어는 `docs/design/agent-flow-v2-design.md`를 먼저 고치고 PR에 § 번호를 적는다. Desk는 ADR·`design/SPEC/CONTRACTS.md`와 다르게 구현해야 하면 멈추고 사람에게 묻는다.
- **회귀 원장.** 코어 작업 전 `references/v1@b421c977/README.md` 절차로 원장을 대조하고 PR에 `원장 #N — 유지|변경(사유)`를 적는다. 유지하는 계약은 v2 `tests/`에 같은 의미의 guard를 먼저 쓴다.
- **시험을 약하게 만들지 않는다.** skip·xfail·기대값 완화 금지. 미실행은 통과가 아니다. 장치를 끄면 실패하지 않는 시험을 쓰지 않는다.
- **리뷰 상한 3라운드**(Desk `REVIEW.md`). 3라운드에도 차단·주요 결함이 남으면 멈추고 설계부터 다시 검토해 사람에게 올린다.
- **CI 금지(2026-12-02 전).** PR 전에 `gh api repos/<owner>/<repo>/actions/workflows --jq '.workflows[].state'`가 전부 `disabled_manually`(또는 워크플로 0개)인지 확인한다.
- **main 병합은 사람 승인 뒤.** 이번 작업은 소유자가 "리뷰 통과 시 main 머지"를 승인했다.
- **비밀·자격 증명.** 로그인 파일·토큰·서명 개인 키를 읽거나 옮기거나 커밋하지 않는다. 평가 저장소의 `desk-qa-summary/oracle/assessment.json`은 열거나 출력하지 않는다(평가 대상 모델에 노출 금지).
- **유료 모델 호출 시험을 쓰지 않는다.** 실측은 소유자 PC에서 소유자가 실행한다.
- **코드 주석 금지**(각 저장소 ADR-0001). **Rust만** 쓴다(소유자 지시).
- **상태 변경은 `af` 동사로만.** `.agent-flow/`·원장 파일을 직접 고치지 않는다.

## 6. agy로 이어받을 때의 주의

- agy는 지금 코어의 `af` 코딩 워커가 아니다(Desk ADR-0002 C-2, 코어 `AGY_SPAWN_ENABLED=false`). **일반 코딩 에이전트로만** 이 저장소들을 고친다. `af start --provider agy`는 거절되는 것이 정상이다.
- Antigravity 약관 §6: 수정하지 않은 agy를 본인 계정으로 쓴다. 자격 증명 파일을 다른 도구로 넘기지 않는다. agy를 도구 없이 텍스트 생성기로 써서 다른 루프를 돌리지 않는다.
- 저장소 `AGENTS.md`(코어·Desk)를 먼저 읽는다. agy 규칙 파일이 따로 있으면 그것보다 저장소 `AGENTS.md`가 우선이다.

## 7. 그다음 (위 브랜치가 머지된 뒤)

1. #178 완료 판정: ADR-0010 §3 단계표와 이슈 완료 기준 대조 후 닫기. 신뢰 키: 개발자 기기에서 `desk-skills key generate`로 만들고 공개 키를 Desk `server-rs/crates/af-skills-sync/trusted_keys.txt`에 넣는다(개인 키는 절대 커밋하지 않음).
2. agy P-b2: ACP 런처(Linux 전용, §8.1 Landlock 집합, `AGY_SPAWN_ENABLED=false`로 머지).
3. #174 실측 절차서(Claude·Codex·agy 세 레인, 코멘트의 재설계 지표: scope 6값 분포, `retention`, 정확한 ID 조회율, 판정 정확도, 잘못된 PASS 0, 압축 뒤 문맥 내 본문 유지율)를 `docs/handoff/174/MEASUREMENT.md`로 작성. 실측은 소유자 PC에서.
