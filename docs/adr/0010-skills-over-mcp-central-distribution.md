---
status: accepted
date: 2026-12-01
scope: agentflow-desk (server-rs/crates/af-skills-mcp, af-skill-bundle, af-desk-server), agentflow-core (제안만)
issue: chonamdoo/agentflow-desk#178
---

# ADR-0010: MCP 스킬은 배포 채널이고, 실행은 고정된 바이트로만 한다

**결정 한 줄:** AgentFlow 스킬은 `desk-skills`가 MCP Skills 확장(SEP-2640 beta, 기본 규약 `2026-07-28`)으로 내보내는 **불변 릴리스**로 배포한다. 대화형 Claude Code 사용자는 이 서버를 한 번 등록해 네이티브 MCP 스킬로 받고, Desk는 같은 서버를 **MCP 클라이언트로 동기화**해 검증한 바이트를 로컬 내용 주소 캐시에 두며, agentFlow 코어는 그 바이트를 `start`에서 run 번들에 고정해 제어기 주입(`render`)으로만 쓴다. 호스트의 스킬 폴더(`.claude/skills` 등)에는 아무것도 설치하지 않는다.

## 1. 맥락

| 사실 | 근거 |
| --- | --- |
| Claude Code의 MCP 스킬은 공개 베타이며 v2.1.331 이상의 **대화형 터미널·로컬 데스크톱 세션**만 지원한다. `claude -p`, Agent SDK, 클라우드 세션, `ANTHROPIC_BASE_URL`·`apiKeyHelper`·`ANTHROPIC_AUTH_TOKEN` 사용 환경은 지원하지 않는다. 이름은 `<server>:<skill>`이고 서버당 100개, 텍스트 파일당 100 KB·스킬당 400 KB 제한이 있다. 수동 승인 모드에서는 "Allow this version"이 파일이 바뀔 때까지 유효하다. | code.claude.com/docs/en/mcp `#where-mcp-skills-are-supported` |
| Desk가 띄우는 모든 Claude 세션은 `-p … --output-format stream-json --strict-mcp-config`이고 `--mcp-config`를 넘기지 않는다. Codex·Gemini·Cursor는 헤드리스이고, agy는 ACP stdio(`agy acp --stdio`)로 `mcpServers: []`를 넘긴다(ADR-0009). | `server-rs/crates/af-desk-server/src/session_runner.rs` |
| 따라서 **Desk 안의 세션은 네이티브 MCP 스킬 경로를 쓸 수 없다.** 이것은 구현 선택이 아니라 호스트 지원 범위의 사실이다. | 위 두 행 |
| 코어는 이미 호스트와 무관하게 스킬을 쓴다: `start`가 붙은 스킬을 run 번들에 복사하고 `bundle.pinned.skills[name].sha256`으로 고정하며, `render`가 그 복사본을 안정 prefix(P3)에 넣는다. 디스크에 호스트용으로 놓이는 것은 진입 스킬 `/agent-flow` 하나다. | agentflow-core `crates/af-cli/src/start.rs`, `crates/af-core/src/render.rs`, `crates/af-install/src/claude.rs` |
| 코어 스킬은 `af` 바이너리에 내장돼 있어 `af` 재설치 없이는 바뀌지 않는다. 자동 업데이트 경로는 없다. | agentflow-core `crates/af-install/build.rs`, `installer/install.sh` |
| 코어 불변식: 같은 `(ledger, policy)` → 같은 Decision(INV-2), `start`는 가져오지 않는다, 기본 원격 URL은 없다, 실행 중 교체 금지(호스트 플러그인 기각 사유). | agentflow-core `AGENTS.md`, 설계 §11·§16 |
| 현재 `desk-skills`는 stdio 전용이고, `skills/list`가 `manifest/files/bytes`를, `skills/get`이 `resultType:"inline"` 본문을 반환하며, URI 마지막 스킬 경로 조각이 버전이다. 모두 SEP-2640 beta와 다르다. | `server-rs/crates/af-skills-mcp/src/catalog.rs`, `beta_sep2640.rs` |

## 2. 결정

### 2.1 하나의 릴리스 저장소, 하나의 규약

- 배포 단위는 **불변 릴리스** `(name, version, files[{path, sha256, size}])`이다. 같은 `(name, version)`의 바이트는 다시 쓰지 않는다.
- 채널은 스킬마다 **활성 버전 포인터 하나**다. 게시·롤백은 포인터만 조건부로 바꾼다(기대 이전 값이 다르면 거절).
- 네이티브 URI는 `skill://desk/releases/<version>/<name>/<path>`이다. 마지막 스킬 경로 조각이 `frontmatter.name`과 같아야 한다는 명세를 지키고, 버전은 조직용 앞 조각에 둔다.
- `skills/list`는 활성 버전만 보이고, `skills/get`·`resources/read`는 보존 중인 모든 릴리스를 그 URI로 제공한다. 그래서 목록이 v2로 바뀌어도 v1을 읽던 클라이언트는 같은 v1 바이트를 받는다.

### 2.2 서버 응답은 명세 그대로

`skills/list`·`skills/get`은 `resultType:"complete"`, `ttlMs`, `cacheScope`(`"public"|"private"`)를 갖고, 스킬 항목은 `{uri, frontmatter, resources:[{uri, digest:"sha256:<64 hex>", size}]}`이다. `resources`는 `SKILL.md` 자신을 포함한 완전한 목록이다. 본문은 `resources/read`로만 준다. `server/discover`는 `supportedVersions`, `capabilities.resources`, `capabilities.extensions["io.modelcontextprotocol/skills"]`를 반환한다. 기존 범용 MCP 도구(`skills_list`·`skills_get`)와 그 URI는 회귀 없이 유지한다.

### 2.3 소비자는 둘이고 경로가 다르다

| 소비자 | 경로 | 업데이트가 닿는 시점 |
| --- | --- | --- |
| 대화형 Claude Code(지원 플랜·버전) | 서버 URL을 한 번 등록 → 네이티브 MCP 스킬 | 호스트가 `ttlMs`와 재발견 규칙에 따라 다시 읽을 때. 승인 승계·즉시 반영을 가정하지 않는다 |
| Desk 안의 세션(헤드리스, 모든 프로바이더) | Desk 동기화기가 같은 MCP 서버를 클라이언트로 읽음 → `digest`·`size` 검증 → 내용 주소 캐시 → 코어에 전달 | **다음 run의 `start`**. 진행 중인 run은 번들 고정값을 그대로 쓴다 |

Desk 경로는 네이티브 MCP 스킬이 아니다. MCP는 배포 규약이고, 모델에 닿는 것은 코어의 `render`다. 이 구분 덕분에 Claude 외 프로바이더도 같은 업데이트를 받고, 코어의 결정성은 깨지지 않는다.

### 2.3.1 Desk의 두 실행 갈래

| 갈래 | 실행 | 스킬 전달 |
| --- | --- | --- |
| 자동 실행(봇·워크플로·Claude 외 프로바이더) | 지금처럼 `claude -p … --output-format stream-json` 등 헤드리스. 구조화된 출력으로 결과·사용량·완료를 판정해야 하므로 `-p`를 유지한다. 프로그램 구동 경로(`-p`, Agent SDK, `remote-control` 서버 모드)는 모두 MCP 스킬 미지원이다. | §2.3 Desk 경로(동기화 → 코어 고정 주입) |
| 대화형 코딩 세션(사용자가 Desk 내장 터미널에서 Claude와 직접 대화) | `-p` 없는 대화형 `claude` + `--mcp-config`로 세션 전용 `desk-skills` stdio 연결 | Claude 네이티브 MCP 스킬 |

대화형 갈래의 `desk-skills`는 세션마다 띄우고, 세션 시작 시점의 릴리스 집합으로 **고정**한다(`--pin <name>@<version>` 반복, 캐시의 검증된 바이트만 제공). 세션 도중 게시된 새 버전은 그 세션에 보이지 않고 다음 세션부터 보인다. 문서상 제약(Pro·Max·Ultra 로그인, Team은 관리자 활성화, API 키·`ANTHROPIC_BASE_URL` 사용 시 미지원)에 걸리면 Desk는 대화형 갈래에서도 코어 주입으로 대체하고 그 사실을 화면에 표시한다.

### 2.4 Desk 동기화기

- 주기는 서버가 준 `ttlMs`를 따른다. 실패는 마지막으로 검증된 캐시를 유지하고 화면에 "최신 아님"으로 보인다. 섞인 버전·해시 불일치 바이트는 캐시에 넣지 않는다.
- 캐시는 Desk 상태 뿌리 아래 `skills/cas/sha256/<hex>`(파일)와 `skills/releases/<name>/<version>.json`(릴리스 목록)이다. 호스트가 읽는 위치가 아니므로 "설치형 스킬"이 아니다.
- 상태를 바꾸는 것은 `af` 동사뿐이라는 규칙(IMPLEMENTER-GUIDE §3)에 따라, 코어 쪽 반영은 코어가 제공하는 동사로만 한다.

### 2.5 코어 쪽 변경(제안, agentflow-core 설계 정본 먼저)

코어에는 **기계 로컬·untracked인 managed 스킬 원천**이 필요하다. 요구 조건:

1. Desk 캐시의 검증된 트리를 원천으로 받는다. 팀이 공유하는 `team.yaml`에 기계 경로를 쓰지 않는다.
2. 갱신은 설치 등급 동사로만 하고, 활성 run이 있으면 지금처럼 거절한다. `start`는 가져오지 않는다.
3. `start`에서 기존과 같이 `bundle.pinned.skills`에 해시를 고정한다. INV-2는 그대로다.
4. 암묵 활성 금지는 그대로다. 노드에 붙는 스킬 선언은 바뀌지 않고, 바뀌는 것은 같은 이름의 바이트 원천뿐이다.
5. kit 내장본보다 우선하는지는 코어 설계에서 정한다(현재 `shadowable` 규칙과의 관계 포함).

이 절은 agentflow-core 설계 정본(§11·§30)에 먼저 반영되기 전까지 구현하지 않는다.

### 2.6 노출 범위

- HTTP 엔드포인트는 읽기 전용이다: `server/discover`, `skills/list`, `skills/get`, `resources/read`, `resources/list`, `ping`. QA 조회·실행, 게시·삭제, Desk DB, 봇 토큰은 노출하지 않는다.
- P0의 HTTP는 `--listen-local 127.0.0.1:<port>` 옵트인이며 루프백 외 주소를 거절한다. 토큰은 환경 변수에서 읽는다. `Origin`이 있으면 403, `MCP-Protocol-Version` 헤더와 `_meta`의 버전이 다르면 400이다.
- 원격 호스팅(Cloud Run 등)·외부 공개·유료 인프라는 별도 승인 전까지 하지 않는다.

## 3. 단계

| 단계 | 내용 | 저장소 |
| --- | --- | --- |
| P0a | 네이티브 응답을 명세에 맞추고 `--listen-local` Streamable HTTP를 추가한다. 내장 `qa-summary@1.0.0`만 제공한다. | desk |
| P0b | 파일 기반 불변 릴리스 저장소와 채널 포인터, v1→v2→v1 롤백, 여러 스킬. 하드코딩된 레지스트리를 저장소 읽기로 바꾼다. | desk |
| P1 | Desk 동기화기(MCP 클라이언트) + 내용 주소 캐시 + 상태 표시. | desk |
| P2 | 코어 managed 원천(§2.5). 코어 설계 정본 PR 먼저. | core |
| P3 | Desk 게시 화면(추가 → 검토 → 게시), 원격 호스팅(승인 후). | desk |
| P4 | 대화형 코딩 세션 갈래(§2.3.1): 내장 터미널 + 세션 고정 `desk-skills` stdio + 지원 조건 판정·대체 표시. | desk |

## 4. 기각한 대안

- **자동 실행 세션에 `--mcp-config`로 `desk-skills`를 붙여 네이티브 MCP 스킬로 쓰기.** `claude -p`는 MCP 스킬 미지원이고, 고정 없이 서버가 바뀌면 같은 run에서 다른 바이트를 읽어 코어 결정성을 깬다. 대화형 갈래는 세션 고정으로 이 문제를 피한다(§2.3.1).
- **자동 실행 전체를 대화형 TUI 구동으로 바꾸기.** 구조화된 출력 없이 화면을 긁어 완료·사용량을 판정해야 하고, Claude 외 프로바이더에는 해당 기능이 없다.
- **업데이트를 `.claude/skills`에 써 넣기.** 설치형 스킬이고, 코어의 "호스트 등록은 기계 로컬·untracked, 노드 스킬은 제어기 주입" 규칙과 맞지 않는다.
- **`af` 바이너리 자체 자동 업데이트로 스킬을 함께 올리기.** 스킬 한 줄 수정에 실행 파일 교체가 필요하고, 코어는 "latest 없음" 배포 원칙을 갖는다.
