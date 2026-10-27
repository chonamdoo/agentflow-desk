## 1. 핵심 판정

- §6의 "새 병렬 실행 기본값을 clone으로 할지"는 기본값 하나를 바꾸는 문제가 아닙니다. 현재 신뢰 모델이 linked worktree와 공유 git common dir에 기대고 있어서, clone으로 바꾸면 신뢰 모델을 새로 짜야 합니다. 이슈는 이 비용을 적지 않았습니다.
- §3·§6의 cleanup 요구는 대부분 이미 구현돼 있습니다. 실제로 비어 있는 곳은 따로 있습니다. 수동 `worktree remove`에서 ignored 파일이 지워지는 문제, 세션 binding·team worker의 생존 여부를 보지 않는 문제입니다.
- §8의 #467 증상은 주석 정책보다 OMP adapter가 PostToolUse 결과를 오류로 바꿔 끼우는 데서 생깁니다. 3번(hook 제거)만으로는 같은 종류의 결함이 남습니다. 가장 나은 순서는 OMP 결과 매핑 수정 → diff 범위의 phase 검사로 이동 → 측정 후 제거 판단입니다.

## 2. Findings

| # | 심각도 | 위치 | 이슈의 주장 | 반박 근거 | 대안 |
|---|---|---|---|---|---|
| F1 | critical | §1 후보, §6 표 "독립 clone" | clone은 Git metadata까지 분리하고 여러 CLI에 쉽게 적용된다. 기본값 후보다 | 아래 경로가 모두 linked worktree를 전제합니다. ① `verify_linked_worktree`가 clone을 명시적으로 거부 (`core/worktree_isolation.py:1259-1260`) ② leader를 common dir의 부모로 추론하므로 clone에서는 `None`이 되고 tripwire가 꺼짐 (`worktree_isolation.py:1860-1874`) ③ 설치 루트 규칙 1은 "leader의 git dir은 워커가 쓸 수 없다"를 근거로 삼음. clone에서는 워커가 쓴 `kit.json`이 무결성 기준선이 됨 (`core/hook_integrity.py:173-176`) ④ host boundary는 `git worktree list`로 현황을 보므로 clone이 보호 대상에서 빠짐 (`core/host_write_boundary.py:1095`) ⑤ adopt는 등록된 worktree만 받음 (`core/worktrees.py:481-505`) ⑥ run state·lease·binding·manifest·`info/exclude`가 모두 common dir에 있음 (`core/run_storage.py:23-41`, `worktree_isolation.py:2473-2490`, `host_write_boundary.py:2699-2725`…
| F2 | high | §6 표 "git worktree", 부록 A-3 | 공유 metadata 위험을 "branch/lock/정리·세션"으로만 적음 | Git 2.54에서 직접 재현했습니다. ① wtA에서 `git update-ref refs/heads/featB HEAD`를 실행하면 형제 wtB의 브랜치가 아무 경고 없이 바뀌고, wtB에는 `D x`가 남습니다 ② wtA에서 `git config core.fsmonitor <script>`를 걸면 leader의 `git status`가 그 script를 실행합니다. git_safe와 같은 env(`GIT_OPTIONAL_LOCKS=0`, `LC_ALL=C`)에서도 실행됩니다. tripwire와 boundary는 `git status`를 fsmonitor 차단 없이 호출합니다 (`worktree_isolation.py:1896-1903, 2368-2380, 2597-2603`). 형제 checkout에는 사후 탐지가 없다는 점은 AGENTS.md에도 적혀 있습니다 (`AGENTS.md:39`, `worktree-tripwire.py:65-68`). 쓰기 권한이 있는 provider의 sandbox도 `common/refs` 전체와 `packed-refs`를 허용합니다 (`providers/subprocess.py:988-990`) | 관측용 git 호출에 `-c core.fsmonitor=false -c core.hooksPath=/dev/null`을 붙이십시오. leader snapshot에 r…
| F3 | high | §3 마지막 문단, §6 마지막 bullet | 새 구조에서 worker·lease·산출물 보존을 정리 판단에 반영해야 한다(신규 요구처럼 서술) | 이미 구현돼 있습니다. journal 기반 cleanup, archive digest 봉인, 통합 증명 (`worktrees.py:811-944`), checkout flock lease와 active run 검사 (`worktrees.py:2792-2913`), kit 소유가 증명되지 않은 ignored 파일 차단 (`worktrees.py:2126-2176`) | 요구를 실제 공백 세 가지로 좁히십시오. F4, F5, F6입니다 |
| F4 | high | 부록 A-1 | ignored 파일 손실은 일반적인 교훈이다 | Agent Flow에도 같은 결함이 있습니다. 수동 `worktree remove`는 `--ignored` 없는 `status --porcelain`으로만 검사한 뒤 (`worktree_isolation.py:1351-1361`) `git worktree remove`를 실행합니다 (`worktrees.py:684-686`). Git 2.54에서 ignored `secret.env`가 삭제되는 것을 재현했습니다. 같은 저장소 안에 "clean"의 정의가 두 개입니다 | M8을 기다리지 말고 별도 버그로 바로 고치십시오. 수동 경로도 `_assert_cleanup_checkout_clean`을 쓰게 합니다 |
| F5 | high | §5 "연결 확인 후 running", §6 cleanup | worker 종료·lease를 확인할 수 있다고 전제 | ① cleanup 코드(`worktrees.py`)에는 session·binding 참조가 하나도 없습니다(grep 0건). binding에는 생존 여부·만료가 없습니다 (`host_write_boundary.py:1384-1449`) ② team task는 `in_progress`로 바뀐 뒤 lease와 연결되지 않습니다. claim에는 owner와 token만 남습니다 (`core/team.py:440-466`). heartbeat는 자기 신고 JSON입니다 (`team.py:518-539`) ③ team lock은 PID로 회수하는데 (`team.py:1174-1200`), 이는 "PID나 나이로 소유자를 회수하지 않는다"는 원칙과 충돌합니다 (`worktree_isolation.py:146-149`) | worker의 생존 = claim에 기록한 kernel flock lease로 정의하십시오. binding에 lease를 참조시키고, cleanup은 binding이 있으면 보존합니다 |
| F6 | high | §2 병렬 리뷰·어댑터 행, §5 | 구현 작업자 병렬화는 새로 만들 계약이다 | `agent-flow team run-next`가 이미 있습니다. task마다 worktree를 만들고, provider lease·`worker_claim_lock`·claim token을 쓰고, sandbox 안에서 host-command를 실행하고, leader tripwire로 검사합니다 (`cli.py:2039-2178`, `core/team.py`). 이슈 본문에는 team이 한 번도 나오지 않습니다 | M1 진입 조건에 기존 team 경로를 평가하는 항목을 넣으십시오. 범용 worker 계약의 출발점으로 삼습니다 |
| F7 | high | §8 #467 정의, 옵션 3 | 3번이 추천안. hook 제거가 핵심 | 원인은 OMP 매핑입니다. OMP `tool_result`가 exit 2를 받으면 content를 교체하고 `isError:true`로 표시합니다 (`lib/omp-hooks-extension.mjs:317-324`). Claude 문서는 PostToolUse의 exit 2를 "tool already ran"이라고 하고 경고로 다룹니다 ([hooks](https://code.claude.com/docs/en/hooks)). 또한 `guard-host-worktree.sh`도 세 host 모두에서 쓰기 후에 다시 돌고 결과를 교체합니다 (`installer-shared.mjs:3555-3560, 3604-3609`, `omp-hooks-extension.mjs:309-316`) | 1순위는 OMP post-hook 결과 매핑을 "원래 결과 보존 + 피드백 추가"로 바꾸는 것입니다(binding은 이미 `additionalContext`를 씀: `:303-304`). 쓰기 후 guard 재판정은 제거하거나 결과를 교체하지 않게 합니다 |
| F8 | high | §8 "전체 의존성 조사" | marker·integrity·parity만 언급 | 실제 영향 범위는 §3 표에 정리했습니다. 이전(migration) 위험이 두 가지 있습니다. ① 등록이 남은 채 script가 지워지면 `python -I missing.py`가 exit 2를 냅니다(재현). 그러면 모든 쓰기가 차단됩니다. 정리 대상은 관리 settings(`installer-shared.mjs:3424-3480`)와 관리·채택된 checkout(`worktrees.py:5171-5229`)뿐입니다 ② integrity는 MANAGED 목록 밖의 등록을 위반으로 봅니다 (`hook_integrity.py:674-677`). 이 검사는 매 lifecycle마다 돕니다 (`runner.py:508`) | `RETIRED_MANAGED_HOOK_SCRIPTS`를 거쳐 퇴역시키고, 퇴역 전에 한 버전 동안 exit 0 advisory로 운영하십시오 |
| F9 | medium | 부록 A-6/7 | 작업 단위와 실제 주석 delta를 구분하지 못해 오탐 | 원인은 payload 조각만 보고 lexing하는 데 있습니다. Write는 `old_text=""`라서 기존 주석이 전부 새 주석으로 셉니다 (`comment-checker.py:202-224`). 재현: TS template literal 안의 Edit 조각은 차단됐고, 문자열을 포함한 완전한 줄 5건은 통과했습니다. 즉 "문자열 조각" 오탐은 맥락 없는 Edit 조각에서만 생깁니다 | 디스크의 수정 전 파일(PreToolUse) 또는 `git diff`를 기준으로 delta를 구하십시오. skill의 Final Pass도 원래 "changed diff" 단위입니다 |
| F10 | medium | §8 정책, 부록 A-7 | ADR/URL 차단은 lexical blacklist의 한계 | 정책 원본과 어긋나 있습니다. canonical skill은 Workarounds를 "Keep"으로 두고, checker skill은 canonical 분류만 막는다고 선언합니다 (`skills/comment-checker/SKILL.md:12-15`). 그런데 hook은 이유가 있어도 URL과 문서 ID를 막습니다 (`comment-checker.py:90-93, 101, 474-493`). 재현: "Workaround because … https://…"가 exit 2로 막히면서 "Keep … workaround"라는 안내문을 함께 출력합니다. 다만 이 차단은 실제 Android 사례에 근거하고 원장 guard로 보호됩니다 (`tests/test_comment_checker_leaks.py:1-8, 53-56, 242`, `bug-ledger.json:1250`) | 옵션 1의 "정밀화"는 정밀도 개선이 아니라 정책을 뒤집는 일입니다. 사용자 결정 항목으로 분리하십시오 |
| F11 | medium | §7, M7 | Harness² 방식의 개선 루프·개선 이력을 새로 도입 | 이미 있습니다. `tools/autoresearch/program.md`(고정 평가기, held-out, 개선 시에만 유지), `maintainer/improvement-history/README.md`(버전 고정 기록, 채택·폐기 근거), `evals/release-gates/`. Harness² 원문의 핵심은 같은 task를 여러 번 실행하는 task-level recursion이고, "Codex runs with its sandbox disabled"라고 적혀 있습니다 ([README](https://github.com/google-research/harness2)). macOS sandbox만 인정하는 계약(`providers/subprocess.py:474-492`)과 충돌합니다 | M7을 기존 autoresearch에 Harness² 아이디어를 더하는 일로 재정의하십시오. sandbox 해제를 수반하는 실행 모드는 배제합니다 |
| F12 | medium | §7 "하네스 버전 고정" | 실행 중인 작업의 하네스 버전을 고정한다 | 현재 run이 고정하는 것은 workflow 정의와 architecture norm뿐입니다 (`core/workflow_pin.py:28-51`, `runner.py:2611-2662`). skill·template·hook은 고정되지 않고, 낡은 설치본에는 경고만 나옵니다 (`core/kit_digest.py:84-113`) | 실행 단위로 skill·template·hook을 고정하는 장치를 독립 M-step으로 명시하십시오 |
| F13 | medium | §1 후보, §11 #316 | 메모리를 코어에 넣을지는 미결정 | #316이 이미 결정했습니다. 코어 도입 보류, 설치 자산 밖의 유한 도구 우선, AGENTS·skill 자동 수정 금지, reviewer에게 author 결론 전달 금지, "별도 clone 자동 동일시를 하지 않는다" ([#316](https://github.com/chonamdoo/agent-flow/issues/316)). 또 b421c97에는 `src/agent_flow/memory`가 없습니다(glob 0건). #316이 근거로 쓴 `entities.py`는 이미 사라졌습니다 | §1에서 이 항목을 지우십시오. clone과 메모리·run state의 정체성이 쪼개지는 상호작용을 명시합니다 |
| F14 | medium | §7 reviewer 독립성 | author의 "안전함" 기억 주입만 위험으로 봄 | 같은 lexical checker가 runtime 피드백과 eval의 norm 판정자를 겸합니다 (`evals/cases/comment_norm/check.py:1-14`, `evals/README.md:36-38`). 개선 루프가 checker 규칙에 과적합(Goodhart)할 수 있습니다 | 개선 대상 skill과 판정자를 분리하십시오. author용과 reviewer용 lesson 범위도 나눕니다 |
| F15 | low | §3 출처 | pstack 원본 URL을 확인하지 못함 | 원본을 찾았습니다: [cursor/plugins worktree-cleanup.md](https://github.com/cursor/plugins/blob/main/pstack/skills/poteto-mode/playbooks/worktree-cleanup.md). `:3`, `:5` 줄 번호도 일치합니다. 다만 이 playbook은 `--force` 삭제, ignored 파일 `rm -rf`, untracked를 "scratch라 지워도 안전"으로 다룹니다 | 이 부분은 "가져오지 않을 것"으로 명시하십시오. 부록 A-1의 교훈, 그리고 fail-closed로 동작하는 현재 cleanup과 정면으로 충돌합니다 |

## 3. 영향 범위

**clone 기본값으로 전환할 때**
- 모듈:
  - `core/worktree_isolation.py`: 위의 `verify_linked_worktree`와 `leader_root_for` 외에 `adopted_record_path`(:1120-1128), `_cross_process_lock`, `acquire_provider_lease`(:140-225)
  - `core/hook_integrity.py:find_install_root`
  - `lib/omp-hooks-extension.mjs:resolveInstallRoot`(:164)
  - `core/host_write_boundary.py`의 survey·binding 디렉터리
  - `core/worktrees.py`의 manifest, runtime root, cleanup journal, `_register_git_exclude`, native entry receipt(checkout의 gitdir에 저장), `resolve_cli_root_context`(:3873-3913)
- 설치 자산: clone마다 `.agent-flow` 설치와 runtime 사본이 필요합니다. `KIT_SOURCE_DIGEST_ROOTS`(`kit_digest.py:19-30`)에 따른 stale 판정도 clone마다 따로 일어납니다.
- machine config 전달(`worktrees.py:4470-4505`): 공유 `info/exclude`로 가려지던 파일이 clone에서는 untracked로 보입니다. 그러면 `git add -A`로 커밋될 수 있습니다. 이 위험은 [추정]입니다.
- in-flight run: runtime state 키가 common dir 기준이라 기존 run은 계속 동작합니다. 대신 경로가 두 갈래가 됩니다.
- 불변식: `AGENTS.md:36-37`(중앙 worktree 위치, adopt를 거쳐야만 인가), `:42`(leader HEAD drift 판정).

**cleanup 정책을 바꿀 때**
- `worktrees.py`의 cleanup 트랜잭션과 수동 remove 경로, `assert_worktree_mergeable`, `core/team.py`의 claim·heartbeat·lock.
- binding 스키마(`_BINDING_VERSION=2`, `host_write_boundary.py:118`). 스키마를 바꾸면 기존 binding을 읽지 못하는 "형식 전환 창"이 생깁니다 (`:1427-1436`).

**메모리·Harness²를 도입할 때**
- `tools/autoresearch`, `maintainer/improvement-history`, `evals/*`. 이들은 배포되지 않는 경계에 있으며 `AGENTS.md:35`와 `verification-policy.md`의 "개발 전용 보관 경계" 절을 지켜야 합니다.
- 실행 단위 고정 장치를 새로 만들어야 합니다(F12).
- multi-review prompt의 identity에 메모리 버전을 포함해야 합니다(#316 R3).

**§8 옵션 3(hook 제거)의 영향 범위**
- 등록·무결성 코드:
  - `scripts/hooks/comment-checker.py`
  - `hook_integrity.py:52-61, 88-91`
  - `lib/managed-hooks.mjs:5-21`
  - `installer-shared.mjs:3555-3560, 3604-3609`
  - `omp-hooks-extension.mjs:317-324`
- parity 검사: `scripts/check-agent-flow-parity.mjs:454-456, 968-988, 1042-1095`
- workflow 정의(고정된 run에는 그대로 남음):
  - `workflows/default.yaml:317, 334-337, 344`
  - `full-feature.yaml:418, 435-438, 445`
  - `diagnosing-bugs.yaml:124, 139`
- skill: `skills/comment-authoring-discipline/SKILL.md:73-75`, `skills/comment-checker/`, `lib/skill-selection.mjs:16, 51`, `skills/UPSTREAM.md:147`
- 평가: eval 판정자 `evals/cases/comment_norm/check.py:14`
- 테스트: `tests/test_comment_checker*.py`, `test_cli.py:2019-2082, 2401, 2419-2451, 12674`, `test_custom_skill_install.py:107`. `test_worktree_post_create_setup.py`는 comment-checker를 fixture 이름으로 수십 곳에서 씁니다.
- 원장: 회귀 원장 #39의 must_not_regress 항목(`bug-ledger.json:1250`)
- 문서: `AGENTS.md:16`

**옵션 1(PreToolUse로 이동)**
- `MANAGED_HOOK_PLACEMENT`를 바꿔야 합니다.
- OMP `tool_call`의 script 목록(`omp-hooks-extension.mjs:238-252`)과 쓰기 1회마다의 지연이 늘어납니다.
- PreToolUse에서 hook이 실패하면 쓰기가 차단됩니다 (`hook_integrity.py:14-18`).

## 4. 후보 비교

| 방식 | 장점 | 위험 | 판정 |
|---|---|---|---|
| linked worktree(현행) | 신뢰 기준점, 상태, lease가 모두 이미 갖춰져 있음 | ref와 config가 공유됨(F2). `packed-refs`/reftable 때문에 OS sandbox로도 ref를 격리할 수 없음 | 유지하면서 관측 경로를 강화 |
| clone | ref·config·index를 실제로 분리 | F1의 신뢰 모델 재작성. `--shared`/alternates를 쓰면 원본 gc로 객체가 사라질 위험 | ref 격리가 필요한 provider 하나로만 PoC |
| CoW/reflink | 생성이 빠름 | 그 위에 git worktree를 쓸지 clone을 쓸지가 다시 문제가 됨. APFS·btrfs에 의존 | worktree나 clone의 구현 수단일 뿐, 별도 축이 아님 |
| container | 프로세스·파일 접근을 통제 | 원천 소스 준비는 여전히 필요. Linux sandbox는 기준 커밋에 없음(#443 미포함, `providers/subprocess.py:474-492`) | 원격 배치 전용 |
| VM | 경계가 가장 강함 | 인증·산출물 전송 비용 | cloud worker의 결과 계약만 공통화 |
| 공유 checkout | 비용이 낮음 | index 공유(부록 A-2) | reviewer 같은 읽기 전용 작업에만(현행 그대로) |

이슈가 놓친 공간 쪽 선택지는 두 가지입니다.
- (a) worktree에 관측 경로 강화와 sandbox를 더하는 방식입니다. 쓰기 provider 규칙을 자기 브랜치로 좁히되, 공유 `packed-refs`가 한계로 남는다는 점을 명시합니다.
- (b) clone을 쓰되, registry를 leader의 common dir에 두고 통합은 제어기가 fetch하는 방식입니다.

**§8 비교**
- 옵션 1: Pre 단계에서는 디스크의 수정 전 파일을 볼 수 있습니다. 그래서 오탐 원인(F9)을 가장 정확히 고칠 수 있습니다. 대신 품질 규칙이 쓰기 자체를 막습니다. 정책이 뒤집히는 문제(F10)도 그대로 남습니다.
- 옵션 2: Claude에서는 사실상 지금 동작과 같습니다(F7). 실제로 고칠 곳은 OMP 매핑입니다.
- 옵션 3: 영향 범위가 가장 큽니다(§3). eval 판정자를 잃습니다. 원장 불변식과도 충돌합니다.
- **놓친 옵션 4**: hook을 퇴역시키고, 같은 결정적 검사기를 comment-authoring phase에서 diff 범위로만 실행합니다. 결과는 marker `checked`로 기록합니다. tool 결과를 바꾸지 않고, 실제 delta를 보고, eval 판정자도 그대로 쓸 수 있습니다.

**최선의 판단**: OMP 매핑 수정을 먼저 합니다(즉시, 정책 변경 없음). 다음에 옵션 4와 정책 정렬을 진행합니다. URL과 문서 ID 차단 여부는 사용자가 결정합니다. 옵션 3의 완전 제거는 norm 축으로 측정한 뒤에 판단합니다.

## 5. 우선순위 재제안

**먼저 할 것**
1. #467을 OMP post-hook 매핑 결함으로 재정의하고 고칩니다. 쓰기 후 guard 재판정도 함께 정리합니다(F7). 같은 종류의 결함을 모두 끊습니다.
2. 수동 `worktree remove`의 ignored 파일 손실을 별도 버그로 고칩니다(F4).
3. 관측용 git 호출에서 fsmonitor·hooks를 무력화하고, snapshot에 refs·config를 넣습니다(F2).
4. M1 진입 전에 기존 자산을 조사합니다. 대상은 team(F6), autoresearch·improvement-history(F11), 실행 단위 고정 범위(F12)입니다.

**잘라낼 것**
- "clone 기본값" 후보는 "ref 격리 provider 실험"으로 축소합니다.
- 부록 C의 53개 항목은 결정에 쓰이는 짧은 목록으로 줄입니다.
- 메모리를 코어에 넣을지의 미결정 항목은 #316이 이미 결정했으므로 지웁니다.

**합칠 것**
- M8의 cleanup을 M4에 합칩니다. 동시 실행의 전제 조건이기 때문입니다.
- M7을 기존 autoresearch 확장으로 재정의합니다.
- §8을 hook 퇴역 절차(`RETIRED_MANAGED_HOOK_SCRIPTS`, advisory로 한 버전 운영)와 묶습니다.

## 6. 미검증·불확실 항목

**직접 확인한 외부 주장 4건(모두 이슈 서술과 일치)**
- [Harness²](https://github.com/google-research/harness2): parallel 모드는 후보 하네스를 병렬로 탐색하는 기능이 맞습니다. 다만 Codex의 sandbox를 끄는 부작용(F11)을 이슈는 누락했습니다.
- [Paradev](https://github.com/ParadevAI/Paradev): Elastic License 2.0이 맞습니다.
- oh-my-claudecode `a382cc7`: worktree 모드 기본값이 `disabled`, 즉 opt-in이 맞습니다 (`src/team/git-worktree.ts:462`).
- [Temporal demo](https://github.com/temporal-community/ice-cream-fleet-demo/blob/main/HOW_IT_WORKS.md): ADK가 workflow 안에서 실행되고, 호출마다 Activity가 되며, SQLite는 projection이라는 설명이 맞습니다.

**확인하지 않은 것**
- 부록 A-4(GSD), A-5(Agno) 재현: 다시 실행하지 않았습니다.
- 그 밖의 외부 프로젝트: Hive, Prime, GSD Core의 순차화 경로, Agent Orchestrator 등은 확인하지 않았습니다.
- fsmonitor 경로: Agent Flow 코드를 직접 실행하지 않았습니다. git_safe와 같은 env를 맞춘 `git status`로 재현했습니다. [추정]
- OMP UI에서 `isError` 결과가 어떻게 표시되는지, Codex PostToolUse에서 exit 2가 어떤 의미인지는 실측하지 않았습니다.
- Claude subagent가 부모와 같은 session_id를 쓰는지는 [추정]입니다.
- macOS seatbelt가 `packed-refs`나 reftable에 쓰는 동작을 허용 규칙대로 막는지는 실측하지 않았습니다.
- 옵션 3을 적용한 뒤 integrity gate가 실제로 run을 막는지는 코드 경로로 추론한 것입니다 (`hook_integrity.py:674-677`). [추정]
- 모든 재현은 `/tmp`에서만 했고, 저장소는 변경하지 않았습니다.

[Some lines truncated to 768 chars. Use agent://FableWorkspace:raw:11-11 to read line 11 whole; cut lines run to line 12, each read the same way]