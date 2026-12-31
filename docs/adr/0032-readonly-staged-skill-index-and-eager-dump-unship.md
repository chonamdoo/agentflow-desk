---
status: accepted
date: 2026-12-08
scope: agentflow-desk (server-rs/crates/af-desk-server, agent_instructions, session_runner, providers)
---

<a id="adr-0032-서명-검증-읽기-전용-스킬-스테이징과-1줄-목차-지연-로드-전환-방식-a-및-선제-덤프-축소"></a>

# ADR-0032: SHA-256 해시 검증 읽기 전용 스킬 스테이징과 1줄 목차 지연 로드 전환 (`방식 A`) 및 선제 덤프 축소

`ADR-0023 §2.1(3)` 및 `§2.5`에서 Class B 축소(Unship) 검토 대상으로 지정한 세션 콜드 턴 `24 KiB` 선제 스킬 본문 덤프를 **SHA-256 digest 검증된 읽기 전용 디렉터리 스테이징(`<data_dir>/skills-readonly/`, Ed25519 서명 검증은 계획, 미구현 — §5) + `extra_readable_dirs` + 1줄 목차 포인터 지연 로드 패턴(`방식 A`)**으로 전환한다. `ToolProfile::NoTools`와 `TurnPermissionPolicy::UnattendedReject`처럼 파일 읽기 도구가 없거나 차단된 턴만 `SkillDeliveryMode::InlineBody` 폴백(명시 핀 `owner_pin` 우선 예산 보호 포함)을 유지하고, `AFDESK_B_OFF=1` Class B 비활성화 계약을 보존한다.

## 1. 배경 및 실측 근거 (`ADR-0023` Class B 재평가 트리거 충족)

1. 기존 `session_runner.rs`는 외부 `af skill mcp` 바이너리가 연결되지 않은 기본 Desk 세션의 첫 턴, 컴팩션 직후 턴, 스킬 집합 변경 턴마다 `resolve_workspace_auto_skills_injection`을 통해 최대 `24,576 B`(`24 KiB`) 본문 전체를 선제 주입했다.
2. `agent_instructions.rs`의 `fair_share = remaining / skills_left` 분배는 필수 기본 스킬 1종(`coding-and-review-principles`)에만 `min_share = 6,144 B`를 부여하고 나머지(`owner_pin` 포함)에는 `min_share = 512 B`만 배정해 `17~19 KiB` 장문 명시 핀 스킬이 `~3.7 KiB`에서 `[truncated to prompt budget]`으로 약 80% 절단되는 결함이 확인됐다.
3. 봉인 코퍼스(`cskill-sealed-v2`, `S1` 단문 2과제 + `S2` 장문 2과제 × 3비교군 = 12회 라이브 A/B 실측, 숨김 테스트 65개 및 팀 규칙 17개 기준)와 오프라인 비교에서 다음 수치가 실측됐다.

| 비교군 | 과제 통과율 | 팀 규칙 준수율 | `S1` 규칙 | `S2` 규칙 | 평균 첫 스텝 입력 토큰 | 평균 누적 비캐시 입력 | 평균 누적 캐시 읽기 | 평균 소요 시간 (`S2` 평균) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| **`Arm 0` (무스킬 대조군)** | `0 / 4` (`0%`) | `0 / 17` (`0.0%`) | `0 / 8` | `0 / 9` | `24,693` | `38,391` | `295,295` | `81.6s` (`88.8s`) |
| **`Arm A` (기존 `24 KiB` 선제 본문 덤프)** | `2 / 4` (`50%`) | `12 / 17` (`70.6%`) | `8 / 8` | `4 / 9` (`44.4%`) | `32,780` | `57,569` | `675,356` | `144.3s` (`215.9s`) |
| **`Arm B` (읽기 전용 스테이징 + 1줄 목차 지연 로드)** | `4 / 4` (`100%`) | `17 / 17` (`100.0%`) | `8 / 8` | `9 / 9` (`100%`) | `24,995` (`-23.7%`) | `51,131` (`-11.2%`) | `410,684` (`-39.2%`) | `83.7s` (`95.5s`, `-55.8%`) |

- 오프라인 비교군(단일-`bash` 미니멀 하네스)은 선제 스킬 덤프 `0 B` + 1줄 목차로 첫 턴 고정비를 줄였으나, `nohup ... &` 취소 시 고아 자식 프로세스 잔존, 무샌드박스 동일 UID 노출, ACP 메서드 미구현 결함이 확인됐다. 본 결정은 `agentflow-desk`의 Class A 격리·중단 모델(`abort_model` 반례 `0건`)을 유지하면서 스킬 전달 계층만 지연 로드 패턴으로 교체한다.

## 2. 대안 비교 및 단일 아키텍처 결정 (`방식 A`)

| 안 | 구조 | 장점 | 단점 및 기각/채택 판단 |
|---|---|---|---|
| **`방식 A` (채택)** | `<data_dir>/skills-readonly/<id>@<version>/`에 SHA-256 해시를 확인한 내장 릴리스를 `0o444` 읽기 전용으로 스테이징하고, 3프로바이더 `extra_readable_dirs`로 읽기만 허용하며 프롬프트에는 `<= 4,096 B` 1줄 목차만 주입 | ① 외부 `af` 바이너리·별도 MCP 프로세스 불필요<br>② 필수 스킬 포함 본문 선제 덤프 `0 B`·절단 `0건`<br>③ 동반 `reference/*.md` 직접 읽기 가능<br>④ 고정 경로 `<data_dir>/skills-readonly`로 Codex `--resume` 호환 | `NoTools`·`UnattendedReject` 턴은 파일 읽기가 불가능하므로 `InlineBody` 폴백 유지 필요 |
| **`방식 B` (보류/범위 외)** | 세션에 스킬 MCP 서버를 상시 연결 | 온디맨드 본문 조회 가능 | `ADR-0022 §1.7`의 세션 닫힌 MCP 경계(`afdesk_work_items` 외 차단)와 충돌하고, 외부 `af` 바이너리 의존 및 매 턴 MCP 스키마 토큰·직렬 RPC 왕복 유발 (`ADR-0031` 경로는 `af` 프로브 성공 시에만 한정 존치) |
| **`방식 C` (기각)** | 기존 `24 KiB` 선제 덤프 유지 + `owner_pin` 우선 배분만 보정 | 변경 폭 최소 | 매 콜드 턴 `~24 KiB` 고정비와 `24 KiB` 초과 다중 스킬·동반 파일 절단을 해결하지 못함 |

## 3. 세부 설계 결정

1. **SHA-256 해시 검증 읽기 전용 스테이징 (`agent_instructions.rs::ensure_readonly_staged_skills_dir`)**:
   - 루트 `<data_dir>/skills-readonly/`와 모든 상위 경로·하위 경로에 심볼릭 링크를 허용하지 않는다(macOS 루트 별칭 `/var`, `/tmp`, `/etc` 제외, 그 외 심볼릭 링크 감지 시 fail-closed 거부).
   - `af_skill_bundle::registry::reviewed_releases()`의 비철회(`!revoked && !purged`) 릴리스 전체 파일(`r.files`)을 `<data_dir>/skills-readonly/<id>@<version>/<rel_path>`에 임시 파일 생성 후 `0o444` 권한 설정 및 원자적 `rename`으로 배치한다.
   - `<id>@<version>/.release-sha256` 마커(`0o444`)와 각 파일 내용·권한(`0o444`)을 검사해 일치하면 재사용하고, 외부 변조가 감지되면 다음 턴 준비 시 내장 릴리스의 원본 바이트와 `0o444` 권한으로 즉시 복원한다.
2. **전달 모드 분리 (`SkillDeliveryMode`) 및 1줄 목차 포매터 (`format_auto_skills_index_section`)**:
   - `SkillDeliveryMode::StagedIndex { skills_root }`: 기본값(`profile != ToolProfile::NoTools` 및 `policy != TurnPermissionPolicy::UnattendedReject`). 기존 `[Auto-Loaded Stack Skills]`, `Detected stacks:`, `Task kind:`, `Loaded receipt (host-pinned slug@sha256):` 계약을 그대로 보존하고, 본문 덤프 대신 안내 1줄과 `- <id> (<pinned_ref>): <1줄 정규화 description, <= 320B> -> <canonical_staged_path>/SKILL.md` 목록만 방출한다(`MAX_AUTO_SKILLS_INDEX_PROMPT_BYTES = 4,096`).
   - `SkillDeliveryMode::InlineBody`: `ToolProfile::NoTools` 또는 `TurnPermissionPolicy::UnattendedReject` 턴 폴백. `owner_pin` 스킬이 `fair_share`에 의해 `512 B`로 축소되지 않도록 `owner_pin` 우선 예산을 보호한다.
   - `AFDESK_B_OFF=1`: `SkillDeliveryMode`와 무관하게 자동 스택 스킬 주입과 스테이징 경로 첨부를 `0 B`로 비활성화한다.
3. **세션 턴 조립 및 3프로바이더 읽기 전용 경계**:
   - `session_runner.rs::prepare_session_turn_context`는 `PreparedSessionTurnContext.staged_skills_dir`를 반환하고, 기본·재시도·폴백 `TurnRequest`의 `extra_readable_dirs`에 중복 없이 추가한다. `--resume` 연속 턴(`<= 512 B` `[Active Stack Skills Reminder]`)과 `/compact`·`compact_boundary` 직후 목차 재방출 계약을 유지한다.
   - `ClaudeAdapter` (`providers/claude.rs`): `profile != ToolProfile::NoTools && policy != TurnPermissionPolicy::UnattendedReject`일 때 `extra_readable_dirs`에 대해 `--add-dir`과 `Read(//.../skills-readonly/**)`만 허용하고 `Edit`/`Write`는 절대 허용하지 않는다.
   - `CodexAdapter` (`providers/codex.rs`): Turn 1에서 고정 경로 `<data_dir>/skills-readonly`를 `--add-dir`로 전달하고, `codex exec resume` 연속 턴에서도 동일 고정 경로가 유지됨을 검증한다.
   - `AgyAdapter` (`agy_acp.rs`): `state.readable_dirs`에 `extra_readable_dirs`를 반영하고, `ReadOnly` 및 `Supervised` ACP `session/request_permission`에서 `readable_dirs` 하위 파일의 `read`만 `allow_once`로 허용하며 `edit`/`write` 등 쓰기·실행 요청은 `reject_once`를 유지한다.

## 4. Class A / Class B 책임 경계 및 Unship Trigger (`ADR-0002 §2.3`)

- **Class A 영구 코어**: 내장 릴리스 SHA-256 digest 자가 검증(`reviewed_releases()`, `server-rs/crates/af-skill-bundle/src/registry.rs:181-194`; Ed25519 서명 검증은 계획, 미구현 — §5), 심볼릭 링크 차단 및 `0o444` 스테이징 무결성·변조 복원, 3프로바이더 읽기 전용·쓰기 금지 경계, `afdesk_work_items` 외 세션 MCP 차단.
- **Class B 삭제 가능한 하네스 (`AFDESK_B_OFF=1` 게이트)**: `ensure_readonly_staged_skills_dir` 자동 주입, `format_auto_skills_index_section`, `SkillDeliveryMode::StagedIndex` 턴 프리픽스 주입.
- **Unship Trigger**: 3프로바이더가 네이티브 서명 검증 온디맨드 스킬 인덱스를 비대화형 전 경로에서 호스트 보완 없이 동일하게 제공하고, 봉인 코퍼스(`S1`/`S2`) 평가에서 호스트 1줄 목차 제거 후에도 `100%` 규칙 준수율과 동등 지연 시간이 확인되면 Class B 목차 주입을 제거한다.

## 5. 개정 기록

### 2026-12-31 · #4794 작업자 선택과 파일 조회

`CONTRACTS.md` §7.6을 따른다. 선택형 목록은 배포·승인 시 고정한 메타데이터로 만든다. 작업자가 본문을 요청하기 전에는 실행 폴더에 본문과 참고 파일을 복사하지 않는다. 서버의 키워드 순위와 선택형 전문 폴백을 제거한다. 직접 지정 전용 항목과 아래 #2088의 제한은 유지한다. 등록된 모든 제공자가 같은 검증과 요청별 조회를 제공하면 Class B의 별도 목차를 제거한다. 권한·무결성 검사는 유지한다.

### 2026-12-20 · [#2088](https://github.com/chonamdoo/agentflow-desk/issues/2088) Desk 세션의 일반 원칙 선택

- 비교 실험에서는 일반 원칙 8개와 점검 10개를 추가해도 채점 결과가 같았다. 같은 점수를 받은 구현도 실패 반환값을 다르게 처리했다. 이 결과만으로 모든 작업에서 원칙의 효과를 판단할 수 없다.
- Desk는 사용자가 `/skill:coding-and-review-principles` 또는 세션 고정 목록으로 지정할 때 이 스킬을 선택한다. 자동 선택 개수와 용량을 계산하기 전에 후보에서 제외한다. 사용자가 지정한 순서를 지킨다. 자동 로드를 꺼도 프로젝트 지침과 직접 지정한 스킬은 유지한다. `AFDESK_B_OFF=1`은 기존처럼 스킬 전달 전체를 끈다.
- 프로젝트의 `.agent-flow/INSTRUCTIONS.md`에는 실패를 알리는 방식, 실패 시 금지할 상태 변경, 여러 오류가 겹칠 때의 검사 순서를 명시한다. 해당 동작은 프로젝트 시험으로 확인한다. 프로젝트별 실패 규칙을 공통 프롬프트에 복사하지 않는다.
- 이 선택 정책은 Desk 세션의 Class B 보완이다. 명령줄 검증기와 스킬 원본은 그대로 유지한다. 공용 선택기가 직접 지정한 스킬과 자동 후보를 구분할 수 있게 되면 SK-2와 SK-5를 확인한 뒤 Desk의 별도 후보 처리를 제거한다.

### 이전 기록

- **2026-12-11 ([#669](https://github.com/chonamdoo/agentflow-desk/issues/669) Q5)**: 첫 단락과 §4의 "Ed25519 서명 검증"을 "계획, 미구현"으로 고쳤다.
  - `reviewed_releases()`(`server-rs/crates/af-skill-bundle/src/registry.rs:181-194`)는 내장 락을 파싱하고 `verify_release_files`(`server-rs/crates/af-skill-bundle/src/lock.rs:312-318`)로 SHA-256 digest만 확인한다. `skills/skills.lock.json`에 `signature` 필드는 0건이다.
  - Ed25519 서명 코드는 중앙 스킬 스토어(`server-rs/crates/af-skill-bundle/src/store/signing.rs:1-12`, `server-rs/crates/af-skills-mcp/src/admin.rs:6`)에만 있고, 스테이징 경로에는 연결되지 않았다. 문서는 지우지 않았다(#669 결정 3).
