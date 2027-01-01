---
status: accepted
date: 2026-12-01
revised: 2026-12-06 (Stage 1 Unship 반영: §2.6·§3 P1을 trusted_keys.txt 주입 전까지 default-off Cargo 피처 `skills-sync` 뒤로 전환)
scope: agentflow-desk (server-rs/crates/af-skills-mcp, af-skill-bundle, af-desk-server), agentflow-core (P2, 코어 설계 정본 먼저)
issue: chonamdoo/agentflow-desk#178
---

# ADR-0010: MCP 스킬은 서명된 배포 채널이고, 실행은 고정된 바이트로만 한다

**결정 한 줄:** AgentFlow 스킬은 `desk-skills`가 MCP Skills 확장(SEP-2640 beta, 기본 규약 `2026-07-28`)으로 내보내는 **개발자 서명 불변 릴리스**로 배포한다. Desk는 같은 서버를 MCP 클라이언트로 동기화해 **서명·해시를 검증**하고, 코어의 기계 로컬 **사용자 계층**에 넣는다. 코어는 그 바이트를 `start`에서 run 번들에 고정해 제어기 주입(`render`)으로만 쓴다. 호스트의 스킬 폴더(`.claude/skills` 등)에는 아무것도 설치하지 않는다. 대화형 Claude Code 사용자는 같은 서버를 네이티브 MCP 스킬로 직접 쓸 수 있다.

## 1. 맥락

| 사실 | 근거 |
| --- | --- |
| Claude Code의 MCP 스킬은 공개 베타이며 v2.1.331 이상의 **대화형 터미널·로컬 데스크톱 세션**만 지원한다. `claude -p`, Agent SDK, `remote-control` 서버 모드, 클라우드 세션, `ANTHROPIC_BASE_URL`·`apiKeyHelper`·`ANTHROPIC_AUTH_TOKEN` 환경은 미지원이다. 이름은 `<server>:<skill>`, 서버당 100개, 텍스트 파일당 100 KB·스킬당 400 KB 제한, 수동 승인 모드의 "Allow this version"은 파일이 바뀔 때까지 유효하다. | code.claude.com/docs/en/mcp `#where-mcp-skills-are-supported` |
| Desk의 Claude 세션은 `-p … --output-format stream-json --strict-mcp-config`이고 `--mcp-config`를 넘기지 않는다. Codex·Gemini·Cursor는 헤드리스, agy는 ACP stdio(`agy acp --stdio`)로 `mcpServers: []`를 넘긴다(ADR-0009). | `server-rs/crates/af-desk-server/src/session_runner.rs`, `agy_acp.rs` |
| 따라서 Desk 안의 자동 실행은 네이티브 MCP 스킬 경로를 쓸 수 없다. | 위 두 행 |
| 코어는 `start`에서 붙은 스킬을 run 번들에 복사해 `bundle.pinned.skills[name].sha256`으로 고정하고 `render`가 그 복사본을 P3 prefix에 넣는다. `start`는 가져오지 않는다. | agentflow-core `crates/af-cli/src/start.rs:2636-2656`, `skillset.rs:795-799` |
| 코어에는 이미 기계 로컬·untracked이고 `start`가 그 자리에서 읽어 고정하는 **사용자 계층** `<state root>/skills/<name>/`가 있다. | agentflow-core 설계 §32.x(skill-sources, 2263행), `skillset.rs:53, 570-576` |
| 코어의 설치 등급 스킬 동사는 저장소별(leader checkout)이고 설치 lease를 잡으며 활성 run이 있으면 거절하고, 사람 주체만 허용한다. | agentflow-core `skill_apply.rs:77-124`, `principal.rs:747-775` |
| 코어는 "기본 원격·registry·카탈로그 URL은 없다", "pin과 다른 digest는 조용히 받지 않는다", "실시간 공유 root 금지"를 원칙으로 한다. | agentflow-core 설계 2368행·§16 |
| 코어 kit 스킬 18개는 모두 루트 `manifest.yaml`을 갖고, 코어는 주입 32 KiB 초과(V24)와 동반 텍스트 64개·1 MiB 초과를 거절한다. | agentflow-core `assets/skills/*/manifest.yaml`, `skillset.rs:48, 1511-1513` |
| 봇 턴은 `af` run이 아니고, 봇 스킬은 소유자가 tree sha로 고정한다(`pinned_by='owner'`). | `af-desk-db/src/skill_release.rs`, ADR-0004 D1 |
| 제품 전제: 모든 Desk 사용자는 **본인 구독 계정만** 쓴다. | 소유자 결정 2026-12-01 |

## 2. 결정

### 2.1 릴리스와 채널

- 배포 단위는 불변 릴리스 `(name, version, files[{path, sha256, size}])`이고 같은 `(name, version)`의 바이트는 다시 쓰지 않는다. `release.json`은 게시 시 읽기 전용이 되고, 채널은 각 보존 릴리스의 `sha256(release.json)`을 기록해 매 로드마다 대조한다.
- 채널 상태는 `{revision, active{name:version}, retained[{release, manifestSha256}], revoked[{release, reason}]}`이다. 게시·롤백·철회는 **채널 전체 revision에 대한 비교 후 교체** 한 번이며, 한 번의 게시로 여러 스킬을 함께 바꿀 수 있다(원자적 다중 게시).
- 네이티브 URI는 `skill://desk/releases/<version>/<name>/<path>`이다(마지막 스킬 경로 조각 = `frontmatter.name`).
- `skills/list`는 활성 버전만, `skills/get`·`resources/read`는 철회되지 않은 보존 릴리스 전부를 제공한다. 철회된 릴리스는 어떤 경로로도 제공하지 않는다.
- 보존 목록은 서명 채널 봉투(64 KiB)를 키우므로 운영자가 `desk-skills channel prune --keep-latest K`로 명시적으로 줄인다. 스킬마다 활성화 순서상 최신 K개·활성 릴리스·철회 릴리스는 남기고, 정리된 릴리스의 URI는 더 이상 제공하지 않는다(-32602). 클라이언트나 봇이 그 URI를 고정해 두었다면 끊기므로, 봇 고정본(§2.4)과 Desk 캐시 정리 기준(§2.6)에 걸린 릴리스는 정리하지 않는다.
- 검증 실패 릴리스는 목록에서 조용히 빠지지 않는다: `skills/list`는 오류를 반환하거나 해당 항목의 실패를 `_meta`로 명시하고, 서버는 stderr에 기록한다.
- **게시 관문은 교집합이다**: SEP-2640(512 파일·16 MiB) ∩ Claude Code(텍스트 100 KB/파일·400 KB/스킬) ∩ 코어(safe_tree 허용 목록, 경로 문자 `[A-Za-z0-9._/-]`, 주입 32 KiB, 동반 파일 256 KiB/개·텍스트 64개·1 MiB, 서명 봉투 64 KiB, 루트 `manifest.yaml` 허용·스키마 검증). 관문을 통과하지 못하면 릴리스를 만들지 않는다.
- **잠금 파일의 `revoked`.** `skills/skills.lock.json`의 릴리스 항목에 `revoked: true`를 붙이면 그 릴리스는 자동 스킬 선택, 봇 설치(`release_revoked`), 번들 고정, MCP 게시 목록에서 빠지고, 부팅 백필은 기본 스킬이 철회된 릴리스에 고정된 봇을 그 스킬의 가장 높은 비철회 릴리스로 옮긴다. 겹침 검사의 쌍 비교는 스킬마다 철회되지 않은 최신 릴리스만 쓰고, 전체 릴리스 목록과 중복 릴리스 검사에는 철회된 릴리스도 남는다. skillevaluator tier1은 현재 잠금에서 철회됐고 기준 잠금에 `files`·`tree`·`body`가 같은 항목으로 이미 있는 릴리스만 건너뛴다. 디렉터리와 다이제스트는 그대로 두며, 다이제스트 검증과 `af-skills verify --base-lock` 불변성 검사는 철회된 릴리스에도 적용된다. 이 불변성 검사는 철회 표시를 되돌리는 변경(`release_unrevoked`)과 새 릴리스를 처음부터 철회 상태로 넣는 변경(`release_born_revoked`)도 거절한다. `CORE_OWNED_SKILLS`에 속한 이름은 `skills/desk/`에 새 릴리스로 다시 추가할 수 없다(`core_skill_readded_to_desk`). CI는 `.github/workflows/skills-overlap-ci.yml`의 `Verify skills lock against the base lock` 단계와 `tools/check-skills-ci.sh`의 1.5단계에서 PR 기준 커밋 또는 push 이전 커밋의 잠금과 비교한다. push 이전 커밋이 없거나 `workflow_dispatch`로 실행하면 첫 부모(`HEAD^1`)와 비교한다. 첫 부모가 없거나 기준 커밋이 HEAD와 같으면 기준 잠금이 없는 것으로 보고, 다이제스트만 검증하며 tier1은 철회된 릴리스도 건너뛰지 않는다. 기준 커밋의 잠금을 읽지 못하면 `git fetch --no-tags origin <sha>`를 한 번 시도하고, 그래도 실패하면 CI가 실패한다. 철회는 같은 스킬의 새 릴리스가 잠금에 함께 있고, 옛 릴리스가 바이트를 다시 쓰지 않고는 통과할 수 없는 관문에 걸릴 때만 한다. 잠금 파일 변경은 `af-review-gate`가 사람 승인 필수 등급(`server-rs/crates/af-review-gate/src/tier.rs:50`, `HumanRequired`)으로 분류한다. 첫 사례는 `multi-platform-ui-design@1.0.0`이다. skillspector가 `references/platform-token-mapping.md` 161행 표 셀의 CSS `env(safe-area-inset-*)`를 셸 명령어로 읽어 `static_parse_limit`(`command_word_boundary`)로 분석을 끝내지 못한 오탐 때문에 tier1이 실패했고, 그 셀만 고친 `1.0.1`로 대체했다. 나중에 스캐너가 고쳐져도 이 철회는 풀지 않는다.
  - CODEOWNERS: #229에서 `.github/CODEOWNERS`로 `skills/skills.lock.json`, `skills-overlap-ci.yml`, `check-skills-ci.sh`의 소유자 리뷰를 추가했다. `main`에는 브랜치 보호가 없어서 이 파일은 리뷰를 요청할 뿐 병합을 막지 않는다.
  - 결정: 철회된 릴리스의 바이트는 바이너리에 계속 내장한다(`server-rs/crates/af-skill-bundle/build.rs`). 부팅 백필은 봇이 철회된 릴리스에 고정됐는지 그 트리 다이제스트로 알아내야 하고, 레지스트리를 쓰는 곳은 모두 철회된 릴리스를 걸러 내므로 내장된 바이트가 제공되는 경로는 없다.
  - **단방향 `purged: true` 묘비(tombstone).** 철회된 릴리스의 디스크 파일 자체를 저장소에서 완전히 제거해야 하는 경우(예: 비-웹 `.cjs` 스크립트를 Rust 바이너리로 이식한 뒤 제거)에는 `skills/skills.lock.json`의 해당 릴리스에 `"revoked": true`와 함께 `"purged": true`를 기록하고 `skills/desk/<id>/<version>/` 디렉터리를 삭제한다. 기존 불변 필드(`source`, `files`, `tree`, `body`, `toolPolicy`)는 바이트 단위로 그대로 유지한다. 다음 8개 불변식을 `af-skill-bundle`(`lock.rs`, `build.rs`, `registry.rs`)과 `af-desk-server` 부팅 백필이 강제한다: (1) `purged: true`는 `revoked: true` 없이 허용하지 않는다(`purged_requires_revoked`), (2) `purged: true`는 `false`로 되돌릴 수 없다(`release_unpurged`), (3) 새 릴리스를 처음부터 `purged: true`로 추가할 수 없다(`release_born_purged`), (4) 같은 스킬에 철회·제거되지 않은 활성 후속 릴리스가 잠금에 함께 있어야 한다(`purged_without_active_successor`; 단, `CORE_OWNED_SKILLS`에 속하고 모든 릴리스가 철회된 스킬은 예외), (5) `verify_base_lock_immutability`는 `purged` 항목의 불변 필드 변경(`release_rewritten`)과 삭제를 동일 강도로 거절한다, (6) `verify_lock_against_repo`는 `purged` 릴리스 디렉터리가 디스크에 존재하지 않음을 검증한다(`purged_release_present_on_disk`), (7) `build.rs`는 `purged` 릴리스의 바이트를 0바이트만 내장하고(`include_bytes!` 생략) 레지스트리는 내장 바이트가 발견되면 거절한다(`purged_release_embedded`), (8) 부팅 백필(`backfill_default_bot_skills_on_boot`)은 `purged` 릴리스의 `tree.sha256` 묘비에 고정된 봇을 찾아 같은 스킬의 가장 높은 안정 비철회 릴리스로 자동 이관하며, 후속 릴리스가 없는 예외 스킬은 이관하지 않고 쓸 때 `skill_revoked`로 거절한다. 첫 사례는 `security-audit@1.0.0`이다(`validate-coverage-ledger.cjs`·`validate-findings.cjs`를 `af-security-audit-validate`로 이식하고 `1.1.0`을 발행한 뒤 `1.0.0/` 디렉터리를 제거).
  - **스킬 전체 철회(withdrawal, 후속 릴리스 없음).** 평가나 소유자 결정으로 스킬 자체를 제품에서 빼야 하지만 이미 배포한 바이트를 지우거나 고치면 안 되는 경우, 다음 절차를 따른다. (1) `skills/desk/<id>/<version>/`의 배포 바이트와 `skills/skills.lock.json`의 불변 필드(`source`, `files`, `tree`, `body`, `toolPolicy`, `license`, `provenance`)는 그대로 둔다(`purged: true`를 붙이지 않고 삭제하지 않는다). (2) `skills/skills.lock.json`에서 해당 스킬의 모든 릴리스에 `"revoked": true`를 기록한다. (3) `server-rs/crates/af-skills-mcp/publish.config.json`과 `server-rs/crates/af-skill-bundle/src/auto_resolve.rs`의 `AFFINITIES`에서 해당 스킬을 빼서 잠금·발행·자동 추천 3자 일치(`embedded_lock_publish_config_and_affinities_have_exact_three_way_parity`)를 유지한다. (4) `server-rs/crates/af-skill-bundle/src/withdrawn_skills.rs`에 철회 사유(`reason`)와 대체 안내(`replacement`)를 한 곳에 기록해, 이미 해당 스킬을 고정해 둔 봇 프롬프트 안내(`bot_skill_host.rs`), 워크플로 거부 오류(`workflow_runtime/skills.rs`), 스킬 설치 거부 오류(`skill_release.rs`), 봇 스킬 목록(`list_bot_skills`의 선택 `withdrawn` 필드), 스킬 진단 노트(`agent_instructions.rs`), MCP 단건 조회 오류(`af-skills-mcp`)가 오류로 깨지지 않고 사유와 대체 경로를 돌려주게 한다. (5) 이미 배포된 다른 스킬의 본문이 철회된 스킬을 이름으로 가리키더라도 불변 원칙에 따라 기존 릴리스의 바이트는 고치지 않고, 해당 스킬의 다음 릴리스에서 정리한다. 첫 사례는 `grilling@1.0.0`(평가에서 스킬 없음 대비 유의한 개선 없음, 2027-01-01 소유자 결정)과 `plan-reviewer@1.0.0`(참조하던 단계가 없어지고 일반 점검 목록만 남음)이다. `codebase-gardener@1.0.0`·`2.0.0`과 `to-prd@1.0.0`의 `grilling` 언급은 불변 원칙에 따라 유지한다.

### 2.2 서버 응답

`skills/list`·`skills/get`은 `resultType:"complete"`, `ttlMs`, `cacheScope`를 갖고, 스킬 항목은 `{uri, frontmatter, resources:[{uri, digest:"sha256:<hex>", size}], _meta}`이다. `frontmatter`는 SKILL.md frontmatter와 **동일**하다(지원하지 않는 YAML 구문은 게시 관문에서 거절). 본문은 `resources/read`로만 준다. 토큰 인증 HTTP 응답의 `cacheScope`는 `"private"`이다. `ttlMs`는 서버 상한·하한 안에서만 정한다.

`skills/list` 결과의 `_meta`에는 서명된 채널 상태와 서명을, 각 스킬 `_meta`에는 서명된 `release.json`과 서명을 싣는다(키 접두사 `com.agentflow.skills/`). 목록이 여러 쪽이면 모든 쪽이 같은 채널 revision을 싣고, 클라이언트는 revision이 바뀌면 처음부터 다시 읽는다.

### 2.3 신뢰 기준점: 개발자 서명

- 개발자(소유자)가 Ed25519(RFC 8032 순수형) 개인 키로 **릴리스 매니페스트**와 **채널 상태**에 서명한다. 릴리스 서명 대상은 `release.json` 원문이 아니라 코어 설계 정본 §32.x(`feat/178-managed-user-skills`)가 정한 정규 바이트 `af-skill-release/1\n` + 압축 JSON `["<name>","<version>",[["<path>","<sha256 소문자 hex>",<size>],…]]`이고, 서명 봉투는 `{schema, manifest{name, version, files}, signer, sig}`이다. Desk와 코어는 이 형식을 바이트 단위로 같게 만든다. 개인 키는 개발자 기계에만 있고 서버·Desk·저장소에는 없다. 서버는 서명을 보관·전달만 하므로 서버나 게시 경로가 오염돼도 서명을 만들 수 없다.
- 공개 키(교체를 위해 목록)는 Desk 빌드와 코어의 기계 설정에 고정된다. 코어 쪽 신뢰 키 등록은 사람 주체만 하는 동사로 한 번 한다.
- 클라이언트 검증 순서: 채널 서명 → 채널 revision이 마지막으로 수락한 값보다 작지 않음(되감기 거절) → 릴리스 매니페스트 서명 → 파일별 `digest`·`size`. 하나라도 실패하면 그 상태를 쓰지 않고 마지막으로 검증된 상태를 유지한다.
- 철회는 서명된 채널 상태의 `revoked`로 전달되고, Desk는 다음 동기화에서 해당 릴리스를 캐시와 코어 사용자 계층에서 제거한다. 이미 시작된 run의 번들 복사본은 그대로다(코어 불변식). 코어는 철회와 버전 단조성을 알지 못하므로(서명이 맞으면 철회된 릴리스도 `put`될 수 있다) **이 검사는 Desk의 책임**이다. 코어에서 신뢰 키를 제거하면 그 키로 서명된 항목은 지워지지 않고 다음 `start`부터 제외된다.

### 2.4 소비자와 경로

| 소비자 | 경로 | 반영 시점 |
| --- | --- | --- |
| Desk 안의 `af` run(자동 실행·대화형 모두, 모든 프로바이더) | Desk 동기화기 → 서명·해시 검증 → Desk 캐시 → `af skill user put`으로 코어 사용자 계층에 원자 교체 → 코어가 `start`에서 번들 고정 → `render` 주입 | 다음 run의 `start`. 진행 중 run은 번들 고정값 유지 |
| Desk 봇(`af` run 아님) | 소유자 고정만. 새 릴리스는 "업데이트 제안"으로 보이고 소유자가 다시 고정한다(ADR-0004 D1 유지) | 소유자가 다시 고정할 때 |
| AgentFlow 밖의 대화형 Claude Code | 서버 URL을 한 번 등록 → 네이티브 MCP 스킬(호스트 계층) | 호스트의 `ttlMs`·재발견 규칙. 승인 승계·즉시 반영을 가정하지 않는다 |

- MCP로 받은 스킬은 호스트 입장에서 **호스트 계층**이다. 코어는 호스트 계층을 관측만 하며 run에 붙은 스킬로 쓰지 않는다. Desk는 `desk-skills`를 호스트에 등록하지 않는다. 같은 기계에서 사용자가 직접 등록한 경우 같은 이름의 고정본과 실시간본이 함께 보일 수 있음을 사용자 문서에 적는다.
- Desk 안의 대화형 Claude 세션도 스킬은 코어 주입(`--append-system-prompt-file` 등 코어 채널 등급)으로만 받는다. 네이티브 MCP 경로를 Desk 세션에 붙이는 것은 §3의 후속 실험이며 채택 범위가 아니다.

### 2.5 코어 변경(P2, agentflow-core 설계 정본 먼저)

새 원천 종류를 만들지 않고 기존 **사용자 계층**을 쓴다.

1. 사용자 계층 항목에 출처 `origin: managed`를 둔다. `start`의 번들 고정 기록은 `source{kind: user, origin: managed, release, digest, signer, path}`이다.
2. 기계 단위 동사 `af skill user put <name> --from <dir> --signature <file>` / `af skill user remove <name>`: 상태 뿌리 잠금 아래 원자적 디렉터리 교체, safe_tree·V24 검사, **코어가 직접 서명을 검증**한다. 저장소별 설치 lease가 아니므로 활성 run과 무관하게 적용되고, 진행 중 run은 이미 번들에 복사된 바이트를 쓴다.
3. 주체 규칙: `put`은 **모든 주체에 서명 필수**이고(서명 없는 사람의 설치는 managed가 아니라 손으로 놓은 사본이다), 사람이 아닌 주체(Desk)도 신뢰 키로 검증된 managed 릴리스에 한해 허용한다. run 안의 Worker는 `skill user` 동사 전부 거절. `remove`는 서명 없이 무편집(pristine) managed 항목만 지운다. 신뢰 키 등록(`af skill user trust-key add|remove`)은 기존 사람 전용 규칙을 따른다. 이것이 코어의 "사람의 단계" 규칙에 대한 유일한 예외이며 설계 정본에 명시한다. 이 신뢰 기준점이 막는 것은 서버·게시 경로 오염이며, 같은 uid로 도는 Desk 프로세스 자체의 오염은 같은 uid 공격자와 같다.
4. 가림 규칙: 팀이 선언한 이름(잠금 폐포 포함)은 항상 이긴다. managed 사본이 `team.yaml`에 선언되거나 잠긴 이름과 겹치면 V23으로 `start`를 막지 않고 **무시하고 경고**(W-S9)한다. 선언되지 않은 kit 이름을 managed가 대체하면 고정 기록은 기존 규칙대로 `eval_status: custom`이 되며, 이는 측정된 kit 기본값을 대체한다는 뜻임을 화면과 기록에 드러낸다.
5. 설계 정본에 쓸 것: §11·2272행(사용자 계층 managed 출처와 동사), §4.3 INV-8(사용자 계층은 `start`에서 고정되는 공유 입력), §16(run이 스냅숏하므로 실시간 공유 root가 아님), 주체 예외(위 3). Desk `CONTRACTS.md`에는 §5.3 범위 내 거절 목록에 새 동사를, §7.6에 `desk-skills` 수신 주소·토큰 행을, Desk→`af` 인터페이스에 `skill user put|remove`를 추가한다.

### 2.6 Desk 동기화기

- 캐시는 Desk `data_dir/skills-cache/`(`cas/sha256/<hex>`, `releases/<name>/<version>.json`, `state.json`)이다. 코어 상태 뿌리 아래에 두지 않는다(사용자 계층으로 오인되지 않게).
- 주기는 서버 `ttlMs`를 Desk의 상한·하한으로 자른 값이고, 채널 revision이 그대로면 릴리스를 다시 받지 않는다.
- 적용은 `af skill user put|remove` 호출로만 한다(상태 변경은 `af` 동사뿐). 호출은 한 번에 하나, 결과는 화면에 "적용됨/거절됨(사유)/최신 아님"으로 보인다.
- 캐시 정리 기준은 현재 채널의 활성·보존 릴리스와 봇 고정본이다. 코어 run은 번들에 바이트를 복사하므로 정리 기준에 넣지 않는다.
- 이 기능은 삭제 가능한 Class B 확장이다(ADR-0002). 꺼져 있거나 캐시가 비어도 `start`는 거절되지 않고 kit 내장본을 쓴다. 유일한 예외는 `put`과 겹친 `start`가 사용자 계층 공유 잠금을 5초 안에 얻지 못한 경우의 rc 2(재시도 가능)다.
- **기본 빌드 게이트 (`skills-sync` default-off):** `server-rs/crates/af-skills-sync/trusted_keys.txt`(0 B)에 개발자 서명 공개 키가 채워져 활성화되기 전까지, `af-desk-server`는 `af-skills-sync` 연동을 기본 꺼짐(default-off) Cargo 피처 `skills-sync = ["dep:af-skills-sync"]` 뒤에 둔다. 기본 빌드에서는 `/api/skills/sync/*` 라우트가 `404 feature_disabled`(fail-closed)를 반환하고 `BuildSkillsSync`·`SpawnSkillsSyncLoop` 시작 단계와 `desk-doctor` 활성 점검을 끄며, `--features skills-sync`로만 선택 활성화한다.

### 2.7 노출 범위

- HTTP 엔드포인트는 읽기 전용이다: `server/discover`, `skills/list`, `skills/get`, `resources/read`, `resources/list`, `ping`. QA 조회·실행, 게시·삭제, Desk DB, 봇 토큰은 노출하지 않는다.
- P0의 HTTP는 `--listen-local 127.0.0.1:<port>` 옵트인이며 루프백 외 주소를 거절한다(토큰 환경 변수, `Host`·`Origin` 검사, `MCP-Protocol-Version`·`Mcp-Method`·`Mcp-Name` 대조). 인증 없는 연결이 연결 상한을 점유할 수 있는 잔여 위험은 루프백 한정으로 수용한다.
- 원격 호스팅은 별도 ADR(P3)에서 정한다: 사용자별 읽기 토큰, 게시 자격과 읽기 자격 분리, 비용 승인.

## 3. 단계

| 단계 | 내용 | 저장소 | 상태 |
| --- | --- | --- | --- |
| P0a | 네이티브 응답 명세 정렬, `--listen-local` HTTP | desk | 완료(리뷰 승인) |
| P0b | 파일 기반 불변 릴리스 저장소, 채널 포인터, 롤백 | desk | 리뷰 수정 중 |
| P0c | 서명(릴리스·채널), 철회, 원자적 다중 게시, revision `_meta`, 게시 관문 교집합, `cacheScope` 규칙 | desk | 다음 |
| P2 | 코어 사용자 계층 managed 출처, `skill user put|remove|trust-key`, 서명 검증, 가림 규칙 | core | 코어 쓰기 권한 필요, 설계 정본 PR 먼저 |
| P1 | Desk 동기화기 + 캐시 + 적용 + 상태 표시 + 봇 업데이트 제안 | desk | 기본 비활성(Cargo 피처 `skills-sync` default-off; `trusted_keys.txt` 키 주입 뒤 재활성화) |
| P3 | 게시 화면, 원격 호스팅(별도 ADR, 비용 승인) | desk | 보류 |
| 후속 실험 | Desk 대화형 세션에 세션 고정 네이티브 MCP 스킬 붙이기(`--strict-mcp-config`, 번들 유래 고정 집합, 붙은 스킬과 이름 분리) | desk | 채택 범위 아님 |

## 4. 기각한 대안

- **코어에 새 managed 원천 종류 + 설치 등급 동사로 갱신.** 저장소별·사람 전용·활성 run 중 거절이라 바쁜 저장소에서 영원히 적용되지 않고 저장소 간 판이 갈린다.
- **서명 없이 서버가 주는 digest만 검증.** digest와 바이트가 같은 서버에서 오므로 신뢰 기준점이 아니다. 게시 경로가 오염되면 한 TTL 안에 모든 run에 들어간다.
- **업데이트마다 사람 승인.** 안전하지만 소유자가 원하는 무인 자동 업데이트가 아니다. 서명 검증으로 같은 안전 수준을 무인으로 얻는다.
- **자동 실행 세션에 `--mcp-config`로 붙여 네이티브 MCP 스킬로 쓰기.** `claude -p`는 미지원이고, 고정 없이 서버가 바뀌면 run 번들 고정을 우회한다.
- **자동 실행 전체를 대화형 TUI 구동으로 바꾸기.** 구조화된 출력 없이 완료·사용량을 판정해야 하고 Claude 외 프로바이더에는 해당 기능이 없다.
- **업데이트를 `.claude/skills`에 써 넣기.** 설치형 스킬이고 코어의 "노드 스킬은 제어기 주입" 규칙과 맞지 않는다.
- **`af` 바이너리 자동 업데이트로 스킬을 함께 올리기.** 스킬 한 줄 수정에 실행 파일 교체가 필요하고 코어는 "latest 없음" 배포 원칙을 갖는다.
