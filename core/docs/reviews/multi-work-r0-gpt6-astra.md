# multi-work 제안 r0 적대적 리뷰 — GPT-6-astra (Codex CLI 0.164.0, reasoning medium)

대상: `docs/design/proposals/multi-work.md` r0. 처분은 r1 끝 처분표.

**판정: r0는 수정 후 재리뷰가 필요합니다.** 귀속 혼선과 일부 잔류 상태는 줄이지만, 요구의 핵심인 **병렬 작업 훼손 예방**과 **작업을 보존하는 복구**는 아직 보장하지 못합니다.

파일 읽기만 수행했습니다. `.claude/worktrees/`를 포함해 수정·실행·import는 하지 않았습니다. `multi-host` 제안 파일은 현재 `docs/design/proposals/`에 없었습니다. 아래 실행 순서는 설계 반례이며, 실행으로 확인하지 않은 결과는 `[추정]`으로 표시했습니다.

근거 표기는 다음 파일을 줄여 씁니다: **M** = `docs/design/proposals/multi-work.md`, **D** = `docs/design/agent-flow-v2-design.md`.

1. **critical / M §2.2 / 같은 attempt로 귀속시키는 것은 동시 쓰기 충돌을 막지 않는다.**

   **반례:** subagent A·B가 같은 파일의 초기 내용을 읽는다 → A가 변경을 저장 → B가 초기 내용 기반 결과를 저장한다. A의 작업이 사라져도 binding은 하나이고, 최종 tree hash도 일관된다. 별도 파일이어도 `A: git add a` → `B: git add b` → `A: git commit`이면 커밋이 섞인다. 후자는 에픽에 이미 확인된 실패다.

   **근거:** [M:89](docs/design/proposals/multi-work.md:89)는 파일·index 충돌을 명시적으로 제품 책임 밖으로 돌린다. [에픽:261](docs/epic/origin-agent-flow-468.md:261)은 staging 혼입을 확인했다. INV-5는 sha 일치를 확인할 뿐, 사라진 사용자 변경을 복원하지 않는다([D:173](docs/design/agent-flow-v2-design.md:173)).

   **대안:** native 병렬에서 쓰기는 단일 실행자로 모으거나, 명시적 task 분해를 통해 분리된 ws에서 실행해야 한다. 세 번째 셸 사전 차단 규칙 대신 host 실행 구조에서 해결해야 한다. 3단계까지 이를 제공하지 못한다면 1단계에 “병렬 작업 훼손 예방”을 충족했다고 표시하면 안 된다.

2. **critical / M §3.2·T7 / takeover는 실행 중인 옛 쓰기를 차단하지 않는다.**

   **반례:** A가 자기 ws에서 오래 걸리는 수정 명령을 시작한다 → B가 `continue --take-over`한다 → B가 같은 파일을 수정한다 → A의 이미 실행 중인 명령이 뒤늦게 저장한다. A를 “다음 호출부터 unbound”로 만들어도 이 쓰기는 끝나지 않는다. `[추정]` 새 세션 작업이 덮어써질 수 있다.

   **근거:** [M:138](docs/design/proposals/multi-work.md:138)은 다음 호출 차단만 정의한다. [D:172](docs/design/agent-flow-v2-design.md:172)은 host attempt에서 프로세스 종료 확인을 제외한다. T7은 takeover 이전부터 실행 중인 도구를 시험하지 않는다([M:232](docs/design/proposals/multi-work.md:232)).

   **대안:** 소유권 이전과 쓰기 권한 활성화를 분리해야 한다. host가 기존 도구의 종료를 확인할 수 없으면 같은 ws에 즉시 새 writer를 열지 말고, 보존된 checkpoint에서 새 세대 ws로 이어받는 방식을 검토해야 한다. PID 추정 회수는 대안이 아니다. `authorized_by` 감사 기록도 실행 중 쓰기를 막지는 못한다.

3. **high / M §2.4·§3.2 / binding의 단일 권위와 takeover의 commit 지점이 없다.**

   **반례:** `binding.takeover` append → receipt 작성 전 crash. 또는 receipt 출력 → 새 binding rename → 옛 binding `.superseded` 처리 전 crash. ledger와 파일 중 무엇이 현재 소유자를 정하는지에 따라 A 유지, B 소유, 양쪽 차단 중 결과가 달라진다. 최초 bind도 두 세션이 동시에 “현재 binding 없음”을 읽으면 파일별 rename만으로 checkout 배타성을 증명할 수 없다.

   **근거:** 절차는 [M:138](docs/design/proposals/multi-work.md:138), 캐시 조건은 [M:139](docs/design/proposals/multi-work.md:139), 파일별 원자화는 [M:104](docs/design/proposals/multi-work.md:104)에 있다. 반면 T7은 receipt가 없으면 A가 유지된다고 단정한다. v1 receipt guard는 **guidance**를 여는 장치이며, 같은 세션의 모호한 병렬 호출에는 receipt 자체를 발급하지 않는다([원문:462](references/v1@b421c977/tests/test_host_continue_receipt.py:462)).

   **대안:** ledger에 checkout별 소유 세대와 단일 commit fact를 두고, binding 파일은 그 투영으로만 취급해야 한다. nonce는 checkout identity·run·이전 세대·새 host session·호출에 결속하고, 모든 crash 지점에서 replay 결과를 정의해야 한다. “어디서 죽든 아무것도 바뀌지 않음” 대신 commit 전후 의미를 구분해야 한다.

4. **high / M K-M1·§2.2·S-M3 / 새 run 생성 불가 주장은 정본에 반영된 결정을 되돌린다.**

   **반례:** bound 세션에서 `cd <leader> && af start …` → CLI가 세션을 식별하지 못해 run B 생성 → PostToolUse 재bind만 거절 → 고아 run B가 남는다. 이 경로는 다른 제안이 이미 인정하고 있다.

   **근거:** [M:90](docs/design/proposals/multi-work.md:90), [M:246](docs/design/proposals/multi-work.md:246)은 생성 거부·상태 불변을 요구하지만, [midrun r1:21](docs/design/proposals/midrun-conversation.md:21)과 [midrun r1:78](docs/design/proposals/midrun-conversation.md:78)은 CLI 거부 보장을 철회하고 고아 보고를 채택했다. [v2-mapping:49](docs/regression-ledger/v2-mapping.md:49)에도 반영돼 있다.

   **대안:** 정본과 같은 제한을 명시하고 S-M3 oracle을 수정하거나, 인증된 host 실행 문맥을 도입하는 별도 결정을 해야 한다. 이를 막겠다고 임의 명령의 새 run 생성 여부를 셸에서 추가 판정하면 [AGENTS.md:20](AGENTS.md:20)의 두 규칙 제한과 충돌한다.

5. **critical / M §4.4·INV-9 / “복구 명령 통과”로는 복구 폐쇄성이 성립하지 않는다.**

   세 가지 반례가 빠져 있다.

   - **손상 ledger:** 중간 레코드 손상 → `continue`는 `ledger_corrupt` → `abort`를 append해도 기존 hash chain 손상은 남는다 → install은 손상 ledger가 있으면 계속 거부한다. 손상 원본을 보존하며 활성 상태에서 제외하는 권위 있는 절차가 없다.
   - **디스크 full:** append·archive용 공간까지 없음 → `continue`와 `abort` 모두 기록 불가. Σ에는 공간 확보 절차가 없다.
   - **Git lock 잔류:** Git 뮤테이션 중 crash → `index.lock` 잔류 → bounded retry 소진. flock 해제 설명은 이 파일의 처분을 정의하지 않는다.

   **근거:** [M:184](docs/design/proposals/multi-work.md:184), [M:202](docs/design/proposals/multi-work.md:202); [D:519](docs/design/agent-flow-v2-design.md:519)의 장애 행렬; 손상 ledger도 install을 막는 [packaging:288](docs/design/proposals/packaging-install.md:288); append-only인 [AGENTS.md:16](AGENTS.md:16).

   **대안:** 손상 원본 보존과 별도 복구 기록의 권위, 공간 부족 시 보장 범위, 제품 소유 Git 작업의 중단 복구를 정의해야 한다. 임의 사용자 lock을 PID만 보고 삭제하면 안 된다. 해결 불가능한 외부 조건은 명시적으로 보장 범위에서 제외해야 하며, “모든 장애”라고 쓸 수 없다.

6. **high / M §4.4·§6.4 / `abort`와 상한 blocked를 성공으로 세면 요구를 충족하지 않고 시험을 통과한다.**

   **반례:** 정상 병렬 작업이 매번 깨진다 → oracle이 매번 `abort`한다 → 금지 파일 편집 0, 목표 상태 도달 → INV-9 PASS. 사용자는 작업을 계속 잃는다.

   **근거:** [M:202](docs/design/proposals/multi-work.md:202)은 `aborted`·상한 `blocked`를 목표로 허용하고, [M:204](docs/design/proposals/multi-work.md:204)은 abort를 비용 집계만 한다. 이는 “crash가 run을 깨뜨리지 않는다”는 [M:33](docs/design/proposals/multi-work.md:33)보다 훨씬 약하다.

   **대안:** 정상 병렬·세션 재개·제품 crash에는 **작업 보존 재개**를 요구하고, 취소 요청에는 aborted, 실제 예산 소진에는 cap을 허용하는 식으로 상태별 허용 종단을 고정해야 한다. 복구 명령 수·새 run 수·손실된 작업도 합격 기준에 넣어야 한다.

7. **high / M INV-8·D-M3·D-M6 / run 격리 문장이 실제 공유 구조와 모순된다.**

   **반례 A:** run A의 int 등록 파일만 손상 → A abort → install 필요 → 정상 run B가 활성이라 install 거부. A 복구가 B 종료에 의존한다.

   **반례 B:** A DONE 후 leader ff → B의 leader 관측 결과가 바뀐다. 최소한 B ledger에 기록할 관측 입력이 달라지므로 “A의 어떤 명령도 B Decision 입력을 바꾸지 않는다”는 문장은 성립하지 않는다.

   **근거:** [M:214](docs/design/proposals/multi-work.md:214)의 절대적 격리 주장과 [M:141](docs/design/proposals/multi-work.md:141)·[M:142](docs/design/proposals/multi-work.md:142)의 공유 leader·install 제약이 충돌한다. 공유 kit·gitconfig·등록부는 [D:255](docs/design/agent-flow-v2-design.md:255)에도 있다. D-M8의 repo port lease도 “objects와 두 lock뿐”이라는 목록 밖이다.

   **대안:** 공유 불변 설치 자산, 공유 변경 자산, run 전용 상태를 실제 목록으로 정의하고 허용되는 교차 영향을 명시해야 한다. T8은 고정된 B ledger로 `next()`만 재실행하므로 INV-1 재검사에 가깝다. B의 실제 `continue`·hook·복구까지 시험해야 한다.

8. **high / M §2.5·S-M2 / sibling 오염은 tree hash로 발견된다고 볼 수 없다.**

   **반례:** subagent가 동적 경로 또는 symlink로 run B ws를 수정한다 → B가 그 변경을 정상 작업으로 커밋한다 → verify 시작 전부터 해당 내용이 존재하고 실행 중 변하지 않는다. `[추정]` tree hash와 bracket은 모두 일치하면서 외부 변경이 산출물에 섞일 수 있다.

   **근거:** [M:112](docs/design/proposals/multi-work.md:112)은 sibling 탐지 없음도 인정한다. [v1 tripwire:68](references/v1@b421c977/hooks/worktree-tripwire.py:68)도 sibling을 보지 않는다. [M:245](docs/design/proposals/multi-work.md:245)의 S-M2는 leader 수정 뒤 승인하여 done에 도달하는 것을 성공으로 센다.

   **대안:** tripwire의 호출별 범인 추적 포기는 타당하다. 그러나 그 결과는 **누가 수정했는지 모른다**이지 **오염이 검증된다**가 아니다. 잘못된 쓰기는 승인으로 정상화하는 시험과 분리하고, sibling 오염 방지는 sandbox 또는 분리된 실행 구조의 필수 조건으로 삼아야 한다.

9. **high / M K-M8·T11 / reserve CAS는 supervisor 전체의 외부 효과를 단일 실행으로 만들지 않는다.**

   **반례:** 두 supervisor가 동일한 “통합 필요” 상태를 읽는다 → 둘 다 Git merge를 시작한다 → ledger append 단계에서만 한쪽 CAS가 진다. 또는 spawn 성공 직후 `worker.started` 기록 전에 supervisor가 죽으면 pid가 없는 reserved만 남는다. `[추정]` 현재 문서만으로는 남은 프로세스의 안전한 발견·종료를 증명할 수 없다.

   **근거:** [M:140](docs/design/proposals/multi-work.md:140)은 reserve와 collect만 설명한다. [D:161](docs/design/agent-flow-v2-design.md:161)은 pid 미기록을 unknown으로 남긴다. 통합은 실제 Git 효과다([D:272](docs/design/agent-flow-v2-design.md:272)). T11은 attempt nonce와 exited 개수만 검사한다([M:236](docs/design/proposals/multi-work.md:236)).

   **대안:** 새 supervisor lease가 반드시 필요한 것은 아니다. 기존 ledger lock과 작업별 reservation·operation id로 verify·review·merge·cleanup까지 외부 효과 소유권을 정의해야 한다. spawn–started 공백에는 별도 launcher handshake 또는 추적 가능한 프로세스 소유 장치가 필요하다. tail CAS와 의미상 중복 제거는 구분해야 한다.

10. **medium / M §2.3·§2.4 / spool의 null 키·attempt 회전·부분 쓰기 규칙이 미완성이다.**

    **반례:** `tool_use_id=null`인 같은 세션의 서로 다른 명령 두 개를 기록하면, 명시된 `(session_id, tool_use_id)` 중복 제거는 둘째를 버린다. host도 키에 없다. 또한 attempt A의 늦은 PostToolUse가 같은 int ws를 사용하는 attempt B 시작 뒤 도착하면, 현재 ws 소유권만으로 B에 귀속될 수 있다.

    **근거:** [M:94](docs/design/proposals/multi-work.md:94)·[M:96](docs/design/proposals/multi-work.md:96)·[M:102](docs/design/proposals/multi-work.md:102). 4 KiB 단일 write의 원자성은 문서도 미검증으로 둔다([M:379](docs/design/proposals/multi-work.md:379)). argv 외 필드가 커지는 경우와 short write 이후 처리도 없다.

    **대안:** null ID는 중복 제거하지 않고, 유효 키에는 host를 포함해야 한다. attempt별 spool 또는 제어기가 발급한 세대 구분을 사용하고, 늦은 기록은 귀속 불명으로 남겨야 한다. 전체 직렬화 크기·부분 쓰기·collect와 append의 동시성도 규정해야 한다. gate 증거로 사용하지 않는 현재 제한은 유지한다.

11. **high / M §3.2·D-M3·D-M4 / 정상 협업의 false block을 출시 후 비용으로 미룬다.**

    **반례:** 동료가 절대 경로 등록 파일을 커밋 → 내 clone에서 pull → hook integrity 실패 → 여러 run을 abort해야 재설치 가능. 같은 머신에서도 둘째 세션이 무관한 문서 수정만 하려는데 leader가 차단되며, 제시된 출구는 새 run·idle checkout·기존 run 인수다.

    **근거:** [M:143](docs/design/proposals/multi-work.md:143)·[M:144](docs/design/proposals/multi-work.md:144)·[M:158](docs/design/proposals/multi-work.md:158). packaging은 여전히 기계 로컬 절대 경로 등록을 기본으로 둔다([packaging:465](docs/design/proposals/packaging-install.md:465)).

    **대안:** D-M3은 공동 사용 출시 전 선결정이다. 로컬 등록을 선택하면 int ws의 생성·채택·재개에서도 등록이 실제 존재하는지 확인해야 한다. D-M4를 유지하더라도 idle checkout 생성부터 사용까지 제품이 검증된 경로를 제공해야 한다. `--run`의 모호성 거부는 타당하지만, 출력되는 재개 명령은 run과 checkout을 모두 명시해야 한다.

12. **high / M §1.4·§3.2·§12 / `--take-over`는 이름만으로 기존 면제와 동치가 되지 않는다.**

    **주장:** 새 동사가 아니므로 **그 자체가** AGENTS 위반은 아니다. 그러나 살아 있는 소유자의 권한을 바꾸는 새 효과이므로, 기존 `continue` 면제로 통과시켜도 되는 대상·권한·실패 원자성을 별도로 증명해야 한다. 현재는 takeover 반복, 다른 run에 bound된 세션의 호출, 오래된 receipt 재생의 판정이 불명확하다.

    **근거:** [M:56](docs/design/proposals/multi-work.md:56)·[M:138](docs/design/proposals/multi-work.md:138). 원문 own-abort guard는 자기 run만 변하고 sibling은 유지되는 것까지 검사한다([원문:159](references/v1@b421c977/tests/test_bound_abort_recovery.py:159)). 그런데 제안은 원장 변경이 없다고 단정한다([M:373](docs/design/proposals/multi-work.md:373)).

    **대안:** 면제 동사 네 개는 유지하되 takeover를 대상 결속된 제어기 연산으로 명세하고 부정 시험을 추가해야 한다. 자기 신고 완료 증거 금지는 현재 spool 제한으로 지켜진다. PID 회수 금지도 유지해야 한다. 반면 `authorized_by`는 인간 승인 증명이나 쓰기 fencing을 대신할 수 없다.

13. **high / M §6 / 시험의 oracle 일부가 틀렸고, 실제 동시성·복구 완전성을 판정하지 못한다.**

    - **T2:** INV-2는 *같은 ledger*의 같은 Decision이다. 승자 append 후 패자는 다른 ledger를 보므로 같은 Decision을 요구할 근거가 없다.
    - **T3:** ledger record 경계만으로는 spawn 직후·rename 사이·Git 외부 효과 직후를 덮지 못한다.
    - **T4:** status 변화 하나가 여러 호출 동안 더 바뀌면 관측 fact는 여러 개일 수 있다. 정확히 한 건을 요구하려면 fixture의 관측 상태를 고정해야 한다.
    - **T6·T11:** 동시 프로세스 수만으로 위험한 실행 순서가 발생했다는 증명이 되지 않는다.
    - **S-M1:** agent ID가 선택 필드인데 두 종류 이상을 필수 성공 조건으로 둔다.
    - **S-M6·S-M7:** false block을 “기록”만 하므로 제품 합격 기준이 아니다.
    - **recovery matrix:** enum 전수는 상태 조합 전수가 아니다. claim 소실+다른 run 활성, takeover+늦은 hook, disk full+손상 ledger가 빠진다.
    - **비용:** PR당 2분과 상태 수 추정만 있고, C-multi의 반복 수·예산·불확정 판정 기준은 없다.

    **근거:** [M:226](docs/design/proposals/multi-work.md:226), [M:244](docs/design/proposals/multi-work.md:244), [M:261](docs/design/proposals/multi-work.md:261), [M:384](docs/design/proposals/multi-work.md:384).

    **대안:** barrier로 실행 순서를 강제하고 외부 효과 전후 fault point를 추가해야 한다. 동시 명령 결과는 순차 실행 가능한 이력인지 검사해야 한다. 상태별 허용 종단·작업 보존 oracle을 사전등록하고, 모델 시험은 host별 capability와 비용 상한을 분리해야 한다. transcript의 금지 단계 0은 실제 파일·프로세스 효과 검사로 보강해야 한다.

14. **high / M §7 / 3단계 Landlock 이후에도 native subagent의 같은 ws 충돌은 남는다.**

    **주장:** 1a는 Claude receipt와 세션 식별이 미확정인데 takeover를 필수로 넣고, 실제 host probe는 1b로 미룬다. 3단계 sandbox는 sibling 쓰기를 막지만 부모와 subagent가 공유하는 자기 ws의 충돌은 막지 않는다.

    **근거:** [M:281](docs/design/proposals/multi-work.md:281)·[M:282](docs/design/proposals/multi-work.md:282), [M:85](docs/design/proposals/multi-work.md:85), [M:380](docs/design/proposals/multi-work.md:380). 정본도 GA는 3단계 강제 뒤라고 명시한다([D:254](docs/design/agent-flow-v2-design.md:254)).

    **대안:** 1a 전에 최소 host 식별·takeover receipt probe를 수행하고, native 동시 쓰기 모델을 별도로 결정해야 한다. D-M3·D-M5·복구 commit 규약은 1a 설계 선행 조건이다. 3단계 도달만으로 R13 충족을 선언해서는 안 된다.

**§4.1 처분표 행별 공격 결과**

요청의 “10계열”은 현재 표에 **11행**입니다. 모든 행에서 반례가 확정됐다고 주장하지는 않습니다.

| severity / 위치 | 구체 상태·명령 순서와 판정 | 근거(파일:줄) | 대안 |
|---|---|---|---|
| high / binding 잔류 | takeover fact 뒤 crash → receipt 없음. A 유지와 ledger 소유권이 충돌할 수 있음. “상태 존재 불가” 미증명. | M:138, M:171, M:232 | 단일 commit 지점·세대 replay |
| high / stale baseline | 승인할 상태 X 관측 → 병렬 쓰기로 Y 생성 → X 승인. Y까지 재캡처하면 미승인 상태 수용, X만 적용하면 계속 차단. | M:98, M:172; D:257 | 승인 snapshot을 관측 digest에 고정, 변화 시 새 안내 |
| high / 등록 불일치 | int ws raw 재생성 → claim_missing → abort → reuse. 다른 run이 활성이라 adopt 거부될 수 있음. `[추정]` | M:173; D:248 | 다른 run을 종료하지 않는 명시적 복구 채택 규약 |
| medium / cursor·marker | cursor 이름 제거만으로 stale 전이 방지가 증명되지는 않음. 다만 `edge.taken` 단일 기록과 CAS는 유효한 처분이며 별도 확정 반례 없음. | M:174; D:515 | 낡은 관측·invocation CAS guard 유지 |
| high / stale lease·lock | Git 쓰기 crash → `index.lock` 잔류 → bounded retry 소진. flock 설명으로 닫히지 않음. | M:175; D:520 | Git 중단 작업의 소유 증명·복구 규약 |
| high / integrity·cache | 실행 자산 불일치 → abort → install → installer가 불일치 자산 덮어쓰기를 거부. Σ의 일반 install만으로 충분한지 미정. | M:176; packaging:285, packaging:290 | 허용 복구 플래그·보존 조건을 Σ에 명시 |
| high / `.agent-flow/`·claim 소실 | A claim 소실 → A abort → install → B 활성 때문에 거부. B까지 중단해야 하는 복구 전파. | M:177; D:538 | 공유 자산과 run 전용 복구 분리 |
| medium / install 중단 | 정상 journal 중단은 재실행 경로가 있음. 다만 crash 후 사용자 편집 보존과 설치 완결의 충돌 결과가 R13에 없음. | M:178; packaging:292 | 사후 편집 fixture의 허용 결과 명시 |
| high / 고아 worker | spawn 성공 → started 기록 전 crash → pid 없는 reserved. 종료할 프로세스 식별 경로 미정. | M:179; D:161, D:223 | spawn handshake·소유 프로세스 추적 |
| medium / receipt 잔류 | 단순 만료 receipt는 무해 처분 가능. 그러나 guidance receipt의 무해성을 소유권 이전 receipt에 그대로 적용 불가. | M:180; 원문 `test_host_continue_receipt.py`:462 | 두 receipt 계약 분리 |
| high / hook crash | 판정기 내부 예외와 executable 실행 실패·hang은 다름. 내부 exit 0 규약만으로 host 도구 실패가 없어지지 않음. `[추정]` | M:181; `guard-host-worktree.sh`:54; `record-command-run.py`:8 | spawn 실패·timeout·비정상 종료를 host adapter 시험에 포함 |

**불변식 판정**

- **INV-7:** 단일 binding은 테스트 가능하다. 다만 현 설계는 선형화 지점이 없고, 단일 binding을 단일 writer와 혼동한다. payload와 무관한 귀속 주장도 session으로 binding을 조회하는 절차와 구분해서 써야 한다.
- **INV-8:** 현재 문장 그대로는 기각이다. 공유 leader·설치본·등록부·port lease와 충돌한다. 허용 교차 영향을 정의한 격리 계약으로 축소해야 한다.
- **INV-9:** 유한 fixture의 복구 가능성은 시험할 수 있지만 모든 장애의 폐쇄성은 현재 증명할 수 없다. 특히 손상 ledger 복구는 INV-6, 미확인 worker 재시작은 INV-4와 함께 설계해야 한다. INV-1·2 자체는 유지 가능하며, 동시 `continue`의 결과 동일성을 거기서 도출하면 안 된다.

**결정 항목별 판정**

| 결정 | 판정 | 채택 조건 또는 이유 |
|---|---|---|
| D-M1 부모 attempt 귀속 | **수정 후 채택** | 귀속 모델은 유지하되 native 동시 쓰기·index 충돌 방지책 필수 |
| D-M2 단일 binding·takeover | **수정 후 채택** | 소유 세대·commit 지점·receipt 결속·기존 실행 중 쓰기 처리 |
| D-M3 등록 경로 이식성 | **수정 후 채택** | 공동 사용 출시 전 한 방식 확정, 모든 checkout의 실제 등록 검증 |
| D-M4 unbound leader 차단 | **수정 후 채택** | 기존 경계 유지 가능. 무관 작업의 idle checkout 진입과 run 선택 UX 완결 |
| D-M5 commit-graph 강등 | **수정 후 채택** | 제어기·verify·review의 비사용 조건과 나머지 보안 digest 유지 guard |
| D-M6 조건부 leader ff | **수정 후 채택** | 동시 ff의 원자적 조건 검사, 다른 활성 run 영향 명시 |
| D-M7 recovery matrix·C-multi | **수정 후 채택** | abort 만능 oracle 제거, 작업 보존·조합 장애·실제 효과 검사 |
| D-M8 repo port lease | **수정 후 채택** | INV-8 공유 목록 수정. 다른 repo·사용자 및 DB schema 충돌 범위도 결정 |
| D-M9 CAS만으로 두 supervisor | **기각** | 현재 근거는 spawn 예약에 한정. 외부 효과 전체의 소유·멱등 계약 후 재제안 |
| D-M10 SubagentStart probe | **채택** | probe 후 결정은 타당. binding·takeover에 필요한 식별 probe는 1a 앞으로 이동 |

## 프롬프트

```text
너는 적대적 리뷰어다. 저장소 /home/user/agentFlow 에서 파일을 읽기만 하고 아무것도 수정하지 마라(`.claude/worktrees/` 포함).

대상: docs/design/proposals/multi-work.md (r0 — 새 요구 R13 멀티 작업 내성: 한 host 세션 안의 병렬(native subagent·병렬 도구 호출), 같은 저장소의 여러 세션·run 동시 실행, 수동 복구 경로 0).
사용자 요구 원문 취지: "하나의 에이전트에게 병렬로 작업을 시키면 hook 때문인지 작업이 깨지거나, worktree 설정이 잘못돼 status를 다시 복구해야 하는 복잡한 문제가 많았다. 애초에 문제가 생기지 않게 고려돼야 한다." 회사 동료들과 쓰는 프로덕트 수준.
근거: docs/design/agent-flow-v2-design.md(정본 v2.6), docs/design/proposals/*.md(packaging-install r1, composition-graph r1, midrun-conversation r1, stage1-gaps r2, multi-host가 있으면 그것도), docs/regression-ledger/v2-mapping.md, /home/user/agentFlow/AGENTS.md, references/v1@b421c977/(원장·issues.md·pull-requests.md·guard·hooks; 읽기 전용, 실행·import 금지), docs/epic/origin-agent-flow-468.md.

공격할 것:
1. 사용자 체감 실패가 정말 "애초에 안 생기는가": v1 수동 복구 10계열 처분표의 각 행을 반례로 깨 보라(구체 상태·명령 순서 → 여전히 수동 복구가 필요한 상황). INV-7(checkout당 binding ≤1)·INV-8(run 격리)·INV-9(복구 폐쇄성)이 테스트로 고정 가능한가, 서로·기존 INV-1~6과 모순은 없는가.
2. 한 세션 안 병렬 모델(subagent = 부모 attempt 안 병렬, 귀속 키 (ws, attempt))의 구멍: 같은 ws 동시 쓰기로 인한 작업 깨짐 자체는 무엇이 막는가(귀속만 하고 충돌은 방치하지 않는가), subagent가 `cd`/`git -C`로 다른 checkout에 쓰는 경로, spool O_APPEND 원자성 가정, tripwire 귀속 포기의 결과.
3. 다중 run·다중 동료: `--take-over` 의미론(누가 언제, 원래 세션이 살아 있을 때), `--run` 필수화의 UX, CAS 경쟁 두 supervisor, 공유 host 등록 파일(D-M3) — 정상 협업에서 false block이 나는가.
4. AGENTS.md 위반 여부: lifecycle 면제 4동사 불변(새 플래그 `--take-over`가 사실상 새 면제인가), 사전 차단 2규칙, 자기 신고 증거 금지, PID 회수 금지(#124).
5. 시험 설계(T1–T12, C-multi, recovery matrix)의 판정 가능성·비결정성·비용, "수동 복구 0" 판정의 완전성.
6. 1a/1b/3단계 롤아웃 현실성, 빠진 결정.

출력(한국어, 마크다운): 항목마다 `severity(critical|high|medium|low) / 위치 / 주장 / 근거(파일:줄) / 대안`. 추정은 `[추정]`. 마지막에 결정 항목(D-M1–D-M10)별 판정 표(채택/수정 후 채택/기각). 근거 없는 일반론 금지.
```
