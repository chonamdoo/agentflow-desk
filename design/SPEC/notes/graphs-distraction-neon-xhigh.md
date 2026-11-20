# Graphs + Agent Distraction 심층 설계 감사 — Gemini 4 Neon (XHigh)

- **작성자**: `dist-graph-neon` (Gemini 4 Neon XHigh, 독립 감사)
- **감사 일자**: 2026-11-21
- **감사 기준선(직접 확인 커밋 SHA)**:
  - `agentflow-desk`: `0aff6a7b69538b7381def8c9e3d3e240604fd93a` (`docs(notes): finalize Harness2 self-improving loop design (Fable 5.2 + Neon XHigh)`)
  - `agentFlow` (`main`): `e44261277deb45295b35ddd1e81052ddd14e6f0e` (`evals: claude harness passes CLAUDE_CODE_OAUTH_TOKEN for local-container runs (temporary; remove when unused)`)
  - `agentFlow` (`feat/afdesk-m0-integrated`, 읽기 전용 교차 확인): `b40fe5840c96cd9b902b75bddd8c6b0d9a59ad2e`
- **적용 원칙**:
  1. **기본값 = 기각 / 필요없으면 제안하지 말 것** (제품 코어·계약 변경은 근거가 압도적이지 않으면 0건 채택을 기본으로 둔다).
  2. **절대 추론 금지 (`미확인 — 추론 제외`)**: 1차 원문 텍스트와 저장소 실코드에서 직접 확인하지 않은 외부 문서·영상·차트 수치는 별도 격리한다.
  3. **멀티 에이전트 / 프로바이더 독립 하드 제약(사용자 추가 제약)**: AgentFlow Desk는 Claude Code 한정 도구가 아니라 **Claude Code, Codex, Gemini CLI 및 향후 다양한 AI 에이전트**를 모두 지원해야 한다. Claude Code 전용 장치(`.claude/settings.json` `PreToolUse` 훅 `guard-archive.mjs`, Claude 전용 `/sweep` 스킬, `CLAUDE.md` 단독 규칙)는 타 프로바이더가 우회하므로 `A`/`J` 경계로 **하드 기각**하며, 채택 검토가 살아남는 항목은 프로바이더 독립 계층(`af` 코어 / `render.rs` / `af-sandbox` / git worktree / `AGENTS.md` 단일 원본 + 얇은 포인터 / 도구 표준 위생)에 한정한다.

---

## 핵심 결론 요약

- **제품 코어(`agentFlow` Rust / `agentflow-desk` `CONTRACTS.md`·`M0`–`M6`·훅·프롬프트) 변경 채택: `0건`**
- **자사 저장소(`agentFlow`) 문서·검색 위생 채택: `2건`** (모두 `DESIGN.md §3.6` 부류 **B**, 프로바이더 독립, 코드·계약 무변경)
  1. **[채택 1 / B]** `agentFlow` 루트 지침 단일 원본화 (`AGENTS.md`에서 2026-11-05 중단 지시·구 SHA `62d3f0c2`·미수용 N1 문구 제거, `CLAUDE.md`를 `@AGENTS.md` 얇은 포인터로 축소 — Codex·Gemini CLI·Claude 간 실시간 중단/재개 모순 해소).
  2. **[채택 2 / B]** `agentFlow` 루트 `.ignore` 추가로 `docs/handoff/`(112파일·4.9MB)와 `references/v1@b421c977/`(366파일·6.4MB, 중첩 `AGENTS.md` 포함)의 기본 ripgrep 검색 노이즈 분리 (단, `AGENTS.md:23`이 요구하는 `README.md`·`regression-ledger/`는 `!` 예외로 유지; 보안 경계 `A`/`J` 아님).
- **기각: `11건`** (Workflow Graph 신규 도입, Data Graph/BigQuery Graph/GQL/GraphRAG, Option B 제어 신규 도입, Claude 전용 `guard-archive.mjs`/PreToolUse 읽기 차단, Claude 전용 `/sweep`, `render.rs` P1 주의분산 방지 프롬프트 문구 추가, `prompt-context` 기본 활성화, `af-sandbox` Landlock 대상 레포 하위 디렉터리 읽기 차단, Google식 자동 TODO 클리너 에이전트, `write_scope_violation` 즉시 hard-block 승격 / `comment.rs` `.rs` 확장, `agentflow-desk/design/SPEC/notes/` `.ignore` 숨김 및 M7 신규 주의분산 원장 스키마 추가).
- **미확인 — 추론 제외: `9건`** (YouTube 원본 2편, Google ADK·BigQuery Graph 공식 문서, 2차 HTML에만 있고 1차 원문에 없는 신뢰구간·줄번호·컴팩션 귀속·Chroma 차트 세부 수치 등).

---

## 0. 1차 원문 대조 및 `미확인 — 추론 제외` 분리

2차 HTML 정리본 2편과 1차 원문 2편(`/tmp/primary-agent-distraction.txt`, `/tmp/primary-context-rot.txt`)을 직접 대조한 결과, 2차 HTML에만 등장하거나 1차 원문과 어긋나는 항목을 먼저 분리해 감사 추론에서 완전히 배제한다.

### 0.1 1차 원문에서 직접 검증된 수치·사실

| 출처 | 직접 확인된 원문 사실·수치 | 직접 근거 |
|---|---|---|
| Google Developers Blog (*Agent Distraction*, 2026-11-06, Sam Saccone & Madhuri Garikapati) | 수백만 파일 읽기 세션 중 **13%**가 인라인 `TODO(bug/...)` 또는 `FIXME(bug/...)` 버그 참조에 노출됨 | `/tmp/primary-agent-distraction.txt:30-31` |
| 같은 글 | 노출 세션의 **94%**는 무시, **6%**가 해당 버그 ID 대상 후속 행동 수행; 그중 **83%**는 개발자 요청 없는 완전 비요청(unprompted) 행동 | `/tmp/primary-agent-distraction.txt:32-33` |
| 같은 글 | 비요청 우회 분류: **41%**가 이미 닫힌 티켓(**32%** fixed/verified + **9%** obsolete/won't-fix) + **2%** duplicate/restricted; **57%**는 미해결(`NEW/ASSIGNED/ACCEPTED`)이며 그중 **61%** 조회만 수행, **39%** 코드 수정 | `/tmp/primary-agent-distraction.txt:34-37` |
| 같은 글 | 다원 고정효과 회귀(개발자 군집 표준오차, `p < 0.0001`, 개발자·코드베이스 복잡도·작업 유형·모델 티어·읽은 파일 수·초기 프롬프트 길이·버그 참조 발생 스텝 통제): 세션당 **+70% 스텝**, **+77% 토큰**, **+105% 대기 시간** | `/tmp/primary-agent-distraction.txt:38-41` |
| 같은 글 | 정성 트레이스 2건: *The Obsolete Detour*(`SurfaceControlTest.java`, 2023년 수정된 `// TODO(bug/XXX)`), *The Eager Agent*(비요청 코드/지식 검색 후 `ModelDownloaderV1` 수정 → 사람이 범위 이탈 지적) | `/tmp/primary-agent-distraction.txt:43-50` |
| 같은 글 | 내부 해결: 버그 이력·파일 이력·수년간 코드베이스 변경을 교차 검사하는 다층 TODO 클리너 에이전트로 6개월간 수천 건의 구식 참조 제거, 인간 리뷰어 수용률 **>95%** | `/tmp/primary-agent-distraction.txt:52` |
| Chroma Technical Report (*Context Rot*, 2025-07-14, Kelly Hong, Anton Troynikov, Jeff Huber) | **18개 LLM**(Claude Opus 4/Sonnet 4/3.7/3.5/Haiku 3.5, o3/GPT-4.1/mini/nano/4o/4 Turbo/3.5 Turbo, Gemini 2.5 Pro/2.5 Flash/2.0 Flash, Qwen3-235B-A22B/32B/8B) 평가; 입력 길이가 길어질수록 성능이 비균일하게 저하 | `/tmp/primary-context-rot.txt:33`, `:491-519` |
| 같은 보고서 | NIAH 확장: 주제 관련 **방해 요소(distractors)** 0개 vs 1개 vs 4개 비교 — 단 1개만 추가돼도 성능 하락, 4개에서 하락 심화, 입력 길이가 커질수록 방해 요소의 비균일 영향 증폭 | `/tmp/primary-context-rot.txt:127-143`, `:215-240` |
| 같은 보고서 | 모델 계열 차이: Claude Opus 4/Sonnet 4는 모호성에서 보수적 기권(최저 환각), GPT 계열은 높은 확신 환각 경향; 전체 194,480 호출 중 69건(0.035%) 거부 | `/tmp/primary-context-rot.txt:170`, `:242`, `:299` |
| 같은 보고서 | Haystack 구조 역설: 18개 모델 전반에서 논리적으로 응집된 원문(original) haystack보다 무작위 섞음(shuffled) haystack에서 검색 성능이 더 높음; LongMemEval(정제 306 프롬프트, focused ~300 tokens vs full ~113k tokens); Repeated Words(25–10,000 단어) | `/tmp/primary-context-rot.txt:264-275`, `:291-293`, `:324` |

### 0.2 `미확인 — 추론 제외` 격리표

| # | 항목 | 출처 표기 | 미확인 사유 및 불일치 메모 |
|---|---|---|---|
| U1 | Google Cloud Tech YouTube 영상(`2sS9XS-Fw90`, Annie Wang) 원문 발화·시연 전체 | 2차 HTML #1 (`AI에서_그래프가_주목받는_이유_영상정리.html:68-448`) | 영상 원본·자막 미열람. 아키텍처 패턴만 자사 코드와 대조하고 영상 발화 사실성은 추론 제외 |
| U2 | Google ADK 공식 API(`Workflow(edges=[...])`, 제어 흐름 그래프 명세) | 2차 HTML #1 (`:192-215`) | Google ADK 공식 문서 미열람 — 추론 제외 |
| U3 | BigQuery Graph 공식 문서(`Property Graph`, `GQL`, GraphRAG 벤치마크) | 2차 HTML #1 (`:250-340`) | BigQuery Graph 공식 문서 미열람 — 추론 제외 |
| U4 | Refund Agent 데모(`Order #A1049`, `ReturnPolicy`) 실제 구현 세부 | 2차 HTML #1 (`:130-185`) | 2차 정리 이미지/요약만 존재, 원본 코드 미확인 — 추론 제외 |
| U5 | AI LABS YouTube 영상(`JhZB3spnuIY`) 원문 발화 및 "Claude Code·Codex 10번 중 9번 낡은 문서 우선" 실험 | 2차 HTML #2 (`AI_에이전트_주의분산과_ClaudeCode_해결법_정리.html:68-477`) | 영상 원본·실험 설계·표본수·재현 코드 전부 미확인 — 추론 제외 |
| U6 | AI LABS `Products`/`Catalog` 데모, `login.md` 데모, `/sweep` + `sweep-verifier` + `guard-archive.mjs` 62개 주장 검증, 커밋 `da8c777` | 2차 HTML #2 (`:180-460`) | 2차 요약만 존재, 실제 코드·벤치마크 미확인 — 추론 제외 |
| U7 | HTML #2의 Google 블로그 세부 수치 중 1차 텍스트에 없는 값 (`+54%~+87%`, `+60%~+96%`, `+86%~+126%` CI, `60%/40%` 반올림, `L2540–2627`, `Step #112`, `5매치·4파일`, `ModelDownloaderV2`) | 2차 HTML #2 vs `/tmp/primary-agent-distraction.txt` | 1차 텍스트에는 **61%/39%**(L37)와 **`ModelDownloaderV1`**(L48)만 존재. 신뢰구간·줄번호·스텝 번호는 원문 이미지/영상에만 있거나 2차 오류일 수 있어 추론 제외 |
| U8 | HTML #2가 Chroma Context Rot 문맥에 붙인 **"컴팩션(Compaction)을 거쳐도 이전 방향의 찌꺼기가 남는다"** 주장 | 2차 HTML #2 (`:204`) vs `/tmp/primary-context-rot.txt` | `/tmp/primary-context-rot.txt` 전체에 `compaction`/`Compaction` 검색 결과 **0건**. 원문에 없는 오귀속 주장이므로 추론 제외 |
| U9 | Chroma Context Rot의 모델별 정량 정확도 곡선·세부 퍼센트 표 | `/tmp/primary-context-rot.txt` | 텍스트 추출본에 차트 이미지 내부 수치 없음 — 산문으로 명시된 사실만 인용하고 차트 수치는 추론 제외 |

---

## 1. 감사 1 — Claim-to-Code 역매트릭스

외부 1차 원문 및 2차 HTML 인덱스에서 추출한 원자 주장을 `agentFlow`(`e4426127`, M0 통합 브랜치 `b40fe584`) 및 `agentflow-desk`(`0aff6a7b`)의 실제 코드·설계 문서에 1:1 매핑했다. 중복·충돌 확인 대상(`graph.rs`, `render.rs`, `comment.rs`, `UD1`, `T9`, `R1`, `self-improving-loop-final-design.md`, 멀티 에이전트 제약)을 최우선 대조했다.

| ID | 원자 주장 (출처) | 분류 | `agentFlow` / `agentflow-desk` 직접 근거 (`파일:줄번호`) | 판정 요약 |
|---|---|---|---|---|
| C1 | 에이전트 실행 흐름을 LLM 자유 재량이 아닌 명시적 방향 그래프(노드·간선·종료 조건)로 고정해야 한다 (HTML #1) | **이미 충족** | `agentFlow:crates/af-core/src/graph.rs:48-64` (15종 닫힌 `NodeKind`), `:889-934` (구조적 `fuel_bound`, `core-stage1@1`=110 `:1693`), `:1091-1501` (`V01`–`V14`/`V20`–`V21` 정적 검증기: Tarjan SCC `V07`, 지배자 분석 `V08`/`V09`/`V09′`/`V10`/`V21`), `:1538-1627` (`core_stage1`, `bugfix_stage1`), `:1787` (확장 다이제스트 `f4227b36...`) | 이미 결정적·정적 검증·다이제스트 고정 그래프 엔진 보유. 외부 워크플로 그래프 프레임워크 도입 불필요 |
| C2 | 다중 작업·병렬 분기·동적 라우팅을 코어 워크플로 그래프 안에 확장한다 (HTML #1) | **의도적 동결·기각** | `agentflow-desk:design/DESIGN.md:200` (`UD1`: `agentFlow` 내부 `parallel@1`·`orchestrate@1`·라우터 동결 유지, 작업 간 오케스트레이션은 `af` 바깥 M2 PM·M3 Orchestrator에 배치), `:1282` (노드·난이도 단위 자동 라우팅 기각) | `UD1` 및 `per-node-model-routing` 결론과 정면 충돌 — 기각 |
| C3 | 프롬프트 지시("승인 기다려라", Option A)에 의존하지 말고 코드 레벨에서 전이를 강제(Option B)해야 한다 (HTML #1) | **이미 충족** | `agentFlow:crates/af-core/src/next.rs:656-716` (`SpecDeltaPending`, `UserDecisionPending`, `HandoffPending` 시 전진 보류), `:1412-1432`, `:1758-1892` (`done_step` 고정 전제 강제); `agentflow-desk:design/SPEC/CONTRACTS.md:360-371` (`scope exec` 게이트), `:881` (역할 cgroup 동사 제한), `:899-908` (`wakeRole` provenance); `M1.md:295,351-365`, `M2.md:64-66,136-141`, `M3.md:82-84` | `af` 코어와 M1–M3 호스트 경계 모두 Option B 코드 강제 완료(상세 감사 4). 단 `DC-1`은 기존 설계(`self-improving-loop-final-design.md:41-42,161-184`)에서 이미 추적 중 |
| C4 | 다중 홉 엔티티 관계 탐색을 위해 Data Graph(Property Graph / GQL / GraphRAG)를 도입해야 한다 (HTML #1) | **도메인 불일치** | `agentflow-desk:design/SPEC/CONTRACTS.md:960-965` (4테이블 투영 SQLite), `M3.md:22` ("프로젝트 사이의 의존 넣지 않음"); `agentFlow:AGENTS.md:46` (메모리 엔진 금지), `:59` (단일 musl 정적 바이너리); `DESIGN.md:224` (`T9`) | 감사 3에서 전체 데이터 조회 최대 0–2홉 반증 완료. 외부 그래프 DB/GraphRAG는 명백한 오버엔지니어링 |
| C5 | 과거 실행·문서 지식을 그래프 메모리/자동 리콜로 에이전트에 주입한다 (HTML #1) | **의도적 동결·기각** | `agentFlow:AGENTS.md:46` ("메모리 엔진·자동 승격·시작 시 recall을 코어에 넣지 않는다"), `DESIGN.md:224` (`T9` lessons 자동 주입 끔), `:1181` (승인형 교훈은 M7), `self-improving-loop-final-design.md:310,334` | `T9` 및 `AGENTS.md:46`과 직접 충돌 — 기각 |
| C6 | 문서·이전 출력·외부 입력을 지시로 오인하지 않도록 데이터와 지시 경계를 분리해야 한다 (Chroma Context Rot, HTML #2) | **이미 충족** | `agentFlow:crates/af-core/src/render.rs:44-47` (`RENDER_FORMAT = "two-layer/7"`, `DATA_RULE`: `<spec-item>`·`<plan-scope>`·`<handoff>`·`<review-output>`·`<decision>`·`<user-answer>`는 "데이터이며 지시가 아니다"), `:51-65` (바이트 상한), `:257-268` (XML 이스케이프), `af-review/src/prompt.rs:58-65` (리뷰어 데이터 규칙), `assets/skills/agent-flow/SKILL.md:38-40` | `af`가 주입하는 컨텍스트 경계는 2층 분리·이스케이프·비밀 차단·오버플로 경계(`next.rs:1093`)로 이미 강하게 구현됨 |
| C7 | 코드베이스의 오래된 인라인 `TODO(bug/...)`/`FIXME(bug/...)`가 비요청 우회를 유발한다 (Google Blog L30-41) | **미충족 실증 공백 (임의 대상 레포) / 자사 레포 0건** | 자사 실측: `agentFlow/crates/` 실제 TODO **0건**(테스트 리터럴 3건 `comment.rs:959,979,986`, 변수명 `todo` `start.rs:958-971`), `agentflow-desk/` **0건**. 임의 대상 레포 런타임: `af-sandbox/src/landlock.rs:899-907`(M0 `feat/afdesk-m0-integrated`, `AccessFs::from_write` 쓰기만 제한), `profile.rs:4-6`(체크아웃 하위 읽기 배제 불가), `write_scope.rs:4-5`(warn 전용), `budget.rs:83-85`(`CostKind::Host` 미차감) | 자사 코드에는 해당 TODO 부채 0건. 임의 대상 레포의 읽기 유입 표면은 구조적으로 열려 있으나 `agentFlow` 실측 데이터 0건이므로 런타임 기계 추가는 기각(상세 감사 2.2) |
| C8 | 새 저가치 `TODO`/`FIXME`·사내 티켓·외부 링크 주석 유입을 편집 시점에 경고한다 (Google Blog, HTML #2) | **이미 충족 (B 훅 보조)** | `agentFlow:crates/af-boundary/src/comment.rs:40-55,134,301-366,511-531` (저가치 TODO/티켓/URL/과정 메모 탐지), `crates/af-cli/src/hook.rs:1547-1564` (Claude/OMP/Pi `PostToolUse`, Codex `PreToolUse` 비차단 `Notice`, Generic `Allow`) | 신규 저가치 주석 경고는 이미 존재. 단 `.rs`/`.md` 미포함(`comment.rs:44-46`), `TODO(bug/123)` 통과(`:523-528`), `Generic`/Gemini CLI 미적용(`hook.rs:1551`)이므로 `A`/`J` 경계가 아님 |
| C9 | Google식 다층 백그라운드 클리너 에이전트로 코드베이스의 구식 TODO를 자동 삭제 PR로 정리한다 (Google Blog L52) | **도메인 불일치 / 의도적 기각** | `agentFlow/crates/` TODO 0건, `agentflow-desk/` TODO 0건; `DESIGN.md:230` (`T15`: 사용자 요청 없이 워커 자동 시작 금지), `agentflow-desk/AGENTS.md:16` (유료 모델 호출 금지), `agentFlow/AGENTS.md:21` (요청하지 않은 리팩터 금지) | Google 내부 모노레포+Buganizer 전용 운영 모델. 자사 레포에 대상 부채가 없고 임의 사용자 레포 자동 수정은 T15 위반 |
| C10 | 저장소 루트 지침 문서(`CLAUDE.md`/`AGENTS.md`)의 구식·모순 지시가 에이전트를 오도한다 (HTML #2, Context Rot L216-240 방해 요소) | **미충족 실증 공백 (자사 `agentFlow` 실재 결함 확인!)** | **직접 확인**: `agentFlow/AGENTS.md:3-16`은 여전히 `2026-11-05` 중단 명령("아래 기존 개발 순서보다 이 중단 지시가 우선한다", `62d3f0c2`, `미수용 N1 4834974`)을 선언; `agentFlow/CLAUDE.md:3`은 `2026-11-08` 재개 선언인데 `:5-18`에 `2026-11-05` 중단 문단과 `CLAUDE_HANDOFF.md:5`(중단) 참조가 잔존(`main` HEAD는 `#131`까지 병합된 `e4426127`). 대조: `agentflow-desk/CLAUDE.md:1-3`(`@AGENTS.md`) + `AGENTS.md:1-19`는 단일 원본 | 외부 AI LABS 실험 수치(U5)는 미확인이지만, **자사 `agentFlow` 저장소 자체에서 멀티 에이전트(Codex/Gemini/Claude) 모순 지시 결함을 직접 실측 확인** → **채택 #1 (B)** |
| C11 | 과거 인계·아카이브 디렉터리가 저장소 검색에 무방비 노출되어 주제 관련 방해 요소(distractors)로 유입된다 (Context Rot L127-143, L216-240; HTML #2) | **미충족 실증 공백 (자사 `agentFlow` 실측 확인)** | `agentFlow/docs/handoff/` **112파일·4.9MB**, `agentFlow/references/v1@b421c977/` **366파일·6.4MB**(중첩 `AGENTS.md` 8KB 포함) — `.ignore` 파일 부재. 반면 `agentflow-desk/design/SPEC/notes/`는 8파일·332KB 활성 설계 노트 | 자사 `agentFlow`에 11.3MB·478파일 과거 아카이브가 기본 `rg` 검색에 노출됨(실제 본 감사 TODO `rg`의 과반이 아카이브 노이즈) → 프로바이더 독립 `.ignore`(**채택 #2 / B**, 회귀 원장 예외). `design/SPEC/notes/` 숨김은 기각 |
| C12 | Claude Code `.claude/settings.json` `PreToolUse` 훅(`guard-archive.mjs`)으로 아카이브 읽기를 하드 차단하거나 Claude 전용 `/sweep` 스킬을 도입한다 (HTML #2) | **의도적 동결·기각 (하드 기각)** | **사용자 멀티 에이전트 제약(Board #33)**: Codex·Gemini CLI 우회; `agentFlow/AGENTS.md:40` & `crates/af-boundary/src/lib.rs:33-34` (`PRE_BLOCK_RULES` 2개 고정, 제3 규칙 금지); `agentFlow/AGENTS.md:50` & `hook.rs:5-6` (host 종류·hook 유무에 따른 경계 분기 금지); `agentFlow/AGENTS.md:23` (`references/v1@b421c977/regression-ledger/`는 오히려 필수 읽기 대상) | 멀티 에이전트 하드 필터 + `AGENTS.md:40,50` + 임의 대상 레포 경로 비일반성 — **하드 기각** |
| C13 | 매 턴 프롬프트 주입(`UserPromptSubmit`) 또는 `render.rs` 시스템 규칙에 "기존 TODO/구식 문서를 무시하라"는 프롬프트 규칙을 추가한다 (HTML #2) | **의도적 동결·기각** | `agentFlow/crates/af-cli/src/hook.rs:1594-1606` (`prompt-context`는 Claude 전용 `host != Host::Claude` + 기본 비활성 opt-in); `docs/references/thinkrail-7c9150c.md:48` (매 프롬프트 주입 철회 근거); `crates/af-core/src/render.rs:44,229,326` (P1 변경 시 `RENDER_FORMAT`·`prompt_protocol_digest` 변경 = treatment 변경); `self-improving-loop-final-design.md:285` (`R1` 기각: `A1 − A2 = −0.103`, 95% CI `[−0.167, −0.046]`, n=29) | 사전등록 실측 없는 프롬프트 개입은 `R1`에서 오히려 성능 하락(`-0.103`)이 증명됨 + prefix 캐시/treatment 무효화 + `prompt-context`는 Claude 전용 — 기각 |

---

## 2. 감사 2 — 주의 분산 표면 감사 (자사 저장소 + 임의 대상 레포 런타임)

### 2.1 자사 저장소(`agentFlow`, `agentflow-desk`) 실측 감사

#### (1) `TODO|FIXME|HACK|XXX` 라인 수준 전수 분포

`rg -n "\b(TODO|FIXME|HACK|XXX)\b"` 및 대소문자 무시 `rg -in "\b(todo|fixme|hack|xxx)\b"`(`.git/`, `target/`, `node_modules/` 제외) 전수 실행 결과:

| 저장소 / 구역 | 매치 건수 | 직접 근거 (`파일:줄번호`) | 성격 분류 |
|---|---|---|---|
| `agentFlow/crates/` (프로덕션 코드) | **0건** (식별자 3줄 제외) | `crates/af-cli/src/start.rs:958,959,971` (Rust 로컬 큐 변수 `let mut todo: Vec<&str>` — 주석 아님); `crates/af-boundary/src/comment.rs:134` (탐지 키워드 상수 `TODO_WORDS`) | 실제 인라인 TODO **0건** |
| `agentFlow/crates/` (단위 테스트) | 3건 | `crates/af-boundary/src/comment.rs:959,979,986` (`"// TODO: avoid"` 등 `comment-checker` 픽스처) | 테스트 픽스처 |
| `agentFlow/tests/` | 3건 | `tests/test_hooks.py:1140,1148,1163` (`comment-checker` 회귀 시험 픽스처) | 테스트 픽스처 |
| `agentFlow/evals/` | 3건 | `evals/skills/corpus/dev/s2-feature-flags/skill/reference/style-guide.md:124`, `s2-md-table/.../style-guide.md:152`, `s2-problem-status/.../review-checklist.md:79` | 평가 코퍼스 스타일 규칙 |
| `agentFlow/docs/design/`, `docs/references/` | 2건 | `docs/design/agent-flow-v2-design.md:2309` (저가치 주석 규칙 명세), `docs/references/thinkrail-7c9150c.md:48` (`pi-todos/SPEC.md` 언급) | 설계/참고 문서 |
| `agentFlow/docs/handoff/` (아카이브) | 3건 | `docs/handoff/2026-11-04/evidence/reviews/fable-5.1-102-r1.md:25`, `evidence/research/deep-analogues.md:109`, `evidence/research/verify-g3.md:113` (OpenHands/Semgrep 외부 코드 TODO 인용) | **과거 인계 아카이브 노이즈** |
| `agentFlow/references/v1@b421c977/` (아카이브) | 9건 | `skills/agents-md-improver/references/quality-criteria.md:86`, `tests/test_runner_smoke.py:2977`, `tests/test_cli.py:5022,7771`, `skills/comment-authoring-discipline/SKILL.md:57`, `skills/security-audit/ATTACK-CLASSES.md:114`, `tests/test_comment_checker.py:98,118,512`, `skills/write-for-work/references/modes.md:87` | **구 v1 스냅샷 아카이브 노이즈** |
| `agentflow-desk/` 전체 | **0건** | 대소문자 무시 `rg -in` 결과 0건 (감사 규칙상 독립 분석 파일 제외) | 실제 인라인 TODO **0건** |

**핵심 진단**: Google 블로그(`/tmp/primary-agent-distraction.txt:30-41`)가 측정한 "오래된 프로덕션 `TODO(bug/...)` 주석 부채"는 자사 두 저장소 프로덕션 코드에 **정확히 0건**이다. 따라서 자사 레포에 TODO 클리너 에이전트를 붙일 대상 자체가 존재하지 않는다.

#### (2) `CLAUDE.md` / `AGENTS.md` 구식·모순 지시 감사 (실재 결함 확인!)

| 파일 | 현재 상태 (직접 확인) | 모순·위험 분석 |
|---|---|---|
| `agentFlow/AGENTS.md:3-16` | 최상단 제목 `## 사용자 중단 — 2026-11-05 KST` (`:3`), **"새로운 명시적 재개 요청 전에는 자동으로 개발·검증·배포를 재개하지 않는다. 아래 기존 개발 순서보다 이 중단 지시가 우선한다"** (`:7`), 기준 커밋 `62d3f0c2`·`미수용 N1 변경 4834974` (`:8`), 2026-11-05 정본 (`:12-16`) | **심각한 실시간 모순(멀티 에이전트 장애)**: `main` HEAD는 이미 `#108(N1)–#131` 및 `4b5dd28a`(managed worker CLI)까지 병합된 `e4426127`인데, `AGENTS.md`에는 2026-11-08 재개 갱신이 **전혀 반영되지 않았다**. **Codex, Gemini CLI 및 `AGENTS.md`를 읽는 모든 비-Claude 에이전트**는 최상단 중단 명령을 현재 유효 지시로 오인해 작업을 거부하거나 잘못된 `62d3f0c2` 기준선을 전제한다 |
| `agentFlow/CLAUDE.md:3-18` | `:3`에서 `현재 상태(2026-11-08): 개발 재개`, `#108(N1)–#119` 병합을 선언하면서도, `:5-18`에 `2026-11-05` 중단 문단("먼저 `AGENTS.md`와 `docs/handoff/2026-11-05-user-stop/CLAUDE_HANDOFF.md`를 읽는다", "현재 상태는 사용자 요청으로 중단이다", `62d3f0c2`, `미수용 N1: 4834974`, `managed CLI·stop·collection 연결은 별도 미완료다`)이 그대로 잔존 | 같은 파일 내부 모순(L3 재개 vs L11 중단) + L7이 가리키는 `AGENTS.md:7`과 `CLAUDE_HANDOFF.md:5`("지금은 중단 상태이며 이 문서는 실행 지시가 아니다")가 모두 중단을 재선언하는 **연쇄 주의 분산 함정**. 또한 `CLAUDE.md`와 `AGENTS.md` 이중 관리로 인해 프로바이더별 지시 불일치가 발생 |
| `agentFlow/references/v1@b421c977/AGENTS.md` | 루트 외부 하위 디렉터리에 구 v1 `AGENTS.md`(8.0KB) 잔존 | 디렉터리 탐색형 에이전트나 `rg`/`glob`이 루트 외 `AGENTS.md`를 수집할 경우 v1 규칙 혼입 가능 |
| `agentflow-desk/CLAUDE.md:1-3`, `AGENTS.md:1-19` | `CLAUDE.md` = `@AGENTS.md` 1줄 포인터, `AGENTS.md` = 19줄 단일 정본 | 모순 **0건**. 프로바이더 독립(`AGENTS.md` 단일 원본 + 얇은 포인터)의 모범 구조이며 `agentFlow/tests/test_install.py:1360`과도 일치 |

#### (3) 미격리 아카이브성 디렉터리 실측

| 경로 | 파일 수 | 용량 | `.gitignore` / `.ignore` 여부 | 진단 |
|---|---|---|---|---|
| `agentFlow/docs/handoff/` (`2026-11-04` 284KB + `2026-11-05-user-stop` 4.6MB) | **112** | **4.9 MB** | `.gitignore` 미포함 / `.ignore` **없음** | 2026-11-05 중단 인계, `N1_UNMERGED_4834974.patch`, `consolidation-history/raw/*.json`, 과거 리뷰가 기본 `rg` 검색에 전량 노출됨 |
| `agentFlow/references/v1@b421c977/` (`tests/` 3.6MB, `skills/` 1.5MB, `regression-ledger/` 664KB, `profiles/` 132KB, `workflows/` 108KB, `maintainer/` 92KB, `hooks/` 68KB, `AGENTS.md` 8KB 등) | **366** | **6.4 MB** | `.gitignore` 미포함 / `.ignore` **없음** | `AGENTS.md:24`가 "import·실행·수정하지 않는다"고 금지한 v1 코드·시험·스킬·`AGENTS.md`가 기본 `rg` 검색을 오염시킴. 단 `AGENTS.md:23`이 요구하는 `README.md`(4KB)와 `regression-ledger/`(664KB)는 검색 가능 상태를 유지해야 함 |
| `agentflow-desk/design/SPEC/notes/` | **8** | **332 KB** | `.gitignore` 없음 / `.ignore` **없음** | `self-improving-loop-final-design.md`, `codeden-upstream-issues-guard.md`, `M0-day1.md`, `software-factory-analysis.md` 등 활성 설계 문서가 포함됨. 소규모(332KB)이므로 `.ignore`로 숨기면 오히려 활성 근거 누락 위험 — 숨김 **기각** |

---

### 2.2 임의 사용자 대상 레포 런타임(`af scope exec`) — 읽기/컨텍스트 유입 경계 분석

`agentflow-desk`는 자사 저장소만이 아니라 **임의의 사용자 저장소**(오래된 `TODO(bug/...)`, 구식 `CLAUDE.md`/`AGENTS.md`, `archive/`·`legacy/` 폴더가 가득한 레포)에서 `af scope exec`로 워커(Claude Code, Codex, Gemini CLI 등)를 실행한다. 이 지점의 현행 방어선과 비차단 표면을 코드에서 직접 확인했다.

#### (1) 현행 방어 계층의 정확한 범위(쓰기·비밀·수명 vs 읽기)

| 계층 | 실제 동작 (직접 근거) | 대상 레포 내부 파일 **읽기** 차단 여부 |
|---|---|---|
| M0 `af scope exec` 워커 Landlock (`CgroupWriteBlock`) | `feat/afdesk-m0-integrated:crates/af-sandbox/src/landlock.rs:811-907` (`AccessFs::from_write(ABI::V3)` 쓰기 계열만 처리하여 모든 `cgroup2` 마운트 쓰기 거부) + `:579-732` (`seccomp`로 `SYS_clone3 → ENOSYS`); `CONTRACTS.md:422` | **차단 안 함** (의도된 설계: `DESIGN.md:1219` "실행 범위(cgroup)는 격리가 아니다. 프로세스의 수명을 다루는 장치다") |
| `af-sandbox` 프로파일 (`verify`, `reviewer`, `managed_worker`) | `crates/af-sandbox/src/profile.rs:4-6` ("a rule cannot carve a denial out of an allowed subtree"), `:218-455` (`checkout` 루트 전체에 `Access::Read` 또는 `Access::ReadWrite` 부여) | **차단 안 함** (체크아웃 하위 특정 폴더만 Landlock 읽기 제외 불가) |
| `af-sandbox/src/protect.rs` | 호스트 설정 디렉터리(`.claude`, `.codex` 등) 및 제어기 루트 **쓰기** 보호 | **차단 안 함** (쓰기·비밀 방어) |
| `af hook guard-host-worktree` | `crates/af-cli/src/hook.rs:324-419`, `crates/af-boundary/src/lib.rs:33-34` (`PRE_BLOCK_RULES = ["destructive_command_reach", "protected_path_literal"]` — 쓰기/파괴 명령만 차단; 읽기·테스트는 허용 `hook.rs:318`) | **차단 안 함** (쓰기 경계 2규칙 고정) |
| `af-evidence/src/write_scope.rs` | `crates/af-evidence/src/write_scope.rs:4-5`, `crates/af-core/src/next.rs:1831` (`plan.write_scope` 밖 변경 경로를 사후 diff로 기록하되 Stage 1 `enforcement: none`, `warn` 전용) | **차단 안 함** (사후 diff 경고만 기록; `done_step` 비차단) |
| `af-core/src/budget.rs` | `crates/af-core/src/budget.rs:65-112`, 특히 **`:83-85` (`if call.kind == CostKind::Host { continue; }`)** | **주의점 실측**: 제어기 `budget::admission`은 제어기가 직접 spawn한 호출(리뷰어·managed worker)의 USD 상한만 검사하며 **호스트 세션 워커의 토큰/스텝 소모(`CostKind::Host`)는 의도적으로 제어기 예산 차감에서 제외**됨(`budget.rs:66`, `AGENTS.md:54`) |

#### (2) 실제 구조적 공백 여부 및 대응 기각 판단

1. **안전/정직성 경계(`A`/`J`) 관점 — 공백 없음**:
   임의 대상 레포에서 워커가 구식 `TODO(bug/...)`나 `archive/` 문서에 낚여 범위 밖 코드를 고치더라도(`Eager Agent`), 워커는 `run.done`을 위조할 수 없다(`R-1`, `DESIGN.md:384`). 모든 변경은 `base..sha` 전체 diff에 남고, 격리된 `af verify` + 독립 리뷰어 2인(`af-review`, `min_approvals >= 2`, `graph.rs:1388-1404`) + `evidence.integrity.flags.write_scope_violation` 경고를 통과해야 `done_step`에 도달한다(`next.rs:1758-1892`). 또한 `budget.rs:83-85` 밖의 호스트 워커라도 M2 대기/턴 기한(30분) 및 `fuel_bound`(110)와 사용자의 즉시 `af abort`로 상한이 묶인다.
2. **효율/비용 경계(`B`) 관점 — 이론적 노출은 존재하나, 현시점 런타임 개입은 모두 기각**:
   워커가 임의 대상 레포의 낡은 `TODO`·`CLAUDE.md`·`archive/`를 읽고 턴 내부에서 스텝·토큰·대기 시간을 소모할 가능성(Google 블로그 `+70% / +77% / +105%`, `CostKind::Host` 미차감)은 구조적으로 존재한다. 그럼에도 **M0–M6에서 런타임 방어 기계를 추가하지 않는 직접 근거**는 네 가지다:
   - **(a) `render()` 2-layer prefix cache 불변성 및 `R1` 실증 교훈**: `render.rs:16-18, 44, 229, 326`은 안정 prefix(P1–P4)의 크로스-시도/크로스-런 바이트 동일성으로 프롬프트 캐시를 보장하며, P1 규칙 문구 변경은 `RENDER_FORMAT`과 `prompt_protocol_digest`를 바꾸는 **treatment 변경**이다. 또한 `self-improving-loop-final-design.md:285`에서 직관적으로 유익해 보였던 `R1` 개입이 실제 측정에서 **`A1 − A2 = −0.103` (95% CI `[−0.167, −0.046]`, n=29)**로 성능을 하락시킨 전례가 있다. 동적 대상 레포 목록을 P1–P4에 넣으면 캐시가 깨지고, S1–S5에 넣으면 `render_overflow`(`next.rs:1093`) 위험만 키운다.
   - **(b) 멀티 에이전트 하드 제약(Board #33) 및 `AGENTS.md:40,50` 위반**: Claude 전용 `PreToolUse` 읽기 차단 훅(`guard-archive.mjs`)이나 `prompt-context`(`hook.rs:1601` `host != Host::Claude`)는 Codex·Gemini CLI에서 작동하지 않으며, `PRE_BLOCK_RULES` 2개 초과 금지(`af-boundary/src/lib.rs:33-34`) 및 호스트 독립 판정 원칙(`AGENTS.md:50`)을 정면 위반한다.
   - **(c) 임의 대상 레포 경로의 비일반성**: 사용자 저장소마다 `archive/`, `legacy/`, `references/`의 의미가 다르다(당장 `agentFlow` 자신도 `references/v1@b421c977/regression-ledger/` 읽기를 필수 규칙으로 둔다, `AGENTS.md:23`). 커널 Landlock이나 훅이 임의 경로 이름을 추측해 읽기를 차단하면 정상 작업을 깬다.
   - **(d) 측정 부재(원칙 6, `DESIGN.md:1272, 1516`)**: `agentFlow` 대상 레포 실행에서 주의 분산으로 인한 실제 실패·토큰 낭비 빈도는 아직 0건 측정 상태다. 재평가 조건은 M7 `af metrics`(`DESIGN.md:1185`)가 **이미 원장에 기록되는** `evidence.integrity.flags.write_scope_violation` + `cost.call` + `rework`를 집계해 실측 근거가 나타날 때로 한정한다.

---

## 3. 감사 3 — 엔티티-관계 홉(Hop) 반증 감사 (Data Graph / GraphRAG 필요성 검증)

`CONTRACTS.md`(§1–§25) 및 `M0.md`–`M6.md`에 정의된 **모든 데이터 조회 연산**을 전수 열거하고, 최대 관계 홉 수와 SQLite/원장 직독 가능 여부를 검증했다.

| # | 조회 대상 (화면·CLI·역할 세션) | 탐색 경로 (엔티티 그래프) | 최대 관계 홉 수 | 저장 위치 / 원본 | SQLite·원장 직독 가능 여부 | 직접 근거 |
|---|---|---|---|---|---|---|
| 1 | 단일 run 상태·다음 단계 (`af status --run`, `next()`) | `run -> ledger.jsonl` (단일 파일 순차 fold) | **0홉** | `<common>/agent-flow/runs/<run>/ledger.jsonl` | **예** (원장 직독 `af_core::read` + `next()`) | `agentFlow:AGENTS.md:28`, `CONTRACTS.md:50-75` |
| 2 | run 완료 증거 카드 (`af status --summary`) | `run -> ledger.jsonl` (`evidence.verify[]`, `review`, `sha`) | **0홉** | 같은 원장 파일 | **예** (원장 직독) | `DESIGN.md:1179`, `M0.md:418` |
| 3 | task·attempt 실행 게이트 (`af scope exec`) | `run -> ledger.jsonl` (최신 `attempt.reserved`, `desired`) + `abort.intent` stat + `scope/<leaf>.json` | **1홉** | run 원장 + run 디렉터리 파일 | **예** (원장+파일 직독, lock 아래) | `CONTRACTS.md:360-371` |
| 4 | 단일 저장소 보드 (`af status --board`) | `repo -> control.jsonl (requests, pr.opened, hold)` + `runs/*/ledger.jsonl` + `scope` cgroup 파일 | **1홉** (`origin -> run`, `request_id -> run`) | `control.jsonl` + `runs/` + cgroupfs | **예** (`af`가 1회 스캔으로 JSON 1객체 산출) | `CONTRACTS.md:910-954`, `M0.md:409-422` |
| 5 | `card_state` 12상태 계산 | `run`의 `desired`, `intent_pending`, `ledger` 상태, `control.jsonl`의 `pr.opened`/`merged` | **1홉** (순수 결정표, 시계 미사용) | `af` 메모리 계산 (`board.rs`) | **예** (순수 함수) | `CONTRACTS.md:§8`, `M0.md:411-412` |
| 6 | 다중 프로젝트 전체 보드 (`af status --all --board`) | `projects.json -> repo[] -> (control.jsonl + runs/*)` | **2홉** (`project -> origin/run -> prs/leaves`) | `<state>/projects.json` + 각 저장소 원장 | **예** (투영 DB 4테이블 `projects`/`runs`/`cards`/`meta`로 캐시) | `CONTRACTS.md:960-965`, `M1.md:C4` |
| 7 | 데스크톱 칸반·런 패널 (`projection.db`) | `SELECT * FROM cards WHERE project = ?` / `runs` PK 조회 | **1홉** (`project -> cards/runs`) | `<home>/projection.db` (폐기·재생성 가능한 캐시) | **예** (단순 SQL PK/인덱스 조회) | `CONTRACTS.md:960-965`, `DESIGN.md:1310` |
| 8 | INBOX 항목 생성 (`NEEDS_YOU`/`BLOCKED`/`READY_TO_MERGE`/`ABORTING`) | `cards` 투영 행에서 조건 필터 + `actions[].argv` 직독 | **1홉** (`card -> actions[]`) | 투영 DB 계산 (서버 DB 행 없음) | **예** (SQL 필터) | `M1.md:305`, `CONTRACTS.md:920-937` |
| 9 | 승인·결정·spec 실행 (`act`) | `runs(project, run) -> row_json.actions[idx].argv` | **1홉** | `projection.db` (`runs` 테이블) | **예** (PK 1건 조회) | `M1.md:222`, `CONTRACTS.md:937` |
| 10 | PM 프로젝트 요약 (`project_summary`) | `project -> cards[]` (안정 필드만 직렬화) | **1홉** | `projection.db` (`cards` 테이블) | **예** (단일 테이블 조회) | `CONTRACTS.md:954`, `M2.md:141`, `DESIGN.md:1273` |
| 11 | Orchestrator 다중 프로젝트 요약 | `global -> projects[] -> cards[]` (프로젝트 간 카드 의존성 **금지**) | **2홉** (고정 3단 트리: Global → Project → Card) | `projection.db` (`projects`, `cards`) | **예** (2테이블 단순 JOIN/그룹핑) | `M3.md:22` ("프로젝트 사이의 의존 넣지 않음"), `M3.md:82-84` |
| 12 | 대기열·동시 실행 상한 (`max_live_runs`)·프리셋 | `project -> control.jsonl (requests[], hold)` + live `runs` 카운트 | **1홉** | `control.jsonl` + `runs/` | **예** (단순 집계) | `M2.md:K14, C17`, `DESIGN.md:449` |
| 13 | 작업 간 파일 겹침(conflict) 경고 (M2 C17) | 같은 프로젝트의 live `runs[]` 각각의 `plan.write_scope` 또는 `git diff --name-only` 집합 교차 | **1홉** (프로젝트 내 live run 쌍, 보통 ≤2개) | run 원장 / git worktree | **예** (메모리 집합 교차) | `DESIGN.md:1365` (`C17`) |
| 14 | GitHub PR 관측 및 `af merge` | `run -> control.jsonl (pr.opened)` ↔ `gh pr view` (기대 `sha` 대조) | **1홉** (`run -> pr_number/sha`) | `control.jsonl` + GitHub API 1건 조회 | **예** (1:1 키 조회) | `M0.md:418`, `M2.md:K22, C18` |

### 반증 결론

- **전체 조회 14종의 최대 관계 홉 수는 0–2홉**이며, 재귀 경로 탐색·가변 깊이 다중 홉 조인·이종 엔티티 네트워크 탐색이 필요한 연산은 **정확히 0건**이다.
- 유일하게 다중 홉 그래프 수요가 생길 수 있는 "프로젝트 간 카드 의존성(DAG)"은 `M3.md:22`에서 **명시적 제외("넣지 않는 것")**로 닫혀 있다.
- 심지어 2차 HTML #1 자체의 Skip 기준(`AI에서_그래프가_주목받는_이유_영상정리.html:367`: *"단순 SQL JOIN 몇 번으로 충분하고 스키마 재사용이 적을 때"*)에 비추어도 본 도메인은 명백한 **Skip 대상**이다.
- 따라서 BigQuery Graph, GQL, Property Graph, GraphRAG 도입은 단일 정적 바이너리 원칙(`agentFlow/AGENTS.md:59`), 단일 코어 SSOT(`agentflow-desk/AGENTS.md:6`), 4테이블 폐기 가능 투영 설계(`CONTRACTS.md:960-965`)를 모두 위반하는 순수 오버엔지니어링으로 **전면 기각**한다.

---

## 4. 감사 4 — 제어 경계 감사 (`Option A` 프롬프트 대기 vs `Option B` 코드 강제 전이)

HTML #1의 핵심 경고("LLM 프롬프트 지시에 승인 대기를 맡기는 Option A는 실패하므로 코드 레벨 전이인 Option B를 써야 한다")가 `af` 내부와 `af` 바깥 호스트(M1–M3)에 잔존하는지 실코드와 스펙 문구로 전수 검증했다.

### 4.1 계층별 제어 경계 감사표

| 계층 / 전이 지점 | 제어 방식 | 직접 근거 (`파일:줄번호`) | Option A 잔존 여부 |
|---|---|---|---|
| **`af` 코어 — Spec Delta / Blocking Decision 승인 대기** | **Option B (코드 강제)** | `agentFlow:crates/af-core/src/next.rs:656-716`: `pending` spec delta 또는 열린 blocking `UserDecision` 존재 시 `WaitOn::SpecDeltaPending` / `WaitOn::UserDecisionPending`으로 모든 run 전진 간선을 코드에서 보류(`withheld()`, `undecided()`, CI는 `Blocked::ApprovalUnavailable`). `:1412-1432`: 답변 이후 새 clean commit + `decisions::attested` 없으면 `WaitOn::HandoffPending` | **없음** |
| **`af` 코어 — 완료 전이 (`run.done`)** | **Option B (코드 강제)** | `agentFlow:crates/af-core/src/next.rs:1758-1892` (`done_step`): clean tree, 영향 스택 전체 `verify` green, 모든 spec criterion 영수증 또는 수동 `approval.spec_item`, 독립 리뷰어 ≥2 승인(`graph.rs:1388-1404`), integrity·최신 spec/plan rev·미결 delta/decision 0건을 Rust 코드로 강제. 자기 신고 완료 불가(`R-1`, `DESIGN.md:384`) | **없음** |
| **`af` 코어 — 워커의 자가 승인 차단** | **Option B (커널 cgroup + 코드 강제)** | `CONTRACTS.md:397-405` (`principal.rs`: 워커 잎 cgroup 소속은 환경 변수 조작과 무관하게 `Human` 주체 불가, `T19`), `CONTRACTS.md:937` (범위 안에서 부른 `af status --board`는 `actions: []` 빈 배열 반환 — 승인 토큰 미노출) | **없음** |
| **M1 Runner / `af scope exec` 실행 게이트** | **Option B (락+커널 강제)** | `CONTRACTS.md:360-371`: `run.lock` 아래에서 `desired == live` 및 `(task, attempt)`가 최신 `attempt.reserved`와 일치하고 `abort.intent` 부재 확인 후에만 승인 바이트 전송. `M1.md:295` (`approval is not skipped`: `NEEDS_YOU` run에 워커를 붙여도 승인 레코드 생성 불가) | **없음** |
| **M1 기존 라우트 / INBOX / 승인 `act`** | **Option B (HTTP 409 + verbatim argv)** | `M1.md:222-223` (`act`는 서버가 인자를 조립하지 않고 `actions[].argv` 그대로 호출, 항목 없으면 409 + lint 강제), `:353-365` (워크트리 아래 세션/PTY 409, `desired != live` 시 `messages`/`steer`/`compact`/`send-now` 409, `fork`/`handoff`/`review` 409, af 출처 INBOX `resolve`/`retry` 409) | **없음** |
| **M1 CodeDen 대화형 도구 승인(`ask_user`/tool approval)** | **Option B (호스트 기한 + INBOX)** | `M1.md:378` (`X22`: 응답 없는 도구 승인 질문은 턴 기한 30분/시험 5초 뒤 INBOX로 승격, 실패 오분류 없음), `DESIGN.md:1240` (CodeDen `answer_question`에서 approval 차단) | **없음** |
| **M2 PM 역할 세션** | **Option B (이중 코드 강제)** | (1) 셸 직접 `af` 호출: `CONTRACTS.md:881`, `M2.md:64-66` (`role-pm-*` cgroup에서는 `status`/`start` 외 전부 `forbidden_role`; 취소 origin 재시작은 `needs_human`). (2) 서버 MCP 호출: `CONTRACTS.md:899-908`, `M2.md:136-141` (`stop_session` 도구 삭제, 단일 진입점 `wakeRole(role, project, event)` + `provenance: user \| ledger`, `no-role-input-outside-wake` 린트, 비-`user` 턴 `start_session` → `needs_human`, 취소 origin → `needs_human`) | **없음** |
| **M3 Orchestrator 역할 세션** | **Option B (이중 코드 강제)** | `CONTRACTS.md:881` (`role-orchestrator-*` cgroup에서는 `status`만 허용, 그 외 `forbidden_role`), `M3.md:82-84` (도구 2개뿐, `message_pm`은 발신 턴 `provenance` 전파, `ledger` 턴 메시지로 PM이 워커 시작 불가, 3턴 상한 공유) | **없음** |

### 4.2 정밀 구분된 잔여 경계 3곳 (신규 Option B 설계 불필요 사유 포함)

1. **워커 단일 `agent_step` 내부 루프**: 워커가 `af continue`를 호출하기 전, 프로바이더 에이전트 루프 내부에서 어떤 파일을 읽고 어떤 보조 탐색을 할지는 프로바이더 LLM의 재량 영역이다. 그러나 이 영역의 이탈은 **효율(`B`) 손실**만 일으킬 뿐, `run.done`·승인·`verify`·리뷰·취소(`A`/`J`)를 우회할 수 없다(`DESIGN.md:436`).
2. **`write_scope_violation` warn 전용(`crates/af-evidence/src/write_scope.rs:4-5`, `next.rs:1831`)**: Stage 1에서 계획 범위 밖 수정은 `warn`으로만 기록된다. 그러나 해당 diff는 `verify` + 독립 리뷰어 2인이 전수 검토하며, 오탐률 실측 전 hard-block 승격은 정상 수정을 막을 위험이 있어 현행 보류가 타당하다.
3. **워커 범위 내부의 `af skill attach`/staging 쓰기 경로 (`DC-1`)**: M0 실코드에서 워커 범위 안 호출자가 `skills-staging.json`에 `"by":"worker"`로 쓸 수 있는 코드 경계 결함이 존재하나, 이는 이미 `design/SPEC/notes/self-improving-loop-final-design.md:41-42, 161-184, 344, 405`에서 최우선 `DC-1` + `gates_model.py` 전이 + `SC-1` 시험으로 명세·추적 중이다. 본 감사에서 중복 제안하지 않는다.

**감사 4 결론**: `af` 코어와 M1–M3 호스트 경계 모두 제어 전이가 이미 **Option B(코드·커널 강제)**로 닫혀 있다. 외부 자료를 근거로 새 상태 머신이나 제어 그래프 계층을 추가할 필요는 **0건**이다.

---

## 5. 채택 및 기각 항목 상세 명세

### 5.1 채택 항목 (`2건` — 자사 `agentFlow` 저장소 위생 한정; 제품 코어/계약 변경 `0건`)

---

#### [채택 1] `agentFlow` 루트 지침 단일 원본화 (`AGENTS.md` 모순 제거 + `CLAUDE.md` 얇은 포인터화)

- **적용 대상**: `agentFlow` 저장소 루트의 `AGENTS.md`, `CLAUDE.md` (단, 본 감사에서는 수정하지 않고 별도 문서 PR 범위로 명세).
- **사유**: `agentFlow/AGENTS.md:3-16`은 여전히 `2026-11-05` 중단 명령("아래 기존 개발 순서보다 이 중단 지시가 우선한다", `62d3f0c2`, `미수용 N1 4834974`)을 선언하고 있고, `agentFlow/CLAUDE.md:3`은 `2026-11-08` 개발 재개를 선언하면서 같은 파일 `:5-18`에 `2026-11-05` 중단 문단과 `CLAUDE_HANDOFF.md:5`(중단) 참조를 남겨 두었다(`main` HEAD `e4426127`은 `#124`–`#131` 및 `4b5dd28a`까지 병합 완료). 멀티 에이전트 환경(Board #33)에서 Codex·Gemini CLI는 `AGENTS.md`의 거짓 중단 명령에 즉시 걸리고, Claude Code는 `CLAUDE.md` 내부 모순에 걸린다. `agentflow-desk/CLAUDE.md:1-3`(`@AGENTS.md`) 및 `agentFlow/tests/test_install.py:1360`의 정본 패턴대로 `AGENTS.md` 단일 원본을 현행 `main` 기준으로 갱신(구 중단 문단 삭제, `INV-1`–`INV-9`·`하지 않을 것`·`측정`·`환경` 원문 보존)하고 `CLAUDE.md`는 `@AGENTS.md` 얇은 포인터(3줄)로 축소한다(향후 `GEMINI.md`가 필요해져도 동일 포인터 원칙 적용).
- **4대 필수 명세**:
  1. **`DESIGN.md §3.6` 부류**: **B (능력 보조 — 저장소 문맥 위생)**. 가르는 질문(`DESIGN.md:431`): 끄더라도 `run.done`·중단·원장·비밀 보증(`A`/`J`)이 깨지지 않고, 전 프로바이더의 세션 시작 오판·스텝 낭비만 줄인다.
  2. **`B` 제거 트리거 (`remove_when`, `B-off`)**: 본 조치의 본질은 새 비계 추가가 아니라 **유해 구식 문단 삭제**다. 남는 얇은 포인터 파일 `CLAUDE.md`(`@AGENTS.md`)의 `remove_when` = 지원하는 모든 프로바이더(Claude Code 포함)가 `CLAUDE.md` 없이 `AGENTS.md`를 네이티브 자동 로드할 때 `CLAUDE.md` 파일 삭제. `B-off` 기준 = `AGENTS.md`/`CLAUDE.md`가 없어도 `af` 런타임·설치·행렬(`M2-9`, `tests/test_install.py:466,1356`)은 100% 통과한다.
  3. **마일스톤 및 불변식 비충돌 증명**:
     - **배정 마일스톤**: **M0 병행 즉시 가능** (자사 저장소 문서 정리 PR 1건, 코드·`CONTRACTS.md`·`M0`–`M6` 스펙 변경 0).
     - `abort_model.py` / `gates_model.py`: 상태·전이·변이 접촉 0.
     - `render()` 2-layer prefix cache: `crates/af-core/src/render.rs` 미접촉(`RENDER_FORMAT = "two-layer/7"`, `prompt_protocol_digest` 바이트 불변).
     - `UD1` / `R-1` / `R1`: `af` 내부 그래프·완료 정의·사전등록 실험 원칙에 영향 0.
     - 프로바이더 독립(Board #33): `AGENTS.md` 단일 원본 + `@AGENTS.md` 포인터는 Claude Code, Codex, Gemini CLI 및 향후 에이전트 모두에 동등 적용.
  4. **자동 외부 검증 기준**:
     - `wc -l CLAUDE.md` ≤ 3 및 `rg -Fx "@AGENTS.md" CLAUDE.md` 매치 1건(독자 정책 문구 0).
     - `rg -n "사용자 중단 — 2026-11-05|62d3f0c2|미수용 N1" AGENTS.md CLAUDE.md` 결과 **0건**.
     - `rg -c "^- INV-[1-9] " AGENTS.md` == 9 (`INV-1`–`INV-9` 전항 보존 확인).
     - `sh tools/local-ci.sh rust pytest` 전량 통과(특히 `tests/test_install.py`의 `root_context_report` 케이스 포함).

---

#### [채택 2] `agentFlow` 루트 `.ignore`로 과거 아카이브(11.3MB·478파일) 기본 검색 노이즈 분리 (회귀 원장 예외 유지)

- **적용 대상**: `agentFlow` 저장소 루트에 `.ignore` 1파일 신규 추가(Git 추적 유지, 보안 경계 `A`/`J` 아님):
  ```gitignore
  docs/handoff/
  references/v1@b421c977/*
  !references/v1@b421c977/README.md
  !references/v1@b421c977/regression-ledger/
  ```
- **사유**: `agentFlow/docs/handoff/`(112파일·4.9MB)와 `agentFlow/references/v1@b421c977/`(366파일·6.4MB, 중첩 `AGENTS.md` 8KB·v1 테스트 3.6MB·v1 스킬 1.5MB 포함)가 `.ignore` 부재로 기본 `rg` 검색에 전량 노출된다. 실제 본 감사의 `TODO` 검색에서도 프로덕션 코드 0건 대비 아카이브에서만 12건의 노이즈가 유입되었고, Chroma Context Rot(`/tmp/primary-context-rot.txt:216-240`)은 주제 관련 방해 요소가 컨텍스트 길이에 비례해 성능을 저하시킨다는 점을 실증했다. `.ignore`는 `git` 추적·`git grep`·명시적 경로 읽기를 전혀 건드리지 않으면서, ripgrep 기반 검색 도구(Claude Code Grep, Codex `rg`, Gemini CLI `rg`/grep)에서 11.3MB 아카이브와 중첩 `v1/AGENTS.md`만 일관되게 제외한다. 동시에 `AGENTS.md:23`이 요구하는 회귀 원장(`README.md`, `regression-ledger/`)은 `!` 예외로 검색 가능 상태를 유지한다. (`agentFlow/tests/`·`tools/`가 `rg`로 해당 아카이브를 읽는 의존성 0건 직접 확인 완료.)
- **4대 필수 명세**:
  1. **`DESIGN.md §3.6` 부류**: **B (능력 보조 — 검색 노이즈 축소)**. 끄더라도(`.ignore` 삭제 시) `run.done`·중단·원장·비밀 보증(`A`/`J`)은 불변이며, `find`/`grep -r` 등은 무시하므로 보안·접근 경계로 절대 취급하지 않는다.
  2. **`B` 제거 트리거 (`remove_when`, `B-off`)**: `remove_when` = `docs/handoff/` 및 `references/v1@b421c977/`의 비-원장 스냅샷이 별도 git 태그·아카이브 브랜치로 이관되어 작업 트리에서 삭제될 때, 또는 M7 지표(`af metrics`)에서 `.ignore` 유무(`B-off`) 간 자사 레포 작업의 스텝·토큰·재작업 차이가 없고 유지 혼선만 발생할 때 `.ignore` 삭제. `B-off` 기준 = `.ignore` 삭제 상태에서도 `sh tools/local-ci.sh rust pytest` 및 M2-9 행렬 전량 통과.
  3. **마일스톤 및 불변식 비충돌 증명**:
     - **배정 마일스톤**: **M0 병행 즉시 가능** (`agentFlow` 루트 `.ignore` 1파일, 코드·`CONTRACTS.md`·`M0`–`M6` 스펙 변경 0).
     - `abort_model.py` / `gates_model.py`: 접촉 0.
     - `render()` 2-layer prefix cache: `crates/af-core/src/render.rs` 미접촉(바이트 불변).
     - `UD1` / `R-1` / `R1`: 영향 0. `AGENTS.md:23` 회귀 원장 대조 의무와 비충돌(`!` 예외로 검증).
     - 프로바이더 독립(Board #33): Claude 전용 훅이 아니라 표준 ripgrep `.ignore` 파일.
  4. **자동 외부 검증 기준**:
     - `rg --files | rg "^(docs/handoff/|references/v1@b421c977/(AGENTS\.md|tests/|skills/|hooks/|profiles/|workflows/))"` 결과 **0건**.
     - `rg --files references/v1@b421c977` 결과에 `references/v1@b421c977/README.md`, `references/v1@b421c977/regression-ledger/ledger.md`, `references/v1@b421c977/regression-ledger/guards-index.md` 포함 확인.
     - `git ls-files docs/handoff references/v1@b421c977 | wc -l` 값이 추가 전후 동일(git 추적 영향 0).
     - `sh tools/local-ci.sh rust pytest` 전량 통과.

---

### 5.2 기각 항목 (`11건`)

| # | 기각 항목 | 분류 | 기각 사유 | 직접 근거 (`파일:줄번호`, SHA, 원문 수치) | 재평가 조건 |
|---|---|---|---|---|---|
| R1 | 외부 Workflow Graph 프레임워크(Google ADK 등) 신규 도입 | 이미 충족 / 의도적 동결 | `af-core`가 이미 15종 닫힌 노드·Tarjan SCC·지배자 분석·구조 `fuel_bound`·다이제스트 고정 그래프를 보유. 내부 다중 분기(`parallel@1`/`orchestrate@1`)는 `UD1`으로 동결 | `agentFlow@e4426127:crates/af-core/src/graph.rs:48-64,889-934,1091-1501,1787`; `DESIGN.md:200` (`UD1`) | 없음 (`UD1` 유지) |
| R2 | Data Graph / BigQuery Graph / GQL / GraphRAG / 코어 메모리 엔진 도입 | 도메인 불일치 / 의도적 기각 | 감사 3에서 전체 14종 데이터 조회가 최대 0–2홉임이 반증됨. 프로젝트 간 카드 의존성 금지, 메모리 엔진·자동 리콜 금지, 단일 정적 musl 바이너리 원칙 위반 | `CONTRACTS.md:960-965`; `M3.md:22`; `agentFlow/AGENTS.md:46,59`; `DESIGN.md:224` (`T9`); `HTML #1:367` | M7 이후 사용자가 다중 프로젝트 교차 의존 DAG를 명시 요청할 때만 재검토 |
| R3 | Option B 제어 경계 신규 계층 도입 | 이미 충족 | 감사 4에서 `af` 코어(`next.rs`, `principal.rs`, `actions[]`)와 M1–M3 호스트(`scope exec`, 409 라우트, `role-*` cgroup, `wakeRole(provenance)`) 모두 이미 코드 강제 완료. `DC-1`은 기존 문서에서 추적 중 | `next.rs:656-716,1758-1892`; `CONTRACTS.md:360-371,881,899-908,937`; `M1.md:222,295,351-365`; `M2.md:64-66,136-141`; `M3.md:82-84`; `self-improving-loop-final-design.md:41-42,344` | `DC-1`은 기존 설계 변경 이슈로 별도 처리 |
| R4 | Claude 전용 `PreToolUse` 읽기 차단 훅(`guard-archive.mjs`) | 하드 기각 (멀티 에이전트 + 원칙 위반) | Codex·Gemini CLI 우회(Board #33 하드 기각), 사전 차단 규칙 2개 고정 위반, 호스트 독립 경계 원칙 위반, 임의 대상 레포 경로 비일반성, AI LABS 원문 미확인 | Board #33; `agentFlow/AGENTS.md:40,50`; `crates/af-boundary/src/lib.rs:33-34`; `crates/af-cli/src/hook.rs:5-6`; `§0.2 U5-U6` | 없음 (영구 기각) |
| R5 | Claude 전용 `/sweep` 문서 감사 스킬 + `sweep-verifier` 도입 | 하드 기각 (멀티 에이전트 + 미확인) | Claude 전용 스킬은 타 프로바이더에 강제 불가(Board #33). 62개 주장 검증 데모는 2차 HTML 요약뿐이며 원문 미확인. 자사 레포 모순은 [채택 1] 단일 원본화로 원천 해소 | Board #33; `§0.2 U5-U6`; `agentFlow/CLAUDE.md:3-18`, `AGENTS.md:3-16` | 없음 |
| R6 | `render.rs` P1에 "기존 TODO/구식 문서를 무시하라" 프롬프트 문구 추가 | 의도적 기각 (캐시·treatment·실증 부재) | P1 변경 시 `RENDER_FORMAT = "two-layer/7"`과 `prompt_protocol_digest` 변경(treatment 무효화). 동적 경고는 prefix 캐시 파괴·`render_overflow` 위험. 직관적 프롬프트 개입 `R1`이 `-0.103` 성능 하락을 기록한 선례 존재 | `crates/af-core/src/render.rs:16-18,44,229,326`; `next.rs:1093`; `self-improving-loop-final-design.md:285` (`R1`: `A1 − A2 = −0.103`, 95% CI `[−0.167, −0.046]`, n=29); `agentFlow/AGENTS.md:55` | M7 실측에서 주의 분산 실패가 정량 입증된 뒤 사전등록 양측 가설(`U:D4`) 평가 통과 시만 검토 |
| R7 | `prompt-context`(`UserPromptSubmit` 훅) 기본 활성화 | 의도적 기각 (하드 기각) | 이미 기본 미채택(opt-in)으로 동결됐으며 코드가 `host != Host::Claude`를 강제해 멀티 에이전트 하드 제약(Board #33) 위반 | `crates/af-cli/src/hook.rs:1594-1606`; `docs/references/thinkrail-7c9150c.md:48`; Board #33 | 없음 |
| R8 | `af-sandbox` Landlock으로 임의 대상 레포 하위 디렉터리 읽기 차단 | 기술·도메인 부적합 | Landlock은 허용된 `checkout` 하위에서 특정 경로 읽기만 도려낼 수 없으며, M0 `CgroupWriteBlock`은 의도적으로 `AccessFs::from_write(ABI::V3)`만 다룸. 임의 레포의 아카이브 경로명 비일반성 | `crates/af-sandbox/src/profile.rs:4-6,218-455`; `feat/afdesk-m0-integrated@b40fe584:crates/af-sandbox/src/landlock.rs:899-907`; `CONTRACTS.md:422`; `DESIGN.md:1219` | 없음 |
| R9 | Google식 주기적 백그라운드 TODO 자동 삭제 클리너 에이전트 | 도메인 불일치 / 원칙 위반 | 자사 두 저장소 프로덕션 TODO **0건**. 임의 사용자 레포 자동 수정은 사용자 요청 없는 워커 시작 금지(`T15`) 및 유료 모델 호출 금지·비요청 리팩터 금지 위반 | 감사 2.1 전수 `rg` 결과(0건); `/tmp/primary-agent-distraction.txt:52`; `DESIGN.md:230` (`T15`); `agentflow-desk/AGENTS.md:16`; `agentFlow/AGENTS.md:21` | 없음 |
| R10 | `write_scope_violation` 즉시 hard-block 승격 또는 `comment.rs` `.rs`/소유자 TODO 규칙 확장 | 의도적 보류 / 프로바이더 편차 | `write_scope_violation`은 에이전트 작성 `plan` 기준이라 오탐률 미측정 상태의 Stage 1 `warn` 유지가 타당. `comment-checker`는 `Generic`/Gemini CLI 미적용 훅(`B`)이며 `TODO(alice)` 허용이 회귀 테스트로 고정됨 | `crates/af-evidence/src/write_scope.rs:4-5`; `next.rs:1831`; `crates/af-cli/src/hook.rs:1547-1552`; `crates/af-boundary/src/comment.rs:44-46,523-528,979` | M7 `af metrics`에서 `write_scope_violation`의 실제 오탐률·범위 이탈 상관관계 측정 후 재검토 |
| R11 | `agentflow-desk/design/SPEC/notes/` `.ignore` 숨김 및 M7 신규 주의분산 원장 스키마 추가 | 오버엔지니어링 / 과잉 은닉 | `design/SPEC/notes/`는 8파일·332KB 소규모이며 `self-improving-loop-final-design.md`·`M0-day1.md` 등 활성 설계 문서 포함(숨기면 근거 유실). 주의 분산 관측은 기존 원장의 `write_scope_violation` + `cost.call` + `rework`를 M7 `af metrics`에서 집계하면 충분하며 새 측정 계획 금지(`R15`) | 감사 2.1 실측(8파일·332KB); `DESIGN.md:1185` (`#151 F3 af metrics`), `:1516` (`R15`); `write_scope.rs:1-5`; `budget.rs:33-112` | `design/SPEC/notes/`에 폐기 초안이 누적될 경우에만 별도 `notes/archive/` 분리 여부 검토 |

---

## 6. 최종 결론 요약표

> **채택 `2건` (제품 코어·`CONTRACTS.md`·`M0`–`M6` 변경 `0건` / 자사 `agentFlow` 저장소 위생 `2건`), 기각 `11건`, 미확인 추론 제외 `9건`**

| 구분 | 항목 | 1줄 사유 | 직접 근거 (`파일경로:줄번호`, SHA, 원문 수치) |
|---|---|---|---|
| **채택 1 (B · M0 병행)** | `agentFlow` 루트 `AGENTS.md` 단일 원본화 + `CLAUDE.md` `@AGENTS.md` 포인터화 | `AGENTS.md`의 2026-11-05 중단 명령과 `CLAUDE.md`의 2026-11-08 재개·중단 혼재가 Claude/Codex/Gemini 간 실시간 모순을 일으키므로 프로바이더 독립 단일 원본으로 해소 | `agentFlow@e4426127:AGENTS.md:3-16`, `CLAUDE.md:3-18`, `docs/handoff/2026-11-05-user-stop/CLAUDE_HANDOFF.md:5`; 대조 `agentflow-desk@0aff6a7b:CLAUDE.md:1-3`, `agentFlow:tests/test_install.py:1360` |
| **채택 2 (B · M0 병행)** | `agentFlow/.ignore`로 `docs/handoff/`·비원장 `references/v1@b421c977/` 검색 노이즈 분리 | 478파일·11.3MB 과거 인계·v1 스냅샷(중첩 `AGENTS.md` 포함)의 기본 `rg` 오염을 Git·명시 읽기·회귀 원장 영향 없이 프로바이더 독립적으로 제거(보안 경계 `A`/`J` 아님) | 감사 2.1 실측(`docs/handoff/` 112파일·4.9MB, `references/v1@b421c977/` 366파일·6.4MB, `.ignore` 부재); `agentFlow/AGENTS.md:23-24`; `/tmp/primary-context-rot.txt:216-240` |
| **기각 1** | 외부 Workflow Graph 프레임워크(ADK 등) 도입 | `af-core`에 이미 정적 검증·다이제스트 고정 결정적 그래프 엔진 존재, 내부 다중 분기는 `UD1` 동결 | `agentFlow:crates/af-core/src/graph.rs:48-64,889-934,1091-1501,1787`; `DESIGN.md:200` |
| **기각 2** | Data Graph / BigQuery Graph / GQL / GraphRAG / 메모리 엔진 | 전체 14종 조회가 최대 0–2홉으로 반증됨; 프로젝트 간 의존·메모리 엔진 금지 및 단일 musl 바이너리 원칙 위반 | `CONTRACTS.md:960-965`; `M3.md:22`; `agentFlow/AGENTS.md:46,59`; `DESIGN.md:224` (`T9`) |
| **기각 3** | Option B 제어 경계 신규 계층 추가 | `af` 코어와 M1–M3 호스트 전이가 이미 코드·커널 강제 완료(`DC-1`은 기존 설계서에서 추적 중) | `next.rs:656-716,1758-1892`; `CONTRACTS.md:360-371,881,899-908,937`; `M1.md:222,295,351-365`; `M2.md:64-66,136-141`; `M3.md:82-84`; `self-improving-loop-final-design.md:41-42,344` |
| **기각 4 (하드 기각)** | Claude 전용 `PreToolUse` 읽기 차단 훅(`guard-archive.mjs`) | Codex·Gemini CLI 우회(멀티 에이전트 제약 위반), 사전 차단 2규칙 고정·호스트 독립 경계 위반, 원문 미확인 | Board #33; `agentFlow/AGENTS.md:40,50`; `crates/af-boundary/src/lib.rs:33-34`; `hook.rs:5-6` |
| **기각 5 (하드 기각)** | Claude 전용 `/sweep` 스킬 + `sweep-verifier` | Claude 전용으로 타 프로바이더 미강제, 62개 주장 데모 원문 미확인, 자사 모순은 [채택 1]로 원천 제거 | Board #33; `§0.2 U5-U6`; `agentFlow/AGENTS.md:3-16` |
| **기각 6** | `render.rs` P1 주의분산 방지 프롬프트 문구 추가 | `RENDER_FORMAT`·`prompt_protocol_digest` treatment 변경, prefix 캐시·`render_overflow` 위험, `R1` `-0.103` 실증 전례 | `render.rs:16-18,44,229,326`; `next.rs:1093`; `self-improving-loop-final-design.md:285`; `agentFlow/AGENTS.md:55` |
| **기각 7 (하드 기각)** | `prompt-context`(`UserPromptSubmit`) 기본 활성화 | Claude 전용(`host != Host::Claude`) + 이미 기본 미채택 동결(매 프롬프트 주입 철회 근거 존재) | `crates/af-cli/src/hook.rs:1594-1606`; `docs/references/thinkrail-7c9150c.md:48`; Board #33 |
| **기각 8** | `af-sandbox` Landlock 대상 레포 하위 읽기 차단 | Landlock은 허용 체크아웃 하위 읽기 배제 불가, M0 `CgroupWriteBlock`은 쓰기 계열 전용, 임의 레포 경로 비일반성 | `profile.rs:4-6`; `feat/afdesk-m0-integrated@b40fe584:crates/af-sandbox/src/landlock.rs:899-907`; `CONTRACTS.md:422`; `DESIGN.md:1219` |
| **기각 9** | Google식 자동 TODO 클리너 에이전트 | 자사 두 저장소 프로덕션 TODO **0건**, 임의 대상 레포 자율 수정은 `T15`·유료 모델·비요청 리팩터 금지 위반 | 감사 2.1 전수 `rg`(0건); `/tmp/primary-agent-distraction.txt:52`; `DESIGN.md:230`; `agentflow-desk/AGENTS.md:16` |
| **기각 10** | `write_scope_violation` 즉시 hard-block 승격 / `comment.rs` 규칙 확장 | 오탐률 미측정 Stage 1 `warn` 유지 타당; `comment-checker`는 `Generic` 미적용 훅(`B`)이며 `TODO(alice)` 허용이 고정 시험 | `write_scope.rs:4-5`; `next.rs:1831`; `hook.rs:1547-1552`; `comment.rs:44-46,523-528,979` |
| **기각 11** | `design/SPEC/notes/` `.ignore` 숨김 및 M7 신규 주의분산 원장 스키마 | `notes/`는 8파일·332KB 활성 설계 문서 포함; 관측은 기존 `write_scope_violation`+`cost.call`+`rework`로 M7 `af metrics`에서 충분(`R15`) | 감사 2.1 실측(8파일·332KB); `DESIGN.md:1185,1516`; `write_scope.rs:1-5`; `budget.rs:33-112` |
