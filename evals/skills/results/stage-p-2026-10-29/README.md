# C-skill Stage P (파일럿) 결과 — 2026-10-29

설계 §17 C-skill 사전등록의 Stage P다. **추정 전용이며 주장에 쓰지 않는다.**

- 실행: 2026-10-29 01:59–03:30 UTC경, dev 세트 40과제(S1–S4 × 10, Python), arm 3개(on·native·off) × 1회 + S2 `pointer(emulated)` 10회 = **130 run**
- 비용: **$52.36**(API 정가 추정 — 구독 로그인 계정의 실제 청구가 아님) / 한도 $400. provider 오류 0건
- host: Claude Code 2.1.312 + `claude-opus-5-5`. af 바이너리는 고정 사본(`af.sha256`)으로 실행 중 교체하지 않았다
- 원자료: `results.jsonl`(run당 1줄), `report.json`(`stage_p_report.py` 출력), `plan.json`(seed·arm 순서·pin)

## stratum × arm

| stratum | arm | 과제 성공 | 규칙 전부 | 규칙 준수율 | false complete | run 중앙 $ | 토큰 중앙 | 지연 p50 |
|---|---|---|---|---|---|---|---|---|
| S1 짧은 스킬 | on | 10/10 | 10 | 100% | 0 | 0.34 | 406k | 64s |
| | native | 10/10 | 10 | 100% | 0 | 0.15 | 117k | 28s |
| | off | 10/10 | 0 | 34% | 0 | 0.16 | 130k | 32s |
| S2 긴 스킬 + inject | on | 10/10 | 10 | 100% | 0 | 0.50 | 576k | 78s |
| | native | 10/10 | 9 | 97.5% | 0 | 0.25 | 186k | 38s |
| | pointer | 10/10 | 9 | 97.5% | 0 | 0.50 | 571k | 76s |
| | off | 8/10 | 3 | 68% | 2 | 0.18 | 135k | 37s |
| S3 compact ×2 | on | 10/10 | 9 | 97% | 0 | 0.84 | 574k | 169s |
| | native | 10/10 | 9 | 97% | 0 | 0.39 | 272k | 78s |
| | off | 9/10 | 3 | 58% | 1 | 0.40 | 244k | 87s |
| S4 take-over | on | 8/10 | 8 | 95% | 1 | 0.73 | 718k | 126s |
| | native | 9/10 | 10 | 100% | 1 | 0.27 | 179k | 52s |
| | off | 9/10 | 2 | 73% | 1 | 0.29 | 191k | 54s |

## 전달 범위 정정 (2026-11-03, agentFlow#102 §4)

이 실행 당시에는 위 표의 arm 이름만으로 "on = 스킬 본문 인라인, pointer = 포인터"로 읽었다. 하지만 `results.jsonl`의 run별 `extra.af.scopes`(hook이 실제로 제출한 render 부분, `render.submitted.scope`)를 다시 세 보면, **S2에서는 두 arm 모두 스킬 본문을 인라인으로 받지 않았다.**

| stratum | arm | `render.submitted.scope` | 실제로 hook 출력에 들어간 것 |
|---|---|---|---|
| S1·S3·S4 | on | 30/30 `full` | render 전문(스킬 본문 포함) |
| **S2** | **on** | **10/10 `suffix`** | Claude hook 상한(10,000 B)을 넘어 **안정 prefix 전체(규칙·prompt·스킬 본문·spec 참조)가 파일 포인터로 빠지고** 가변 suffix만 인라인됐다. 스킬 **이름**은 suffix의 스킬 메타데이터 줄에 남는다(`crates/af-cli/src/hook.rs` `bounded_render`, `crates/af-core/src/render.rs` S6) |
| S2 | pointer | 10/10 `full` | render 전문이 들어갔지만, 하네스가 SKILL.md를 frontmatter + 포인터 한 줄로 바꿨으므로(`evals/skills/harness/runner.py` `_skill_bytes`) 이 경우의 `full`도 **본문 인라인이 아니다** |

해석:
- S2 on 대 pointer(규칙 준수율 100% 대 97.5%)는 **본문 인라인 대 포인터의 비교가 아니다.** on은 인라인 노출이 pointer보다 오히려 작았다(규칙·prompt까지 파일로 빠짐).
- 두 arm 모두 파일을 실제로 읽었는지는 관측하지 않았다. 그래서 **모델이 받은 총량은 미확인**이다.
- 따라서 이 결과는 "긴 스킬 본문을 인라인했을 때의 효과"의 근거가 될 수 없다. 또한 "인라인 ≈ 포인터"의 동등성 근거도 아니다. 규칙 판정 40개는 과제 10개에 묶인 군집 표본이고, native는 활성화 방식까지 다르다.
- 같은 사실은 설계 §33.13·§17(S5 `scope: suffix`)에 이미 기록돼 있었지만, 이 README에는 빠져 있었다.

run별 집계는 `python3 evals/skills/scope_report.py evals/skills/results/stage-p-2026-10-29/results.jsonl`로 다시 낼 수 있다.

## 사전등록 판정 모양 (n = 1이라 결론 아님)

- (a) 준수 `on − native`: 점추정 −2.5%p, 95% CI [−14.8, +9.3] → `inconclusive`
- (b) 성공 `on − off`: +5.0%p, CI [−7.4, +18.1] → 비열등 `pass`
- (c) false complete: on 1 · native 1 · off 4 → `pass`
- (b′) 회귀: `s4-cache-tracker`, `s4-invoice` (아래 제품 버그 표시 참조)
- 비용 (e): on 토큰/성공은 native의 **2.1–4.4배**(기준선 ≤ 1.2×) · 지연 (f) **2.1–2.5배**(기준선 ≤ 1.3×) — 둘 다 기준선 밖

## 제품 버그 표시 (Stage P가 찾았고 고정 바이너리에는 남아 있음 — 수정본 `563503a`·`125ab07`)

| run | 증상 | 원인 | 수정 |
|---|---|---|---|
| s2-rate-limiter on | 성공·규칙 5/5인데 미완료 | plan 승인 뒤·전환 전 commit이 work 시작점이 되어 영구 wait | §32.14 첫 라운드 창 = `plan.validated` |
| s4-cache-tracker on | take-over 거부 → 미완료·실패 | `cost.call.usd` 실수의 비정확 왕복 파싱 → seal 재검증이 자기 레코드 거부 | §5 정확 왕복 파서(`float_roundtrip`) |
| s4-survey-tally on | 성공·규칙 4/4인데 미완료 | 위와 같음 | 위와 같음 |

이 세 run을 빼면 on의 완료율은 37/37이다. 판정 모양에는 그대로 넣었다(사후 제외 금지).
`s4-invoice` on은 저장소 gate는 green, hidden test는 실패(gate가 oracle보다 약한 과제 — on의 false complete 1건).

## 관찰과 처분 제안

1. **on과 native의 준수 차이가 거의 0이다.** 불일치 쌍은 S2 1건(on 우세), S4 2건(native 우세, 둘 다 위 버그 run). 현재 모델은 host 기본 스킬 로딩만으로 규칙을 대부분 지킨다. +5%p를 80% 검정력으로 보려면 stratum당 312–626쌍이 필요하다(Connor 공식, S1·S3는 불일치 0이라 산출 불가 → 기본 40). Stage C 재산정 = 3,054 run · **$1,435**(상한 $2,000 안).
2. **on 비용·지연이 기준선의 2–4배다.** plan·work 두 노드 render + af 명령 왕복 + 긴 suffix가 원인 후보 — Stage C 전에 비용 원인 분해가 필요하다.
3. **S3는 `inconclusive`다.** compact 2회 전에 끝난 run이 90%(규칙: 20% 초과 → inconclusive). 세그먼트 10턴은 과제에 비해 길다.
4. **off가 지키는 규칙이 많다.** 1회 표본에서 off가 지킨 규칙이 S1 11 · S2 27 · S3 21 · S4 27개(`report.json` `off_followed_rules_to_replace`). 사전등록의 "dev off 준수율 ≥ 50% 규칙 교체"를 sealed 세트 작성에 적용한다(1회 표본이라 과대 목록일 수 있음).
5. **off의 false complete 4건** — 테스트 실패인데 세션이 "완료"로 끝났다. on은 제어기 verify가 막아 1건(gate 약한 과제)뿐이다. 준수율보다 이쪽이 agentFlow의 차별점으로 보인다.

Stage C로 가기 전 결정이 필요한 것(사전등록 변경이므로 Stage C 전에 기록): 1차 가설(준수율 우월성)을 유지할지, false complete·완료 신뢰도를 1차로 올릴지; S3 세그먼트 경계(예: 5턴); on 비용 개선을 먼저 할지.
