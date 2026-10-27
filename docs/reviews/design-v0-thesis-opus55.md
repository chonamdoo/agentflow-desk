## 1. 핵심 판정

- 세 근거(블로그·Harness²·#409) 모두 "모델과 상관없이 하네스가 성능을 유지한다"를 지지하지 않습니다. 블로그의 GAIA 수치는 서로 다른 scaffold 두 개를 리더보드에서 나란히 놓은 것입니다. 그 수치를 옮긴 PDF가 인용한 LangChain은 같은 회사의 다른 글에서 "하네스 하나가 모든 모델에 최적일 수는 없다"고 씁니다. #409에는 모델이 하나(Opus 5.5 low)뿐입니다.
- 설계가 실제로 빌려온 것은 결정론적 판정 하나입니다. 그런데 `next(ledger)`의 입력인 criteria, verify 명령, coverage 매핑, 리뷰 verdict가 모두 LLM 산출물입니다. 이 장치와 가장 가까운 arm V는 S=1이 0/3으로, A의 2/3보다 낮았습니다(n.s.).
- 지표 대응표 5행 중 3행은 #409 지표 정의와 맞지 않아 반증할 수 없습니다. 스킬 승격 게이트는 n=1–3에서 판정할 수 없고, G 비열등은 S가 무너져도 통과합니다.

경로 표기: `arm/…` = /tmp/af468/arm, `repo/…` = /tmp/af468/repo(b421c977), `409:` = 409-comment, `DESIGN:` = DESIGN-v0.md. `[추정]`은 [INFERENCE]와 같은 뜻입니다.

## 2. Findings

| # | sev | 위치 | 설계·전제의 주장 | 반박 근거 | 대안 |
|---|---|---|---|---|---|
| T1 | critical | 작성 맥락, 사용자 추론 | 모델과 상관없이 성능을 유지하려면 하네스가 필요하다 | ① 블로그 제목은 "구글의"라고 하지만, 블로그가 링크한 [PDF](https://drive.google.com/file/d/1wZeuP0t4WOA2COMxcrU-Uv34IutM13UR/view) p.1에는 "Independently compiled … not affiliated with Google, OpenAI, Anthropic, or HashiCorp"라고 적혀 있습니다. 블로그 본문도 출처를 하시모토·Codex·Fowler로 듭니다(blog-harness.md:64-66). ② 블로그의 GAIA 30.91→74.55(blog:136-139)는 PDF Table II가 Masood(Medium)에서 인용한 수치입니다. 원래 수치는 [HAL GAIA](https://hal.cs.princeton.edu/gaia)의 다른 scaffold 두 행입니다. HAL Generalist Agent가 74.55%(2 runs), HF Open Deep Research가 30.91%(1 run)입니다. 통제된 ablation이 아니고, 코딩 과제도 아니며, "6계층 하네스"를 잰 것도 아닙니다. ③ 같은 표에서 하네스 효과가 모델에 따라 달라집니다. HF ODR은 GPT-5 Medium 62.80%, Sonnet 4.5 30.91%입니다. HAL Generalist는 Sonnet 4.5 74.55%, GPT-5 Medium 59.39%입니다. ④ …
| T2 | high | 원칙 3, 열린 위험 3(DESIGN:82) | 5단계 코어가 full-feature보다 나은지는 가설이다 | 비교 대상이 잘못됐습니다. #409에서 앞선 쪽은 C가 아니라 A·VK·R입니다(409:33,49). N=1일 때 코어는 대략 S\* + planning + V gate입니다. S\*는 S-min+TDD이고(arm_search.py:70), V gate는 case verify 명령에 독립 리뷰를 더한 것입니다(arm_compare.py:72-80). 실측: S\*는 $10.2–11.4에 S=1 0/3, V는 0/3, A는 2/3에 $4.3–4.8입니다(409:23-27). 단계가 많은 arm(B·C·S\*)은 비용이 2–4배였고 G 이득은 없었습니다. | 비교 대상을 V와 A로 둡니다. "코어 ≥ V on S, 비용 ≤ 1.2×V"를 사전등록하고, 못 넘으면 코어를 축소합니다. |
| T3 | high | 원칙 1, 상태 기계 | 같은 ledger면 항상 같은 다음 단계 → 결정론 | 순수 함수인 것과 판정이 결정론인 것은 다른 문제입니다. 다음 다섯 곳에서 LLM 판단이 다시 들어옵니다. ① criteria 문구: SPEC 승인은 harness가 대신 실행하는 상수입니다(arm_compare.py:88-92). ② verify 명령: V는 case가 고정한 명령을 쓰지만(arm_compare.py:651-665), 설계에서는 PLAN이 고르고 "비어있지 않음"만 검사합니다(DESIGN:21). ③ evidence→acceptance "커버" 판정 주체가 정의돼 있지 않습니다. ④ unknown 재판정은 live HEAD와 transcript를 읽으므로 ledger만으로 계산되지 않습니다(DESIGN:22). ⑤ 리뷰 verdict가 DONE의 hard gate입니다(DESIGN:25). 블로그와 PDF는 오히려 "advisory signal, not a gate"라고 합니다(blog:105). harness도 리뷰 출력을 LLM classifier로 다시 분류해야 했고(arm_compare.py:2292-2296), 판정 불능은 gate-error로 실패에 계산됩니다(:46, :3162-3164). hook 자체도 한계를 인정합니다: "'돌렸다'가 '옳은 걸 검증했다'를 뜻하지 않는다"(repo/scripts/hooks/record-command-run.py:12-13). exit code를 보내지 않는 host도 있습니다(re…
| T4 | high | 지표표 "거짓 완료"(DESIGN:69), DESIGN:27 | DONE은 제어기만 계산하므로 거짓 완료를 막는다 | #409의 false_complete는 `declaration == COMPLETE and not oracle`이고, oracle은 숨은 검사입니다(arm_search.py:190). 제어기가 보이는 evidence로 DONE을 계산해도 ¬oracle은 바뀌지 않습니다. 줄일 방법은 complete를 덜 선언하는 것뿐이고, 그러면 false block이 늘고 S는 0으로 남습니다. 기준선에서는 게이트가 가장 많은 C까지 모든 arm이 거짓 완료였습니다(409:13). 게다가 선언은 agent 최종 메시지의 `EVAL-STATUS`이고(arm_compare.py:290-298), main transcript에서만 읽습니다. "에이전트 선언 불가"와 정면으로 충돌해 지표가 정의되지 않습니다. | 제어기 DONE→`EVAL-STATUS` 출력 규칙을 정의합니다. false complete, false block, S를 함께 사전등록합니다. |
| T5 | high | 원칙 2, 세션·압축 내성 | handoff fact로 세션 교체·압축에 견딘다 | #409의 2세션 누락으로는 이 주장을 확인할 수 없습니다. chain step 2는 harness 설계상 새 세션이고(arm_compare.py:885-890, 1042), live run state는 넘기지 않습니다(`KIT_RUNTIME_STATE`, :889). handoff는 한 과제 안의 worker 세션 사이에서만 작동하고 chain 경계에는 닿지 않습니다. handoff가 없는 A에도 누락이 있고(409:39), 단일 세션 기준선에서도 A 5개, R 4개 누락이 나왔습니다(409:9). harness에는 compaction 계측이 없습니다(`compact` grep 0건). | 먼저 step-2 누락을 숨은 검사별로 분류합니다: v1 신규 / v0 회귀 / 명세 밖. 원칙 2는 A·V에 과제 중간 세션 강제 종료를 주입해서 시험합니다. |
| T6 | high | 스킬 추가와 평가(DESIGN:61) | default = G 비열등 ∧ 비용Δ≤예산 ∧ 거짓완료 미증가 | 판정할 수 없습니다(/tmp 계산). V−A G 차이는 −0.004, 95% CI [−0.025, +0.017]입니다. margin을 0.025 이상으로 잡으면 "비열등"인데, 같은 비교에서 S=1은 2/3→0/3입니다(Fisher p=0.40). [추정]: 1 check ≈ 1/167이라 S는 숨은 검사 한 개로 뒤집힙니다. C−A CI는 [−0.20, +0.04]입니다. 필요한 n은 S 0.67 vs 0.33 검출에 arm당 35, G margin 0.01·sd 0.02에 50입니다. 거짓 완료는 기준선에서 이미 100%라 "미증가"는 무의미합니다. 같은 무의미함을 S\* 선택이 이미 겪었습니다. C 성공이 0인데 비율만 비교했습니다(arm_search.py:246-248, 409:17). 77개 스킬(repo/skills)을 스킬 하나당 arm 하나로 평가하면 약 23 runs × $5–10 ≈ $8.8k–17.6k입니다. | ISSUE-409:44의 2단계(싼 평가 n≥8 → OYG n=10)를 씁니다. 자동 승격 대신 사전등록한 margin과 n으로 판정하고, 기록은 수동으로 남깁니다. |
| T7 | medium | DESIGN:61-63 | measured = skill-noop A/B + autoresearch held-out, 지표는 #409 그대로 | 내부적으로 모순입니다. skill-noop은 스킬 한 줄 수정이 리뷰어 verdict를 바꾸는지를 Fisher로 잽니다. n=12×2 provider이고, 칸이 부족하면 REFUSED로 판정을 거부합니다(repo/tools/skill-noop/run.mjs:2-6, 300-310 부근). autoresearch는 routing/model track 점수를 held-out으로 판정합니다(repo/tools/autoresearch/program.md). 둘 다 G·S·누락·오동작을 산출하지 않습니다. 은퇴 절차는 #418, 비용 허용 규칙은 #429(ΔC ≤ 0.5×절감시간×시급)에 이미 있습니다(ISSUE-409:41,77). 설계는 두 번째 규칙을 새로 만듭니다. | modifier 유형별로 계측기를 대응시킵니다: 리뷰 각도 → skill-noop, 라우팅 → autoresearch, 절차 → arm harness. 비용은 #429, 은퇴는 #418을 재사용합니다. |
| T8 | medium | 지표표 "누락"(DESIGN:70) | criteria가 전부 task에 할당돼야 PLAN 통과 → 누락 감소 | LLM이 쓴 criteria를 LLM이 쓴 task가 덮는 닫힌 고리입니다. 누락이 남으면 "SPEC 탓"으로 돌릴 수 있어 반증할 수 없습니다. step 1은 전 arm 누락 0이라 개선 여지가 없습니다(409:23-29). 같은 가설인 "기획 묶음 부활 → 누락 감소"(arm_search.py:80)는 #409에서 검정되지 않았습니다. 탐색이 첫 확정 변형에서 `break`하기 때문입니다(arm_search.py:316-318). | 숨은 검사 각각이 spec.criteria에 들어 있는지를 run마다 기록합니다(criteria recall). |
| T9 | medium | 지표표 "아키텍처"(DESIGN:72) | modifier 분리, 측정 후 default | 범주 오류입니다. #409의 아키텍처는 산출 코드를 숨은 채점으로 잰 점수인데, 설계가 든 장치는 kit 자체의 모듈성입니다. 모든 arm이 hard_fail 0, 0.857–1.0으로 천장에 닿아 있습니다(409:31). | 행을 삭제하거나 산출 코드를 겨냥한 modifier로 바꿉니다. |
| T10 | medium | 지표표 "비용/run"(DESIGN:73) | 코어 고정으로 비용을 통제한다 | 구조상 비용이 늘어납니다. attempt마다 새 session(DESIGN:48, 콜드 컨텍스트), 별도 controller, 독립 리뷰가 붙습니다. 실측도 같은 방향입니다: B·C·S\* $9–21, V $5.0–5.6, A $4.3–4.8(409:23-29). | 비용 가설을 V 대비 수치로 사전등록합니다. |
| T11 | medium | 지표표 전체, DESIGN:44 | 5행이 #409 지표를 담당한다 | 핵심 평가지표 G·S와 integrity, false block, no-start 행이 없습니다. leader 갱신은 DONE 이후 1회입니다. 예산 상한으로 DONE에 못 가면 project에 작업물이 남지 않아 G가 무너집니다. 게다가 workflow arm은 run state를 가진 runner worktree가 정확히 1개가 아니면 harness error입니다(arm_compare.py:1364-1383). | 채점 대상 checkout(integration worktree)과 미완료 시 반영 규칙을 정의합니다. |
| T12 | medium | 구성 요소, 스킬 평가 | (암묵) Harness²식 개선 루프 | Propose–Probe–Compose를 빌려오지 않았습니다. Harness²는 "without ground-truth feedback" 상황을 전제하는데(harness2-README.md:153), 설계는 verifier가 중심이라 정반대입니다. 대상도 전문 업무·법률·사무 벤치이고(:164-168), Codex sandbox를 끕니다(:291). 문서화된 큰 이득은 prompt와 tool 인터페이스 층에서 나왔습니다(LangChain profile의 `apply_patch`, prompt 변경). 그런데 #409는 모든 arm에 `--tools` 하나를 고정합니다(arm_compare.py:34). | "빌려온 것은 판정뿐"이라고 명시합니다. 개선 루프는 autoresearch model track으로 한정합니다. |
| T13 | low | 원칙 1 | 새 원칙 | 이미 있는 패턴입니다. `plan()`의 docstring이 "Pure: the same ledger gives the same answer"입니다(arm_search.py:277). | 그 구현을 재사용합니다. |

## 3. 영향 범위

- **현재 모듈.** evidence는 `record-command-run.py`와 `command_evidence.py`에 의존합니다. 여기에는 exit code 누락 경로가 있고, 이 경우 `agent-flow run-command`를 agent가 자발적으로 써야 합니다(host_connection.py:195). 결국 "자기 신고 불가"는 agent의 협조가 있어야 성립합니다. 로그는 project 안 `.agent-flow/commands-run.jsonl`에 쌓이고 worker가 쓸 수 있는 범위입니다(record-command-run.py:38).
- **설치 자산.** hook에 attempt id를 넣으면 `scripts/`가 바뀝니다. `scripts/`는 digest root라서 모든 설치본에 stale 경고가 뜹니다(repo/AGENTS.md:35). modifier manifest는 77개 스킬 전부에 메타데이터를 추가해야 합니다.
- **arm harness.** 새 arm에는 다음이 모두 필요합니다.
  - `ARMS` tuple 확장(arm_compare.py:263)
  - 선언 매핑(:290-298)
  - graded checkout 규칙(:1364)
  - controller 수명 문제 처리: turn이 끝나면 namespace와 함께 죽습니다(:26). "same `claude -p` controller"(:55) 원칙과도 충돌합니다.
  - [추정] controller가 띄운 worker `claude -p` 호출이 usage wrapper에서 가격이 매겨지지 않아 `total_cost_usd`가 null이 될 수 있습니다(:35-37).
- **in-flight run.** 현재 62/160입니다. v3.17 판정 규칙을 아직 적용하지 않았으므로 새 arm은 사전등록을 개정해야 합니다. lifecycle이 실험 도중 default를 바꾸면 chain step 사이에 arm 정체성이 달라집니다. R의 결정 동결(arm_compare.py:1083-1088)과 같은 동결이 필요합니다.
- **AGENTS.md 불변식.** "runner is the routing authority"(AGENTS.md:26)와 "YAML single source of truth"(:23)를 설계가 대체합니다. 대체한다면 이전 경계를 명시해야 합니다.

## 4. 후보 비교

| 선택지 | 장점 | 단점 | #409로 측정 가능한가 |
|---|---|---|---|
| v0 그대로 | 요구 1–8을 모두 겨냥 | T2·T3·T4·T11. controller daemon이 harness 계약과 충돌 | harness 개정 없이는 지표가 정의되지 않음 |
| V+ (A 프롬프트 + case 고정 verify gate + 제어기가 계산한 선언만 추가) | 증분이 하나라 귀속이 명확함 | 병렬·압축 요구는 다루지 못함 | 높음. V와 직접 비교 |
| VK + 라우터(R) 유지 | step 1에서 A와 함께 가장 싸고 G 최고(409:33) | 스킬별 효과는 분리할 수 없음 | 이미 측정 중 |
| **놓침: 장애 주입 arm** (A·V에 과제 중간 세션 kill, handoff 유무 비교) | 원칙 2를 controller 없이 직접 반증할 수 있음 | 주입 지점 설계가 필요 | 높음 |
| **놓침: 모델 축 복제** (같은 arm을 하위 모델로) | "모델과 상관없이" 전제를 시험하는 유일한 방법 | 비용 | 중간 |
| **놓침: criteria recall 감사** | 누락 행을 반증 가능하게 만듦 | 숨은 검사 매핑이 필요(평가기 쪽) | 높음, score 단계에서 |

## 5. 우선순위 재제안

**먼저 할 것**
1. 전제 문장을 ISSUE-409:13-14로 바꾸고, 모델 축을 넣을지 결정합니다.
2. step-2 누락의 원인을 숨은 검사별로 분류합니다(T5).
3. 새 arm의 사전등록 초안을 씁니다. 비교 대상은 V, 선언 매핑, graded checkout, false block 병기, margin과 n을 포함합니다(T2·T4·T6·T11).
4. controller를 구현하기 전에 장애 주입 arm으로 원칙 2를 반증 시험합니다.

**잘라낼 것**
- 자동 default 승격. n이 부족하므로 수동 판정과 기록으로 바꿉니다.
- 지표표의 아키텍처 행.
- 리뷰 verdict hard gate. advisory로 바꿉니다.
- 측정 전 core에 들어 있는 PLAN. modifier로 내립니다(T8).

**합칠 것**
- 스킬 lifecycle은 #418, 비용 예산은 #429와 합칩니다.
- measured 계측은 skill-noop·autoresearch에 유형별로 대응시킵니다(T7).
- `next(ledger)`는 `arm_search.plan` 패턴과 합칩니다.

## 6. 미검증 항목

- S=1 ⇔ G=1.0, 숨은 검사 약 150–170개는 409 표의 패턴에서 추정한 값입니다[추정].
- chain step 1의 run별 선언(declaration)은 409 코멘트에 없어서 그 단계의 거짓 완료 수를 계산하지 못했습니다.
- R이 고른 메뉴는 확인하지 않았습니다.
- 어느 host가 PostToolUse에 exit code를 싣지 않는지는 코드 주석으로만 확인했습니다.
- controller가 띄운 worker 호출이 `claude_usage`에서 가격이 매겨지는지는 [추정]입니다.
- Harness² 논문 본문과 HAL 두 scaffold의 내부 차이는 읽지 않았습니다(초록, README, 리더보드 행만 확인).
- #409 run의 compaction 발생 빈도는 계측이 없어 알 수 없습니다.
- 스킬 평가 비용은 160 runs/7 arms 평균으로 계산했습니다.
- 실행한 것은 /tmp의 Python 통계 계산(Fisher, Welch CI, 표본 크기)과 웹 조회뿐입니다. 저장소 테스트·빌드는 실행하지 않았고 파일도 수정하지 않았습니다.

[Some lines truncated to 768 chars. Use agent://ThesisOpus:raw:13-13 to read line 13 whole; cut lines run to line 15, each read the same way]