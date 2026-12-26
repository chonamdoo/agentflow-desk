<!--
date: 2026-12-05
version: v2 (v1도 같은 날짜의 같은 파일이다. v1의 근거 E1~E28과 소유자 결정은 그대로 두고, 기준 글과 견줘 빠져 있던 여덟 가지를 더했다. 바뀐 곳은 §0.1)
author: claude-fable-5-2 (설계 전용. 코드, 빌드, git 상태를 바꾸지 않았다)
baselines: agentflow-desk@64531e600 (main), agentFlow@7860e265 (코어, 읽기만)
external sources (조사 절에서만 이름을 쓴다):
  alibaba/open-code-review@22cfc246eec3436e19716c3f2af8a3d7a4bbbf38 (Apache-2.0, README:245)
  jha0313/pr-review-lite@b0a40ec183349ffe9ad89bb535be2a286430425c (MIT) kit/review.py
  kody@133d7c9da818f828425b39c1e9201e3308da36b6 (LicenseRef-Kody-FSL-1.1-ALv2-Personal)
  Anthropic, "How the Claude Code team does code review" (2026-10-15), https://claude.dev/blog/solving-code-review-at-anthropic/ (2026-12-05에 원문을 읽었다. REVIEW.md:3이 이미 인용한다)
method: git 이력 재생(SZZ-lite), 로컬 DB 읽기 전용 조회, gh API로 병합 PR 100건의 리뷰·댓글·파일 조회, 원문 읽기.
  v2 추가: gh API 재조회(리뷰 완료 시각, 커밋, check-runs, main push 실행, 브랜치 보호), 커밋 제목의 라운드 표기 집계, 뒤 라운드 수정 커밋의 blame, 위험 단계 규칙의 이력 적용
-->

# 공장 코드 리뷰 게이트 차세대 설계 (Rust) — Fable 5.2, v2

- 표기: 표시가 없는 사실은 원문이나 실측 출력으로 직접 확인한 것이다. `[추정]`은 간접 근거로 추론한 것, `[미확인]`은 확인하지 못한 것, `[제안]`은 이 문서가 새로 정하는 것이다.
- 파일 인용에서 접두 `af:`는 코어 저장소 `agentFlow@7860e265`의 경로다. 접두가 없으면 이 저장소 `64531e600`의 경로다. TS 공장 파일은 `app/apps/server/src/services/factory/` 아래에 있고 파일 이름만 적는다. `factory.ts`와 `factory-api.ts`는 `app/packages/contracts/src/` 아래의 파일이다.
- 외부 도구는 §3과 부록에서만 이름으로 부르고, 설계 절에서는 "외부 도구 A, B, C"로 부른다(ADR-0008). Anthropic 글은 설계 절에서 "기준 글"이라고 부른다.
- "보강 1~8"은 v2가 더한 여덟 가지의 번호다(§0.1). §6.6의 golden set 번호 G1~G16과 다른 것이다.

## 0. 결론

1. **원인 순위를 매길 근거가 없다.** 리뷰가 어느 파일을 봤는지 남기는 경로가 하나도 없어서, 놓친 결함이 "보지 않은 파일"(a) 때문인지 "봤지만 규칙을 적용하지 않음"(b) 때문인지 가를 수 없다. 공장 원장에는 항목이 0건이다. 그래서 첫 단계는 차단 장치가 아니라 측정 장치다. (v1과 같다)
2. **측정할 수 있었던 사실은 여덟 가지다.** v1의 넷: 병합 PR 99건에서 리뷰 지적이 달린 파일은 4,339개 중 43개(1.0%)다. 지적 64건 중 32건(P1 12건)은 후속 커밋 없이 병합됐다. 10건은 리뷰가 끝내 돌지 않은 채 병합됐다. 라운드 상한 전에는 리뷰 루프가 Round 53까지 갔다. v2의 넷: 병합 PR 100건에 사람 계정의 승인은 0건이고 63건은 열린 지 60초 안에 병합됐다. 병합 시점에 외부 봇 리뷰가 끝나 있던 PR은 99건 중 28건이다. 뒤 라운드 수정이 고친 줄의 76%는 앞 라운드 수정이 넣은 코드다. CI를 켠 뒤 main head 49개 중 36개가 red다.
3. **1차 지표를 사람 시간으로 바꾼다.** 변경당 사람 승인 수, 사람 결정 수, 사람 대기 시간이 1차 지표이고 revert와 그 대리 지표가 가드레일이다. 지금은 이 가운데 어느 것도 기록되지 않는다(§6.3).
4. **만들 것은 `server-rs/crates/af-review-gate` 하나다.** 입출력이 없는 순수 크레이트다. v1의 일(매니페스트, 커버리지와 위치 판정)에 넷을 더한다: 지적 처리의 네 분류, 변경이 정하는 위험 단계와 병합 자격, 회로 차단기, 지표 계산. 판정은 증거일 뿐이고 병합은 원장의 상태 전이로만 일어난다.
5. **코어에 이미 절반이 있다.** `af:crates/af-review`가 커버리지 집계와 위치 검증을 갖고 있고 리뷰 노드는 승인 2개 이상을 요구한다. 이 저장소 프로필에서는 커버리지 검사가 꺼져 있고 원장에는 개수만 남는다.
6. **모델 호출이 드는 것은 전부 Class B이고 측정 뒤에 연다.** 리뷰어 품질 평가의 유료 실행, 지적 검증(여러 리뷰어의 투표), 리뷰어의 "사람이 봐야 한다" 요청이 여기에 든다. 시험은 cassette만 재생한다.
7. **단계는 넷이다.** 0단계 측정(병합에 영향 없음) → 1단계 shadow(`observe`) → 2단계 Class A 검사만 `enforce` → 3단계는 측정값이 뒷받침하는 것만 연다(부록 B).
8. **소유자 질문은 새로 4건이다(§8).** v1의 7건은 결정됐고 부록 C에 그대로 옮겼다. 새 질문은 자동 병합 자격의 범위(Q8), 차단기를 원장에 남기는 방법(Q9), 리뷰어 평가의 유료 실행(Q10), 사람 승인을 증명하는 방법(Q11)이다.

### 0.1 v1과 달라진 것

| 보강 | 기준 글의 내용 | v1 | v2 |
|---|---|---|---|
| 1 | 사람 시간이 1차 지표, revert와 사고가 가드레일 | 점수판 지표(revert, 첫 통과, 라운드, 비용)만 | §6.3의 H1~H4, GR1~GR4와 자료 대응표. 근거 E29~E31, E45 |
| 2 | 수렴 분포(1회 통과 비율, 5라운드 이상 비율, 평균 리뷰 수) | 평균 수정 라운드만 | §6.3의 C1~C4, 이력 기준값 E38, E39, 지적 나이 분류(§4.3) |
| 3 | 지적에 대한 응답 네 분류, 깨끗한 PR의 오경보 | `Open`, `Addressed`, `Disputed`, `WaivedByHuman` | 결과와 닫은 주체를 나눈 처리 기록(§4.3), R15, N1~N4, 오경보 측정(§6.7). 근거 E40 |
| 4 | 사고를 평가 사례로, 리뷰어를 바꿀 때마다 채점 | 없음 | §6.7 평가 루프(Class B, B8), Q10 |
| 5 | 지적을 여러 에이전트가 검증하고 비결함 지적은 버림 | "모델로 한 번 더 거름"을 버림 | R14, 1단계 일치 측정, 3단계 실험(§6.8, B9) |
| 6 | 변경이 위험 단계를 정함, 신뢰 작성자, 에이전트 승인은 사람 자리를 못 채움, 승인은 커밋 하나에 | 경로 점수를 버리고 정책 경로만 R10 | §4.5의 R16~R22, E41, Q8, Q11 |
| 7 | 지표가 움직이면 승인을 조이는 차단기(글도 아직 없다고 적음) | "벗어나면 `observe`로 되돌린다"(사람이 한다) | §4.6, T22, T23, Q9 |
| 8 | 층 구조 | 없음 | §3.5 |

## 1. Phase 0 — 근거

### 1.1 v1의 근거 표

| # | 사실 | 수치 | 출처 |
|---|---|---|---|
| E1 | 공장이 이 환경에서 돈 적이 없다 | `factory_items` 0, `factory_lessons` 0, `factory_digests` 0, `self_improvement_proposals` 0, `factory_loops` 1행(`{"mode":"assisted"}`) | `~/.agentflow-desk/agentflow.db` 읽기 전용 조회. `codeden.db`, `~/.codeden/codeden.db`도 `factory_items` 0 |
| E2 | Rust 공장 tick은 빈 probe다 | `"executed": false`, `"reason": "no_autonomous_worker_attached"` | `server-rs/crates/af-desk-server/src/factory/mod.rs:393`, `server-rs/crates/af-desk-db-delivery/src/factory.rs:273,337,360` |
| E3 | af 실행 원장에 리뷰 증거가 없다 | 실행 1건, 레코드 14개, `evidence.review` 0개, `run.blocked`로 끝남. 제어 원장 `start.requested` 7, `start.cancelled` 6. 코어 저장소 실행 0건 | `.git/agent-flow/runs/01a22e8c-…/ledger.jsonl`, `control.jsonl` |
| E4 | 이력 규모 | 커밋 1,750개(2026-11-19~12-04). first-parent 반영 단위 571개: GitHub PR 92, 로컬 병합 179, 직접 커밋 300 | `git log --first-parent` |
| E5 | revert로는 이탈을 셀 수 없다 | revert 커밋 1건(`213941171`, 레거시 TS 삭제 #167). "This reverts commit" 0건 | `git log --grep` |
| E6 | 나중에 수정된 반영 단위 | 569개 중 342개(60%). GitHub PR 49/91(54%), 로컬 병합 142/179(79%), 직접 151/299(51%). PR #68(초기 가져오기) 제외 | SZZ-lite(부록 A). 상한값이다 |
| E7 | 반영 뒤 수정 커밋 | 제목이 `fix`로 시작하는 비병합 커밋 671개. 그중 376개가 앞선 반영 단위의 줄을 고친다. 리뷰 라운드 커밋과 #68 기원을 빼면 234개(기원: 로컬 병합 88, GitHub PR 85, 직접 61) | 같은 방법 |
| E8 | 크기와 이후 수정 | 10파일 이하 159/343(46%), 11~40파일 146/183(80%), 41~150파일 28/34(82%), 150파일 초과 9/9 | 같은 방법. 단위 중앙값 8파일, p90 33파일 |
| E9 | 교차 파일 대리 지표 | 234개 중 96개가 여러 컴포넌트를 고친다. 39개(17%)는 원래 단위가 건드리지 않은 컴포넌트를 고친다 | 같은 방법 |
| E10 | 외부 리뷰 봇 X의 최종 상태 | 지적 없이 완료 65, 지적 있고 완료 24, 실패 9, 사용 한도 1 (PR 99건) | `gh api` PR 리뷰·댓글 |
| E11 | 외부 리뷰 봇 Y | 줄 단위 댓글 0건. "파일이 너무 많음(150개 상한)"으로 건너뜀 6건(#82, 90, 126, 130, 136, 137). 한도 초과 16건 | 같은 출처 |
| E12 | 줄 단위 지적 | 64건(P1 30, P2 34), PR 24건에 분포. PR당 중앙값 3, 최대 6. 병합 뒤에 달린 것 1건 | 같은 출처 |
| E13 | 지적이 닿은 파일 | 변경 파일 4,339개 중 43개(1.0%). 나중에 수정된 파일 469개 중 지적이 있었던 파일 6개(1.3%) | E12와 E6을 파일 단위로 결합 |
| E14 | 큰 PR | 50파일 초과 PR 18건, 3,158파일. 지적 10건이 6개 파일에 달림. 15건이 나중에 수정됨(354파일, 그중 지적이 있었던 파일 4개) | 같은 방법 |
| E15 | "지적 없음"과 이후 수정 | 지적 없이 완료된 65건 중 38건이 나중에 수정됨(수정 커밋 198개) | 같은 방법 |
| E16 | 지적 처리 | "Fixed in …" 답글 25건. 지적 뒤 같은 경로를 고친 PR 내 커밋이 있는 것 28건. 후속 커밋 없이 병합된 것 32건(P1 12, P2 20), PR 12건. 그 32건의 파일에 나중에 수정 커밋이 들어온 경우 0건 | 같은 방법 |
| E17 | 리뷰 없이 병합 | 최종 상태가 실패 또는 한도인 PR 10건이 병합됨. 그중 4건이 나중에 수정됨 | E10 |
| E18 | 지적 위치 | 리뷰한 head 기준으로는 64건 전부 hunk 안. 최종 PR diff 기준으로는 hunk 안 57, hunk 밖 3, API가 patch를 주지 않음 4 | `original_commit_id` 대 merge-base diff, PR files patch |
| E19 | 수렴 실패 | 라운드 상한 전 "Round 53"(`95350e683`, 2026-11-28). 상한은 `c48332548`(2026-11-28)에 들어옴. 상한 뒤 라운드 커밋이 있는 단위 69개: 최대 R1 38, R2 22, R3 9. 그중 나중에 수정된 것 25, 13, 5 | 커밋 제목. v2가 다른 정규식으로 다시 센 값은 E38 |
| E20 | 경로 정규식 위험 점수 backtest | low 2/66(3%), medium 294/444(66%), high 46/59(78%). high를 경고로 쓰면 정밀도 0.78, 재현율 0.13. 기준 비율 0.60 | 외부 도구 B의 `score()`를 E6 단위에 적용 |
| E21 | 공장 리뷰어 판정에는 위치도 커버리지도 없다 | `ReviewVerdict`는 `summary`, `criteria`, `vision`, `tests`, `security.concerns`, `followUps`, `blockers`, `lessons` | `app/packages/contracts/src/factory-api.ts:124-181` |
| E22 | 공장 리뷰 검사는 `approve` 여부만 본다 | `verdict === "approve"`. docs 파이프라인은 리뷰를 건너뜀 | `checks.ts:224,235` |
| E23 | 공장 병합은 GitHub API 직접 호출이다 | `ctx.github.merge` | `merge.ts:213` |
| E24 | 재리뷰 지시문에 범위가 없다 | "diff-only"라고만 쓰고 어느 head부터인지 주지 않는다 | `prompts.ts:422-433` |
| E25 | 자동 재리뷰가 상한 뒤에 새 리뷰를 연다 | `MAX_AUTO_REREVIEWS = 3`, 재개 때 `attempts`를 0으로 되돌림. `reviseRoundsAllowed`는 수정 라운드만 센다 | `rereview.ts:28,39,74,137`, `owned.ts:143-158`. 코드 읽기로 확인했고 실행으로는 확인하지 않았다 |
| E26 | 코어 커버리지 검사는 기본이 꺼짐이다 | `require_full_coverage`의 기본은 `false`. 이 저장소 프로필에 `review:` 절이 없고 `.agent-flow/review-rules.yaml`도 없다 | `af:crates/af-decl/src/review_rules.rs:182`, `.agent-flow/profiles/generic.yaml` |
| E27 | 코어 원장에는 개수만 남는다 | `ReviewCoverage`, `ReviewGrounding`은 합계 필드다 | `af:crates/af-core/src/record.rs:1094,1106` |
| E28 | 매니페스트 시험 계산 | 569 단위의 파일 10,235개 중 `REVIEW.md` §4 제외 대상과 바이너리는 58개(0.6%). 정책 경로를 건드린 단위 26개(4.6%), 상한 뒤 354개 중 23개(6.5%). 10파일 묶음으로 나누면 1묶음 344, 2~4묶음 182, 5~15묶음 34, 15묶음 초과 9 | E4 단위에 §4.4 규칙을 적용 |

### 1.2 v2에서 더 잰 것

2026-12-05에 `64531e600`과 GitHub의 병합 PR 100건(#68~#212)으로 쟀다. 방법은 부록 A의 7~13이다.

| # | 사실 | 수치 | 출처 |
|---|---|---|---|
| E29 | 사람 계정의 승인이 없다 | 병합 PR 100건 모두 작성자와 병합자가 같은 계정이다. 사람 계정의 `APPROVED` 리뷰 0건(중앙값 0, p95 0). 사람 계정 리뷰 25건은 전부 답글에 딸린 `COMMENTED`다 | `gh pr list --state merged`, `pulls/<n>/reviews` |
| E30 | 사람 계정의 댓글 | 29건(지적에 단 답글 25, 이슈 댓글 4), PR 12건에 분포. PR당 중앙값 0, p95 3, 최대 3. 에이전트가 같은 계정으로 글을 쓰므로 계정으로는 사람과 에이전트를 가를 수 없다 `[추정]`(#126의 이슈 댓글 "Addressed all 4 Codex PR review findings in commit …"처럼 수정 요약 형식의 글이 이 계정으로 올라와 있다) | `pulls/<n>/comments`, `issues/<n>/comments` |
| E31 | PR은 병합 직전에 열린다 | 생성부터 병합까지 중앙값 4.5초, p95 1,756분(29.3시간). 60초 안에 병합 63건, 10분 안에 65건 | `createdAt`, `mergedAt` |
| E32 | 외부 봇 리뷰는 대부분 병합 뒤에 끝났다 | 봇 X의 상태 댓글 99건(#138은 없음). 리뷰 계기는 99건 모두 "PR opened" 한 번이다. 병합 전에 끝난 것 28(지적 있음 23, 없음 5), 병합 뒤에 끝난 것 61(지적 없음 60, 있음 1), 실패 10 | 상태 댓글의 `codex-review-state:v1` JSON과 완료 시각 |
| E33 | 지적이 풀리지 않은 채 병합됐고 보안 리뷰는 돌지 않았다 | 지적이 있던 24건 모두 `has_unresolved_findings: true`인 채 병합. `security_review.status`는 99건 모두 `null` | 같은 JSON |
| E34 | 리뷰한 커밋과 병합된 head가 다르다 | 완료된 89건 중 15건(지적 있음 12, 없음 3)은 리뷰한 커밋 뒤에 커밋이 1~4개 더 들어갔다. 재리뷰는 없었다(E32) | 상태 JSON의 `commit_sha` 대 `headRefOid`, `pulls/<n>/commits` |
| E35 | PR head에서 CI가 돌지 않았다 | 99건은 GitHub Actions 실행 0건(2026-12-02 전에는 CI를 돌리지 않는 규칙이 있었다, `IMPLEMENTER-GUIDE.md:61`). #212는 병합(04:16:42Z) 뒤에 CI가 실패로 끝났다(04:18:30Z) | `commits/<sha>/check-runs` |
| E36 | main의 CI | 2026-12-02T01:21Z부터 12-04T13:08Z까지 push CI가 돈 head 49개 중 red 36(73%), green 12, 취소 1. red 36개의 반영 경로는 직접 push 26, 로컬 병합 7, PR 3. 기준 커밋 `64531e600`도 red다. 실패 6건을 열어 보니 모두 "Run 10-stage ADR Development Guide CI gate" 단계다. 어느 stage인지는 `[미확인]` | `gh run list --branch main --event push`, `gh run view` |
| E37 | GitHub 쪽 승인 장치가 없다 | 브랜치 보호 없음(`branches/main/protection`이 404 "Branch not protected"), rulesets `[]`, `CODEOWNERS` 없음, PR 템플릿 없음, `allow_auto_merge: false`, 워크플로에 `merge_group` 계기 없음 | `gh api`, 파일 목록 |
| E38 | 수렴 분포(로컬 경로) | 커밋 제목에 라운드 표기가 있는 단위 80개(571개 중). 단위 안 최대 라운드 1: 35(44%), 2: 25, 3: 13, 4: 1, 5 이상: 6(7.5%. 값은 5, 8, 9, 12, 14, 53). 평균 2.86. 상한 뒤 병합 68개: 1: 31(46%), 2: 24, 3: 12, 53: 1(상한 전에 돈 루프가 상한 뒤에 병합됐다). 평균 2.47, 그 한 단위를 빼면 1.72. 상한 전 12개 중 5 이상은 5개 | 커밋 제목. 표기가 없는 491개가 리뷰를 거쳤는지는 알 수 없다 |
| E39 | 뒤 라운드 수정이 고친 줄의 기원 | 병합 단위 23개의 라운드 2 이상 수정 커밋 132개가 지우거나 고친 줄 25,585개: 앞 라운드 수정이 넣은 줄 19,438(76.0%), 원래 변경의 줄 4,317(16.9%), 단위 이전부터 있던 줄 1,830(7.2%). Round 53 루프(커밋 35개, 7,799줄): 86.1%, 13.9%, 0%. 상한 뒤 라운드 3 이하(커밋 19개, 1,978줄): 43.5%, 45.7%, 10.8% | blame. "지적된 줄"이 아니라 "수정 커밋이 고친 줄"이라 대리 지표다 `[추정]` |
| E40 | 지적에 대한 응답의 종류 | 64건 중 "고쳤다" 답글 25(P1 13, P2 12), 답글 없음 39(P1 17, P2 22). "지적이 틀렸다", "의도한 동작이다", "고칠 가치가 없다"에 해당하는 답글 0건 | 답글 본문 |
| E41 | 위험 단계 시험 계산 | §4.5의 규칙을 571 단위에 적용: 사람 필수 90(15.8%), 표준 438(76.7%), 낮음 43(7.5%). 상한 뒤 354개: 54(15.3%), 271, 29. 사람 필수 목록의 구성별 단위 수(겹침 있음): v1 정책 경로 27, CI 8, 마이그레이션 32, 계약과 모델 23, 배포·서명·라이선스 16. 파일 수 중앙값은 낮음 1, 표준 8, 사람 필수 18 | `git diff --name-only`. 정책 경로 27은 v1의 26(E28, #68 제외)과 분모가 다르다 |
| E42 | 코어 리뷰는 승인 수를 요구하고 지적 단위 투표는 없다 | 리뷰 노드의 `min_approvals`는 2 이상(검증 V10). 리뷰어 풀은 설치가 고정한 프로바이더 CLI 중 실행기가 있는 것(`claude`, `codex`)이다. `quorum`, `unanimous`, `panel`은 검색 0건 | `af:crates/af-cli/src/review.rs:7-15,756`, `af:crates/af-core/src/graph.rs:1918` |
| E43 | 코어의 사람 승인 레코드는 주체와 대상의 다이제스트를 담는다 | `authorized_by`, `recorded_by`, `display_sha256`, `item_digest`, `delta_digest`. 승인은 사람 주체를 요구한다 | `af:crates/af-core/src/record.rs:1478-1487,2345-2386`, `CONTRACTS.md:438` |
| E44 | 기준 글의 장치 여럿이 TS 공장에 있다(동결된 코드이고 이 환경에서 0행, E1) | 신뢰 작성자만 자동 병합(`trust.ts:46-51`). 보호 영역은 사람에게(`policy.ts:204-230`, `outcomes.ts:72-118`). 승인은 head 하나에 묶임(`approval.ts:138-141`, `queue.ts:183`). 연속 실패 3회면 루프 정지(`factory.ts:100`, `policy.ts:88-90`, `outcomes.ts:49-63`). revert 뒤에도 main이 red면 정지(`revert-watch.ts:75-99`). 병합 대기열의 재시험(`factory.ts:56-63`). 보안 검사(`checks.ts:283-291`). 표본 확인(`factory-api.ts:447`). 하루 병합 상한(`factory.ts:73`). Rust 쪽에는 kill switch와 빈 tick만 있다(`af-desk-db-delivery/src/factory.rs:213,273`) | 코드 읽기 |
| E45 | 점수판에 사람 시간이 없다 | Rust `factory_scorecard`는 `firstPass`, `reviseRounds`(합계), `reverted`, `spotChecked`, `spotProblems`를 낸다. 사람 승인 수, 사람 결정 수, 사람 대기 시간, 라운드 분포, 지적 처리 분류는 없다. `inbox_items`에 `kind`, `created_at`, `resolved_at`이 있지만 로컬 DB는 0행 | `af-desk-db-delivery/src/factory.rs:810,873,879,889,932-936`, `scorecard.ts:63-79`, `app/apps/server/drizzle/20261107084614_init/migration.sql:87-106` |
| E46 | 유료 평가의 선례가 있다 | `tools/skill-eval-loop`: 기본은 유료 호출 0건, `CI=true`에서 라이브 옵션은 거부, 수동 라이브는 예산 상한(`budget_exceeded`, 종료 코드 6), 봉인한 벤치마크의 sha256 검증, 심사 모델과 실행 모델 분리, `MAX_HILL_ROUNDS = 3` | `docs/adr/0017-ops-hardening-cache-hygiene-and-eval-boundaries.md:150-166` |

### 1.3 이탈 유형별 집계

반영 뒤 수정 커밋 234개에서 40개를 뽑아(시드 20261205) 제목과 변경 파일로 분류했다. 분류는 사람이 원문 diff를 다시 읽은 것이 아니므로 전부 `[추정]`이다.

| 유형 | 건수 | 대표 커밋 | 비고 |
|---|---|---|---|
| 원래 변경 줄 안의 결함. (a)와 (b)를 가를 수 없음 | 19 | — | 커버리지 기록이 없어서 가르지 못한다 |
| (b) 봤지만 규칙을 적용하지 않음 | 3 | `66b075f74`, `6898f9432`, `9f6251152` | 규칙 문서가 이미 있던 경우만 셌다 |
| (c) 지적이 틀린 줄에 달림 | 0 | — | GitHub가 위치를 강제한다. 공장과 로컬 리뷰의 `file:line`은 기록이 없어 `[미확인]` |
| (d) 다른 파일의 맥락이 필요 | 8 | `aecf07d8d`, `80c1c406d`, `1b1862c79`, `16f616922` | E9의 17%와 같은 방향 |
| (e) 리뷰로 잡을 수 없음(명세, 실행 시점) | 9 | `b20e50a99`, `02e5f0b55`, `65a35dd85`, `533b1905c` | 레이아웃 실측, 실행 환경 |
| 잡음 | 1 | — | 수정이 아닌 커밋 |

(a) "보지 않은 파일"은 직접 센 수가 없다. 간접 근거만 있다: E13(지적이 닿은 파일 1.0%), E14(큰 PR에서 3,158파일 중 6개), E11(150파일 초과는 통째로 건너뜀), E17(리뷰가 돌지 않은 채 병합 10건), E32(병합 시점에 리뷰가 끝나 있던 PR 28/99).

### 1.4 한계와 확인하지 못한 것

- SZZ-lite는 상한값이다. 제목이 `fix`인 기능 커밋과 blame 잡음이 섞인다. 2026-11-29에 TS 파일이 대량 삭제돼 그 뒤의 수정은 덜 잡힌다.
- "지적이 없는 파일"은 "보지 않은 파일"과 같지 않다. 외부 봇은 본 파일 목록을 남기지 않는다.
- E16의 32건이 오탐인지, 다른 곳에서 고쳐졌는지, 무시됐는지는 `[미확인]`이다. E40이 보이듯 응답 기록이 "고쳤다" 한 종류뿐이다.
- 로컬 듀얼 리뷰(CLAUDE.md 9항)의 출력은 저장소에도 로컬 DB에도 남아 있지 않다. 남은 것은 커밋 제목뿐이다. 그래서 두 리뷰어의 지적이 얼마나 겹쳤는지, 사람이 읽는 데 얼마나 썼는지는 잴 수 없다.
- E31의 "4.5초"는 사람 대기가 없었다는 뜻이 아니다. 검토는 PR을 열기 전에 로컬에서 끝났고 그 시간은 기록되지 않았다 `[추정]`.
- 사고(incident)를 적는 곳이 없다. revert는 1건뿐이고(E5) 그것도 결함 때문이 아니다. 그래서 가드레일은 대리 지표(E6, E36)로만 잴 수 있다.
- E38의 라운드 표기는 "그 라운드의 지적을 고친 커밋"을 뜻한다고 봤다 `[추정]`. 한 단위에 표기가 여럿이면 가장 큰 값으로 센다. 요구 번호처럼 쓰인 표기(`M8-R2` 같은 것)가 든 제목이 5~6개 섞여 있다. v1의 E19와 수치가 다른 까닭(69개: 38, 22, 9 대 68개: 31, 24, 12, 1)은 정규식 차이로 보이지만 `[미확인]`이다.
- v2의 단위 분류는 v1(E4: GitHub PR 92, 로컬 병합 179, 직접 300)과 7건이 다르다. v2는 병합 커밋 제목이 `Merge pull request #<번호>`인 것(86)과 제목 끝에 `(#<번호>)`가 붙은 것(13)을 PR로 세어 PR 99, 로컬 병합 172, 직접 300이 됐다. 뒤의 13개에는 이슈 번호를 붙인 로컬 병합이 섞여 있다. E36, E38, E39, E41의 "PR", "로컬 병합"은 v2 분류다. 합계 571은 같다.
- E39는 직접 커밋으로만 이루어진 단위 14개를 뺐다(단위 안 순서가 없다).
- 공장의 revert 비율, 첫 통과 병합 비율, 수정 라운드, 항목당 비용은 행이 0개라서 비교 기준이 없다(E1).
- 외부 도구 A가 README에 실은 벤치마크(저장소 50개, PR 200건, 언어 10개, 결함 1,505건에서 정밀도와 F1이 높고 토큰은 약 1/9, 재현율은 낮음)는 제작사 발표다. 재현하지 않았다.
- 기준 글의 수치(1회 통과 65%→78%, 5라운드 이상 8.9%→1.5%, 평균 리뷰 2.08→1.32, 반복 지적의 59%가 첫 리뷰 때부터 있던 코드)는 다른 저장소의 것이다. 이 문서의 목표값으로 쓰지 않는다.

## 2. 문제 정의

**리뷰가 본 범위, 지적의 처리 결과, 사람이 쓴 시간이 기록되지 않는다. 그래서 놓친 결함이 보지 않은 탓인지 봤는데 놓친 탓인지 가를 수 없고, 보지 않은 채 승인돼도 막는 장치가 없고, 리뷰를 바꿨을 때 사람 시간이 줄었는지 다른 곳으로 옮겨 갔는지 말할 수 없다.**

| 관측 | 근거 | 현재 장치의 빈 곳 |
|---|---|---|
| P1. 리뷰 범위가 기록되지 않는다 | E13, E14, E21, E27 | 공장 판정은 자유 서술이다. 코어는 개수만 남긴다 |
| P2. 리뷰가 돌지 않아도, 끝나지 않아도 병합된다 | E11, E17, E32, E35 | 외부 봇의 실패, 건너뜀, 미완료는 병합 조건이 아니다. PR head의 CI도 조건이 아니다(E37) |
| P3. 지적의 절반이 처리 기록 없이 병합된다 | E16, E33 | 지적마다 처리 상태를 남기는 곳이 없다 |
| P4. 큰 변경일수록 나중에 수정된다 | E8, E14 | 공장 기본 상한은 5,000줄이고 파일 수 상한은 없다(`factory-api.ts:345-347`). 예전 상한은 800줄, 40파일이었다(`:326`) |
| P5. 리뷰 루프가 수렴하지 않는다 | E19, E25, E38, E39 | 상한은 프롬프트 문구와 TS 카운터에 있다. 자동 재리뷰는 상한 밖에서 돈다 |
| P6. 위치와 승인은 리뷰한 head에 묶어야 맞는다 | E18, E34 | 재리뷰 지시문에 head 범위가 없다(E24). GitHub 경로에서는 리뷰 뒤의 커밋이 재리뷰 없이 병합된다 |
| P7. 사람 시간이 재어지지 않는다 | E29, E30, E31, E45 | 점수판에 사람 승인, 사람 결정, 사람 대기가 없다. 사람의 검토는 기록이 남지 않는 로컬에서 일어난다 |
| P8. 잡음을 잴 수 없다 | E40, E16 | 응답 기록이 "고쳤다" 하나뿐이다. 지적이 틀렸는지, 의도한 동작인지, 고칠 가치가 없는지를 적는 곳이 없다 |
| P9. 사람 승인이 변경의 위험에 묶여 있지 않고, GitHub 계정으로는 사람을 증명할 수 없다 | E29, E37, E41, E44 | Rust와 af 경로에 위험 단계가 없다. TS 공장의 보호 영역과 신뢰 작성자는 동결된 코드에 있다 |
| P10. 가드레일이 움직여도 조이는 장치가 없다 | E36, E44 | main이 73% red인 동안에도 반영이 이어졌다. TS 공장의 연속 실패 정지는 Rust 쪽에 없다 |

순위에 대해 말할 수 있는 것과 없는 것을 나눈다.

- 말할 수 있다: 표본의 22%(9/40)는 리뷰로 잡을 수 없는 유형(e)이다. 이 몫은 리뷰 게이트가 아니라 verify 게이트(`CONTRACTS.md` §22)가 맡는다. 리뷰 게이트의 성과 지표에서 뺀다. §3.5의 층 1에 해당한다.
- 말할 수 있다: (c)는 GitHub 경로에서 0건이다. 위치 검증은 결함을 줄이려는 것이 아니라 지적을 파일과 줄에 묶어 P1, P3, P8을 잴 수 있게 하려고 둔다.
- 말할 수 있다: 이 저장소의 수렴 실패는 기준 글이 적은 형태와 다르다. 기준 글에서는 뒤 라운드가 오래된 코드를 더 캐냈고, 여기서는 뒤 라운드가 앞 라운드의 수정을 다시 고쳤다(E39: 76%). 그래서 "새 diff만 본다"만으로는 줄지 않는다. 라운드 상한과, 수정 라운드를 만드는 지적 자체를 줄이는 장치(R14, §6.8)가 함께 필요하다.
- 말할 수 없다: 표본의 47%(19/40)가 (a)인지 (b)인지. 이 비율이 나와야 묶음 리뷰(a용)와 경로별 규칙(b용) 중 무엇에 먼저 돈을 쓸지 정할 수 있다. 그래서 0단계의 산출물은 이 비율이다.
- 말할 수 없다: P4가 인과인지. 큰 변경은 리뷰와 무관하게 결함이 많다.
- 말할 수 없다: 지적의 몇 %가 잡음인지(P8). 이 값이 없으면 지적 검증(보강 5)에 호출을 쓸 이유를 댈 수 없다.

## 3. Phase 1 — 외부 메커니즘과 이탈 유형 대응

"유지"는 관측된 유형에 대응하고 이 저장소에 없는 것만 붙였다. "이미 있음"은 코어나 이 저장소에 같은 장치가 있어 새로 만들지 않는다는 뜻이다.

### 3.1 외부 도구 A: alibaba/open-code-review

| 메커니즘 | 원문 | 대응 유형 | 판정 | 이유 |
|---|---|---|---|---|
| 파일마다 한 번 정하는 포함/제외와 제외 사유 | `internal/agent/selection.go:43,70` | (a) | 이미 있음, 보강 | 코어에 `exclusion_reason`이 있다(`af:crates/af-review/src/diff_index.rs:160`). 다른 점: A는 시험 파일을 기본 제외하고, 코어는 시험과 `.agent-flow/`, 워크플로를 항상 리뷰 대상으로 둔다(`:137`). 코어 쪽을 따른다 |
| 너무 큰 파일을 사유와 함께 제외 | `selection.go:57` | (a) | 유지(의미 변경) | 제외가 아니라 "리뷰하지 못함"으로 기록하고 승인을 막는다. 조용히 빠지는 것이 E11의 형태다 |
| 분모를 리뷰 전에 고정하고 종료 상태를 커버리지에서 도출 | `internal/agent/agent.go:656,1281,1324` | (a) | 유지 | P1, P2에 직접 대응한다. 코어는 개수만 남긴다(E27) |
| 10파일 묶음, 토큰 예산, 파일별 대체 경로 | `internal/agent/grouping.go:22,68,115` | (a), 일부 (d) | 3단계로 보류 | E8, E14가 뒷받침하지만 인과는 미확인이다. 결정적 부분만 가져오고 모델이 묶음을 정하는 호출은 버린다(게이트 경로에 유료 호출과 비결정성이 들어온다) |
| 경로별 규칙, 계층 우선순위, 설정 해시 | `internal/config/rules/system_rules.go:150,448,467,490` | (b) | 이미 있음, 측정 뒤 결정 | 코어에 `review.rules`가 있고 이 저장소에서 쓰지 않는다(E26). (b)는 표본 3건이다. 새 규칙 엔진은 만들지 않는다. 설정 해시를 매니페스트에 넣는 것만 가져온다 |
| 모델이 준 줄 번호 대신 코드 조각으로 위치를 찾음 | `internal/diff/resolver.go:16,63,101,155,251` | (c) | 이미 있음, 재사용 | 코어에 `GroundingStatus`가 있다(`af:crates/af-review/src/grounding.rs:9,244`). 같은 네 상태를 쓴다 |
| 위치를 못 찾으면 모델에게 다시 물음 | `internal/diff/relocation.go:49` | (c) | 버림 | 유료 호출이다. 대신 제출을 반려하고 리뷰어가 다시 낸다 |
| 모델로 지적을 한 번 더 거름 | `agent.go:1883`, `task_template.json:22` | 오탐 | 3단계로 보류(v1은 버림) | 오탐 비율이 `[미확인]`이다(E16, E40). 먼저 처리 결과를 잰다. 기준 글이 같은 장치를 실험으로 확인하고 쓴다고 적어서 버림에서 보류로 바꿨다(§6.8) |
| 도구 호출 인자 복구 | `internal/tool/comment_args_repair.go` | 없음 | 버림 | 공장은 스키마 검증 뒤 재제출을 요구한다(`prompts.ts:277`) |
| 비밀 경로 제외 | `selection.go:80` | 없음 | 사유 값으로만 | 리뷰어가 읽으면 안 되는 파일이다(CLAUDE.md 3항). 사유 `secret_path`로 기록하고 사람에게 넘긴다 |

### 3.2 외부 도구 B: jha0313/pr-review-lite

| 메커니즘 | 원문 | 대응 유형 | 판정 | 이유 |
|---|---|---|---|---|
| 경로 정규식 위험 점수 | `kit/review.py:93` | 이탈 예측 | 버림 | E20: 정밀도 0.78은 기준 비율 0.60과 차이가 작고 재현율은 0.13이다. 결함을 예측하는 점수는 만들지 않는다. 대신 "틀렸을 때 비싼 경로"를 사람이 적은 목록으로 단계를 정한다(§4.5) |
| 점수의 "문서와 시험만이면 low" | 같은 함수 | 없음 | 유지(좁힘) | low는 2/66(3%)이다. 시험 파일을 빼고 문서만 남긴 것을 `Low` 단계의 정의로 쓴다(§4.5) |
| 추가된 줄에만 댓글을 허용, 위치 없는 차단 지적은 버리지 않고 병합을 막음 | `review.py:170,204,218` | (c) | 유지 | 위치를 못 찾은 차단 지적을 버리면 P3이 커진다. "위치 없는 차단"으로 남긴다 |
| 잘린 patch 감지, 파일 목록 개수 대조 | `review.py:152,482` | (a) | 유지 | 리뷰어가 잘린 diff를 보면 본 것처럼 기록된다. `backtest.rs:597`의 `truncated`와 같은 신호를 실패로 다룬다 |
| 규칙을 base 브랜치에서 읽음 | `review.py:473` | (a)의 전제 | 유지 | PR이 자기 리뷰 규칙을 바꿀 수 없어야 분모가 믿을 만하다. §3.3의 자기 보호와 묶는다 |
| head 고정과 병합 직전 재확인 | `review.py:299` 외 | (c) | 이미 있음 | `af merge --expect`와 판정의 head 기록이 한다. E18, E34가 필요성을 보인다 |
| 댓글 5개 상한 | `review.py:216` | 잡음 | 버림 | PR당 중앙값 3, 최대 6이다(E12). 개수 상한은 잡음을 재지 못한다. 잡음은 처리 분류로 잰다(N2) |

### 3.3 외부 도구 C: kody

라이선스가 `LicenseRef-Kody-FSL-1.1-ALv2-Personal`이다. 수정된 FSL-1.1로 경쟁 용도를 제한하고 허용 목적을 개인, 가족, 비영리, 교육으로 둔다. **아이디어만 비교했고 코드, 설정, 문구를 옮기지 않는다.** 구현할 때도 그 저장소의 원문을 보면서 옮겨 적지 않는다. 이 표에는 줄 번호를 적지 않았다.

| 메커니즘 | 우리 쪽 대응물 | 대응 유형 | 판정 | 이유 |
|---|---|---|---|---|
| `ship-pr`: 결정적 tick이 한 단계씩 지시하고 `exit.done`까지 감. "유효한 리뷰 지적을 처리한 뒤"에만 병합 | af의 `next()` 순수 함수, 공장 tick | P3 | 유지(아이디어) | 병합 전 조건 "차단 지적마다 처리 상태가 있다"를 판정 규칙으로 둔다(§4.4 R9) |
| `ship-pr`: 에이전트가 위험도 low/medium/high를 스스로 고름 | 경로로 정해지는 단계(§4.5) | 없음 | 버림 | 자기 신고다(CLAUDE.md 3항). 기준 글도 "작성자가 아니라 변경이 단계를 정한다"고 적는다 |
| `ship-pr`: 병합 직전에 마이그레이션 번호를 현재 main과 대조. PR CI는 merge-base와 비교하기 때문 | `fast-merge.ts:54,69,82,156`의 `ClashGroup`(`dependencies`, `migrations`) | (e)에 가까움: 리뷰 뒤에 base가 움직임 | 보류, 측정 | 관측 1건(`9f6251152`, 두 브랜치가 ADR 번호 0018을 같이 씀). ADR 번호는 clash group에 없고 `af-adr-lint/src/rules.rs`에 번호 중복 규칙도 없다(검색 0건). backtest에서 2건 이상 나오면 번호 붙은 문서를 clash group에 더하고 중복 lint를 만든다. 마이그레이션 경로는 §4.5에서 사람 필수 목록에 넣는다 |
| `BUGBOT.md`: "`Remove when:` 없는 fallback 경로" 리뷰 규칙 | ADR-0002 §2.3 Unship Trigger, `remove_when`(`af-arch-lint/src/backtest.rs:92`) | (b) | 게이트 밖, lint 후보 | 등록된 Class B 항목에 `remove_when`이 있는지는 결정적으로 검사할 수 있다. 등록되지 않은 fallback 코드를 찾는 것은 의미 판단이라 결정적이지 않다. `REVIEW.md` §5에 따라 프롬프트 규칙으로 넣지 않고 `af-arch-lint backtest`로 오탐 0.05 이하를 본 뒤 올린다 |
| `agents-md-cap.yml`: 검사를 base에서 돌리고 PR 코드를 checkout하지 않으며, 검사 자신을 고치는 PR을 실패시킴 | `ARCH-META-POLICY-WEAKENED`(`af-arch-lint/src/meta_guard.rs`), 코어의 항상 리뷰 대상 경로 | (a)의 전제 | 유지 | 제외 목록을 PR이 바꿀 수 있으면 자기 파일을 분모에서 뺄 수 있다. 우리 워크플로는 `pull_request`로 돈다(`.github/workflows/adr-dev-guide-ci.yml:4`). 게이트 정책은 base blob에서만 읽고, 정책 경로를 건드린 변경은 사람에게 넘긴다 |
| `tla-hunt`: 숨은 상태 기계를 찾아 모델로 만들고, 가드를 뺀 변이가 실패하는 것을 보고, 실행 기록을 모델에 대조 | `design/model/src/bin/*.rs`, CLAUDE.md 5항 | P5 | 유지 | 공장 리뷰 상태가 자유 형식 `nudges` 키에 흩어져 있고(E25), 코드 읽기만으로 "사람 결정 없이 4번째 리뷰" 경로가 보인다. 공장 PR 리뷰 상태 기계의 모델은 아직 없다. 기록 대조(`conform`)는 새로 가져올 만하다 |
| 마찰 기록과 `file-friction`: 되풀이되는 마찰을 담당자와 재현 가능한 계약 빈틈으로 접수 | `REVIEW.md` §6, `self_improvement_proposals`(`remove_when`, `evidence_json`, M7/G7 승격 조건) | (b) | 유지(연결만) | 지금은 "같은 결함 유형이 되풀이된다"를 세는 곳이 없다. 지적에 유형 태그가 생기면 되풀이 횟수로 제안 행을 만든다. 승격은 사람이 한다 |

### 3.4 기준 글 D: Anthropic, "How the Claude Code team does code review"

원문은 글의 절 제목으로 가리킨다. 이 글은 `REVIEW.md:3`이 이미 인용하고, 3라운드 상한, 새 diff만 보는 재리뷰, 유형 단위 지적, 반복 금지, `Pre-existing` 표시는 `REVIEW.md` §1~§3에 들어와 있다.

| 메커니즘 | 글의 절 | 우리 쪽 대응물 | 판정 | 이유 |
|---|---|---|---|---|
| 사람 시간(변경당 사람 승인의 중앙값과 p95, 사람 댓글, 사람 대기)을 재고 revert와 사고를 가드레일로 둠 | The scarce resource | 점수판의 `firstPass`, `reviseRounds`, `reverted`(E45) | 유지(새로) | P7. 리뷰 시간을 줄여도 고치는 시간이 늘면 옮긴 것일 뿐이라는 것이 이 글의 기준이다. §6.3 |
| 층마다 다른 것을 놓치고 되돌리기가 나머지를 받음 | Layer by layer | §3.5 | 유지(배치) | 게이트가 맡는 층과 맡지 않는 층을 가른다 |
| PR 전에 작성자가 실행 결과로 검증 | 층 1 | verify 게이트(`CONTRACTS.md` §22), 수락 명령의 출력(`IMPLEMENTER-GUIDE.md:57`) | 이미 있음 | (e) 유형의 몫이다. 게이트 지표에서 뺀다 |
| 같은 지적이 되풀이되면 원천(스킬, lint, 지침 파일)에서 고침 | 층 1 | `REVIEW.md` §6, ADR-0001의 5단계 강제 계층 | 이미 있음 | 되풀이를 세는 곳이 없던 것은 §3.3의 마지막 줄과 R13으로 메운다 |
| 리뷰어가 `REVIEW.md`를 실제로 따르는지 따로 확인 | 층 1 | 없음 | 유지 | 평가 루프의 형식 점수(§6.7)와 자유 텍스트 변환의 실패율로 잰다 |
| 모든 PR에 AI 리뷰, 저장소별 깊이 셋 | 층 2 | 로컬 듀얼 리뷰(CLAUDE.md 9항), 코어 `min_approvals`(E42) | 이미 있음, 깊이는 보류 | E32가 보이듯 "모든 PR에 병합 전 리뷰"는 지금 지켜지지 않는다(P2). 깊이 단계는 3단계의 묶음과 함께 본다 |
| 지적을 다른 에이전트들이 검증: 여럿이 찾고 별도 무리가 투표, 충분히 동의해야 게시. 스타일, 진단, 정리만 하는 지적은 버림. 자기 PR에서 A/B로 확인한 뒤 유지 | 층 2 | `REVIEW.md` §3의 "Drop pure style/nit noise" 문구, 코어의 승인 수(E42) | 비결함 차단 금지는 유지(R14), 투표는 3단계 | 투표는 지적마다 호출이 든다. 잡음 비율을 먼저 잰다(§6.8). 글도 실험으로 확인하고 썼다 |
| `Important`, `Nit`, `Pre-existing` 표시 | 층 2 | `REVIEW.md` §3의 `BLOCKING`, `MAJOR`, `MINOR`, `Pre-existing` | 이미 있음, 보강 | 리뷰어의 표시를 믿지 않고 게이트가 diff로 지적의 나이를 다시 계산한다(§4.3 `FindingAge`) |
| 모든 지적에 답해야 함: 고치거나 사유와 함께 닫음. 뒤 커밋이 고치면 스스로 닫힘 | 층 2, 층 3 | v1의 K4 | 유지, 넓힘 | 네 분류로 넓힌다. 에이전트가 작성자라서 차단 지적은 작성자의 사유만으로 닫지 않는다(R15) |
| 보안 리뷰가 따로 돌고 병합을 막음 | 층 3 | TS `security` 검사(`checks.ts:283-291`). 봇 X의 보안 리뷰는 0건(E33) | 범위 밖(리뷰어), 닫힘 규칙만 | 보안 리뷰어를 만들지 않는다. 보안 지적도 같은 규칙으로 닫히게만 한다(`lens`) |
| 필수 CI, PR 템플릿의 "시험 방법"과 "되돌리는 법" | 층 4 | `tools/check-adr-ci.sh`의 10단계. PR 템플릿은 없다(E37) | 범위 밖 | CI 상태는 가드레일과 차단기의 입력으로만 쓴다 |
| 변경이 단계를 정함: 분류기가 단계를 고르고, 둘째 분류기가 "이 변경은 사람이 더 필요한가"를 묻고, 소유자가 적은 민감 경로와 CI 워크플로는 항상 사람 | 층 5 | TS 보호 영역(E44), v1의 정책 경로(R10) | 유지 | 결정적 목록은 Class A, 리뷰어의 올리기 요청은 Class B(§4.5) |
| 신뢰 목록의 작성자만 가벼운 경로 | 층 5 | TS `trustedAuthors`(E44), 원장의 `by`(`CONTRACTS.md:451`) | 유지 | R18 |
| 에이전트의 승인은 사람 자리를 채우지 못함 | 층 5 | 코어의 사람 주체 검사(E43) | 유지 | R19. GitHub 승인은 증거로 받지 않는다(E29) |
| 에이전트에게 시킨 사람이 필수 리뷰어 한 명으로 셈 | 층 5 | `start.requested.by`(`CONTRACTS.md:108`) | 유지(계약 개정과 함께) | R17, Q8 |
| 승인은 커밋 하나에만 유효 | 층 5 | `af merge --expect`(`CONTRACTS.md:949`), TS `approvalCovers` | 이미 있음, 보강 | R20. E34가 GitHub 경로의 빈 곳을 보인다 |
| 병합 대기열, 플래그, 단계 출시 | 층 6 | TS 병합 대기열(E44). GitHub merge queue는 없다(E37) | 범위 밖 | — |
| 빠른 감지와 되돌리기. 사고 리뷰가 "어느 층이 잡았어야 했나"를 물음 | 층 7 | TS 자동 revert(E44). 사고 기록은 없다(§1.4) | 범위 밖, 한 필드만 | 평가 사례에 `escaped_at_layer`를 둔다(§6.7) |
| 지표가 움직이면 승인을 조이는 차단기. 글은 "아직 없고, 사람 없는 병합을 늘리기 전에 원한다"고 적음 | 층 7 | TS 연속 실패 정지(E44) | 유지 | P10. §4.6 |
| 사고를 평가 사례로 모으고, 리뷰어의 프롬프트·도구·모델이 바뀔 때마다 전 사례로 채점해 점수가 오를 때만 유지 | How we make the reviewer better | `tools/skill-eval-loop`의 선례(E46) | 유지(Class B) | 유료 실행은 시험 밖의 운영 작업이다. §6.7, Q10 |
| 댓글에 대한 반응 네 가지로 잡음을 잼. 깨끗한 PR에 리뷰어를 돌려 해로운 변경을 부를 지적을 셈 | 같은 절 | 없음 | 유지 | P8. §4.3, §6.7 |
| 작성자가 에이전트면 잡음이 더 비쌈: 사람은 넘기지만 에이전트는 고치고, 그것이 커밋과 라운드가 됨 | 같은 절 | E39 | 근거로 씀 | 이 저장소에서는 그 수정이 다음 라운드의 지적 대상이 됐다 |
| 수렴: 상한 3, 새 diff만, 유형 단위 지적, 반복 금지. 통과까지의 라운드를 재현율과 함께 추적 | Review has to converge | `REVIEW.md` §1~§3 | 이미 있음(문구) | 문구를 판정 규칙(R8, R11, R13)과 지표(C1~C4)로 옮긴다 |
| 밤마다 기존 코드를 리뷰 | 같은 절 | TS 공장의 scout | 범위 밖 | — |

### 3.5 층 배치

기준 글의 층에 이 저장소의 장치를 놓았다. 게이트는 층 3의 리뷰어가 아니라 층 3의 결과를 판정하는 장치이고, 층 5의 자격 계산과 층 7의 차단기 입력까지 맡는다.

| 층 | 기준 글 | 이 저장소에 있는 것 | 이 설계의 범위 |
|---|---|---|---|
| 1. 작성자의 자체 검증 | 실행 결과를 보이고, 새 맥락의 하위 에이전트가 diff를 봄 | verify 게이트와 `evidence.verify`(`CONTRACTS.md` §22). 수락 명령의 출력(`IMPLEMENTER-GUIDE.md:57`). 세션 검사의 `untilPass`(`app/packages/contracts/src/checks.ts:29-33`). 레이아웃 실측(ADR-0001) | 밖. (e) 유형 9/40의 몫이다 |
| 2. 필수 CI | lint, 타입, 시험, 빌드 | `tools/check-adr-ci.sh`(10단계, `:49-181`), `tools/lint-diff.sh`, 워크플로 3개(`.github/workflows/`). PR head 실행 0/99(E35), main red 36/49(E36), 필수 검사로 걸려 있지 않음(E37) | 밖. 상태를 GR2와 차단기 입력으로 읽는다 |
| 3. AI 리뷰 | 모든 PR, 지적 검증, 모든 지적에 답 | 로컬 듀얼 리뷰(CLAUDE.md 9항), 코어 `af-review`(E42), TS 공장 리뷰어(`reviewer.ts`), 외부 봇 X와 Y(E10~E12, E32) | 안. 리뷰 결과의 범위, 위치, 처리 상태, 라운드를 판정한다. 리뷰어 자체는 만들지 않는다 |
| 4. 보안 리뷰 | 따로 돌고 병합을 막음 | TS `security` 검사(`checks.ts:283-291`: 감사 명령과 리뷰어의 `security.concerns`). 봇 X 보안 리뷰 0/99(E33). 비밀 접두사 규칙(`.agent-flow/arch-rules.toml`의 `secret-prefix-ssot`) | 리뷰어는 밖. `lens: Security` 지적을 받아 R9, R15로 닫힘을 강제하는 것까지 |
| 5. 위험 단계별 사람 승인 | 변경이 단계를 정함, 신뢰 작성자, 사람 자리, 커밋 하나 | `af merge --expect`는 사람만(`CONTRACTS.md:944`). 승인 레코드의 주체(E43). TS 보호 영역과 신뢰 작성자(E44). GitHub 쪽 장치 없음(E37) | 안. 단계와 자격의 계산(§4.5). 자격을 병합에 쓰는 것은 계약 개정이다(Q8) |
| 6. 병합 대기열, 플래그, 단계 출시 | main에 얹어 다시 검사, 내부 먼저 | TS 병합 대기열과 clash group(`queue.ts`, `fast-merge.ts`). 플래그(`app/apps/server/src/afdesk-flags.ts`, `AFDESK_B_OFF`). GitHub merge queue 없음 | 밖. 번호 충돌 검사만 3단계 후보(K8) |
| 7. 빠른 감지와 되돌리기 | 플래그로 끔, 온콜, 사고 리뷰, (원하는) 차단기 | TS 자동 revert(`revert.ts`, `revert-watch.ts`), 연속 실패 정지, kill switch(`af-desk-db-delivery/src/factory.rs:213`), `af hold`(`CONTRACTS.md` §16.2), 표본 확인. 온콜과 사고 기록은 없다 | 차단기의 입력과 조임만 안(§4.6). revert의 실행은 밖 |

### 3.6 남긴 것

| 번호 | 남긴 메커니즘 | 대응 | 기준 글의 대응 | 단계 |
|---|---|---|---|---|
| K1 | 리뷰 전 매니페스트(파일별 포함/제외/사유, 분모 고정, 정책 해시) | P1, P2, (a) | 글에 없음. 글은 "지적을 받은 PR의 비율"만 적는다 | 0 |
| K2 | 커버리지 판정(모든 리뷰 대상 파일에 리뷰어의 신고가 있어야 승인 가능) | P1, P2, (a) | 층 3 "모든 PR에 리뷰" | 1 → 2 |
| K3 | 위치 검증(지적이 리뷰한 head의 hunk나 파일에 있어야 함, 위치 없는 차단 지적은 남김) | P3, P6, (c) | 층 1 "이름으로 짐작하지 말고 파일과 줄을 증거로" | 1 → 2 |
| K4 | 지적 처리 상태(차단 지적마다 결과와 닫은 주체) | P3, P8 | 층 2 "모든 지적에 답", 잡음의 네 분류 | 1 → 2 |
| K5 | 정책 자기 보호(base에서 읽기, 정책 경로 변경은 사람에게) | (a)의 전제 | 층 5 "CI 워크플로 파일은 항상 사람" | 2 |
| K6 | diff 완전성 검사(잘림, 개수 불일치는 실패) | (a) | 글에 없음 | 2 |
| K7 | 리뷰 상태 기계의 모델과 기록 대조 | P5 | "Review has to converge"의 상한 | 0 |
| K8 | 결정적 묶음, 경로별 규칙, 교차 파일 힌트, 번호 충돌 검사 | P4, (b), (d) | 층 2의 깊이 단계, 층 6의 대기열 재검사 | 3(측정 뒤) |
| K9 | 사람 시간 지표와 가드레일(보강 1) | P7 | The scarce resource | 0 |
| K10 | 수렴 분포와 지적 나이 분류(보강 2) | P5 | Review has to converge | 0 |
| K11 | 지적 결과의 네 분류, 깨끗한 변경의 오경보 측정(보강 3) | P8 | How we make the reviewer better | 0 → 1 |
| K12 | 리뷰어 품질 평가 루프(보강 4) | P8, (b) | 같은 절 | 1(형식과 재생) → 3(정기 실행) |
| K13 | 비결함 지적의 차단 금지와 지적 검증(보강 5) | P5, P8 | 층 2의 검증 | 1(측정) → 3(실험) |
| K14 | 변경이 정하는 위험 단계와 병합 자격(보강 6) | P9 | 층 5 | 0(계산) → 2(계약 개정과 함께) |
| K15 | 회로 차단기(보강 7) | P10 | 층 7 | 1(shadow) → 2 |

## 4. Phase 2 — Rust 설계

### 4.1 이미 있는 것과 빈 곳

| 기능 | 코어 `af-review` | 이 저장소 | 빈 곳 |
|---|---|---|---|
| diff 해석 | `DiffIndex::parse`(`af:…/diff_index.rs:388`) | `af_adr_lint::diff::parse_unified_diff`(`server-rs/crates/af-adr-lint/src/diff.rs:507`) | 없음 |
| 커버리지 집계 | `evaluate_coverage`(`:528`), `blocks_approval`(`:119`) | 없음 | 파일별 결과가 원장에 없다 |
| 승인 강등 | `af:crates/af-cli/src/review.rs:1396` | 없음 | 기본 꺼짐(E26) |
| 위치 검증 | `ground_findings`(`af:…/grounding.rs:244`) | 없음 | 실행 밖의 리뷰(공장 TS, 로컬 듀얼 리뷰)에는 적용되지 않는다 |
| 리뷰어 수 | `min_approvals`는 2 이상(E42) | 듀얼 리뷰(CLAUDE.md 9항) | 지적 단위의 일치는 세지 않는다 |
| 지적 처리 상태 | 없음 | 없음 | 전부 |
| 위험 단계, 신뢰, 사람 자리 | 승인의 사람 주체 검사(E43) | TS 공장에만(E44) | Rust와 af 경로에 없다 |
| 연속 실패 정지 | 없음 | TS 공장에만(E44), Rust는 kill switch | 지표로 조이는 장치가 없다 |
| 사람 시간 지표 | 없음 | 없음(E45) | 전부 |
| 이력 backtest | 없음 | `af-arch-lint/src/backtest.rs:145`(규칙용) | 리뷰용 없음 |
| 유료 평가 실행의 경계 | 없음 | `tools/skill-eval-loop`(E46) | 리뷰어용 없음 |
| 리뷰 상태 기계 모델 | `design/model/src/bin/custom_workflow_model.rs`(실행 내 review 단계) | 없음 | 공장 PR 리뷰 루프 |

### 4.2 크레이트 위치

`[제안]` 새 크레이트 `server-rs/crates/af-review-gate`(lib와 bin `af-review-gate`).

- `af-adr-lint`에 넣지 않는다. `[dependencies]` 0개를 지키는 크레이트다(`docs/adr/0014-*.md:37`). 매니페스트 직렬화와 해시에 `serde`, `sha2`가 필요하다.
- `af-arch-lint`에 넣지 않는다. 의존성 구성은 같지만(`af-arch-lint/Cargo.toml`: `af-adr-lint`, `serde`, `serde_json`, `sha2`) 책임이 아키텍처 규칙이다. 대신 의존해서 재사용한다.
- `af-desk-server`에 넣지 않는다. 판정은 입출력이 없어야 backtest와 모델 대조에 같은 함수를 쓸 수 있다. 서버는 연결만 한다.
- 의존: `af-adr-lint`(diff 해석), `af-arch-lint`(`MAX_FP_RATIO_FOR_PROMOTION`과 이력 재생), `serde`, `serde_json`, `sha2`.
- 다른 크레이트에 필요한 변경은 하나다. `af-arch-lint/src/backtest.rs:559,597`의 `list_first_parent_commits`, `load_commit_diff_bounded`가 비공개다. 이 둘을 공개로 바꾸거나 `history` 모듈로 옮긴다. 복사하지 않는다.

모듈 구성 `[제안]`. 아래 여섯 줄(`disposition`부터)이 v2에서 더한 것이다.

| 모듈 | 내용 | 입출력 | 분류 |
|---|---|---|---|
| `policy` | `GatePolicy`와 기본값(`REVIEW.md` §4의 제외 목록, 사람 필수 목록, 차단기 임계값) | 없음 | A |
| `manifest` | diff 텍스트와 정책에서 `ReviewManifest`를 만든다 | 없음 | A |
| `submission` | `ReviewSubmission`과 입력 변환 세 가지(§4.8) | 없음 | A(변환 C만 B) |
| `position` | 지적 위치 검증과 지적 나이 계산 | 없음 | A |
| `judge` | `judge(manifest, submission, round_state, guards) -> GateReport` | 없음 | A |
| `rounds` | 라운드 상태 fold와 전이 함수. 모델과 같은 전이표를 쓴다 | 없음 | A |
| `attribute` | 이력 재생, 이탈 귀속, backtest 요약 | git 읽기(bin에서만) | A |
| `disposition` | 지적의 결과와 닫은 주체의 fold, 반복 지적 판정 | 없음 | A |
| `tier` | `tier(manifest, policy) -> TierDecision` | 없음 | A |
| `eligibility` | `eligibility(report, tier, provenance, breaker) -> MergeEligibility` | 없음 | A |
| `breaker` | `evaluate(inputs, policy) -> BreakerState` | 없음 | A |
| `metrics` | 사건 목록에서 사람 시간, 수렴, 잡음, 가드레일 지표를 계산 | 없음 | 차단기가 읽는 값은 A, 나머지는 보고 전용 |
| `eval` | 평가 사례의 재생과 채점, 영수증 검사. 라이브 실행은 bin에서만 | 프로세스 실행(bin, `--live`일 때만) | B |
| bin | `manifest`, `judge`, `backtest`, `conform`, `premerge`, `metrics`, `eval` 하위 명령 | 파일, git 읽기 | — |

### 4.3 타입

필드 이름은 코어의 `ReviewCoverage`, `ReviewGrounding`과 맞춘다(`total`, `reviewed`, `skipped`, `unmentioned`, `excluded`, 종료 상태 `complete|partial|failed`, 위치 상태 넷). 같은 리뷰를 코어와 게이트가 다르게 세면 증거가 둘이 된다.

```rust
pub struct GatePolicy {
    pub schema: u32,
    pub exclude_globs: Vec<String>,
    pub always_reviewable_globs: Vec<String>,
    pub policy_paths: Vec<String>,
    pub always_human_globs: Vec<String>,    // v2. policy_paths를 포함한다
    pub trusted_requesters: Vec<PrincipalKind>, // v2. 기본 [Human, RolePm]
    pub breaker: BreakerPolicy,             // v2. 임계값
    pub breaker_ack: Option<String>,        // v2. 사람이 차단기를 닫을 때 적는 trip 식별자
    pub mode: GateMode,
}
pub enum GateMode { Shadow, Enforce }

pub struct ReviewManifest {
    pub schema: String,                 // "af-review-gate/1"
    pub base_sha: String,
    pub head_sha: String,
    pub range_base_sha: String,         // 1라운드는 base_sha, 2라운드부터는 직전에 리뷰한 head
    pub round: u8,
    pub policy_sha256: String,          // base blob에서 읽은 정책의 해시
    pub diff_sha256: String,
    pub integrity: DiffIntegrity,       // Complete | Truncated | CountMismatch
    pub items: Vec<ManifestItem>,
    pub policy_paths_touched: Vec<String>,
}
pub struct ManifestItem {
    pub path: String,
    pub old_path: Option<String>,
    pub status: FileStatus,             // af_adr_lint::diff의 것을 그대로 쓴다
    pub disposition: ItemDisposition,
    pub hunks: Vec<HunkRange>,
    pub added: u32,
    pub removed: u32,
}
pub enum ItemDisposition { Reviewable, Excluded(ExcludeReason) }
pub enum ExcludeReason { Binary, Lockfile, Generated, PolicyGlob(String), SecretPath }

pub struct ReviewSubmission {
    pub reviewer: ReviewerRef,          // provider, model, session. 언제나 에이전트다
    pub head_sha: String,
    pub round: u8,
    pub verdict: Verdict,               // Approve | RequestChanges
    pub coverage: Vec<CoverageClaim>,
    pub findings: Vec<Finding>,
    pub responses: Vec<FindingResponse>,    // v2. 앞 라운드 지적에 대한 리뷰어의 수락 여부
    pub escalate: Option<EscalationRequest>,// v2. "사람이 봐야 한다"는 요청(B7). 단계를 올리기만 한다
    pub requested_at: Option<String>,       // v2. 지표용
    pub submitted_at: Option<String>,       // v2. 지표용
    pub raw_sha256: String,
}
pub struct CoverageClaim { pub path: String, pub state: ClaimState }
pub enum ClaimState { Reviewed, Skipped { reason: String } }
pub struct Finding {
    pub severity: Severity,             // Blocking | Major | Minor | PreExisting (REVIEW.md §3)
    pub kind: FindingKind,              // v2. Defect | Style | Diagnostic | Cleanup
    pub lens: Lens,                     // v2. Bug | Security
    pub path: Option<String>,
    pub line: Option<u32>,
    pub side: Side,                     // New | Old
    pub snippet: Option<String>,
    pub class: Option<String>,          // 규칙 ID나 유형 태그. 되풀이 집계용
    pub message: String,
}

pub struct FindingRecord {              // v2. v1의 FindingDisposition 열거형을 대신한다
    pub finding_id: String,             // sha256(path, class, 공백을 정규화한 snippet). snippet이 없으면 message 첫 줄
    pub first_round: u8,
    pub age: FindingAge,                // NewSinceLastReview | PresentAtFirstReview | PreExisting
    pub corroborated_by: u8,            // 같은 라운드에 같은 지점을 낸 다른 제출의 수
    pub state: FindingState,            // Open | Closed
    pub outcome: Option<Outcome>,       // Fixed | ReviewerWrong | Intentional | NotWorthFixing
    pub closed_by: Option<Closer>,      // Diff{head} | ReviewerAccepted{round} | Human{record_ref}
    pub reason_sha256: Option<String>,
    pub repeats: u8,
}

pub enum RiskTier { Low, Standard, HumanRequired }
pub struct TierDecision { pub tier: RiskTier, pub reasons: Vec<TierReason>, pub policy_sha256: String }
pub struct ChangeProvenance { pub requested_by: PrincipalKind }   // start.requested.by (CONTRACTS.md:108,451)
pub enum MergeEligibility { Auto, HumanOnly(Vec<HumanOnlyReason>) }
pub enum BreakerState { Closed, Open { trip_id: String, causes: Vec<BreakerCause> } }

pub struct GateReport {
    pub manifest_sha256: String,
    pub submission_sha256: String,
    pub coverage: CoverageOutcome,      // 합계 다섯과 unmentioned_paths, terminal
    pub positions: Vec<PositionOutcome>,// InHunk | InFile | Relocated | Ungrounded{reason}
    pub findings: Vec<FindingRecord>,
    pub decision: GateDecision,         // Accept | Reject | NeedsHuman
    pub reasons: Vec<GateReason>,
    pub tier: TierDecision,             // v2
    pub eligibility: MergeEligibility,  // v2. 계약 개정(Q8) 전에는 기록만 한다
}
```

v1과 달라진 점 셋.

- **결과와 닫은 주체를 나눴다.** v1의 `Disputed`는 "지적이 틀렸다"와 "의도한 동작이다"를, `WaivedByHuman`은 "의도한 동작이다"와 "고칠 가치가 없다"를 한데 담았다. 기준 글의 네 분류(고쳤다, 틀렸다, 의도했다, 중요하지 않다)를 `outcome`으로, 누가 닫았는지를 `closed_by`로 따로 둔다. 잡음은 `outcome`으로 세고(N2), 권한은 `closed_by`로 검사한다(R15).
- **지적의 나이를 게이트가 계산한다.** `NewSinceLastReview`는 지적한 줄이 `range_base_sha..head_sha`의 추가 줄에 있는 경우, `PresentAtFirstReview`는 1라운드 매니페스트의 hunk에 있었고 그 뒤로 바뀌지 않은 경우, `PreExisting`은 PR의 diff 밖인 경우다. 리뷰어가 붙인 `PreExisting` 표시와 다르면 게이트의 계산을 쓴다. 기준 글이 blame으로 잰 값(반복 지적의 59%)에 대응하는 지표가 여기서 나온다(C4).
- **재사용하는 해석기의 제약.** `DiffHunk`에는 새 쪽 시작 줄과 줄 수만 있고 `HunkLine::Removed`에는 줄 번호가 없다(`af-adr-lint/src/diff.rs:25,32`). 그래서 지운 줄에 대한 지적은 줄 번호가 아니라 `snippet`을 `Removed{text}`에 대조해 `InFile`로 판정한다. 해석기를 바꾸지 않는다.

### 4.4 리뷰 판정 규칙

`judge`는 아래 표를 위에서부터 적용한다. `Reject`는 제출을 리뷰어에게 돌려보낸다는 뜻이고 리뷰 라운드로 세지 않는다. `NeedsHuman`은 자동 진행을 멈춘다. `Accept`는 "이 리뷰 결과를 증거로 받아들인다"는 뜻이지 병합 허가가 아니다. 병합 자격은 §4.5가 따로 계산한다.

| 규칙 | 조건 | 결과 | 대응 |
|---|---|---|---|
| R1 | 제출의 `head_sha`가 매니페스트의 `head_sha`와 다르다 | Reject `HeadMismatch` | P6, E18 |
| R2 | `integrity`가 `Complete`가 아니다 | NeedsHuman `DiffIncomplete` | K6 |
| R3 | 리뷰 대상 파일 중 신고가 없는 것이 있다 | Reject `CoverageIncomplete{paths}` | K2 |
| R4 | 매니페스트에 없는 경로를 신고했거나 지적했다 | Reject `UnknownPath` | K2 |
| R5 | `Skipped` 신고가 있다 | 사유가 없으면 Reject. 사유가 있으면 종료 상태 `partial`, 승인은 NeedsHuman | K2, 큰 파일 |
| R6 | 차단 또는 주요 지적의 위치가 `Ungrounded`다 | Reject `UngroundedFinding`. 반려 한도를 넘으면 "위치 없는 차단"으로 남기고 판정을 `RequestChanges`로 본다 | K3 |
| R7 | `Approve`인데 차단이나 주요 지적이 1건 이상이다 | Reject `ApproveWithBlocking` | `REVIEW.md` §1 |
| R8 | 2라운드 이상에서 `range_base_sha..head_sha` 밖의 줄에 대한 지적 | `out_of_range`로 기록하고 차단으로 세지 않는다 | `REVIEW.md` §2 |
| R9 | 앞 라운드의 차단, 주요 지적 중 `state`가 `Open`인 것이 있다 | `Approve`면 Reject `UnresolvedFinding` | K4, E16, E33 |
| R10 | `policy_paths_touched`가 비어 있지 않다 | NeedsHuman `PolicyPathTouched` | K5 |
| R11 | `round`가 3을 넘는다 | NeedsHuman `RoundCapExceeded` | `REVIEW.md` §1 |
| R13 | 2라운드 이상의 지적이 앞 라운드에서 닫힌 지적과 `finding_id`가 같다 | `Fixed`가 아닌 결과로 닫힌 것이면 `repeat`으로 기록하고 열린 지적에 넣지 않는다. `Fixed`로 닫힌 것이면 다시 연다(고쳐지지 않았다) | `REVIEW.md` §3 "No repeat findings", 보강 2 |
| R14 | `kind`가 `Style`, `Diagnostic`, `Cleanup`인 지적의 심각도가 차단 또는 주요다 | Reject `NonDefectBlocking`. 리뷰어가 심각도를 낮추거나 결함인 근거를 대고 다시 낸다 | `REVIEW.md` §3 "Drop pure style/nit noise", 보강 5 |
| R15 | 차단, 주요 지적의 `outcome`이 `ReviewerWrong`, `Intentional`, `NotWorthFixing`인데 `closed_by`가 `ReviewerAccepted`도 `Human`도 아니다 | 닫지 않는다. `Open`으로 남고 R9가 승인을 막는다 | 보강 3, CLAUDE.md 3항(자기 신고는 완료가 아니다) |
| R12 | 위 조건에 걸리지 않는다 | Accept | — |

R12는 v1의 번호를 지키려고 그대로 뒀다. 적용 순서는 표의 순서다.

보충 규칙:

- `Fixed`는 리뷰어나 작성자의 말이 아니라 diff로 정한다. 다음 라운드의 범위가 그 지적의 파일을 건드렸으면 `Fixed` 후보이고, 리뷰어가 같은 지적을 다시 내지 않으면 `closed_by: Diff{head}`로 확정한다. 기준 글의 "뒤 커밋이 고치면 지적이 스스로 닫힌다"와 같다.
- 나머지 세 결과는 작성자가 사유와 함께 제안한다. 차단, 주요 지적은 리뷰어가 다음 제출의 `responses`에서 받아들이거나 사람이 결정해야 닫힌다(R15). 경미 지적과 `PreExisting`은 작성자의 사유만으로 닫힌다. 병합을 막지 않는 지적이기 때문이다.
- 사유의 본문은 원장 밖에 두고 `reason_sha256`만 기록한다. 코어가 거절 사유를 다루는 방식과 같다(`af:crates/af-core/src/record.rs:2371-2375`).
- `lens: Security` 지적은 심각도가 경미여도 R9, R15를 적용한다 `[제안]`. 기준 글의 "보안 리뷰의 지적이 열려 있으면 병합할 수 없다"에 해당한다.
- 반려는 한 라운드에 2번까지다 `[제안]`. 세 번째에는 종료 상태를 `failed`로 두고 "리뷰가 돌지 않음"으로 다룬다(P2).
- 정책 파일은 `git show <base_sha>:<path>`로만 읽는다. 작업 트리의 정책 파일을 읽는 코드 경로를 두지 않는다.
- `policy_paths`의 기본값 `[제안]`: `REVIEW.md`, `AGENTS.md`, `CLAUDE.md`, `tools/lint-diff.sh`, `tools/check-adr-ci.sh`, `.agent-flow/**`, `.github/workflows/**`, `server-rs/crates/af-adr-lint/**`, `server-rs/crates/af-arch-lint/**`, `server-rs/crates/af-review-gate/**`. 이 기본값으로 사람에게 넘어가는 비율은 이력에서 4.6%, 상한 뒤 6.5%다(E28).

### 4.5 위험 단계와 병합 자격

결함을 예측하는 점수는 버렸다(E20). 여기서 정하는 것은 "틀렸을 때 비싼 변경은 사람이 본다"이다. 단계는 변경의 경로와 형태만으로 정하고, 누가 만들었는지는 단계에 넣지 않는다.

**단계** (`tier` 모듈, 입력은 매니페스트와 base의 정책뿐이다)

| 단계 | 조건 | 이력 적용(E41) |
|---|---|---|
| `HumanRequired` | 리뷰 대상 파일 중 `always_human_globs`에 걸리는 것이 있다. 또는 R2(diff 불완전), R5(`Skipped`), `SecretPath` 제외가 있다 | 90/571(15.8%) |
| `Low` | 위에 걸리지 않고, 리뷰 대상 파일이 전부 문서다 | 43/571(7.5%) |
| `Standard` | 그 밖 | 438/571(76.7%) |

- 문서의 정의 `[제안]`: 확장자가 `md`, `txt`, `rst`이거나 래스터 이미지이고, 에이전트 지침(`CLAUDE.md`, `AGENTS.md`, `REVIEW.md`), 계약(`design/SPEC/CONTRACTS.md`), 스킬(`skills/**`, `SKILL.md`), 점으로 시작하는 폴더 아래가 아닌 파일. TS 공장의 `isDocFile`(`policy.ts:139-147`)과 같은 뜻에 계약과 스킬을 더 뺐다. 시험 파일은 문서가 아니다.
- `always_human_globs`의 기본값 `[제안]`: `policy_paths` 전부, CI(`.github/**`, `tools/check-skills-ci.sh`, `tools/test-skills-ci-smoke.sh`), 마이그레이션(`app/apps/server/drizzle/**`, `server-rs/crates/af-desk-db/migrations/**`, `**/migrations/**`, `server-rs/crates/af-desk-db/src/migrate.rs`. 마이그레이션은 #219 뒤 `server-rs/crates/af-desk-db/migrations/`에 있다), 계약과 모델(`design/SPEC/CONTRACTS.md`, `design/model/**`), 배포·서명·라이선스(`deploy/**`, `mobile/ios/AgentFlowApp/AgentFlow.entitlements`, `skills/skills.lock.json`, `LICENSE*`, `THIRD_PARTY_NOTICES.md`).
- 이 목록은 소유자가 적는 것이다. 목록 파일은 정책 경로라서 바꾸는 변경은 R10으로 사람에게 간다.
- 리뷰어의 `escalate` 요청(B7)은 단계를 올리기만 한다. `apply_raise(tier, request)`는 `max`를 돌려주는 한 함수이고, 이 함수를 지워도 결정적 단계는 그대로다. 기준 글의 둘째 분류기에 해당한다.
- 두 사람이 승인하는 단계는 두지 않는다. 이 저장소의 사람 주체는 한 명이다(E29).

**사람 자리**

| 단계 | 필요한 사람 자리 | 채울 수 있는 것 |
|---|---|---|
| `Low` | 신뢰 요청자면 0, 아니면 1 | 사람의 `af merge --expect` |
| `Standard` | 1 | 그 변경을 시킨 사람(`requested_by`), 또는 사람의 `af merge --expect` |
| `HumanRequired` | 1 | 사람의 `af merge --expect`만 |

- "변경을 시킨 사람"은 원장의 `start.requested.by`가 `human`이거나 `role:pm`인 경우다. PM의 시작 도구는 사용자 메시지에서 온 턴에서만 되므로(`CONTRACTS.md` §18.4, `IMPLEMENTER-GUIDE.md:142`) `role:pm`은 사람이 시킨 것으로 본다 `[추정]`. `role:orchestrator`, `harness`, `ci`는 사람이 시킨 것으로 보지 않는다.
- 로컬 듀얼 리뷰 경로(af 실행 밖)에는 자격을 계산하지 않는다. 사람이 직접 커밋하고 병합한다.
- Rust 공장 작업자가 생기면 GitHub 이슈 작성자의 신뢰는 TS `trustedAuthors`의 뜻(`trust.ts:12-25`)을 따른다. 그 연결은 이 설계의 범위 밖이다(부록 C의 Q3).

**자격 규칙** (`eligibility` 모듈). 걸린 사유를 전부 모은다. 하나도 없을 때만 `Auto`다.

| 규칙 | 조건 | 사유 | 대응 |
|---|---|---|---|
| R16 | 단계가 `HumanRequired`다 | `TierHumanRequired{reasons}` | 보강 6 |
| R17 | 단계가 `Standard`이고 `requested_by`가 사람이 시킨 것이 아니다 | `NoHumanRequester` | 기준 글 "시킨 사람이 리뷰어 한 명" |
| R18 | 단계가 `Low`이고 `requested_by`가 `trusted_requesters`에 없다 | `UntrustedRequester` | 기준 글 "신뢰 작성자만 가벼운 경로" |
| R19 | 사람 자리의 증거가 리뷰어 제출, GitHub의 승인 리뷰, 사람이 아닌 주체의 레코드다 | 세지 않는다. 자리가 비면 `HumanSlotUnfilled` | 기준 글 "에이전트 승인은 사람 자리를 못 채운다", E29 |
| R20 | 자격을 계산한 `head_sha`가 병합 대상 head와 다르다 | `StaleEligibility`. 새 head로 매니페스트, 단계, 판정을 다시 계산한다 | 기준 글 "승인은 커밋 하나에", E34 |
| R21 | 차단기가 열려 있다 | `BreakerOpen{causes}` | 보강 7 |
| R22 | `decision`이 `Accept`가 아니거나, 판정이 `Approve`가 아니거나, 커버리지 종료 상태가 `complete`가 아니다 | `GateIncomplete` | I5 |

자격이 `Auto`여도 지금 계약에서는 사람만 병합한다(`CONTRACTS.md:944`). 0~1단계에서 자격은 기록만 하고, "자격이 `Auto`였던 변경을 사람이 병합하기까지 걸린 시간"을 잰다. 이 값이 계약을 고쳤을 때 줄어들 사람 시간의 추정치다. 자격을 실제 병합에 쓰는 범위는 Q8이 정한다.

### 4.6 회로 차단기

**하는 일은 하나다.** 가드레일이 임계값을 넘으면 모든 단계의 자격을 `HumanOnly(BreakerOpen)`으로 만든다. 게이트의 모드(`observe`, `enforce`)는 건드리지 않는다. 모드를 올리고 내리는 것은 사람만 한다(`CONTRACTS.md:1119`). 조이는 것은 자동이고 푸는 것은 사람이다.

**입력**

| 입력 | 자료 | 지금 있는가 |
|---|---|---|
| 자동 자격으로 병합된 변경의 revert | git 이력의 revert 커밋, 제어 원장의 `pr.merged`(`CONTRACTS.md:847`) | git은 있다(E5: 1건). `pr.merged`는 0건(E3) |
| 그 변경의 병합 커밋에서 main CI가 green에서 red로 바뀜 | GitHub check-runs | 있다(E36). 지금은 평소에 red라서 전이를 볼 수 없다 |
| 자동 병합 변경의 14일 안 수정 비율 | `attribute` 모듈 | 0단계 산출물 |
| 표본 확인의 문제 판정 | `spotProblems`(`scorecard.ts:78`, `af-desk-db-delivery/src/factory.rs:870`) | 0행(E1) |
| 판정이 계산되지 않은 채 병합된 변경 | 게이트 사건 | 0단계 산출물 |

**임계값** `[제안]`. 전부 `GatePolicy.breaker`의 값이고 base의 정책에서 읽는다.

| 번호 | 여는 조건 |
|---|---|
| B-1 | 최근 20건의 자동 병합 중 revert된 것이 1건 이상 |
| B-2 | 자동 병합된 변경의 병합 커밋에서 main CI가 green에서 red로 바뀐 것이 1건 |
| B-3 | 자동 병합 20건 이상에서 14일 안 수정 비율이 shadow 기준값보다 10%p 넘게 높다 |
| B-4 | 최근 표본 확인 10건 중 문제 판정이 2건 이상 |
| B-5 | 판정이 계산되지 않은 채 자동 병합된 변경이 1건 |

- 처음에는 좁게 시작한다. 기준 글의 "엄격하게 시작하고 근거가 쌓이면 푼다"를 따른다.
- 닫는 것은 사람뿐이다. 입력이 임계값 아래로 돌아와도 스스로 닫히지 않는다(I7).
- 2단계로 올리기 전에 main CI가 최근 20개 head에서 90% 이상 green이어야 한다 `[제안]`. 지금 값은 12/49다(E36). 평소에 red이면 B-2가 뜻을 잃는다.

**기록** `[제안]`. 계약을 바꾸지 않는 방법을 기본으로 한다.

- 차단기 상태를 저장하지 않는다. verify 게이트 `review-gate-premerge`가 돌 때마다 입력에서 다시 계산하고, 결과와 읽은 입력의 해시를 출력에 남긴다. 그 출력은 `af`가 `evidence.verify`에 적는다(`CONTRACTS.md` §22). 부록 C의 Q2 결정(다시 계산한다)과 같은 방식이다.
- 사람이 닫을 때는 정책 파일의 `breaker_ack`에 그 `trip_id`를 적는다. 정책 파일을 바꾸는 변경이므로 R10으로 사람에게 가고, base에서만 읽으므로 PR이 자기 차단기를 닫을 수 없다.
- 이 방법의 약점: 여는 일이 원장의 한 사건으로 남지 않고 실행마다의 증거로 흩어진다. 입력 일부(git, GitHub CI)가 원장 밖에 있다. 한 사건으로 남기려면 새 동사나 레코드가 필요하고 계약 변경이다(Q9).

### 4.7 라운드와 상태 기계

상태는 `rounds` 모듈의 fold 하나로 정한다. 입력은 게이트 사건 목록(매니페스트 생성, 제출, 판정, 지적 응답, 사람 결정)이고 출력은 `RoundState{round, reviewed_heads, rejections_in_round, open_findings, terminal}`이다.

불변식 `[제안]`. I6~I9가 v2에서 더한 것이다.

- I1. 사람 결정 없이 열린 리뷰는 3번을 넘지 않는다. 자동 재리뷰도 센다.
- I2. `Accept`된 `Approve`가 가리키는 head와 병합 대상 head가 같다.
- I3. 반려는 라운드를 늘리지 않지만 한 라운드에 유한하다.
- I4. 3라운드에서 수렴하지 않으면 종료 상태는 `NeedsHuman`이고 거기서 나가는 전이는 사람 결정뿐이다.
- I5. 커버리지 종료 상태가 `complete`가 아니면 `Accept`된 `Approve`가 없다.
- I6. 사람 자리를 에이전트의 제출로 채운 `Auto` 자격이 없다.
- I7. 차단기가 열려 있는 동안 `Auto` 자격이 없고, 닫는 전이는 사람 결정뿐이다.
- I8. head가 바뀐 뒤에는 앞 head의 판정, 단계, 사람 자리로 `Auto` 자격이 생기지 않는다.
- I9. 차단, 주요 지적이 `Fixed`가 아닌 결과로 닫혔다면 리뷰어의 수락이나 사람 결정이 있다.

이 전이표는 코드보다 먼저 `design/model/src/bin/review_gate_model.rs`로 만든다(§6.5). 현재 TS 공장의 자동 재리뷰 경로(E25)는 I1의 반례 후보다. 반례가 실제로 나오는지는 모델을 돌려 확인한다 `[미확인]`.

### 4.8 경계

```
리뷰어 출력 ──(변환 A/B/C)──▶ ReviewSubmission ─┐
git diff + base의 정책 ──▶ ReviewManifest ───────┼─▶ judge ─▶ GateReport ─▶ (증거로 기록)
이전 사건 ──▶ RoundState ─────────────────────────┘        │
                                                           ├─ tier ─▶ TierDecision ─┐
start.requested.by ──▶ ChangeProvenance ───────────────────┤                        ├─▶ eligibility
git 이력, CI, 표본 확인 ──▶ breaker ─▶ BreakerState ───────┘────────────────────────┘
```

| 변환 | 입력 | 쓰는 곳 | 분류 |
|---|---|---|---|
| A | 코어 리뷰 출력(`coverage: reviewed|skipped <path>` 줄과 구조화 지적). 원문은 `runs/<run>/render/review-<sha256>.txt` | af 실행 안의 리뷰 | Class A |
| B | 공장 도구 `factory_submit_review`의 payload에 선택 필드 `coverage[]`, `findings[]`를 더한 것 | 공장 리뷰어 | Class A (필드), 호출부는 부록 C의 Q3 |
| C | `REVIEW.md` 형식의 자유 텍스트에서 `file:line`과 심각도 개수를 뽑음 | 과거 봇 댓글(golden set), 구조화 제출이 빠진 로컬 리뷰 | Class B |

TS 쪽 규칙: TS는 판정 로직을 갖지 않는다. 지금은 `ADR-0006-LEGACY-TS-FREEZE`가 `app/apps/server/` 아래의 추가 줄을 막는다(`af-adr-lint/src/rules.rs:200-233`). 0, 1단계에서는 TS를 고치지 않고, shadow는 기록된 제출을 게이트에 재생하는 것으로 한다(§6.2). E44의 TS 장치(신뢰 작성자, 보호 영역, 연속 실패 정지)도 고치지 않는다. Rust 공장 작업자가 리뷰 단계를 맡을 때 §4.5와 §4.6의 함수를 부른다.

리뷰어에게 주는 지시문에는 매니페스트의 리뷰 대상 목록과 `range_base_sha..head_sha`를 넣는다. 지시문 문구는 Class B다(§7 B1). 판정은 지시문을 따랐는지가 아니라 제출 내용만 본다.

로컬 듀얼 리뷰의 구조화 제출(부록 C의 Q7)에 넣을 필드 `[제안]`: 소유자가 정한 것(파일별 `reviewed`/`skipped`와 사유, 지적의 `path`, `line`)에 `kind`, `lens`, `class`, `responses`, `requested_at`, `submitted_at`을 더한다. 같은 PR에 넣지 않으면 `REVIEW.md` §3을 두 번 고쳐야 한다. 로컬 경로에서 사람이 지적을 닫은 기록은 본인이 적는 것이라 검증할 수 없다. 관찰용으로만 쓰고 `enforce`의 근거로 쓰지 않는다.

### 4.9 원장 변경

계약을 바꾸지 않고 할 수 있는 것과 바꿔야 하는 것을 나눈다.

| 항목 | 방법 | 계약 변경 |
|---|---|---|
| 실행 안 리뷰의 커버리지 강제 | 프로젝트 프로필에 `review.require_full_coverage: true`. 코어가 승인을 강등하고 `evidence.review.coverage`에 개수를 남긴다 | 없음. 프로필은 사람이 고친다(부록 C의 Q5) |
| 결정적 사전 검사(R2, R10, 번호 충돌, 차단기) | verify 게이트로 등록: `gates: [{id: review-gate-premerge, command: [af-review-gate, premerge, …], mode: observe}]`. 결과는 `evidence.verify`에 남는다 | 없음(`CONTRACTS.md` §22). `enforce` 승격은 사람 |
| 파일별 커버리지, 지적 처리 기록, 위험 단계, 자격 | 원장에 넣지 않고 다시 계산한다. 입력이 전부 원장에 묶여 있다: `evidence.review`의 `sha`, `output.sha256`, `start.requested.by`, base blob의 정책 | 없음 |
| 사람 시간 지표 | 원장에서 다시 계산한다. 사람 대기는 그 대기를 연 레코드와 닫은 레코드의 `ts`(`CONTRACTS.md:1051`), 사람 행위는 승인 레코드의 `authorized_by`(E43)와 `pr.merged{observed: false}` | 없음 |
| 다시 계산한 결과의 보관 | Desk DB에 캐시 표 `factory_review_gate_reports`(프로젝트, 항목, 실행, head, 라운드, 매니페스트 해시, 보고서 JSON, 모드). 지워도 판정이 달라지지 않는다 | 없음으로 본다(부록 C의 Q2 결정) |
| 사람이 지적을 닫는 결정 | 코어의 결정 레코드(`ApprovalUserDecision`, `af:crates/af-core/src/record.rs:1478`)를 쓰는 것을 제안한다. PR 흐름에서 그 결정을 여는 경로가 있는지는 `[미확인]`이다. 커스텀 조합에서 `Kind::Approval`은 거절된다(`CONTRACTS.md:99`) | `[미확인]`. 없으면 2단계 진입 때 Q8의 개정안에 함께 넣는다. 그 전까지는 사람이 `af merge --expect`로 병합한 것을 "열린 지적을 알고 병합했다"로만 기록한다 |
| 게이트 판정을 원장 필드로 | `evidence.review`에 선택 필드(`gate.manifest_sha256`, `gate.policy_sha256`, `gate.decision`)를 더하거나 새 레코드를 만든다 | 있음. 하지 않는다(부록 C의 Q2 결정) |
| 공장 병합 | `af merge --run <run> --expect <sha>` | 있음. 지금은 사람만 부를 수 있다(`CONTRACTS.md:944`). 부록 C의 Q1, 범위는 Q8 |
| 차단기를 원장의 한 사건으로 | 새 동사나 레코드 | 있음(Q9) |

`[제안]` 첫 구현은 "없음"인 줄만 쓴다.

### 4.10 Class A와 Class B

| 분류 | 항목 | 이유 |
|---|---|---|
| Class A | 매니페스트, R1~R15, 라운드 fold, 정책을 base에서 읽는 것, diff 완전성 검사 | 모델이 좋아져도 필요한 것: 무엇을 봤는지의 정확한 기록과 승인 조건. IMPLEMENTER-GUIDE §3.14의 말로는 판정기(J)다 |
| Class A | 위험 단계의 결정적 목록, 사람 자리, R16~R22 | 권한이다. 누가 병합할 수 있는지는 모델의 능력과 무관하다 |
| Class A | 차단기와 그 임계값, 차단기가 읽는 지표 | 예산과 같은 종류의 안전 장치다. 임계값은 사람이 정하는 정책이지 능력 보조가 아니다 |
| 보고 전용 | 차단기가 읽지 않는 지표(H, C, N) | 판정이 읽지 않는다. 지워도 판정이 같다 |
| Class B | 지시문의 커버리지 문구(B1), 자유 텍스트 변환 C(B2), 묶음 한도 값(B3), 교차 파일 힌트(B4), 외부 도구 시범(B5), 리뷰어의 사람 요청(B7), 리뷰어 평가 실행기(B8), 지적 검증 단계(B9) | 모델이나 CLI가 바뀌면 필요 없어질 수 있는 보완 |

Class A 코드는 Class B 값을 읽지 않는다. 묶음 한도 같은 값은 정책 파일에 두고, 없으면 묶지 않는다. B7의 요청은 `apply_raise` 한 곳으로만 들어오고 단계를 내릴 수 없다. B8의 영수증과 B9의 투표 결과를 `judge`, `tier`, `eligibility`, `breaker`는 읽지 않는다.

## 5. 대안 비교

| 대안 | 영향 범위 | 장점 | 단점 | 근거 |
|---|---|---|---|---|
| A1. 새 크레이트로 측정부터 `[추천]` | 새 크레이트 1개, `af-arch-lint` 공개 범위 변경 1곳, 모델 bin 1개. 0, 1단계에서 TS와 계약 변경 없음 | (a)/(b) 비율, 잡음 비율, 사람 시간을 잴 수 있게 된다. 세 리뷰 경로를 같은 기준으로 판정한다. backtest와 모델 대조에 같은 함수를 쓴다 | 코어와 제외 규칙이 어긋날 수 있다(부록 C의 Q4). 0단계는 결함을 하나도 줄이지 않는다 | §1.3, §4.1 |
| A2. 코어 설정만 켠다 | 프로필 파일 1개 | 새 코드 0. 코어에 시험이 있다(`af:crates/af-cli/src/review.rs:3076`) | 실행 안의 리뷰만 덮는다. 이 환경에서 그런 리뷰는 0건이다(E3). 개수만 남아 (a)/(b)를 여전히 못 가른다(E27). 지적 처리 상태가 없다 | E3, E26, E27 |
| A3. 외부 도구 A를 리뷰어로 쓴다 | 새 바이너리 의존, 리뷰마다 유료 호출, 별도 설정 디렉터리 | 선택, 커버리지, 묶음, 위치 찾기가 이미 구현돼 있다 | 벤치마크를 재현하지 않았다. af 리뷰와 나란히 두 번째 리뷰 경로가 생긴다. 시험 파일을 기본 제외해 코어와 반대다. 판정 형식이 `REVIEW.md`와 다르다 | §3.1 |
| A4. TS 공장에 필드와 검사를 넣는다 | `app/apps/server/` | 공장 경로에 바로 닿는다. E44의 장치가 이미 거기 있다 | 소유자 결정(Rust만, TS에 두 번째 코어 금지)과 TS 동결 lint에 어긋난다. 기각 | `rules.rs:200-233` |
| A5. 경로 위험 점수로 사람 검토를 가른다 | 정규식 표 1개 | 구현이 작다 | 정밀도 0.78 대 기준 0.60, 재현율 0.13. 결함 예측으로는 쓸 수 없다 | E20 |
| A6. 크기 상한만 낮춘다 | 설정값 | 설정만 바꾼다. 10파일 이하의 이후 수정 비율이 46%로 가장 낮다 | 인과가 확인되지 않았다. 10파일을 넘는 단위가 226개(40%)라 분할 부담이 크다. 범위 기록은 여전히 없다 | E8 |
| A7. 지적 검증(여러 리뷰어의 투표)을 지금 넣는다 | 리뷰마다 지적 수만큼 추가 호출. 투표자를 리뷰어와 따로 두려면 리뷰어 풀이 셋 이상이어야 한다 | 잡음이 크다면 수정 라운드를 바로 줄인다 | 잡음 비율을 잴 수 없는 상태다(E40). 코어의 풀은 `claude`, `codex` 둘이다(E42). 효과를 확인할 비교 기준이 없다 | E39, E40, E42 |
| A8. 위험 단계를 모델 분류기로 정한다 | 변경마다 호출 1번 | 목록에 없는 위험을 잡을 수 있다 | 같은 변경에 다른 단계가 나올 수 있다. 시험에 유료 호출이 필요하다. 권한을 모델 판정에 맡기게 된다 | CLAUDE.md 3항 |
| A9. 차단기 없이 사람이 지표를 보고 조인다(v1) | 없음 | 구현 0 | main이 73% red인 동안 반영이 이어졌다. 기준 글도 이 상태를 부족하다고 적는다 | E36 |

A1을 고르되 A2의 설정은 A1의 1단계에서 같이 켠다. 둘은 충돌하지 않는다. A6은 0단계 측정이 끝난 뒤 묶음(K8)과 함께 다시 본다. A7은 1단계에서 두 리뷰어의 일치를 잰 뒤 3단계 실험으로만 연다(§6.8). A8은 기각하고, 단계를 올리기만 하는 요청(B7)으로 좁힌다. A9는 §4.6으로 바꾼다.

## 6. Phase 3 — 검증 계획

수치는 모두 `[제안]`이다. 판정자는 작성자가 아닌 것으로 둔다: 이력(backtest), 현재 리뷰어(shadow), 모델 검사기, 듀얼 리뷰(`REVIEW.md`), 사람의 표본 확인.

### 6.1 Backtest

`af-review-gate backtest --from <sha> --to <sha>`가 first-parent 단위를 재생한다. 이력으로 검증할 수 있는 검사와 없는 검사가 다르다.

| 검사 | 이력으로 검증 가능한가 | 오탐의 정의 | 통과 기준 |
|---|---|---|---|
| 위치 검증(R6) | 가능. GitHub가 위치를 강제한 지적 64건이 정답이다 | 정답 지적을 `Ungrounded`로 판정 | 리뷰한 head 기준 오탐 0.05 이하(3건 이하). 사전 계산은 64건 전부 hunk 안이었다(E18) |
| head 고정(R1, R20) | 가능 | — | 최종 diff 기준 hunk 밖 3건, patch 없음 4건(E18)과 리뷰 뒤에 커밋이 들어간 15건(E34)을 golden 사례로 재현 |
| 제외 목록 | 가능 | 제외한 파일에 나중에 재생성이 아닌 수정 커밋이 들어옴 | 제외 파일의 0.05 이하 |
| 정책 자기 보호(R10) | 부하만 | — | 사람에게 넘기는 비율 10% 이하. 사전 계산 4.6%, 상한 뒤 6.5%(E28) |
| 위험 단계(R16) | 부하만 | — | `HumanRequired` 비율 20% 이하. 사전 계산 15.8%, 상한 뒤 15.3%(E41). 넘으면 목록을 줄일지 소유자가 정한다 |
| 리뷰가 돌지 않음, 미처리 차단 지적(R3, R9) | 가능 | 막았는데 그 지적이 오탐이었음(사람 판정) | 과거에 막았을 PR 18건(리뷰 미완료 10, 미처리 P1 8)을 재현. 이 18건 중 나중에 수정된 것은 4건이다. 병합 시점에 리뷰가 끝나지 않았던 61건(E32)은 "리뷰 없음"으로 따로 센다 |
| 지적의 나이와 반복(R13) | 일부. GitHub 경로는 리뷰가 한 번뿐이다(E32) | — | E39의 단위 23개에서 커밋 단위 대리값을 재현한다 |
| 번호 충돌 | 가능 | 충돌이 아닌데 경고 | `9f6251152`를 재현. 오탐 0.05 이하. 사례가 2건 미만이면 만들지 않는다 |
| 교차 파일 힌트 | 가능 | 힌트가 가리킨 파일에 지적도 이후 수정도 없음 | 정밀도 0.2 이상. E9의 39건이 대상 |
| 커버리지(R3)의 결함 감소 효과 | **불가능** | — | 과거 리뷰에는 신고가 없어 전부 미완료로 나온다. shadow에서만 잰다 |
| 처리 분류(R15), 사람 자리(R17~R19), 차단기 | **불가능** | — | 과거에 그 기록이 없다(E40, E29). 합성 자료의 시험(§6.4)과 shadow에서만 본다 |

"이 게이트가 있었다면 잡았을 이탈"을 과장하지 않는다. 게이트는 결함을 찾지 않는다. backtest가 보고하는 것은 "막았을 병합"의 수와 그중 나중에 수정된 것의 수다. 승격 판정에는 `af-arch-lint`의 `MAX_FP_RATIO_FOR_PROMOTION = 0.05`(`backtest.rs:21`)를 그대로 쓴다.

### 6.2 Shadow

- 방법: `GateMode::Shadow`에서는 판정, 단계, 자격, 차단기 상태를 계산해 보관만 하고 리뷰어에게도 병합 경로에도 돌려주지 않는다. af 실행에서는 verify 게이트의 `mode: observe`가 같은 일을 한다.
- 입력: 리뷰 제출을 요청과 응답 한 쌍으로 기록한 cassette. `af-shadow-verifier`의 `RecordedHttpCase`(`server-rs/crates/af-shadow-verifier/src/cassette.rs:21`) 형식을 쓴다. 시험은 cassette만 재생하므로 유료 호출이 없다.
- 비교: 현재 리뷰어의 판정과 게이트 판정의 2×2 표(승인/변경요청 × Accept/Reject). 승인인데 Reject인 칸이 측정 대상이다.
- 승격 조건(전부 충족). 6~8이 v2에서 더한 것이다.
  1. 실제 항목 30건 이상 또는 14일 중 늦은 쪽.
  2. 승인인데 Reject인 건 중 사람이 "막을 이유가 없었다"고 판정한 비율 0.05 이하.
  3. 사람이 유효하다고 본 지적을 `Ungrounded`로 판정한 비율 0.05 이하.
  4. 반려 뒤 한 번의 재제출로 통과한 비율 0.9 이상.
  5. 미실행 0건. 판정이 계산되지 않은 항목은 통과로 세지 않는다.
  6. 닫힌 차단, 주요 지적 전부에 `outcome`과 `closed_by`가 있다.
  7. §6.3의 사람 시간 지표 H1~H4의 shadow 기준값이 기록돼 있다. 기준값 없이 `enforce`로 가면 사람 시간이 늘었는지 알 수 없다.
  8. main CI가 최근 20개 head에서 90% 이상 green이다(§4.6).
- 사람 판정은 공장의 기존 표본 확인 집계(`spotChecked`, `spotProblems`, `scorecard.ts:77-78`)를 쓴다. 새 화면을 만들지 않는다.

### 6.3 지표

순서를 v1과 바꿨다. 사람 시간이 1차 지표이고 revert와 그 대리 지표가 가드레일이다. 수렴과 잡음은 그 둘을 움직이는 원인 지표다. 공장 쪽 비교 기준은 0행이므로(E1) shadow 30건에서 기준값을 먼저 만든다.

**1차 지표: 사람 시간**

| 지표 | 정의 | 자료 | 지금 값 | `enforce` 뒤 허용 범위 |
|---|---|---|---|---|
| H1. 변경당 사람 승인 수(중앙값, p95) | 병합까지 사람 주체가 남긴 승인과 병합 행위의 수 | 원장: 승인 레코드의 `authorized_by`(E43), `pr.merged{observed: false}` | af 경로 0건(E3). GitHub는 중앙값 0, p95 0이지만 계정이 사람을 증명하지 못한다(E29, Q11) | 중앙값 1 이하, p95 1 이하. 자격이 `Auto`인 변경은 계약 개정 뒤 0 |
| H2. 변경당 사람 결정 수 | 사람 주체의 결정 레코드 수와 사람이 닫은 INBOX 항목 수 | 원장의 결정 레코드(`af:…/record.rs:1478`), `inbox_items.resolved_at`(E45). 보조로 GitHub 사람 계정 댓글 | 원장과 INBOX 0행. GitHub는 중앙값 0, p95 3(E30) | shadow 기준값보다 늘지 않는다 |
| H3. 사람 대기 시간(중앙값, p95) | 사람 대기를 연 레코드의 `ts`부터 닫은 레코드의 `ts`까지 | 원장(`CONTRACTS.md:1051`), `inbox_items.created_at`과 `resolved_at` | 0건. GitHub의 PR 생성부터 병합까지는 중앙값 4.5초, p95 29.3시간(E31)이지만 대기가 아니라 기록 시점이다 | shadow 기준값보다 늘지 않는다 |
| H4. 사람이 개입한 변경의 비율(단계별) | `NeedsHuman`이거나 `HumanOnly`여서 사람 행위가 있었던 변경의 비율 | 게이트 사건 | 이력 적용: `HumanRequired` 15.8%(E41) | `HumanRequired` 20% 이하 |
| (없음) 로컬 리뷰에서 사람이 읽고 판단한 시간 | — | 자료가 없다(§1.4) | — | 구조화 제출의 `submitted_at`부터 병합 커밋 시각까지만 잰다. 사람이 읽은 시간 자체는 `[미확인]`으로 남는다 |

**가드레일**

| 지표 | 자료 | 지금 값 | 허용 범위 |
|---|---|---|---|
| GR1. revert 비율 | git 이력, `reverted`(`scorecard.ts:119`, `af-desk-db-delivery/src/factory.rs:873`) | 1/571(E5), 공장 0행 | 늘지 않는다 |
| GR2. 병합 커밋의 main CI red 비율 | GitHub check-runs | 36/49(E36). 게이트 도입 전의 값이고 실패 stage는 `[미확인]` | 2단계 전에 10% 이하. 그 뒤 늘지 않는다 |
| GR3. 14일 안에 수정 커밋이 들어온 단위 비율 | `attribute`(SZZ-lite) | 이력 0.60, GitHub PR 0.54(E6) | 관찰값이다. (e) 유형은 빼고 센다. 자동 병합 변경은 기준값 +10%p 이내(B-3) |
| GR4. 표본 확인의 문제 비율 | `spotProblems / spotChecked` | 0행 | 0.2 미만(B-4) |
| (없음) 사고 수 | 적는 곳이 없다 | — | §6.7의 사례 파일이 유일한 기록이 된다 |
| 병합당 비용 | `costPerMergeUsd`(`scorecard.ts:148`) | shadow에서 측정 | 15% 넘게 늘지 않는다 |

**수렴**

| 지표 | 정의 | 지금 값(대리값) | 허용 범위 |
|---|---|---|---|
| C1. 수정 1회 이하로 통과한 비율 | `Accept`된 `Approve`까지 수정 라운드가 1 이하인 변경의 비율 | 라운드 표기가 있는 단위의 44%(35/80), 상한 뒤 46%(31/68)(E38). GitHub 경로는 첫 리뷰에 지적이 없던 PR이 65/99이고 재리뷰는 0건이다(E32, E33) | shadow 기준값에서 10%p 넘게 떨어지지 않는다. 반려는 수정 라운드로 세지 않는다 |
| C2. 5라운드 이상 비율 | — | 7.5%(6/80). 상한 뒤 1/68 | 0. R11이 강제한다 |
| C3. 통과까지 평균 수정 라운드 | — | 2.86. 상한 뒤 2.47, Round 53 단위를 빼면 1.72(E38) | shadow 기준값에서 0.3 넘게 늘지 않는다 |
| C4. 뒤 라운드 지적의 나이 | 2라운드 이상 지적 중 `PresentAtFirstReview`와 `PreExisting`의 비율 | 커밋 단위 대리값 24.1%, 상한 뒤 56.5%(E39) | 목표가 아니라 관찰값이다. 0.5를 넘으면 R8이 지켜지지 않는 것이다 |
| 첫 통과 병합 비율 | `firstPass / merged`(`scorecard.ts:118`) | shadow에서 측정 | 10%p 넘게 떨어지지 않는다 |
| 커버리지 완료 비율 | 종료 상태가 `complete`인 리뷰의 비율 | 없음 | 0.95 이상 |

**잡음**

| 지표 | 정의 | 지금 값 | 허용 범위 |
|---|---|---|---|
| N1. 처리 분류의 분포 | 닫힌 지적의 `outcome`별 수, 열린 채 병합된 수 | "고쳤다" 25/64, 응답 없음 39/64, 나머지 셋 0(E40) | 차단, 주요 지적의 처리 기록 비율 1.0 |
| N2. 잡음 비율 | `ReviewerWrong`, `Intentional`, `NotWorthFixing`의 합을 닫힌 지적 수로 나눈 값 | 잴 수 없다 | 0.25 이하. `af-arch-lint`가 규칙에 쓰는 `max_dismissal_rate = 0.25`(`docs/adr/0014-*.md:33`)와 같은 값이다. 넘으면 게이트를 조이지 않고 리뷰어 설정을 평가 루프로 보낸다 |
| N3. 깨끗한 변경의 오경보율 | §6.7 | 잴 수 없다 | 첫 측정값이 기준이다. 리뷰어 설정 변경이 0.05 넘게 올리면 버린다 |
| N4. 잡음이 만든 수정 라운드 | 결과가 잡음 분류인 차단, 주요 지적 때문에 생긴 수정 라운드의 수 | 잴 수 없다. 에이전트가 작성자면 지적 하나가 커밋 하나와 라운드 하나가 되고, 그 수정이 다음 지적의 대상이 된다(E39) | 관찰값이다. §6.8의 실험을 열지 정하는 근거다 |

허용 범위를 벗어났을 때 자동으로 일어나는 일은 차단기가 자격을 `HumanOnly`로 바꾸는 것뿐이다(§4.6). 게이트를 `observe`로 내리는 것은 사람이 한다(`CONTRACTS.md:1119`).

### 6.4 검사별 "끄면 실패" 시험

`REVIEW.md` §6과 CLAUDE.md 3항에 따라, 검사마다 그 검사를 껐을 때 같은 입력의 결과가 달라지는 것을 함께 단언한다. `judge`, `eligibility`, `breaker`가 받는 `guards` 인자로 검사를 하나씩 끈다. 운영 코드 경로에는 끄는 설정을 두지 않는다. 입력은 전부 저장소 안의 합성 자료이고 모델 호출이 없다.

| 시험 | 입력 | 켰을 때 | 껐을 때 |
|---|---|---|---|
| T1 | 리뷰 대상 파일 하나에 신고가 없다 | Reject `CoverageIncomplete` | Accept |
| T2 | 사유 없는 `Skipped` | Reject | Accept |
| T3 | 차단 지적의 줄이 그 파일의 어느 hunk에도 없다 | Reject `UngroundedFinding` | Accept |
| T4 | 매니페스트에 없는 경로를 신고 | Reject `UnknownPath` | Accept |
| T5 | 제출 head가 매니페스트 head와 다르다 | Reject `HeadMismatch` | Accept |
| T6 | diff가 `REVIEW.md`를 건드린다 | NeedsHuman `PolicyPathTouched` | Accept |
| T7 | 잘린 diff | NeedsHuman `DiffIncomplete` | Accept |
| T8 | 4번째 라운드 | NeedsHuman `RoundCapExceeded` | Accept |
| T9 | 승인인데 차단 지적 1건 | Reject `ApproveWithBlocking` | Accept |
| T10 | 앞 라운드 차단 지적이 `Open`인 채 승인 | Reject `UnresolvedFinding` | Accept |
| T11 | PR head의 정책 파일이 제외 목록을 넓힌다 | base의 정책으로 판정해 Reject | — (작업 트리 정책을 읽는 경로가 없음을 단언) |
| T12 | 1라운드에 `Intentional`로 닫힌(리뷰어 수락) 차단 지적을 2라운드가 다시 낸 뒤 3라운드가 승인 | `repeat` 1건, 열린 지적 0, Accept (R13) | 열린 지적 1, Reject `UnresolvedFinding` |
| T13 | `kind: Style`인 차단 지적과 `RequestChanges` | Reject `NonDefectBlocking` (R14) | Accept. 수정 라운드가 하나 열린다 |
| T14 | 작성자가 차단 지적을 `NotWorthFixing`으로 닫고 리뷰어 수락도 사람 결정도 없이 승인 | 지적이 `Open`, Reject `UnresolvedFinding` (R15) | 지적이 `Closed`, Accept |
| T15 | 판정은 Accept이고 diff가 `app/apps/server/drizzle/` 아래 파일을 건드린다 | `HumanOnly(TierHumanRequired)` (R16) | `Auto` |
| T16 | `Standard` 단계, `requested_by: harness` | `HumanOnly(NoHumanRequester)` (R17) | `Auto` |
| T17 | `Low` 단계, `requested_by`가 신뢰 목록에 없다 | `HumanOnly(UntrustedRequester)` (R18) | `Auto` |
| T18 | `Standard` 단계, `requested_by: harness`, 사람 자리 증거로 리뷰어 제출의 `Approve`를 제시 | `HumanOnly(HumanSlotUnfilled)` (R19) | `Auto` |
| T19 | head A에서 `Auto`로 계산한 뒤 병합 대상 head가 B다 | `HumanOnly(StaleEligibility)` (R20) | `Auto` |
| T20 | 그 밖은 `Auto`인데 차단기가 `Open`이다 | `HumanOnly(BreakerOpen)` (R21) | `Auto` |
| T21 | 그 밖은 `Auto`인데 커버리지 종료 상태가 `partial`이다 | `HumanOnly(GateIncomplete)` (R22) | `Auto` |
| T22 | 자동 병합 20건 중 1건이 revert됐다 | 차단기 `Open{B-1}` | `Closed` |
| T23 | T22 뒤에 revert된 병합이 창 밖으로 밀려났고 `breaker_ack`가 없다 | `Open` 유지 | `Closed` |
| T24 | 깨끗한 사례 3개의 cassette. 하나에 위치가 맞는 차단 지적, 다른 하나에 경미 지적 | 오경보율 1/3 | 등급 조건을 끄면 2/3 |
| T25 | 리뷰어 설정 파일이 바뀌었고 그 설정 해시의 영수증이 없다 | `eval check` 실패 | 통과 |
| T26 | `CI=true`에서 `eval run --live` | 거부(종료 코드가 0이 아니고 프로세스를 띄우지 않는다) | 실행기를 부른다(가짜 실행기가 호출을 센다) |
| T27 | `HumanRequired` 단계에 리뷰어의 `escalate`가 없고, 조작한 요청이 `Low`를 적었다 | `HumanRequired` 유지 | `Low` |

### 6.5 모델

`design/model/src/bin/review_gate_model.rs`를 구현보다 먼저 만든다. 불변식은 §4.7의 I1~I9다.

변이는 아홉 개다. v1의 다섯: head 비교 제거, 반려를 라운드로 셈, 자동 재리뷰를 라운드에서 뺌, `partial`에서 승인 허용, 3라운드 뒤 자동 전이 허용. v2의 넷: 리뷰어 제출로 사람 자리를 채움(I6), 입력이 회복되면 차단기가 스스로 닫힘(I7), head가 바뀌어도 단계와 자격을 다시 계산하지 않음(I8), 작성자가 차단 지적을 혼자 닫음(I9). 변이마다 반례가 나와야 하고 원본에서는 반례가 없어야 한다.

`af-review-gate conform --trace <jsonl>`은 기록된 게이트 사건이 모델의 전이표를 벗어나지 않는지 본다.

부록 C의 Q6 결정에 따라 이 모델로 먼저 확인할 것: 현재 TS의 전이(E25)를 그대로 옮겼을 때 I1의 반례가 나오는가.

### 6.6 Golden set

시험 자료는 diff 텍스트, 제출 JSON, 기대 보고서 세 파일로 저장소에 둔다. 모델 호출이 없다.

| 번호 | 대상 | 보는 것 |
|---|---|---|
| G1 | PR #126(315파일, 지적 4건이 3파일에, 이후 수정 커밋 24개) | 큰 변경의 낮은 커버리지 |
| G2 | PR #134(168파일, 지적 2건이 1파일에, 이후 수정 커밋 14개) | 같음 |
| G3 | PR #136(508파일, 봇 X 최종 실패, 봇 Y 건너뜀) | 리뷰가 돌지 않음 |
| G4 | PR #82(182파일, 봇 Y 건너뜀) | 파일 수 상한 초과 |
| G5 | PR #80(123파일, 지적 3건이 한 파일에, 3건 모두 답글과 후속 커밋이 있음) | 결과 `Fixed`, `closed_by: Diff`의 양성 사례 |
| G6 | PR #125, #151, #153(P1 지적이 후속 커밋 없이 병합) | `UnresolvedFinding` |
| G7 | PR #157(26파일, 지적 3건, 이후 수정 11개) | 중간 크기 |
| G8 | `95350e683`(Round 53) | 라운드 상한 |
| G9 | `9f6251152`(ADR 번호 충돌) | 번호 충돌 검사 |
| G10 | `1b1862c79`, `80c1c406d`((d) 유형) | 교차 파일 힌트의 대상. 게이트가 잡는다고 단언하지 않는다 |
| G11 | `b20e50a99`((e) 유형, 레이아웃) | 음성 사례. 게이트가 Accept해야 한다 |
| G12 | 문서만 바꾼 단위 | 리뷰 대상 0개면 `complete`, 단계는 `Low` |
| G13 | PR #162(리뷰한 커밋 뒤에 커밋 4개가 더 들어가 병합, E34) | `StaleEligibility`, 재리뷰 없는 head |
| G14 | 병합 뒤에 리뷰가 끝난 PR 하나(E32의 61건 중) | "리뷰 없음"으로 세는가 |
| G15 | `c57d30661`(Round 53 루프가 든 병합 단위, E39) | 지적 나이 분류의 대리값 재현 |
| G16 | 마이그레이션을 건드린 단위 하나(E41의 32개 중) | `HumanRequired` |

### 6.7 리뷰어 품질 평가 루프

**분류는 Class B다(B8).** 이 루프는 리뷰어의 프롬프트, 도구, 모델을 고르는 도구다. 지워도 어떤 판정도 달라지지 않는다. 리뷰어 설정 파일은 정책 경로라서 바뀌면 어차피 사람이 본다(R10). 루프가 더하는 것은 그 사람에게 점수를 보여 주는 것이다.

**사례.** 파일 하나에 사례 하나(`server-rs/crates/af-review-gate/eval/cases/<id>.json`) `[제안]`.

```json
{"schema": "af-review-eval/1", "id": "…",
 "kind": "fix_forward | revert | incident | clean",
 "base_sha": "…", "head_sha": "…", "fix_sha": "…",
 "escaped_at_layer": "ai_review | verify | ci | human | none",
 "expected": [{"path": "…", "start_line": 0, "end_line": 0, "class": "…"}],
 "confirmed_by": "human", "confirmed_at": "YYYY-MM-DD"}
```

- 사람이 그 코드를 읽고 결함과 위치를 확인한 것만 사례다. 확인 전의 것은 후보다. 후보는 E7의 반영 뒤 수정 커밋 234개이고, 먼저 볼 것은 §1.3에 이름이 남은 (b) 3건과 (d) 4건이다.
- `escaped_at_layer`는 기준 글의 사고 리뷰가 묻는 "어느 층이 잡았어야 했나"다. `ai_review`가 아닌 사례((e) 유형의 `b20e50a99`, `02e5f0b55`, `65a35dd85`, `533b1905c` 같은 것)는 리뷰어 점수의 분모에서 뺀다.
- `clean` 사례는 "깨끗하다고 아는 변경"이다. 후보는 SZZ-lite가 이후 수정을 찾지 못한 단위(569개 중 227개, E6에서 계산)이고, 문서만 바꾼 단위를 빼고, 사람이 깨끗하다고 확인한 것만 넣는다.
- 사례 집합은 `cases.sha256`으로 봉인한다. 실행 전에 해시가 다르면 멈춘다. `tools/skill-eval-loop`의 방식이다(E46).

**채점.** `eval` 모듈의 순수 함수다. 입력은 사례와 그 사례에 대한 리뷰어 제출(cassette)이다.

| 점수 | 정의 |
|---|---|
| 재현율 | 기대 지점 중, 같은 경로에서 줄 범위가 겹치거나 같은 hunk에 있는 차단, 주요 지적이 나온 것의 비율 |
| 깨끗한 변경의 오경보율(N3) | `clean` 사례 중, 위치가 맞는 차단 또는 주요 지적이 1건 이상 나온 것의 비율. 에이전트 작성자는 그런 지적을 받으면 코드를 바꾸므로 "해로운 변경을 부를 지적"의 결정적 대리값으로 쓴다 |
| 형식 준수 | 제출이 변환 A나 구조화 형식으로 그대로 읽힌 비율. 기준 글의 "리뷰어가 `REVIEW.md`를 따르는지 따로 확인"에 해당한다 |

채택 규칙 `[제안]`: 새 설정의 재현율이 앞 설정보다 사례 1건 이상 높고 오경보율이 0.05 넘게 오르지 않을 때만 유지한다. 같으면 버린다. 기준 글이 적은 우선순위(진짜 결함을 잡는 것이 먼저, 라운드를 줄이는 것이 다음)를 따른다.

**실행.** 두 가지다.

- 재생(기본): `af-review-gate eval score`가 저장소의 cassette만 읽는다. 호출 0건. 시험과 CI는 이것만 쓴다.
- 라이브: `af-review-gate eval run --live --budget <상한> --config <경로>`. 사람이 터미널에서 직접 돌리는 운영 작업이다. `CI=true`면 거부한다(T26). 누적 사용량이 상한을 넘으면 그 사례에서 멈추고 0이 아닌 종료 코드로 끝낸다. 리뷰어는 코어와 같은 방식으로 띄운 프로바이더 CLI다. CLI 출력에서 비용을 어떻게 읽을지는 `[미확인]`이고, 읽을 수 없으면 상한을 사례 수로 건다.
- 라이브 실행은 사례마다 제출 원문을 cassette로 남긴다. 그 cassette가 다음 재생의 입력이다.

**기록.** 실행마다 영수증 하나(`eval/receipts/<config_sha256>.json`): 설정 해시(프롬프트 파일의 sha256, 도구 목록, 모델 id), 사례 집합 해시, 사례별 결과, 세 점수, 쓴 양과 상한, 실행 날짜. 리뷰어 설정을 바꾸는 PR에 그 설정의 영수증을 함께 넣는다. `af-review-gate eval check --base <sha>`가 "설정이 바뀌었는데 영수증이 없거나 점수가 채택 규칙에 못 미친다"를 잡는다(T25). 이 검사는 lint이고 `judge`는 영수증을 읽지 않는다.

얼마나 자주, 얼마까지 쓰는지는 Q10이다.

### 6.8 지적 검증 실험

기준 글의 장치는 "여러 에이전트가 찾고, 별도 무리가 지적마다 투표하고, 충분히 동의한 것만 게시한다"이다. 지금 넣지 않는 이유는 A7에 적었다. 순서는 다음과 같다.

1. **1단계: 추가 호출 없이 잰다.** 듀얼 리뷰는 이미 두 제출을 낸다. `disposition` 모듈이 같은 라운드의 두 제출에서 같은 지점(같은 경로, 줄 범위가 겹침)의 지적을 `corroborated_by`로 센다. 그리고 "둘 다 낸 지적"과 "하나만 낸 지적"의 처리 결과를 나눠 본다.
2. **실험을 여는 조건** `[제안]`: 닫힌 차단, 주요 지적 50건 이상에서, 하나만 낸 지적의 잡음 비율이 둘 다 낸 지적보다 0.2 이상 높고, 하나만 낸 지적이 전체의 30% 이상이다. 아니면 열지 않는다.
3. **3단계 실험.** 항목 id의 해시로 두 무리를 나눈다(표본 확인이 항목을 고르는 방식과 같다, `factory-api.ts:441-447`). 검증 무리에서는 하나만 낸 차단, 주요 지적을 다른 리뷰어가 확인하고, 동의하지 않으면 경미로 내려 기록한다. 버리지 않는다.
4. **유지 조건**(무리마다 50건 이상, 전부 충족): 평균 수정 라운드가 0.3 이상 줄거나 C1이 10%p 이상 오른다. §6.7의 재현율이 사례 1건 넘게 떨어지지 않는다. 병합당 비용이 15% 넘게 늘지 않는다. GR3이 5%p 넘게 오르지 않는다. 하나라도 어긋나면 뺀다.

R14(비결함 지적은 차단할 수 없다)는 호출이 들지 않으므로 이 실험과 별개로 1단계부터 `observe`로 잰다.

## 7. Class B 항목과 Unship Trigger

| 번호 | 항목 | 경계 | Unship Trigger |
|---|---|---|---|
| B1 | 리뷰어 지시문의 커버리지 신고 문구와 매니페스트 목록 삽입 | 지시문 생성 함수 하나 | 프로바이더 CLI가 본 파일 목록을 구조화해 돌려주거나, 문구를 끈 채 연속 30건에서 신고 누락이 0건이면 뺀다 |
| B2 | 자유 텍스트 변환 C | `submission` 모듈의 함수 하나 | 자유 텍스트 제출이 30일 동안 0건이면 뺀다 |
| B3 | 묶음 한도 값(묶음당 10파일, 바이트 예산) | 정책 파일의 값. Class A 코드는 읽지 않는다 | 한도를 끈 shadow에서 10파일 초과 변경의 커버리지 완료 비율과 파일당 지적 수가 한도를 켠 쪽보다 낮지 않으면 뺀다 |
| B4 | 교차 파일 힌트(같이 바뀌던 파일이 이번에 빠짐) | shadow 전용 보고 필드. 판정에 쓰지 않는다 | 50건에서 정밀도가 0.2 미만이면 뺀다 |
| B5 | 외부 도구 A를 shadow 리뷰어로 시범 운영(하기로 하면) | 변환 C를 거친 제출. `AFDESK_B_OFF`로 끈다 | 50건에서 기본 리뷰어가 못 찾고 `Fixed`로 확정된 차단 지적이 항목의 5% 미만이면 뺀다. 기본 리뷰어의 커버리지 완료 비율이 0.95에 닿아도 뺀다 |
| B6 | TS 공장의 호출 한 줄 | — | 만들지 않는다(부록 C의 Q3 결정) |
| B7 | 리뷰어의 "사람이 봐야 한다" 요청(`escalate`) | `apply_raise` 함수 하나. 단계를 올리기만 한다 | 요청 50건 중 사람이 "필요 없었다"고 한 것이 절반을 넘으면 뺀다. 100건 동안 요청이 0건이어도 뺀다 |
| B8 | 리뷰어 평가의 라이브 실행기와 영수증 검사 | `eval` 모듈, `eval/` 폴더, bin의 `eval` 하위 명령. `judge`는 읽지 않는다 | 프로바이더가 리뷰어의 품질을 버전별로 내놓고 우리 사례로 채점할 수 있게 되면 뺀다. 메이저 모델이 두 번 연달아 바뀌는 동안 설정 변형 사이의 재현율 차이가 사례 1건 이하여도 뺀다. 빼도 사례 파일은 golden set으로 남긴다 |
| B9 | 지적 검증 단계(다른 리뷰어의 확인) | 리뷰 뒤, 제출 변환 앞의 한 단계. `AFDESK_B_OFF`로 끈다 | §6.8의 유지 조건을 한 번이라도 못 채우면 뺀다. N2가 0.1 아래로 30건 이어져도 뺀다 |

주기 점검은 ADR-0023에 따라 메이저 모델이나 CLI 출시 때, 또는 3~6개월마다 한다.

## 8. 소유자 질문

v1의 Q1~Q7은 결정됐다(부록 C). 아래는 v2에서 새로 생긴 것이다.

**Q8. 자동 병합 자격의 범위.**
- 하려던 것: 부록 C의 Q1에서 2단계 기본안으로 정한 계약 개정(게이트 증거가 완비되면 공장 주체가 `af merge --expect`를 부를 수 있다)의 범위를 §4.5의 단계로 정한다.
- 막는 것: `CONTRACTS.md:944`가 `af merge --run <run> --expect <sha>`를 "사람만"으로 둔다. 개정안에 "어느 단계까지"가 없으면 E41의 15.8%(계약, 마이그레이션, CI를 건드리는 변경)도 자동 병합 대상이 된다.
- 길:
  - (가) `Low`만. 영향: 이력 기준으로 변경의 7.5%(43/571). 장점: 문서만이라 틀려도 싸다. 외부 도구 B의 low 구간이 나중에 수정된 비율은 3%였다(E20, 정의가 조금 다르다). 단점: 줄어드는 사람 시간이 작다.
  - (나) `Low`와, 사람이 시킨 `Standard`. 영향: 이력 기준으로 최대 84.2%(481/571)가 대상이지만 실제로는 `requested_by`가 사람인 것만이다. 그 비율은 원장이 0건이라 `[미확인]`. 장점: 기준 글의 "시킨 사람이 리뷰어 한 명"과 같다. 단점: 사람이 결과를 보지 않고 병합된다. 표준 단계의 이후 수정 비율은 재지 않았다.
  - (다) `HumanRequired`가 아닌 전부. 영향: 자율로 시작한 작업(scout 같은 것)도 사람 없이 병합된다. 장점: 무인 공장의 원래 동작에 가장 가깝다. 단점: 사람이 한 번도 끼지 않는 변경이 생긴다.
- 제안: (가)로 시작하고, shadow에서 "자격이 `Auto`였던 `Standard` 변경"의 GR3을 30건 이상 본 뒤 (나)를 다시 묻는다.

**Q9. 차단기를 원장에 남기는 방법.**
- 하려던 것: 가드레일이 임계값을 넘으면 자동으로 조이고, 그 사실이 `af` 동사로 원장에 남게 한다.
- 막는 것: 사람이 아닌 주체가 부를 수 있는 "조이기" 동사가 없다. `af hold`는 사람 주체만 부를 수 있고(`CONTRACTS.md:903`) 실행 전체를 멈춘다. 게이트의 `mode`를 바꾸는 것도 사람만 한다(`CONTRACTS.md:1119`: "af가 스스로 올리지 않는다. 내리는 것도 사람이 한다").
- 길:
  - (가) 저장하지 않고 다시 계산한다(§4.6). 영향: 계약 변경 없음. `review-gate-premerge` 게이트의 출력이 `evidence.verify`에 남는다. 장점: 부록 C의 Q2 결정과 같은 방식이고 지금 할 수 있다. 단점: 한 사건으로 남지 않는다. 입력 일부가 원장 밖(git, GitHub CI)이다. `af status --board`에 보이지 않는다.
  - (나) 제어 원장에 `breaker.tripped{gen, causes, inputs_sha256, by}`와 `breaker.cleared{gen, by}`를 더하고 동사 `af breaker trip|clear`를 만든다. `trip`은 `ci`나 `harness` 주체도 부를 수 있고 `clear`는 사람만. 영향: `CONTRACTS.md` §15.2, §16, §5.3과 코어, `gates_model`을 고친다. 장점: 한 사건이고 화면에 보인다. 단점: 새 레코드라서 옛 af가 그 제어 원장을 읽지 못한다(`CONTRACTS.md` §2의 방침 3).
  - (다) `af hold --pause`를 사람이 아닌 주체도 부를 수 있게 한다. 영향: `CONTRACTS.md` §16.2의 "사람 주체만"을 고친다. 장점: 새 레코드가 없다. 단점: 병합만이 아니라 진행 중인 실행을 전부 멈춘다. 필요한 것보다 넓다.
- 제안: 2단계까지 (가). Q8의 개정안을 쓸 때 (나)를 같은 개정에 넣을지 함께 정한다. 둘 다 병합 주체의 규칙을 건드린다.

**Q10. 리뷰어 평가의 유료 실행.**
- 하려던 것: 리뷰어의 프롬프트, 도구, 모델을 바꿀 때마다 사례 전부로 채점한다(§6.7).
- 막는 것: 채점에는 리뷰어를 실제로 돌려야 한다. `IMPLEMENTER-GUIDE.md:65`는 모델을 실제로 부르는 것을 두 곳(`M0.md` C10, `M1.md` M1-6)으로 한정하고 사람이 하도록 정한다. CLAUDE.md 3항은 유료 모델 호출 시험을 금지한다. 재생만으로는 새 설정의 점수를 낼 수 없다.
- 길:
  - (가) 리뷰어 설정을 바꾸는 PR마다 소유자가 직접 `eval run --live`를 한 번 돌린다. 실행당 상한을 둔다. 영향: `IMPLEMENTER-GUIDE.md` §3의 10번에 허용 지점 하나를 더한다. 장점: 선례(`tools/skill-eval-loop`, E46)와 같은 경계다. 단점: 설정을 바꾸지 않는 동안에는 모델이 바뀌어도 점수가 갱신되지 않는다.
  - (나) 기준 글처럼 정해진 주기로 자동 실행한다. 영향: 유료 호출을 예약하는 장치가 생긴다. 장점: 모델이나 CLI가 바뀐 것을 바로 본다. 단점: 사람이 하지 않는 유료 호출이라 지금 규칙에 어긋난다. 예산을 넘겨 멈춘 것을 누군가 봐야 한다.
  - (다) 라이브 실행을 두지 않는다. 영향: 없음. 장점: 규칙 변경 0. 단점: 리뷰어 설정의 변경이 채점 없이 들어간다. N3을 잴 수 없다.
- 제안: (가). 상한의 값(금액 또는 사례 수)은 소유자가 정한다. 이 문서는 값을 정하지 않는다.

**Q11. 사람 승인을 무엇으로 증명하는가.**
- 하려던 것: H1(변경당 사람 승인 수)과 사람 자리(R19)를 믿을 수 있는 자료로 센다.
- 막는 것: GitHub에서는 사람과 에이전트가 같은 계정이다. 병합 PR 100건의 작성자와 병합자가 전부 같고 사람 계정의 `APPROVED`는 0건이다(E29). 브랜치 보호와 `CODEOWNERS`가 없다(E37: `gh api repos/chonamdoo/agentflow-desk/branches/main/protection`이 404). 직접 push가 571 단위 중 300이다(E4).
- 길:
  - (가) af 원장의 사람 주체만 증거로 받는다. GitHub의 승인과 댓글은 보조 관찰값으로만 쓴다. 영향: 없음(§4.5가 이미 이렇게 정했다). 장점: 코어가 주체를 검사한다(E43). 단점: af 실행 밖의 변경(로컬 병합, 직접 push. 이력의 대부분)에는 사람 승인의 증거가 없는 채로 남는다.
  - (나) 에이전트용 GitHub 계정을 따로 두고 main에 브랜치 보호(필수 검사, 필수 승인)를 건다. 영향: 저장소 설정과 에이전트의 자격 증명 운영이 바뀐다. 장점: GitHub 쪽에서도 사람 승인을 셀 수 있고 직접 push가 막힌다. 단점: 지금의 "PR은 병합 직전에 여는 기록"(E31) 방식이 바뀐다. 이 설계의 범위 밖 작업이다.
  - (다) 그대로 둔다. 영향: H1을 af 경로에서만 잰다.
- 제안: (가)를 설계의 전제로 두고, (나)는 이 설계와 별개로 소유자가 정한다.

### 결정 (2026-12-05, 확정)

| 질문 | 결정 | 이유 | 다시 볼 조건 |
|---|---|---|---|
| Q8 | **(가)** `Low`(문서 전용)만 시작 → shadow 30건 측정 후 `Standard` 재판단 | 문서 전용 변경(이력 7.5%, 43/571)은 틀렸을 때 비용이 가장 낮다. `Standard`의 이후 수정 비율과 `requested_by`가 사람인 비율은 원장이 0건이라 `[미확인]`이므로 측정 없이 열지 않는다 | shadow에서 자격이 `Auto`였던 `Standard` 변경 30건 이상의 GR3 측정 후 (나) 재판단 |
| Q9 | **(가)** 2단계까지 원장 무변경·결정적 재계산 | 부록 C의 Q2 결정과 같은 방식으로 계약 변경 없이 `review-gate-premerge` 출력(`evidence.verify`)에 차단기 판정과 입력 해시를 남길 수 있다 | Q8 계약 개정안을 쓸 때 제어 원장 단일 사건 기록((나)) 병합 여부를 함께 검토 |
| Q10 | **(가)** 리뷰어 설정 변경 PR마다 소유자 직접 수동 `eval run --live` (기본 상한: 사례 20건, `CI=true` 거부), CI·시험은 cassette 재생(`eval score`, 0호출)만 | 유료 모델 호출 시험 금지(`AGENTS.md` 3항)와 `tools/skill-eval-loop` 선례(E46)를 지키면서 리뷰어 설정 변경의 재현율·오경보율 회귀를 검증한다 | 리뷰어 설정 변경이 잦아지거나 프로바이더가 버전별 품질 평가를 공식 제공할 때 재검토 |
| Q11 | **(가)** `af` 원장 사람 주체만 승인 증거로 인정 (GitHub은 보조 관찰값) | GitHub에서는 사람과 에이전트가 같은 계정이라 사람 승인을 증명할 수 없다(E29, E37). 코어 원장의 사람 주체 검사(E43)만 신뢰 근거로 둔다 | 별도 에이전트 GitHub 계정과 main 브랜치 보호를 도입((나))할 때 보조 관찰값 범위 재검토 |

## 부록 A. 재확인 방법

작업용 임시 자료(`/tmp/af-review-gate`, `/tmp/af-review-gate-v2`)는 지웠다. 아래 절차로 다시 만든다. 1~6이 v1, 7~13이 v2다.

1. 반영 단위: `git log --first-parent --format='%H %P %s' main`. 병합 커밋은 제목의 `#<번호>`로 GitHub PR과 로컬 병합을 가른다.
2. SZZ-lite: 제목이 `fix`로 시작하는 비병합 커밋마다 `git diff -U0 -M <parent> <commit>`으로 지운 줄 범위를 얻고, 부모에서 `git blame --line-porcelain -w -L <범위>`로 기원 커밋을 찾아 반영 단위에 대응시킨다. 문서, lock 파일, 생성물은 뺀다. 반영 뒤 집합에서는 리뷰 라운드 제목(`Round N`, `R1`~`R3`)과 PR #68 기원을 뺀다.
3. PR 자료: `gh pr list --state merged --limit 200 --json number,mergeCommit,changedFiles`와 PR마다 `gh api repos/chonamdoo/agentflow-desk/pulls/<n>/reviews`, `/comments`, `/files`, `issues/<n>/comments`. 외부 리뷰 봇 X는 `chatgpt-codex-connector[bot]`, Y는 `coderabbitai[bot]`이다.
4. 위치 확인(E18): 지적마다 `git merge-base <original_commit_id> <병합 커밋의 첫 부모>`와 `git diff <merge-base> <original_commit_id> -- <path>`의 hunk 범위에 `original_line`이 드는지 본다.
5. 로컬 DB: `sqlite3 -readonly ~/.agentflow-desk/agentflow.db 'select count(*) from factory_items'`. 다른 표도 같은 방식이다.
6. 표본 40건(시드 20261205)의 커밋: `01f0cbd71 c99aa06b7 7a0723c32 aecf07d8d 03f76510e 02e5f0b55 b456fe521 ee09d2e95 73d6b6d29 80c1c406d a22b69ddd 3706525a3 20825d858 9a40ff044 f7178f1cb a033ba437 b9ec8bab7 bef0419f5 16f616922 b20e50a99 bf8fd6a7d 4c8fc2ff4 2b0155c1b 9f6251152 04e1fe5ad 75ee637bd 8041ab02c f6625af72 7ac0e76f5 66b075f74 e67556965 44e5117cb 6898f9432 1b1862c79 0c55fcb75 3a1759b73 533b1905c cd8f4f39b 65a35dd85 f3d10bd54`. 커밋별 분류표는 따로 보관하지 않았다. §1.3에 이름을 적은 커밋만 분류가 남아 있다.
7. 사람 시간(E29~E31): `gh pr list --state merged --limit 400 --json number,createdAt,mergedAt,author,mergedBy,headRefOid`로 100건. 리뷰와 댓글에서 `user.type`이 `User`인 것을 사람 계정으로 센다. 분위수는 선형 보간이다.
8. 봇 X의 상태(E32~E34): PR마다 이슈 댓글 본문의 `<!-- codex-review-state:v1 {…} -->` JSON에서 `code_review.status`, `has_any_findings`, `has_unresolved_findings`, `commit_sha`, `security_review.status`를 읽는다. 같은 댓글의 표에서 "Review trigger" 열과 `<relative-time datetime="…">`(완료 시각)을 읽어 `mergedAt`과 비교한다. 리뷰 뒤의 커밋 수는 `pulls/<n>/commits`에서 `commit_sha` 뒤의 개수다.
9. CI(E35, E36): `gh api repos/chonamdoo/agentflow-desk/commits/<headRefOid>/check-runs`에서 `app.slug`가 `github-actions`인 것. main은 `gh run list --branch main --event push --limit 500 --json workflowName,conclusion,createdAt,headSha`를 `headSha`로 묶어, 실패가 하나라도 있으면 red로 센다. 실패 단계는 `gh run view <id> --json jobs`.
10. 승인 장치(E37): `gh api repos/chonamdoo/agentflow-desk/branches/main/protection`, `/rulesets`, 저장소의 `allow_auto_merge`, `.github/` 파일 목록.
11. 라운드 표기(E38): first-parent 단위마다 `git log --no-merges <첫 부모>..<단위>`의 제목(직접 커밋은 그 커밋의 제목)에서 정규식 `(?:\b[Rr]ound\s*|\bR)(\d{1,2})\b`의 최대값을 그 단위의 값으로 한다. 상한 시각은 `c48332548`의 커밋 시각(2026-11-28T10:34:26+09:00)이고 단위의 병합 시각과 비교한다.
12. 뒤 라운드 수정의 기원(E39): 최대 라운드가 2 이상인 병합 단위에서, 라운드 2 이상 표기가 있는 커밋마다 `git diff -U0 -M <parent> <commit>`의 지운 줄 범위를 부모에서 `git blame --porcelain -w -L`로 찾는다. 기원 커밋이 단위 밖이면 "단위 이전", 단위 안에서 첫 라운드 표기 커밋보다 앞이면(`git rev-list --topo-order --reverse`의 순서) "원래 변경", 그 뒤면 "앞 라운드 수정"이다. 문서, lock 파일, 생성물, 이미지는 뺀다.
13. 위험 단계(E41): 단위마다 `git diff --name-only -M <첫 부모> <단위>`의 경로에 §4.5의 목록과 문서 정의를 적용한다.

## 부록 B. 단계별 산출물

| 단계 | 산출물 | 병합에 주는 영향 | 다음 단계 조건 |
|---|---|---|---|
| 0 | 모델 bin(I1~I9, 변이 9개). 크레이트의 `manifest`, `judge`, `backtest`, `conform`, golden set, T1~T11. 이어서 `disposition`(T12~T14), `tier`와 `eligibility`(T15~T21, T27), `metrics`와 이력 기준값 보고, `breaker`(T22, T23), 평가 사례 형식과 재생(T24~T26) | 없음 | 모델 변이 9개 전부 반례, backtest 기준(§6.1) 통과 |
| 1 | shadow 판정 보관, 단계·자격·차단기의 shadow 계산, 지표 H·GR·C·N의 기준값, 두 리뷰어의 일치 측정, 코어 커버리지 설정(부록 C의 Q5), 로컬 듀얼 리뷰의 구조화 제출(부록 C의 Q7) | 없음 | §6.2의 승격 조건 8개. 사람이 승격한다 |
| 2 | R1~R15 `enforce`, `review-gate-premerge` 게이트 `enforce`(차단기 포함). 자격을 병합에 쓰는 것은 Q8의 계약 개정이 승인된 범위에서만 | 승인 조건이 생긴다. 계약 개정 뒤에는 일부 변경이 사람 없이 병합된다 | §6.3의 허용 범위 유지. 차단기가 열리면 사람이 닫을 때까지 전부 사람 병합 |
| 3 | 묶음, 경로별 규칙, 교차 파일 힌트, 번호 충돌 검사, 지적 검증(§6.8), 평가의 정기 실행(Q10) 중 측정값이 뒷받침하는 것 | 항목별 | (a)/(b) 비율, N2, §6.1과 §6.8의 항목별 기준 |

첫 세 PR은 소유자 결정대로다(부록 C). v2가 더한 것은 그 뒤에 한 PR에 한 모듈씩 넣기를 제안한다 `[제안]`: 넷째 `disposition`과 R13~R15, 다섯째 `tier`와 `eligibility`, 여섯째 `metrics`, 일곱째 `breaker`, 여덟째 `eval`의 형식과 재생. 첫 PR의 모델에는 I6~I9를 처음부터 넣는다. 모델이 코드보다 먼저여야 하기 때문이다(CLAUDE.md 5항과 같은 순서).

## 부록 C. v1의 질문과 소유자 결정 (2026-12-05, 확정)

v1의 §8과 §8.1을 그대로 옮겼다. 다시 묻지 않는다.

**Q1. 공장 자동 병합과 `af merge --expect`.**
- 하려던 것: 병합을 원장의 상태 전이로만 일어나게 한다.
- 막는 것: `CONTRACTS.md:944`는 `af merge --run <run> --expect <sha>`를 "사람만"으로 둔다. TS 공장은 `ctx.github.merge`로 직접 병합한다(`merge.ts:213`).
- 길: (가) 공장은 "병합 준비됨"에서 멈추고 사람이 `af merge`를 부른다. 계약 변경 없음. 무인 병합이 사라진다. (나) 계약을 고쳐 게이트 증거가 완비된 경우 공장 주체가 `af merge --expect`를 부를 수 있게 한다. 무인 병합이 유지되지만 §16.6을 바꾸고 주체 검증을 새로 설계해야 한다. (다) GitHub에서 병합한 뒤 원장에 사후 기록한다. 구현이 가장 작지만 "병합은 원장 전이"라는 결정과 어긋난다.

**Q2. 게이트 판정을 원장에 어떻게 남길지.**
- 하려던 것: 파일별 커버리지와 지적 처리 상태를 증거로 남긴다.
- 막는 것: `evidence.review`에는 개수만 있고(`af:crates/af-core/src/record.rs:1094`), 새 레코드 종류는 옛 af를 깨뜨린다(`CONTRACTS.md` §2). Desk DB에는 "코딩 상태·승인 답·완료의 사본"을 둘 수 없다(§20.2).
- 길: (가) 원장은 그대로 두고 다시 계산하며 Desk DB에는 지울 수 있는 캐시만 둔다. 계약 변경 없음. 정책 파일의 base blob과 리뷰 원문이 보존돼야 한다. (나) `evidence.review`에 선택 필드를 더한다. 코어 변경과 계약 변경이 필요하고 옛 af와 호환된다. (다) 새 레코드 `evidence.review_gate`. 가장 명시적이지만 옛 af가 읽지 못한다.

**Q3. TS 동결과 공장 호출부.**
- 하려던 것: 공장 리뷰어의 제출에 `coverage[]`, `findings[]`를 받고 Rust 판정을 부른다.
- 막는 것: `ADR-0006-LEGACY-TS-FREEZE`(`af-adr-lint/src/rules.rs:200-233`). Rust 공장 tick은 빈 probe다(E2).
- 길: (가) `--allow-legacy-ts` 예외로 호출 한 줄과 선택 필드만 TS에 넣는다(B6). 지금 공장에 바로 적용되지만 동결에 예외가 생긴다. (나) TS를 건드리지 않고 Rust 공장 작업자가 생길 때 리뷰 단계를 Rust로만 만든다. 동결을 지키지만 그때까지 공장 경로는 shadow 재생으로만 잰다.

**Q4. 코어 `af-review`와의 관계.**
- 하려던 것: 제외 규칙과 위치 판정을 한 곳에서만 정한다.
- 막는 것: 코어는 다른 저장소다. 새 로직은 `server-rs/`에 둔다는 결정이 있다. 코어가 매니페스트를 CLI로 내보내는지는 `[미확인]`이다.
- 길: (가) 새 크레이트가 코어와 같은 의미를 구현하고, 코어에서 뽑은 기대값을 고정 시험 자료로 두어 어긋남을 잡는다. 저장소 간 의존이 없지만 코어가 바뀌면 자료를 다시 뽑아야 한다. (나) 코어 크레이트에 경로 또는 git 의존을 건다. 중복이 없지만 ADR-0006의 저장소 분리와 빌드가 얽힌다. (다) 파일별 기록과 처리 상태를 코어에 넣고 Desk는 읽기만 한다. 한 곳에 모이지만 이 설계의 구현 위치가 코어로 옮겨 간다.

**Q5. 이 저장소 프로필에서 코어 커버리지 검사를 켤지.**
- 하려던 것: `.agent-flow/profiles/`에 `review.require_full_coverage: true`를 넣는다.
- 막는 것: 프로필은 사람이 정한다. 켜면 af 실행의 리뷰가 신고 누락으로 강등될 수 있다.
- 길: (가) 1단계 시작과 함께 켠다. 실행 안 리뷰의 증거가 바로 쌓인다. 이 환경의 실행은 1건뿐이라(E3) 영향이 작다. (나) shadow 결과를 본 뒤 켠다. 안전하지만 측정이 늦어진다.

**Q6. 자동 재리뷰와 3라운드 상한.**
- 하려던 것: I1(사람 결정 없이 리뷰 3번 이하)을 불변식으로 둔다.
- 막는 것: `rereview.ts:28,74`, `owned.ts:143-158`은 상한 실패 뒤 자동으로 새 리뷰를 최대 3번 더 연다. `REVIEW.md:8`은 4라운드를 금지한다. 실행으로는 확인하지 않았다.
- 길: (가) 자동 재리뷰도 라운드로 세고 3번에서 사람에게 넘긴다. `REVIEW.md`와 일치하지만 무인으로 닫히는 항목이 준다. (나) 리뷰어 교체에 한해 한 번 더 허용하고 `REVIEW.md`에 예외를 적는다. 무인 비율을 지키지만 정책 문서를 고쳐야 한다.

**Q7. 로컬 듀얼 리뷰와 직접 커밋의 범위.**
- 하려던 것: 이력의 다수(로컬 병합 179, 직접 커밋 300)에도 같은 측정을 건다.
- 막는 것: 로컬 리뷰 출력이 어디에도 남지 않는다(§1.4).
- 길: (가) 듀얼 리뷰 출력을 저장소 밖 홈 디렉터리에 내용 주소로 보관하고 변환 C로 shadow 판정만 한다. 개발 흐름을 막지 않지만 자유 텍스트 해석(B2)에 기대야 한다. (나) 로컬 리뷰도 구조화 제출을 요구한다. 측정이 정확하지만 CLAUDE.md 9항의 절차를 바꿔야 한다. (다) 공장과 af 실행만 대상으로 한다. 가장 작지만 이력의 84%(479/571)를 차지하는 경로가 계속 측정 밖에 남는다.

### 결정

결정의 축은 하나다. §2가 정한 0단계 산출물은 (a)/(b) 비율이고, §6.1에 따르면 이 비율은 이력으로 잴 수 없고 구조화된 커버리지 신고에서만 나온다. 그래서 신고가 실제로 쌓이는 경로를 먼저 연다.

| 질문 | 결정 | 이유 | 다시 볼 조건 |
|---|---|---|---|
| Q1 | **보류.** 0, 1단계는 병합 경로를 바꾸지 않는다. 2단계 진입 때 (나)를 기본안으로 정한다 | 0, 1단계 산출물은 병합에 영향이 없다(부록 B). (가)는 무인 공장이라는 제품의 핵심 동작을 없앤다. (다)는 "병합은 원장 전이" 결정과 어긋난다. (나)는 계약 변경이라 shadow 근거가 생긴 뒤 연다 | §6.2 승격 조건 충족 시. 범위는 Q8 |
| Q2 | **(가)** 원장은 그대로 두고 다시 계산한다. Desk DB에는 지울 수 있는 캐시만 둔다 | 캐시 행은 매니페스트 해시와 리뷰 원문 해시에서 결정적으로 다시 만들 수 있고, 코딩 상태·승인 답·완료의 사본이 아니다. 그래서 §20.2에 걸리지 않는다고 본다. 캐시를 지운 뒤 다시 계산한 결과가 같다는 시험을 함께 둔다 | 정책 base blob이나 리뷰 원문을 보존할 수 없는 경우가 생기면 (나) |
| Q3 | **(나)** TS 동결을 지킨다. 공장 경로는 Rust 공장 작업자가 리뷰 단계를 맡을 때 연결한다 | 동결 예외는 첫 선례가 된다. 0단계의 측정은 Q7 경로로 충분하다. B6은 만들지 않는다 | Rust 공장 tick이 리뷰 단계를 맡는 PR |
| Q4 | **(가)** 같은 의미를 따로 구현하고, 코어에서 뽑은 기대값을 고정 시험 자료로 둔다 | 저장소 간 빌드 의존을 만들지 않는다. 어긋남은 시험이 잡는다 | 코어가 매니페스트를 CLI로 내보내면 (나) 대신 그 출력을 입력으로 쓴다 |
| Q5 | **(가)** 1단계 시작과 함께 켠다 | 이 환경의 af 실행은 1건이라 영향이 작고, 켜야 증거가 쌓인다 | 강등이 잘못된 사례가 1건이라도 나오면 끄고 원인부터 찾는다 |
| Q6 | **(가)** 자동 재리뷰도 라운드로 센다. 단, 고치기 전에 `review_gate_model.rs`로 현재 TS가 실제로 4번째 리뷰를 여는지 먼저 확인한다 | `reviseRoundsAllowed`(`rereview.ts:39-41`)는 수정 라운드를 `MAX_FACTORY_FIX_ATTEMPTS`로 묶는다. 리뷰 라운드가 상한을 넘는지는 코드만 읽어서는 확정할 수 없다. 모델에서 반례가 없으면 바꿀 것이 없다 | 모델 결과 |
| Q7 | **(나)** 로컬 듀얼 리뷰도 구조화 제출(파일별 `reviewed`/`skipped`+사유, 지적의 `path`·`line`)을 낸다. 1단계까지는 `observe`이고 누락이 개발 흐름을 막지 않는다 | (가)의 자유 텍스트에는 본 파일 목록이 없어 (a)/(b)를 가를 수 없다. 이력의 84%(479/571)가 이 경로라 측정의 주 원천이다. 제출 형식 변경은 `REVIEW.md` §3과 CLAUDE.md 9항을 고치는 별도 PR로 한다 | 30건에서 구조화 제출 누락률이 0.2를 넘으면 B1 문구를 먼저 고친다 |

이 결정으로 0단계 첫 PR은 `review_gate_model.rs`(Q6 확인 포함), 둘째 PR은 `af-review-gate`의 `manifest`/`judge`와 T1~T11, 셋째 PR은 Q7의 제출 형식이다. 계약 변경은 2단계 전까지 없다.
