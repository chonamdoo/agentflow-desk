# Claims ledger: Warp "Engineer Your Coding Agents Like Any Other System" + Warp Factories public docs

- 작성: 2026-11-21. 원재료에서 직접 뽑았다. 발표정리 HTML(2차 자료)은 색인으로만 썼다.
- 원재료 위치(이 디렉터리 기준):
  - `transcript.md` — YouTube `0LeT996Hz3E` 자동 자막(en-orig), 18:30, 2026-11-20 공개, AI Engineer Code Summit.
  - `screenshots/NN_mm-ss_*.jpg` — 발표 화면 1920×1080 프레임 18장.
  - `sources/docs_factories_full.txt` — `https://docs.warp.dev/_llms-txt/factories.txt`(공식 문서 전체, 2026-11-21 받음). `docs:<줄>`로 인용.
  - `sources/warp-factory-examples/` — `github.com/warpdotdev/warp-factory-examples@76f0f06f`(공개 예제 정의 파일). `ex:<경로>`로 인용.
  - `sources/www_warp_dev_*.md` — warp.dev 제품 페이지·블로그 텍스트. `www:<파일>`로 인용.
- 종류: `M`=메커니즘(구현으로 확인 가능), `N`=수치, `O`=의견·정의, `P`=홍보(독립 근거 없음).

## A. 발표 본문 (자막 근거)

| ID | 시점 | 원문 요지(영어 인용) | 종류 |
|---|---|---|---|
| T01 | [1:45](https://youtu.be/0LeT996Hz3E?t=105) | "local interactive prompting… you're limited by human throughput… you cannot automate if every agent needs to be interactively prompted" | O |
| T02 | [2:07](https://youtu.be/0LeT996Hz3E?t=127) | everyone choosing their own local setup, models, skills → hard to use agents efficiently (cost, productivity); "big security problem and governance problem" | O |
| T03 | [3:08](https://youtu.be/0LeT996Hz3E?t=188) | a factory is NOT: loose automations, a collection of AI teammates, a shared set of skills and MCPs, personal agent swarms | O |
| T04 | [3:29](https://youtu.be/0LeT996Hz3E?t=209) | definition: "a code-defined closed loop system for continuously measuring and improving cloud coding agents" | O |
| T05 | [3:49](https://youtu.be/0LeT996Hz3E?t=229) | "fully encode it in a declarative language": agents, triggers, workflow (triage→spec…), MCPs, where agents run; "Terraform style" | M |
| T06 | [8:18](https://youtu.be/0LeT996Hz3E?t=498) | factories-as-code value: branch and test configurations, roll back, enables self-improvement (agents propose changes to the factory) | M |
| T07 | [4:32](https://youtu.be/0LeT996Hz3E?t=272) | closed loop = SDLC: ideas from people or automated signals → triage, implementation, verification, monitoring; "the more your agents run, the more efficient you can make this loop" | O |
| T08 | [5:13](https://youtu.be/0LeT996Hz3E?t=313) | "everything needs to be measurable… if you're just going on vibes… you can't be confident" | O |
| T09 | [6:57](https://youtu.be/0LeT996Hz3E?t=417) | factory-engineering toolset: evals, self-improvement loops, benchmarks, "AB test your factory" | O |
| T10 | [8:58](https://youtu.be/0LeT996Hz3E?t=538) | data & context layer: "you really must be recording everything": conversations, artifacts, videos, screenshots — "the raw material… to improve the way your factory works" | M |
| T11 | [9:18](https://youtu.be/0LeT996Hz3E?t=558) | compute layer: sandboxing "increases security… makes your factory more repeatable", "probably multi-platform" | M |
| T12 | [9:39](https://youtu.be/0LeT996Hz3E?t=579) | inference: models are "a degree of freedom to test"; support multiple models and multiple harnesses (Claude Code, Codex, Pi, Warp, your own harness with org context) | M |
| T13 | [10:00](https://youtu.be/0LeT996Hz3E?t=600) | orchestration layer moves work; "in some ways the least interesting part" | O |
| T14 | [10:22](https://youtu.be/0LeT996Hz3E?t=622) | "API and MCP first" so other coding agents can use the factory; integrate Slack, Linear, Jira, GitHub | M |
| T15 | [11:03](https://youtu.be/0LeT996Hz3E?t=663) | demo: factory code declares policies, repos, triggers, a blueprint workflow | M |
| T16 | [11:45](https://youtu.be/0LeT996Hz3E?t=705) | team-wide "Google Docs style live view" of every agent; click into conversation and artifacts | M |
| T17 | [12:27](https://youtu.be/0LeT996Hz3E?t=747) | central data → metrics without laptop installs: DORA cycle time, "how many human interactions per PR", throughput, cost | M |
| T18 | [13:29](https://youtu.be/0LeT996Hz3E?t=809) | online evals: "have another agent look at [recorded sessions] and score them"; example scorer: redundant tests | M |
| T19 | [14:50](https://youtu.be/0LeT996Hz3E?t=890) | self-improvement: agents (not humans) read scorer output, find patterns in failed runs, suggest a fix "as a PR against your factory definition" | M |
| T20 | [15:51](https://youtu.be/0LeT996Hz3E?t=951) | benchmarks on your own data: replay real tasks against configurations (model, harness, factory config, removing skills); cost-vs-quality chart | M |
| T21 | [17:16](https://youtu.be/0LeT996Hz3E?t=1036) | "drastically improve our throughput and lower our cost" | P |

## B. 발표 화면 (자막에 없는 내용)

| ID | 화면 | 내용 | 종류 |
|---|---|---|---|
| S01 | `screenshots/07_08-40_the-factories-stack.jpg` | 7층 스택. 00 Factories-as-code(Factory.yaml, Agent/Automation definitions, Launch config(Runners), Repo config) · 01 Data & context(Runs+transcripts, Agent memory=vector store, Artifacts, MCPs, Access control=RBAC) · 02 Compute(Sandbox: Docker/K8s, Agent runner Mac/Linux/Windows, Computer use) · 03 Inference(Warp-hosted, BYO Bedrock/Vertex, "Custom model routing: LLM routing rules · self-improving") · 04 Improvement(Metrics: autonomy·cost·cycle time, Scorers, Benchmarks: models/skills per task set, "Self-improvement: automatic observer loop") · 05 Orchestration(Triage/Spec/Impl/Review/Verify, Multi-agent, Human in the loop: live steering + handoff, Automations: trigger/cron) · 06 Access(Factory MCP, Slack/Teams, Jira/Linear, GitHub/GitLab, Web/mobile, API/SDK) | M |
| S02 | `screenshots/15_15-18_self-improvement-proposals.jpg` | Self-improvement inbox(Needs review/Approved). 항목마다 PROBLEM/SOLUTION, 묶은 실패 수("12 failed runs"), 대상 저장소(`warpdotdev/factory-dev`), 대상 worker(`foreman`). 예: "Check GitHub capabilities before declaring publication blocked" | M |
| S03 | `screenshots/18_17-20_factory-proof-points.jpg` | ① 40% more PRs merged: 1,682→2,362, "seven-week before-and-after comparison" ② **"70% lower observed PR review rate"** — 본문은 "Declined from 0.80% to 0.24%… measuring explicit reverts within 14 days" ③ 67% lower factory cost per merged PR: ~$55→$18, Sep–Oct 2026 | N/P |
| S04 | `screenshots/14_14-18_scorers-redundant-tests.jpg` | redundant-tests scorer 결과 화면 | M |
| S05 | `screenshots/17_17-02_warpbench-custom-benchmark.jpg` | WarpBench 0.1, 2026-09-02 실행. Correctness vs Average cost 산점도, 세로축 87.2–97.2%. 과제 29개, 경고 "Some plotted scores are based on incomplete scorer results"(grok 4.6 high·glm 5.3 flash 28/29 채점) | N/P |

S03 주의: 제목은 "review rate", 본문 지표는 14일 안의 명시적 revert 비율이다. WarpBench 글(2026-09-02자, `www:www_warp_dev_factories_benchmarks_warpbench.md:38`)은 "cost per PR from $80 to $30"이라 적어 S03의 $55→$18과 기간·수치가 다르다(W05). 독립 근거 없음. (정정: 초판은 이 글을 "같은 날"이라 적었고, 과제 수를 30으로 적었다. 화면은 29다.)

## C. 공식 문서·공개 예제 (발표가 말하지 않은 메커니즘의 실제 모양)

| ID | 근거 | 내용 | 종류 |
|---|---|---|---|
| W01 | `docs:2352` | Reviewing 단계: "Its verdict is advisory." | M |
| W02 | `docs:2352` | 완료: "the foreman completes the work item after a merge notification or confirmation that the pull request landed. **Handoff alone doesn't complete it.**" | M |
| W03 | `docs:2352` | "Existing work retains the Blueprint selected when its run started, even after you apply a definition change." | M |
| W04 | `docs:2352` | Self-improvement: "Every proposal arrives as a pull request for your review; **nothing is adopted on its own**." 제안 대상은 애플리케이션 코드 **또는** factory 정의. GitHub 정의는 PR 리뷰와 configuration checks를 거쳐 production branch로 간다 | M |
| W05 | `www:www_warp_dev_factories_benchmarks_warpbench.md:47-53` | WarpBench: foreman이 과거 run에서 30 task 선별 → git으로 코드 **와 factory 설정을 그 시점으로 고정**해 sandbox에서 재실행 → **채점은 내장 scorer(LLM-as-a-judge)**: cost, quality, verbosity. 3h46m, $2,130.57. Grok 4.6 high 채택 후 task compliance 69%→87%, merge rate 불변. "cost per PR $80→$30". A/B 시험은 아직 없음("retroactive measurements of quality") | M/N/P |
| W06 | `docs:2643`, `ex:examples/02-sdlc-issue-to-pr/scorers/task-compliance/scorer.md` | Scorer = LLM 판정, **분류(label)** 를 내고 수치 점수 아님. 필드: `agents`, `labels[{value,score}]`, `passingScore`, `samplingRate`(예 25), `model`(예 `claude-4-5-haiku`), `selfImprovement`. "Judge scope from the issue text, not from the pull request's description of itself." | M |
| W07 | `docs:2657` | Self-improvement 기본 발동: 한 agent의 미검토 실패 25건 또는 가장 오래된 미검토 실패 7일. `failedRunThreshold` 1–50. 리뷰어 지정 `reviewerType`(admins/team/none/custom) | M |
| W08 | `docs:2336` | Blueprint 전이: "the coordinating worker takes the first transition whose **prose condition** matches" — 전이 조건이 자연어다 | M |
| W09 | `docs:2352`, `docs:9`, `docs:623` | 기본 사람 개입 3곳: spec 승인, 질문 응답, 병합. "Use branch protection and repository permissions to enforce human-only merges" | M |
| W10 | `docs:2147` | 시험 프롬프트 지침: "Report a missing tool or permission rather than claiming an unrun check passed." | M |
| W11 | `docs:2623` | 개선 순서: Scorer 정의 → 직접 몇 건 채점해 판정과 대조 → baseline → 실패 검사 → 후보 benchmark("enough repetitions to trust the difference") → review·adopt → 감시 | M |
| W12 | `ex:examples/02-sdlc-issue-to-pr/agents/reviewer/agent.md` | 리뷰어: "You run on a different model than the one that implemented the change; this reduces correlated blind spots." 산출은 foreman에게 보내는 findings 보고뿐, "Your verdict is advisory" | M |
| W13 | `www:www_warp_dev_factories.reader.md` | `custom-router.yaml`: 모델 라우팅 규칙을 자연어 description으로 기술(LLM 라우팅) | M |
| W14 | `docs:2681`, `docs:2765`, `docs:2955` | runner(Warp-hosted, self-hosted Direct/Docker/Kubernetes), Direct backend는 git worktree로 task를 격리 | M |

## D. 검증되지 않은 것

- S03·W05·T21의 수치: 데이터셋·기준선·통제 비공개. `[홍보, 미검증]`.
- 자동 자막은 고유명사 오류가 있다("Py"=Pi harness, "Sweebench"=SWE-bench, "Opus 55"=Opus 5.5).
- Warp 내부 구현(LLM 판정의 정확도, scorer와 사람 판정의 일치율)은 공개 자료에 수치가 없다.
