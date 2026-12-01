# PR 초안 — 설계: 관리형 사용자 계층 스킬 (설계 v2.10.31, 코드 없음)

이 파일은 초안이다. PR은 열지 않았다(푸시도 없음). 열기 전 `AGENTS.md` 절대 규칙: `gh api repos/chonamdoo/agentflow-core/actions/workflows --jq '.workflows[].state'`의 결과가 전부 `disabled_manually`인지 확인하고, 아니면 PR을 열지 않고 사람에게 묻는다(2026-12-02 전).

## 제목

`docs(design): 사용자 계층 managed 스킬 — 서명 검증·기계 등급 동사·가림 규칙 (v2.10.31, §32.x feat/178-managed-user-skills)`

## 변경한 설계 §번호

`docs/design/agent-flow-v2-design.md` 한 파일, 다른 줄은 건드리지 않았다(줄 reflow 없음).

| § | 위치 | 변경 |
|---|---|---|
| 헤더(상태) | 4행 | v2.10.31 항목 추가(직전 v2.10.30·v2.10.29 이하 이력 보존) |
| §4.3 INV-8 | 185행 | run 사이 공유 입력 열거에 **사용자 계층 스킬**(`skills/<name>/`·`skills-managed.json`·`skills-trust.json`) 추가 — `start`가 pin·복사하고 이후 변경은 그 run의 Decision 입력이 아니다 |
| §6 동사 표 | 251행(신규 행) | `skill user put|remove|trust-key` 기계 등급 행 |
| §11 R14 | 636행 | `user` tier 출처 `placement|managed`, 우선순위 문장에 managed는 `shadowable`과 무관하게 선언 이름을 못 가린다(W-S9) |
| §13 공급망 | 653행 | 새 실행 파일 없음 — 서명 검증은 `af` 안의 순수 함수(등급 (i)) |
| §15 | 714행 | 기계 등급 스킬 동사는 install lease·활성 run 판정 밖 |
| §16 | 722행 | "실시간 공유 root 금지"와의 관계 명시(스냅숏이므로 위반 아님), host plugin 아님 |
| §31 | 1407–1415행(9행) | `178-managed-user-skills` 잠정 결정점 9건 |
| §32.x `feat/1b-skill-apply`의 `user` tier | 2272행 | pin `origin: managed` 연결 문장 |
| §32.x `feat/178-managed-user-skills`(신규) | 2625–2653행 | 15항: 출처·기록(`pending`·`removing`·`lost`), 신뢰 키, 서명 봉투·정규 바이트(3-1~3-9), `put`(중단 수렴), `remove`, 기계 등급·잠금, 주체 규칙, 가림 규칙, pin·표시, INV-8·§16, 네트워크, 실행 등급·의존성, host 사본, guard 계획, 원장·결정점·넘긴 것 |

경고 코드 신규: **W-S9**(managed 사본이 팀 선언 이름과 겹쳐 무시됨), **W-S10**(`reason: tree_mismatch|untrusted_signer|record_unreadable`). 둘 다 설계·코드에서 미사용을 확인했다.

## 요약

근거는 `agentflow-desk` ADR-0010 §2.3–§2.6(accepted 2026-12-01, 이슈 `chonamdoo/agentflow-desk#178`)이다. Desk가 서명된 릴리스를 코어 사용자 계층에 넣을 수 있게, 새 원천 종류 없이 기존 `<state root>/skills/<name>/`에 출처 `managed`와 기계 등급 동사를 더한다.

- 새 동사: `af skill user put <name> --from <dir> --signature <file>` · `remove <name>` · `trust-key add|remove|list`. `put`은 상태 루트 잠금 아래 원자 교체이고 `safe_tree`·manifest 스키마·V24·동반 파일 예산을 확인한 뒤, 코어가 직접 Ed25519 서명을 신뢰 키로 검증한다. 저장소 범위가 아니며 install lease가 없고 활성 run을 기다리거나 거부하지 않는다 — run은 `start`에서 번들에 복사한 바이트를 쓴다(INV-8).
- 주체: `put`·`remove`의 주체 검사는 `Human`과 `Ci`를 통과시키고(`Harness`는 `derive()`가 내지 않는다) `Worker`를 거부한다; `put`의 서명 검사는 모든 주체에 적용된다(사람 전용 규칙의 **유일한 열거 예외**, 근거·한계 §32.x 7); `trust-key add|remove`는 기존 규칙 그대로 사람만.
- 가림: 팀 선언 이름은 항상 팀이 이긴다(managed 사본은 V23이 아니라 무시 + W-S9). 미선언 kit 이름을 managed가 대체하면 기존 규칙대로 `eval_status: custom`이고 status·records에 드러난다.
- pin: `source{kind: user, path, origin: managed, release, digest(af-skill-tree/1), signer}`.
- 불변: 코어는 아무것도 가져오지 않는다(기본 원격 URL 없음, `start` 네트워크 0). 새 실행 파일 없음. 새 ledger 레코드 타입·lifecycle 면제·사전 차단 규칙 없음. 의존성은 추가하지 않는다 — 검증 crate는 `ed25519-compact =2.6.1`(`default-features = false`)이 `deny.toml`을 통과한다(`ed25519-dalek`은 BSD-3-Clause라 허용 목록 밖).
- 중단 수렴(검토 1·2라운드 해소 — 모든 쓰기 verb가 잠금 직후 `pending`을 롤포워드·정리하므로 연속 중단도 수렴): `put`은 `pending`을 먼저 기록하고 교체 뒤 올린다 — 어느 지점에서 죽어도 같은 verb 재실행이나 아무 일 없이 수렴하고 팀 선언 이름이 V23에 걸리지 않는다. pristine managed는 서명자와 무관하다(`trust-key remove` 뒤에도 `remove` 가능). 서명 정규 바이트는 3-1~3-9로 확정했다(봉투 64 KiB 상한이 정하는 파일 수 한도: 최대 616개·path 30자 기준 약 498개, 단 동반 텍스트 64개 한도가 더 좁다).
- guard 계획은 §32.x 14(`tests/test_skill_user.py` 28건 + unit). 구현은 이 PR 밖이고 설계 병합 뒤 별도 PR이다.

## 회귀 원장 (`LEDGER.md` 참조)

원장 #4 — 유지
원장 #15 — 유지
원장 #64 — 유지(원장이 인용하는 v1 guard는 kit metadata 절만 시험 — 서비스 입력 fail-closed 절은 신규 guard만)
원장 #87 — 유지(유추: 복구 명령 목록에 `skill user *`는 없음)
원장 #89 — 유지(의미 이관: 풀 수 없는 표지 없음)
원장 #100 — 유지
원장 #101 — 유지
원장 #109 — 유지
원장 #112 — 유지(유추: 잠금 경합만 bounded 대기)
원장 #124 — 유지
원장 #125 — 유지
원장 #152 — 유지(worker 쓰기 불가·linked worktree 무기록 부분만)
원장 #157 — 유지
원장 #161 — 유지
원장 #164 — 유지
원장 #166 — 유지
원장 #222 — 유지(새 거부·새 CLI는 ADR-0010 소유자 결정에 속함; 사전 차단 규칙·lifecycle 면제 불변)
원장 #224 — 유지
원장 #354 — 유지

변경 항목 없음(설계 §18 표 수정 없음). 항목별 v1 guard(`guards-index.md` 원문)와 v2 guard 이름은 `LEDGER.md`.

## 수락 확인(문서 PR)

- `sh tools/lint-diff.sh --staged`(변경분만 안티패턴·주석 린트) — 커밋 전 실행 결과를 PR 본문에 붙인다.
- 줄 단위 변경 범위: 위 표의 줄 외에 diff 없음(`git diff -U0`의 hunk 목록).
- 구현 PR은 §32.x 14의 guard를 RED로 먼저 쓴다(`AGENTS.md`: 유지하는 계약은 원문 guard 의미를 읽고 v2 `tests/`에 먼저).

## 열린 질문 (사람이 정할 것 — §31 잠정값 8건과 대응)

1. **번호 충돌.** 브랜치·이슈 번호 `178`은 agentflow-desk#178이다. Core `#178`은 이미 §37(훅·지시 전달 진단) 이슈다. 코어 쪽 추적 이슈/에픽 번호를 정해 주면 헤더·브랜치 이름을 맞춘다.
2. **사람의 서명 없는 `put`.** ADR-0010 §2.5 3은 "사람 주체는 언제나 허용"이다. 이 초안은 `managed`가 "신뢰 키로 서명된 바이트"를 뜻하도록 모든 주체에 서명을 요구하고 사람의 서명 없는 설치는 손 배치로 둔다(§31 1행). 사람의 서명 없는 `put`을 허용하려면 managed 표시의 의미를 바꿔야 한다.
3. **worker 범위.** ADR은 worker를 말하지 않는다. 이 초안은 run·role·start 범위(cgroup 분류)의 `skill user` verb를 전부 거부한다(INV-3의 정신, env 위조 불가). ADR이 worker의 `put`을 허용하려는 뜻이었는지 확인이 필요하다.
4. **비사람 `remove`의 서명.** `remove`는 서명 없이 managed·무편집 항목만 지운다(§31 2행). 서명된 철회 봉투를 요구할지는 Desk 채널 설계(P0c)와 함께 정한다.
5. **정규 바이트(검토 1라운드에서 결정됨 — Desk P0c가 같은 정의를 구현해야 한다).** §32.x 3-1~3-9: 서명 메시지 `af-skill-release/1\n` + compact JSON `["<name>","<version>",[["<path>","<sha256>",<size>],…]]`, name `[a-z0-9-]`·version `MAJOR.MINOR.PATCH`·path `[A-Za-z0-9._/-]`(이스케이프 없음), files 정렬·중복 없음(코어는 다시 정렬하지 않음), 엄격한 Ed25519, 봉투 정확한 키 집합, key id = sha256(공개 키)의 앞 16 hex, 신뢰 키 파일 `af-skill-key/1 ed25519 <64 hex>\n`. 봉투 64 KiB 상한의 파일 수 한도는 최대 616개(path 30자·size 5자리 기준 약 498개)로 `safe_tree`의 2,000개보다 좁지만, 동반 텍스트 64개 한도가 더 좁아 실제로 묶는 쪽은 그것이다. ADR-0010 §2.1·§2.3의 서명 대상(릴리스 매니페스트)에 이 바이트 정의를 반영해야 한다. 코어는 서명·키 생성 동사를 갖지 않는다.
6. **`start`의 새 거절 사유.** `start`가 user tier를 읽을 때 `skills.lock`을 공유로 쥔다(대기 ≤ 5 s, 초과 rc 2 재시도 안내; §31 5행). ADR의 "원자 교체"만으로는 `start`가 파일을 여러 번 열어 SKILL.md와 동반 파일이 서로 다른 릴리스에서 올 수 있어서 더했다. #222에 따라 새 거부이므로 승인이 필요하다.
7. **신뢰 키 철회의 효과.** 철회된 키의 managed 항목은 손 배치로 강등되지 않고 다음 `start`부터 제외 + W-S10이다(디렉터리는 남는다; §31 4행). 강등 또는 즉시 삭제가 대안이다.
8. **pin의 `path` 필드.** ADR §2.5 1은 `source{kind, origin, release, digest, signer}`이고 기존 `placement` pin에는 `path`가 있다. 이 초안은 `path`를 유지한다(해석기가 쓰는 필드). 제거하려면 pin 소비 코드를 같이 바꿔야 한다.
9. **host export 사본.** `put|remove`는 `af skill apply`가 만든 host 사본을 갱신하지 않는다(§31 7행; 주입은 번들 바이트라 무영향). 갱신하려면 install lease·leader 범위가 필요해 "저장소 범위 아님"과 충돌한다.
10. **재주입(rollback) 방어.** 코어는 버전 단조를 강제하지 않는다(ADR §2.1이 롤백을 허용). 사람이 아닌 주체가 옛 서명 릴리스를 다시 `put`하는 것은 Desk의 채널 revision 검사가 막아야 하고 코어는 철회 목록을 모른다(§32.x 15 넘긴 것).
11. **의존성 검증.** `cargo-deny`가 이 환경에 없어 crates.io 메타데이터로만 판정했다(`[추정]`). 구현 PR이 `cargo deny check`·musl 정적 빌드·`tests/test_package.py`로 확인해야 한다.
12. **신규 비활성화 스위치.** Desk M0 `CONTRACTS.md` §13의 30개 열거를 늘리지 않기 위해 새 `AF_TEST_DISABLE` 장치를 만들지 않았다. 구현 중 필요해지면 멈추고 묻는다.
13. **출처 불명(`lost`) 사본·V23과 INV-9 — 소유자가 검토자 권고를 수용해 결정됨.** 손으로 두거나 고친 user tier 사본의 V23은 의도된 genesis 전 `start` 거부이고 user tier는 INV-9가 열거한 경로 밖이다(§32.x 1). V23 메시지는 출구("edit/remove `<state root>/skills/<name>`, or `shadowable: true`")를 적고, 사람의 `remove`도 손 편집된 디렉터리를 지우지 않는다(#106·#157). 기록 손상 뒤 `lost` 이름은 V23 없이 제외/placement + W-S10이며 같은 바이트의 `put`(입양) 또는 사람의 `remove`로 치운다.
14. **보조 문서.** `docs/design/proposals/skill-sources.md`의 W-S 표(§16.3)에 W-S9·W-S10 행을 미러링할지(정본은 설계 본문이므로 이 PR에서는 건드리지 않았다). Desk `CONTRACTS.md` §5.3·§7.6 개정은 agentflow-desk 쪽 PR이다.

🤖 Generated with [Claude Code](https://claude.com/claude-code)

https://claude.ai/code/session_01MG1HeAbQ6ZjXTxQ7Kz33Sn
