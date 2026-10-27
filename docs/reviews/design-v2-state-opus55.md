# 슬라이스 S 적대적 리뷰: 설계 v2 §3–§6, §10–§12, §15–§17

표기: `D:N`은 `docs/design/agent-flow-v2-design.md`의 N행입니다. `T/`는 `references/v1@b421c977/tests/`, `S/`는 `/tmp/af468/repo/src/agent_flow/`(b421c977), `H:`는 `/tmp/af468/arm/arm_compare.py`를 가리킵니다.

## 1. 핵심 판정
- §18은 계약을 "유지"한다고 적었지만, v1 코드·guard와 반대로 동작하는 곳이 최소 7곳입니다. ① `blocked`의 유일한 출구인 `af reconcile`이 lifecycle 면제 밖에 있어 drift 상태에서 막힙니다(#87·#89). ② 활성 run 중 install을 허용합니다(#216). ③ review cap을 다 써도 done으로 통과합니다(#178).
- 설계 내부에도 결함이 있습니다. attempt token이 결정론적인데 spawn 뒤에 append하므로 fencing이 성립하지 않습니다. 상태 기계에 간선이 빠져 있습니다. L1의 (e)(f)는 Stop hook으로 구현할 수 없습니다.
- L1은 사실상 "V + 커밋 sha 재검증 + clean tree + cap 통과 금지"입니다. ledger는 쓰이지 않습니다.

## 2. 원장 충돌 표

| 원장 #N(심각도) | 계약 요지 | 설계 § | 깨지는 방식 | guard | 대안 |
|---|---|---|---|---|---|
| #87·#89·#165·#222 (critical) | 복구 명령은 모든 blocked 상태에서 통과해야 한다. lifecycle 면제는 `{continue,run,start,status}`로 고정한다 | §6 D:188-189 "reconcile·abort 복구(항상 통과)", D:194. §4.1 D:133 | bound 세션의 비-lifecycle 명령은 `assert_leader_unchanged`를 먼저 통과해야 합니다(`S/core/host_write_boundary.py:673-691`). `af reconcile`은 면제 밖이므로 leader branch 전환·reset drift 상태에서 차단됩니다. 그런데 `blocked→executing` 간선은 reconcile 하나뿐(D:133)이라 교착이 됩니다. reconcile을 면제 집합에 넣으면 frozenset 동치 단정이 깨집니다 | `T/test_host_write_boundary.py:2314` `test_recovery_command_passes_in_every_blocked_state`, `:2282` `test_lifecycle_exemption_stays_narrow` | 관측은 `status` 동사 아래 read-only로 둡니다. 사실 기록과 전진은 `continue` 안에서 합니다. 4개 동사 밖으로 복구를 내보내지 않습니다 |
| #87·#89·#371·#372 (critical) | lifecycle 인식과 own-abort 특권은 설치된 launcher 기준이다 | §6 D:181-189 `af …` | 인식기는 argv[0]∈{`agent-flow`,`agent-flow-kit`} 또는 `<root>/.agent-flow/bin/agent-flow`만 받습니다(`S/core/host_write_boundary.py:2536-2539`). own-abort는 정확히 그 경로만 받습니다(`:818`). `af`가 별도 실행 파일이면 status·continue·start가 모두 면제를 잃고, unbound 세션은 binding을 세울 수 없습니다. 설계에는 `af`와 `agent-flow`의 관계가 정의되어 있지 않습니다. 같은 문서에 `agent-flow run-command`(D:240대)도 함께 등장합니다 | `T/test_host_write_boundary.py:1820` `test_unbound_lifecycle_command_is_allowed_to_establish_binding`, #372 `test_installed_launcher_is_never_judged_stricter_than_the_bare_name` | `af`를 설치 launcher 한 벌의 alias로 둡니다. 인식기를 바꿀 경우 #372 동치 테스트와 함께 바꿉니다 |
| #371 (high) | abort는 자기 worktree의 run만 닫는다 | §6 D:189, §7.1 | v1은 worktree와 run이 1:1입니다. v2는 run 하나에 task worktree가 N개입니다. 따라서 task worktree의 worker가 `af abort`를 부르면 형제 worker와 integration까지 종료됩니다. "own run"의 의미가 넓어져 특권이 확대됩니다 | `test_packaged_canonical_abort_recovers_only_its_bound_run`, `test_abort_closes_another_worktree_run_only_from_the_leader` | task worktree에서의 abort는 거부하거나 attempt cancel로 한정합니다. run abort는 host/integration/leader에서만 허용합니다 |
| #216·#226·#368 (critical) | 활성 run이 있으면 install은 프로젝트 쓰기 전에 거부된다. install과 run은 상호배제다 | §15 D:368 "완화" | v1은 run 중 runtime·hook·profile이 바뀌지 않게 ① definition pin과 ② install 차단(`S/core/installation.py:71-82`)을 함께 씁니다. v2는 ②를 없애면서 bundle에는 composition·스킬만 넣습니다(D:297). 그래서 `next()`·validator·verify-done·hook(`af record`)·profile이 run 도중 바뀝니다. INV-2는 바이너리 버전마다만 성립합니다 | `T/test_custom_skill_install.py:4598` `test_active_run_blocks_install_before_any_project_write` | 차단을 유지합니다. 완화하려면 run마다 `af` runtime·hook·profile 사본을 pin합니다 |
| #224·#265·#180 (high) | pin한 정의로만 재개한다. 무효 pin은 fallback 없이 fail-closed이고 새 승인을 받지 못한다. YAML 원문과 권한 표식을 보존한다 | §4.2 D:143 `bundle` drift, §10.2 D:307 | bundle digest가 맞지 않으면 "drift fact로 기록, 이전 verify만 제외"로 처리해 계속 진행합니다. v1은 `WorkflowDefinitionPinError` "start a new run"으로 멈춥니다. 호환 로더 경로에서 `source_bytes`와 `kit_owned` 보존이 정의되어 있지 않습니다 | `T/test_workflow_pin.py:73` `…preserves_full_definition…`, `:171` `…never_falls_back…`, `:244` `…cannot_acquire_new_approval`, `T/test_run_cursor_and_transitions.py:129` | bundle 불일치는 `blocked(bundle_invalid)`로 하고 새 approval을 금지합니다. bundle에 YAML 원문과 권한 표식을 넣습니다 |
| #178·#287 (high) | rejection collector는 3라운드에서 **막혀야** 한다 | §4.1 D:130 `review.rounds≤cap`, §9 D:266 | 3라운드째 request-changes도 `rounds≤cap`을 만족하므로 done이 됩니다. cap의 의미가 차단에서 통과로 뒤집혔습니다 | `T/test_cli.py:1694-1738` (4번째 rejection을 `(1, True)`로 차단) | cap에 닿으면 `blocked(review_cap)`으로 둡니다 |
| #25·#28·#30·#216 (high) | 승인은 독립 reviewer 2명 이상의 유효 증거로만 한다 | D:47 "advisory", D:266 "2+ 유지" | done 조건(D:130)에 approve가 없습니다. reviewer가 0명이어도 done이 됩니다. "유지"는 실행 수일 뿐이고 승인 계약은 사라졌습니다 | `T/test_runner_smoke.py:2921` `test_default_final_review_approve_requires_two_reviewers` | §18에 계약 변경으로 명시하고 #409 측정 전에는 B/C/D 의미를 유지합니다 |
| #118·#134 (high) | `test:`는 이름이 같은 성공 실행, `symbol:`은 변경 파일의 추가 줄, `manual`은 승인 record다. verify는 정확히 1개이고 `none`은 거부한다 | §9 D:262-267, §10.2 D:303 | v2의 evidence 타입에는 symbol/diff 증거가 없습니다. verify는 profile 고정 명령이라 test 이름과 연결되지 않습니다. 없는 테스트 이름도 전체 suite가 통과하면 충족될 수 있습니다. V의 "SPEC auto"는 verifier가 없는 criterion입니다 | `T/test_design_value_check.py:140,257,337`, `T/test_design_ledger.py:543,669` | `evidence.spec{kind: test(JUnit 이름 대조)\|symbol(diff)\|manual(approval seq)}`을 추가하고 criterion마다 verifier 1개를 강제합니다 |
| #162·#370 (high) | 초기 SPEC은 별도 승인 없이 baseline이다. delta는 대화 승인 뒤 agent가 run-local로 confirm한다. 터미널 실행을 요구하지 않는다. bound 세션은 `spec approve/confirm`을 쓸 수 있다 | D:126 `by=human\|harness`, D:331 agent 승인 거부, D:341 "기존 계약" | "agent 금지"는 제품 계약이 아니라 #409 harness 프롬프트 규칙입니다(`H:364-365`). 제품에서는 spec_pending 교착이 되거나 #162가 금지한 터미널 승인을 강요하게 됩니다. `actor.kind`는 호출자가 스스로 신고하는 값이라 I3 감사가 비어 있습니다 | `T/test_design_ledger.py:154`, `T/test_host_write_boundary.py:2721` | 제품에서는 `actor=agent, basis=chat_confirmed`로 기록합니다. 사람이 했다는 출처를 주장하지 않습니다 |
| #291·#290·#216 (high) | token은 `approval_command`에만 둔다. 표시된 artifact만 승인한다. binding은 줄 머리의 `next_command:`로만 한다 | §5 D:168 | v1 키는 `status,run,task,current_phase,reason,detail,required_artifact,report,next_command(+approval_command)`입니다(`S/core/workflow_status.py:10-25`). 설계가 든 `run.status`와 `worktree`는 v1 키가 아닙니다. binding은 stdout의 `status_json:`과 `next_command` 안의 `--worktree`를 요구합니다(`host_write_boundary.py:97-99,550-553`). projection **파일**에는 세션 출처가 없습니다. harness는 `approval_command.startswith("agent-flow continue ")`일 때만 승인하고(`H:2617-2626`), 자기 승인 정규식도 `agent-flow\S*`입니다(`H:278-280`) | `T/test_approval_status.py:23-78` | v1 payload와 emitter를 바이트 단위로 재사용합니다. `approval_command = next_command + --approve TOKEN`으로 하고, token은 (run, attempt, 표시 artifact digest…
| #102·#326·#181 (high) | 명령 증거는 관측 기반이어야 하며, 주장자가 쓴 결과는 증거가 아니다 | D:48, D:110, D:186, D:339 | `af record`는 bearer token으로 위임됩니다. worker의 Bash가 token을 읽으면 `evidence.command exit_code=0`을 제출할 수 있습니다 `[추정: hook과 Bash가 같은 CLI 프로세스 트리를 공유]` | `T/test_skill_use_evidence.py:312`, `test_hand_written_green_does_not_route_green` | hook 기록은 routing 전용(untrusted)으로만 쓰고, gate는 제어기가 직접 관측한 fact로만 판정합니다 |
| #100·#103 (medium) | 무결성 gate가 먼저 판정한다. 복구 명령은 상태를 전진시키지 않는다 | D:142 reconcile→`evidenced`, D:188 | "항상 통과"하는 reconcile이 transcript·HEAD 대조로 `evidenced`를 판정합니다. 무결성이 깨진 상태에서도 run이 전진하고, 근거인 transcript는 에이전트가 쓸 수 있는 바이트입니다 | `test_recovery_commands_survive_a_hook_integrity_violation`, `test_runner_gate_precedes_every_leader_snapshot` | reconcile의 결과를 `failed`/`unknown`으로만 제한합니다 |
| #109·#95·#362·#135·#227·#273 (medium) | local skill은 배치만으로 활성화된다. profile·계획 경로 기반으로 결정론적 라우팅을 한다 | §10.1 D:296, §11 | validator가 registry `eval_status∈{default,optional}`가 아닌 스킬을 거부합니다. local skill은 측정할 수 없으므로 붙일 수 없습니다. profile 라우팅에 대한 언급이 없습니다 | `test_project_local_skill_without_declarations_still_activates`, `test_tanstack_form_capability_routes_only_for_react_web` | modifier gate와 profile 라우팅(필수 읽기)을 분리하고, 후자는 v1 그대로 둡니다 |
| #232·#344 (medium) | reviewer는 checkout 지시가 자동 주입되지 않는 독립 입력만 받는다 | D:256 SessionStart render, D:257 handoff `decisions[].text`, D:338 | 새 SessionStart hook은 모든 host용 MANAGED 목록에 들어갑니다. Codex reviewer 세션에서도 실행되면 author의 handoff 서술이 reviewer에게 주입됩니다 `[추정]` | `T/test_reviewer_launch_policy.py:144`, `:244` | attempt token이나 worker 표식이 없으면 render가 빈 출력을 내게 하고, guard를 추가합니다 |

## 3. 설계 내부 결함 표

| ID·심각도 | 설계 § | 주장 | 반박 근거 | 대안 |
|---|---|---|---|---|
| D1 critical | §3 D:110, §6 D:193, §14.1 D:350-351 | token fencing으로 이전 attempt를 거부한다 | token=HMAC(secret, task, attempt)는 결정론입니다. pid를 알아야 하므로 spawn 뒤에 `worker.started`를 append합니다. 제어기가 그 사이에 죽으면 D:350에 따라 같은 Decision이 다시 계산되고 attempt k가 재spawn됩니다. 그러면 같은 token을 가진 worker가 둘이 되어 INV-4와 fencing이 함께 깨집니다. CAS 경합에서 진 쪽도 같습니다 | `attempt.reserved(nonce)`를 CAS로 append한 뒤 spawn합니다(§22 moru 2단계 claim 그대로). token에 nonce를 포함합니다 |
| D2 critical | D:48 단일 writer, D:159, D:339 "token 단일 사용" | worker 범위 밖 ledger에 hook이 `af record`로 제출한다 | provider sandbox는 쓰기 기본 거부입니다(`S/providers/subprocess.py:956-964`). sandbox 안에서 실행되는 hook은 state root에 쓸 수 없습니다. 열어 주면 worker가 ledger에 직접 append할 수 있고, 레코드 hash(D:162-165)는 키 없는 chain이라 재계산할 수 있습니다. 한 attempt가 여러 번 record하므로 "단일 사용" token과 모순됩니다. daemon이 없으면 IPC 경로도 없습니다 | worktree scratch에 spool을 두고 collect 때 제어기가 수집해 `source:hook`(untrusted)로 기록합니다. 아니면 sandbox 밖 키로 MAC를 붙입니다 |
| D3 high | §4.1 D:126-137 | 상태 기계가 결정론적 플로우를 정의한다 | 간선이 빠져 있습니다. `blocked`는 executing에서만 진입하지만, 사유는 verifying(D:266), 모든 상태(D:169, D:357), Stop(D:397)에서 생깁니다. `aborted`는 spec_pending·executing에서만 갈 수 있어 blocked·verifying의 abort가 정의되지 않습니다. 통합 실패·충돌 간선이 없습니다. reconcile이 verifying 상태의 run을 executing으로 되돌립니다 | blocked에 `resume_to`를 두고, `*→aborted`를 추가하고, `integrating→executing(conflict)`·`→blocked(verify_fail)`을 추가합니다 |
| D4 high | D:131, §14.2 D:361, D:388 | 상한으로 폭주를 막는다 | `verifying→planned`에 횟수 상한이 없습니다(상한 목록에 plan_rev가 없음). 가격이 없는 모델은 `usd=null`이라 budget이 끝내 초과되지 않습니다. 이전 리뷰 H11(VERIFY→PLAN 상한 미명시)이 미해결입니다 | `policy.max_plan_revs`를 두고, null 비용은 `blocked(budget_unknown)`으로 합니다 |
| D5 high | INV-1·2 D:148-149 | next()는 순수하므로 결정론이다 | 순수성 자체는 정직한 주장입니다. 다만 결정은 관측 시점의 함수입니다. INV-5(sha 일치)는 효과를 실행하는 시점의 git 확인 없이는 검증할 수 없는데, CAS는 ledger tail만 비교합니다. CLI 인자(`--max-parallel`, `--no-approval`, `--budget`)가 pin된 policy와 다를 때 어느 쪽이 이기는지 정의되어 있지 않습니다 | 효과에 `expected_head`를 달고, 불일치하면 drift fact를 남긴 뒤 다시 계산합니다. CLI 인자는 `policy.override` fact로 기록합니다 |
| D6 high | §9 D:268, §17 D:397 (e)(f) | Stop hook이 `EVAL-STATUS` 출력을 통제한다 | 판정은 controller 최종 메시지에서 파싱합니다(`H:2066-2067`). Stop hook은 차단만 할 수 있어서, cap을 넘긴 뒤에는 모델이 쓴 `complete`가 그대로 남습니다 `[추정: hook이 최종 메시지를 다시 쓸 수 없음]`. (f)를 구현하려면 평가기를 바꿔야 하고, 이는 "R·B·C 불변"과 충돌합니다. 게다가 (f)는 false complete를 기계적으로 낮춥니다 | (f)는 평가기 변경으로 별도 사전등록하고 모든 arm에 같이 적용합니다 |
| D7 high | D:47 vs D:130, D:303 | criteria는 라우팅에만 쓴다 | done 조건이 `criteria⊆evidence`이므로 criteria가 gate 입력입니다. V/L1의 criterion은 과제 텍스트 1개라서 매핑이 공허합니다 | criteria gate를 #118의 verifier 종류로 고정합니다 |
| D8 medium | D:278 vs D:303, D:307 | core 고정 + YAML 1:1 변환 | V는 PLAN·INTEGRATE를 생략합니다("생략 불가"와 모순). full-feature는 phase 24개, `routes:` 11개, `pause_after` 3개에 pr-watch 루프가 있습니다(셸로 집계). core 5개로는 1:1이 될 수 없습니다. B/C/D arm과 제품 경로가 달라져 원칙 7을 위반합니다 | B/C/D는 v1 runner로 고정하고 "1:1"을 철회합니다 |
| D9 medium | §6 표 | 경계 분류 완비 | `af next`(D:49,192,350,451), `render`(D:256), `fsck`(D:357), `metrics`(D:329), `cost`(D:389), `export`(D:382), `supervise`(D:192)가 표에 없습니다. `--run <id>`는 worktree를 넘나드는 새 selector인데, v1은 `run_id`를 비선택자로 분류합니다(`T/test_worktree_isolation.py:2184-2231`) | 표를 완비하고 `--run`을 checked 집합에 넣습니다 |
| D10 medium | D:377 `--no-approval` | CI 모드 | `start`는 unbound 세션에서 면제됩니다(`host_write_boundary.py:654-655`). 에이전트가 `af start --no-approval`로 SPEC 승인을 건너뛸 수 있습니다 | env와 TTY가 없는 CI principal에서만 허용하고, composition의 pin policy가 이기게 합니다 |
| D11 medium | D:368-370, D:339, D:143 | 업그레이드·롤백 중에도 run이 보존된다 | 상위 schema 레코드가 한 번이라도 쓰이면, 다운그레이드 뒤 append-only ledger에서 지울 수 없어 영구 blocked입니다. 롤백 후 재개라는 주장이 틀립니다. bundle pin에 kit digest가 들어가 있으므로 업그레이드할 때마다 모든 in-flight run이 `bundle` drift가 됩니다 | 레코드에 run 시작 schema를 고정하고, kit digest는 drift 대상에서 뺍니다 |
| D12 medium | D:296, D:311-312, D:320 | `enabled.json`만 바꾸면 되고 코드 변경은 없다 | `maintainer/`는 배포되지 않으므로(#230·#317·#339) 설치본 validator가 eval_status를 읽을 수 없습니다. `compositions/`는 `KIT_SOURCE_DIGEST_ROOTS`에 없습니다(`S/core/kit_digest.py:19-30`). 넣으면 enable을 바꿀 때마다 모든 설치본에 stale 경고가 뜨고, 빼면 변조할 수 있습니다 | eval_status를 enabled 목록과 함께 `src/agent_flow`에 배포하고, `af start`는 kit.json 기록 digest와 대조합니다 |
| D13 medium | D:266, D:397(d), `H:72-77` | review는 advisory이고 2명 이상 유지 | 판정 불능은 차단하는데 request-changes는 통과시킵니다. 유인이 뒤집혀 있습니다. V의 reviewer는 `claude -p` 1명이고 "findings로 1회 차단"합니다. 따라서 L1(d)는 V보다 약하고 "2+"와도 모순입니다 | L1의 review는 V와 똑같이 둡니다 |
| D14 low | D:159 vs D:376 | ledger는 "git common dir 쪽"에 둔다 | 실제 경로는 HOME 아래이고 env로 바꿀 수 있습니다. #27의 "git-private"이 아닙니다. HOME을 결정할 수 없을 때의 처리(#315)가 없습니다 | 위치를 하나로 정하고 #315 규칙을 적용합니다 |

## 4. §18 대응표 감사
- **범위.** 머리말(D:406)이 대상을 3개 영역으로 좁혔습니다. 인용된 원장 고유 번호는 35개이고, 원장 고유 항목은 275개입니다(셸 집계). 이번 슬라이스 영역의 커버리지는 workflow-pin 0/3(#224·#237·#239), review-independence 0/10, skills-prompt 0/19, installer 0/35, gates 0/26, evidence-recording 0/4(#196·#210)입니다. approval-spec은 2/8로 #222·#290·#134·#137·#151·#160이 빠졌습니다. hooks-host에서는 #103·#88·#81·#295·#177·#169·#146이 빠졌습니다. lineage 절의 #216·#162·#206·#265도 없습니다.
- **잘못된 "유지".**
  - D:411(#87·#89): reconcile과 abort가 통과하지 못합니다(§2 1·2행).
  - D:418(#19·#27·#29) "install 경로 변경 없음": §15 D:368과 자기모순이고, 위치는 HOME입니다.
  - D:422(#165): `af` 이름 문제로 면제가 사실상 바뀝니다.
  - D:423(#167·#180): #180의 pin drift 보고와 reviewer artifact의 원문 argv 금지가 빠졌습니다.
  - D:426(#118·#291): verifier 종류가 대응되지 않고, 키 이름이 v1과 다릅니다.
  - D:427(#371·#372): own-abort는 정확한 launcher 경로만 받고, task worktree에서 특권이 확대됩니다.
- **조용히 바뀐 계약.** §18에 나오지 않습니다: #178(cap 통과), #25·#28·#30(승인 요건 삭제), #216(install), #162(SPEC 승인 필수화).
- **신규 guard 누락(D:429).** spawn과 append의 순서, plan_rev 상한, status_json 바이트 호환, approval actor 출처, task worktree abort 범위, render hook의 reviewer 차단을 확인하는 guard가 없습니다.

## 5. 우선순위
**반드시 고칠 것.** 순서대로입니다.
1. 복구 경로: reconcile을 4개 동사 안으로 넣고, `af`↔launcher 관계를 정의합니다(#87·#89·#371·#372).
2. D1·D2 fencing과 writer: reserve-then-spawn으로 바꾸고, hook 증거는 untrusted로 둡니다.
3. #216 install 차단을 복원하거나 run마다 runtime을 pin합니다. bundle 불일치는 fail-closed로 합니다(#224).
4. done 조건을 바로잡습니다. cap 도달은 차단(#178)으로 하고, review·SPEC verifier 계약(#25·#28·#118)을 유지하든 명시적으로 폐기하든 하나를 택합니다.
5. status_json의 v1 바이트 호환과 harness 접두어를 맞춥니다(#291, `H:2617`, `H:278`).
6. 상태 기계 간선과 plan_rev 상한을 채웁니다(D3·D4).

**명시적 기각 후보.**
- "YAML 1:1 변환"(D:307). B/C/D는 v1에 고정합니다.
- L1 (e)(f)를 Stop hook으로 구현하는 안.
- 제품 SPEC 승인에 사람 출처를 요구하는 안(#162와 충돌).
- `eval_status` 위치를 `maintainer/`로 두는 안.

**L1의 최소 반증 delta.** L1은 V에서 다음만 다릅니다.
- (a) 커밋 sha 임시 checkout에서 verify를 재실행합니다.
- (b) 미커밋 변경을 허용하지 않습니다.
- (f) cap을 넘겨도 통과시키지 않습니다.

나머지는 V와 같거나 의미가 없습니다. (c)는 auto-SPEC 때문에 (a)와 같습니다. (d)는 V보다 약하고, (e)는 구현할 수 없습니다. 그래서 N=1 단일 세션 L1은 hash chain·token·reconcile을 한 번도 쓰지 않습니다. 다음 두 arm을 사전등록하면 충분합니다.
- **L1-min**: V + (a) + (b). ledger 없이 cap과 review는 V와 같게 둡니다.
- **L1-crit**: V + 2단계 프롬프트에 1단계 승인 SPEC을 read-only로 첨부합니다. D:398 가설만 분리해서 봅니다.

L1-min이 L1의 효과를 재현하면 ledger는 L1에 필요 없습니다. 반대로 D:398의 "criteria 보존" 메커니즘은 §8.3이 chain 자동 승계를 금지하므로 L1 정의 안에는 존재하지 않습니다.

## 6. 미검증
- Claude Code Stop hook이 최종 메시지를 수정할 수 있는지는 확인하지 않았습니다. D6의 근거는 harness 파서뿐입니다.
- hook과 Bash가 token 전달 채널(env·파일)을 공유하는지는 실행하지 않았습니다(D2·#102 행).
- Codex reviewer 세션에서 project SessionStart hook이 실행되는지 확인하지 않았습니다.
- 웹 case를 임시 clean checkout에서 verify할 때 의존성이 없어 false block이 나는지 확인하지 않았습니다. L1 (a)에 해당합니다.
- 인용한 guard는 assertion만 읽었고 실행하지 않았습니다. 표의 줄 번호는 b421c977 기준입니다.

[Some lines truncated to 768 chars. Use agent://V2StateOpus:raw:23-23 to read line 23 whole]