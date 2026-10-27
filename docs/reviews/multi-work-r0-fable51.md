# multi-work 제안 r0 적대적 리뷰 — Fable 5.1 (effort xhigh)

대상: `docs/design/proposals/multi-work.md` r0. 처분은 r1 끝 처분표.

# R13 `multi-work.md` r0 적대적 리뷰 (Fable 5.1)

입력: `docs/design/proposals/multi-work.md`(r0, 이하 `MW:L<n>`), 정본 `docs/design/agent-flow-v2-design.md` v2.6(`D:L<n>`), `packaging-install.md` r1(`PK:L<n>`), `midrun-conversation.md` r1(`MR:L<n>`), `stage1-gaps-recommendation.md` r2(`SG:L<n>`), `composition-graph.md` r1(`CG:L<n>`), `AGENTS.md`, `docs/regression-ledger/v2-mapping.md`, `docs/epic/origin-agent-flow-468.md`(`EP:L<n>`), `references/v1@b421c977/`(원장 `LG:L<n>`, hook·test 원문; 읽기 전용, 실행·import 안 함). 저장소 파일은 수정하지 않았다. `[추정]` = 문서·코드에서 도출했으나 실행으로 확인하지 않음.

총평: 제안의 뼈대(병렬 단위 = attempt, 귀속 키 = `(ws, attempt)`, 라벨과 판정 분리, 공유 상태 축소, 복구를 `af` 명령으로 닫기)는 정본과 정합하고 원장 처분표도 대체로 맞다. 그러나 **핵심 신규 장치 두 개(INV-9 판정 정의, `--take-over` 프로토콜)가 쓰인 대로는 성립하지 않고**, 사용자 요구의 원천인 "한 세션 안 병렬 작업이 깨진다"에 대해서는 1단계가 **아무것도 막지 않는다는 사실을 결정 항목으로 드러내지 않았다.** 또한 다중 run·동료 협업에서 정상 동작이 `abort` 전용 차단을 만드는 두 경로(D-M3·D-M5)를 "사용자 확인"으로 미뤘는데, 둘 다 1a에서 결정하지 않으면 제품이 팀 환경에서 쓰이지 않는다.

---

## A. 공격 1 — "애초에 안 생기는가": 처분표·INV-7/8/9

### A1. critical / `MW:L20`(K-M9)·`L202-203`(§4.4)·`L215`(INV-9) / INV-9는 `abort`를 Σ에 넣어 공허하다 — "수동 복구 0"의 판정이 아무것도 판정하지 않는다
- 주장: §4.4의 정의는 "상태 S에서 목표 상태(`done`·`aborted`·상한 계열 `blocked`)까지 Σ 밖 단계가 0이면 닫힘"이고 Σ에 `af abort`가 들어 있다. 복구 명령은 모든 blocked 상태에서 통과한다(`D:L227`, `LG:L72` #87, `LG:L87` #89). 따라서 **어떤 상태든 `abort` 1회로 `aborted`에 도달**하고 recovery matrix는 설계와 무관하게 항상 PASS다. `test_every_blocked_reason_has_a_closed_recovery_path`(`MW:L215`)는 "사유 enum을 열거해 커버리지 100%"를 고정할 뿐 복구의 질을 고정하지 않는다. 사용자 요구("status를 다시 복구해야 하는 복잡한 문제")는 run을 잃지 않는 복구였지 `abort`가 아니다. §4.4가 `abort` 횟수를 C-multi의 "비용"으로만 센다(`MW:L204`)는 것이 이를 자인한다.
- 근거: `MW:L202`(Σ 정의에 `af abort [--run]`), `MW:L203`("모든 S에서 목표 도달"), `D:L231`(상한 계열은 `abort` 또는 새 run이 유일 해소), `MW:L199`(`git gc` 행: "`abort`(현행) — 개선 대상 / 아니오(그러나 run 손실)").
- 대안: INV-9를 두 층으로 나눈다. (i) **resume-closed**: Σ′ = Σ ∖ {`abort`, `start --reuse-existing-worktree`} 안에서 같은 `run_id`가 활성 invocation을 잃지 않고 전진 Decision을 되찾는 상태 집합 — 재평가형 사유 전부(`D:L232-234`)와 §2.5·§3.4·§4.1 행 중 "결정적 복구(`continue`)"로 표시한 것. (ii) **abort-only**: 상한 계열(`D:L231`)과 명시 열거된 잔여(G24 `.agent-flow/` 소실, D-M3 전 `hook_integrity`, D-M5 전 `repo_metadata_tampered`). guard는 "abort-only 집합이 고정 열거와 정확히 같다"를 단정하고(집합이 커지면 RED), recovery matrix는 각 상태를 둘 중 하나로 분류해 기록한다. 운영 지표 `resolved_by`(`MW:L205`)는 이 분류의 실측값이 된다.

### A2. critical / `MW:L14`(K-M3)·`L138`(§3.2 takeover)·`L232`(T7) / `--take-over` 프로토콜은 쓰인 대로 구현 불가 — CLI는 `to_session`을 모르고, fact가 receipt보다 먼저 쓰여 ledger와 binding 파일이 갈라진다
- 주장: (1) `continue --take-over`가 `binding.takeover{from_session, to_session, …}` fact를 append한다(`MW:L138`)고 하는데, 정본과 midrun r1은 **CLI가 호출 세션을 모른다**고 못 박았다(`D:L202` "CLI는 호출 세션을 모르므로", `D:L694` "Bash 환경의 세션 id env 부재(argv `--host-session-id`만)", `MR:L20` K8 "CLI는 세션을 모른다 — J H2"). 세션을 아는 것은 PostToolUse bind hook뿐이고 hook은 fact를 만들지 않는다(`MW:L38`, `D:L306` "어떤 hook도 fact를 만들지 않는다", `D:L221` "hook은 state root에 쓸 수 없다"). 즉 `to_session`(그리고 `from_session`을 채우려면 binding 파일을 읽어야 하는데 그것은 runtime 기록이지 ledger가 아님)은 CLI 시점에 채울 수 없다. (2) 순서가 "fact append → nonce 출력 → hook이 binding 교체"라서 T7의 "takeover 중 SIGKILL → receipt 없음 → 아무도 바뀌지 않음(A 유지)"(`MW:L232`)은 **ledger에는 takeover fact가 있고 binding 파일은 A인 상태**를 "정상"으로 단정하는 것이다. 이러면 감사 fact(`MW:L310` "`binding.takeover{authorized_by}` 감사 fact")가 실제와 다른 것을 말하고, K-M4의 유효 조건 "이 checkout의 최신 binding이 이 세션"은 파일을 권위로 삼아 §4.2의 "저장된 권위는 ledger·git 둘"과 어긋난다. (3) 1a Claude에는 receipt 장치가 없다고 §13이 스스로 적었다(`MW:L380`). nonce를 stdout 줄로만 받으면 v1이 막은 `status_json` 위조(`test_host_write_boundary.py:1885-1888` forged-run 거부)와 같은 급의 검증이 필요한데 그 규칙이 없다.
- 근거: `MW:L138`, `MW:L232`, `MW:L380`, `D:L202`, `D:L221`, `D:L306`, `D:L694`, `MR:L20`, `MR:L47`, `bind-host-worktree.py:17-28`(binding 기록은 hook, payload `session_id`).
- 대안: 기존 패턴(spool → `continue`가 collect, `MW:L96`)과 같은 방향으로 뒤집는다. (a) `continue --take-over --worktree <int>`는 ledger를 건드리지 않고 **runtime 기록에 1회용 takeover 티켓**(`(run, checkout, nonce, issued_at)`, `O_EXCL`)을 쓰고 `binding_takeover: <nonce>` 줄을 낸다. (b) bind hook이 (lifecycle 명령·launcher 동일성·`--take-over` argv — v1 bind와 같은 검증) 티켓을 소비해 binding을 교체하고 옛 binding을 `.superseded{by, at}`로 바꾼다 — 이 단계가 유일한 "교체"다. (c) **다음 `continue`의 관측**이 binding 디렉터리를 읽어 `binding.observed{checkout, session, superseded_session|null, ticket}` fact를 남긴다(감사는 여기서; `leader.observed`와 같은 관측 fact 부류). crash 시: 티켓만 남고 binding 불변 → 다음 `--take-over`가 티켓을 덮어쓴다 → "아무도 바뀌지 않음"이 ledger와도 일치. (d) 또는 더 단순하게 **takeover = attempt 회전**(A5 참조)으로 정의해 ledger 쪽 fact를 기존 `attempt.reserved`로 흡수한다.

### A3. high / `MW:L14`·`L87`·`L191`(둘째 세션 행) / INV-7(ii)는 "checkout에 쓰기"만 막고 "run을 전진시키기"는 막지 않는다 — 둘째 세션의 `continue`/`plan submit`은 그대로 ledger를 바꾼다
- 주장: 둘째(unbound) 세션이 `af continue --worktree int-<run>`(`--take-over` 없이)을 치면 lifecycle 면제라 PreToolUse를 통과하고(`test_host_write_boundary.py:1822-1832` `test_unbound_lifecycle_command_is_allowed_to_establish_binding`), CLI는 세션을 모르므로 관측 → `leader.observed` → `next()` → 렌더/verify 재실행/`edge.taken`까지 **전부 수행**한다(`D:L204`). hook은 그 뒤에 "unbound — 결속됨" 안내만 한다. 결과: A에 bound된 run을 B가 전진시키고, B는 렌더된 step을 받고 쓰려다 R1에 막혀 다시 `continue`를 치는 루프를 돈다. `continue --approve <token>`도 같은 경로로 B가 수행할 수 있다(승인 token은 `status_json`에 나오고 `status`는 누구나 읽는다, `D:L189`). `plan submit`·`verify-done`·`render`는 "bound 세션 자기 run만"(`D:L207`, `D:L224`)인데 그 판정 주체가 CLI인지 hook인지 정본·제안 모두 쓰지 않았다(CLI는 세션을 모른다). 제안은 "둘째 세션은 그 checkout에 쓸 수 없다"(`MW:L14`)만 말하고 run 상태 변경은 다루지 않는다.
- 근거: `MW:L14`, `MW:L87`, `MW:L191`, `D:L189`, `D:L202`, `D:L204`, `D:L207`, `D:L224`, `test_host_write_boundary.py:1822-1832`, `2316-2340`.
- 대안: (i) `continue`의 **전진 부분**(verify 재실행·`edge.taken`·render·approve)은 그 checkout의 live binding이 "이 호출의 세션"일 때만 — 세션을 CLI가 모르므로 hook이 판정한 결과를 CLI가 읽는 경로가 필요하다: PreToolUse guard가 lifecycle 명령에 대해 runtime 기록에 `(tool_use_id, session, bound_checkout)` 요청을 남기고(#327 Codex receipt의 Claude판, `LG:L316`), CLI가 그것을 읽어 "bound 호출"일 때만 전진하고 아니면 **관측·상태 출력만**(사실상 `status` 동작) + 안내 3개를 낸다. (ii) 이것이 과하면 최소한 정본 §6 `continue` 행에 "live binding이 다른 세션이면 `continue`는 관측·출력까지만, 전진 0, rc 2 + 출구 안내"를 적고 guard `test_continue_from_a_second_session_advances_nothing`를 두어 모호성을 없앤다. (iii) `approval_command`의 token은 `status`가 아니라 **bound 세션의 `continue` 출력에만** 나오도록(#327·#328 "status만으로 guidance 금지"의 연장) 정본 §5를 좁히는 것도 검토.

### A4. high / `MW:L69`(§2.1 둘째 행)·`L171`·`L295` / "한 세션이 두 run을 오간다"는 v1 체감 실패가 처분표에 없다 — v2에도 명령이 없어 같은 자리에서 막힌다
- 주장: §2.1은 "한 세션이 두 worktree를 오가며 작업 → 두 번째 bind 거부(`already bound`) … 사용자는 '설정이 잘못됐다'로 경험 … 바뀐 의도를 반영할 명령이 없어 binding 파일을 지움"을 **A+C 원인**으로 분류했다(`MW:L69`). 그런데 §4.1 처분표(`MW:L171`)의 "binding 잔류·오염" 행은 세션 교체·start 실패·재생성만 다루고 **같은 세션의 이동**은 없다. `--take-over`는 호출 세션이 unbound일 때만 성립한다(bound 세션의 재bind는 `:1810` "already bound" 거부를 그대로 유지, `MW:L95`). `unbind`는 기각(`MW:L295`). 따라서 v1과 똑같이 "새 세션을 열어라"가 유일한 출구이고, 사용자가 손으로 binding 파일을 지우던 동기는 그대로 남는다. 에픽 §5는 "하나의 부모 세션이 여러 workspace의 작업자 권한을 번갈아 주장하는 구조를 피한다"(`EP:L125`)라 했으므로 **거부가 설계 의도일 수는 있으나, 그렇다면 처분표에 "지원하지 않음 + 안내 문구"로 명시**해야 "애초에 안 생긴다"의 범위가 정직해진다.
- 근거: `MW:L69`, `MW:L95`, `MW:L171`, `MW:L295`, `test_host_write_boundary.py:1810-1819`, `EP:L125`.
- 대안: 두 가지 중 하나를 D-M2에 추가 결정. (a) **명시 이동 지원**: `continue --worktree <int-B> --take-over`를 bound 세션이 부르면 자기 binding을 `.released`로 바꾸고 B에 bind(옛 run A는 "bound 세션 없음"으로 `status` 보고 — D-R5 고아 보고와 같은 모양). 원장 #65·#86의 "경계 기준은 binding"은 유지되고 바뀌는 것은 `test_live_binding_cannot_move_to_another_checkout`의 **암묵 이동 거부**뿐이므로 "명시 플래그 이동은 허용"으로 guard 의미를 좁혀 PR에 `#65 — 변경(사유)`로 적는다. (b) 미지원 확정: 처분표 행 추가 + 둘째 bind 거부 메시지에 "이 세션은 run A에 결속. run B는 새 세션에서" 안내 + C-multi 시나리오로 체감 빈도 측정.

### A5. high / `MW:L14`(K-M3 근거)·`L138`·`L213`(INV-7) / takeover가 attempt를 회전시키지 않아 "running attempt 2와 같다"는 근거가 성립하지 않는다 — 옛 세션의 token·render가 살아 있다
- 주장: K-M3는 같은 checkout의 두 세션을 "running attempt 2"(INV-4 위반)에 비유해 배타성을 정당화한다. INV-4의 실체는 "새 attempt 전 이전 **token 폐기**"(`D:L172`, `AGENTS.md`)인데 takeover는 token을 돌리지 않는다. 1단계 host attempt의 token은 `continue` additionalContext로 세션에 전달된다(`D:L306` "attempt token 전달 `[추정]`"). 옛 세션 A는 takeover 뒤에도 같은 token으로 `render`·`plan submit`을 부를 수 있고(`D:L213` render는 token으로 열림), `continue`·`abort`는 면제라 그대로 통과한다 → A와 B가 같은 attempt를 번갈아 전진시키는 상태가 남는다(A3와 결합). midrun r1은 1단계 host attempt의 회전을 "token 폐기만으로 회전"(`MR:L21` K7, `MR:L177`)으로 이미 정의해 두었으므로 takeover를 거기에 얹는 것이 자연스럽다.
- 근거: `MW:L14`, `MW:L138`, `D:L172`, `D:L213`, `D:L306`, `MR:L21`, `MR:L177`.
- 대안: **takeover = 같은 task의 attempt+1(host kind)**: `attempt.reserved{nonce′}` + 옛 token 폐기 + `cost.call(kind=host)` 1건 + 미커밋 작업 보존(같은 ws). ledger 쪽 감사는 `attempt.reserved{cause: takeover}`로 흡수되어 A2의 "fact를 누가 쓰나" 문제도 줄어든다(세션 id는 `worker.started.session_id|null`로 best-effort). INV-7(ii)의 guard에 "takeover 뒤 옛 token의 `render`는 빈 출력·`plan submit`은 거부"를 추가.

### A6. high / `MW:L18`(K-M7)·`L135`·`L214`(INV-8) / INV-8 "공유 상태는 git objects·두 lock뿐"은 거짓이며 그대로는 guard가 자기 모순에 빠진다
- 주장: run 사이에 공유되고 **run을 블록할 수 있는** 것이 더 있다: (1) leader 자체 — 모든 run이 같은 leader를 3축으로 관측하므로 사용자 편집 1회가 M개 run 전부를 `leader_status_drift`로(제안도 §3.2에서 인정, `MW:L141`); (2) leader 등록 파일 `.claude/settings.json`·kit.json·`<common>/agent-flow/kit/` — `hook_integrity`는 run별이 아니라 설치본 단위(`D:L500`, `MW:L143`); (3) leader `.agent-flow/`의 런타임 기록 — stamp cache·claim 디렉터리·binding 디렉터리는 모든 run의 hook이 읽고 쓴다(`MW:L103`, `PK:L160-161`); (4) git worktree 등록부 `<common>/worktrees/` — run A가 int ws를 만들면 run B의 PreToolUse survey 입력(보호 집합)이 바뀐다(`D:L265` "등록 집합은 항상 git 등록부에서 읽는다"); (5) `objects/info/*`·`packed-refs`·`logs/HEAD`(보안 digest·관측 축). 제안의 guard `test_shared_state_between_runs_is_only_objects_and_two_locks`는 "runtime root·중앙 루트 트리 diff"(`MW:L214`)만 보므로 (1)-(4)는 검사 대상 밖이고, 검사 대상 안에서도 stamp cache 변화 때문에 "objects와 두 lock뿐"은 RED가 난다. "run A의 어떤 명령도 B의 hook 판정을 바꾸지 않는다"는 (4) 때문에 글자 그대로 거짓이다(B의 hook은 이제 A의 int ws도 보호한다 — 바람직한 변화이지만 "바꾸지 않는다"는 아님).
- 근거: `MW:L18`, `MW:L135`, `MW:L141`, `MW:L143`, `MW:L214`, `D:L255`, `D:L265`, `D:L500`, `PK:L160-163`.
- 대안: INV-8을 **"run 소유 가변 상태의 분리"**로 재진술: "run A의 ledger·lock·claim·int/task ws·archive·secret·cache는 A만 쓴다; run B의 Decision 입력(ledger B·policy B)은 A의 어떤 동작으로도 바뀌지 않는다(INV-1의 따름정리); B의 hook 판정 중 **B 자신의 ws에 대한 허용/거부**는 A의 손상·lock 점유·ledger 상태로 바뀌지 않는다." 공유 입력은 열거한다: leader(3축 관측), 설치본·등록 파일(hook integrity), leader `.agent-flow/` 런타임 기록(캐시·untrusted), git 등록부·objects·`info/`(보안 digest), 두 lock. guard는 (i) Decision 바이트 동일(T8 유지), (ii) runtime root diff는 **allow-list**(`runs/A/**`, objects, 두 lock, stamp cache, binding/claim 디렉터리의 A 항목)로, (iii) "A의 손상이 B 자신의 ws 쓰기를 막지 않는다"를 별도 단정.

### A7. high / `MW:L157`·`L199`·`L315`(GM1/D-M5) / `objects/info/commit-graph` 보안 digest는 사용자 `git gc`뿐 아니라 **int ws 안 에이전트의 평범한 git 사용**으로도 바뀐다 — 1a에서 결정하지 않으면 자기 유발 `abort` 전용 차단이 생긴다
- 주장: 제어기 env에는 `gc.auto=0`·`core.commitGraph=false`가 있지만(`D:L259`) 1단계 worker는 **host 세션**이라 제어기가 env를 줄 수 없다(`D:L172` "제어기가 띄우지 않으므로"). 에이전트가 int ws에서 `git commit`·`git fetch`를 반복하면 git 기본값(`gc.auto=6700`, `gc.writeCommitGraph=true` — 2.24+)으로 `gc --auto`가 돌아 **공유 common dir의** `objects/info/commit-graph`를 다시 쓴다 `[추정: git 기본값 기준, 실측 안 함]`. 그러면 `continue` 관측이 `blocked(repo_metadata_tampered)`(승인 불가)를 내고 해소는 `abort`뿐(`D:L256`, `MW:L157`). 즉 run이 **자기 worker의 정상 동작으로 스스로를 죽인다.** 사용자 leader의 `git gc`도 같은 효과(제안 §3.4 1행). 제안은 "제어기는 이미 면역"이라고 정확히 지적하고도 결정을 "정본 소유·사용자 확인"으로 미뤘다(`MW:L328`). verify·review 임시 checkout도 제어기 env를 쓰므로(`D:L314`) commit-graph 변조로 속일 수 있는 소비자는 host 세션의 git뿐이고 그 결과는 증거가 아니다(`D:L313` evidence.command는 gate 입력 아님).
- 근거: `MW:L157`, `MW:L199`, `MW:L315`, `MW:L328`, `MW:L382`, `D:L172`, `D:L256`, `D:L259`, `D:L266`, `D:L314`, `SG:L143-145`.
- 대안: D-M5를 **1a 필수 결정**으로 올리고 추천값을 "보안 digest 집합에서 `commit-graph`를 제외하고 관측 축(기록만)으로 강등"으로 확정(정본 G19 개정, `D:L256`·`D:L636`). `info/grafts`·`shallow`도 사용자 `fetch --unshallow`/`--depth`로 바뀌는 값이므로 같은 검토. 남기는 것은 `refs/replace/`·`alternates`·repo `config`+include·`hooks/`·`info/attributes`(G21). S-M6를 1a 결정의 입력이 아니라 **사후 확인**으로 돌린다.

### A8. high / `MW:L143`·`L158`·`L198`·`L326`(GM3/D-M3) / 동료 협업의 false block은 "D-M3 전까지 수용"이 아니라 1a 결정이어야 하고, `settings.local.json` 안은 int ws에 등록 파일이 없는 문제를 다루지 않았다
- 주장: 현행 결정은 host 등록이 **기계 로컬 절대 경로**(`PK:L465` P6, `PK:L278-281` §4.8)이고 `.claude/settings.json`은 흔히 tracked다. 동료가 자기 경로로 install한 파일을 commit → 내가 pull(허용 HEAD 이동) → `hook_integrity` → `abort` → `install` → `start --reuse-existing-worktree`(`MW:L158`, `MW:L198`). 그 다음 내가 install한 파일이 dirty → commit → 동료가 같은 일을 겪는다. 이것은 "협업에서 가끔 나는 false block"이 아니라 **팀이 설치 파일을 번갈아 덮어쓰는 ping-pong**이고, 매번 run을 잃는다. 제안이 추천한 `settings.local.json`(untracked)은 또 다른 구멍이 있다: linked worktree(int ws)는 `.agent-flow/`를 받지 않고 "host hook 등록"을 받는다(`PK:L185`, P17 — `ws.allocated.host_registrations{file: digest}`). int ws의 등록이 **어느 파일에 어떤 내용으로** 생기는지, untracked 파일을 int ws에 carry하는 규칙이 있는지 제안·packaging 어디에도 없다. `$CLAUDE_PROJECT_DIR` 상대 등록은 "worktree 세션에서도 main checkout"(`PK:L32`)이라 int ws 세션에서 leader symlink를 가리키므로 int ws에 tracked 파일 그대로 두어도 동작한다 — 이쪽이 carry 규칙 없이 성립한다.
- 근거: `MW:L143`, `MW:L158`, `MW:L198`, `MW:L326`, `PK:L32`, `PK:L185`, `PK:L278-281`, `PK:L465`, `test_hook_integrity.py:45-48`(v1도 절대 경로 등록).
- 대안: D-M3를 1a 결정으로 당기고 추천을 **`"$CLAUDE_PROJECT_DIR"/.agent-flow/bin/af` 상대 등록 + 실행 시 realpath·digest 검증**으로 바꾼다(env 확장은 Claude Code hook 문서가 지원 `[추정]`; Codex/OMP 대응물은 R12). hook integrity 비교는 "등록 문자열 == 기록 문자열"이 아니라 "정규화된 등록 형태 ∈ 허용 형태 집합(절대·상대 둘)"으로 두어 동료의 commit이 내 기록과 달라도 위반이 아니게 한다(#100·#103 "기록과 다르면 위반"은 **치환·추가·삭제**를 잡는 것이 목적이므로 형태 정규화는 계약 안). 1a guard: `test_registration_file_committed_by_another_machine_is_not_an_integrity_violation`.

### A9. high / `MW:L18`·`L137`·`L193`·`L234`(T9) / leader에서 run ≥2일 때 `status`의 **v1 바이트 호환 `status_json`** 출력이 정의되지 않았다 — hook이 첫 run에 암묵 bind하거나 아무 run에도 bind하지 않는다
- 주장: binding은 lifecycle 출력의 `status_json:`/`next_command: … --worktree <name>` 줄에서만 생기고(`MW:L46`, `test_host_write_boundary.py:1891`), `status_json`은 v1 키 집합 그대로이며 새 키를 만들지 않는다(`D:L189` "`run.status`·`worktree` 같은 새 키를 만들지 않는다"). 제안은 "`status`는 전부 나열(읽기 전용)"(`MW:L137`)이라고만 했다. 나열을 `status_json:` 줄 M개로 내면 bind hook은 첫 줄(또는 마지막 줄)로 bind한다 — 제안이 금지한 **암묵 selector**(#136, `MW:L18`)가 hook 층에서 되살아난다. 줄을 내지 않으면 v1 skill의 "status 출력으로 run id·checkout 식별"(`skills/agent-flow/SKILL.md:24-26`) 경로가 끊긴다. T9는 `continue`만 다루고 `status`의 출력 형태를 단정하지 않는다.
- 근거: `MW:L46`, `MW:L137`, `MW:L193`, `MW:L234`, `D:L189`, `test_host_write_boundary.py:1889-1900`, `skills/agent-flow/SKILL.md:24-26`.
- 대안: leader에서 활성 run ≥2이면 `status`는 **binding 줄(`status_json:`·`next_command:`)을 내지 않고** `detail`/`report` 형식의 목록만 낸다(각 행에 `af status --worktree int-<run>`). `--worktree`/`--run` 지정 시에만 단일 run의 v1 호환 출력. guard: `test_leader_status_with_two_runs_emits_no_binding_line`. entry skill 문구 갱신을 §11에 추가(지금은 정본 절만 열거).

### A10. medium / `MW:L15`(K-M4)·`L136`·`L139` / binding 검증 조건 "run 비종결(projection)"은 hook이 ledger를 읽어야 성립하고, "survey는 claim만 읽는다"와 어긋난다; stale claim은 `abort` 재실행을 사람이 알아야 한다
- 주장: K-M4 유효 조건 첫 항은 "run 비종결(projection)"(`MW:L15`, `MW:L139`)인데 §3.2는 "hook survey는 claim만 읽고(빠름)"(`MW:L136`)라 한다. projection을 hook이 매 호출 계산하면 ledger 전수 읽기(수천 레코드)가 PreToolUse 경로에 들어와 §7.3 예산을 흔든다. tail만 보면 `run.blocked`는 비종결이라 괜찮지만 그렇게 적혀 있지 않다. 또 "stale claim(abort가 append 뒤 claim 제거 전에 죽음)은 활성으로 보호 + 다음 `abort` 재실행이 멱등 제거"(`MW:L136`)인데 그 상태에서 `install`은 durable 판정(claim ∨ ledger tail)으로 계속 차단되고(`D:L538`), 사용자는 "run은 aborted인데 install이 안 된다"를 보게 된다. `status`가 "claim stale — `abort` 재실행"을 보여 준다는 문장이 없다 — 이것이 바로 사용자가 말한 "status 수동 복구"의 모양이다.
- 근거: `MW:L15`, `MW:L136`, `MW:L139`, `D:L265`, `D:L538`.
- 대안: 유효 조건을 "claim 존재(= 활성의 표면)"로만 두고 projection은 `continue`가 본다. stale claim은 (i) `status`가 `run aborted / claim stale → af abort --run <id>` 안내, (ii) `abort`가 아니라 **`continue`**(모든 blocked에서 통과하는 복구 동사)가 종결 run의 claim을 멱등 제거하도록 하면 명령 하나로 닫힌다. recovery matrix 상태로 추가.

### A11. medium / `MW:L177`·`L195`·`L184`(§4.2) / G24의 `abort` 경로는 packaging r1 이후 과잉이다 — claim은 ledger에서 재유도할 수 있는 "캐시"인데 처분표가 run 손실로 둔다
- 주장: §4.2는 런타임 기록(claim 포함)을 "캐시 또는 untrusted … 없음에서 다시 채우는 경로는 lifecycle 명령 출력 하나"라고 선언한다(`MW:L184`). 그런데 §4.1은 `.agent-flow/`·claim 소실을 `abort → install → start --reuse`로 처분했다(`MW:L177`, `MW:L195`). packaging r1 뒤 `git clean -fdx`가 지우는 것은 편집 자산(`profiles/`·`skills/`·`templates/`·symlink)과 런타임 기록뿐이고 실행 표면·ledger·bundle 사본·int ws는 남는다(`PK:L306-307`, `PK:L175-181`, `D:L536` "bundle 사본으로 끝까지 돈다"). 등록 명령은 `<common>` 절대 경로라 hook도 살아 있다. 즉 **run을 끝까지 돌릴 재료가 전부 있는데** install 차단(#216 예외 없음) 때문에 편집 자산이 없다는 이유로 abort한다. claim 하나만 사라진 경우(`rm -rf .agent-flow/runs`)도 같은 경로를 탄다.
- 근거: `MW:L177`, `MW:L184`, `MW:L195`, `PK:L160-181`, `PK:L306-307`, `D:L523`, `D:L536`, `SG:L183-189`.
- 대안: (i) claim·binding·stamp cache를 **runtime root**(`<common>/agent-flow/`)로 옮기면 `git clean`이 닿지 않는다(v1 형식 claim 위치를 바꾸는 것이므로 `select_checkout`·#152·#116 guard 영향 확인 필요 — 1a 결정 항목으로). (ii) 못 옮기면 `continue`가 ledger의 `ws.allocated`(int ws)에서 claim을 재생성(§14.1 "worktree 부재 → 재생성"과 같은 멱등 효과). 편집 자산 소실은 `hook_integrity`가 아니라 "bundle 사본으로 계속 + `status` 배너"로 강등할 수 있는지 G24를 재검토. G24 추천의 출발점(C3)은 ledger 소실 우려였고 그것은 이미 해소됐다.

### A12. medium / `MW:L175`·`L202`(Σ 금지 단계) / Σ가 금지한 "`.git/` 아래 파일 삭제"·"`kill`"이 필요한 **흔한** 상태 두 가지가 처분표에 없다
- 주장: (1) **stale `index.lock`**: Claude의 Bash timeout·subagent 병렬 `git add`가 killed되면 `<common>/worktrees/int-<run>/index.lock`이 남고 이후 모든 git이 실패한다(v1도 이 경로를 알았다: `test_worktree_isolation.py:912-920`, `:3075-3085`는 관측 재시도만 다룸). 1단계 int ws의 index는 worker 소유라 제어기가 치우지 않는다. 사용자의 전형적 수동 복구(`rm .git/worktrees/x/index.lock`)는 Σ의 금지 단계(`MW:L202` "`.git/` 아래 파일 … 삭제")라 INV-9가 깨진다. (2) **ledger flock을 쥔 채 멈춘 `af` 프로세스**(SIGSTOP·FUSE I/O·디버거): PID 회수 금지(`LG:L79` #124, `LG:L205` #226)라 제품은 회수하지 않고, `kill`은 Σ 밖이다. 둘 다 "stale lease라는 상태가 없다"(`MW:L175`)의 반례다(lease는 없지만 **살아 있는 holder**가 있다).
- 근거: `MW:L175`, `MW:L202`, `test_worktree_isolation.py:912-920`, `LG:L78`(#123), `LG:L79`, `LG:L205`.
- 대안: (1) index.lock: `continue` 관측이 int ws gitdir의 `index.lock`을 **mtime·holder 부재**로 stale 판정해 제거하는 것은 "worker 소유 gitdir"에 대한 제어기 쓰기라 §7.2 허용 집합 안이지만 레이스가 있다 — 1단계는 "**`status`가 stale lock을 보고하고 제거 명령을 Σ에 넣을지**"를 결정 항목(D-M11)으로. (2) 멈춘 holder: Σ에 "환경 조치(디스크 확보·프로세스 종료)" 범주를 두고 `status`가 lock holder `(pid, start_time)`을 보고한다. INV-9 문장을 "Σ ∪ 환경 조치"로 정직하게 쓴다.

### A13. medium / `MW:L89`(§2.2 허용)·`L112`·`L244`(S-M1)·`L324`(D-M1) / 사용자 요구의 1순위("병렬로 시키면 작업이 깨진다")에 대해 1단계가 **아무것도 막지 않는다**는 사실이 결정 항목에 없다
- 주장: K-M1/D-M1은 subagent를 허용하고 같은 ws 안 충돌을 "attempt 내부 문제, 제품은 분리하지 않는다"(`MW:L89`)로 둔다. 부록 A의 staging 섞임(`EP:L261`)과 함께 더 흔한 깨짐은 **같은 checkout의 `index.lock` 경합**(두 subagent가 동시에 `git add`/`commit` → 한쪽 "Unable to create index.lock")이다. 사용자가 "hook 때문인지"라고 의심한 증상은 hook이 아니라 이것일 가능성이 높다 `[추정]`. 1단계는 `max_tasks: 1`이라 병렬 쓰기 작업을 안전하게 할 방법이 **없고**, 제안은 그것을 "분리를 원하면 plan task로(3단계)"라고만 적었다. 이 사실은 사용자가 D-M1을 판단하는 데 필요한 정보인데 D-M1 행(`MW:L324`)에는 없다.
- 근거: `MW:L89`, `MW:L112`, `MW:L244`, `MW:L324`, `EP:L261-262`, `EP:L49`.
- 대안: D-M1에 다음을 명시: "1단계: subagent 병렬은 **읽기·분석·검증 분담**에만 안전하고 쓰기 분담은 보호되지 않는다(배너·entry skill 규칙: '한 ws에서 쓰기 작업을 subagent에 병렬 분담하지 말 것')". C-multi S-M1 판정에 `index.lock` 실패 수·staging 혼입(한 commit에 다른 subagent의 파일) 수를 추가. 3단계 `fan_out`이 제품 답이라는 문장을 D-M1 추천에 넣는다.

### A14. medium / `MW:L115`·`L98` / "병렬 호출 중 사용자 pull → tripwire ×k"는 v1 #165 계약과 어긋난다 — tripwire는 기록된 같은 브랜치 전진을 통과시킨다
- 주장: v1 tripwire는 `assert_leader_unchanged`로 leader HEAD 완화 3조건(같은 브랜치·조상·reflog)을 적용한다(`LG:L100` #165 guard `test_tripwire_accepts_a_same_branch_advance_the_leader_recorded`, `test_host_write_boundary.py:2316-2340` "정상 fast-forward 뒤에 복구 명령이 막혔다"). 따라서 정상 pull에서는 exit 2가 **나지 않는다**. §2.5 행(`MW:L115`)과 §2.3(`MW:L98`)의 "k번 exit 2"는 status 축 변경(사용자 편집)에만 맞다. 그리고 status 축일 때 실제 문제는 다른 데 있다: k개 subagent가 각각 `continue`를 부르면 `leader.observed` k건 + `approval_command` token k개(token은 `observation_seq`에 결속, `D:L189`·`D:L257`)가 생겨 사용자가 어느 token을 승인해야 하는지가 흔들린다. 이전 `observation_seq`의 token 유효성 규칙이 없다.
- 근거: `MW:L98`, `MW:L115`, `D:L189`, `D:L257`, `LG:L100`, `test_host_write_boundary.py:2330-2340`.
- 대안: §2.5 행을 "status 축 편집"으로 정정. token 결속을 `(run, report_digest)`로 두고 `observation_seq`는 기록만 하여 같은 보고 상태의 token은 어느 `continue`가 냈든 1개가 유효하게 한다(#169 "보고된 상태만 재기준선"과 정합). T4(b)에 "`continue` ×3 동시 뒤 유효 token 1개"를 추가.

### A15. medium / `MW:L227`(T2)·`L116` / T2의 단정("append 정확히 1건/round", "나머지 출력은 같은 Decision")은 `continue`의 의미와 맞지 않는다
- 주장: `continue`는 관측 → `leader.observed` 기록 → `next()` → 전이(`edge.taken`)·verify 선기록 등 **여러 레코드**를 append한다(`D:L204`, `D:L225`). 16개 동시 `continue`는 각각 CAS 실패 후 재시도해 `leader.observed`를 16건 남기거나(기록 cadence가 "매 continue"라면), 변화 시만 기록이라면 0~1건이다 — 정본은 `spec.observed`만 "변화 시만"이라 적고 `leader.observed`는 규칙이 없다(`D:L257`). 또 첫 `continue`가 `edge.taken`으로 전진하면 둘째는 재계산 뒤 **다음 노드의 Decision**을 출력하므로 "같은 Decision"이 아니다(INV-2는 같은 ledger에 대한 성질이지 바뀐 ledger에 대한 성질이 아니다). §2.5의 "같은 세션의 `continue` ×2 → 같은 Decision 출력"(`MW:L116`)도 같은 오류.
- 근거: `MW:L116`, `MW:L227`, `D:L204`, `D:L225`, `D:L257`.
- 대안: 정본 §7.2에 `leader.observed` cadence를 명시(추천: 직전 관측과 `(head, status_paths digest, security_digest)`가 다를 때만 — `spec.observed`와 동형). T2 단정을 "레코드 집합이 '한 번의 continue가 만들었을 집합'과 동일(중복·부분 없음), hash chain 유효, **마지막 출력들이 ledger tail 기준으로 재계산한 `af next`와 동일**"로 바꾼다.

### A16. medium / `MW:L228`(T3)·`L239` / T3 kill 주입은 결정적 seam 없이는 비결정적이고, 실행 시간 상한은 근거가 없다
- 주장: "ledger record 경계마다 SIGKILL"은 바이너리에 테스트 전용 주입점(`AF_TEST_KILL_BEFORE=<record type>` 같은 env)이 있어야 결정적이다. 그런 seam은 제품 바이너리에 들어가고 INV-1("`next()`는 env를 읽지 않는다")과 충돌하지 않게 IO 층에만 두어야 한다 — 제안에 언급이 없다. "PR당 2분"(`MW:L239`)은 T6(M=4×16×2 worktree 생성)·T1(×32 프로세스)·recovery matrix(~60 상태 × fixture 생성)를 합친 추정 없이 적힌 수치다.
- 근거: `MW:L228`, `MW:L239`, `MW:L384`, `D:L169`.
- 대안: seam을 `af-io` crate의 append 경로에만 두고 clippy/deny로 `af-core` 접근 금지(packaging K10 구조 활용). 상한은 첫 PR에서 실측 뒤 정한다.

### A17. medium / `MW:L21`(K-M10)·`L269-282`(§7) / 1a 범위가 과대하다 — 다중 run 항목은 1a 종료 조건과 무관하다
- 주장: 1a 종료 조건은 "fixture reviewer로 `done`"(`MW:L280`, `D:L670`)이고 단일 run·단일 세션이면 충분하다. 사용자 요구의 직접 원인(세션 내 병렬·세션 교체)에 필요한 것은 T1·T4·T5·T7·T12와 binding 검증·배타성이다. T6(M=4)·T8·T9·T10·다중 run selector·교차 run guard·`leader_ff.skipped`는 1b로 미뤄도 1a 종료 조건을 해치지 않는다. 반면 A7(D-M5)·A8(D-M3)은 제안이 1b/사용자 확인으로 미뤘지만 **1a에서 결정해야** 팀 환경에서 첫 run이 살아남는다.
- 근거: `MW:L21`, `MW:L269-282`, `D:L670`, `MR:L356`.
- 대안: 1a = 세션 내 병렬 + binding 검증/배타성/takeover + D-M3·D-M5 결정 + recovery matrix v0(단일 run 사유). 1b = 다중 run(`--run` selector·T6M·T8·T9·T10·INV-8 guard)·`gc`. 3단계 그대로.

### A18. medium / `MW:L181`·`L52`·`L46` / Claude Code가 hook 설정을 세션 시작 시 스냅샷한다는 host 사실이 빠져 있다 — "hook이 안 도는 세션"은 binding도 tripwire도 없이 조용히 leader에 쓴다
- 주장: Claude Code는 hook 구성을 세션 시작 시 읽고 도중 변경은 반영하지 않는다 `[추정: Claude Code hooks 문서의 "snapshot at startup" 서술 기준; 저장소 안 근거 없음]`. 그러면 `af install` 전에 연 세션, 또는 install 뒤 재시작하지 않은 세션은 hook 0개로 동작한다: bind 없음 → unbound 규칙은 **hook이 없으니 적용되지 않음** → leader·활성 ws에 자유 쓰기, spool 없음, tripwire 없음. 에픽 §2의 "실제 오류"(`EP:L49`) 원인 후보("훅 실패")와 같은 부류다. 제안의 탐지 수단은 `worker.turn_started`(첫 spool 레코드, `D:L292`)뿐인데 그것을 `status`가 "bound 세션의 spool 심장박동 없음"으로 보고한다는 문장이 없다. R12 소유 영역이지만 R13의 "애초에 안 생긴다"를 깨는 경로라 접점 표(§11)에 있어야 한다.
- 근거: `MW:L46`, `MW:L52`, `MW:L181`, `D:L292`, `EP:L49`.
- 대안: §11 접점에 "hook 스냅샷·`doctor`/`status`의 hook 활성 진단(spool 심장박동·bind 요청 흔적)"을 R12 입력으로 추가. install이 "활성 Claude 세션을 재시작하라" 배너를 내는지는 packaging 소유.

### A19. medium / `MW:L140`(K-M8)·`L236`(T11) / 두 supervisor에서 부모가 아닌 supervisor의 관측이 자식의 exit code를 `unknown`으로 선점할 수 있다 — "collect 멱등"은 exit code 보존을 뜻하지 않는다
- 주장: worker는 spawn한 supervisor의 자식이라 다른 supervisor는 `waitpid`할 수 없고 `(pid, start_time)` 생존만 본다(`D:L162`, `D:L223`). A의 자식이 종료 → A가 collect하기 전에 B의 `continue` 관측이 pid 부재를 보고 `task.unknown`을 append → A의 `worker.exited{exit_code}` CAS가 tail 이동으로 실패 → 재계산하면 이미 unknown이라 exit code가 **버려진다**. "`worker.exited` 중복 append는 CAS가 거부"(`MW:L140`)는 이 경우를 멱등이 아니라 **정보 손실**로 만든다. 3단계 항목이지만 K-M8/D-M9를 "확정 제안"으로 두었으므로 지금 적어야 한다.
- 근거: `MW:L140`, `MW:L236`, `D:L162`, `D:L223`, `D:L516`.
- 대안: `task.unknown` 뒤에도 같은 `(attempt, token, pid, start_time)`의 `worker.exited`를 **후행 append 허용**(unknown을 대체하는 관측 fact)하거나, 비부모 관측자는 `worker.started.supervisor`가 살아 있으면 `unknown`을 기록하지 않는다. T11 단정에 "exit code 손실 0"을 추가. `policy.cas_retry` 초과 `blocked(io)`(`MW:L312`)는 진행이 있었던 CAS 실패를 세지 않도록 정의.

### A20. low / `MW:L181`·`L38` / "판정기 예외는 exit 0"을 bind hook에까지 적용하면 "왜 bind가 안 되는지"를 알 길이 없다
- 주장: #203의 exit 0은 **PreToolUse 판정기**가 죽어 셸을 막는 데드락 방지다(`guard-host-worktree.sh:54-57`, `LG:L120`). v1 bind hook은 예외 시 exit 2를 낸다(`bind-host-worktree.py:71-73`) — PostToolUse exit 2는 차단이 아니라 모델에게 보이는 피드백이다. 제안 §4.1 마지막 행은 두 경우를 "판정기 예외 exit 0"으로 합쳤다. bind가 조용히 실패하면 세션은 unbound 안내만 반복 받는다.
- 근거: `MW:L38`, `MW:L181`, `guard-host-worktree.sh:54-57`, `bind-host-worktree.py:71-73`.
- 대안: PreToolUse guard만 exit 0, PostToolUse bind는 실패 사유를 stderr로 내고 exit 2(v1 유지). `test_hook_never_blocks_on_its_own_failure`(`MW:L217`)는 PreToolUse에만.

### A21. low / `MW:L13`·`L102`·`L213`(INV-7 iii) / spool 중복 제거 키 `(session_id, tool_use_id)`는 payload 라벨로 레코드를 버리는 규칙이라 INV-7(iii) 문장과 어긋난다
- 주장: "귀속은 payload로 바뀌지 않는다"고 하면서 payload의 `tool_use_id`가 같으면 뒤 레코드를 버린다. untrusted 진단이라 실해는 작지만 subagent가 위조 `tool_use_id`로 다른 subagent의 레코드를 가릴 수 있다.
- 대안: dedup 키를 `(session_id, agent_id|null, tool_use_id)`로 넓히고 INV-7(iii)을 "attempt 귀속은 라벨로 바뀌지 않는다(레코드 수준 정리는 예외)"로 정정.

### A22. low / `MW:L310`(takeover authorized_by)·`L138` / `authorized_by: human(cli)`은 에이전트가 스스로 부른 takeover에도 붙는다
- 주장: D-R15 유도 규칙(`D:L504`)대로 bound 대화 세션의 호출은 `human(chat)`이 되므로, entry skill이 "unbound면 take-over"를 지시하면 **사람 확인 없이** `human`이 기록된다. §9가 "같은 uid 안에서는 막을 수 없다"고 적은 것은 맞지만 라벨이 거짓이 되는 문제는 별개다.
- 대안: takeover의 principal 값을 `human(chat)`이 아니라 `session(cli)`로 두고 `recorded_by{kind: agent}`를 함께 기록(이미 있음). C-multi S-M5에서 사용자 확인 유무를 센다.

### A23. low / `MW:L384`·`D:L227` / 사소한 수치·문구
- blocked 사유 enum은 29개(`D:L227` 열거 — `budget … ci_repair_cap`)이지 28이 아니다. `.superseded` binding 파일은 `gc`가 1b라 1a에서 무한 누적(무해하나 명시). `--run <id>`의 "같은 값 허용" 비교 규칙(전체 UUIDv7만, 접두어 불허)을 적는다.

---

## B. 공격 2 — 세션 안 병렬 모델의 구멍 (요약; 세부는 A13·A14·A15·A21)
- 같은 ws 동시 쓰기: **막는 것 없음**(A13). 제안은 이를 정직하게 적었으나 결정 항목에 올리지 않았다.
- `cd`/`git -C`로 다른 checkout 쓰기: 리터럴 경로는 R1이 막고(`LG:L118` #169 leader 복귀 형태), 동적 경로는 leader만 tripwire(`worktree-tripwire.py:68-69`), sibling은 무탐지 — 제안 §2.5·§9 서술과 일치. 단 M≥2(같은 사용자)에서 run A의 subagent가 run B의 int ws에 동적 경로로 쓰면 B의 evidence가 오염되는데 INV-8 문장은 이를 "바꾸지 않는다"로 쓴다(A6).
- spool O_APPEND: 로컬 FS 단일 `write()` ≤ 4 KiB 가정은 ext4/xfs/tmpfs/overlayfs에서 성립 `[추정]`; torn 처리와 `argv_sha256`는 적절. T1의 "torn 0"은 FS 성질 단정이므로 "모든 레코드가 온전 또는 torn으로 집계, 교차 없음"으로 바꾸는 편이 안전(A16과 같은 취지).
- tripwire 비귀속 인정: 설계로 옳다. 결과(k번 안내 → k개 `continue` → k개 token)의 UX는 A14.

## C. 공격 3 — 다중 run·동료 (요약; 세부는 A3·A4·A7·A8·A9·A19)
- `--take-over` 의미론: 원 세션이 살아 있을 때의 처리(옛 token 유지, ping-pong)는 A5; 프로토콜 자체는 A2; 단일 세션 이동은 A4.
- `--run` 필수화 UX: `next_command`가 항상 `--worktree`를 싣고 int ws 안은 고정이므로 사람이 `--run`을 칠 일은 leader의 수동 `continue`/`abort`뿐 — 수용 가능. 다만 `status` 출력 형태(A9)가 먼저다.
- CAS 경쟁: double-spawn은 막힌다; exit code 선점(A19)과 `cas_retry` 오분류가 남는다.
- D-M3 공유 등록 파일: 정상 협업에서 false block **난다**(A8) — 1a 결정.

## D. 공격 4 — AGENTS.md 대조
- **lifecycle 면제 4동사**: `--take-over`·`--run`은 `continue`/`abort`의 옵션이라 동사 집합은 불변(`test_lifecycle_exemption_stays_narrow`, `test_host_write_boundary.py:2284-2297`). 다만 v1 면제의 근거는 "워커가 **자기** 런을 진행시키는 명령"(`:2285-2290` docstring)이고 `--take-over`는 **남의** binding을 대체하므로 의미상 확장이다. 위반은 아니나 `test_cli_options_that_could_name_a_checkout_are_classified`에 `--run`을 넣는 것 외에 `--take-over` 전용 guard(unbound 호출자 + 명시 `--worktree` 필수 + bound 세션은 거부 또는 A4(a))가 필요하다. A3를 고치지 않으면 "면제된 `continue`가 남의 run을 전진시킨다"가 실제 확장이 된다.
- **사전 차단 2규칙**: 새 규칙 없음. PreToolUse 안내 문구에 결속 세션 id를 넣는 것은 판정이 아니라 출력이라 규칙 안.
- **자기 신고 금지**: `agent_id`·`attempt_hint`·spool은 라벨·진단으로만 — 준수. 예외는 A22의 `authorized_by` 라벨.
- **PID 회수 금지(#124·#140·#226)**: 준수. 세션 liveness 추정 takeover 기각(`MW:L296`)은 옳다. 다만 그 결과인 "멈춘 holder는 사람이 죽인다"를 Σ에 적지 않아 INV-9와 충돌(A12).
- **손상을 빈 상태로 읽지 않음**: 준수(`MW:L148`).

## E. 공격 5 — 시험 설계 (요약; 세부는 A1·A14·A15·A16)
- 판정 가능성: recovery matrix는 A1 재정의 전에는 공허. T2·T7 단정은 설계와 불일치(A15·A2). T4(b) "≥1"은 의도적 비결정이라 수용.
- 비결정성: T1(FS 성질)·T3(seam 없음)·T6(디스크). C-multi는 모델 호출이라 사전등록·`inconclusive` 허용(§6.2 골격은 midrun C-mid와 같아 적절).
- 비용: S-M7(컨테이너 2개·remote)·S-M9(Codex/OMP)는 1b 이후이고 예산 항목이 없다.
- "수동 복구 0" 완전성: 상태 생성기가 "설계가 이름 붙인 상태"만 만든다(`MW:L261`). 사용자가 실제로 겪는 것은 이름 없는 상태(index.lock, hook 미적재, stale claim)다 — A10·A12·A18을 상태로 추가하고, 운영 지표 `resolved_by: none`을 "이름 없는 상태 발견" 신호로 쓴다는 문장을 §4.4에 넣는다.

## F. 공격 6 — 롤아웃·빠진 결정
- 롤아웃 현실성: A17.
- 빠진 결정(D-M11 이후로 제안):
  - **D-M11** stale git lock(`index.lock`)·멈춘 lock holder의 처분(Σ 확장 여부) — A12.
  - **D-M12** leader `status`의 다중 run 출력 형태(binding 줄 생략) — A9.
  - **D-M13** 둘째 세션 `continue`(비-takeover)·비면제 명령의 run 전진 허용 여부와 판정 주체 — A3.
  - **D-M14** takeover = attempt 회전 여부 — A5(A2의 해법과 묶음).
  - **D-M15** 같은 세션의 명시 이동(`--take-over` from bound) 지원 여부 — A4.
  - **D-M16** claim·binding·stamp cache의 위치(runtime root 이전)와 G24 재검토 — A11.
  - **D-M17** `leader.observed` 기록 cadence·token 결속 — A14·A15.
  - **D-M18** 1단계 "subagent 쓰기 분담 비보호" 명시와 skill 규칙 — A13.
  - R12 접점 추가: hook 스냅샷·hook 활성 진단 — A18.

---

## G. 결정 항목 판정

| # | 항목 | 판정 | 조건·사유 |
|---|---|---|---|
| D-M1 | subagent 허용·부모 attempt 귀속 | **수정 후 채택** | 모델은 옳다. 1단계에서 쓰기 분담이 **보호되지 않음**을 결정문·배너·entry skill 규칙으로 명시하고 S-M1 판정에 index.lock 실패·staging 혼입을 추가(A13). `agent_id` 결측 null·binding 키 비포함은 채택 |
| D-M2 | checkout당 live binding ≤1 + `--take-over` | **수정 후 채택** | 배타성(INV-7 ii)은 채택. takeover 프로토콜은 재설계(A2: 티켓은 runtime 기록, 교체는 hook, 감사는 `continue` 관측 fact — 또는 attempt 회전 A5). 둘째 세션의 비-takeover `continue`가 run을 전진시키지 않도록 정의(A3). 단일 세션 이동의 지원/미지원 명시(A4). 1a nonce 위조 방지 규칙 명시 |
| D-M3 | 공유 등록 파일 경로 이식성 | **수정 후 채택(1a 결정으로 승격)** | 추천을 `"$CLAUDE_PROJECT_DIR"` 상대 등록 + realpath·digest 검증 + 형태 정규화 비교로 바꾼다. `settings.local.json`은 int ws carry 규칙이 없어 단독으로는 불가(A8). "현행 유지 + 진단"은 기각(팀 ping-pong) |
| D-M4 | 활성 run 중 leader의 unbound 세션 쓰기 차단 유지 | **채택** | v1 #65 유지. 차단 메시지에 결속 세션 id·bind 시각·출구 3개를 넣는 것을 조건으로. ack 폭증은 C-multi로 측정 |
| D-M5 | commit-graph와 사용자 `git gc` | **수정 후 채택(1a 결정으로 승격)** | 추천값(digest 집합 제외 또는 관측 축 강등) 채택. 추가 근거: int ws 안 host 세션의 `gc --auto`가 같은 차단을 **자기 유발**한다(A7). `grafts`·`shallow`도 같이 검토 |
| D-M6 | M≥2의 `leader_ff: on_done` | **채택** | ff 조건 불충족 시 `leader_ff.skipped` fact, run은 DONE. 기본 `never` 유지 |
| D-M7 | recovery matrix·C-multi 위치와 1a 범위 | **수정 후 채택** | 위치는 채택. INV-9를 resume-closed / abort-only 2층으로 재정의하고 abort-only 집합을 고정 열거(A1). 1a matrix에 이름 없는 상태(stale claim·index.lock·hook 미적재)를 추가(A10·A12·A18) |
| D-M8 | port 풀 repo 범위 | **채택** | 3단계 |
| D-M9 | 두 supervisor는 CAS만 | **수정 후 채택** | lock 추가 안 함은 채택. 비부모 관측자의 `task.unknown`이 exit code를 선점하지 않게 후행 `worker.exited` 허용 또는 관측 유예(A19). `cas_retry`는 진행 있는 실패를 세지 않음 |
| D-M10 | `SubagentStart` render 등록 | **채택** | 1b probe 뒤 |

## H. 원장 처분표(§12)에 대한 의견
- `#65·#86 유지`: A4(a)를 택하면 `#65 — 변경(명시 이동 허용)`으로 적어야 한다.
- `#87·#89 유지`: A3를 고치지 않으면 "복구 명령 항상 통과"가 "남의 run 전진"을 포함하게 되어 #89의 취지(풀 수 없는 마커 없음)와는 무관하지만 #65의 취지(sibling 보호)와 충돌한다.
- `#100·#103 유지`: A8의 형태 정규화 비교는 "기록과 다르면 위반"의 **의미 범위**(치환·추가·삭제·placement)를 유지하므로 유지로 둘 수 있으나 PR 본문에 사유를 적어야 한다.
- `#203 유지`: A20 — bind hook은 exit 2 유지가 v1 사실이다.
- 신규 GM1·GM2·GM3: 동의. GM4(stale git lock)·GM5(hook 스냅샷)·GM6(다중 run `status` 출력)을 추가 권고.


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
