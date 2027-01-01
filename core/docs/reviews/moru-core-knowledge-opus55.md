# Slice M-K 판정: moru-core(ce3dd56c)의 지식·스킬·평가·관측 영역

## 1. 핵심 판정
- 이 슬라이스는 v2가 그대로 들여올 기능이 아니다. #316의 경계를 다시 확인해 주는 반례 쪽에 가깝다. 차용 후보는 메커니즘 몇 가지다:
  - 고정 enum으로만 남기는 이벤트(I4·I6)
  - 실행 전 sha256을 검사하는 vendored 도구 고정(I8)
  - 평가 결과에 입력 digest를 남기고 구버전 엔진과 비교하는 방식(R6·R7)
  - 만료일 필수, 출처 blob 고정(I9)
- 아래 수치는 README에만 있고 저장소 안의 데이터·스크립트로 재현되지 않는다. 일부는 코드와 모순된다.
  - `337→10→6`
  - `-79.5%`, `-94%`
  - "task start가 메모 3건을 recall한다"

## 2. 기능 대조표

| moru-core 기능 | 근거(file:line) | 참고할 점 | 확인해야 할 한계 | v2 요구 | 권고 |
|---|---|---|---|---|---|
| project-memory capture/recall | `agent_project_memory.py:2-9,34,294-356,370-399,471-506` | `review_on` 필수이고 과거 날짜는 거부(`:305-306`). 출처 파일을 `git hash-object --no-filters`로 고정(`:106-151`). `--replaces` 체인으로 교정 이력을 남기고, 철회된 기록은 되살아나지 않음(`:351,381`). 질의 맥락이 있으면 점수 0인 기록은 보류(`:393-394`). "참고일 뿐 권위 아님" 머리말(`:504`) | 저장 즉시 `status:"active"`(`:332`). `approve`는 아무것도 바꾸지 않음(`:524-527,552-553`). actor/origin 필드가 없고 `source`는 자유 문자열(`:302`). 출처가 바뀐 기록도 경고를 붙여 그대로 출력(`:495`). body의 비밀정보 검사 없음(`:298-303`). 저장소 키는 git common dir 경로 해시이고 실패하면 경로로 대체(`:202-212`) | §0.3 비범위, I4, I9, R2 | 개념만(만료·출처 고정·비권위 표기). 저장소 자체는 불채택 |
| closeout 메모리 결정 `decision_v1` | `agent_finish_gate_learning_validators.py:187-221`, `agent-hook.py:833-843`, `workflow_route.py:747` | 약속이 아니라 저장소에서 다시 읽어 확인(read-back)한다는 점 | 모든 closeout에 `stored|not_needed` 결정을 강제. 판정 입력이 에이전트가 쓴 텍스트(`_field`) | 원칙 1, #316 R0 | 불채택 |
| repair-verify 영수증 | `agent_repair_verification.py:40-151`, `agent-hook.py:2234-2276` | 영수증이 `failure_signature`·`route_fingerprint`·`target_sha256`·preflight sha에 묶임. 검증 중·후 대상 변경을 재확인(`agent_skill_maintenance.py:112-113,136-137`) | 검증 종류·selector를 에이전트가 고름. `py_compile`만으로 통과 가능(`agent_verification_command.py:17-22,220-221`). `unittest` selector가 대상과 무관해도 됨(`:214-218`) | §9, §11 | 개념만(영수증 결속 필드) |
| lesson "승격"(337→10→6) | `agent_lesson_store.py:25-63,84-121`, `agent_block_lessons.py:254-278`, `agent_global_lessons.py:28,59` | 승격하는 순간 inbox 스냅샷이 바뀌었으면 승격 거부(`agent_lesson_store.py:109`) | "promoted"는 같은 run에서 SUCCESS 영수증이 하나라도 나왔거나 `fixed_lesson=<id>`를 자기 선언했을 때 inbox 파일을 promoted로 옮기는 것뿐. `accepted`를 쓰는 코드는 없고 읽기만 함. 337/10/6의 근거는 `README.md:83` 한 줄이 전부 | §11, R7 | 불채택 |
| block lesson 카운터 | `agent_block_lessons.py:37-71,107-147,177-198` | 사유와 다음 행동이 고정 slug 표(`:37-38`). 세션당 10분 rate limit. 7일 창에서 3회 이상만 노출. "학습은 판정을 바꾸지 않는다"를 import 경계와 `except Exception`(`:4-7,144`)으로 강제 | 사용자 머신 단위 집계라 run 간·사용자 간 비교 불가 | I4, I6, §12, §17(false block) | 차용 |
| `agent_experience_eval.py` | `:1-6,103-117,120-170,181-185` | 저장소에 쓰지 않는 유한 도구. `--engine-root`로 구버전 엔진과 비교. engine·fixture의 sha256을 결과에 기록 | 직접 실행: 13개 기록·14개 case에서 precision=recall=0.889. `docs/experiments/project-memory-2026-10-22.md:52-53`과 일치. 다만 합성 데이터, n=13, dev/heldout 분리 없음, 어휘 일치만 봄 | R6, R7, §11, #316 유한 도구 | 차용(digest·엔진 비교) |
| consolidate | `agent_project_memory_consolidate.py:1-4`, Jaccard 0.8 | 읽기 전용이고 결정적인 정리 보고서 | 자동 병합·철회 없음. 비용이 기록 수의 제곱으로 늘 수 있음(`docs/project-memory.md` 본문) | #316 PoC | 개념만 |
| Wikimap | `workflow_wikimap.py:25-28,194-236,262-269`, `workflow_route.py:266-271`, `.wikimapignore` | vendored 사본을 sha256으로 확인한 뒤에만 실행. 코퍼스 서명이 같으면 재색인 생략 | 실제로 쓰는 곳은 `analysis` 경로뿐. 일반 경로는 결정적 표로 고름(`workflow_route.py:269`). 색인을 root 아래 `.wikimap/index.db`에 씀(`wikimap.py:155-158`). 한국어 문서가 한국어 질의를 독점한 편향을 ignore 파일로 우회 | §10, §11, R6, I8 | vendor 고정만 차용 |
| 스킬 카드·노드 frontmatter | `common/skills/agent-skill-card-anatomy/references/current-guidance.md`(Card Contract 9개 절, Guidance Nodes), `workflow_doc_node_rules.py:27` | `use_when`/`skip_when`, `requires`/`refines`/`verified_by`. 고아 노드·순환·120줄 초과를 검증. bundle migration 스킬은 실제로 `docs/skills/moru-skill-bundle-migration/`에 있음 | `requires`는 문서 의존일 뿐 evidence 요구가 아님. `produces`·attach 지점·eval 상태 없음 | §10.1, §11 | 개념만 |
| skill learning 파이프라인 | `agent_skill_state.py:19-23`, `agent_skill_maintenance.py:35-159` | 대상 sha를 다시 확인하는 TOCTOU 방어 | 현재 작업에서 1회만 관찰돼도 같은 closeout 안에서 canonical 스킬을 고쳐야 함. 효과 측정 단계 없음 | §11, #257·#316 | 불채택 |
| capability policy | `agent_capability_policy.py:13-74`, `workflow_dispatch_launch.py:144-148` | 선언끼리의 일관성 검증기 | 실제로 쓰이는 필드는 `working_dir_kind` 하나. `network:"deny"` 등은 선언일 뿐 측정·강제 없음 | §8.2, I11, §7.2 | 개념만 |
| Spill 텔레메트리 / `--efficiency-trends` | `workflow_spill.py:69-106`, `agent_observability.py:73-117,214-299` | 내용 없이 구성한 cohort 키(runtime·model·effort·fresh/continuation). `binding_coverage_ratio`(`:113`) | "step"은 Spill 토큰 이벤트 수. 세션의 마지막 run이 이후 이벤트를 모두 흡수(`:256`). 가중치 1.25/0.1을 모든 런타임에 적용(`:222-223`). `completed_runs`는 자기 상태값(`:289`). 테스트 2개 | §12, R7, I6 | 개념만 |
| VibeGuard | `agent_command_runtime.py:61-102`, `agent_finish_final_checks.py:126-147`, `agent_vibeguard_cache.py:20-28`, `VIBEGUARD.md` | 성공(`Ready`) 결과만 git 상태 키로 캐시 | `npx … @taehwandev/vibeguard@latest`. `Overall:` 텍스트를 파싱. `unknown`이어도 exit 0에 사유 문자열만 있으면 통과 | §9, §13, I8 | 불채택(그대로는) |
| repo routing 템플릿 | `templates/repo-agents-routing.md` | repo-local 지침 우선. 보조 repo에 쓰기 전 멈추고 "workspace scope checkpoint" 기록 | 공유 root를 버전 고정 없이 실시간 참조. "26개 repo에 즉시 적용"(`README.md:83`) | §16, I2, I8 | 개념만 |
| release notes | `.github/release-notes/v26.42.0.txt` | Breaking 절과 migration 명령, commit hash, "Not in this release" 절 | 이 절에 "project memory 승인 단계가 추가됐다가 제거됨"이 있음 | §15, I1 | 개념만 |

## 3. v2 설계와의 충돌·보완

### 질문별 답

**project-memory와 #316**
- provenance: 자유 문자열 `source`, 선택적 출처 blob, analysis 입력 digest가 전부다. 사람/AI 구분이나 actor 필드는 없다.
- scope: route slug 또는 `all`, 여기에 repo 키가 붙는다. branch·worktree 구분은 없다.
- 철회: `retire`와 `--replaces`가 있고 철회는 되돌아가지 않는다. 같은 내용을 다시 capture하는 것을 막는 tombstone은 없다.
- #316 위반:
  - "검토 후 승격"과 "인간/AI 구분" 위반. 승인 단계는 추가됐다가 제거됐다(release notes "Not in this release").
  - "매 closeout 강제"(R0) 위반. `decision_v1` 때문이다.
- author→reviewer 유출: 자동 주입은 2026-10-24에 제거됐다(`docs/experiments/project-memory-start-references-2026-10-24.md` "Remove automatic project-memory scan, recall and upkeep from task start"). 그런데 recall 경로에 역할별 제한이 없어서, 유출을 구조로 막는 장치는 없다[추정, role 설정 전체는 미확인].
- #316이 말한 "유한 분석 도구"에 해당하는 것은 저장소 본체가 아니다. `agent_experience_eval.py`와 `consolidate` 패턴이다.
- README의 "task가 시작될 때 최대 3건 recall"(`README.md:82`)은 현재 코드(`agent_project_memory.py:4-5`, `agent-hook.py:361`)와 모순된다. -79.5%가 측정된 10월 3주차에는 시작 시 recall이 켜져 있었으므로 지금 코드의 효과와 연결할 수 없다.

**repair-verify 승격 게이트**
- 통과 조건: 대상 파일이 바뀌었고, 에이전트가 고른 allowlist 명령이 exit 0을 냈다.
- 없는 것: held-out, 재발률 측정, 대조군. 반대로 v2 §11은 `measured`를 거쳐야 `default`가 되고 `inconclusive`도 허용한다.
- 결론: moru의 "promoted"는 v2 기준으로 `candidate`에도 못 미친다(이 run에서 실패했다가 수리됨을 표시하는 정도).

**manifest와 §10.1**
- `requires`의 의미가 다르다(문서 의존 vs evidence 요구). `produces`·attach·eval 상태가 없다.
- 차용 가치가 있는 것: 배제 조건 `skip_when`, 리뷰 경로에서만 끌어오는 `verified_by`, 의존 그래프의 고아·순환 검증.
- Wikimap은 moru 안에서도 라우팅에 쓰이지 않는다(`workflow_route.py:269`).
- `evals/skill_routing.py`는 dev/heldout 25/203에 한국어 case 109개를 갖고 있다(직접 집계). 어휘 라우팅 평가로는 v2 쪽이 더 엄격하다. 다만 결과 파일에 입력 digest를 남기지 않는다(grep 결과 없음).

**텔레메트리**
- run마다 기록하는 것: runtime, session_id, model, effort, route, state, fresh/continuation, resume_generation, required_docs 수, 재사용 gate 수(`agent_observability.py:140-152`).
- 토큰은 외부 Spill DB와 Codex DB에서 읽는다(`:25-26`). 둘 다 저장소에 없으므로 README 수치는 재현할 수 없다.
- 직접 계산한 결과, 같은 세션의 두 번째 run이 이틀 뒤 이벤트 50건까지 흡수해 turns가 51이 됐다. 한 세션의 작업을 여러 run으로 쪼갤수록 run당 step이 기계적으로 줄어든다. -94% 같은 수치의 교란 요인이다.
- 주(week) 구간이 고르지 않다. 22–31일이 모두 W4로 들어간다(`:275-277`, 직접 실행으로 확인).
- "-79.7% rule files read"의 근거는 `avg_required_docs`(`:296`)다. 이는 route가 나열한 문서 수이지 실제로 읽은 수가 아니다.
- false complete는 외부 oracle이 없어 산출할 수 없다.

**VibeGuard**
- moru 쪽에서 보면 외부 CLI를 subprocess로 실행하고 출력 텍스트를 파싱한다.
- 결정적 센서인지 LLM 판정인지는 패키지 내부가 저장소에 없어 미확인이다[추정].
- 실행 시점은 preflight와 review/finish다. PreToolUse마다 도는 것은 아니다.
- comment-checker와는 범위가 다르다. 비밀정보·env 영역은 v2 I4와 겹친다. 버전 고정이 없으므로 hook integrity(#100)와 정면으로 충돌한다.

**다중 repo**
- moru는 하나의 실시간 공유 root를 두고 repo-local 지침을 산문으로 우선시킨다.
- v2 §16과 AGENTS.md의 digest root 계약(`AGENTS.md:35`)은 repo마다 설치본을 복사하고 digest로 고정한다. 공유 규칙을 바꾸면 모든 repo에 한꺼번에 퍼지는 moru 모델은 v2 원칙 6(측정 없이는 기본값 아님)과 충돌한다.

### 원칙 충돌
- **fact 기반 전이 위반:** 에이전트가 쓴 텍스트가 판정을 바꾼다.
  - `--allow-vibeguard-review "<reason>"`
  - `fixed_lesson=<id>` 자기 선언 승격
  - `memory_decision=not_needed`
- **단일 writer 위반:** 다음 저장소들은 모든 세션·worktree가 직접 쓴다. 제어기를 거치지 않는다.
  - `~/.moru/project-memory/<key>/`
  - `~/.moru/lessons/inbox`
- **leader 읽기 전용 위반:**
  - Wikimap이 root 아래에 색인을 만든다.
  - VibeGuard가 `.vibeguard/` 로컬 상태를 만든다(`.gitignore` 기재)[추정, 쓰는 주체 미확인].
- **메모리 엔진 비범위:** project-memory와 closeout 게이트의 결합이 곧 #316이 보류한 코어 메모리다.

### v2가 놓친 부분(보완)
- §12: 이벤트를 enum으로만 남기는 방식은 아예 기록하지 않으므로, 정규식 마스킹보다 강한 방식이다.
- §12: 차단 사유별 카운터. §17의 "false block 병기"를 실제로 계산할 원천이 v2에 없다.
- §12: 비용 귀속률(coverage ratio)과 run 경계 귀속 규칙.
- §11: 평가 결과에 입력 digest 기록, 구버전 엔진 비교.
- §13: vendored 도구는 실행 전 sha 검증.
- §16: 다른 repo에 쓰기가 필요할 때의 처리 규칙.

## 4. 회귀·보안 위험

| 계약 | moru 방식 | 위험 |
|---|---|---|
| host_write_boundary 사전 차단 2규칙(`AGENTS.md:38`) | 명령별 operation 표(`claude_local_context_commands.py:139-160`) | 표가 실제로 어긋났다. hook은 `capture … --applies-when` 사용을 안내하는데(`agent-hook.py:840-843`), 표에는 그 옵션이 없다. 직접 호출하니 `--applies-when`이 붙으면 `None`, 없으면 `runtime_control`이 나왔다. AGENTS.md가 예고한 "예외만 늘어나는" 실패가 실증된 것이다. v2에서 `af memory`·`af lesson`을 hook이 인식하게 만들면 같은 길을 간다 |
| lifecycle 면제 협소성(`host_write_boundary.py:122`, `test_lifecycle_exemption_stays_narrow`) | capture/retire를 `runtime_control`로 분류하고, 활성 run 없이도 동작(`docs/project-memory.md:19`) | 메모리 쓰기를 `_LIFECYCLE_COMMANDS`에 넣으면 리터럴 차단·파괴 목록·tripwire를 한꺼번에 우회한다 |
| worktree 신뢰 모델(#140, #152) | 경로 해시로 만든 키, 경로 대체(`agent_project_memory.py:202-212`). 연결된 모든 worktree가 같은 저장소에 씀 | 파생 식별자 금지(#140) 위반. 채택(adopt)하지 않은 checkout도 쓸 수 있음. Agent Flow는 이미 `.agent-flow/memory`를 tripwire에서 제외하고 있다(`worktree_isolation.py:1469-1478`). 따라서 v2가 그 자리에 저장소를 두면 사후 탐지조차 없는 run 간 쓰기 통로가 된다(#316 R2) |
| hook integrity(#100), I8 | finish 게이트의 `@latest` npx(`agent_command_runtime.py:61-73`). repair-verify의 무버전 npx(`agent_verification_command.py:222-226`). env로 지정한 경로의 node helper를 route마다 실행(`workflow_spill.py:69-71,84-106`) | 고정되지 않은 원격·로컬 코드가 gate 경로에서 실행된다. 대조 사례로 Wikimap은 sha를 확인한다(`workflow_wikimap.py:262-269`) |
| INV-3 leader 바이트 동일 | `wikimap.py:155-158`이 root 아래에 `mkdir` | 색인 대상이 leader이면 tripwire 오염 판정이 나고 run이 막힌다 |
| I4 비밀정보 | memory body 자유 문자열, 비밀 검사 없음(문서 규칙만: `docs/project-memory.md:131`) | 전역 사용자 저장소에 영구 잔류할 수 있다 |
| fail-closed | `unknown` + exit 0 + 사유 문자열이면 SUCCESS(`agent_finish_final_checks.py:138-145`, `agent_command_runtime.py:101`) | 출력 형식이 바뀌면 사실상 fail-open이 된다 |

## 5. 결론

### 설계 문서에 추가할 것
1. **§11**
   - 평가 산출물에 엔진·fixture·corpus sha256을 기록하고(`agent_experience_eval.py:181-185` 패턴), `--engine-root`처럼 구버전 엔진과 비교하는 모드를 `evals/skill_routing.py`에 넣는다.
   - "allowlist 명령 exit 0과 자기 선언은 `measured`가 아니다"를 명시한다.
2. **§10.1** manifest에 `skip_when`(배제 조건)을 추가하고, validator가 requires 그래프의 고아·순환을 검사하게 한다.
3. **§12**
   - 이벤트의 `reason`은 고정 enum만 허용한다(자유 문자열 금지).
   - 지표에 다음을 추가한다:
     - 차단 사유별 발생 수와 7일 재발
     - 비용 귀속률(`cost_bound_attempts / attempts`)
   - 비용·turn 귀속은 `worker.started`~`worker.exited` 구간으로 한정한다. 세션 단위로 흡수하지 않는다.
   - 관측·학습 기록이 실패해도 Decision은 바뀌지 않는다는 INV-1 보강 테스트를 둔다.
4. **§13** vendored·외부 실행 파일은 sha256 고정 후 실행 전 검증한다. hook·gate 경로에서 `@latest`와 env로 지정한 실행 경로를 금지한다. guard로 `test_no_unpinned_executable_in_gate_path`를 둔다.
5. **§16**
   - 공유 규칙은 repo별 install(digest)로만 전파한다. 실시간 공유 root는 금지한다.
   - run은 단일 repo로 제한한다. 다른 repo에 쓰기가 필요하면 `blocked(cross_repo_scope)` 후 별도 run으로 처리한다.
6. **§18** guard 추가: `test_memory_like_state_dirs_have_single_writer`(tripwire 제외 디렉터리에 worker 쓰기 경로가 없는지).
7. **§21** #316 PoC 후보를 "non-shipped 유한 분석 도구(experience_eval + consolidate 패턴), digest root 밖"으로 기록한다.
8. **§20**(선택) 릴리스 노트에 "Not in this release"(추가했다가 제거한 기능) 절을 둔다.

### 명시적 불채택
- project-memory 저장소와 `decision_v1` closeout 게이트: #316 R0·R1·R3 위반, 원칙 1·2 위반.
- lesson 승격과 같은 closeout 안의 스킬 자동 수정: #257·#316의 "installed skill 자동 수정" 금지, 측정 단계 없음.
- Wikimap을 라우팅 엔진으로 쓰는 것: moru도 analysis 경로에만 쓰고, v2 heldout 평가가 더 엄격하다.
- VibeGuard를 gate로 쓰는 것: 버전 고정 없음, 텍스트 파싱, 에이전트 사유로 우회 가능.
- Spill 텔레메트리와 README 수치를 근거로 쓰는 것: 재현 불가, run 경계 흡수 편향.
- capability policy를 강제 수단으로 보는 것: 선언일 뿐이다.

## 6. 미검증
- 이번에 직접 실행한 것은 셋이다:
  - `agent_experience_eval.py`: `HOME=/tmp/af468/fakehome`, `-B`, 쓰기 없음
  - `local_context_kind`, `_bind_run_metrics`/`_period_bucket`: 순수 함수 호출
  - moru 테스트는 규칙에 따라 실행하지 않았다.
- VibeGuard 패키지 내부(LLM 사용 여부, `.vibeguard/`에 쓰는 내용), Spill 앱이 무엇을 수집하는지(프롬프트 포함 여부)는 저장소 밖이라 확인하지 못했다.
- 337/10/6, 4,984 commits, 1,207 threads가 어디서 나왔는지 모른다. README 외에는 근거 파일이 없다.
- `runtime_control`/`None` 분류가 실제로 허용·프롬프트·차단 중 무엇으로 이어지는지는 pretool gate 경로를 읽지 않아 모른다.
- reviewer 역할(`moru_reviewer`)이 recall을 호출할 수 있는지는 role 설정 전체를 읽지 않았다[추정: 제한 없음].
- `_codex_argv`가 sandbox 모드를 어떤 Codex 플래그로 바꾸는지 확인하지 않았다.