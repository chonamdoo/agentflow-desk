## 1. 핵심 판정

moru-core는 **R6·R7·R9, I2·I3·I6·I8의 참고 구현**으로 관련 있다. 특히 조건부 분석 후보, 검증 영수증, 문서 의존관계, 내용 없는 관측 이벤트가 유용하다.  
그러나 **공유 메모리 저장소·자동 lesson 승격·가변 shared root를 v2 코어에 그대로 도입하는 것은 불채택**이다. #316의 provenance·승인·역할 격리와 v2의 측정 기반 기본값 계약을 충족하지 못한다.  
README의 절감률과 `337→10→6`은 구현 품질의 증거가 아니다. 현재 소스와 README의 자동 recall 설명도 다르다.

이하 moru-core 경로는 `/tmp/af468/moru-core` 기준이다. `AF/`는 `/tmp/af468/repo`, `D`는 지정된 `maintainer/design/2026-10-27-agent-flow-v2-design.md`를 뜻한다. 소스에서 확인한 동작과 실행하지 않은 위험 시나리오를 구분하며, 후자는 `[추정]`으로 표시한다.

## 2. 기능 대조표

| moru-core 기능 | 근거(file:line) | 참고할 점 | 확인해야 할 한계 | v2 요구 | 채택 권고 |
|---|---|---|---|---|---|
| 조건부 project-memory | `scripts/agent_project_memory.py:294-350`; `docs/project-memory.md:58-79` | `applies_when`, `not_when`, 출처, 검토일을 함께 보존한다. 조건은 각 160자, 결론은 500자이며 digest에 포함한다. | 조건은 실행 가능한 predicate가 아니다. 일반 capture의 파일 근거는 선택 사항이고, `source`는 자유 문자열이다. | R2·R6, I3 | **개념만** |
| 만료·교체·철회 | `scripts/agent_project_memory.py:281-291,370-398,442-468` | successor를 먼저 저장하고 predecessor를 제외해 중단된 교체에서도 두 조언이 함께 노출되는 것을 피한다. 만료일 당일부터 제외한다. | 수정 가능한 JSON 상태이며 철회 actor·이유·권한 기록이 없다. history는 최대 20개이고, 기존 모델 context의 철회를 보장하지 않는다. | R2·R9, I3·I9 | **개념만** |
| 명시적 분석 후보 | `scripts/agent_project_memory.py:401-433`; `scripts/agent_evidence_inputs.py:35-94` | 질문·context·scope의 정확 일치와 프로젝트 입력 fingerprint가 맞을 때만 `candidate_only`를 반환한다. 3개·1,200자 제한이 있다. | ignored 입력·외부 서비스·도구체인 상태는 별도 확인이다. 전체 프로젝트 변경은 무관한 변경까지 miss로 만든다. | R6·R7, I5 | **개념만** |
| 경험 검색 평가 | `scripts/agent_experience_eval.py:120-172`; `docs/experiments/project-memory-2026-10-22.md:39-64` | 누락·잘못 포함된 항목·precision/recall·문자 수를 공개한다. 평가 범위를 검색으로 제한한다. | feature용 synthetic fixture이며 held-out이 아니다. 행동 개선·청구 토큰·생산 환경 효과를 측정하지 않는다. | R6·R7 | **차용** |
| `repair-verify` | `scripts/agent_repair_verification.py:40-143`; `scripts/agent_repair_receipt_validation.py:28-118` | 실패 checkpoint, preflight, route, 변경 파일 hash, 실제 명령 exit code를 영수증에 결속한다. 재사용 시 명령도 재실행한다. | `py_compile`도 허용한다. 문제 재발 방지나 shared rule 유용성 검증은 아니다. 테스트 선택은 호출자 입력이다. | R3·R6·R9, I3 | **영수증 구조만 차용** |
| block lesson 수집·승격 | `scripts/agent_block_lessons.py:29-34,87-145,197-223`; `scripts/agent_lesson_store.py:25-63` | 고정 reason slug·opaque occurrence로 내용을 저장하지 않고 재발을 집계한다. 7일 내 3회 이상, 최대 3개를 표면화한다. | 같은 run의 영수증 하나로 그 run key를 가진 후보들이 승격된다. checkpoint별 해결 연결은 없다. | R7·R9, I4·I6 | **집계만 차용** |
| 별도 skill 유지보수 경로 | `scripts/agent_skill_learning.py:153-235`; `scripts/agent_skill_maintenance.py:35-161` | `no_change`와 `staged_patch`를 구분하고 draft digest, 실제 변경 대상, 검증 중 파일 불변을 검사한다. | `applied`는 유지보수 완료다. `measured/default/inconclusive`나 held-out 효과 검증에 해당하지 않는다. | R6·R7·R8 | **개념만** |
| skill card·node anatomy | `common/skills/agent-skill-card-anatomy/references/current-guidance.md:44-109`; `scripts/workflow_doc_node_rules.py:26-106` | trigger·exclusion·금지·중단·증거·출력 구성이 명확하다. `requires/refines/verified_by`의 누락·순환을 정적으로 검사한다. | 문서 의존관계이지 v2 evidence의 `requires/produces`가 아니다. attach point·실행 capability·평가 상태를 대체하지 못한다. | R5·R6, I10 | **차용** |
| bundle migration·단일 소유자 | `docs/skills/moru-skill-bundle-migration/references/current-guidance.md:58-117`; `references/source-of-truth-ownership.md:17-82` | 작은 `SKILL.md`와 상세 reference를 분리하고, 공통 규칙의 canonical owner와 runtime adapter를 구별한다. | runtime symlink 공유를 그대로 도입하면 v2의 설치 소유권·digest·run pin 계약과 충돌할 수 있다. | R6, I1·I2·I8 | **문서 구조 차용** |
| Wikimap 통합 | `scripts/workflow_wikimap.py:25-28,77-130`; `.wikimapignore:7-31` | vendor checksum을 확인하고 section 검색·backend 상태·fallback을 구조화한다. 검색 오염원을 제외한 이유도 남긴다. | 검색은 정책 라우터가 아니다. 크기·mtime 기반 freshness, writable SQLite, semantic 동기화 부작용을 검토해야 한다. | R5·R6·R9, I5·I8 | **개념만** |
| capability 선언 | `scripts/agent_capability_policy.py:13-73`; `scripts/workflow_dispatch.py:45-74` | sandbox mode와 enforcement scope를 분리한다. `worker-evidence-and-state`처럼 실제 적용 범위를 이름에 드러낸다. | profile 정합성 검사는 OS 격리 증명이 아니다. worker 환경은 `dict(os.environ)`을 복사한다. | R4, I4·I11 | **선언 구조 차용** |
| telemetry·효율 추세 | `scripts/support/stage_timing.py:69-103`; `scripts/agent_observability.py:73-117,214-298` | hook별 stage 시간과 모델·effort·fresh/continuation cohort, 결속 coverage를 제공한다. | Spill은 외부 계측기다. event 수를 turn으로 세며 USD·false complete·완전한 worker 비용을 제공하지 않는다. | R7·R9, I3·I6 | **스키마 일부 차용** |
| VibeGuard | `scripts/agent_command_runtime.py:62-103`; `scripts/agent_finish_final_checks.py:129-151` | start·review·finish에서 외부 audit 결과와 exit code를 수집한다. 설치·갱신·수정 권한을 audit와 분리한다. | 외부 판정기 구현은 이 저장소에 없다. PATH 또는 `@latest` 실행이며, 이유 문자열로 non-Ready를 수용하는 경로가 있다. | R3·R9, I8·I12 | **adapter 개념만** |
| 다중 repo shared rules·release 기록 | `templates/repo-agents-routing.md:24-59,125-127,173-180`; `.github/release-notes/v26.42.0.txt:9-19,35-39` | repo-local 규칙 우선, portable pointer, 중복 규칙 금지와 breaking change 기록은 참고할 만하다. | shared root 변경을 진행 중 run에 고정하는 bundle 계약은 이 template에 없다. release의 역사적 설명을 현재 동작으로 쓰면 안 된다. | I1·I2·I8, R10 | **개념만** |

## 3. v2 설계와의 충돌·보완

### 3.1 Project-memory는 #316의 조건을 부분적으로만 충족한다

[#316](https://github.com/chonamdoo/agent-flow/issues/316)은 초기 경로를 **설치 자산 밖의 명시적·유한 분석**으로 제한한다. origin, 승인, task/branch/project 범위, 현재 근거 검증, 철회, author/reviewer 분리를 먼저 검증하라는 결론이다.

현재 moru-core는 README보다 보수적이다. README는 다음 task 시작 시 최대 세 기억을 recall한다고 설명하지만(`README.md:82-84`), 실제 운영 지침은 **start에서 scan·recall·유지보수를 하지 않는다**고 명시한다(`AGENTS.md:310-335`). end-to-end 테스트도 다음 start에 기억이 없고 명시적 recall에서만 반환되는 계약을 담는다(`tests/test_project_memory_closeout_end_to_end.py:245-255`). 자동 주입 방지를 참고해야지 README의 옛 설명을 채택해서는 안 된다.

반면 provenance는 부족하다. capture는 즉시 `active`이고, `approve`는 기존 레코드를 반환할 뿐이다(`scripts/agent_project_memory.py:328-350,553-554`). `source`의 형식 검사와 선택적인 파일 blob hash는 있지만 인간 원문·reviewer·tool origin, 승인 principal, source commit, branch 승인 상태를 저장하지 않는다. scope는 workflow slug와 `all`이며 linked worktree는 git common-directory 경로에서 만든 같은 key를 사용한다(`scripts/agent_project_memory.py:202-221,303-326,381-388`). **“출처를 적었다”와 “출처·권위를 검증했다”는 다르다.**

또한 **일반 recall CLI에는 최대 3개 제한이 없다.** `recall_lines()`와 `_analysis_recall()`은 제한하지만, 일반 CLI는 `_recall()` 전체를 순회해 출력한다(`scripts/agent_project_memory.py:401-433,471-501,568-574`). 따라서 README의 “max 3”을 API 전반의 자원 상한으로 인용할 수 없다.

분석 후보 경로는 더 적합하다. exact question/context와 전체 입력 fingerprint를 묶고, 결과를 `candidate_only`로 반환한다. 다만 ignored `.env` 변경 뒤에도 결과가 남는 한계를 테스트가 명시한다(`tests/test_agent_project_memory_analysis.py:151-155`). 이는 유한 분석 도구의 **입력 동일성 검사 부품**이지 verified memory 엔진이 아니다.

`consolidate`도 명시적 실행 후 판단 자료를 반환하며 자동 병합·갱신·철회를 하지 않는다. 그러나 중복 검사는 모든 쌍의 token Jaccard를 비교한다(`scripts/agent_project_memory_consolidate.py:61-88`). #316용으로 차용한다면 허용된 immutable export만 읽고 후보·근거·검토 비용을 출력한 뒤 종료하도록 제한해야 한다. 현재의 shipped store와 closeout 의무를 함께 수입할 이유는 없다. 실제 moru 문서도 `memory_decision=stored|not_needed`를 기존 retrospective gate에 요구한다(`docs/project-memory.md:21-40`).

### 3.2 `repair-verify`는 “수리 실행 증거”이지 “스킬 효과 증거”가 아니다

영수증은 현재 실패와 변경 파일을 결속하고, 검증 명령을 제한하며, 재검증 시 현재 파일 hash와 명령 성공을 확인한다. 이 구조는 v2 §9에 유용하다.

그러나 허용 검사는 `py_compile`, `unittest`, `vibeguard`, `workflow_validate`다(`scripts/agent_verification_command.py:17-22,202-231`). **문법 검사를 통과한 규칙이 실패 원인을 고쳤다는 보장은 없다.** 선택된 unittest가 해당 재발을 검출하는지, 테스트 약화가 없었는지, 다른 작업에서 해가 없는지는 별도 문제다.

더 중요한 차이는 승격 의미다. 성공한 repair hook은 run ID와 receipt ID로 promotion을 호출하고(`scripts/agent-hook.py:2257-2268`), store는 그 occurrence key를 가진 inbox 항목을 `promoted`로 옮긴다(`scripts/agent_lesson_store.py:45-63`). 여기서 공유 규칙 본문을 자동 작성하는 것은 아니다. **lesson 상태 이동을 shared rule의 검증된 배포와 동일시하면 안 된다.**

`337→10→6`은 이 상태기의 필수 순서도 아니다. 구현은 `accepted`를 거치지 않고 candidate를 직접 promoted로 옮긴다. 게다가 기본 summary의 accepted/promoted 목록은 각각 최대 10개만 읽는다(`scripts/agent_global_lessons.py:43-61,161-179`). README 수치의 모집단·승인 과정·원본 ledger가 없으므로 전환율과 효과는 미검증이다(`README.md:83`).

v2 §11의 `candidate→measured→default|optional|retired|inconclusive`는 유지해야 한다(`D:318-321`). repair 성공은 candidate에 붙는 회귀 수정 증거일 뿐, `measured` 또는 `default`로의 충분조건이 아니다.

### 3.3 Skill anatomy와 composition schema는 서로 다른 층이다

Moru card의 `Use When`, `Read`, `Process`, `Do Not`, `Stop If`, `Verification`, `Report`는 사람이 검토할 절차 계약으로 유용하다. node의 `requires/refines/verified_by`는 필수 문서 전달을 보완한다.

하지만 `verified_by`는 **검증 evidence가 생성됐다는 뜻이 아니라 checklist 문서를 읽게 한다는 뜻**이다. 구현도 특정 review/release command에만 그 관계를 따라간다(`scripts/workflow_route.py:142-145`; `scripts/workflow_doc_graph.py:93-138`). `status: stable`도 broad-use readiness이지 측정 통과 상태가 아니다(`AGENTS.md:26-29`).

따라서 v2 §10.1에는 문서 의존성과 실행 의존성을 분리해야 한다. `requires_docs`를 차용할 수는 있어도 `requires: [task.verify]`, `produces: [evidence.test_first]`, attach point, host capability 검증을 대체하면 안 된다. Moru의 문서 확장은 기본 depth 4·추가 문서 24개에서 멈추므로, 제한 도달을 dependency 충족으로 오인하지 않는 처리도 필요하다(`scripts/workflow_doc_graph.py:93-138`).

### 3.4 Wikimap은 routing 평가의 대체물이 아니다

Wikimap adapter는 checksum으로 고정된 vendor를 실행하며 section 검색과 fallback 상태를 반환한다. 검색 경로는 일반 lexical 검색보다 policy facet을 우선한다(`scripts/workflow_search.py:94-145,222-258`). `.wikimapignore`도 concern·platform·surface 라우팅 자체는 이 인덱스를 통하지 않는다고 설명한다(`.wikimapignore:7-16`).

따라서 “Wikimap이 필요한 네 규칙을 정확히 고른다”는 README 표현을 전체 routing의 구현 설명으로 받아들이면 안 된다(`README.md:56,94-98`). **검색 계산에 LLM 호출이 없다는 것과 선택된 문서를 모델이 읽는 비용이 없다는 것도 다르다.**

반면 AF의 `evals/skill_routing.py`는 runtime resolver를 대상으로 required/absent 결과를 검사하고, `dev/heldout`, paraphrase, 유사 음성 사례를 구분한다(`AF/evals/skill_routing.py:1-12,36-59,62-108`). v2 §11에는 이 평가를 유지하고, Wikimap류 검색을 추가한다면 별도 검색 recall·오탐·총 context 비용을 비교해야 한다. Moru의 경험 평가도 fixture가 held-out이 아니며 행동 향상 증거가 아니라고 명시한다(`docs/experiments/project-memory-2026-10-22.md:39-64,100-117`).

### 3.5 관측 schema는 유용하지만 README 인과효과를 재현하지 못한다

Moru는 Spill usage event를 직접 기록하지 않는다. optional 외부 helper에 안전한 task/stage label을 전달할 뿐이다(`scripts/workflow_spill.py:78-110`). 자체 stage 기록은 run-local `timings.jsonl`에 hook, status, 시각, stage별 밀리초를 append한다(`scripts/agent-hook.py:2667-2683`; `scripts/support/stage_timing.py:69-103`).

효율 보고서는 Spill의 run ID·시각·model·토큰 항목을 읽고, 이벤트 개수를 `turns`로 센다. 가중 토큰은 uncached input×1, cache creation×1.25, cache read×0.1, output×1이며 USD가 아니다(`scripts/agent_observability.py:214-235,256-263`). cohort와 coverage를 분리하는 방식은 차용할 만하다.

그러나 비용 귀속은 run 종료가 아니라 **다음 run 시작까지**, 마지막 run은 무제한 미래까지다. `[추정]` 완료 뒤 같은 세션의 다른 활동이 마지막 run에 섞일 수 있다. 모델도 run stamp·Codex thread 값·마지막 event 모델 중 하나로 대표한다(`scripts/agent_observability.py:249-263`).

또한 누락 토큰은 `COALESCE(...,0)`이고, event가 하나도 없는 run은 주요 cohort에서 제외한다(`scripts/agent_observability.py:88-93,221-224,265-270`). 이는 v2 §12의 **미수집은 null, 전체 worker·reviewer·router 합산** 원칙과 다르다. 외부 oracle 기반 false complete 필드도 이 보고서에는 없다. README의 commit당·변경 파일당 수치는 해당 schema만으로 재구성할 수 없으며, 같은 모델의 전후 비교만으로 작업 난이도·업무 구성 변화가 통제되지는 않는다(`README.md:64-84`; `scripts/agent_observability.py:284-298`).

## 4. 회귀·보안 위험

아래는 정상·경계·실패·악용 경로를 구분한 채택 전 검증 항목이다. 실행 재현을 주장하지 않는다.

1. **정상 — 참고 정보와 gate를 분리해야 한다.** 일반 기억은 source drift를 경고하면서 반환하고, 조건 적용은 에이전트 판단에 맡긴다(`scripts/agent_project_memory.py:136-151`; `docs/project-memory.md:58-79`). 이를 `next()`의 검증된 fact로 승격하면 v2 원칙 1에 어긋난다. 조회 결과는 권한이나 완료 증거가 아니다.

2. **경계 — worktree 공유는 branch 적합성이 아니다.** 현재 저장소 key는 common-directory 경로를 hash하고 scope는 route/all이다. `[추정]` 미병합 branch의 결론이 sibling에서 검색될 수 있다(`scripts/agent_project_memory.py:202-221,381-388`). AF의 registration identity·adopt·leader 기준을 이 경로 hash로 교체해서는 안 된다.

3. **실패 — 철회와 보존을 분리해야 한다.** retire는 status와 시각을 갱신하지만, digest 대상에는 status·철회 actor·이유가 없다(`scripts/agent_project_memory.py:59-65,281-291`). `[추정]` 같은 uid의 writer가 JSON과 digest를 재작성하는 것은 막지 못한다. 0700 디렉터리나 atomic replace를 감사 가능한 단일 writer의 증거로 취급하면 안 된다.

4. **악용 — author 결론을 reviewer에 전달하지 않아야 한다.** recall 선택 입력에는 role이 없으며 `previously`에는 superseded 본문도 포함된다(`scripts/agent_project_memory.py:370-398,436-440`). 현재 자동 주입이 발생한다고 확인한 것은 아니다. 다만 reviewer가 같은 store를 소비하도록 연결하면 #316의 공통 선입견 위험이 생긴다.

5. **실패 — search도 leader 쓰기를 일으킬 수 있다.** 보통 검색 전 `update --no-map`이 `.wikimap/index.db`를 갱신한다(`scripts/workflow_wikimap.py:136-182`). 더구나 search CLI도 writable DB를 열고 모든 command 앞에서 `sync_semantics()`를 호출한다(`scripts/third_party/wikimap/wikimap.py:155-187,3336-3347`). semantic 파일의 변경·legacy migration 조건에서는 DB나 파일을 쓴다(`scripts/third_party/wikimap/wikimap.py:1070-1119`). `[추정]` leader를 검색 root로 주면 read-only 원칙을 침범할 수 있다. v2에서는 cache를 state plane으로 분리하고 실제 read-only DB 연결을 요구해야 한다.

6. **경계 — host write boundary에 세 번째 규칙을 추가하면 안 된다.** VibeGuard 실패를 모든 tool 호출의 새 사전 차단으로 이식하지 말고, 고정 verify sensor로 배치해야 한다. AF 계약은 보호 경로 literal과 파괴 명령 도달의 두 사전 차단뿐이다(`AF/AGENTS.md:40-44`). `repair-verify`·capture·skill-maintenance는 쓰기나 코드 실행을 포함하므로 lifecycle exemption에도 넣으면 안 된다(`scripts/agent_verification_command.py:202-231`; `AF/AGENTS.md:44-45`).

7. **악용 — audit 성공은 hook integrity를 대신하지 못한다.** VibeGuard는 PATH binary 또는 `@latest`를 실행하고 stdout의 첫 `Overall:`을 파싱한다(`scripts/agent_command_runtime.py:62-103`). cache key에는 command와 project/rules Git 상태가 들어가지만 실행 binary digest는 없다(`scripts/agent_vibeguard_cache.py:144-171`). `[추정]` 같은 경로의 실행기가 바뀌어도 cache가 유지될 수 있다. AF의 MANAGED·등록 위치·script digest 검사는 별도로 유지해야 한다(`AF/src/agent_flow/core/hook_integrity.py:363-399`).

8. **권한 — 설명 문자열은 사람이 한 승인이 아니다.** finish는 exit 0의 non-Ready 결과에 `--allow-vibeguard-review`가 있으면 성공 신호를 만든다(`scripts/agent_finish_final_checks.py:129-151`). 이를 v2에 도입한다면 actor·scope·대상 digest에 결속된 human/harness 승인이 필요하다. comment-checker의 저가치 주석 검사와도 다른 기능이다(`AF/scripts/hooks/comment-checker.py:64-138`).

9. **개인정보 — 내용 없는 집계와 원본 evidence는 다르다.** trend export는 경로·요청 대신 집계를 반환하지만, subprocess wrapper는 command·cwd·stdout·stderr를 보존하고 preflight도 감사 결과를 저장한다(`scripts/agent_command_runtime.py:45-60`; `scripts/agent-preflight.py:589-603`). outbound guard는 continuation marker/path 차단이지 일반 secret redaction이 아니다(`scripts/agent_continuation_outbound.py:34-85`). worker env 전체 상속도 I4의 allowlist와 충돌한다(`scripts/workflow_dispatch_launch.py:336-358`).

10. **다중 repo·업그레이드 — 공유와 즉시 갱신을 구분해야 한다.** template은 local 우선·공통 규칙 중복 금지를 선언하지만 shared library 업데이트가 옛 repo 지침을 교체하지 않는다고도 명시한다(`AGENTS.md:69-71`). `[추정]` 가변 `${MORU_HOME}`만 가리키면 진행 중 작업의 규칙이 달라질 수 있다. v2는 local override의 선택 결과까지 bundle에 고정해야 한다. 평가 corpus·결과를 shipped `scripts/` 아래에 두는 방식도 AF에서는 금지다. 그 디렉터리는 설치·digest root다(`AF/AGENTS.md:35`; `AF/src/agent_flow/core/kit_digest.py:19-30`).

## 5. 결론: v2 설계 문서에 추가할 항목과 기각할 항목

### 추가 권고

- **§0.3·§11:** #316 경계를 명문화한다. 명시적 분석 후보 도구는 non-shipped maintainer 영역에서만 실험하고, 기본 memory store·startup recall·memory closeout gate는 도입하지 않는다.
- **§9:** repair receipt에 실패 checkpoint, 변경 대상 digest, command/profile digest, 실행 tree, 결과를 결속한다. 영수증은 **수정 검증**이며 스킬 효과·기본값 승격의 증거와 분리한다.
- **§10.1:** `requires_docs/refines/verified_by_docs`와 실행 `requires/produces`를 구별한다. dependency 누락·순환·확장 상한 도달은 명시적으로 보고하고, 조용히 완전한 manifest처럼 취급하지 않는다.
- **§10·§11:** 작은 entrypoint·조건·제외·stop·증거·출력의 card anatomy를 채택한다. 검색은 optional discovery이며 필수 규범을 검색 순위나 context 예산 때문에 빼지 못하게 한다.
- **§11:** 운영상 `repaired/applied`와 평가상 `measured/default`를 분리한다. known-defect 회귀, held-out 라우팅, 실제 행동·전체 비용 평가, `inconclusive`를 각각 요구한다.
- **§12:** 계측 availability·누락률·중복 제거·run 종료 경계·혼합 모델·worker 계보를 schema에 추가한다. event count, tool step, model call, token, USD를 다른 지표로 기록한다.
- **§12·§13:** 집계 export는 allowlist 필드만 사용한다. 원본 command/output·transcript에는 별도 redaction·접근·보존 정책을 적용한다. 외부 계측기의 개인정보 보장은 adapter의 content-free 출력과 분리한다.
- **§7·§13:** 검색 인덱스와 audit cache를 leader·kit digest root 밖에 둔다. sensor 실행기·설정·rules digest를 pin하고, read-only 조회가 실제로 파일을 쓰지 않는지 검증한다.
- **§16:** shared rule→repo-local 선택의 precedence, 충돌 처리, provenance, host parity, run별 고정을 추가한다. local override는 hook·승인·격리의 보안 불변식을 약화하지 못한다.
- **§15:** release note에 snapshot·현재/과거 동작·breaking change·운영자 조치를 분리한다. `v26.42.0`의 startup recall 설명처럼 역사적 사실이 현재 계약으로 오인되지 않도록 migration 기준을 남긴다(`.github/release-notes/v26.42.0.txt:35-39`).

### 명시적 기각

- **project-memory 엔진과 승인 없는 active capture:** provenance·역할·branch 승격 계약 부족.
- **`repair-verify` 성공에 따른 default 승격:** 문법/선택 테스트 성공과 일반화된 유용성이 다름.
- **`337→10→6`을 검증된 개선 funnel로 인용:** 모집단·중간 승인·배포·효과 연결 근거 없음.
- **Wikimap으로 `evals/skill_routing.py` 대체:** 검색기와 라우팅 평가기는 역할이 다름.
- **VibeGuard를 독립 reviewer·comment-checker·hook integrity의 대체물로 사용:** 실제 담당 계약과 신뢰 경계가 다름.
- **가변 shared root 또는 `@latest`를 진행 중 run의 규칙으로 사용:** 재현성·롤백·공급망 pin 위반.
- **내용 없는 lesson 집계를 의미적 진실의 증거로 사용:** 반복 횟수는 우선순위 신호이지 원인 해결·정확성의 증명이 아님.

## 6. 미검증

- 저장소·사용자 파일을 변경하지 않았으며 builds/tests·Moru lifecycle·VibeGuard·Spill을 실행하지 않았다. 인용한 테스트는 **계약을 읽은 근거**이지 통과 보고가 아니다.
- 외부 VibeGuard 판정기의 실제 구현은 검토하지 않았다. 확인된 Moru 경로는 외부 audit 실행과 결정적 결과 파싱이다. 그 자체로 **판정기 전체가 deterministic sensor인지 LLM judge인지 확정할 수 없다**.
- 원본 Spill DB, 26개 프로젝트, accepted/promoted 원장, 토큰 청구와 git 변경 통계를 조사하지 않았다. README의 모든 절감률·집계 수치는 재현하지 않았다.
- Moru의 synthetic/live 판단 실험은 기록을 읽었을 뿐 재실행하지 않았다. 기록 자체도 held-out·장기 coding 품질·청구 비용 향상을 입증하지 않는다고 제한한다(`docs/experiments/project-memory-2026-10-22.md:100-117`).
- 실제 동시 writer·권한 위조·철회 후 재주입·read-only filesystem·hook 변조·공급망 교체는 실행 재현하지 않았다. 위 위험은 인용한 제어 흐름에서 도출한 채택 전 검증 시나리오다.