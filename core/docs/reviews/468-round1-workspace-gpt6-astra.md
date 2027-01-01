## 1. 핵심 판정

**Request Changes — 조사 자료로는 유효하지만, Slice B의 구현·채택 기준으로는 아직 부족합니다.**
가장 큰 공백은 clone의 권한·설치 경계, worker 종료와 cleanup의 연결, 전체 하네스 고정, 주석 정책 변경 시 기존 run 호환입니다.
주석 정책은 **옵션 3을 목표로 추천**합니다. 다만 기존 의미 검토 단계를 유지하면서 차단 의무를 제거해야 합니다.

## 2. Findings 표

직접 확인하지 않은 결과와 미래 설계의 위험은 `[INFERENCE]`로 표시했습니다. `critical`로 확정할 근거는 없습니다.

| severity | 위치 | 이슈의 주장 | 반박 근거 | 대안 |
|---|---|---|---|---|
| **high · F1** | §6 독립 clone, M1/M8, 부록 B | workspace provider를 분리하고 clone 기본값을 검증한다. | 현재 workspace 신뢰는 linked worktree 구조에 묶여 있습니다. [worktree_isolation.py:1259](/private/tmp/af468/repo/src/agent_flow/core/worktree_isolation.py:1259)는 `.git` pointer를, `:1288`은 같은 common dir를 요구합니다. [cli.py:2730](/private/tmp/af468/repo/src/agent_flow/cli.py:2730)은 linked checkout이 아니면 다른 checkout 대상 검사를 빠져나갑니다. **[INFERENCE]** 생성 함수만 clone으로 바꾸면 거부되거나 별도 leader로 취급될 수 있습니다. | M1에서 controller가 발급하는 repository/workspace identity와 등록부를 먼저 정의합니다. clone은 별도 provider로 추가하고, 기존 worktree run은 기존 계약으로 끝냅니다. |
| **high · F2** | §6 OS 격리 선택, §10 symlink·공유 metadata | 작업자가 메인과 다른 작업을 오염시키지 않아야 하지만, OS 격리의 필수 배치는 미정이다. | 현재 경계는 쓰기 불가능 보장이 아닙니다. [worktree-tripwire.py:65](/private/tmp/af468/repo/scripts/hooks/worktree-tripwire.py:65)는 unbound 세션을 건너뛰고, `:68`은 sibling을 검사하지 않으며, `:75`는 ignored를 제외합니다. [worktree_isolation.py:2713](/private/tmp/af468/repo/src/agent_flow/core/worktree_isolation.py:2713)도 reflog 판별을 적대적 보증이 아니라고 명시합니다. **[INFERENCE]** 탐지 성공을 격리 성공으로 채점하면 요구사항을 만족하지 못한 provider가 통과합니다. | capability를 “우발적 변경 탐지”와 “외부 쓰기 방지”로 나눕니다. 후자를 요구하는 실행에서는 실제 OS 경계를 M4 진입 조건으로 둡니다. |
| **high · F3** | §3 정리, §6 cleanup, M3/M4/M8 | 살아 있는 worker·lease·보관 상태를 확인해 정리한다. | 기존 lease는 generic worker의 생존 증명이 아닙니다. [worktrees.py:2853](/private/tmp/af468/repo/src/agent_flow/core/worktrees.py:2853)의 cleanup lease와 `:2866`의 run-start exclusion은 관리 작업을 조율합니다. [Adapter.execute](/private/tmp/af468/repo/src/agent_flow/adapters/base.py:98)는 `bool`을 반환할 뿐 종료 확인 계약이 없습니다. **[INFERENCE]** controller가 끝났지만 background worker가 살아 있는 경우를 이 lease만으로 판정할 수 없습니다. | worker identity, attempt, 종료 확인, 쓰기 권한 회수, `unknown` 보존 규칙을 M1에 정의하고 M3부터 시험합니다. metadata의 만료 표시만으로 실제 writer가 멈췄다고 간주하지 않습니다. |
| **high · F4** | §6 삭제 전 보관, §10 cleanup, 부록 A 첫 행 | workspace 삭제 전에 미수집 변경과 산출물 보존을 확인한다. | 현재 자동·수동 삭제의 검사가 다릅니다. 자동 cleanup은 [worktrees.py:2126](/private/tmp/af468/repo/src/agent_flow/core/worktrees.py:2126)에서 ignored까지 검사합니다. 수동 remove는 [worktree_isolation.py:1350](/private/tmp/af468/repo/src/agent_flow/core/worktree_isolation.py:1350)의 plain `status --porcelain`을 거쳐 [worktrees.py:683](/private/tmp/af468/repo/src/agent_flow/core/worktrees.py:683)의 Git remove로 갑니다. **[INFERENCE]** runtime archive 밖의 ignored 산출물은 수동 경로에서 잃을 수 있습니다. 실제 삭제는 재현하지 않았습니다. | 자동 cleanup, 수동 remove, abort 후 정리, provider teardown에 같은 보존 판정을 적용합니다. “run archive 성공”과 “workspace의 필요한 파일 전부 보관”을 구분합니다. |
| **high · F5** | §7 하네스 버전 고정, §10 마지막 시나리오, M7/M8 | 실행 중인 작업의 하네스 버전을 고정한다. | 현재 workflow pin은 전체 harness pin이 아닙니다. [runner.py:486](/private/tmp/af468/repo/src/agent_flow/runner.py:486)은 workflow를 복원하지만 `:494`는 profile을 다시 읽습니다. [multi_review.py:485](/private/tmp/af468/repo/src/agent_flow/multi_review.py:485)는 launch policy를 wave마다 읽습니다. [kit_digest.py:78](/private/tmp/af468/repo/src/agent_flow/core/kit_digest.py:78)는 stale 경고이지 실행 바이트 복원 계약이 아닙니다. | workflow·runtime·profile·skill·reviewer policy·memory 입력을 묶은 manifest와 실제 보관본을 정의합니다. M7보다 먼저 재개 전후 동일성 검증을 넣습니다. |
| **high · F6** | §7 reviewer 독립성·철회·최신성, M7 | 출처·범위로 memory를 제한하고 reviewer 오염을 경계한다. | 경고는 있지만 역할별 읽기 권한과 철회 시 evidence 처리 규칙이 없습니다. 현재 [multi_review.py:294](/private/tmp/af468/repo/src/agent_flow/multi_review.py:294)는 자동 instruction 로딩을 억제합니다. [review_evidence.py:42](/private/tmp/af468/repo/src/agent_flow/core/review_evidence.py:42)는 prompt·argv·artifact digest를 기록합니다. **[INFERENCE]** 공용 memory 파일이나 tool을 추가하면 이 방어 밖에서 author 결론이 유입될 수 있습니다. | reviewer에는 채택된 계약과 원본 근거만 기본 허용합니다. 사용한 memory의 ID·버전·digest를 evidence에 연결합니다. 철회가 현재 run에 영향을 주면 조용히 입력을 바꾸지 말고 기존 증거 무효화와 새 attempt 여부를 결정합니다. |
| **high · F7** | §8 옵션 3, M8 | 차단 훅을 제거하고 의미 기반 리뷰로 이동한다. | 이슈가 의존성 위험을 인정한 것은 맞지만, 제거 완료 조건은 없습니다. [runner.py:508](/private/tmp/af468/repo/src/agent_flow/runner.py:508)은 lifecycle 진입 시 hook 무결성을 검사하고, [hook_integrity.py:52](/private/tmp/af468/repo/src/agent_flow/core/hook_integrity.py:52)는 checker 등록을 요구합니다. [workflow_pin.py:41](/private/tmp/af468/repo/src/agent_flow/core/workflow_pin.py:41)은 기존 YAML 원문을 보존하므로 새 YAML만 바꿔도 기존 run의 의무는 남습니다. | checker 전용 retirement, 새 workflow 계약, 기존 run 처리 방식을 하나의 migration으로 설계합니다. pin 덮어쓰기나 허위 `checked`로 통과시키지 않습니다. |
| **medium · F8** | §8 옵션 1, 부록 A checker 재현 | 실행 전 검사와 규칙 정밀화가 대안이다. | 검사 시점 이동만으로 오탐은 해결되지 않습니다. [comment-checker.py:207](/private/tmp/af468/repo/scripts/hooks/comment-checker.py:207)은 Write의 전체 content를 대상으로 삼고, Edit는 부분 문자열을 비교합니다. `:495`에서는 WHY 허용보다 외부 참조 차단이 먼저입니다. 이번 synthetic payload 재현에서도 같은 숫자 변경이 Write는 exit 2, Edit는 0이었습니다. | 옵션 1을 택하려면 실제 preimage·postimage와 완전한 문자열 문맥이 필요합니다. 시점만 바꾸는 안은 제외합니다. |
| **medium · F9** | §6 독립 clone·CoW 표 | clone은 Git metadata까지 분리한다. | refs의 논리적 분리와 파일의 물리적 분리는 다릅니다. 로컬 경로 clone은 기본적으로 objects를 hardlink할 수 있으며, 복제 중 원본 변경과 경쟁할 수 있습니다. 이슈는 alternates는 언급하지만 이 조건은 빠뜨렸습니다. [Git clone 공식 문서](https://git-scm.com/docs/git-clone#Documentation/git-clone.txt---local). | clone 방식·객체 공유·쓰기 권한을 명세합니다. 완전한 파일 독립성이 필요하면 hardlink와 alternates를 배제한 방식 또는 독립 bundle 반입을 비교합니다. |
| **medium · F10** | §7, M7, §11 #316 | memory 경계를 설계하고 유한 PoC로 가치를 검증한다. | 방향은 #316의 이슈 내 요약과 모순되지 않습니다. 다만 현재 legacy memory 보존 계약을 빠뜨렸습니다. [artifacts.py:22](/private/tmp/af468/repo/src/agent_flow/core/artifacts.py:22)는 memory를 새로 만들지 않고, [test_custom_skill_install.py:3592](/private/tmp/af468/repo/tests/test_custom_skill_install.py:3592)는 재설치·`--force-managed`에도 기존 bytes 보존을 요구합니다. **[INFERENCE]** 같은 경로를 새 코어 저장소로 자동 전환하면 소유권이 섞입니다. | PoC는 새 비배포 경로에서 수행합니다. legacy memory의 자동 읽기·승격·삭제를 하지 않고, 필요하면 별도 opt-in import를 설계합니다. |
| **medium · F11** | §7 Harness² 평가, M7, §10 측정 | 동일 조건 비교와 시간 순서 누출 방지로 개선을 평가한다. | 시간 순서만 지켜도 평가 과제에 과적합할 수 있습니다. **[INFERENCE]** 같은 과제를 후보 작성·선택·최종 판정에 쓰면 개선 효과를 부풀립니다. 현재도 [test_eval_case_isolation.py:1](/private/tmp/af468/repo/tests/test_eval_case_isolation.py:1)이 이 문제를 다루지만, 해당 검사는 식별자 누출 검사이지 의미적 누출의 완전한 증명이 아닙니다. | probe와 잠금된 holdout을 분리합니다. 후보 작성자와 최종 judge의 memory도 분리하고, 결함 누락·오탐·비용별 채택 기준을 미리 정합니다. |
| **medium · F12** | §3, §4 외부 표, 부록 A/C | 조사한 프로젝트의 기본값·실행 형태를 비교 근거로 제시한다. | [ISSUE-468.md:92](/tmp/af468/ISSUE-468.md:92)의 OMC/OMX 기본값 주장에 대해 부록 C는 worktree 파일 진입점만 제시합니다. 호출 경로·설정·실행 기록까지 연결되지 않습니다. 고정 revision 원문 조회도 이번 검토에서는 실패했습니다. 이는 **틀렸다는 증거가 아니라 검증되지 않았다는 뜻**입니다. | 각 주장에 revision, 설정, 호출 진입점, 직접 관찰 여부를 붙입니다. 확인되지 않은 기본값은 후보 선정 근거에서 제외하고 “미검증”으로 낮춥니다. |

## 3. 영향 범위

**작업 공간 변경은 생성 API보다 넓습니다.** 다음 계약이 함께 움직입니다.

| 후보 방향 | 현재 영향을 받는 모듈·계약 | 설치 자산·in-flight run 영향 |
|---|---|---|
| worktree 유지·확장 | `worktree_isolation.py`, `host_write_boundary.py`, `worktrees.py`, CLI binding과 cleanup | 기존 등록·common-dir·archive 계약을 활용할 수 있습니다. worker 수명 계약은 추가로 필요합니다. |
| clone 기본값 | linked 검증, leader 탐색, sibling 보호 목록, adopt, manifest, 설치 lock | [installation.py:52](/private/tmp/af468/repo/src/agent_flow/core/installation.py:52)의 common-dir별 lock과 active-run 탐색 범위를 다시 정의해야 합니다. |
| CoW snapshot | 복제 원본의 일관성, Git pointer, runtime/session 상태 처리 | **[INFERENCE]** linked checkout 디렉터리만 복제하면 `.git` pointer가 원본 common dir를 계속 가리킬 수 있습니다. 독립 workspace로 인정하는 검증이 필요합니다. |
| container·VM | worker adapter, 경로 해석, 자원·credential 주입, 결과 수집, 종료 확인 | [worktrees.py:2641](/private/tmp/af468/repo/src/agent_flow/core/worktrees.py:2641)의 cleanup identity는 path·device·inode를 포함합니다. 기존 journal을 원격 공간에 복사하는 migration은 충분하지 않습니다. |
| memory·개선 루프 | skill resolution, reviewer envelope, evidence provenance, run pin | 기존 memory 소유권 보존과 실험 데이터 비배포가 필요합니다. 현재 run의 필수 계약을 선택적 memory 검색으로 바꾸면 안 됩니다. |
| 주석 옵션 3 | host hook, installer retirement, skill, YAML marker, integrity/parity | 기존 pin을 가진 run과 새 정책 run을 구별해야 합니다. 주석 훅 삭제가 workspace 보호 훅 삭제로 번져서는 안 됩니다. |

clone 실험에서는 **machine config와 local skill 전달**도 보존해야 합니다. 현재 [worktrees.py:4321](/private/tmp/af468/repo/src/agent_flow/core/worktrees.py:4321)은 루트 컨텍스트를, `:4342`는 profile의 `worktree_setup.copy`를 처리합니다. `:4403`은 local skill을 복사하면서 `.env` 계열과 symlink를 제한하고, `:4432`는 복사 bytes의 receipt를 남깁니다. 단순 `git clone`만으로 이 계약이 재현되지는 않습니다.

`KIT_SOURCE_DIGEST_ROOTS`도 정확히 구분해야 합니다. **clone 자체가 digest를 바꾸는 것은 아닙니다.** provider 구현과 배포 자산 변경이 digest를 바꿉니다. 실험 결과를 shipped `scripts/` 아래에 저장하면 설치 대상과 digest 입력에 들어간다는 기존 경고는 그대로 적용됩니다. [AGENTS.md:35](/private/tmp/af468/repo/AGENTS.md:35), [kit_digest.py:19](/private/tmp/af468/repo/src/agent_flow/core/kit_digest.py:19).

옵션 3의 실제 변경 범위는 다음과 같습니다.

- **호스트:** Claude·Codex PostToolUse 등록, OMP `tool_result` 처리. [installer-shared.mjs:3554](/private/tmp/af468/repo/lib/installer-shared.mjs:3554), [omp-hooks-extension.mjs:317](/private/tmp/af468/repo/lib/omp-hooks-extension.mjs:317).
- **관리 목록:** JS/Python managed hook 목록, placement, digest와 retirement. [managed-hooks.mjs:5](/private/tmp/af468/repo/lib/managed-hooks.mjs:5), [hook_integrity.py:77](/private/tmp/af468/repo/src/agent_flow/core/hook_integrity.py:77).
- **정책:** `comment-authoring-discipline` 실행 의무와 marker 의미. 파일이 남아 있으면 등록만 제거하고 `unavailable`이라고 쓸 수 없습니다. [SKILL.md:73](/private/tmp/af468/repo/skills/comment-authoring-discipline/SKILL.md:73).
- **워크플로우:** `default`, `full-feature`뿐 아니라 `diagnosing-bugs`의 `diagnosis-cleanup`도 대상입니다. [diagnosing-bugs.yaml:118](/private/tmp/af468/repo/src/agent_flow/workflows/diagnosing-bugs.yaml:118).
- **검증:** parity의 checker marker·설치 자산 단정, hook integrity와 CLI 설치 테스트를 새 계약에 맞춰야 합니다. [check-agent-flow-parity.mjs:453](/private/tmp/af468/repo/scripts/check-agent-flow-parity.mjs:453).

지켜야 할 `AGENTS.md` 불변식은 runner의 라우팅 권위, YAML 단일 정본, 두 사전 차단 규칙, 좁은 lifecycle 예외, 명시적 adopt, 기존 run·증거 보존입니다. [AGENTS.md:23](/private/tmp/af468/repo/AGENTS.md:23), [AGENTS.md:37](/private/tmp/af468/repo/AGENTS.md:37). clone을 지원하려고 명령별 쓰기 대상 표나 광범위한 lifecycle 예외를 추가하면 기존 설계 원칙을 되돌리게 됩니다.

## 4. 후보 비교

### 작업 공간

| 옵션 | 장점 | 위험과 판단 |
|---|---|---|
| **git worktree** | 현재 설치·상태·복구 계약과 가장 잘 맞습니다. | shared refs·objects·config는 남습니다. 다만 index와 HEAD는 checkout별입니다. 유지할 만한 기준선입니다. |
| **독립 clone** | refs와 Git 관리 경계를 나누기 좋습니다. | F1의 권한·설치 migration과 F9의 객체 공유 조건을 해결해야 합니다. 기본값 변경보다 opt-in 실험이 먼저입니다. |
| **CoW/reflink** | 큰 입력을 빠르게 복제할 후보입니다. | **[INFERENCE]** 일관되지 않은 snapshot이나 복제된 session state가 문제를 만들 수 있습니다. 독립적인 권한 모델이 아니라 복제 최적화로 다루는 편이 낫습니다. |
| **container + 작업별 볼륨** | 소스 준비와 실행 접근 경계를 따로 통제할 수 있습니다. | mount·credential·공유 서비스 정책까지 시험해야 합니다. container 사용 여부만으로 합격시키면 안 됩니다. |
| **원격 VM/microVM** | 작업별 실행 경계를 강하게 구성할 후보입니다. | **[INFERENCE]** 네트워크 단절 시 종료 확인과 artifact 수집이 가장 어려운 축이 됩니다. 작은 원격 실험 없이 기본값으로 삼기 어렵습니다. |
| **공유 checkout + 파일 소유권** | 공간 비용이 작습니다. | 부록 A의 staging 충돌이 직접 겨냥하는 대상입니다. 독립 구현 작업의 기본값에서는 제외하는 판단이 타당합니다. |

Git 공식 문서는 linked worktree의 `index`·`HEAD` 분리와 일반적인 `refs/` 공유를 구분합니다. 따라서 부록 A의 “같은 checkout에서 staging 충돌”을 “linked worktree도 index를 공유한다”로 읽으면 잘못입니다. 이슈 자체는 그 일반화를 명시적으로 하지는 않았습니다. [Git worktree 공식 문서](https://git-scm.com/docs/git-worktree#_details).

놓친 비교 옵션은 **불변 source bundle + 작업별 독립 저장소 + 결과 patch/bundle 수집**입니다. `[INFERENCE]` 로컬 leader를 쓰기 가능한 Git 원격으로 노출하지 않고 입력·출력 계약을 시험하기 좋습니다. 또 **worktree/clone과 OS sandbox의 조합**을 비교해야 합니다. 둘은 서로 대체하는 한 축의 선택지가 아닙니다.

### 주석 정책

**옵션 1**은 preimage와 언어 문맥을 제대로 확보하면 정밀해질 수 있습니다. 그러나 현재 검사 시점만 바꾸면 기존 오탐을 쓰기 전으로 이동시킵니다. `[INFERENCE]` 여러 host의 부분 Edit payload를 정확히 복원하는 유지 비용도 커집니다.

**옵션 2**는 #467을 작게 분리하는 데 적합합니다. 현재 OMP 코드는 checker 차단 시 새 content와 `isError: true`를 반환합니다. 원래 저장 결과를 보존하는 계약으로 바꿀 명확한 대상이 있습니다. 다만 advisory로 낮춰도 잘못된 주석 판단 자체는 남습니다. [omp-hooks-extension.mjs:317](/private/tmp/af468/repo/lib/omp-hooks-extension.mjs:317).

**옵션 3을 최종 방향으로 추천합니다.** 의미 기반 final pass는 이미 있으므로 새 리뷰 단계를 만들 필요가 없습니다. 기존 단계에서 WHY·외부 제약·workaround를 검토하고 lexical 차단 의무를 제거하는 안이 가장 작습니다. [comment-authoring-discipline/SKILL.md:20](/private/tmp/af468/repo/skills/comment-authoring-discipline/SKILL.md:20), [default.yaml:311](/private/tmp/af468/repo/src/agent_flow/workflows/default.yaml:311).

다만 “옵션 3이 품질과 비용 모두 우월하다”는 것은 아직 `[INFERENCE]`입니다. 유용한 주석 보존율, 불필요 주석 탐지율, 재작성 횟수와 비용을 같은 diff로 비교해야 합니다.

### 메모리·Harness²

state/artifact/memory/improvement history의 **논리적 분리는 타당**합니다. DB를 네 개 도입해야 한다는 뜻은 아닙니다. 현재 run의 필수 SPEC·설계 값과 선택적으로 재사용할 경험도 구분해야 합니다. adapter는 design ledger를 결정적으로 전달합니다. 이를 일반 memory 검색으로 대체할 근거는 없습니다. [adapters/base.py:180](/private/tmp/af468/repo/src/agent_flow/adapters/base.py:180).

코어 memory 엔진보다 **별도 유한 분석 PoC**가 이슈에 요약된 #316 결론과 잘 맞습니다. 조회한 Harness² `library.py`에는 domain별 채택 tree, 경험 기록, 이전 task만 유지하는 처리와 grader verdict 검사 호출이 있습니다. 그러나 이것이 Agent Flow의 branch scope·reviewer 권한·철회 계약을 제공한다는 뜻은 아닙니다. 조회한 것은 현재 `main`이며 조사 당시 revision의 재검증은 아닙니다. [Harness² library](https://github.com/google-research/harness2/blob/main/harness2/core/library.py).

## 5. 우선순위 재제안

**먼저 할 것**

1. **M1에 workspace 권위와 수명 계약을 넣습니다.** identity, 등록 권위, worker 종료 확인, unknown 보존, artifact receipt, 삭제 승인 조건을 정의합니다. 전체 harness manifest도 여기서 정합니다.
2. **M3부터 cleanup 장애를 주입합니다.** “정리는 M8”로 미루지 않습니다. 현재 archive·integration proof·branch CAS·journal transaction을 기준선으로 사용합니다. 이미 존재하는 기능을 새 엔진에서 다시 만드는 비용을 피해야 합니다. [worktrees.py:811](/private/tmp/af468/repo/src/agent_flow/core/worktrees.py:811).
3. **M4 전에 격리 합격 기준을 고정합니다.** 차단, 사후 탐지, 미탐지를 별도로 기록합니다. sibling·unbound·ignored·실제 공유 ref 변경을 각각 시험합니다.
4. **#467과 옵션 3 migration을 별도 작업으로 구체화합니다.** 현재 수정 보류 지시는 유지합니다. 재개할 때 #467은 원 tool 결과 보존, 옵션 3은 정책·설치·기존 run 호환을 각각 완료 조건으로 삼습니다.

**잘라낼 것**

- 초기 PoC의 clone 기본값 전환과 코어 memory 자동 주입.
- 주석용 새 리뷰 phase 추가.
- 원본·설정이 확인되지 않은 외부 프로젝트 기본값을 채택 근거로 사용하는 것.
- 모든 checkout이 idle일 때만 cleanup하는 조건. 현재 테스트도 다른 checkout의 provider lease가 정리를 막지 않아야 한다고 명시합니다. [test_worktree_cleanup.py:449](/private/tmp/af468/repo/tests/test_worktree_cleanup.py:449).

**합칠 것**

- workspace 생성·binding·config 복사·artifact 보관·cleanup을 하나의 수명 계약으로 묶습니다.
- 옵션 3의 hook retirement·skill 의무·YAML marker·integrity/parity를 한 migration으로 묶습니다.
- Harness² 평가는 기존 평가 체계와 결합하고, 결과 데이터는 배포 자산 밖에 둡니다.

§10에는 특히 다음 반례를 추가해야 합니다.

- 같은 path/name으로 workspace를 다시 만든 뒤 오래된 cleanup 응답이 도착한다.
- active 표시가 사라졌지만 이전 worker가 계속 쓴다.
- archive 성공 뒤 실제 object가 사라지거나 digest가 달라진다.
- 동일 ignored 파일을 자동 cleanup과 수동 remove에 넣는다.
- clone sibling이 Git 등록 목록에 없는데 접근 대상이 된다.
- memory 철회 후 이미 생성된 review evidence를 재사용하려 한다.

## 6. 미검증/불확실 항목

- 기준 HEAD `b421c9771eabb24482b78865cba163c17a382318`을 확인했습니다. 파일 변경·설치·커밋·GitHub 쓰기는 하지 않았습니다. 전체 테스트, native OMP, 실제 worker crash·삭제 실험은 실행하지 않았습니다.
- checker에는 파일을 쓰지 않는 synthetic JSON payload를 입력했습니다. Write/Edit 차이, WHY가 있는 URL 주석 차단, 문자열 내부 URL 조각 오인을 재현했습니다. 완전한 따옴표 포함 문자열은 통과했습니다. 따라서 **부록 A의 제한적 결론은 지지되지만 모든 문자열을 오인한다는 일반화는 지지되지 않습니다.**
- raw Git remove 사례는 Agent Flow 자동 cleanup의 결함 증거가 아닙니다. 자동 cleanup에는 ignored 파일 보존 검사가 있고 해당 회귀 테스트도 있습니다. [test_worktree_cleanup.py:866](/private/tmp/af468/repo/tests/test_worktree_cleanup.py:866).
- linked worktree의 ref 변경 가능성과 Agent Flow의 탐지 실패는 별개입니다. 현재는 branch·ancestor·leader reflog를 검사합니다. 실제 sibling ref 변경을 통한 우회 성공은 이번에 재현하지 않았습니다. [worktree_isolation.py:1769](/private/tmp/af468/repo/src/agent_flow/core/worktree_isolation.py:1769).
- pstack 원문과 #316 원문은 확인하지 못했습니다. 이슈에 요약된 #316의 “코어 도입 보류·유한 PoC”와 §7은 논리적으로 충돌하지 않습니다.
- OMC/OMX 고정 revision, 과거 GSD helper, Agno helper, Paradev LICENSE 조회는 실패했습니다. 기본값·삭제 조건·merge 의미·라이선스를 독립 확인했다고 말할 수 없습니다. 외부 표의 나머지 프로젝트도 native 실행은 미검증입니다.
- 부록 B의 PR merge·ancestry 전체를 재검증하지 않았습니다. 이번 판단은 PR 제목보다 기준 checkout의 실제 코드와 테스트에 근거했습니다.
- 이번 리뷰는 **M0의 실제 Claude/Codex 두 CLI 독립 리뷰 완료를 뜻하지 않습니다.** 다음 작업은 F1·F3·F5·F7을 M1의 명시적 수용 조건으로 반영하는 것입니다.