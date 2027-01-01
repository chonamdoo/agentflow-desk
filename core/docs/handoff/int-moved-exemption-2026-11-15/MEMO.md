# int_moved 면제 — 통합 중 사용자 파일이 무기록 `merge` 루프가 되는 결함 (설계 메모, 사용자 결정 대기)

상태(2026-11-15 갱신): 사용자 결정 "고치되 영향 먼저 측정"에 따라 측정 뒤 수정했다(아래 "구현"·"측정 결과"). 처음 판은 재현만 담았다. C1(통합 view의 info/exclude 불일치, `claude/fix-int-observer-exclude`)과는 별개이고 그 수정으로 고쳐지지 않는다.

## 재현 (main fa1211a 바이너리, 실행함)
- 가지 둘이 끝난 `parallel@1` run에서 통합 중 제어기를 `AF_TEST_INTEGRATE_PAUSE=<cut>`로 멈추고 죽인다(test_parallel F8과 같은 장치). 그 뒤 사용자가 int ws에 무시되지 않는 untracked 파일을 둔다.
- 결과: `continue`가 rc 0으로 `{"decision":"merge"}`, `observed.integrate: int_moved`를 되풀이한다. 첫 회는 `evidence.tree` 1건, 그 뒤 0건. status는 running, `run.blocked` 없음.
- 네 cut(`recorded:t1`·`moved:t1`·`recorded:t2`·`moved:t2`) 모두 RED(4 failed, 7 s).

## 원인 (코드로 확인)
1. `continue`의 관측(`managed::observe_tree`)은 `evidence.tree{sha: int ws HEAD, clean: false}`를 기록한다. `recorded:` cut이면 sha = 이전 head(ref가 아직 안 움직임), `moved:` cut이면 sha = 기록된 head(ref는 움직였고 index·worktree는 이전 tree).
2. `State::int_moved(integrating=true)`(`crates/af-core/src/next.rs:2848-2853`)의 면제
   `merged.is_some_and(|m| m > seq) || (merged.is_some() && (sha == *expected || previous == Some(&sha)))`
   는 **clean과 무관하게** 이 관측을 "제어기 자신의 대기 단계"로 보고 Blocked를 내지 않는다 → `integrate_step`이 `merge`.
3. `integrate::run`의 `materialize(previous, expected)`는 `clean(previous)`가 사용자 파일 때문에 false라 거부한다(옳다: 사용자 바이트 불가침). `Ran{int_moved}`를 **기록 없이** 돌려주고 lifecycle은 루프를 끊는다(`lifecycle.rs` `int_moved` → break).
4. 다음 `continue`의 관측은 같은 값이라 `tree_is_new`가 아니고(기록 0), 면제도 같다 → 무한 rc 0.
- 같은 면제 때문에, 통합 노드 안에서 merge가 모두 기록된 뒤(관측 전) int ws에 사용자 파일이 생겨도 같은 모양이 될 수 있다(창은 좁다).

## 왜 관측 하나로는 못 가르나
면제가 지키려는 정당한 대기 상태 P2(`moved:` cut, 사용자 파일 없음)의 관측도 `sha == expected, clean == false`다(index가 이전 tree이므로). 지금의 `evidence.tree`로는 "index가 아직 이전 tree"와 "사용자 바이트가 있다"가 구별되지 않는다. 그래서 면제를 clean으로 좁히려면 관측자가 P2를 다르게 기술해야 한다.

## 제안 (두 곳, 원장 형식 불변)
1. **관측자(af-cli `managed::observe_tree`)**: 통합 노드 안에서 HEAD == 기록된 head이고 int ws(index·worktree·무시되지 않은 untracked)가 **이전 head의 tree와 정확히 같으면**, 그 관측을 내용이 속한 commit으로 기술한다: `{sha: previous, clean: true, tree_hash: previous^{tree}, diff: base..previous}`. 내용에 대한 사실 그대로이고 필드·타입은 그대로다.
2. **Decision(`af-core` `State::int_moved`)**: 면제를 `merged.is_some_and(|m| m > seq) || (merged.is_some() && clean && previous == Some(&sha))`로 좁힌다. 즉 dirty 관측은 통합 중이어도 대기 단계가 아니다 → `blocked(int_moved)`(재평가형, 복구 `git`·`continue`). 사용자가 파일을 치우면 다음 관측은 P2(=previous, clean) 또는 recorded head clean이고 통합이 이어진다.
- 결과 기대(RED 시험이 고정): 기록된 `blocked(int_moved)`, 파일 그대로, 치우면 `done`, 가지마다 merge 1회.
- 대안(채택 안 함): (a) integrate가 거부 시 `integration.conflict`를 남김 — 이미 merge된 task를 재작업으로 보내 의미가 틀린다. (b) lifecycle이 `run.blocked`를 직접 씀 — `next()` Decision 열과 어긋나 replay가 깨진다. (c) 새 레코드 종류 — 형식 변경이고 옛 kit이 읽지 못한다.

## replay 영향 (사용자 결정이 필요한 이유)
- 원장 형식·레코드 종류는 그대로다. 그러나 `next()`가 바뀌므로, **옛 원장 중 통합 노드 안에 `evidence.tree{clean: false, sha ∈ {chain 끝, 그 앞}}`이 있는 것**은 새 kit의 `af replay`에서 그 지점의 Decision이 `merge`(또는 `wait(spec_delta_pending)`) → `blocked(int_moved)`로 달라진다. replay 판정 `Diverged`는 기록된 `run.blocked` 행(`checked`)과 `edge.taken`(`edges`)만 재계산값과 대조한다(`crates/af-core/src/replay.rs:134-191`; 보고서 필드는 `Report`, replay.rs:74-87). 그 지점에는 `run.blocked`가 없으므로 판정은 `Reproduced`로 남고 `checked`·`edges`는 변하지 않는다(측정: 아래 표 18개 모두). **그러나 "중간 행만 달라진다"는 정확하지 않다**: 이 결함으로 멈춘 **미종결** 원장(결함 상태에서 멈춰 `run.done`이 없는 것)은 **마지막 Decision(`final`)도** `blocked(int_moved)`로 바뀐다 — 뒤에 clean 관측이 없어 달라진 행이 마지막 행까지 이어지기 때문이다. 옛 `final`은 8개가 `merge`, SPEC 편집+사용자 파일 원장 1개는 `wait(spec_delta_pending)`이다(그래서 "모두 merge → blocked"가 아니다). 측정: 미종결 RED 원장 9개(사용자 파일 4·추적 파일 수정 4·SPEC+사용자 파일 1) 모두 `final` 달라짐(`merge → blocked(int_moved)` 8·`wait(spec_delta_pending) → blocked(int_moved)` 1), 종결된 원장 9개(F8 4·P2 2·partial_integration 2·정상 f1 1)는 `final` 동일. 종결된 원장은 달라진 행이 중간 행에서 끝난다.
- 해당하는 것: F8 같은 "CAS 뒤·checkout 전 사망 후 재개" 원장(사용자 파일이 없어도 P2 관측이 옛 형태로 기록돼 있다), 그리고 이 결함으로 멈춘 원장.
- 해당 안 하는 것: `integration.merged`가 없는 모든 run(core-stage1·figure-out@1·bugfix@1 등), 정상 통합(관측이 끝에 clean으로 한 번)만 있는 fan-out run.
- **Decision 행이 바뀌면 decisions digest가 바뀐다.** `decisions_digest`는 `{rows, checked, edges, final}`의 정규 JSON sha256이다(replay.rs:96-115). 그래서 **옛 kit이 만든 export**에 새 kit으로 `af replay --export`를 하면 verdict는 `Reproduced`이지만 매니페스트에 적힌 옛 digest와 새로 계산한 digest가 달라 `export_match=false`이고 **rc 1**이다(`crates/af-cli/src/export.rs:969-982`: `matches = digest == expected`, `Verdict::Reproduced if matches => 0`, 그 밖은 1 — 출력은 `value["export_match"] = matches`, 986행). 측정: 달라진 행이 있는 14개 원장 모두 옛 kit rc 0·`export_match=true`, 새 kit rc 1·`export_match=false`(아래 표). 행이 같은 원장(`recorded:` cut·정상 done 등 4개)은 digest가 같아 rc 0이다. 즉 "replay 영향"은 verdict가 아니라 **기존 export의 검증 결과(rc)**에 나타난다.
- 실행 중 run은 `kit_version` 비교로 보호되지 **않는다**: 옛·새 kit이 모두 `2.0.0-alpha.0`이라 `continue`의 `pinned != VERSION` 검사(`crates/af-cli/src/lifecycle.rs:851`, rc 2)는 통과한다. 실제 이유는 둘이다. (1) 설치 바이너리 검증·relay: `af`가 origin(예: 방금 빌드한 바이너리)에서 불리면 `af_install::relay`(`crates/af-install/src/lib.rs:146-190`)가 leader의 `kit.json`을 읽고 기록된 설치 바이너리를 `launcher::verify_binary`(`launcher.rs:43-65`: 일반 파일, 소유자, group/other 쓰기 비트 없음, 바이트 sha256 == `binary.sha256`)로 확인한 뒤 **그 설치 바이너리로 exec**한다(`Relay::Exec`, lib.rs:188; 설치 바이너리를 직접 부르면 `Relay::Here`, lib.rs:159-160). 새로 빌드한 바이너리가 설치된 kit을 대신하지 않는다. (2) 설치 거부: 설치 바이너리를 바꾸는 `af install`은 lease를 잡고 `active::runs`로 run들을 판정해 `r.active()`(원장 꼬리가 `run.done`·`run.aborted`가 아니면 active, `crates/af-install/src/active.rs:102-114`)인 run이 하나라도 있으면 "active run … let it finish or `af abort` first"로 **아무것도 쓰지 않고 거부**한다(`crates/af-install/src/install.rs:1252-1272`). 그래서 실행 중 run의 kit은 그 run이 끝나거나 abort되기 전에는 바뀌지 않는다. 남는 영향은 replay·export 검증뿐이다.
- **세는 방법**: (1) 사전 선별(과포괄 후보 선택 — 확정이 아니다) — `python3 -I scan_ledgers.py <common git dir> …`가 각 `<common>/agent-flow/runs/*/ledger.jsonl`에서 후보 관측의 seq를 출력한다(읽기 전용, 내용 미출력). 이 출력은 후보를 넉넉히 고르는 것이다: 활성 노드가 통합 노드인지는 보지 않아 실제로는 영향이 없는 원장도 들 수 있고, **확정은 (2)의 replay 비교**다(이 18개에서는 후보 14개와 달라진 14개가 일치했다). 스캔은 fan-out 진입을 **노드 종류가 아니라 노드 이름 `fan_out`**으로 찾는다(원장에는 노드 종류가 없다 — 그래프는 고정된 id@version에서 다시 만든다. 내장 fan-out 구성 둘 `parallel@1`·`orchestrate@1`이 모두 그 노드를 `fan_out`이라 부른다; 이름이 다른 구성은 스캔에 안 잡힌다). 후보 판정의 int chain은 `State::int_chain`(`crates/af-core/src/next.rs:2784-2829`)을 그대로 따른다: 첫 fan_out 진입 seq(**`node.entered`뿐 아니라 `edge.taken`의 `to_path`로 진입한다**, `interp.rs` ~1778), 그 앞 마지막 `evidence.tree`, 없으면 `ws.allocated{integration}.base_oid`, 이어서 `integration.merged`와 묶인 `evidence.findings`. (옛 판은 `node.entered`만 봐서 `base`가 비었고 `recorded:t1`에서 이전 head의 관측(seq 54)을 놓쳤다. 그 관측 하나만 있는 원장은 `-`로 빠진다: 시험 원장 59b7을 54행에서 자른 것은 옛 스캔 `-`, 새 스캔 `54`.) 시험 원장으로 확인: 이 결함의 RED 원장 4개는 모두 후보, 정상 done fan-out 원장(f1)은 `-`. (2) 확정 — 후보 run을 옛 kit과 새 kit으로 비교한다: `python3 -I replay_compare.py --old <옛 af> --new <새 af> --list <원장 경로 목록>`가 원장 바이트만 archive로 감싸 두 바이너리의 `af replay --export`를 돌려 달라진 Decision 행 수, `final`·`checked`·`edges` 동일 여부, digest·`export_match`·rc를 출력한다(어느 쪽이든 보고서를 못 내거나, 옛 kit의 첫 탐침에 `decisions_sha256`이 없거나, verdict가 `unverifiable`이면 `state: error`·rc 1). 두 스크립트가 찍는 원장 유래 값은 모양을 검증한다: `run`·디렉터리 이름은 UUID 모양일 때만, seq는 정수만(아니면 null/생략).
- 완화 선택지(사용자 결정): (i) 그대로 받아들인다(옛 F8형 원장의 replay가 그 지점에서 달라짐을 문서화). (ii) 면제 축소를 `run.created.kit_version` 이상 run에만 적용(kit 판별 분기 — Decision 함수에 버전 조건이 들어간다). (iii) 고치지 않고 status 안내만 한다(루프는 남는다). (ii)는 `kit_version`으로 가르는 방식인데 현재 두 kit이 같은 버전 문자열(`2.0.0-alpha.0`)이라 버전을 올리지 않으면 가르지 못한다.

## 지켜야 할 제약 (Codex 검토 반영)
- **출력 Decision만 바꾸거나 `run.blocked`만 더하는 고침은 안 된다.** lifecycle은 통합 결과 `int_moved`를 Decision 입력으로 남기지 않고(`crates/af-cli/src/lifecycle.rs` 통합 분기, `int_moved`면 break), `run.blocked`는 `next()`의 Decision이 이미 Blocked일 때만 쓴다(`lifecycle.rs` ~1731, `af_core::next::needs_blocked_record`). replay는 기록된 `run.blocked` 행을 그 직전 레코드까지의 재계산 Decision과 대조한다(`replay.rs:134-191`). 그래서 `next()`가 Blocked를 내지 않는 지점에 `run.blocked`를 쓰면 그 원장은 `Diverged`가 된다. 차단은 `next()`가 원장 사실에서 계산해야 한다 — 위 제안이 관측자와 `next()` 둘 다 바꾸는 이유다.
- 임의 진단 레코드(예: 매번 `evidence.tree`)를 더해 "무기록"만 피하는 고침도 안 된다. 진행 증거는 `integration.merged`·`integration.conflict`, 아니면 기록된 차단이다.

## 함께 결정할 것: 무시된(ignored) 경로를 통합이 덮어써도 되는가
C1 PR(`claude/fix-int-observer-exclude`)은 `info/exclude`로만 무시되는 경로를 `.gitignore` 경로와 같은 **현행** 규칙에 맞추는 데서 멈췄다. 그 현행 규칙 자체에 두 관점이 있다.
- 관점 A(현행 유지): git ≥2.35의 `read-tree -m -u`는 무시된 untracked 파일을 expendable로 보고 덮는다(2.43에서 직접 확인; main의 fan-out 통합에서 `.gitignore` 경로는 이미 덮인다). 통합 workspace는 제어기 소유이고, 무시 규칙은 저장소가 "버려도 되는 산출물"이라고 선언한 것이다. "사용자 바이트 불가침"은 무시되지 않은 untracked에 대해 지금 성립한다(clean 검사 + read-tree 거부).
- 관점 B(Codex 검토): ignored는 덮어쓰기 허가가 아니다. new tree가 그 경로를 추적하면 기존 바이트를 보존하고, checkout 거부를 기록된 차단으로 끝내야 한다. host 등록 사본(`.codex/hooks.json` 등)·`worktree_setup.copy` 사본(예: `local.properties`)은 ignored지만 버려도 되는 파일이 아니다.
- 근거로 쓸 현행 불일치: 단일 task managed 수집 경로(`managed.rs` ~1216)의 `IntegrationTree::additions_absent`(`managed.rs:2083`)는 후보가 더하는 경로에 무엇이든(무시된 파일 포함) 있으면 적용을 거부한다("nothing overwritten") — 관점 B의 동작이다. fan-out 통합(`integrate::run`의 `read-tree -m -u`)은 관점 A다. 같은 제품 안에서 두 경로의 규칙이 다르다.
- 관점 B를 택하면: fan-out 통합도 `additions_absent`와 같은 사전 검사를 하고, 거부를 **기록된** 차단으로 끝내야 한다. 그런데 그 차단은 위 무기록 루프와 같은 제약(`next()`가 원장 사실로 Blocked를 계산)을 받는다 — 그래서 이 메모의 결함과 함께 결정하는 것이 맞다.

## 구현 (제안과 다른 점 포함)
- `af-core` `State::int_moved`: 면제를 `merged.is_some_and(|m| m > seq) || (merged.is_some() && clean && previous == Some(&sha))`로 축소(제안 그대로). 단위 시험 `a_dirty_observation_during_integration_is_int_moved_a_clean_previous_head_is_not`(옛 식에서 실패 확인).
- `af-cli` `managed::observe_tree`: fan-out run에서 merge가 기록됐고 HEAD = chain 끝, ws가 HEAD에 dirty이면서 이전 head의 tree와 정확히 같으면 `evidence(previous)`(clean)로 기록(제안 그대로).
- **제안에 없던 셋째 조각**: `IntegrationTree::spec_overlay_base`가 HEAD = chain 끝일 때 이전 head도 base로 본다. 제안 둘만으로는 `test_spec_revision_fanout.py::test_rv_after_partial_integration_…[moved:t1-False]`가 실패했다(ref는 움직였고 checkout 전, host가 int ws에서 SPEC을 편집한 상태 = 이전 tree + SPEC 편집 → dirty로 기록되어 축소된 면제가 막음). 확장 뒤 그 상태는 `{sha: previous, clean: true, spec_overlay: true}` — ref가 아직 안 움직인 경우(P1)가 이미 내는 모양과 같다. SPEC 편집 옆에 사용자 파일이 있으면 `differs_only_at`이 거부해 dirty로 남고 막힌다. 제어기 SPEC commit의 CAS 뒤 index 전 상태도 같은 경로로 덮인다.
- 원장 형식·레코드 종류·lifecycle 불변. `next()` 밖에서 Decision이나 `run.blocked`를 만들지 않는다.
- 변이 가드(tests/test_int_moved_exemption.py): 고침의 세 조각이 각각 떨어져 나가는 변이를 따로 잡는다. (a) `moved:t1/t2` 뒤 아무것도 안 바꾸면 기록된 관측은 `{sha: 이전 head, clean: true}`이고 `spec_overlay`가 없으며 `tree_hash`는 `<이전>^{tree}`다(`moved:t1`에서는 같은 관측이 fan-out 전에 이미 기록돼 있어 새 행이 없을 수 있다 — 그 경우 옛 행을 본다). (b) 추적 파일 수정(`README.md`)은 4개 cut 모두 기록된 `blocked(int_moved)`이고 수정이 남으며 되돌리면 `done`. (c) SPEC 편집 + 무시되지 않은 사용자 파일은 `blocked(int_moved)`(overlay가 사용자 파일을 덮지 않음), 파일을 치우면 `wait(spec_delta_pending)`. 변이 결과: observe_tree P2 블록만 제거 → (a) 2개만 RED(나머지 통과: SPEC overlay 확장이 같은 상태를 `spec_overlay: true`인 clean으로 덮기 때문); af-core 축소만 되돌림 → 기존 RED 4 + (b) 4 + (c) 1 = 9 RED, (a) 통과; managed.rs 변경 전부 되돌림 → `moved:` cut 쪽(RED 2·(a) 2·(b) 2·(c) 1)과 test_parallel F8 `moved:t1/t2`, partial_integration `[moved:t1-False]` RED.

## 측정 결과 (실행함)
- 실제 원장(조정 세션 기계, 95개: 3b-on 60·m1 24·m1-repro 6·pilot-on 5): `scan_ledgers.py`(옛 판으로 측정; 새 판 재측정은 조정 세션이 한다 — `integration.merged`가 0건이면 후보 계산에 들어가지 않으므로 결과는 같을 것이나 이 세션에서 다시 돌리지 않았다) 후보 0 — 모두 core-stage1이라 `integration.merged` 0건. 알려진 실제 원장의 replay 영향 0.
- 시험 원장(옛 main 바이너리 fa1211a로 생성: `pytest tests/test_parallel.py -k f8`, `tests/test_int_moved_exemption.py` 전체(RED 원장 4 + 가드 7), `tests/test_spec_revision_fanout.py -k partial_integration`, 정상 done 비교용 `-k f1_two`; 새 kit = 이 브랜치의 musl release 빌드). 18개 원장, `replay_compare.py`(옛 digest를 매니페스트에 적은 export 모양으로 두 kit에 `af replay --export`; Decision **전체 객체**(세부 필드 포함)의 동등으로 비교하고 이름은 `changes`를 찍을 때만 쓴다 — 처음 판은 종류·이유 이름으로 줄인 뒤 비교해 세부 필드만 바뀐 행을 놓칠 수 있었다. 고친 스크립트로 같은 원장 18개를 다시 돌렸고 수치는 그대로다: 이름은 같고 세부만 다른 행은 없다). 요약: verdict 18개 모두 `reproduced`/`reproduced`; `checked`·`edges` 18개 모두 동일; 행 수 동일; Decision 행이 달라진 원장 14개(달라진 행 합계 21, 종류는 `merge → blocked(int_moved)` 19·`wait(spec_delta_pending) → blocked(int_moved)` 2); `final`이 달라진 것 9개 = 미종결 RED 원장 전부(`merge → blocked(int_moved)` 8, `wait(spec_delta_pending) → blocked(int_moved)` 1 — SPEC+사용자 파일 원장); 달라진 14개는 새 kit에서 `export_match=false`·rc 1(옛 kit은 rc 0·true). `scan_ledgers.py`의 후보 14개와 달라진 14개가 정확히 일치한다. 열: 원장 | verdict 옛/새 | 행 수 | 달라진 행 | 변화 | final | checked | edges | rc 옛/새 (export_match 옛/새).

| 원장 | verdict | 행 | 달라진 행 | 변화 | final | checked | edges | rc (export_match) |
|---|---|---|---|---|---|---|---|---|
| F8 recorded:t1 | reproduced/reproduced | 88 | 0 | - | = | = | = | 0/0 (true/true) |
| F8 moved:t1 | reproduced/reproduced | 88 | 1 | merge -> blocked(int_moved) x1 | = | = | = | 0/1 (true/false) |
| F8 recorded:t2 | reproduced/reproduced | 88 | 0 | - | = | = | = | 0/0 (true/true) |
| F8 moved:t2 | reproduced/reproduced | 88 | 1 | merge -> blocked(int_moved) x1 | = | = | = | 0/1 (true/false) |
| (a) P2 moved:t1 | reproduced/reproduced | 88 | 1 | merge -> blocked(int_moved) x1 | = | = | = | 0/1 (true/false) |
| (a) P2 moved:t2 | reproduced/reproduced | 88 | 1 | merge -> blocked(int_moved) x1 | = | = | = | 0/1 (true/false) |
| (b) tracked recorded:t1 | reproduced/reproduced | 55 | 2 | merge -> blocked(int_moved) x2 | DIFF | = | = | 0/1 (true/false) |
| (b) tracked moved:t1 | reproduced/reproduced | 54 | 1 | merge -> blocked(int_moved) x1 | DIFF | = | = | 0/1 (true/false) |
| (b) tracked recorded:t2 | reproduced/reproduced | 56 | 2 | merge -> blocked(int_moved) x2 | DIFF | = | = | 0/1 (true/false) |
| (b) tracked moved:t2 | reproduced/reproduced | 55 | 1 | merge -> blocked(int_moved) x1 | DIFF | = | = | 0/1 (true/false) |
| (c) SPEC+user file moved:t1 | reproduced/reproduced | 55 | 2 | merge -> blocked(int_moved) x1; wait(spec_delta_pending) -> blocked(int_moved) x1 | DIFF (wait -> blocked) | = | = | 0/1 (true/false) |
| RED user file recorded:t1 | reproduced/reproduced | 55 | 2 | merge -> blocked(int_moved) x2 | DIFF | = | = | 0/1 (true/false) |
| RED user file moved:t1 | reproduced/reproduced | 54 | 1 | merge -> blocked(int_moved) x1 | DIFF | = | = | 0/1 (true/false) |
| RED user file recorded:t2 | reproduced/reproduced | 56 | 2 | merge -> blocked(int_moved) x2 | DIFF | = | = | 0/1 (true/false) |
| RED user file moved:t2 | reproduced/reproduced | 55 | 1 | merge -> blocked(int_moved) x1 | DIFF | = | = | 0/1 (true/false) |
| partial_integration[moved:t1-False] | reproduced/reproduced | 120 | 3 | merge -> blocked(int_moved) x2; wait(spec_delta_pending) -> blocked(int_moved) x1 | = | = | = | 0/1 (true/false) |
| partial_integration[recorded:t1-True] | reproduced/reproduced | 120 | 0 | - | = | = | = | 0/0 (true/true) |
| f1 (normal done) | reproduced/reproduced | 87 | 0 | - | = | = | = | 0/0 (true/true) |

## 하지 않은 것
- 원장 형식 변경, GitHub CI, Mac·Seatbelt, 실제 사용자 원장의 replay 비교(후보 0이라 불필요).
