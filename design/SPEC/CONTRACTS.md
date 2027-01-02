# 계약 (CONTRACTS) — 7판 (최종판)

이 파일이 인터페이스의 유일한 정의다. `M<n>.md`와 `DESIGN.md`는 여기의 이름을 쓰기만 한다. 서로 다르면 이 파일이 맞다.

- 줄 번호의 기준: agentFlow `4543c89fe4902c541be3e45b2d6d5f356f7e63f6`, CodeDen `911551159b30ae44367c1cea5f2ba3fa9f755346`. **구현 브랜치는 agentFlow `main`(`42d85f39` 이상)에서 가른다.** 줄 번호가 어긋나면 함수 이름으로 찾는다.
- 표기: `af:` = agentFlow의 `crates/` 아래 경로, `cd:` = CodeDen 저장소 경로.
- 단위 표시: (M1) …은 그 항목이 들어오는 단위다. 표시가 없으면 M0다.
- **구조 한 줄.** 상태를 바꾸는 것은 `af` 동사뿐이다. CLI는 `af`다(`afx`는 같은 실행 파일의 별칭). 데스크톱(M1)은 `af`를 부르고 `af status`를 읽는다.
- **같은 동작.** 앱은 CLI를 감싼 것이고, 터미널에서 같은 명령을 치면 같은 실행 파일이 같은 상태를 같은 바이트로 바꾼다. "Codex 앱과 Codex CLI처럼." 정의와 규칙은 §7.5, 기계 층과 프로젝트 층은 §25다.
- **7판이 마지막 설계 회차다.** 이 뒤의 변경은 `IMPLEMENTER-GUIDE.md` §8의 설계 변경 절차로만 한다.

---

## 0. 고장 모델 — 무엇을 견디고, 무엇에 기대고, 그 밖에서는 무엇을 약속하는가

"중단은 막히지 않는다"는 이 절의 뜻으로만 쓴다. 뒤의 모든 절차와 시험은 이 절에서 나온다. 모델(`../model/src/bin/abort_model.rs`, `../model/src/bin/gates_model.rs`)의 공정성 가정 F1–F5와 같은 내용이다. **7판에서 네 곳을 좁히고 밝혔다**: 접수의 시점(내구화까지), 멈춘 감시자, 후속 호출의 위치(범위 밖), 등급 C·D에서의 접수.

**접수의 정의.** 취소가 접수됐다는 것은 **표지가 공개되고 그 디렉터리가 `fsync`된 것**이다(§2.3). 명령이 종료 코드 0이나 4를 돌려줬으면 접수됐다. 그 전에 끊긴 취소는 접수되지 않았을 수 있다. 그때는 run이 그대로 보이고(프로세스는 0이다) 다시 누르면 된다.

**견디는 고장**(이 안에서 일어난 결함은 설계의 결함이다)

| 고장 | 견디는 범위 |
|---|---|
| 프로세스의 죽음(SIGKILL, OOM) | af의 어떤 프로세스든(중단 명령, 감시자, 감독자, 진행 동사, starter), 워커와 그 후손이든. **몇 개든, 동시에든, 어느 단계에서든.** 안전(§M0의 I1–I10)은 무조건 성립한다. 수렴은 아래 진행 가정 아래에서 성립한다 |
| 멈춤(SIGSTOP, 응답 없음) | lock이나 commit gate를 쥔 af가 멈춘 경우와 **감시자가 멈춘 경우**. 둘 다 커널 증거로 확인해 끝낸다(§6.5, §6.6의 "감시자의 유효성"). "pid가 살아 있다"는 "나아가고 있다"가 아니다. 등급 A는 그 증거(`/proc/locks`, `/proc/<pid>/stat`)를 읽을 수 있어야 한다(§4.1) |
| 전원 장애, 재부팅 | **접수된 취소는 남는다**(표지가 디스크에 있다). 재부팅 뒤 범위가 사라진 것은 "비었다"다. 영수증과 요청 파일은 `boot_id`로 낡은 것을 가린다. 사용자 systemd의 일회성 타이머는 재부팅을 넘기지 못한다. 그래서 재부팅 뒤에 남는 일은 **원장 기록과 파일 정리뿐**이고(프로세스는 0이다), 그것은 진행 가정의 호출이 한다 |
| 저장 장치 | 표지를 공개하지 못하면 취소는 **접수되지 않은 것**이다(종료 코드 1 또는 3, 바뀐 것 없음). 표지는 보이는데 디렉터리 `fsync`가 실패하면 취소는 **효력이 있고**(모두가 보이는 표지를 따른다) 명령은 4와 `pending: intent_durability`를 낸다. 조정이 `fsync`를 다시 한다. 표지 뒤의 원장 쓰기 실패는 프로세스 0을 막지 못하고, 기록은 공간이 생긴 뒤 다음 조정이 한다. 손상된 원장은 끝 표지로 끝낸다. 읽을 수 없는 원장은 `pending`으로 남고 보인다 |
| 시계 | 안전은 시각을 쓰지 않는다. 기한은 단조 시계다. lock 보유 나이는 `CLOCK_BOOTTIME`으로 잰다. 벽시계가 뛰어도 결과가 같다 |

**환경의 가정**(등급 A). cgroup v2의 `cgroup.kill`·`cgroup.freeze`·`cgroup.events`, Landlock, 읽을 수 있는 `/proc/locks`, `rename`과 `link`가 원자적이고 `flock`과 디렉터리 `fsync`가 되는 로컬 파일시스템, 그 run을 다루는 프로세스가 모두 같은 uid.

**진행 가정**(수렴과 활성은 이것에 기댄다). 고장은 언젠가 멈춘다. 그 뒤, 정리가 남은 저장소(전체 보류라면 등록된 저장소 가운데 **어느 하나**)에서 **범위 밖의 af 호출이 한 번 온다**: 사람이 터미널에서 부른 lock을 잡는 아무 동사, OS 타이머, 데스크톱의 주기 호출 가운데 무엇이든. 그 한 번이면 충분하다(스스로 끝내지 못하면 감시자에게 넘긴다, §6.6).

- **범위 안에서 온 호출은 이 가정을 채우지 못한다.** 워커 잎, task 잎, control 잎, 역할 범위, 시작 범위 안의 af는 cgroup 파일에 쓸 수 없으므로 sweep을 하지 않고 감시자를 떼지 않고 승격하지 않는다(§5.3). 워커가 `af continue`를 아무리 불러도 그것으로 취소가 끝나지는 않는다. 그 run에 살아 있는 감독자가 있으면 그 감독자가 이어받는다(§4.5).

**그 밖**(견디지 않는 것)

| 경우 | 왜 |
|---|---|
| 이어받을 주체가 모두 죽었고(또는 멈췄고) 범위 밖의 호출도 오지 않는다 | 진행 가정이 깨졌다 |
| 다른 uid의 프로세스가 lock이나 gate를 쥐고 있다 | 끝낼 수 없다 |
| 파일시스템이나 커널의 결함, 네트워크 파일시스템, `fsync`를 거짓으로 보고하는 저장 장치 | 환경의 가정이 깨졌다 |
| 일부러 범위를 벗어나려는 워커(§5.4의 한계) | 이미 떠 있는 다른 서비스에 부탁해 만든 프로세스는 담기지 않는다 |
| 같은 OS 사용자의 범위 안 프로세스가 `af` 동사를 우회해 pin 입력·선언 파일에 직접 씀(`DC-1b`) | cgroup 범위는 프로세스 수명 관리이며 OS 사용자 파일 격리가 아니다(`DESIGN.md` §9.2 `G7`). `af` 쓰기 동사는 M0(`DC-1a`)에서 거부하지만, 같은 UID의 파일 직접 쓰기 차단(및 `role-pm`의 `control.jsonl`과 `*-staging.*` 경로 분리)은 **M7 러너 격리(`G7`)** 범위다. 그때까지 M7 자기 개선 루프의 `staged` 이상 승격 경로는 켜지 않는다 |
| 범위 안의 프로세스가 범위 밖에서 나중에 실행될 코드를 심는 것(셸 설정, 저장소 스크립트 등) | 같은 OS 사용자로 실행되는 작업 트리·환경은 M0 범위 격리(`§5.4`)의 밖이며 M7 러너 격리(`G7`)가 다룬다 |
| 등급 C·D에서의 "프로세스 0"(§21), 등급 D에서 `flock`을 잡고 보유자 기록을 쓰기 전에 멈춘 gate 보유자 | 커널 증거가 없다. 그때 취소는 **접수되지 않고**(3) 그 사실이 보인다 |
| 범위 설정 없이 시작한 run과 요청(`scope.json` 없음) | 게이트를 지난 프로세스가 없으므로 run의 보증은 그대로다. 다만 시작 전 취소에서 죽은 starter의 후손은 담기지 않는다(§3.5) |

**그 밖에서의 약속.** 수렴하지 않은 상태는 **반드시 보인다**: `af status --board`의 `cleanup.pending`·`cleanup.recovery`와 `requests[].cleanup`, `af doctor`의 "정리 대기" 목록(`--all`이면 등록된 모든 저장소와 역할 범위). 그리고 가정이 회복된 뒤 사람이 **`af reconcile --all` 한 번**을 부르면 끝난다. 이 둘이 수락 기준이고 시험이 있다(`M0.md` X28 (c), M0-9).

**이 설계가 더 고쳐질 때.** 구현 중에 이 절의 안쪽에서 반례가 나오면 `IMPLEMENTER-GUIDE.md` §8의 설계 변경 절차를 따른다(모델을 먼저 고친다).

---

## 1. 경로와 이름

| 이름 | 뜻 |
|---|---|
| `<common>` | 대상 저장소의 git common 디렉터리 |
| `<state>` | af의 상태 뿌리(`af:af-install/src/state_root.rs:63-82`의 순서) |
| run 디렉터리 | `<common>/agent-flow/runs/<run>/`. 안에 `ledger.jsonl`, run lock 파일(지금 코드의 것), `ledger.lock.owner`(§6.5), `commit.gate`(§2.3), `abort.intent`(§2.3), `aborted.json`(기존의 끝 표지), **`scope.json`(§4.2. 그 run의 범위 위치)**, `scope/<잎>.json`(영수증, §4.4), `guard.lock`·`guard.pid`, `timer.unit`(§6.6) |
| 저장소 제어 원장 | `<common>/agent-flow/control.jsonl`. lock은 `control.lock`, 보유자 기록은 `control.lock.owner` |
| 전체 제어 원장 (M1) | `<state>/control.jsonl` |
| 워크트리 | 원장의 `ws.allocated`에 등록된 통합 워크트리(보통 `int-<run>`. 기존 것을 다시 쓸 수 있다, `af:af-cli/src/start.rs:3418`). 그 git 디렉터리는 `git -C <워크트리> rev-parse --absolute-git-dir`로 얻는다 |
| 범위 설정 | 틀은 `<state>/scope.json`(`af scope init`이 만든다). **권위 있는 것은 run마다의 `<run 디렉터리>/scope.json`**이다(§4.2) |
| 범위 | cgroup `<뿌리>/run-<run>/` |
| 잎 | 범위 아래의 cgroup. `worker-<attempt>`, `verify-<seq>`, `provision-<seq>`, `review-<seq>-<n>`, `control-<pid>`(§5.2) |
| 시작 범위 | cgroup `<뿌리>/start-<request_id>`(§4.6). genesis 전의 starter와 그 후손이 든다 |
| kit | 저장소마다의 설치본 `<common>/agent-flow/kit/`(`bin/af`, `kit.json`). 기준 코드의 `af install`이 넣는다(§14, §25) |
| `project.json` (M1) | `<common>/agent-flow/project.json`. 그 저장소가 등록된 상태 뿌리(§25.1) |
| 영수증 | `<run 디렉터리>/scope/<잎>.json`(§4.4). 상태 뿌리가 아니라 run 디렉터리에 둔다 |
| `afx` | `af`를 가리키는 심볼릭 링크. `argv[0]`으로 동작이 달라지지 않는다 |
| origin | run과 시작 요청의 꼬리표. `^[a-z]+:[A-Za-z0-9_-]{1,64}$`(`af:crates/af-cli/src/control.rs` `valid_origin`). 카드는 `card:<id>`, 봇 위임은 `bot:<stepId>`(§26.2), 공장 루프의 GitHub 이슈는 `issue:<번호>`(§7.7, `<번호>`는 양의 십진 정수) |

---

## 2. 원장 레코드

봉투, 해시 체인, 단일 기록자, "덧붙이기는 파일 전체의 rename"은 지금 코드 그대로다(`af:af-cli/src/store.rs`).

**호환 방침**(기준 코드의 사실에서 나온다). 기준 코드의 레코드 구조체는 모르는 필드를 거절하고(`#[serde(deny_unknown_fields)]`, `af:af-core/src/record.rs`), 모르는 레코드 종류는 오류다(`parse_payload`, `record.rs:2276`). 그래서:

1. 새 필드는 전부 선택이다. 구조체에 `#[serde(default, skip_serializing_if = "Option::is_none")]`로 더한다. **값이 없으면 쓰지 않는다.** `--origin` 없이 시작하고 취소하지 않은 run의 원장은 옛 판과 바이트가 같다.
2. 옛 원장을 읽을 때의 기본값: `origin`·`request_id` 없음. `run.aborted`의 `cause` 없음은 `"user"`, `via` 없음은 `"command"`.
3. 새 필드나 새 레코드가 있는 원장을 **옛 판의 af는 읽지 못한다**(손상으로 본다). 이것은 받아들인다. 대신 한 run을 다루는 af는 전부 같은 판이어야 한다: §5.4(워커의 PATH), §14(실행 파일 고정과 relay).
4. 레코드를 더하는 곳은 `af:af-core/src/record.rs`(구조체, `parse_payload`)와 `af:af-core/src/next.rs`(새 레코드가 결정에 주는 영향)다. 패키지마다 적는다.

### 2.1 run 원장

| 레코드 | 더하는 것 | 쓰는 것 |
|---|---|---|
| `run.created` | `origin?`, `request_id?`, (`afdesk/6`) `review_floor?: "single"`(바닥이 `single`일 때만 쓴다. 없으면 `cross_provider`로 읽는다, §15.2) | `af start --origin --request-id`, (`afdesk/6`) `af start` |
| `run.aborted` | `cause?: "user" \| "hold"`, `via?: "command" \| "promotion"`, `hold_gen?` | `af abort`, 승격(§6.5) |
| `run.paused` (M1) | 새 레코드. `cause`, `hold_gen?` | `af pause` |
| `run.resumed` (M1) | 새 레코드. 같은 덧붙이기에서 `attempt.reserved{cause: "resume", nonce, supersedes_attempt}`를 함께 쓴다(`AttemptCause`에 `Resume`을 더한다, `record.rs:597`) | `af resume` |
| `bundle.pinned` (`afdesk/5`·`afdesk/12`, ADR-0007) | `graph.definition?: Graph` (`#[serde(default, skip_serializing_if = "Option::is_none")]`, `af_core::graph::Graph` 정본 JSON). 내장 7종 그래프는 `None`으로 생략해 `afdesk/1..4` 원장과 바이트 동치를 유지한다 | `af start` (커스텀 v2 YAML 조합: `pr`는 `afdesk/5`, `report`는 `afdesk/12`) |

- **세션 task.** genesis가 `attempt.reserved{attempt: 1, cause: "initial"}`을 쓰는 task다. 보통 `t1`, fan-out 그래프에서는 `_run`(`af:af-cli/src/start.rs:3731-3745`).
- **`bundle.pinned.graph.definition` 복원 규칙 (`afdesk/5`·`afdesk/12`, ADR-0007, 모델 14).** `State::graph()`(`af:af-core/src/next.rs`)는 `definition`이 없으면 `graph::builtin(&id, version)`을 확장하고 `exp.digest() == digest_expanded`를 확인한다. `definition`이 있으면 이를 파싱·`graph::expand`·정적 검증(`V01`–`V18`, `V20`–`V21` — `V07`, `V10r`, `V11`, `V12`, 정책 해석값 `rounds_max <= 10`을 포함한 `V14`, `V21` 포함)한 뒤 `exp.digest() == digest_expanded`를 검증하며, 불일치·검증 실패 시 `Blocked::BundleInvalid`로 fail-closed 정지한다. 실행 중 디스크 YAML 수정은 무시한다(모델 14 `I4`). 범위는 닫힌 `Kind` 17종 / `EdgeClass` 5종 v2 YAML 1.2(`af-decl/src/yaml.rs`)에 한정하며 v1 `default.yaml`/`full-feature.yaml` 자유 `routes`/`pause_after` 실행은 포함하지 않는다. `afdesk/12`에서 `V12`는 커스텀 `disposition: report` 그래프에 `Kind::Findings`와 `Kind::Approval`을 허용하되, `disposition: pr` 그래프에서는 두 노드를 계속 거절하고 `fan_out`·`integrate`·`ci_watch`·`subgraph`·`exec`도 계속 거절한다(`I6`). 커스텀 `disposition: report` 그래프는 `V10r`(모든 `done` 경로가 `findings`와 `approval`을 지나며, `findings`·`approval` 뒤 `done` 전에는 `moves_head()` 노드가 없는 보고 전용 구조)과 `V11`(모든 `approval` 노드의 `authorized_by_allowed`가 `{human}`의 비어 있지 않은 부분집합이고 `ci: block`이며 `display`가 같은 그래프의 `findings` 노드를 가리키고, `Kind::Findings`의 선택 필드 `doc_gates`가 있으면 불리언이어야 함, `I5`)을 통과해야 한다. `doc-stage1`에서 복제한 커스텀 문서 워크플로우는 선택 불리언 파라미터 `findings.doc_gates: true`를 쓸 수 있으며 내장 7종 그래프의 다이제스트는 바뀌지 않는다. 커스텀 PR 흐름은 유한 rework(`V14`) + `review → spec_check → done`으로 완료한다. `abort.intent`/`commit.gate` 배타성(`I1`·`I2`)은 변하지 않는다.
- `run.aborted`와 `run.done`은 끝 레코드다. 그 뒤에 어떤 레코드도 쓰지 않는다. 코딩 실행의 유일한 완료 진실은 `af` run 원장의 `run.done`이며, 비코딩 Desk 봇 산출물 영수증(`deliverable.sealed`)은 별도 도메인이다(§26).

### 2.2 제어 원장 (저장소와 전체)

새 파일이고 새 해석기(`af:af-cli/src/control.rs`)가 읽는다. run 원장의 해석기와 섞이지 않는다. 첫 레코드는 `control.created{schema: 1, scope: "repo" | "global"}`.

| 레코드 | 필드 | 쓰는 것 |
|---|---|---|
| `start.requested` | `request_id`, `origin`, `run`(이 요청이 만들 run의 id. **요청 때 미리 만든다**), `title?`, `provider?`, `scope_root?`(§4.6), `by`(주체의 종류만, §5.3) | `af start --request-id` |
| `start.cancelled` | `request_id`, `cause` | `af abort --request`·`--origin`(run이 아직 없을 때). "묘비" |
| `pr.opened` | `run`, `sha`, `url`, `number` | `af publish` |
| `pr.merged` (M2), `hold.set`·`hold.drained`·`hold.cleared` (M1, M3), `project.added`·`project.removed`·`project.config` (M1, M2), `host.claimed` (M1) | §15.2 | |

### 2.3 취소 의사 표지와 commit gate

- **표지.** 파일 `<run 디렉터리>/abort.intent`. 내용은 한 줄 JSON `{"schema":1,"run":"<run>","cause":"user","by":"<주체의 종류>"}`(`cause`는 `"user"` 또는 `"hold"`, `by`는 주체의 종류만, §5.3의 (2)).
- **공개와 접수.** 같은 디렉터리에 임시 파일(`abort.intent.<pid>.<시작 시각>.tmp`)을 쓰고 `fsync`한 뒤 commit gate를 쥔 채 `link()`로 `abort.intent`라는 이름을 붙인다. `EEXIST`는 성공이다. 임시 파일은 지운다. **gate를 쥔 채 디렉터리를 `fsync`하고 돌아온 때가 접수다**(7판, 모델 9). **빈 표지나 반쯤 쓴 표지는 생기지 않는다.** `link()`는 됐는데 디렉터리 `fsync`가 실패하면 표지는 이미 보이므로 절차를 계속하고 종료 코드 4(`pending: intent_durability`)로 끝난다(조정의 0번이 그 `fsync`를 다시 한다, §6.2). `link()`와 임시 파일 삭제 사이에 죽으면 임시 파일이 남는다. 이름의 pid와 시작 시각의 프로세스가 살아 있지 않은 임시 파일은 조정이 지운다(§6.2의 8).
- **commit gate.** 파일 `<run 디렉터리>/commit.gate`의 flock이다. 두 곳만 잡는다.
  - 원장에 덧붙이는 쪽: `[표지가 있는지 확인 → rename]` 동안만. 표지가 있고 쓰려는 것이 `run.aborted`가 아니면 rename하지 않는다(§6.5).
  - 표지를 공개하는 쪽: `[link() → 임시 파일 삭제 → 디렉터리 fsync]` 동안만. 1초 안에 못 잡으면 §6.5의 방법으로 보유자를 끝내고 다시 1초.
- **gate를 끝내 못 잡았을 때.**
  - **모든 등급(등급 A·C·D, 7판): 표지를 공개하지 않는다.** 종료 코드 3이고 바뀐 것은 없다(취소는 접수되지 않았다. 다시 부른다). 등급 A에서는 보유자를 커널 증거로 끝낼 수 있으므로(§4.1) 이 경우는 고장 모델의 밖(다른 uid의 보유자)에서만 생긴다. 등급 C·D에서도 gate 없이 공개하지 않는다(§21).
- **승자 규칙.** 원장의 순서가 정한다. `run.done`의 rename이 표지의 `link()`보다 먼저면 완료다. 표지가 먼저면 그 뒤로는 `run.aborted` 말고 어떤 레코드도 커밋되지 않는다.
- 표지는 지우지 않는다.

### 2.4 run의 바라는 상태 (계산)

```
desired(run):
  1. 원장에 run.aborted 가 있다, 또는 aborted.json 이 있다        → aborted
  2. 원장에 run.done 이 있다                                    → done      (표지가 있어도)
  3. abort.intent 가 있다                                       → aborted   (원장 기록 대기)
  4. 가장 최근의 run.paused 뒤에 run.resumed 가 없다  (M1)        → paused
  5. 제어 원장의 가장 최근 hold.set 에 hold.cleared 가 없다 (M1)  → held
  6. 그 밖                                                     → live
원장을 읽을 수 없으면(권한, 손상): 표지나 aborted.json 이 있으면 aborted, 없으면 "알 수 없음"(진행 동사는 종료 코드 1).
```

`intent_pending(run)` = 표지가 있고, 원장에 `run.aborted`도 `run.done`도 없고, `aborted.json`도 없다.

---

## 3. `af` 명령

### 3.1 종료 코드 (새 명령과 넓힌 부분 공통)

| 코드 | 뜻 |
|---|---|
| 0 | 요청한 일을 했다. 또는 이미 그 상태다 |
| 1 | 오류(입출력, 손상) |
| 2 | 거부. **요청한 일은 하지 않았다.** 다만 그 전에 하게 돼 있는 복구(표지의 승격, 고아 잎 정리, sweep)는 했을 수 있다. 표준 오류 첫 줄이 `af: <§11의 코드>: …`다 |
| 3 | 바쁨. 기한 안에 lock을 잡지 못했다. 요청한 일은 하지 않았다(2와 같은 단서) |
| 4 | 접수됐다. 그러나 정리나 원장 기록이 남았다. 표준 출력에 남은 것과 이어받을 주체(§6.6)가 있다 |
| 75 | (`af --remote`, #135) 원격에 닿지 못했거나 0·1·2·3·4·78 밖의 종료 상태(`ssh` 255, 인터럽트 130, 신호 종료 포함)로 끝났다. 표준 오류에 `{"error":"remote_unreachable","accepted":"unknown"}`. 실패가 아니라 **접수 여부 미확인**이다 |
| 78 | 설정 오류(`scope.json` 없음, 등급 미달, kit가 옛 판). `af doctor`가 설명한다 |

### 3.2 `af scope init`, `af scope exec`, `af work`

```
af scope init [--root <cgroup2 위의 디렉터리>]
af scope exec --run <run> --role worker [--task <task>] --attempt <n>
              [--stdio inherit|pipe] [--status-fd <fd> | --status-file <경로>] -- <argv…>
af work [--run <run>] [-- <argv…>]
```

- `scope init`: §4.2. 사람이 한 번 부른다.
- `scope exec`: §5.1의 게이트를 지나면 잎 `worker-<n>`에서 `<argv>`를 실행하고 감독자로 남는다(§4.5). `--task`를 생략하면 세션 task다.
  - `--stdio inherit`(기본): 자식이 감독자의 표준 입력·출력·오류와 제어 터미널을 그대로 물려받는다. 새 세션을 만들지 않는다. 대화형 프로바이더 CLI가 터미널에서 그대로 돈다. `pipe`는 기존 verify 방식(표준 입력 닫음, 출력 캡처)이고 af 내부용이다.
  - 상태 줄(§5.1의 6단계)은 자식의 `exec`를 허용하기 **전에** 쓴다. 통과: `{"scope":"admitted","run":…,"leaf":"worker-1","pid":…}`. 거부: `{"scope":"refused","code":"<§11>"}`. `--status-fd`도 `--status-file`도 없으면 쓰지 않는다(표준 출력은 자식의 것이다).
  - 종료 코드: 거부 2(`busy`는 3). 통과했으면 자식의 종료 코드(신호로 죽었으면 128+신호).
- `work`: run lock 아래에서 세션 task와 최신 attempt를 읽고, **그 lock을 쥔 채** 같은 게이트를 지난다. `<argv>`를 생략하면 `tools.lock.json`(§14)에서 그 run의 프로바이더(`start.requested.provider`, 없으면 `claude`)의 경로를 띄운다. 인자는 `start.requested.exec_args`다(M2, §15.2. 없으면 인자 없이). 작업 디렉터리는 그 run의 워크트리다. `--stdio inherit`다. 거부는 표준 오류에 `af: <코드>: …`로 내고 종료 코드 2(3)다.

### 3.3 `af tools resolve`

§14.

### 3.4 `af start` (넓힌다)

```
af start … [--request-id <uuid>] [--origin <origin>] [--title <글>] [--provider claude|codex]
           [--composition <이름>] [--model <role=model>]… [--effort <role=level>]… [--managed]
           [--project <id|경로>]                         # (M1) §25.2
           [--host <id>] [--exec-arg <인자>]…            # (M1, M2) §15.2
```

- 현재 `af start --provider`와 `af run-tasks --provider`의 코딩 워커는 `claude | codex` 2종이다([ADR-0002 C-2](../../docs/adr/0002-deletable-harness-working-bots-and-rust-core.md)). `agy`는 비활성이다. 지원하지 않는 공급자, 모델과 공급자의 불일치 또는 실행 환경 미지원은 작업을 배정하기 전에 거절한다. 다른 공급자·모델이나 `unscoped` 세션으로 대체하지 않는다.
- **고르는 규칙과 거절 코드는 §53이다.** 화면, 공장, 워크플로, PM, 위임은 §53.3의 선택 함수로만 코딩 워커를 고른다. 프로바이더를 정하지 못하면 `--provider`를 빼고 부르지 않는다. 시작 자체를 거절한다. 위의 두 이름은 지금 코드의 상태이며 §53.9의 교체 표가 바꿀 자리다.
- **AGY 관리 워커의 승인 조건.** [코어 설계 §8.1과 §33.15](https://github.com/chonamdoo/agentflow-core/blob/5942482d6ecbad63907cdbc19093a92dd6633ab0/docs/design/agent-flow-v2-design.md)를 따른다. 소유자가 승인한 실제 구독 환경에서 활성화할 각 호스트가 M-11·M-12·M-13을 직접 시험하고 **항목별 최소 3회 모두 통과**해야 한다. 같은 플랫폼이어도 다른 호스트의 결과를 재사용할 수 없다. 이번 [#2070 승인](https://github.com/chonamdoo/agentflow-desk/issues/2070#issuecomment-7882855824)은 소유자의 시험용 Mac 한 대에 한하며, 전체 승인 한도는 항목별 최대 3회다. 실패도 횟수에 포함한다. 다른 호스트에서 실측하려면 별도 승인이 필요하다. 버전·실행 파일 경로와 SHA-256·환경·실행별 판정·비용을 남긴다. 실패와 미실행을 숨기지 않는다. 자동 재시도와 CI 호출은 금지한다.
  - **M-11 통신**. `af`가 고정한 `agy acp`(ACP v1, 표준 입출력)에서 시도마다 프로세스와 세션을 하나씩 쓴다. 공식 초기화, 첫 `session/prompt`, 모델 지정·관측, 권한, 인증 오류, 도구 결과와 사용량을 확인한다. 파일 읽기·쓰기와 터미널의 클라이언트 기능은 끈다. `mcpServers: []`를 유지한다. 추가 루트와 미문서 설정에 의존하지 않는다. 보호 경로와 파괴 명령을 검사하고 `allow_once`가 없거나 허용할 수 없으면 `reject_once`로 거절한다. 샌드박스 우회, 예약, 별도 작업 공간을 지정한 하위 에이전트, `manage_task`는 거절한다. 로그인·신뢰 승인·영구 승인을 대신하지 않는다.
  - **M-12 취소**. 긴 명령과 배경 작업에서 `session/cancel` 요청 후 전용 프로세스 그룹을 감독한다. 직접 자식을 회수하고 생존하거나 확인하지 못한 하위 프로세스가 0개일 때만 정지를 인정한다. 신호 전송 성공만으로 정지를 인정하지 않는다.
  - **M-13 격리**. 대상 플랫폼의 격리 경계(macOS Seatbelt 또는 Linux Landlock ABI 6 이상)에서 실행 상태 폴더와 `.git`에 대한 쓰기 차단을 확인한다. 인증 정보를 복사하지 않는다. 설정은 읽기 전용이며 홈 폴더의 쓰기는 실측으로 확정한 경로만 허용한다. 인증 유지와 갱신도 확인한다.
- **활성화 경계.** [ADR-0028 §2.2](../../docs/adr/0028-agy-first-class-provider-and-terms-boundary.md)에 따라 kit 능력 표지 `afdesk/10`과 `af providers --json`의 `enabled`·`measured`(§53.4)를 확인하고 관리형 시작에서만 허용한다. 실측 근거를 반영한 코어 설계 개정이 병합되고, 설치한 `af`와 저장소 kit가 해당 플랫폼에서 실제 워커 배정·격리·실행·취소·수집을 지원해야 한다. 조건을 하나라도 확인하지 못하면 `AGY_SPAWN_ENABLED = false`와 현행 공급자 제한을 유지한다. 모든 플랫폼에서 §14의 `tools.lock.json` 고정 규칙과 ADR-0002 C-2가 해당 워커를 허용하도록 먼저 개정해야 한다. macOS Seatbelt 측정은 격리 시험에만 인정한다. macOS에서 관리 워커를 실행하려면 아래 Linux 전용 `--managed` 계약도 먼저 개정해야 한다. 이 문서 변경만으로 실행을 허용하지 않는다. `tools.lock.json` 고정, 호스트 등록, `unscoped` 대화, `agy -p` 진단과 ACP 연결 성공은 각각 관리 워커의 실행 증거가 될 수 없다. 완료는 해당 실행의 `run.done`으로만 판정한다.
- `--composition`, `--model`, `--effort`, `--managed`는 `af:af-cli/src/start.rs`의 검증 규칙을 따른다: `--effort worker=<level>`는 대응 `--model worker=<model>`이 함께 주어질 때만 허용되며, `orchestrate@1` 조합 또는 `--model worker=...`에는 `--managed`(Linux Landlock ABI >= 6 호스트)가 필요하다.
- **커스텀 v2 YAML 조합 (`afdesk/5`·`afdesk/12`, ADR-0007, #166·#2874):** 내장 7종 그래프 밖의 커스텀 v2 YAML 1.2 조합(`.agent-flow/compositions/<id>.yaml` 등)을 시작할 때는 0단계에서 제어·run 원장에 아무것도 적기 전에 (a) 선택자 문법(`-` 선행·경로 탈출·내장 ID 충돌·`secret_shaped` 등), 엄격 v2 YAML 1.2 파싱 및 `V01`–`V18`·`V20`–`V21`(`V07`, `V10r`, `V11`, `V12`(커스텀 `disposition: report`만 `Kind::Findings`·`Kind::Approval` 허용; `disposition: pr`는 둘 다 거부하고 `fan_out`·`integrate`·`ci_watch`·`subgraph`·`exec` 거부), 선택 `findings.doc_gates: true`, 정책 해석값 포함 `V14` `rounds_max <= 10`, `verify.error -> @blocked`, `V21`, 미지원 필드 거절) 정적 검증을 통과(실패 시 종료 코드 `2` `composition_invalid`, 무기록)하고, (b) 대상 저장소 kit의 능력 표지를 확인한다: 커스텀 `disposition: pr`는 `afdesk/5`, 커스텀 `disposition: report`는 `afdesk/12`가 필요하다(§14·§25.4: kit가 요구 표지 미만이고 끝나지 않은 run이 없으며 기계 층 `af`가 해당 표지를 지원하면 §25.4에 따라 자동 갱신 후 진행하고, 끝나지 않은 run이 있으면 `78` `kit_upgrade_blocked`, 기계 층/relay 대상이 요구 표지를 만족할 수 없으면 — 예: `afdesk/5` kit로 커스텀 `report` 시작 — `78` `kit_too_old`로 무기록 fail-closed). 통과한 0단계 검증 스냅샷(YAML 바이트·프롬프트·확장 그래프)은 `start.requested` 이후 디스크를 다시 읽지 않고 genesis의 `bundle.pinned.graph.definition`으로 직접 고정한다(Step 0→genesis TOCTOU 차단, 모델 14 `I4`). 내장 7종 그래프는 `afdesk/1..4`에서 `definition` 없이 그대로 시작한다.

`--request-id`가 있으면 아래 순서다. 없으면 0·2·6·7의 **검사**는 같고(M1부터. M0에는 보류도 상한도 없으므로 지금 동작 그대로다) 요청 레코드만 쓰지 않는다. 보류와 상한이 어느 길로 시작하든 똑같이 걸리게 하려는 것이다(§7.5).

| 단계 | 하는 일 |
|---|---|
| 0 | **아무것도 적기 전에** 인자를 검증한다: 기준 코드가 genesis 전에 하는 검사(흐름 이름, `secret_shaped`, `af:af-cli/src/start.rs`의 `seal_all`이 부르는 것)를 `--title`, `--reason`, `--exec-arg`를 포함한 모든 글 인자에 먼저 건다. `--request-id`가 있으면 RFC 9562 UUID 문자열(8-4-4-4-12 16진 36자)인지도 여기서 본다(아니면 2). 커스텀 v2 YAML 조합이면 위 선택자·`V01`–`V18`·`V20`–`V21`(`V10r`·`V11`·`V12` 포함) 정적 검증과 `afdesk/5`(`pr`) 또는 `afdesk/12`(`report`) 능력 확인(§25.4 자동 갱신 또는 `78` `kit_too_old` / `kit_upgrade_blocked`)을 여기서 끝내고 검증 스냅샷을 확보해 genesis까지 그대로 전달한다(`start.requested` 이후 디스크 재읽기 금지). 걸리면 2(`composition_invalid` 등) 또는 78이고 제어 원장에 아무것도 남지 않는다. (M1) 등록과 kit: §25.3, §25.4 |
| 1 | 제어 원장 lock(60초) |
| 2 | 보류가 있으면 2(`on_hold`). 그 요청의 묘비가 있으면 2(`start_cancelled`) |
| 3 | 그 요청의 `start.requested`가 있으면 거기 적힌 `run`을 쓴다. 그 run의 genesis가 있으면 lock을 놓고 그 run을 돌려준다(0) |
| 4 | 같은 origin의 가장 최근 `start.requested`가 **다른** 요청이고, (a) run도 묘비도 없거나 (b) **그 run이 끝나지 않았으면**(`desired`가 `aborted`도 `done`도 아니다) 2(`conflict_state`). 카드 하나에 끝나지 않은 run은 하나뿐이다 |
| 5 | `start.requested`가 없으면 run id를 만들어 적는다(범위의 틀이 있으면 `scope_root`도). lock을 놓는다. 표준 출력에 `{"requested":"<request_id>","origin":"<origin>","run":"<run>"}` 한 줄을 내고 flush한다 |
| 5a | **시작 범위에 들어간다**(§4.6). 틀이 없거나 자기가 이미 어떤 범위 안이면 건너뛴다 |
| 6 | 생성 lock(`worktree-create.lock`, 함수 `create_lock`. 4543c89의 `start.rs:4105`, `main`에서는 `:4554` 부근. **기한 60초**, 보유자 기록 `<파일>.owner`)을 잡는다. **잡자마자, 워크트리에 손대기 전에** 제어 원장을 읽어 2번(묘비, 보류)과 3번(그 run의 genesis)을 다시 본다: 묘비나 보류면 2, genesis가 있으면 그 run을 돌려준다(0). 그 run의 시작 journal이 이미 있으면: 보유자 기록의 starter가 살아 있으면 3(`busy`), 죽었으면 journal을 되돌리고(`journal.rs`의 되돌리기 함수. 생성 lock을 쥔 채 부른다. **되돌리기가 `left`를 남기면 journal을 닫지 않고 1로 끝난다**) 계속한다. 그 뒤 지금 코드대로 워크트리와 journal을 만든다. 직접 띄우는 자식(`git worktree add` 등)에는 `PR_SET_PDEATHSIG(SIGKILL)`을 건다 |
| 7 | genesis 직전에 제어 원장 lock을 다시 잡고 **2번과 3번을 다시** 본다. (M2) 상한도 여기서 센다(§16.7). 묘비·보류·상한이면 2로 끝난다. **묘비일 때 starter는 스스로 되돌리지 않는다**(자기가 시작 범위의 구성원이라 "비었다"를 확인할 수 없다. 범위 밖의 취소 명령과 sweep이 되돌린다, §3.5). 보류와 상한일 때는 지금처럼 스스로 되돌린다(취소가 아니므로 경합이 없다). 그 run의 genesis가 이미 있으면 그것을 돌려준다. 아니면 그 lock을 쥔 채 `run.created{origin, request_id}`를 포함한 genesis를 쓰고 놓는다. (`afdesk/6`) 이때 전체 제어 원장의 그 프로젝트의 가장 최근 `project.config.review_floor`를 읽어, `single`이면 `run.created`에 `review_floor: "single"`을 함께 쓴다(§15.2) |
| 8 | 지금의 결과 줄을 낸다. 시작 범위를 떠날 필요는 없다(프로세스가 끝나면 빈다. 빈 범위는 조정이 지운다) |

- **끝내 될 수 없는 요청**(M1). 5단계 뒤에 일시적이지 않은 이유로 거절되면(잘못된 흐름, `dirty_leader`처럼 사람이 고쳐야 하는 것) starter는 제어 원장에 `start.cancelled{request_id, cause: "refused:<코드>"}`를 적고 2로 끝난다. 카드는 `CANCELLED`가 되고 이유가 보인다. `busy`, `on_hold`, `at_capacity`는 일시적이므로 적지 않는다(요청은 `queued`로 남는다). 대기열 루프가 같은 요청을 끝없이 다시 부르지 않게 하는 것이다.
- **시험용 장애점.** `start.final_checked`: 7단계의 재검사를 지난 직후, genesis를 쓰기 전(§13).

### 3.5 `af abort` (다시 쓴다)

```
af abort [--run <run>] [--request <uuid> | --origin <origin>] [--cause user|hold] [--budget <초>]
         [--project <id|경로>]                           # (M1) §25.2
```

- `--run`: §6.4. 완료된 run(`desired == done`)이면 표지를 공개하고 범위를 끝낸 뒤(남은 워커가 끝난다) 원장에 쓰지 않고 0으로 끝난다(표준 출력 `{"already":"done"}`).
- `--request <uuid>`: 제어 원장 lock 아래에서, 그 요청의 run에 genesis가 있으면 lock을 놓고 `--run`과 같이 한다. 없으면 **묘비를 적고 놓는다(여기가 접수다)**. 그 뒤, 범위 밖에서 불렸으면:
  1. 그 요청의 시작 범위(§4.6)가 있으면 끝내고 `populated 0`을 기다린다. starter와 그 후손(`git worktree add`, 훅)이 모두 끝난다.
  2. 생성 lock을 잡는다(남은 예산까지. §6.5의 보유자 종료 포함).
  3. `start.requested.run`의 시작 journal이 남아 있으면 되돌린다. **`left`가 남으면 journal을 닫지 않는다**(`pending: start_journal`).
  - 시작 범위가 없는 요청(틀 없이 시작, 범위 안에서 시작)은 1을 건너뛰고, starter(생성 lock의 보유자 기록)가 죽었을 때만 3을 한다. 살아 있는 starter는 7단계에서 묘비를 보고 끝난다. 그 뒤는 sweep이 되돌린다. 이 경우 죽은 starter의 후손은 담기지 않는다(§0의 "그 밖").
  - 명령이 묘비 뒤에 죽으면 sweep이 1–3을 한다(§6.6).
- `--origin <origin>`: 같은 lock 아래에서 그 origin의 **가장 최근 `start.requested`**를 찾아 `--request`와 같이 한다. 없으면 2.
- **범위 안에서 부르면**(§5.3으로 안다): 표지(또는 묘비)만 공개하고 종료 코드 4로 끝난다. cgroup 파일에 쓰지 않는다. 그 run의 감독자가 이어받는다(§4.5).
- `--budget`: 이 명령이 쓸 총 시간(기본 20초). §12.
- 종료 코드: 0 수렴. 4 접수됐고 남은 것이 있다. 1 표지조차 공개하지 못했다. 3 commit gate를 못 잡았다(접수되지 않았다).
- **relay하지 않는다**(§14).

### 3.6 `af reconcile`

```
af reconcile [--run <run> | --all] [--project <id|경로>] [--timeout <초>] [--end-workers] [--rearm]
```

§6. 출력은 §6.3. 종료 코드: 0 남은 것 없음, 4 남음. relay하지 않는다.

- `--run`: 그 run 하나.
- `--all`: **대상 저장소의 모든 run과 요청.** M0에서 대상 저장소는 현재 디렉터리의 저장소다. (M1) 등록된 프로젝트가 있으면 `--all`은 **등록된 모든 저장소와 지금 디렉터리의 저장소, 그리고 역할 범위와 전체 보류의 의무**까지 돈다(§25.2). `--project <p> --all`은 그 저장소만이다. "사람이 `af reconcile --all` 한 번"(§0)은 어느 디렉터리에서 부르든 같은 뜻이다.

### 3.7 `af status --board` (새 출력)

기준 코드의 `af status`(`parse_status`, `af:af-cli/src/lifecycle.rs:1915`)의 기존 출력은 건드리지 않는다. 기계가 읽는 새 출력을 더한다.

```
af status --board [--run <run>]
```

표준 출력에 JSON 객체 **하나**를 낸다.

```jsonc
{ "schema": "af-board/1",
  "runs": [ { "run": "…", "desired": "live", "intent_pending": false,
              "origin": "card:demo", "request_id": "…",
              "attempt": { "task": "t1", "n": 1 },
              "waiting_on": "none",                    // none | human_approval | human_decision | spec
              "scope": { "frozen": false,
                         "leaves": [ { "leaf": "worker-1", "members": 3, "supervisor_alive": true } ] },
              "cleanup": { "pending": [], "recovery": [] },   // §6.3, §6.6
              "lock": { "held": false },               // { "held": true, "pid": 1, "verb": "continue", "age_s": 3 }
              "card_state": "WORKING" } ],             // §8
  "requests": [ { "request_id": "…", "origin": "card:x", "run": "…", "title": "…", "provider": "claude",
                  "state": "queued",
                  "cleanup": { "pending": [], "recovery": [] } } ],   // genesis 가 없는 요청만. state: queued | cancelled. 묘비가 있는데 journal 이 남았으면 pending 에 start_journal
  "prs": [ { "run": "…", "sha": "…", "url": "…", "merged": false } ],
  "scope": { "grade": "A", "root": "…" },
  "self": { "exe": "…", "sha256": "…", "version": "…" } }   // relay 뒤 실제로 이 명령을 처리한 실행 파일
```

- `--run`을 주면 `runs`에 그 run 하나만 있다.
- **읽기만 한다.** lock을 잡지 않고 조정하지 않는다.
- `supervisor_alive`와 `cleanup.recovery`의 "살아 있다"는 §6.6의 뜻이다(멈춘 것은 세지 않는다). `cleanup.pending`의 이름은 §6.3.
- (M1) `--project <id|경로>`를 받는다(§25.2). 필드가 더해진다(§19). **호스트가 판단에 써도 되는 필드와 표시 전용 필드의 구분은 §19의 표다.**
- 완료 sha는 기존의 `af status --run <run> --summary`가 낸다: `jq -r .summary.sha`(`af:af-cli/src/summary.rs:127`).

### 3.8 `af publish`

```
af publish --run <run> [--base <브랜치>] [--draft]
```

`run.done`이 있을 때만 한다(아니면 2). 완료 sha(§3.7의 `.summary.sha`)를 브랜치 `af/<run>`으로 push하고 `gh pr create`를 부른다. 성공하면 제어 원장에 `pr.opened`. 제어 원장에 그 run의 `pr.opened`가 이미 있으면 그것을 내고 0. `gh`가 없거나 인증이 없으면 1이고 아무것도 적지 않는다.

### 3.9 (M1 이후) `af pause`, `af resume`, `af hold`, `af project`, `af state-root`, `af install`, `af merge`

§16, §25.

### 3.10 `af doctor` (넓힌다)

```
af doctor [--all] [--project <id|경로>]
```

출력에 더한다.

- **`pending_cleanup: [{run 또는 request_id 또는 role, pending, recovery}]`**: 정리가 남은 것 전부(§0의 "보인다"). `--all`이면 등록된 모든 저장소와 역할 범위(§18.1), 전체 보류의 미이행(§17).
- `scope: {grade, root, can_freeze, can_kill, lock_evidence, containment: "landlock" | "none"}`, `recovery: {timer: true|false}`(§6.6), `self: {exe, sha256, version}`.
- (M1) `state_root: {resolved, source: "env" | "xdg" | "home", pinned, mismatch: true|false}`(§25.1), `project: {id, registered}`, `kit: {version, digest, capabilities, differs_from_machine, upgradable}`(§25.4). `--all`이면 프로젝트마다 낸다.
- 보증 밖인 것의 목록(`limits`): 범위 밖의 호출 없음, 틀 없이 시작한 run, 등급 C·D. (M0에서는 managed task도. M2에서 빠진다.)

### 3.11 `af remote`와 `af --remote` (UD7, #135)

원격 `af` 호출은 core(`af:af-cli`)가 소유하는 얇은 전달 경로 하나다. Desk나 서버 쪽에 별도의 원격 해석 층을 두지 않는다.

```
af remote add <별칭> --ssh <user@host> [--af <원격 af 의 절대 경로>]   # ~/.config/af/remotes.json (비밀 없음)
af remote list
af remote remove <별칭>
af --remote <별칭> <동사> [인자…]
```

- **분기 시점.** 상태 뿌리 탐색·relay·sweep보다 **먼저** 갈라진다. 로컬 `af` 상태를 읽거나 쓰지 않는다(호출 뒤 로컬 상태 뿌리에 새 파일 0).
- **실행과 `argv` 보존.** `ssh`를 **자식으로 띄우고 기다린다**(`exec`로 바꾸지 않는다). 각 인자를 POSIX 작은따옴표(`'` → `'\''`)로 감싸 `<원격 af 경로> <감싼 argv…>` 한 줄로 넘긴다. 자동 재시도는 없다.
- **지원 동사 목록.** `status`, `doctor`, `replay`, `state-root`, `start`, `abort`, `pause`, `resume`, `hold`, `reconcile`, `publish`, `merge`, `project`, `host`, `gc`. 자식의 종료 코드를 그대로 돌려주는 `scope`·`work`(§3.2)와 `tools`는 로컬에서 종료 코드 `2`(`remote_verb_unsupported`)로 거절한다.
- **종료 코드.** 원격 `af`가 `0`, `1`, `2`, `3`, `4`, `78`로 끝나면 그대로 낸다. **그 밖의 값은 전부 `75`로 옮긴다**(`ssh` 오류 255, 인터럽트 130, 신호 종료 포함). 이때 표준 오류에 `{"error":"remote_unreachable","accepted":"unknown"}`을 쓴다. `75`는 실패가 아니라 접수 여부 미확인이다.
- **스트림과 대상 저장소.** 표준 출력과 표준 오류를 그대로 흘린다(pty가 없으면 섞지 않는다). `--project` 같은 인자를 덧붙이지 않는다(SSH 기본 작업 디렉터리가 저장소가 아니면 원격 `af`의 거절이 그대로 온다).
- **로컬 주체 판정과 pty·환경 규칙.** §5.3의 (3)을 따른다.
- **응답 유실 시 재시도(대상 고정).** `af --remote`는 스스로 `request_id`를 만들지 않는다. `start --request-id <uuid>`, `abort --run <run>`, `abort --request <uuid>`만 같은 대상으로 다시 낼 수 있다. `abort --origin <origin>`은 부를 때마다 가장 최근 요청을 찾으므로 응답 유실 뒤 다시 내지 않는다.

---

## 4. 실행 범위

### 4.1 등급 (이 표가 유일한 정의다)

| 등급 | 조건 | 끝내기 | "프로세스 0"의 근거 | lock 보유자 확인 | 단위 |
|---|---|---|---|---|---|
| A | 범위의 뿌리가 쓸 수 있는 cgroup v2이고 `cgroup.kill`·`cgroup.freeze`·`cgroup.events`가 있다. **`/proc/locks`를 읽을 수 있다.** Landlock을 쓸 수 있다. 호출자가 root든 위임받은 사용자든 같다 | `cgroup.kill` | 커널(`cgroup.events`의 `populated 0`) | `/proc/locks` | M0 |
| C | 위 가운데 하나라도 없다(Linux) | 프로세스 그룹 신호, cwd 검색 | 보장하지 않는다 | `/proc/locks`(있으면) | M4 |
| D | macOS | 프로세스 그룹 신호, cwd 검색 | 보장하지 않는다 | 없다(보유자 기록만) | M4 |

"B"라는 등급은 없다. M0는 등급 A에서만 돈다. 아니면 `af scope init`이 무엇이 없는지 말하고 78로 끝나고, `af scope exec`도 78이다.

- **헤드리스 호스트(상시 운영 VM)의 등급 A 배치 (#135, `M4.md` K16).** 일반 사용자 `afdesk`에 `loginctl enable-linger afdesk`를 켜 사용자 매니저(`user@<uid>.service`)가 부팅 시 로그인 없이 뜨고 로그아웃 뒤에도 유지되게 한다(root로 돌리지 않는다). `af scope init --delegate`가 사용자 매니저 안에서 `afdesk-root.service`를 설치하며, Desk 서버(`afdesk-server.service`)·별도 유닛인 러너(`afdesk-runner.service`)·상시 조정 타이머(`afdesk-reconcile-all.timer`)는 모두 `afdesk`의 **user 유닛**으로, 부팅 가드(`afdesk-bootguard.service`)만 **시스템 유닛**으로 둔다(§24). 등급은 **user 유닛 안**(`systemd-run --user`)과 **SSH 세션** 양쪽에서 모두 A여야 하며 같은 위임 뿌리(`…/user@<uid>.service/…/afdesk-root.service/afdesk`)를 공유해야 한다.

### 4.2 범위의 위치 — run에 고정한다

- **틀.** `<state>/scope.json`: `{"schema":1,"root":"<절대 경로>","grade":"A"}`. `root`는 `afdesk` 디렉터리 자체다. 만드는 것은 `af scope init`뿐이다. `--root`를 주면 그 디렉터리를(없으면 만든다), 안 주면 `/proc/self/mountinfo`의 cgroup2 마운트 아래에서 호출자 자신의 cgroup의 부모에 `afdesk`를 만든다. §4.1의 조건을 전부 검사한다.
- **run의 것.** `af start`는 genesis를 쓰는 lock 구간에서 `<run 디렉터리>/scope.json`을 쓴다: 틀의 내용에 `"state_root":"<그때 해석한 상태 뿌리>"`를 더한 것. (M1) `tools.lock.json`에 `path_env`가 있으면 그것도 `"path_env"`로 옮겨 적는다(§5.4, §14). 틀이 없으면 쓰지 않는다. **한 번 쓰면 바꾸지 않는다.**
- **모든 af 동사는 그 run의 범위를 `<run 디렉터리>/scope.json`에서만 찾는다.** 호출자의 cgroup, 호출자의 `AGENT_FLOW_STATE_ROOT`, 틀에서 다시 찾지 않는다. 그 run의 verify 디렉터리도 거기 적힌 `state_root` 아래에서 찾는다. 그래서 다른 터미널, 다른 상태 뿌리, 워커 잎 안, 데스크톱에서 부른 af가 모두 같은 범위와 같은 잔여물을 본다.
- run에 `scope.json`이 없으면: `af scope exec`·`af work`는 78(`no_scope`. "이 run은 범위 설정 없이 시작됐다. `af scope init` 뒤에 새로 시작하라"). `af abort`·`af reconcile`은 범위 연산을 건너뛰고 나머지를 한다. 그 run에는 게이트를 지난 프로세스가 있을 수 없으므로 건너뛰어도 빠지는 것이 없다.
- 뿌리 디렉터리가 사라졌으면(재부팅) 다음 `af scope exec`가 같은 경로에 다시 만든다. 만들 수 없으면 78.

### 4.3 잎을 다루는 연산

| 연산 | 하는 일 |
|---|---|
| 만들기 | `mkdir`. 이미 있으면 그대로 |
| 가입 | 자식이 `exec` 전에 `<잎>/cgroup.procs`에 `0`을 쓴다. **남의 pid를 쓰지 않는다** |
| 구성원 | 잎 하나는 `cgroup.procs`. **범위 전체가 비었는지는 `<범위>/cgroup.events`의 `populated 0`으로 본다**(하위 잎을 모두 포함한다. 범위 자신의 `cgroup.procs`는 프로세스가 잎에만 있으므로 늘 비어 있다) |
| 동결 | `<범위>/cgroup.freeze`에 `1`. 기다리는 쪽은 `cgroup.events`의 `frozen 1`을 본다(10 ms 간격). 구성원이 없어도 쓴다 |
| 해제 | `cgroup.freeze`에 `0` |
| 끝내기 | `cgroup.kill`에 `1`. `cgroup.events`가 `populated 0`이 될 때까지 기다린다. 남은 시간의 절반이 지나도 안 되면 한 번 더 쓴다 |
| 지우기 | `populated 0`을 확인하고 잎부터 `rmdir`. `EBUSY`면 남긴다 |

- **잎 안의 프로세스는 cgroup 파일에 쓰지 않는다.** af가 워커 잎 안에서 불렸으면(§5.3) 이 표의 연산을 하나도 하지 않는다. 그 잎 안의 `af continue`가 띄우는 verify 게이트·provision은 새 잎을 만들지 않고 그 워커 잎의 구성원으로 남는다. 리뷰어는 띄우지 않는다(§4.5).
- **신호의 대상.** 등급 A에서 af가 프로세스를 끝내는 방법은 셋뿐이다. (1) `cgroup.kill`. (2) §6.5의 lock 보유자. (3) **워커 잎 안의 af가 자기가 직접 띄운 자식의 프로세스 그룹**(게이트의 시간 초과, 인터럽트). 그 그룹의 구성원은 그 af의 후손이고, 워커의 후손은 잎을 벗어날 수 없으므로(§5.4) 같은 잎의 구성원이다. 감독자의 "입양된 자식 정리"(`af:af-sandbox/src/supervise.rs:114`, `:1023`)와 감독자가 보내는 프로세스 그룹 신호(`:979`)는 등급 A에서 쓰지 않는다.

### 4.4 영수증

`<run 디렉터리>/scope/<잎>.json`. 두 번 쓴다(원자적 rename).

```json
{"schema":1,"state":"preparing","run":"…","leaf":"worker-1","role":"worker","task":"t1","attempt":1,
 "supervisor":{"pid":1234,"start_time":567890},"boot_id":"…","created":1700000000}
{"schema":1,"state":"admitted", … 위와 같고 …, "child":{"pid":1240,"start_time":567901},"argv0":"claude"}
```

(`afdesk/6`) `review-*` 잎의 영수증에는 선택 필드 `provider`(그 슬롯의 프로바이더 이름, `claude`·`codex`)가 있다. 첫 영수증(`preparing`, §5.1의 5단계)부터 쓴다. 다른 잎에는 쓰지 않는다. 기준 코드의 `LeafReceipt`(`af:crates/af-cli/src/scope.rs`)는 모르는 필드를 거부하지 않으므로 옛 판이 읽어도 깨지지 않는다(§2의 1). 리뷰 잎 이름의 `<n>`은 슬롯 번호라 job마다 프로바이더가 바뀔 수 있으므로, 프로바이더를 가리는 근거는 이 필드뿐이다. `argv0`로 가리지 않는다(`preparing`에는 없고, 감싸는 실행 파일이면 이름이 다르다).

`supervisor_alive` = `boot_id`가 지금과 같고, 기존의 `still_running(pid, start_time)`(`af:af-sandbox/src/supervise.rs:173`)이 참이다. 그 함수는 좀비를 죽은 것으로 본다. 직접 `/proc`을 읽어 다시 구현하지 않는다. 영수증이 없는 잎은 감독자가 죽은 것으로 본다. 판정의 근거는 커널이고 영수증은 "누가 띄웠나"의 기록이다.

### 4.5 감독자

`af scope exec`(그리고 범위 밖에서 verify·리뷰어를 띄우는 af)는 다음을 지킨다.

- **fork는 주 스레드에서.** 지금의 `spawn_admitted`(`supervise.rs:812`)는 `command.spawn()`을 범위 스레드에서 부른다(`:825`). 뒤집는다: spawn은 부르는 쪽 스레드, 승인 콜백은 범위 스레드. 그대로 두고 `PR_SET_PDEATHSIG`를 넣으면 자식이 `exec` 직후 죽는다(실측).
- 자식의 `pre_exec` 순서: `prctl(PR_SET_PDEATHSIG, SIGKILL)` → `getppid() == 1`이면 `_exit(127)` → 잎에 가입 → (워커 역할이면) §5.4의 쓰기 차단 → 승인 바이트를 기다린다.
- **표지를 본다.** 감독 루프에서 0.5초마다 그 run의 `abort.intent`를 `stat`한다. 생겼으면: 자기 잎을 끝낸다 → 그 run에 §6의 조정을 수렴할 때까지 돈다(남은 것이 lock 보유자뿐이면 60초 뒤 그만둔다) → 끝난다. 표지가 있는 동안에는 자식이 끝났어도, 부모가 죽었어도 조정을 마치기 전에는 끝나지 않는다.
- **표지가 없을 때 자기 잎을 끝내는 일은 run lock 아래에서, 영수증의 주인을 확인한 뒤에만 한다.** 자식이 끝났거나, 부모가 죽었거나, 신호를 받아 자기 잎을 정리하려는 감독자는: run lock을 잡는다(5초) → `<잎>.json` 영수증의 `supervisor`가 **자기**(pid와 시작 시각)인지 본다 → 맞으면 잎을 끝내고 지우고 영수증을 지운다 → 놓는다. 영수증이 없거나 남의 것이면(게이트가 그 이름의 잎을 새 워커에게 다시 내줬다) **아무것도 끝내지 않고** 끝난다. lock을 못 잡았으면 정리하지 않고 끝난다(남은 잎은 "감독자가 죽은 잎"이고 게이트와 조정이 끝낸다). 표지가 있을 때는 새 워커가 승인될 수 없으므로(§5.1의 2·6단계) 이 확인이 필요 없다.
- 자식이 끝나면(표지 없음): 위 규칙으로 정리하고 자식의 종료 코드로 끝난다.
- 자기 부모가 죽으면(`PR_SET_PDEATHSIG(SIGTERM)`을 자신에게 걸고 1초마다 `getppid()`도 본다): 위 규칙으로 정리한다.
- SIGINT·SIGTERM·SIGHUP: `--stdio inherit`에서는 터미널이 자식에게도 보낸다. 감독자는 자식을 2초 기다린 뒤 위 규칙으로 정리한다.
- **슬롯 실행기 (병렬 리뷰, `afdesk/6`).** 리뷰 job의 주인(워커 잎 밖, control 잎의 `af continue`, §5.2)은 리뷰어 슬롯마다 자식 `af`(슬롯 실행기)를 하나씩 띄울 수 있다. 감독자는 프로세스당 명령 하나만 감독하므로, 슬롯 실행기 하나가 리뷰어 하나를 이 절의 감독자 규칙대로 감독한다.
  - **워커 잎 안에서 불린 `af continue`는 리뷰어를 띄우지 않는다.** 리뷰 job의 입구(기준 코드의 `review::run`)에 닿는 모든 길에서 2(`forbidden_in_leaf`)로 끝난다: 결정이 `Review`일 때, `Blocked(ReviewUnavailable)`일 때, `Blocked(ProviderUnavailable)`의 재시도 시각이 지났을 때(`af:crates/af-cli/src/lifecycle.rs:3148`–`3154`, `review.rs:1503`–`1522`). 이 거부는 입구에서 하고 원장, `review-job` 소유, 리뷰 디렉터리에 아무것도 쓰지 않는다. 표준 오류에 "범위 밖에서 `af continue`를 부르라(데스크톱이면 진행 루프가 부른다)"를 낸다. 리뷰 job에 닿지 않는 진행은 지금처럼 돈다. 역할 범위(`RoleScope`) 안에서는 §18.1에 따라 `af continue` 자체가 2(`forbidden_role`)다. 시작 범위(`StartScope`)에서는 `af continue`를 부르는 일이 없으므로 이 규칙의 대상이 아니다. 잎 안의 af는 잎을 만들지 않고(§4.3) 신호는 직접 띄운 자식의 프로세스 그룹에만 보내므로(§4.3의 (3)), 잎 안에서 띄운 리뷰어와 그 손자는 `review-*` 잎에 들지 않고 그 af가 죽은 뒤에도 워커 잎에 남을 수 있다. 기준 코드의 잎 안 경로는 리뷰어를 `setsid`만 하고 `PR_SET_PDEATHSIG` 없이 띄운다(`af:crates/af-sandbox/src/supervise.rs:4399`–`4409`). 그런 리뷰어는 아래 (2)와 4단계가 볼 수 없다.
  - 슬롯 실행기는 job 주인의 자식이라 그 control 잎의 구성원이다. 리뷰어는 슬롯 실행기가 §5.1의 1–7로 잎 `review-<seq>-<n>`에 넣는다. 6단계의 재확인(표지 포함)은 **슬롯마다** 한다.
  - **4단계는 리뷰 잎에 맞춰 본다.** `worker-*` 대신, 구성원이 있거나 영수증의 감독자가 살아 있는 `review-*` 잎 가운데 **같은 프로바이더의 리뷰어**가 든 잎이 없어야 한다(job과 `seq`를 가리지 않는다). 같은 프로바이더인지는 그 잎 영수증의 `provider`(§4.4)로만 가린다. 영수증이 없거나, 읽을 수 없거나, `provider`가 없는 살아 있는 `review-*` 잎은 **같은 프로바이더로 본다**(닫힌 쪽으로 실패). 그런 감독자는 2초까지 기다려 보고, 그래도 있으면 `already_running`으로 거부한다. `supervisor_alive`가 거짓인 잎은 끝내고 지운 뒤 다시 본다. 리뷰어의 scratch, home, pid 파일이 프로바이더 이름으로 갈린다. 겹침은 아래의 run 단위 소유와 2단계의 소유 확인이 먼저 막고, 이 검사는 같은 프로바이더의 겹침을 한 번 더 막는다(심층 방어).
  - 슬롯 실행기는 자신에게 `PR_SET_PDEATHSIG(SIGTERM)`을 건다(위의 "자기 부모가 죽으면"). job 주인이 죽어도 슬롯 실행기는 바로 죽지 않고, 위 규칙으로 자기 잎을 정리한 뒤 끝난다. 그 사이에 게이트를 지날 수도 있다. 리뷰어는 `pre_exec`의 `PR_SET_PDEATHSIG(SIGKILL)`로 슬롯 실행기와 함께 죽는다. 이 창에서 새 job이 리뷰어를 겹쳐 띄우지 못하게 하는 것은 아래의 run 단위 소유와 2단계의 소유 확인이고, 같은 프로바이더는 4단계 검사가 한 번 더 막는다. 남은 잎은 게이트와 조정이 끝낸다.
  - **슬롯 실행기는 원장에 쓰지 않는다.** 유출 검사를 지난 결과만 `review-<seq>/slot-<n>/collected.json`에 원자적 rename으로 남긴다. 리뷰어 출력의 원문과 호스트 세션 토큰은 슬롯 실행기 밖으로 나가지 않는다.
  - **리뷰 job 주인은 run에 하나다.** 기준 코드의 run 단위 소유 `<run 뿌리>/review-job/ctl/owner`(pid와 시작 시각, `af:crates/af-cli/src/review.rs`의 `JobClaim`)를 그대로 쓴다. 리뷰 job을 시작하려는 범위 밖의 `af continue`는 run lock 아래에서 다음을 차례로 한다. (1) 소유 기록의 주인이 살아 있으면 job을 시작하지 않고 "다른 프로세스에서 리뷰가 돌고 있다"로 끝난다(`review.rs:1472`, `running_note`). 소유 디렉터리가 없으면 소유가 없는 것이다. 소유 파일이 있는데 읽을 수 없거나 형식이 깨졌으면 거부한다(닫힌 쪽으로 실패). (2) 이전 job의 `review-*` 잎을 본다. 영수증의 감독자가 살아 있는 잎이 있거나 영수증을 읽을 수 없으면 아무것도 띄우지 않고 끝난다. 감독자가 죽었거나 영수증이 없는 잎은 끝내서 `populated 0`을 확인하고 지운다. 하나라도 비우지 못했으면 끝난다(`af:crates/af-cli/src/scope.rs`의 `sweep_abandoned_review_leaves`). 이어서 주인이 죽은 이전 job이 적은 리뷰어 pid 파일(`review-<seq>/ctl/reviewer-<provider>`)의 프로세스가 살아 있으면 끝난다(`review.rs:1581`의 `earlier_reviewers_gone_readonly`, `review.rs:1578`–`1610`). (3) control 잎에 가입하고 §5.2의 1단계에 있는 가입 뒤 재검사를 지난 다음에 소유를 자기 것으로 적는다. 그 뒤에 lock을 놓는다(`review.rs:1622`–`1642`). 그래서 `af continue` 둘이 겹쳐도 리뷰어를 띄우는 주인은 하나다. 워커 잎 안의 `af continue`는 리뷰어를 띄우지 않으므로(위) 소유를 잡지 않는다. 소유는 원장이 아니라 run 뿌리의 파일이고, run lock 아래에서만 바뀐다.
  - **슬롯 실행기는 게이트 2단계에서 `review-job` 소유도 본다.** 소유가 자기를 띄운 job 주인(pid와 시작 시각)이 아니거나(주인이 죽은 뒤 새 job이 소유를 가져갔다), 소유 파일이 없거나 읽을 수 없으면 거부한다. 소유는 run lock 아래에서만 바뀌고 슬롯 실행기는 1단계부터 7단계까지 그 lock을 쥐므로 6단계에서 다시 보지 않는다. 기준 코드도 리뷰어를 띄우기 전에 `owns_job`을 본다(모든 경로에서 `review.rs:2042`, 워커 잎 안과 범위 없음 경로는 spawn 직전 `:2248`·`:2278`에서도). 슬롯 실행기에서는 리뷰어를 띄우는 그 프로세스가 같은 확인을 한다. 이 확인은 `review.max_parallel`을 읽지 않는다.
  - job 주인은 슬롯 번호 순으로 띄우고, 자기가 띄워 살아 있는 슬롯 실행기를 그 run의 고정된 프로필의 `review.max_parallel` 이하로 둔다(없으면 1). 띄운 슬롯이 하나라도 거부, 인터럽트(실행기의 죽음 포함), 잎 정리 실패로 끝났으면 남은 슬롯은 띄우지 않는다(어차피 아무 사실도 채택하지 않고, 실행기가 죽은 뒤 리뷰어만 잎에 남았을 수 있다). 이 규칙과 위 두 규칙 때문에 run 전체에서 동시에 살아 있는 승인된(§5.1의 7단계를 지난) 리뷰어 수도 이 값 이하다: 고아 실행기는 승인되기 전이면 새 소유 아래에서 2단계에 거부되고, 승인된 뒤면 (2)가 새 job을 막는다. 감독자가 죽은 잎에 남은 리뷰어는 (2)가 끝내야 새 job이 시작한다. 거부되기 전의 고아 실행기는 잠시 살아 있을 수 있으므로, run 전체의 슬롯 실행기 수는 이 값을 넘을 수 있다. 고정된 프로필은 기준 코드의 리뷰가 이미 읽는 것이다: `bundle.pinned.profile.stacks`의 첫 항목과, run 디렉터리 `bundle/`에 둔 사본을 그 `digest`로 확인한 해석 결과(`af:crates/af-cli/src/review.rs`의 `run_profile`). 띄우기 전마다 표지와 job 소유를 다시 본다.
  - job 주인은 띄운 슬롯이 **모두** 끝난 뒤에만 사실을 채택한다. 하나라도 거부, 인터럽트, 잎 정리 실패로 끝났으면 아무 사실도 채택하지 않는다. 채택할 때는 run lock을 잡고 표지와 `desired == live`를 다시 본 뒤(commit gate 아래, §2.3), **슬롯 번호 순으로** `provider.error`, `evidence.review`, `cost.call`을 적는다. 그래서 `review.max_parallel`이 1이든 2든, 어느 슬롯이 먼저 끝나든 원장의 레코드는 종류, 순서, 내용이 같다.
  - `review.max_parallel`은 능력 보조(B, IMPLEMENTER-GUIDE §3의 14)다. 판정에 쓰이지 않고, 중단·원장·게이트·조정의 코드 경로는 이 값을 읽지 않는다.
  - 모델 15(`design/model/src/bin/abort_model.rs`)가 이 규칙을 본다: I11(표지·정지 뒤에 리뷰어가 가입 중에서 살아 있음으로 가지 않는다), I12(사실 채택은 표지·정지가 없고 모든 슬롯이 수거됐을 때만), I13(한 프로바이더에 리뷰어는 하나. job 주인이 죽은 뒤의 고아 슬롯 실행기 포함), I14(run 전체에서 동시에 살아 있는 승인된 리뷰어 수는 `review.max_parallel` 이하. 겹친 `af continue` 둘, 고아 실행기, 감독자가 죽은 잎에 남은 리뷰어 포함. 워커 잎 안에서 띄운 리뷰어가 남으면 이 성질이 깨지므로 위에서 그 실행을 막는다).

### 4.6 시작 범위 (시작 전 취소가 끝낼 대상)

- cgroup `<뿌리>/start-<request_id>`. 잎을 따로 두지 않는다(그 cgroup 자체에 가입한다). `<뿌리>`는 `start.requested.scope_root`다(§3.4의 5단계에서 틀의 `root`를 적는다. 틀이 없으면 필드가 없고 시작 범위도 없다).
- `--request-id`가 있는 `af start`는 5단계 뒤, 생성 lock을 잡기 전에 **자기 자신을** 거기에 넣는다(`cgroup.procs`에 `0`). 그 뒤에 띄우는 `git`과 그 훅은 모두 그 구성원이다. 들어가기 전에: 그 범위에 구성원이 있는데 살아 있는 starter(생성 lock의 보유자 기록, 또는 그 구성원 가운데 `af start`인 것)가 없으면 주인 없는 후손이므로 끝내고(`cgroup.kill`, `populated 0`) 들어간다. 살아 있는 starter가 있으면 3(`busy`).
- 자기가 이미 어떤 범위 안이면(PM의 역할 범위 안에서 부른 `af start`) 들어가지 않는다(cgroup 파일에 쓸 수 없다). 그 starter는 그 역할 범위의 구성원으로 남는다.
- 끝내는 것은 범위 밖의 `af abort --request|--origin`(§3.5)과 sweep(§6.6)뿐이다. genesis가 써진 요청의 시작 범위는 비어 있으면 조정이 지운다. 비어 있지 않으면(starter가 8단계를 마치는 중) 둔다.
- `af status --board`의 `requests[].cleanup.pending`에 `start_scope`(묘비가 있는데 구성원이 남았다)와 `start_journal`이 나온다.

---

## 5. 게이트

### 5.1 실행 게이트와 승인 순서

`af scope exec`와 `af work`가 쓴다.

| 단계 | 하는 일 | 실패하면 |
|---|---|---|
| 1 | run lock을 **5초**까지 기다려 잡는다 | `busy`(3) |
| 2 | `intent_pending`이면 §6.5의 승격을 하고 거부. `desired(run) == live`인지 본다 | `run_not_live`, `on_hold` |
| 3 | 요청한 `(task, attempt)`가 그 task의 가장 최근 `attempt.reserved`와 같다 | `stale_attempt` |
| 4 | 구성원이 있는 `worker-*` 잎이 없고, **영수증의 감독자가 살아 있는 `worker-*` 잎도 없다**(구성원이 없어도. 정리 중인 이전 감독자가 같은 이름의 잎을 끝낼 수 있다. 그런 감독자는 2초까지 기다려 본다). `supervisor_alive`가 거짓인 잎은 끝내고 지운 뒤 다시 본다 | `already_running` |
| 5 | 잎을 만든다. 영수증(`preparing`)을 쓴다. 주 스레드에서 fork한다. **`<잎>/cgroup.procs`에 자식 pid가 보일 때까지 5초** 기다린다(자식의 통지가 아니라 커널을 본다. 자식이 가입 직후 동결돼도 된다) | 잎을 끝내고 지운다. 1 |
| 6 | lock을 쥔 채 2번을 **다시** 본다(표지 포함). 통과하면 영수증(`admitted`)을 쓰고 상태 줄을 쓴다 | 잎을 끝내고 지운다. `run_not_live`. 표지를 본 것이면 이 프로세스가 조정을 이어받는다(§4.5) |
| 7 | 승인 바이트를 보낸다(자식이 `exec`한다). lock을 놓는다 | |

- 5와 7 사이에서 감독자가 죽으면 자식은 `PR_SET_PDEATHSIG`로 죽고, 남은 잎은 "감독자가 죽은 잎"이다(4번과 조정이 끝낸다).
- 표지는 lock 없이 공개되므로 6번 직후에 생길 수 있다. 그 경우는 취소 절차의 끝내기(§6.4의 3단계)와 기록 뒤의 조정이 끝낸다.

### 5.2 범위 밖의 af가 run을 위해 일할 때 — control 잎

워커 잎 **밖**에서 도는 af가 그 run의 verify·provision·리뷰를 하려 할 때(사람이 터미널에서 부른 `af continue`, M2의 진행 루프와 `af run-tasks`):

1. **디렉터리를 만들거나 프로세스를 띄우기 전에** 5.1의 1·2단계를 지나 자기 자신을 잎 `control-<pid>`에 넣는다(`join_self`). **넣은 뒤, 같은 lock을 쥔 채 2단계를 다시 본다(표지 포함).** 통과하면 영수증을 쓰고 lock을 놓는다. 쓰기 차단은 걸지 않는다(자기가 verify 잎을 만들어야 한다. 그 af는 워커가 아니다). 거부면 종료 코드 2이고 verify 디렉터리·캐시·프로세스를 만들지 않는다(자기 잎은 지운다. 가입하면서 다시 만든 `run-<run>`은 조정의 7번이 지운다). 이 가입 뒤 재검사는 시험 훅으로 끄지 않는다. 가입이 실패하면(범위가 이미 지워졌다) 거부다.
2. 프로세스를 띄울 때마다 5.1의 1·2·5·6·7을 한다(잎은 `verify-<seq>` 등, `--stdio pipe`).
3. 끝날 때 자기 잎을 지운다.

- 그래서 취소의 끝내기가 그 af도 끝내고, "범위가 비었다"는 그 af가 없다는 뜻이 된다. 취소가 끝난 뒤에 깨어나 verify 디렉터리나 캐시를 다시 만드는 프로세스가 남지 않는다. 범위 밖에 남는 것은 중단 명령, 감시자, 감독자뿐이다.
- **가입은 run lock 아래에서만 일어난다**(이 절의 1, §5.1). 그래서 조정이 run lock을 쥔 채 확인한 "비었다"(§6.2의 2)는 가입 직전에 멈춰 있던 af까지 포함해 참이다. 그런 af는 lock의 보유자이므로 조정이 5초 뒤 끝낸다(§6.5).
- **control 잎의 af는 승격하지 않는다.** 가입한 뒤에 표지를 보면(덧붙이기의 확인, 프로세스를 띄울 때의 게이트) 자기 일을 그만두고 2로 끝난다. 범위를 동결하면 자기도 멈춘다. 가입하기 전(범위 밖)에 표지를 봤을 때만 §6.5의 승격을 한다.
- `--approve`처럼 원장에 한 줄 쓰고 끝나는 호출은 들어가지 않는다. 그런 호출은 commit gate(§2.3)가 막는다.
- 워커 잎 **안**의 af는 §4.3대로 잎을 만들지 않는다(이미 구성원이다).

### 5.3 호출자 유도 — 범위 안과 밖, 표면을 적지 않는 것

지금의 규칙(`af:af-cli/src/principal.rs`)에 둘을 더한다.

**(1) 범위 안인가.** 자기 cgroup(`/proc/self/cgroup`)의 경로가 af의 범위 뿌리(그 run의 `scope.json`의 `root`, run이 없는 동사는 틀의 `root`) 아래의 `run-*/…`, `role-*/…`, `start-*`면 **"범위 안"**이다. 환경 변수의 표지보다 먼저 본다.

| 자기 cgroup | 뜻 | 할 수 없는 것 |
|---|---|---|
| `run-<run>/worker-*`, `run-<run>/task-*` | 워커 잎 안. **사람 주체가 아니다** | cgroup 파일에 쓰기, 잎 만들기, sweep, 감시자 떼기, 승격, 승인, **pin 입력 쓰기 동사** |
| `run-<run>/control-*`, `verify-*` 등 | 그 run을 위해 일하는 af | 승격(§5.2). sweep과 감시자 떼기, **pin 입력 쓰기 동사** |
| `role-<역할>-*` (M2) | 역할 범위 안 | §18.1의 동사 제한(**pin 입력 쓰기 동사 포함**). sweep과 감시자 떼기 |
| `start-*` | 시작 범위 안의 starter | sweep과 감시자 떼기, **pin 입력 쓰기 동사** |
| 그 밖 | **범위 밖** | — |

- **sweep(§6.6), 감시자 떼기, 승격은 범위 밖의 af만 한다.** 범위 안의 af는 lock을 잡는 동사라도 이것들을 건너뛰고 자기 일만 한다. cgroup 연산이 `EACCES`로 실패하는 일이 없게 하려는 것이고, 쓸모없는 감시자가 자리를 차지하지 않게 하려는 것이다.
- 기준 코드에서 승인(`af continue --approve <token>`)은 사람 주체를 요구한다(`af:af-cli/src/lifecycle.rs:1258`, `:1322`). 그래서 **승인은 범위 밖에서 사람이 부른다.** 워커가 건네받은 토큰으로 대신 승인하는 길은 없다.
- 워커 잎 안에서 되는 것: `continue`(진행. 리뷰 단계는 빼고, §4.5), `status`, 사용자의 말을 적는 `decision answer`(기준 코드가 허용하는 범위에서), 자기 run의 `abort`와 `pause`(표지나 요청 파일만 공개한다), 그리고 **`skill`·`stack`의 읽기 동사 9종**(`skill list|show|check|search|source list|completion`, `stack list|check|detect`).
- **pin 입력 쓰기 동사 차단(설계 변경 #65, `DC-1a`).** `main()`에서 `managed_task_workspace` 거부 뒤, **`relay`와 `sweep_current_repo`보다 앞에서** 범위 안의 pin 쓰기 동사를 거부한다(`skill`·`stack`은 relay 대상이므로 옛 kit로 넘어가면 검사가 빠진다).
  - **거부 대상 14종(`--dry-run` 포함):** `skill attach`, `skill detach`, `skill add`(`<path>`와 `<name>@<source>` 둘 다), `skill apply`, `skill remove`, `skill source add`, `skill source remove`, `skill sync`, `skill update`, 인자 없는 `af skill`(`Verb::Pick`, 워커는 `--stdio inherit`로 터미널을 상속), `stack confirm`, `stack set`, `stack remove`, `stack apply`.
  - **(`afdesk/6`) `review set`도 pin 입력 쓰기 동사다.** 다음 run이 고정할 프로필의 리뷰어 선언을 쓰므로 위 14종과 같은 자리(`relay` 앞)에서 같은 판정과 코드로 거부한다. 워커가 리뷰어의 모델·강도를 낮추거나 슬롯을 지워 다음 run을 막는 길을 닫는다.
  - **판정과 코드:** `principal::is_in_scope()`(`Outside` 외 전부)로 판정한다. `RoleScope`는 종료 코드 2(`forbidden_role`), `WorkerLeaf`·`ControlOrTaskLeaf`·`StartScope`·`Error`는 종료 코드 2(`forbidden_in_leaf`, `Error`는 표준 오류에 범위 판정 실패 안내), 파일 쓰기 0이다.
- **`apply` 층의 주체 조임(`DC-1a`).** `skill_apply::ready()`(`af:af-cli/src/skill_apply.rs:89`)와 `stack_apply::ready()`(`af:af-cli/src/stack_apply.rs:81`)의 주체 검사를 `principal == Principal::Ci`에서 `principal != Principal::Human`으로 조인다(run 종료 뒤에도 잎에 남은 워커와 역할 범위 차단).
- **범위 판정 fail-closed 보강(`classify_scope()`).** `--run`이 없는 동사(`skill`·`stack` 등)에서 `/proc/self/cgroup`이 af 범위 모양(`run-*/…`, `role-*`, `start-*`)인데 이를 확인해 줄 `scope.json` 뿌리를 읽거나 맞출 수 없으면(예: `scope.json` 삭제 또는 `AGENT_FLOW_STATE_ROOT` 변경) `Outside`로 내리지 않고 `Error`로 돌려준다(쓰기 0, `forbidden_in_leaf`).
- **M0/M7 경계(`DC-1b`).** `DC-1a`는 `af` 동사 경로를 닫으며(모델 11 `pin_verb_guard`, `apply_human_only`, `error_fail_closed`), 같은 OS 사용자의 파일 직접 쓰기 차단(`pin_write_guard`, `run_hole`)은 **M7 러너 격리(`G7`, `DC-1b`)** 범위다(§0, §5.4).
- **managed 사용자 계층 스킬 동사(#178, ADR-0010 §2.5.5).** 범위 안(`WorkerLeaf`, `ControlOrTaskLeaf`, `RoleScope`, `StartScope`, `Error`)에서 `skill user put`, `skill user remove`, `skill user trust-key add`, `skill user trust-key remove`는 pin 쓰기 동사와 같이 거부한다(`forbidden_in_leaf`·`forbidden_role`, 종료 코드 2, 쓰기 0, `--dry-run` 없음). 범위 밖에서는 `put`·`remove`가 `Human`과 `Ci`를 통과시키고 `Worker`를 거부하며, 서명은 모든 주체에 필수다(`put`). `trust-key add|remove`는 사람 주체(`AF_HUMAN_SURFACE=1` 또는 터미널)만 통과한다. Desk 동기화기는 표지와 표준 입력이 없는 호출이라 코어가 `Ci`로 유도한다(§7.1).

**(2) 표면을 적지 않는다.** 기준 코드는 genesis에 호출의 출처를 남긴다: `leader.observed`의 `actor.host`(`principal_actor`)와 `host_compat.observed`(`af:af-cli/src/start.rs`의 genesis 조립부. 둘 다 `Principal::host()`에서 온다). 호스트 세션 표지가 있는 환경에서 부른 것과 터미널에서 부른 것의 바이트가 달라진다(기준 코드의 `AF_HOST_SESSION`은 `generic` 호스트의 표지이고 그 이름을 남긴다, `af:af-host/src/lib.rs`). 그래서:

- 데스크톱의 호출기가 사람의 화면 조작에 붙이는 표지는 **`AF_HUMAN_SURFACE=1`** 하나다(6.1판의 `AF_HOST_SESSION`을 대신한다). 이 표지는 `derive()`가 사람 주체를 돌려주게 할 뿐이고, **`Principal::host()`는 이 표지에서 호스트 이름을 만들지 않는다.** 터미널의 사람(표준 입력이 터미널)과 같은 `{"kind":"human","user":{"uid":…}}`가 적히고 `host_compat.observed`는 둘 다 `null`이다.
- 원장과 제어 원장의 `by`는 주체의 **종류**만 담는다(`human`, `ci`, `harness`, `worker`, `role:pm`, `role:orchestrator`). 터미널인지 앱인지, 어느 세션인지는 담지 않는다. 그 정보는 호출기의 `af-calls.jsonl`(§7.1)에만 남는다.
- 범위 안에서는 이 표지가 듣지 않는다((1)이 먼저다).

**(3) 원격 호출(`af --remote`)의 로컬 주체 판정 (#135).** `af --remote`는 SSH를 띄우기 전에 **로컬에서 (1)–(2)의 주체 판정을 먼저** 수행한다.

| 로컬 판정 | `af --remote` 동작 | 원격 `af`가 보는 것 |
|---|---|---|
| 범위 안(`WorkerLeaf`·`ControlOrTaskLeaf`·`RoleScope`·`StartScope`·`Error`) | **거절.** 종료 코드 `2`(`remote_from_scope`) | — |
| `Ci`(`CI` 환경 변수 존재, 또는 tty 없음) | `ssh -T` | tty 없음 → `Ci` |
| `Human`이고 표준 입력·출력이 **둘 다** tty | `ssh -tt` | tty → `Human` |
| `Human`이지만 tty가 아님(호스트 세션 표지·파이프) | `ssh -T` | `Ci`(권한 하향이라 안전. 사람 전용 동사는 원격에서 거절) |

- 환경 변수를 넘기지 않는다(`ssh`에 `SendEnv`를 주지 않으며 VM의 sshd는 `AcceptEnv`를 비운다). 원장에 "원격으로 왔음" 표지를 남기지 않는다.

### 5.4 워커의 환경과 차단

| 항목 | 값 |
|---|---|
| `AGENT_FLOW_STATE_ROOT` | 그 run의 `scope.json`의 `state_root` |
| `PATH` | 감독자 실행 파일의 디렉터리 + `:` + **그 run의 `scope.json`의 `path_env`**(M1. 없으면 감독자가 받은 값). run이 시작될 때의 값으로 고정된다. 호스트가 도중에 자기 `PATH`를 바꿔도(포크의 러너는 로그인 셸의 `PATH`를 주기적으로 다시 읽는다) 워커와 그 하위 도구(`node`, `pnpm`, `git`)의 해석은 변하지 않고, 터미널에서 붙인 워커와 앱이 붙인 워커가 같은 값을 받는다 |
| `AF_RUN`, `AF_SCOPE_LEAF` | run id, 잎 이름 |
| `DBUS_SESSION_BUS_ADDRESS` | 지운다(보증은 아니다) |
| `AF_TEST_*` | 시험 빌드에서만 그대로 넘긴다 |
| **cgroup 쓰기 차단** | `pre_exec`에서 Landlock 규칙을 건다: 쓰기 계열 권한(`WRITE_FILE`, `MAKE_*`, `REMOVE_*`, `TRUNCATE`)을 다루되, **`/proc/self/mountinfo`에 보이는 모든 cgroup2 마운트 지점**(파일시스템 종류가 `cgroup2`인 줄 전부. 하위 디렉터리를 다른 곳에 bind한 것도 그 줄로 나온다)을 **뺀** 곳에 허용한다. 뺄 지점마다 `/`에서 그 지점까지의 경로를 따라 내려가며 형제 디렉터리들에 허용 규칙을 준다. `af:af-sandbox/src/landlock.rs`의 도우미를 쓴다 |

- **보증의 범위.** 범위가 담는 것은 워커의 후손이다. 이미 떠 있는 다른 서비스에 부탁해 만든 프로세스는 담기지 않는다(§0의 "그 밖").
- **직접 파일 쓰기 격리와의 경계(설계 변경 #65).** M0의 Landlock은 cgroup2 마운트 쓰기 차단만 다룬다. 같은 OS 사용자의 범위 안 프로세스가 `af` 동사를 우회해 `<common>/agent-flow/{skills,stacks}-staging.*`·`<leader>/.agent-flow/`·`<state>/skills/`에 직접 쓰는 것(`DC-1b`)은 M0 범위 수명 장치의 밖이며 **M7 러너 격리(`G7`)**가 다룬다(§0).
- Landlock을 쓸 수 없으면 등급 A가 아니다(§4.1).

### 5.5 시작 게이트

§3.4의 2번과 7번.

---

## 6. 조정

### 6.1 `desired`마다 하는 일

| `desired` | 동작 |
|---|---|
| `aborted` | §6.2. 끝내기(1번)는 **lock 없이** 한다(끝 상태라 되돌아가지 않는다). 승격, **빈 것의 확인**, claim은 run lock 아래에서 한다 |
| `paused`, `held` (M1) | 아래 규칙으로: (M2. task 잎에 구성원이 있으면 먼저 그 attempt들을 `attempt.cancelled`로 적는다, §17) → 모든 잎을 끝낸다 → verify 디렉터리와 index.lock을 지운다(claim은 둔다) → 빈 잎을 지운다 → 동결을 푼다 |
| `done` | 아래 규칙으로: 기록 없는 동결을 푼다. `verify-*`·`provision-*`·`review-*`·`control-*` 잎을 끝내고 지운다. 워커 잎은 `supervisor_alive`면 둔다. **표지가 있거나 `--end-workers`면 워커 잎도 끝내고, §6.2의 3·5·6·7·8을 한다**(원장에는 쓰지 않는다) |
| `live` | 아래 규칙으로: (a) 범위가 동결돼 있으면 푼다 (b) `supervisor_alive`가 거짓인 워커 잎을 끝내고 지운다 (c) 주인 af가 죽은 `verify-*`·`provision-*`·`review-*` 잎을 **끝낸 뒤** 그 디렉터리를 지운다 |

**끝 상태가 아닌 run의 규칙.** `desired`가 `aborted`가 아니면, 잎을 끝내거나 지우거나 동결을 푸는 동작은 **run lock을 쥔 채, 그 lock 아래에서 `desired`와 대상(잎의 `supervisor_alive`)을 다시 읽은 뒤에** 한다. 처음 읽은 것과 다르면 그만둔다. 재개(`af resume`)와 게이트도 같은 lock을 잡으므로, 낡은 조정이 재개된 run의 새 워커나 새로 붙은 워커를 끝내지 못한다. lock은 5초 기다리고(§6.5의 보유자 종료 규칙 포함), 못 잡으면 `pending`에 `lock_holder`로 남긴다.

### 6.2 `aborted`의 순서

| 순서 | 동작 | 이름(§6.3) | 장애점(§13) |
|---|---|---|---|
| 0 | 표지가 있으면 run 디렉터리를 `fsync`한다(§2.3의 내구화. 실패하면 `intent_durability`로 남기고 계속한다) | `intent_durability` | |
| 1 | 범위에 `cgroup.kill`. `populated 0`까지 기다린다. **lock 없이 한다** | `leaf:<잎>` | `reconcile.killed` |
| 2 | **run lock을 잡는다**(5초. 못 잡으면 §6.5의 보유자 종료 뒤 5초. 그래도 못 잡으면 `lock_holder`로 남기고 3–7을 하지 않는다). lock 아래에서: (a) `intent_pending`이면 §6.5의 승격. **원장이 손상돼 승격할 수 없으면** 지금 코드의 끝 표지(`aborted.json`)를 쓴다(취소 명령만이 아니라 조정도 한다). 읽을 수 없으면(입출력 오류) `ledger_unreadable`로 남긴다. (b) **범위를 한 번 더 끝내고 `populated 0`을 확인한다**(lock 아래의 빈 확인). (c) claim을 놓는다. 그리고 lock을 놓는다 | `promote`, `claim` | `reconcile.promoted`, `reconcile.claim` |
| 3 | verify 디렉터리와 run별 캐시(`<state_root>/verify/<repo_id>/<run>/`와 그 run의 캐시 디렉터리), 영수증을 지운다 | `verify_dir`, `receipt` | |
| 5 | 시작 journal이 남았으면 되돌린다. `left`가 남으면 journal을 닫지 않는다 | `start_journal` | |
| 6 | index.lock을 지운다(아래) | `index_lock` | `reconcile.residue` |
| 7 | 빈 잎과 범위를 지운다 | `rmdir` | `reconcile.rmdir` |
| 8 | **주인이 죽은 부속 파일**을 지운다: `abort.intent.*.tmp`(이름의 pid·시작 시각이 `still_running`이 아니다), `*.owner`(그 pid가 `/proc/locks`의 보유자가 아니다), `guard.pid`와 `timer.unit`(가리키는 것이 없다) | `stale_files` | |

- (순서 4는 2의 (c)로 들어갔다. 번호는 6.1판과 맞추려고 비워 둔다.)
- **3–7은 2의 (b)가 lock 아래에서 `populated 0`을 확인한 뒤에만 한다.** 이유: 가입은 run lock 아래에서만 일어난다(§5.1, §5.2). lock 없이 본 `populated 0`은 "검사를 지나 가입 직전에 멈춰 있는 af"를 놓친다. lock을 쥔 조정에게는 그런 af가 있을 수 없고(그 af가 lock의 보유자다. 5초 뒤 끝낸다), lock을 놓은 뒤의 게이트는 표지나 `run.aborted`를 보고 거부한다. 그래서 2의 (b)가 본 "비었다"는 그 뒤로도 참이다(모델 8의 `empty_under_lock`).
- `intent_pending`인 동안에는 동결을 풀지 않고 잎을 지우지 않는다.
- **index.lock.** 위치는 그 run에 등록된 워크트리의 git 디렉터리 아래 `index.lock`이다. **지우는 조건은 셋 모두**다: (a) 2의 (b)를 지났다 (b) 그 git 디렉터리와 관련된 `git` 프로세스가 범위 밖에 **없다**: `comm`이 `git`으로 시작하는 프로세스 가운데 cwd가 그 워크트리 아래이거나, 명령줄이나 환경(`GIT_DIR`, `GIT_WORK_TREE`, `-C`, `--git-dir`, `--work-tree`)에 그 워크트리나 git 디렉터리의 경로가 있는 것 (c) 지우기 직전의 inode와 mtime이 처음 본 것과 같다. **(b)가 거짓이면 lock이 아무리 오래됐어도 지우지 않는다**(`pending`, `why: git_running_outside_scope`). 살아 있는 남의 git을 깨뜨리지 않는다. 나이 조건(`policy.stale_lock_min_age_s`)은 등급 C·D에서만 (a) 대신 쓴다.

### 6.3 출력

```json
{"run":"…","desired":"aborted","done":["leaf:worker-1","promote","claim"],
 "pending":[{"what":"index_lock","why":"git_running_in_worktree"}],"converged":false}
```

`what`: `leaf:<잎>`, `promote`, `thaw`, `verify_dir`, `receipt`, `claim`, `start_journal`, `start_scope`, `index_lock`, `rmdir`, `stale_files`, `lock_holder`, `ledger_unreadable`, `intent_durability`.

### 6.4 `af abort --run`의 절차

명령은 시작할 때 절대 마감(`--budget`, 기본 20초)을 정하고 모든 단계에 남은 시간을 넘긴다(§12).

| 단계 | 동작 | 장애점 |
|---|---|---|
| 0 | SIGPIPE·SIGHUP 무시. 워커 잎 안이면: 2단계만 하고 종료 코드 4 | `abort.start` |
| 1 | 감시자를 뗀다(§6.6. 유효한 감시자가 있으면 그대로 둔다). OS 타이머를 건다(§6.6. 있을 때만) | `abort.guard` |
| 2 | 표지를 공개하고 디렉터리를 `fsync`한다(§2.3. **여기까지가 접수다**). 쓰지 못하면 종료 코드 1. commit gate를 끝내 못 잡으면 종료 코드 3(모든 등급). 둘 다 **취소는 접수되지 않았고 바뀐 것이 없다**. `link()`는 됐는데 `fsync`가 실패했으면 계속하고, 끝의 종료 코드는 4(`pending: intent_durability`) | `abort.intent_linked`, `abort.intent_synced`, `abort.intent_written` |
| 3 | 범위 동결을 쓰고(기다리지 않는다) 범위를 끝낸다. `scope.json`이 없으면 건너뛴다 | `abort.frozen`, `abort.killed` |
| 4 | run lock(5초). 못 잡으면 §6.5의 보유자 종료 뒤 다시(5초). 그래도 못 잡으면 `pending: lock_holder`와 종료 코드 4 | `abort.locked` |
| 5 | lock 아래: 원장을 읽는다. 읽을 수 없으면(입출력 오류) `pending: ledger_unreadable`과 종료 코드 4. 손상이면 지금의 끝 표지(`aborted.json`) 경로. `run.aborted`나 `run.done`이 있으면 놓는다. 없으면 동결을 다시 쓰고 `frozen 1`을 기다린 뒤(5초. 안 되면 끝내기를 한 번 더, 그래도 안 되면 놓고 4) `run.aborted{cause, via:"command"}`를 적는다. **lock을 쥔 채 범위를 한 번 더 끝내고 `populated 0`을 확인한 뒤**(§6.2의 2) 놓는다 | `abort.recorded` |
| 6 | §6.2의 조정을 남은 시간까지. 남으면 종료 코드 4 | |

- 기준 코드의 abort 본체는 `af:af-cli/src/lifecycle.rs:2942-3124`(`abort_cmd`)다. 거기서 원장 읽기의 입출력 오류는 바로 반환한다(`:3030-3032`). 5단계의 "읽을 수 없으면"은 **새 분기**다: 표지와 3단계는 이미 끝났으므로 프로세스는 0이고, 원장 기록만 남는다.
- 종료 코드 4의 표준 출력: `{"accepted":true,"pending":[…],"recovery":["guard","supervisor","timer","next_af_call"]}`(실제로 있는 것만).

`af pause`(M1)는 `M1.md`.

### 6.5 lock, 보유자, 승격

- **기한.** af의 모든 lock 획득에는 기한이 있다. run lock과 제어 원장 lock: 게이트 5초, 중단 5초, 그 밖 60초. 생성 lock 60초. commit gate 1초. 넘으면 종료 코드 3. 지금의 블로킹 획득(`store.rs:327-358`, `command.rs:304`, `recorder.rs:655`, `start.rs:4105`와 `rg 'dir\.lock\(\)|\.lock\(\)' crates/af-cli/src`가 내는 나머지)을 기한 있는 획득(`store.rs:364`의 `lock_timeout`)으로 바꾼다.
- **보유자 기록.** lock을 잡은 직후 `<lock 파일>.owner`에 `{"pid","start_time","verb","since_boottime_ns","boot_id"}`(원자적 rename), 놓기 직전에 지운다. 표시와 나이 계산용이다. 나이는 `CLOCK_BOOTTIME`으로 잰다(벽시계가 뛰어도 같다). `boot_id`가 다르면 낡은 기록이다.
- **보유자 확인과 종료**(이 순서를 지킨다).
  1. lock 파일을 `fstat`해 `st_dev`(major:minor)와 `st_ino`를 얻는다.
  2. `/proc/locks`에서 `FLOCK`이고 `<major>:<minor>:<inode>`가 **셋 다** 같은 줄의 pid를 읽는다. 없으면 보유자가 없다(다시 잡아 본다).
  3. `pidfd_open(pid)`.
  4. `/proc/locks`를 **다시** 읽어 같은 pid가 여전히 그 줄에 있는지 본다. 아니면 그만두고 1부터.
  5. `pidfd_send_signal(SIGKILL)`. pidfd가 읽을 수 있게 될 때까지 2초 기다린다.
  - 실행 파일 경로나 해시는 비교하지 않는다(판이 다른 af도 끝낼 수 있어야 한다). `/proc/locks`를 읽을 수 없으면 끝내지 않는다.
- **끝내도 되는 경우.** (a) 중단 명령이 5초를 기다렸다 (b) 승격이나 §6.2의 2(빈 확인)를 하려는 쪽이 5초를 기다렸다 (c) 보유자 기록의 `since`가 60초(실시간)를 넘었다 (d) 보유자가 동결된 범위의 구성원이다 (e) commit gate를 1초 기다렸다 (f) `guard.lock`의 보유자가 무효한 감시자다(§6.6).
- **승격.** `intent_pending`을 본 **범위 밖의** af가 한다(§5.3): run lock 아래에서 범위 동결을 쓰고 `frozen 1`을 기다린 뒤(5초) `run.aborted{cause: 표지의 cause, via: "promotion"}`를 적는다. 그 뒤 자기 일은 하지 않고 종료 코드 2(`run_not_live`)다(조정, 중단 명령, 감독자는 계속한다).
- **언제 표지를 보는가.** run lock을 잡은 직후, 그리고 **원장에 덧붙일 때마다**(commit gate 아래에서, §2.3). 덧붙이기에서 표지를 봤으면 그 레코드를 쓰지 않는다. 범위 밖이면 승격하고, **범위 안이면(워커 잎, task 잎, control 잎) 승격하지 않고**(동결을 쓸 수 없거나, 쓰면 자기도 멈춘다) 종료 코드 2로 끝난다.
- **정지 기록의 규칙.** `run.aborted`와 `run.paused`는 누가 쓰든 run lock 아래에서 `frozen 1`을 확인한 뒤에만 쓴다(범위가 없으면 확인할 것이 없다).

### 6.6 조정을 이어받는 주체

표지가 공개된 뒤(= 취소가 접수된 뒤) 조정을 끝까지 가져가는 주체다. **유효한 것이 하나라도 있으면 수렴한다.** 진행 가정(§0)은 "아래 표의 뒤 세 줄 가운데 하나가 **범위 밖에서** 한 번은 온다"다.

| 주체 | 규칙 | 있는 조건 |
|---|---|---|
| 중단 명령 | §6.4의 6단계 | 죽지 않았다 |
| 감시자 | `setsid`한 손자 프로세스, 표준 입출력은 `/dev/null`. **`<run 디렉터리>/guard.lock`의 flock을 평생 쥔다**(못 잡으면 다른 감시자가 있는 것이므로 바로 끝난다). `guard.pid`에 `{"pid","start_time","since_boottime_ns","boot_id"}`를 적는다. 2초마다 그 run의 조정을 **완전하게** 한다(§6.5의 5초 대기와 보유자 종료 포함). **끝나는 조건은 둘 모두다**: 자기를 뗀 명령이 끝났다, **그 run의 `desired`에 대한 조정이 수렴했다**(§6.3의 `converged`. `aborted`만이 아니라 `paused`·`held`·`live`·`done`의 조정도 같다). 120초가 지나도 수렴하지 못했으면 OS 타이머를 건 뒤(되면) 끝난다 | 유효하다(아래) |
| 그 run의 감독자 | §4.5의 "표지를 본다" | 그 run에 살아 있고 멈추지 않은 감독자가 있다 |
| 다음 af 호출(sweep) | **범위 밖에서 불린**(§5.3) run lock이나 제어 원장 lock을 잡는 모든 동사는 자기 일을 하기 전에, 같은 저장소에서 정리가 남은 run과 **요청**(묘비가 있는데 시작 범위나 시작 journal이 남은 것, §3.5)을 2초 동안 조정한다. **2초 안에 수렴하지 못한 것마다 감시자를 뗀다**(유효한 감시자가 없으면). 그래서 후속 호출 **한 번**이면 된다: 멈춘 lock 보유자를 5초 기다려 끝내는 일은 감시자가 한다. (M3) 전체 보류의 의무가 남아 있으면 전체 보류의 감시자도 뗀다(§17) | 누군가 범위 밖에서 af를 부른다 |
| OS 타이머 | 표지를 공개한 명령과, 미수렴으로 끝나는 감시자가 건다: `systemd-run --user --quiet --collect --on-active=15 --unit afdesk-reconcile-<run> --working-directory=<저장소의 절대 경로> --setenv=AGENT_FLOW_STATE_ROOT=<그 run 의 state_root> <af 절대 경로> reconcile --run <run> --rearm`. `--rearm`은 그 조정이 미수렴으로 끝나면 같은 타이머를 다시 건다(스무 번까지). 건 것을 `<run 디렉터리>/timer.unit`에 적는다. 실패하면(사용자 systemd 없음) 조용히 넘어간다. 재부팅을 넘기지 못한다(§0) | 사용자 systemd가 있다 |
| 데스크톱 (M1) | 10초마다 `af reconcile --all --timeout 5` | 떠 있다 |
| 헤드리스 호스트의 상시 OS 타이머 (#135) | `afdesk`의 user 유닛(`afdesk-reconcile-all.timer`). 10초마다 `af reconcile --all --timeout 5`, 정확도 1초(`AccuracySec=1s`). 재부팅을 넘는다(linger). 격리(`quarantine`·`adopting`)에서는 돌지 않는다 | 호스트 모드가 `normal` 또는 `boot-hold` |

- **감시자의 유효성**(멈춘 감시자, 자리를 차지한 감시자). "살아 있는 감시자가 있으면 새로 띄우지 않는다"의 "살아 있다"는 pid가 아니라 다음으로 판정한다. 감시자를 떼려는 쪽(중단 명령의 1단계, sweep, 타이머의 조정)은:
  1. `guard.lock`을 기다리지 않고 잡아 본다. 잡히면 감시자가 없다. 놓고 새로 뗀다.
  2. 안 잡히면 §6.5의 1–4단계로 보유자의 pid를 얻는다(`/proc/locks`).
  3. 그 프로세스가 **멈춰 있거나**(`/proc/<pid>/stat`의 상태가 `T`나 `t`), **범위 안에 있거나**(그 cgroup이 §5.3의 "범위 안"), `guard.pid`의 `since`가 **150초**(실시간)를 넘었으면 **무효**다. §6.5의 5단계로 끝내고(pidfd, 재확인) 새로 뗀다.
  4. 그 밖이면 유효하다. 떼지 않는다.
  - 멈춘 감시자가 run lock까지 쥐고 있었다면 3에서 끝날 때 그 lock도 풀린다. 그래서 "감시자가 승격 중에 멈춘" 경우도 후속 호출 한 번이면 된다.
- **범위 안의 af는 sweep을 하지 않고 감시자를 떼지 않는다**(§5.3). 워커가 부르는 `af continue`는 이 표의 "다음 af 호출"이 아니다.
- `cleanup.recovery`는 **지금 실제로 유효한 것**만 낸다: `guard`(위의 판정으로 유효), `supervisor`(살아 있고 멈추지 않은 감독자가 있다), `timer`(`timer.unit`에 적힌 단위가 `systemctl --user is-active`로 살아 있다). 비어 있으면 "범위 밖의 다음 af 호출이 정리한다"는 뜻이다.
- **고장 모델의 밖**(§0): 위가 전부 없고 그 뒤로 아무도 범위 밖에서 af를 부르지 않으면 수렴하지 않는다. 그때도 표지가 있으므로 새 실행은 거부되고, 상태는 보이고, `af reconcile --all` 한 번이 끝낸다.

---

## 7. 데스크톱과 af (M1)

착수 전 설계 게이트는 6판에서 모두 닫았다. M1 이후의 레코드, 동사, 스키마는 §15–§25에 있다. §1–§6, §8, §11–§14는 M0의 계약이다. 7판에서 그 가운데 바뀐 곳은 `M0.md` §9의 변경 기록에 패키지별로 적었다.

- **네이티브 데스크톱 클라이언트 목표 (#135).** 네이티브 데스크톱 클라이언트 목표는 **Rust + GPUI(`experiments/desk-gpui`)**다. Rust + GPUI 클라이언트는 헤드리스 호스트에 붙을 때 다음 계약을 따른다(Electron 포크 `app/apps/desktop`은 `c23a631e8`에서 제거): `ssh-attach` 원격 진입(§7.6), 모델 12 화면 표시 규칙 및 취소 대상 고정(§7.2·§8), 그리고 로컬 `af` 미호출(`zero-local-af`: 클라이언트는 로컬에서 `af`를 실행하지 않고 원격 Desk 서버의 단일 호출기만 경유한다).

### 7.1 호출기

호스트에서 `af`를 실행하는 단일 spawner는 `server-rs`(`af-desk-server`)다. Wave 4 레거시 TS 서버 은퇴는 `1c2b7368e`에서 끝났다(`docs/adr/0006-end-codeden-upstream-and-strangler-rust-api-migration.md`). 아래 §7.1 요건(`tools.lock.json`의 `af.path`, `AGENT_FLOW_STATE_ROOT` 해석, `AF_HUMAN_SURFACE=1`, `<home>/af-calls.jsonl` 기록, 기한 및 `publish` 자격 경계)은 호출기 `server-rs/crates/af-desk-server/src/features/af_cli/cli.rs`(`invoke_af_with_env`)가 진다. TypeScript `apps/server/src/af/invoke.ts`는 삭제됐다. 두 spawner가 동시에 승인된 쓰기 경로가 될 수 없다는 규칙은 그대로다.

```ts
export interface AfCall { argv: string[]; cwd: string; kind: "read" | "write"; timeoutMs?: number;
                          human?: boolean;                       // 사람의 화면 조작에서 온 호출인가
                          onLine?: (line: string) => void }      // 표준 출력의 줄이 올 때마다(start 의 requested 줄)
export interface AfResult { code: number; stdout: string; stderr: string; timedOut: boolean }
export function af(call: AfCall): Promise<AfResult>
export function scopeExecArgv(run: string, task: string, attempt: number, statusFile: string, argv: string[]): string[]
```

- 실행 파일은 `tools.lock.json`의 `af.path`다(기계 층의 진입 실행 파일, §25). `PATH`를 찾지 않는다.
- **상태 뿌리는 데스크톱이 정하지 않는다.** 서버는 뜰 때 `af state-root`(§25.1)를 **사용자의 로그인 셸 환경에서**(`af tools resolve`와 같은 방법, §14) 한 번 불러 그 출력(`resolved`)을 얻고, 그 뒤의 모든 호출에 `AGENT_FLOW_STATE_ROOT=<그 값>`으로 넘긴다. 정하는 규칙은 af 안에만 있고, 데스크톱은 터미널이 얻었을 값을 옮길 뿐이다. 서버 자신의 환경에 `AGENT_FLOW_STATE_ROOT`가 있으면(시험, 사용자의 명시) 그것이 먼저다. 6.1판의 "호출기가 상태 뿌리를 명시한다"는 이 뜻으로 바뀐다.
- `human: true`인 호출에만 `AF_HUMAN_SURFACE=1`을 붙인다(§5.3). 투영기, 붙이기 루프(§7.3), 공장 루프(§7.7), PM의 도구에서 온 호출에는 붙이지 않는다. 사람이 승인한 계획의 시작도 붙이지 않는다. 그 시작을 사람이 시작한 것으로 보는 근거는 따로 넘긴다(§54.3, `#2631`).
- `onLine`: af가 끝나기 전에 낸 줄을 넘긴다. `start`는 `{"requested":…}` 줄에서 응답하고, 호출기는 그 프로세스를 끝까지 지켜본다(결과는 로그와 다음 스냅숏으로 드러난다).
- 기한: 쓰기 60초(`start`는 600초, `hold --global`은 600초), 읽기 10초. 넘으면 SIGTERM, 2초 뒤 SIGKILL. 감독자를 띄우는 `spawn_af_supervised`(`scopeExecArgv` 전용)와 `af status --all --watch --events`를 스트리밍하는 `spawn_af_streaming`(§10 3,600초 회전 창)은 기한 없이 실행하는 예외이며, 서버 정상 종료 시 각각 감독자 프로세스 또는 스트리밍 watch 자식 프로세스를 종료한다.
- **상태 뿌리를 찾지 못할 때 (`#3162`).** `af state-root`를 5초 기한으로 부르고, 실패하거나 시간이 넘으면 20초 기한으로 한 번 더 부른다. 그래도 안 되면 `state_root_resolution_failed`, `tools.lock.json`과 `AF_BIN`이 다르면 `tools_lock_invalid`로 멈춘다. 기능 확인과 잠긴 프로바이더 경로 찾기도 이 두 오류에서 다른 길로 넘어가지 않고, 확인하지 못한 `af`를 실행하지 않는다.
- 호출마다 `<home>/af-calls.jsonl`에 `{"seq","kind","argv","exe","code","human"}` 한 줄(읽기·쓰기·스트리밍 watch 호출 모두 `cli.rs` 단일 호출기를 거쳐 기록하며, 메모리 캐시로 O(1) 단조 `seq`를 유지하고 10 MiB 초과 시 `af-calls.jsonl.1`로 회전해 무한 증가를 막는다).
- **`publish` 전용 Git 자격 주입 (#135, K3).** 헤드리스 호스트에서 호출기는 `af publish` 호출에 한해 GitHub 쓰기 자격을 자식 환경(`GH_TOKEN` 및 인라인 git credential helper, `credential.helper=` 비움)에 싣는다. 토큰은 루트 볼륨(`/etc/afdesk/git-credential`, 소유자 `afdesk`, `0400`)에서 서버 기동 시 읽어 **서버 메모리에만** 보관하며 `process.env`, 러너(별도 유닛)·워커 환경, 로그, `af-calls.jsonl`, 원격 URL, `.git/config`, 데이터 볼륨에는 두지 않는다. 자격 파일 경로가 데이터 볼륨이나 저장소 아래면 서버는 뜨지 않는다.
- **스킬 동기화 호출(#178, ADR-0010 §2.6).** `server-rs`의 동기화기(`af-skills-sync`)는 `af`를 직접 실행하지 않고 호출기를 거쳐 호출 하나씩만 낸다: `skill user put <name> --from <dir> --signature <file>`, `skill user remove <name>`(둘 다 `human` 없음, cwd `<home>`, 쓰기 기한 60초), 소유자 화면 조작 `POST /api/skills/sync/trust-key`가 부르는 `skill user trust-key add <file>`(`human: true`, 빌드에 들어 있는 신뢰 키 id만, 모바일 세션 거절). 상태를 바꾸는 것은 이 `af` 동사뿐이고 동기화기는 코어 사용자 계층을 직접 쓰지 않는다. 기능은 삭제 가능한 B 장치이며 새 비활성화 스위치는 없다: `AFDESK_B_OFF=1`, `<home>/skills-sync.json`의 `enabled: false`, 파일 없음이 끈다. 릴리스 검증은 한 주기 안에서 전부 아니면 전무이지만 적용은 `af` 호출 단위라, 한 주기에 `put`이 여러 건이면 일부만 적용될 수 있고 적용 실패는 `GET /api/skills/sync/status`의 `rejected[]`에 남는다. 되감기 방지 기록(마지막으로 받은 채널 revision과 상태 해시)과 철회된 적이 있는 릴리스의 집합은 서명 키나 전송 설정과 무관하게 채널 이름별로 하나만 두며, 어느 신뢰 키가 서명했든 새 상태의 revision은 기록보다 커야 하거나(같으면 상태 해시가 같아야 하거나) 거절된다. 키를 바꿔 서명하는 정상적인 교체는 더 큰 revision으로만 받아들이고, 서명 키는 상태 표시용 정보(`lastSigner`)로만 남는다. 한 번 철회된 릴리스는 이후 상태에서 철회 표시가 빠져도 다시 적용하지 않는다. 철회를 받았는데 동기화기의 적용 기록에 그 이름이 없으면(기록이 뒤처졌을 수 있다) 코어의 목록 동사가 생기기 전까지는 이름만으로 `skill user remove <name>`을 한 번 부른다. 이 호출은 같은 이름의 사람이 서명해 설치한 사본이나 더 새로운 정상 사본도 지울 수 있으며, `GET /api/skills/sync/status`의 `removed[]`에 `reason: "lag_removal"`로 남는다(적용 기록으로 지운 것은 `"revoked"`). 코어의 기록을 비교하는 방식은 후속이다. 캐시 정리는 활성·보존·적용된 릴리스만 남기고 나머지와 철회된 릴리스를 지운다(봇 고정본 기준은 후속).
- **조합 지우기의 겹침 검사 (`#3380`).** `DELETE /api/af/compositions/:id`는 선택 값 `expectedSha256`을 받는다. 디스크 파일과 다르면 지우지 않고 `409 composition_conflict`와 `currentSha256`을 준다.

### 7.2 변환표

`server-rs/crates/af-desk-server/src/features/af_cli/cli.rs`(`build_af_op_argv`). 화면 조작 하나에 af 호출 하나다. 조작 목록은 `M1.md` §4. 응답은 af의 종료 코드와 표준 출력을 그대로 담는다. 화면 조작 경로에서 데스크톱이 결과를 해석해 다른 af 호출을 잇지 않는다. 호스트 루프(§7.3 붙이기 루프, §7.7 공장 루프 등)도 직전 호출의 결과를 이어 붙이지 않고, 각 절이 닫은 범위 안에서 board를 근거로 단발 호출만 낸다. 승인·결정·spec 조작의 인자는 화면이 만들지 않고 `af-board/1`의 `actions[].argv`를 그대로 쓴다(§19).

- **화면의 표시 규칙과 취소 대상 고정 (모델 12, #135).**
  1. **카드는 `card_state` 그대로 그린다.** 종료 코드 `0`으로 카드를 `CANCELLED`로 바꾸지 않는다(이미 완료된 run에도 `0` + `{"already":"done"}`이 온다).
  2. **요청 띠 다섯 가지(+ 완료 시 띠 없음)**는 누른 요청 하나에 대해 응답·효력·내구 접수를 가른다:
     - `요청 중`: 보낸 직후(기한 있음). 주장 없음.
     - `접수됨`: 응답 `0`(단 `already: "done"` 제외), 응답 `4`이면서 표준 출력 `pending`에 `intent_durability`가 **없음**, 또는 board가 그 run을 `CANCELLED`(요청 대상이면 `requests[].state == "cancelled"`)로 보임. 전원이 나가도 남음을 주장한다.
     - `취소 중 · 저장 확인 대기`: 응답 `4`에 `pending: intent_durability`가 있음, 또는 응답 없이 board가 `ABORTING`을 보임. 효력만 주장하고 내구 접수는 주장하지 않는다.
     - `이번 요청 거절됨(코드)`: 응답 `1`, `3`, `2`, `78`. 이 호출이 접수되지 않았다는 것만 뜻한다.
     - `접수 여부 미확인`: 연결 실패, 기한 만료, 종료 코드 없는 닫힘(`75` 포함).
     - `(띠 없음)`: 응답 `0` + `{"already":"done"}` 또는 board가 완료로 보임.
  3. **"미접수"를 확정하지 않는다.** board에 표지가 한 번 안 보여도 VM에서 명령이 진행 중일 수 있으므로 "접수 여부 미확인"을 유지하고 같은 대상으로 다시 누를 수 있게 한다.
  4. **닿지 않게 되면** `취소 중 · 저장 확인 대기`를 `접수 여부 미확인`으로 내린다(전원 장애로 미내구화 표지가 사라졌을 수 있다).
  5. **취소의 대상 고정.** 화면의 취소 버튼은 누른 순간 화면에 보이던 `run`(genesis 전이면 `request_id`)을 요청에 박는다. `card`/`--origin` 형태는 화면의 취소에서 쓰지 않는다(모델 12 R8). 다시 누르기는 같은 값으로만 한다.
- **`POST /api/af/start` 커스텀 조합·kit 거절 HTTP 계약 (`afdesk/5` · `afdesk/12`, #166).** `POST /api/af/start`가 0단계 결정적 거절을 받으면 세션을 실패로 만들지 않고(§7.5 P3, §11) 아래 HTTP 상태와 판별 진단 필드(`AfOperationResult.diagnostic`)를 반환한다. 이 매핑은 `server-rs/` Wave 2(`POST /api/af/:op`)와 `af-shadow-verifier` 동치성 검증의 기준 계약이다.
  - `composition_invalid`(종료 코드 `2`) → HTTP `422`, `diagnostic: { code: "composition_invalid", exitCode: 2, message: string, errors?: Finding[] }` (`Finding`: `{ code: string, path?: string, message: string, cycle?: string[], related?: string[] }`)
  - `kit_too_old`(종료 코드 `78`) → HTTP `409`, `diagnostic: { code: "kit_too_old", exitCode: 78, message: string }`
  - `kit_upgrade_blocked`(종료 코드 `78`) → HTTP `409`, `diagnostic: { code: "kit_upgrade_blocked", exitCode: 78, message: string }`
  - 응답 본문은 기존 `code`, `stdout`, `stderr` 필드를 그대로 유지하며, `422`/`409` 이외의 비정상 종료는 기존 오류 매핑을 따른다.
- **읽기 전용 `POST /api/af/cost` 조작 (#700, #667 P8, 소유자 결정 D5③).** 본문 `{"project", "run"}`을 `af cost --run <run> --by task`(cwd는 해당 프로젝트, `kind: "read"`, 읽기 기본 기한 10초, `human: false` 고정으로 `AF_HUMAN_SURFACE` 미부착) 단발 호출 하나로 변환한다. `project` 누락이나 안전 토큰 검증 실패(빈 값, `-` 시작, 공백·제어문자, 경로 구분자·`..`)는 `af`를 부르지 않고 HTTP `400` `invalid_request`로 거절한다. 응답은 `af`의 종료 코드·표준 출력·표준 오류를 가공 없이 전달하고 `<home>/af-calls.jsonl`에 기록한다.

### 7.3 붙이기 루프

`card_state == "IDLE"`이고 `host`가 이 데스크톱의 호스트 id(§15.3)인 카드에 호스트(서버 또는 러너)가 `af scope exec`로 워커를 붙인다. 거부는 건너뛴다. 대상의 원본은 제어 원장이다(`start.requested.host`, `host.claimed`). 서버 DB에 두지 않는다.

- **되풀이 제한과 정체 상한 (B, `ADR-0002` §2.3).** 값은 호스트 설정 `settings.af.attach`에만 둔다. 게이트, 중단, 조정은 이 값을 읽지 않는다. 세는 값과 멈춤은 서버 메모리에만 있고 서버를 다시 띄우면 다시 센다.

  | 키 | 기본 | 범위 | 뜻 |
  |---|---|---|---|
  | `fastExitThresholdMs` | 10000 | 0 이상의 정수 | 이 시간 안에 끝난 워커를 빠른 종료로 센다 |
  | `maxFastExits` | 3 | 0 이상의 정수 | 같은 카드에서 빠른 종료가 이만큼 이어지면 쉰다 |
  | `backoffMs` | 300000 | 0 이상의 정수 | 쉬는 시간 |
  | `maxStalledTurns` | 5 | 0 이상 100 이하의 정수 | 같은 카드에서 워커가 이만큼 이어서 끝났는데 `(attempt, waiting.kind, card_state)`가 그대로면 붙이기를 멈춘다 |

  앞의 셋 가운데 하나라도 0이면 되풀이 제한이, `maxStalledTurns`가 0이면 정체 상한이 꺼진다. `AFDESK_B_OFF=1`이나 `AF_B_OFF=1`이면 둘 다 꺼진다. 서버는 `PATCH /api/settings`에서 범위를 벗어난 값을 400 `invalid_settings_patch`로 거절하고, 저장된 값의 형식이 틀리면 그 키만 기본값으로 본다. 정체로 멈춘 카드는 그 세 값 가운데 하나가 바뀌거나, 사람이 "다시 붙이기"를 누르거나, 서버가 다시 뜨면 풀린다.
- **끝난 작업자의 run 이어받기 (B, `ADR-0002` §2.3, #5193).** 붙이기 루프가 띄운 작업자가 끝나도 그 세션의 결속은 남는다. 그래서 새 작업자는 결속되지 못한다. 호스트는 아래를 모두 만족할 때만 이어받고, 그 밖에는 이 규칙이 없을 때와 똑같이 한다.
  1. 그 카드가 위의 붙이기 조건을 모두 지났다(`IDLE`, 이 호스트, 되풀이 제한과 정체 상한 포함).
  2. 보드의 `owner_session_id`(§19)가 서버 DB `af_attach_worker_sessions`(§20.2)의 행과 `(run, 세션)`으로 정확히 같고, 그 행이 `ended`다. `running`이면 기록한 감독자 프로세스가 사라진 것을 부팅 ID와 시작 시각으로 확인한 때에만 `ended`로 바꾼다. 확인하지 못하면 `running`으로 둔다.
  3. `af continue --worktree int-<run> --inspect-action takeover`로 원장 head를 고정한 뒤, `af status --board --run <run>`을 다시 읽어도 `card_state`, attempt, `owner_session_id`가 그대로다.
  - **이어받는 명령은 INV-7의 attempt 회전 하나다.** `action.kind`가 `takeover`인 `af continue --worktree int-<run> --command <파일>`을 범위 밖에서 부른다. `--take-over`와 `--command`는 함께 쓰지 못한다(종료 코드 `2`). 고정한 head가 달라졌으면 `af`가 `superseded`로 거절하고 아무것도 적지 않는다. 최종 잠금 안에서 소유 세션의 `resume` 기록 가운데 아직 원장에 모으지 않은 것을 봐도 `superseded`다.
  - **새 작업자의 결속.** 새 작업자는 회전한 attempt로 `af scope exec`에 들어가고, 첫 입력에 적힌 같은 명령을 다시 부른다. 같은 `command_id`라서 attempt는 더 늘지 않고 영수증만 다시 나온다. 훅이 그 영수증으로 새 세션을 결속한다. 회전한 순간부터 옛 attempt 토큰은 거부된다.
  - **회전은 됐는데 결속 전에 끝난 경우.** `owner_session_id`는 `null`이다. 호스트는 `--resolve-command`로 지금 attempt가 자기 명령의 결과임을 확인하고, `af status --run <run>`의 `binding`이 `unbound`인 때에만 같은 명령을 다시 건넨다. 새로 이어받지 않는다. `bound`이면 `resume`으로 다시 열린 세션처럼 식별자만 가려진 것이므로 건네지 않는다.
  - 이어받기가 `superseded`, `busy`, `unknown`으로 끝나면 이번 바퀴에는 작업자를 띄우지 않는다. 다른 거절이면 이어받지 않고 평소대로 붙인다. 이어받은 작업자의 진행 여부는 회전한 뒤의 attempt로 비교하므로 회전은 진행으로 세지 않는다.
  - 명령 파일은 `<home>/af-attach/take-over/`에 `0600`으로 둔다. 토큰과 비밀은 들어 있지 않다. 보드에서 그 run의 `owner_session_id`를 보거나, run이 끝났거나, 빠진 프로젝트가 없는 보드에서 run이 사라졌으면 지운다.
  - `AFDESK_B_OFF=1`이나 `AF_B_OFF=1`이면 이어받지 않고, 세션 기록(§20.2)과 명령 파일도 건드리지 않는다. 없애는 조건: 코어가 끝난 세션의 결속을 스스로 정리하게 되면 이 규칙과 표를 지운다.
- **붙이기 상태 `attach`.** `GET /api/af/state`와 `GET /api/snapshot`의 `af` 객체에 호스트가 더하는 키다. `af-board/1`의 필드가 아니고 투영 DB에 두지 않는다. 표기는 그 객체의 다른 키처럼 snake_case다. 이 계약을 구현한 서버는 항상 싣는다.

  ```jsonc
  "attach": { "running": true, "host_id": "…"|null, "reason": null|"…", "active_runs": ["<run>"],
              "blocked": [ { "project": "…", "card": "…", "run": "…"|null, "code": "…",
                             "until": "<RFC 3339>"|null, "count": 5|null, "inbox_id": "af:…"|null } ] }
  ```

  `reason`: `not_started`(이 서버에 루프가 없다), `host_not_normal`, `host_id_unavailable`, `attach_state_unavailable`. `blocked[].code`: `no_scope`, `unsupported`, `needs_interactive_session`, `provider_not_locked`, `backed_off`(되풀이 제한. `until`과 `count`가 있다), `stalled`(정체 상한. `count`가 있다). 클라이언트는 모르는 값을 "붙이지 못함"으로 보인다. WS 전용 프레임은 없다.
- **"다시 붙이기" (`POST /api/af/attach/retry`).** 본문 `{"project","card"}`. 그 카드의 되풀이 제한과 정체 멈춤을 서버 메모리에서 지우고 루프를 깨운다. 다음 바퀴가 평소 규칙과 게이트로 붙인다. `af`를 부르지 않고 원장, 제어 원장, 서버 DB에 쓰지 않으며 `af-calls.jsonl`에 남지 않는다. 그래서 §7.2 변환표와 §7.5 P1의 조작에 들지 않는다. 응답 200 `{"ok":true,"cleared":[…]}`(`"backoff"`, `"stalled"` 가운데 지운 것. 없으면 빈 배열). `project`나 `card`가 없으면 400 `invalid_request`, boot-hold면 409 `host_boot_hold`, 루프가 없거나 돌지 않으면 409 `attach_loop_not_running`.

### 7.4 세션 입출력

메시지, steer, interrupt, 도구 승인 질문의 응답, 메시지 큐는 CodeDen 그대로다. af를 부르지 않는다. 일반 Desk 세션의 워크트리 등록·보관·기간 정리·수동 삭제는 §49를 따른다.

- **보관한 대화 보내기 거절과 진행 중 턴 종료 (`#2811`, `#2933`, `#3814`, `#3844`).** 보관한 대화에는 말을 보내지 못한다. `messages`, `steer`, `queue`, `compact`, `queue/:messageId/send-now`는 `pm`과 `orchestrator` 대화면 `409 role_session_archived`, 나머지는 `409 session_archived`이고 쓰기 0이다. `side-chat`은 역할과 관계없이 `409 session_archived`이고 쓰기 0이다. 보관을 자동으로 풀지 않는다. `interrupt`와 `stop`은 받는다. 부모 대화를 보관해도 작업 세션의 진행과 `확인`에서 답하기는 막지 않는다(§54.7). 답하는 중인 대화를 보관하면(`start-fresh`로 보관되는 때도 같다) 진행 중인(`running`, `starting`) 턴은 `interrupted`(`stopReason: "system_interrupted"`)로 끝나고 소유자(`owner`) 대기 `queued` 턴은 지우지 않고 남긴다(`#2817`). `queued_messages`도 남기고, 비사용자 대기 턴(`Host`, `resume_recovery` 등)은 `interrupted`(`stopReason: "system_interrupted"`)로 끝낸다. 보관을 풀어도, 그 뒤 새 말을 보내도, `stop`/`interrupt`를 불러도 남긴 말은 그대로 남고 자동으로 보내지 않는다. 사람이 하나씩 보내거나 지운다. 보관하지 않은 대화의 줄 선 말은 지금처럼 차례로 보낸다. 프로젝트 보관·복원 때도 같은 규칙으로 줄 서 있던 말을 남기고 자동 보내기를 막는다.

- **바뀐 것이 없는 읽기 (`#3140`).** `GET /api/sessions`(`?ids=...` 포함), `GET /api/sessions/:id`, `GET /api/snapshot`은 범위 필터가 끝난 최종 응답 본문으로 `ETag`를 계산해 싣고, `Cache-Control: no-cache`(기존 `no-store`가 없으면)와 `Vary: Authorization, Cookie`(기존 토큰 보존)를 붙인다. `GET /api/sessions`와 `GET /api/sessions/:id`는 강한 태그(`"..."`), `GET /api/snapshot`은 시각(`generatedAt`)과 목록 판 번호(`afInboxVersion.revision`)를 뺀 약한 태그(`W/"..."`)다. 요청의 `If-None-Match`가 RFC 9110 약한 비교(쉼표 목록, `*` 포함)로 지금 값과 같으면 본문·`Content-Type`·`Content-Length` 없이 `ETag`·`Cache-Control`·`Vary`를 실어 `304`를 돌려준다. `Cache-Control: no-store` 응답과 오류 응답에는 `ETag`나 `304`를 붙이지 않는다. 이 헤더를 보내지 않은 요청의 응답 본문은 지금과 같다.

- **세션 명령·스킬 목록 프로바이더 재지정 (`GET /api/sessions/:id/commands`).** 선택 쿼리 `?provider=`를 받는다. 생략하거나 공백뿐이면 `session.provider`를 그대로 쓰고, 값이 있으면 `GET /api/projects/:id/commands?provider=`·`GET /api/commands?provider=`와 같은 `SupportedProvider` 설명자 규칙으로 검증한다(지원하지 않는 값은 `400 invalid_request`). 작업 디렉터리(`resolve_session_read_workspace_dir`), 프로젝트 없는 역할 분기, 제한된 모바일 토큰의 호스트 홈 숨김은 바꾸지 않는다.

- **손으로 압축 (`#2831`).** `POST /api/sessions/:id/compact`는 도는 턴만 멈춘다. 줄 선 말은 지우지 않고 압축한 뒤 차례로 보낸다. 쉬는 대화를 압축하면 남아 있던 말은 그대로 두고, 압축 때문에 보내지 않는다. 응답 `status`는 압축 전 상태가 `idle`이 아니고 줄 선 말이 남으면 `queued`, 나머지는 `idle`이다. 자동 압축도 줄 선 말을 건드리지 않는다. `stop`과 `interrupt`는 이전처럼 줄 선 말을 취소한다.

- **압축 요청이 다시 올 때 (`#3382`).** 이미 압축이 끝나고 다음 턴을 기다리는 대화에 `POST /api/sessions/:id/compact`가 다시 오면 도는 턴을 멈추지 않고 `manualCompactCount`를 늘리지 않으며 지금 상태를 그대로 돌려준다.

- **프로젝트 주석 금지 정책 diff 결과 (`commentPolicy`).** `POST /api/sessions/:id/diff` 응답의 선택적 읽기 전용 필드다. 해당 프로젝트의 `noCommentPolicy`가 `true`일 때만 `af-adr-lint` 주석 검사기로 diff 추가 줄(Rust, TS/JS, Kotlin, Swift, Python)을 검사해 `{"checked":true,"violations":[{"file","line","kind","rule","message"}],"totalCount":N,"truncated":bool,"partialContext":bool}` 형식으로 싣는다. `noCommentPolicy`가 `false`이거나 부재하면 검사하지 않고 키를 생략한다. `truncated`는 `violations` 목록이 상한(200건)으로 잘렸거나, 입력 diff가 상한으로 잘려 검사하지 못한 추가 줄이 있거나, 워크트리 전체 본문 읽기 상한(2 MiB/파일·누적 16 MiB·256파일)을 초과한 경우 `true`다. `partialContext`는 전체 파일 본문 대신 diff 변경 구간(`synthesize_content`)만으로 검사한 지원 언어 파일이 1개 이상 있을 때(과거 기록 diff, 본문 읽기 상한 초과, 심볼릭 링크·비정규 파일·디스크 부재·본문 불일치 폴백) `true`다. 표시 전용이며 `af`를 부르지 않고 `run.done`을 막지 않는다.

- **diff 사전 위험 브리핑 (`riskBriefing`).** `POST /api/sessions/:id/diff`(실시간·비교·과거 기록) 응답의 선택적 읽기 전용 필드다. 모델 호출 없이 `af-review-gate::classify_tier`와 저장된 `completion_check_chains`·프로젝트 검사 설정만으로 결정적으로 계산한다. 형식은 `{"schema":1,"riskTier":"low"|"standard"|"human_required","hardestToUndoPaths":[{"path","reason","matchedGlob"?}],"hardestToUndoTotalCount":N,"hardestToUndoTruncated":bool,"diffIncomplete":bool,"verifiedScope":[{"command"?,"status","reason"?,"exitCode"?,"timedOut"?,"chainId"?,"originTurnId"?}],"unverifiedScope":[…],"verifiedTruncated":bool,"unverifiedTruncated":bool}`이다. `hardestToUndoPaths`는 비밀·마이그레이션·인증·보안·CI/설정·정책·삭제(`deleted_path`) 경로를 우선순위·경로 오름차순으로 정렬하고 최대 50건으로 제한한다. `agentflow-desk` 저장소 전용 경로 규칙은 실제 `agentflow-desk` 저장소 구조일 때만 적용하며 일반 사용자 프로젝트에는 범용 위험 경로와 파일 삭제만 적용한다. `verifiedScope`에는 현재 검사 해시·턴·코드 지문(`codeFingerprint`, 실시간·비교 diff 기준)이 일치하고 실제 실행해 통과한 명령만 싣는다. `unverifiedScope`에는 `failed`(`superseded_by_retry` 포함)·`stale`(`config_changed`·`newer_turn`·`code_changed`)·`not_run`(`no_completion_checks_run`·`check_in_progress`·`check_state_unavailable`·중단 사유) 항목을 최대 50건으로 싣는다. 비소유자(`!is_owner`) 응답에는 승인된 명령만 노출하고, 경로와 명령(공백 구분 비밀 인자 포함)은 반환 전에 민감 정보를 가리거나 생략한다. 읽기 전용이며 `af`를 부르지 않고 `run.done`을 바꾸지 않으며 `AFDESK_B_OFF=1`에서도 사실 기록을 그대로 읽는다.

- **다른 대화와 비교 (`#3383`).** `POST /api/sessions/:id/diff`의 `kind: "compare"`는 `sessionId` 대화의 마지막 체크포인트와 비교하고 `against`를 싣는다. 다른 프로젝트는 `409 different_project`, 다른 실행기는 `409 different_runner`, 체크포인트가 없으면 `409 no_checkpoints`, 볼 수 없는 대화는 `404 session_not_found`다.

- **파일 읽기 경로 원점 일치 (`#4594`).** `GET /api/sessions/:id/git/status`와 `POST /api/sessions/:id/diff`(실시간·비교·과거 기록)의 각 `files[]` 항목은 기존 `path`(저장소 최상위 상대 경로; 복구·리뷰·위험 브리핑·주석 정책용)를 그대로 유지하고, 서버가 직접 검증한 선택 필드 `sessionPath?: string`과 `projectPath?: string`을 추가로 실을 수 있다. `sessionPath`는 `resolve_session_read_workspace_dir`(별도 워크트리면 해당 워크트리, 아니면 기록된 작업 폴더) 안에서 구성 요소(`Path::components`) 단위 접두사 비교와 심볼릭 링크 미추종·금지 세그먼트 검증을 통과한 실제 정규 파일의 상대 경로다. `projectPath`는 세션에 미보관 등록 프로젝트가 있고, `resolve_session_read_workspace_dir`의 디렉터리 정체성이 `project.path`와 같으며(별도 워크트리 아님), `validate_relative_viewer_path`와 정규 파일 검증을 통과한 상대 경로다. 별도 워크트리 세션은 `projectPath`를 생략하고 `sessions/:id/files/content`로만 연다. 프로젝트 밖, 다른 워크트리, 접두사가 비슷한 형제 폴더(`packages/api` vs `packages/api-v2`), 삭제·디렉터리·심볼릭 링크·금지 경로, 기준이 모호한 과거 기록 상대 경로(하위 폴더 프로젝트)에서는 두 필드를 생략한다. Mac(`desk-gpui`)과 웹(`files-panel`)은 이름 추측·`404` 폴백·로컬 Git 탐색·권한 확대 없이 서버가 내려준 `projectPath`·`sessionPath`만 사용하며 둘 다 없으면 열기를 차단한다.

- **대화 갈라내기 (`#2667`).** `POST /api/sessions/:id/fork`는 새 세션을 위한 전용 git 워크트리(`desk_created`)를 만든다. 원본 세션의 `cwd`, 브랜치, 대화 기록은 바꾸지 않는다.
  - **지원 대상.** git 저장소의 `agent` 세션만 지원한다. git 저장소가 아닌 프로젝트, 일상 대화, `af`에 결속된 세션, 다른 역할의 세션은 `400 fork_unsupported`다. 실행 중이거나 대기 중인 세션은 `409 turn_running`, 원본 워크트리 폴더가 다른 폴더로 교체된 세션은 `409 worktree_identity_mismatch`다.
  - **코드.** `turnId`가 오면 그 턴 끝에 기록한 체크포인트를 복원한다. 체크포인트가 없으면 `404 checkpoint_not_found`, `turnId`가 원본 세션에 속하지 않으면 `400 invalid_request`다. `turnId`가 없으면 추적 파일의 미커밋 변경과 미추적 파일을 포함해 현재 작업 트리를 옮기며, `.gitignore`에 맞는 파일과 서브모듈 내부 변경은 제외한다. 심볼릭 링크는 워크트리 루트 밖으로 벗어나거나 `.git`(대소문자·비가시 유니코드 별칭 및 동일 inode 포함)을 가리키지 않도록 검사하며, 저장소에 이미 추적되거나 체크포인트에 포함된 루트 탈출·연쇄 탈출 심볼릭 링크와 `.git` 별칭은 `409 worktree_setup_failed`로 거절하고 정리한다.
  - **실패 정리.** 워크트리 생성이나 코드 복사가 실패하면 새 세션을 만들지 않고, 이번 호출이 실제로 생성했고 정체성이 확인된 워크트리와 브랜치만 정리한다.
  - **대화 인계.** `side_chat`과 같은 경로와 상한(최근 12턴, 전체 8,000자, 메시지당 2,000자, user/assistant 텍스트만, 도구 출력 제외, 첨부는 파일명만, `af_redact` 비밀 가림)으로 원본 대화를 새 세션 첫 턴에 넘긴다. `turnId`가 오면 그 턴까지만 포함하며 원본 세션에 없으면 `400 invalid_request`다. `turnId`가 없으면 갈라낸 시점의 기준선을 기록해 이후 원본 턴이 섞이지 않게 한다. 이후 턴에 `resumeToken`이 없으면 원본 인계와 갈라낸 세션의 이전 턴을 합쳐 상한 안에서 최신 순으로 앞에 붙인다.
  - **정리.** 새 워크트리는 `desk_created`로 기록하며 §49의 보관·기간 정리·수동 삭제 규칙을 따른다.
  - **능력 표기.** `runner.providers[].capabilities.fork`는 첫 턴 인계를 받는 프로바이더면 `true`, 아니면 `false`다(설명자 기반, 프로바이더 이름 분기 0건).
  - **실행 경로·자동 이름.** `turnId` 없는 일반 분기는 워크트리 쓰기 임대를 대기(`409 workspace_lease_timeout`, 종료 중 `503 shutting_down`)한 뒤 `HEAD`와 작업 트리를 복사한다. `turnId`가 있고 원본 워크트리가 남아 있는 분기는 임대를 얻지 못해도 `HEAD`가 브랜치(`refs/heads/*`) 위면 대기 없이 그 브랜치 끝 커밋에서 워크트리를 만들고 체크포인트를 복원한다(분리된 `HEAD`나 조회 불가면 일반과 같이 임대 대기). 원본 세션·프로젝트 보관(`409 session_archived`·`409 project_archived`)과 퇴역 중 경로(`409 worktree_retiring`)는 거절한다. 새 경로(`<sibling_workspace_root>/derived/<new_session_id>`, 부모 `0700`)와 브랜치(`codeden/fork/<원본 앞 8자>-<새 ID 앞 8자>`) 자동 생성을 유지해 같은 제목 중복 시 충돌을 막으며, 이름 접두사와 원격 우선 스위치는 추가하지 않는다.
  - **권한·비밀·경로 보호.** 인증·접근은 §7.6을 따른다(`mobile:readonly` `403 forbidden`, `mobile:standard` 허용 프로젝트 한정·비허용 `404 session_not_found`, 호출자 `ElevationGrant`·원본 읽기 전용 제한·`blackbox`·클라이언트 정책 필드 제거 유지). git 호출은 `configure_isolated_git_cmd`로 게시 자격증명 환경 변수를 제거하고 `GIT_CONFIG_GLOBAL=/dev/null`·`GIT_CONFIG_NOSYSTEM=1`·`GIT_TERMINAL_PROMPT=0`으로 격리하며 자동 원격 갱신(`fetch`·`pull`)을 하지 않는다. 파일 복사는 `O_NOFOLLOW`·부모 심볼릭 링크 미추종(`walk_no_symlink_components`)·안전 상대 경로 검사를 강제하며, 미리보기와 오류 응답에도 비밀·자격증명·인증 헤더 원문·심볼릭 링크 대상·파일 본문을 싣지 않는다.
  - **원격 기기 선택.** 새 원격 선택 수단이나 자동 원격 접근을 두지 않고 §7.6의 기존 연결(`local`·`ssh-attach`·`tailscale-remote`·옵트인 `encrypted-remote`)을 그대로 쓴다. 요청을 받은 실행 서버가 자신이 아는 값만 반환하며 타 호스트 대리 조회를 금지한다.
  - **실행 직전 읽기 전용 미리보기와 확인 실행.** 구형 클라이언트의 `POST /api/sessions/:id/fork` 호환은 유지한다. 확인 기반 분기는 실행 경로와 완전히 분리된 `POST /api/sessions/:id/fork-preview`(읽기 전용)와 `POST /api/sessions/:id/fork-confirm`(확인 실행)을 쓴다. `fork-preview`는 디렉터리 생성(`mkdir`)·git 쓰기·외부 통신·DB 쓰기 없이 실제 분기와 같은 검증 로직으로 실행 서버(`environmentId`·`ingress`), 원본 폴더·예정 경로/브랜치, 출발 커밋(`head`·`busy_branch_head`·체크포인트 복원 구분), 로컬에 저장된 원격 추적 기준 대비 차이(자동 `fetch` 없음, 확인 불가 시 `unknown`), 미커밋 변경 포함 여부(특정 턴 복원은 미포함, 일반 분기는 `.gitignore`·서브모듈 제외 개수와 지문)와 서버가 발급한 일회용 `previewToken`(호출자·세션 결속, 개수·유효 시간 제한)을 돌려준다. 미리보기 조회·닫기·취소는 새 대화·브랜치·폴더·원격 갱신을 `0`건으로 둔다. `fork-confirm`은 유효한 `previewToken`이 필수이며 클라이언트 임의 경로·브랜치·세션 ID 지정(`400 invalid_request`), 만료·재사용·타 호출자/타 세션·동시 사용 및 미리보기와 다른 요청 옵션(`409 stale_observation`)을 거절한다. 실행 직전과 DB 등록 직전에 원본 상태·정체성·출발 커밋·체크포인트·미커밋 지문·원격 기준·대상 경로 비충돌을 재대조하며, 하나라도 바뀌었거나 충돌하면 새 대화·브랜치·폴더 `0`건으로 `409 stale_observation`로 거절해 재확인을 요구한다(새 DB 테이블 없음, `boot-hold` 중 `fork-confirm` 차단).

- **줄 선 말 (`#2828`).** 답변 중에 보낸 말은 줄을 서고 앞 턴이 끝나면 차례로 나간다. `POST /api/sessions/:id/queue/:messageId/send-now`는 도는 턴을 멈추고 고른 말을 다음 턴으로 보낸다. 나머지 말은 순서를 지킨다. 어느 프로바이더든 같다(`capabilities.steer`를 보지 않는다). 도는 턴이 없어도 고른 말을 보낸다. 이미 나갔거나 지운 말은 `409 already_sent`다. 그 턴의 권한은 보낸 쪽과 누른 쪽 가운데 좁은 쪽이다. 소유자는 모든 말을 고치고(`PATCH`) 지우고(`DELETE`) 지금 보낼 수 있다. `mobile:standard`는 허용된 프로젝트의 일반 대화와 PM 대화에서 사람이 보낸 말을 지우고 지금 보낼 수 있다(§7.6). 내용은 소유자만 고친다. 휴대폰의 고치기, 홈 대화와 `af` 작업에 줄 선 말, 봇이나 서버가 넣은 말, 보낸 쪽이 적히지 않은 말은 `403 owner_required`, 다른 프로젝트는 없는 대화와 같은 `404 session_not_found`, `mobile:readonly`는 `403 forbidden`이고 모두 쓰기 0이다.
- **도는 턴에 전하기 (`#4835`, 설계, 구현 전).** 보통 말은 위처럼 줄을 선다. 사용자가 줄 선 말에서 `지금 전하기`를 고를 때만 도는 턴에 넣는다. 팀은 멈추지 않는다.
  - 경로는 `POST /api/sessions/:id/queue/:messageId/deliver`다. 부를 수 있는 사람은 `send-now`와 같다. `capabilities.steer`가 `true`인 프로바이더와 버전에서만 단추가 보인다. 아니면 `409 steer_unsupported`이고 말은 줄에 남는다. 지금 값은 모두 `false`다(`server-rs/crates/af-desk-server/src/model_discovery.rs:1544`). 기존 `steer` 경로는 도는 턴을 멈추므로 이 일에 쓰지 않는다(`server-rs/crates/af-desk-db/src/write_sessions.rs:5471`).
  - 넣기 직전에 보낸 사람의 연결과 권한을 다시 확인한다. 권한이 도는 턴보다 좁으면 `409 steer_not_allowed`이고 줄에 남는다. 연결이 풀렸으면 아래 멈춘 말이 된다. 멈춘 말은 넣지 못한다.
  - 도는 턴에 넣은 말은 새 시작 권한을 만들지 않는다(§18.4). 그 턴의 권한도 바뀌지 않는다.
  - CLI가 말을 받았다고 답한 뒤에만 `전달됨`으로 적는다. 보내지 못했으면 줄에 남는다. 받았는지 모르는 채 턴이 끝나면 `전달을 확인하지 못했어요`로 두고 스스로 다시 보내지 않는다. 사용자가 다시 보내거나 지운다.
  - 넣은 말에 답하기 전에는 턴을 정상 종료로 닫지 않는다.
  - 팀이 도는 턴에서 `send-now`(`지금 보내기`)를 누르면 먼저 `팀원 n명을 멈추고 보내요.`를 보인다. 팀이 모두 멈춘 뒤 다음 턴을 시작한다(§54.7).
- **멈춘 말 (`#3192`).** 휴대폰 연결을 끊으면 그 휴대폰이 보낸 줄 선 말을 멈춘 말(`held`)로 바꾼다. 끊음은 소유자의 기기 하나 해제와 전체 해제, 휴대폰의 연결 해제와 로그아웃, 키가 바뀌어 서버가 한 해제, 연결 기한 만료를 말한다. 휴대폰 권한은 끊고 다시 연결해 줄이므로 권한 줄이기도 같은 규칙을 따른다. 이 규칙은 위 **손으로 압축 (`#2831`)**·**줄 선 말 (`#2828`)**·§7.6 **휴대폰의 줄 선 말 (`#2817`)**에 더해 적용한다.
  - 서버는 줄 선 말마다 로그인 정보에서 확인한 보낸 휴대폰을 저장한다. 요청 본문이 적은 값은 쓰지 않는다.
  - 서버는 줄 선 말을 시작하기 직전에도 보낸 휴대폰이 아직 연결돼 있는지 확인한다. 연결이 없으면 시작하지 않고 멈춘 말로 바꾼다. 서버를 다시 켜도 같다.
  - 같은 휴대폰을 다시 연결해도 멈춘 말은 풀리지 않는다.
  - 멈춘 말 뒤에 선 말은 보낸 사람과 관계없이 기다린다. 멈춘 뒤에 새로 보낸 말도 뒤에 줄을 선다.
  - 멈춘 말은 `send-now`와 `DELETE`로만 없어진다. 소유자만 부를 수 있다. 내용 고치기(`PATCH`)도 소유자만 한다. 자동으로 보내기, 대화 복구, 다시 시작을 비롯한 다른 길은 멈춘 말을 시작하지 않는다.
  - `stop`, `interrupt`, 바로 보내기(`message`·`send`·`respond`, `whenBusy: "interrupt"`)는 멈춘 말을 취소하지 않는다. 뒤에 선 평소의 줄 선 말은 지금처럼 취소한다.
  - 소유자의 바로 보내기는 새 말을 바로 보내고 멈춘 말은 그 자리에 남는다. 소유자가 아닌 호출자의 바로 보내기는 멈춘 말 뒤에 줄을 선다.
  - 소유자가 멈춘 말을 보내거나 지우면 뒤의 말은 자동으로 차례로 나간다. 뒤의 말 가운데 끊긴 휴대폰의 말은 다시 멈춘 말이 된다.
  - 휴대폰은 멈춘 말 뒤에 선 말을 지금 보내 순서를 앞지를 수 없다(`403 owner_required`). 지우기는 지금 규칙대로 한다.
  - 소유자가 보낸 멈춘 말의 권한은 지금 규칙대로 보낸 쪽과 누른 쪽 가운데 좁은 쪽이다.
  - 턴 상태는 `queued` 그대로다. 멈춘 말과 그 뒤의 말만 남고 도는 턴이 없으면 대화 상태는 `idle`이다(압축 응답의 `status`도 같다). `stop` 뒤에는 지금처럼 `stopped`다.
  - 이미 도는 턴은 이 항목이 바꾸지 않는다.
  - 멈춘 말이 있는 대화는 보관할 수 없다. `POST /api/sessions/:id/archive`는 호출자와 `force`에 관계없이 `409 held_messages_pending`으로 거절하고, `message`로 멈춘 말을 먼저 보내거나 지우라고 알린다. 거절하면 아무것도 바꾸지 않는다. 도는 턴, 터미널, 줄 선 말, 워크트리는 그대로다.
  - 새 대화 시작(`start-fresh`)이 보관할 PM·오케스트레이터 대화에 멈춘 말이 있으면 같은 코드로 거절한다. 대화를 보관하지도 새로 만들지도 않는다. 자동으로 하는 보관은 멈춘 말이 있는 대화를 건너뛴다.
  - 프로젝트에 멈춘 말이 있는 대화가 하나라도 있으면 프로젝트 보관(`DELETE /api/projects/:id`와 `af project remove`를 부르는 길)을 같은 `409 held_messages_pending`으로 거절한다. `af`를 실행하기 전에 확인하고, 거절하면 아무것도 바꾸지 않는다.
  - `stop`한 대화(`stopped`)에서도 소유자는 멈춘 말을 `send-now`로 보낼 수 있다.
  - 이미 보관한 대화에 멈춘 말이 있으면 소유자가 보관을 풀고 보내거나 지운다. 보관을 풀지 않아도 소유자의 `DELETE`는 멈춘 말에 한해 된다(`409 session_archived`·`409 role_session_archived`의 예외). `send-now`와 `PATCH`는 지금처럼 거절한다. 지운 뒤에도 보관한 대화에서는 뒤의 말을 시작하지 않는다.
  - **업그레이드.** 이 규칙 전에 줄 선 말 가운데 휴대폰 권한(`mobile:standard`)으로 적힌 말은 보낸 기기를 알 수 없으므로 모두 멈춘 말로 바꾼다. 보낸 쪽 기록이 없는 말도 멈춘다. 서버는 새 판으로 처음 켤 때, 줄 선 말을 하나라도 시작하기 전에 바꾸고 확인함 행도 만든다. 두 번 켜도 결과는 같다. 기기 이름은 `null`이다.
  - **응답과 사건.** 줄 선 말에 선택 필드 `state`(`"held"`만, 없으면 평소의 줄 선 말), `heldReason`(`"phone_access_changed"`), `deviceName`(문자열 또는 `null`)을 더한다. `deviceName`은 소유자 응답에만 싣는다. `GET /api/sessions/:id/queue`, 대화 읽기, 지우기·보내기 응답의 `messages`가 같은 값을 싣는다. 말이 멈추면 같은 `id`로 `message.queued`를 다시 보내고 `session.updated`를 보낸다. 새 사건 이름과 `message.dequeued`의 새 이유는 더하지 않는다. 기기 번호는 앱에 보내지 않는다.

- **보관된 대화의 줄 선 말 (`#3380`).** 보관된 대화의 `PATCH /api/sessions/:id/queue/:messageId`와 `POST /api/sessions/:id/queue/:messageId/send-now`는 `409 session_archived`(역할 대화는 `409 role_session_archived`)이고 쓰기 0이다. `DELETE`는 `queued_messages` 항목은 보관하기 전과 같은 사람이 지울 수 있고, `turn-` 대기 턴 삭제는 역할 대화에서만 허용된다(§7.6, `#3844`). 어느 경우든 대화는 보관된 채로 남는다.

- **저절로 나가는 줄 선 말의 권한 (`#3409`).** 저절로 나가는 줄 선 말은 그 말의 대기 권한 기록으로만 돈다. 기록이 없으면(멈추기·긴급 정지·정책 중단 등으로 지워진 뒤) 따로 남긴 보낸 사람 기록을 쓰지 않고 가장 좁은 권한으로 돈다(`ElevationGrant::Absent`, 지켜보는 사람 없음). 승인을 묻는 대화에서도 승인 요청 없이 거절될 수 있다. `지금 보내기`는 보낸 쪽과 누른 쪽 가운데 좁은 쪽 권한으로 돈다.
- **대화의 결과물 (`#3224`).** 대화의 턴에서 AI가 만든 문서형 파일을 서버가 결과물로 등록한다. 모든 프로바이더와 모델에 같은 방법을 쓴다. 도구 호출, 파일 변경 신호, 답의 글에 기대지 않는다.
  - **찾기.** 서버는 턴 시작과 끝에 그 대화의 작업 폴더에서 대상 확장자 파일의 목록을 비교한다. 새로 생겼거나 내용이 바뀐 파일이 대상이다. git 저장소에서는 git이 무시하는 파일을 뺀다.
  - **대상 확장자.** 문서(`md`, `txt`, `pdf`, `html`, `docx`, `pptx`), 표(`csv`, `tsv`, `xlsx`), 검증된 차트 JSON(`json`), 저장된 노트북(`ipynb`), 그림(`png`, `jpg`, `jpeg`, `webp`, `gif`, `svg`), 소리(`mp3`, `wav`, `m4a`), 영상(`mp4`, `mov`, `webm`)이다. 일반 코드와 설정 파일은 결과물이 아니며 Diff에서 본다.
    - **`json` 내용·형식 검증.** UTF-8(NUL 없음), `1 MiB` 이하, 구조 한도(깊이 `64`, 배열 `10,000`, 객체 키 `200`, 노드 `100,000`) 안에서 최상위 객체의 `schema`가 `nara.report.v1`·`afdesk.chart/1`·`report.v1` 중 하나이고, 비어 있지 않은 `title`(160자 이하)과 `kpis`(최대 8)·`channels`/`series`/`items`(최대 32, 값 0 이상)·`posterMix`/`breakdown`(최대 16, 값 0 이상) 중 1개 이상이 유효할 때만 `file`·`application/json`으로 수집한다.
    - **`ipynb` 내용·형식 검증.** UTF-8(NUL 없음), `2 MiB` 이하, 같은 JSON 구조 한도 안에서 최상위 객체의 `nbformat`이 정수 `4`, `cells`가 `1..=200`개 객체 배열이고, 각 셀의 `cell_type`이 `markdown`·`raw`·`code` 중 하나(`source`가 있으면 문자열 또는 문자열 배열, `outputs`가 있으면 배열)일 때만 `file`·`application/x-ipynb+json`으로 수집한다.
    - 일반 `.json`(설정·임의 구조)·손상·한도 초과·형식 불일치 파일은 결과물 후보가 아니므로 복사나 `notice` 없이 조용히 제외한다. 턴 시작 사전 해시는 기존 형식 우선으로 남은 예산(32 MiB, 3초) 안에서 작은 `.json`·`.ipynb`부터 `nofollow`와 검증 최대 바이트 한도로 읽어 형식 검증을 통과한 파일의 지문만 보관하고 일반 JSON이나 잘못된 `.ipynb`는 이전 지문을 보관·등록하지 않으며, 시작 해시가 없는 `.json`·`.ipynb`도 `mtime`이 바뀌면 검증 후보로 넣는다. 새 파일과 크기나 `mtime`이 바뀐 파일을 먼저 검사하고 시작 해시가 있으나 크기·`mtime`이 같은 파일은 뒤에 검사한다. 내용 검증 읽기 한도는 턴당 후보 `200`개, 읽기 합 `48 MiB`, 누적 검증·읽기 시간 `2`초(다른 파일 복사·`sync_all` 시간 제외)이며, 이 상한 때문에 확인하지 못한 후보는 조용히 빼지 않고 `notice`로 개수와 이유를 알린다. 최종 복사하는 실제 바이트(기존 중복 결과 파일 포함)에 같은 검증을 적용해 검사 후 교체로 일반 JSON이나 잘못된 `.ipynb`가 저장·등록되지 않게 한다. 실행·외부 요청은 하지 않고 기존 보호 경로·시간 예산·중복·동시성 규칙을 유지한다.
  - **뺀다.** 자격 증명과 보호 경로(§30.6, 읽기 금지 파일 규칙), `.git`, `.agent-flow`, 심볼릭 링크, 작업 폴더 밖의 파일.
  - **누가 만들었는지 모르면 등록하지 않는다.** 같은 작업 폴더에서 파일을 쓸 수 있는 다른 턴이 겹쳐 돌았으면 그 턴의 파일은 등록하지 않는다. 지어내지 않는다.
  - **저장.** 서버는 파일을 `<home>/artifacts/<sessionId>/results/`에 복사한다. 원본이 바뀌거나 워크트리를 지워도 그때의 결과물이 남는다. `path`는 서버 데이터 폴더 기준 상대 경로다.
  - **한도.** 파일당 20MB, 턴당 20개와 합 200MB다. 차트·노트북 내용 검증은 턴당 후보 200개, 읽기 합 48 MiB, 누적 검증·읽기 시간 2초다. 데이터 볼륨 빈 공간이 2GB 아래면 복사하지 않는다. 못 담은 파일이 있으면 그 대화에 `notice` 항목으로 개수와 이유를 알린다. 조용히 빼지 않는다.
  - **행.** `sessionId`, `projectId`, `threadId`, `itemId`를 채운다. `itemId`는 그 턴의 마지막 답 항목이고, 답이 없으면 그 턴의 마지막 항목이다. `name`은 작업 폴더 기준 상대 경로다. `kind`는 그림이면 `image`, 나머지는 `file`이다. 같은 대화의 같은 `name`은 같은 결과물의 여러 판이며 가장 새 행이 지금 판이다.
  - **한 번만.** `id`는 대화, 턴, `name`으로 정한다. 서버를 다시 켜거나 끝 처리를 다시 해도 행이 늘지 않는다.
  - **실패하거나 멈춘 턴**이 만든 파일도 같은 규칙으로 등록한다.
  - **등록 실패**는 턴의 결과를 바꾸지 않는다.
  - **읽기.** `GET /api/artifacts?sessionId=<id>&origin=turn`은 이 규칙으로 등록한 결과물만 새 것부터 준다. 다시 열어도 같은 목록이다. 앱은 직접 고르지 않는다. 목록 응답(`GET /api/artifacts`)은 `Cache-Control: no-store`다. 내용과 정보는 기존 `GET /api/artifacts/:id`, `…/:id/meta`다.
  - **HTML 미리 보기 읽기.** `GET /api/artifacts/:id?view=html-preview&sessionId=<id>&itemId=<id>`는 `register_turn_results`가 `assistant_message`에 귀속한 `tres-<64 hex>` `file`·정규화 MIME `text/html` 결과만 읽기 전용 JSON `{ artifactId, sessionId, itemId, title, rawSource, htmlPreview }`로 돌려준다(`htmlPreview`는 `afdesk.html-preview/1` 정화 결과). 기존 원문 다운로드(`GET /api/artifacts/:id`, `view` 없음)는 바꾸지 않는다.
    - `view`는 `html-preview`만 허용하며 `view`·`sessionId`·`itemId`는 중복·빈 값·앞뒤 공백·NUL을 거부한다.
    - 기존 프로젝트 권한(`artifact_in_scope`), `sessionId`/`threadId`/`itemId`·실제 `assistant_message` 일치, 등록 크기·SHA-256 해시 일치, 실행 파일 차단, 기존 sandboxed/nofollow `read_pinned_file_bytes`, 크기 한도 `524,288`바이트(512 KiB), NUL 없는 strict UTF-8을 검증한다.
    - 성공·오류 응답 모두 `Cache-Control: no-store`, `Content-Security-Policy: default-src 'none'; sandbox`, `X-Content-Type-Options: nosniff`를 붙이며 오류 응답에는 `rawSource`를 넣지 않는다.
    - 오류 코드: `400`(`invalid_request`·`invalid_path`), `403`(`forbidden_file`), `404`(`artifact_not_found`), `409`(`artifact_integrity_mismatch`·`preview_changed`), `413`(`preview_too_large`), `422`(`invalid_utf8`).
  - **권한.** 지금 결과물 읽기 규칙 그대로다. `mobile:standard`와 `mobile:readonly`는 허용된 프로젝트의 것만 읽는다. 허용되지 않은 결과물은 목록에서 빠지고, 직접 부르면 `404 artifact_not_found`다. 휴대폰이 결과물을 만들거나 지우는 새 경로는 없다.
  - **사건.** 등록하면 기존 `artifact.created`를 보낸다. 프로젝트를 제한한 휴대폰에는 허용 프로젝트의 것만 보낸다.
  - **옛 자료.** 이전에 만든 파일과 이전 행은 그대로 둔다. `threadId`·`itemId`를 채워 넣지 않는다. 사람 첨부의 등록은 바꾸지 않는다.
  - **그림 하루 한도.** `itemId`가 있는 행은 그림 엔진의 하루 한도에 세지 않는다.
  - **완료가 아니다.** 결과물 등록은 `run.done`, 병합, 카드 완료를 뜻하지 않는다. 완료 판정은 `run.done`뿐이다.
  - **끄기.** 파일 찾기와 복사는 지워도 되는 보조(Class B)다. `AFDESK_B_OFF=1`이면 새로 등록하지 않는다. 이미 등록한 결과물은 그대로 읽는다.

- **인라인 시각 보고서(`report.v1`, D17 S0, §37 제9~10항).** `render_report` MCP 도구가 검증·컴파일한 보고서는 열린 턴의 임시 저장소에 보관되는 `assistant_message` 부속 `genuiBlocks[]`(`presentation: "report.v1"`)다. 턴이 성공하면 최종 본문과 같은 트랜잭션에 원자적으로 저장하고 `agent.item.completed`로 전달한다. 턴이 취소·실패·재시도되거나 계정이 바뀌면 해당 시도의 임시 보고서를 즉시 폐기한다. 도구 성공 응답(`state: "staged"`)은 검증과 임시 보관 성공만 뜻하며 DB 저장 완료나 화면 표시를 보장하지 않는다.

---

### 7.5 같은 동작 — "Codex 앱과 Codex CLI처럼" (요구 2의 정의)

앱은 CLI를 감싼 것이다. 터미널에서 같은 명령을 치면 **같은 실행 파일이 같은 상태를 같은 바이트로 바꾼다.** 아래가 그 정의이고, 각 줄에 시험이 있다(`M1.md` §7).

| # | 규칙 | 지키는 장치 |
|---|---|---|
| P1 | 화면의 모든 조작은 af 호출 **하나**이고, 그 `argv`를 터미널에서 그대로 치면 결과(원장과 제어 원장의 바이트, `af status --board`, INBOX)가 같다 | 변환표(§7.2). 표면을 적지 않는 것(§5.3의 (2)) |
| P2 | 터미널에서 한 일은 앱에 **그대로** 보인다. 앱은 따로 해석해 다른 상태를 만들지 않는다. 앱이 꺼져 있던 동안의 일도 같다 | 투영의 입력은 `af status --all --board`뿐이다(§9, §20). 서버 DB는 af 카드의 상태를 갖지 않는다 |
| P3 | **af 세션의 프로세스가 끝난 것은 실패가 아니다.** 터미널의 `afx abort`가 러너가 띄운 워커를 끝내도 앱은 그 세션을 `failed`로 만들지 않고 `run_failed` 항목을 만들지 않는다. 카드의 상태는 `card_state`뿐이다 | 포크의 프로세스 사건 처리(`cd:apps/server/src/events/reducer/process.ts`의 `crashed` 분기, `cd:apps/runner/src/session-host.ts`)가 af 세션을 건너뛴다(`M1.md` C6) |
| P4 | 보류, 상한, 카드당 하나의 run은 **어느 길로 시작하든** 걸린다(`--request-id` 없이 친 `af start`도) | §3.4의 0·2·4·6·7 |
| P5 | 앱과 터미널은 **같은 상태 뿌리**를 본다. 정하는 규칙은 af에만 있다. 저장소는 자기를 등록한 상태 뿌리를 기억하고, 다른 뿌리로 온 호출은 거부된다(중단의 길은 기억한 쪽으로 간다) | §7.1, §25.1 |
| P6 | 앱이 조작에 쓰는 인자(승인 토큰, spec 개정, 결정의 선택지, 워크트리 경로)는 **af가 낸 것**이다. 앱이 조립하지 않는다 | `af-board/1`의 `actions[]`와 `worktree`(§19) |
| P7 | 프로젝트 목록, kit의 판, 전체 보류는 기계에 하나이고 둘이 같이 쓴다. CLI의 기본 대상은 현재 디렉터리의 저장소이고 `--project`·`--all`로 전부 다룬다 | §25 |

**섞어 쓰기의 판정.** 한 시나리오의 조작을 앱과 터미널에 나눠 실행한 결과가, 전부 터미널로 실행한 결과와 같아야 한다(원장 바이트, board, INBOX). 시나리오는 `M1.md` §7의 E-8–E-10이다. 터미널 쪽 호출은 pty에서 표지 없이 부른다(사람이 치는 것과 같게).

### 7.6 헤드리스 호스트 원격 진입과 접근표 (G9 부분 개정, #135)

`DESIGN.md` §9.2 G9의 `127.0.0.1` 바인딩 원칙과 `remoteAccess`(LAN `0.0.0.0` 비밀번호 방식) 비활성화는 유지한다. 헤드리스 호스트(`--headless-host` 플래그)에서는 기존 `--host-mode-file` 부팅 가드(`quarantine`/`adopting` 차단)를 그대로 유지한 채 사설 tailnet 안의 SSH 포워드(`ssh-attach`)와 Tailscale Serve(`tailscale-remote`)만 연다(Funnel·공인 인바운드 0). 이와 별도로 옵트인 `encrypted-remote`(기본 비활성, `ADR-0044`)는 루프백 바인딩과 `quarantine`/`adopting` 차단을 유지한 채 서울(`asia-northeast3`) 아웃바운드 E2EE 중계만 추가로 허용하며(공인 인바운드 0), Phase 1 구현 전까지는 §28 `remote.encrypted` 표지에 따라 닫혀 있다. `--enable-ssh-attach`(`AFDESK_ENABLE_SSH_ATTACH`)는 기본 꺼짐이며, 비헤드리스 `normal` 호스트에서도 같은 `127.0.0.1` 루프백 바인딩과 G9 차단 목록을 유지한 채 `ssh-attach`만 단독으로 켤 수 있다.

| 진입 | 바인딩 | 누가 | 인증 | 되는 것 | 안 되는 것 |
|---|---|---|---|---|---|
| `local` (주 리스너) | TCP `127.0.0.1:4317` (웹 UI 브라우저는 기동별 `<secret>.localhost:4317` 호스트) | VM 안의 프로세스(CLI, 러너의 MCP, 로컬 데스크톱), 로컬 웹 브라우저 | CLI·데스크톱·MCP는 `Authorization: Bearer <설치 토큰>`; 웹 브라우저는 활성 `<secret>.localhost:4317` 호스트 전용 쿠키(`codeden_token_<port>`) | 전부 | `127.0.0.1`·`localhost`·`[::1]` 및 비활성 `*.localhost`에서의 UI 쿠키 발급·쿠키 인증(`302` 전환 또는 `401`/`403`) |
| `ssh-attach` (`--headless-host` 또는 `--enable-ssh-attach`, 기본 꺼짐) | `127.0.0.1:4327` | SSH 포워드로 들어온 데스크톱 클라이언트(Rust + GPUI `experiments/desk-gpui`) | **기기 세션 쿠키**(범위 `desktop:attach`). 설치 토큰은 **거절** | 웹 UI, API, 이벤트 WebSocket, Tailscale 진입 켜기와 페어링, 프로젝트 최근 자료 전용 읽기(`GET /api/projects/:id/materials`·`GET /api/projects/:id/materials/:materialId`, §46) | `/mcp`(404), 러너, `/api/shutdown`, `/api/secrets`, LAN 접속 설정(`PUT /api/network`, 비밀번호), `/api/files`·`/api/directories`·`/api/fs`(차단 유지), LSP 관리·브리지 전체(`/api/lsp/*`·`afdesk_lsp`, §36) |
| `tailscale-remote` + 모바일 세션 | `127.0.0.1:<임시포트>` ← `tailscale serve` | 폰 네이티브 앱 | bearer 세션(`Host == boundHost`) | 기존 모바일 기능 + QA 요청 조회·승인(§27.2) + 캐시 읽기(`GET /api/updates`(선택 캐시 읽기 전용 `cliUpdateSummary` 포함, `settings.mobile.allowConversationAccountSwitch`와 무관, §32.5·§38)·`GET /api/projects/:id/starter-issues`·`GET /api/sessions/:id/items/:itemId/source`, §34·§35·§38) + 허용 프로젝트 최근 자료 전용 읽기(`GET /api/projects/:id/materials`·`GET /api/projects/:id/materials/:materialId`, `allowed_project_ids` 강제, §46.1) + 비승인 봇 결과 카드 체크리스트 조회·토글(`GET/PATCH /api/bots/:id/result-checklists/:blockId`, §46.3) + 허용 범위 안의 계정·사용량 조회 및 `mobile:standard`의 명시적으로 허용된 대화 수동 계정 선택(`allowed_project_ids` 일치 + 소유자 설정 `settings.mobile.allowConversationAccountSwitch == true`, §26.7; `POST /api/sessions`에 명시적 `accountId`를 전달할 때도 동일하게 검사하며 `false`면 `403 mobile_account_switch_forbidden`) + 소유자 설정 `settings.mobile.allowAccountManagement == true`(기본 `false`, 소유자 전용 토글 `403 owner_required`, `M-ACC-02`)일 때 `mobile:standard`의 프로바이더 계정 관리(`POST/PATCH/DELETE /api/provider-accounts*`, `reorder`, `probe`, `probe-all`, `logout`, `impact`, `login-command`)와 시스템 브라우저 + `127.0.0.1:<port>` 콜백 URL/코드 붙여넣기 중계(`POST /api/provider-accounts/login-sessions/:id/callback`, 내장 WebView 금지, 활성 로그인 세션의 서버 할당 루프백 포트에만 전달·리다이렉트 금지·비밀 로그 `0`건, Class B 보완) + 허용 프로젝트 세션의 실시간 실행 화면 조회·전용 티켓 발급(`GET /api/sessions/:sid/live-surfaces`·`GET /api/live-surfaces/:id`·`POST /api/live-surfaces/:id/ticket`·`GET /ws/live-surface?surfaceId=:id&ticket=<ticket>`, `mobile:readonly`는 `canControl: false` 관측 전용, `mobile:standard` 조작 허용, §27.8) | 기존 거절 목록(`/api/files`·`/api/directories`·`/api/fs` 차단 유지) + `/api/qa-node/*` + LSP 관리·브리지 전체(`/api/lsp/*`·`afdesk_lsp`, §36) + `settings.mobile.allowAccountManagement == false`(기본값)일 때의 호스트 구독 로그인·인증 프로브·계정 등록/수정/삭제/순서 변경/개별 로그아웃/영향 조회/콜백 중계(`/api/provider-accounts*` 쓰기·`login-command`(`{}`·`start`·`status`·`cancel`)·`login-sessions/:id/callback`·`probe`·`probe-all`·`logout`·`impact`, auth 계층 `403 forbidden`)·항상 차단되는 호스트 환경 조회(`GET /api/provider-accounts/active-env`, `403 forbidden`)·프로젝트 기본 계정 변경(`403 owner_required`)·`settings.mobile.*` 변경(`403 owner_required`)·프로바이더 CLI 갱신 조회/설정/실행(모든 메서드(현재 `GET`·`POST`) `/api/providers/*/update*` auth 계층 `403 forbidden`, `providers.cliAutoUpdate` 쓰기 `403 owner_required`, `settings.mobile.allowConversationAccountSwitch`와 무관, §26.7·§32); 모바일 기기 연결 해제(`DELETE /api/mobile/devices/current`·`DELETE /api/mobile/devices/:id`)는 호스트 구독 로그아웃과 분리한다; `mobile:readonly`는 `settings.mobile.allowAccountManagement` 값과 무관하게 모든 계정 관리·로그인·콜백 중계·영향 조회 `403 forbidden` + `GET /api/updates?refresh=1` `403`(§38)·인용 전송/지속 기억 변경 `403`(§34)·A2UI 권한 동작 `403`·`GET /api/projects/:id/materials/:materialId?forSend=true` `403`(§46.1)·비승인 체크리스트 `PATCH` `403`(§46.3)·대화 수동 계정 전환 `403 forbidden`(§26.7)·실시간 실행 화면 생성/삭제/제어 획득/입력(`control.claim`/`input`) `403 forbidden`(§27.8) |
| `tailscale-remote` + `qa:node` 세션 (새로) | 같은 리스너 | Mac의 QA 노드 | bearer 세션(범위 `qa:node`) | `/api/qa-node/*`, `GET /api/health` | 그 밖 전부(WebSocket ticket 포함) |
| `encrypted-remote` (옵트인, 기본 비활성, `ADR-0044`) | 기존 Desk HTTP 서버 루프백 유지(가짜 루프백 생성·`127.0.0.1:4317` 직접 프록시 금지) | 승인된 Web·Mac GPUI·iOS·Android 및 원격 실행/QA 노드(기존 `tailscale-remote`·`ssh-attach` 유지) | 호스트가 시작한 서울(`asia-northeast3`) 아웃바운드 E2EE 연결(`Noise_IK_25519_AESGCM_SHA256`), 고정 호스트 공개키 + P-256 기기 키(네이티브: iOS Secure Enclave·Android StrongBox/TEE·Mac Keychain Secure Enclave 하드웨어 보호 키; Web: 비내보내기 `SubtleCrypto`/Passkey 결속 키; 검증 불가·비보호 키 거절; QR 1회용 128비트/2분 또는 승인 기기 서명), 연결별 임시 키; 설치 토큰 호스트 외부 전달·내부 주입 금지 | 기본 `mobile:readonly`(호스트 명시 승인 시 `desktop:attach`·`mobile:standard`·`qa:node`·범위 제한 worker lease 분리 부여), 허용 프로젝트 범위의 REST·WS·SSE 다중화(`nara-remote-v1`), `normal` 모드 정책 범위 허용(`boot-hold`에서는 읽기 전용 조회만 유지하고 신규 등록·변경 거절), `clientMessageId` 멱등성·저장 커서(`seq` / `Last-Event-ID`) 재생 | 공인 인바운드 포트 개방(0개 유지), `quarantine`·`adopting` 상태의 중계 등록 및 데이터 연결, `boot-hold` 중 신규 중계 등록·변경 요청(fail-closed, `normal` 복귀 전 거절), 검증 불가·비보호 기기 키 수락, 기존 원격 거절 목록(`/mcp`, `/runner/*`, `/api/shutdown`, `/api/secrets`, `/api/network` 관리, `/api/files`, `/api/directories`, `/api/fs`, `/api/lsp/*`, `/ws/pty`, 미등록 신규 경로), 클라이언트 지정 `Host`/`Origin`/`Cookie`/`Authorization`/`Forwarded`/`X-Forwarded-*`/`Connection`/`Transfer-Encoding`·절대 URL·`CONNECT`, 암호화 협상 실패 시 평문·무인증 폴백, 업무 데이터 0-RTT |
| `desk-skills` (옵트인 `--listen-local`) | 루프백 IP 리터럴의 `<포트>`만(비루프백 거절) | Desk 동기화기(`af-skills-sync`) | bearer 토큰: 서버는 `DESK_SKILLS_TOKEN`, 동기화기는 `<home>/skills-sync.json`의 `tokenEnv`가 가리키는 환경 변수. `Host` 루프백, `Origin` 거절, `MCP-Protocol-Version: 2026-07-28`·`Mcp-Method`·`Mcp-Name` 대조 | `server/discover`, `skills/list`, `skills/get`, `resources/read`, `resources/list`, `ping`(읽기 전용) | QA 조회·실행, 게시·삭제, Desk DB, 봇 토큰, 그 밖의 모든 메서드 |
| `af_skills` (`af skill mcp --pin-manifest`, stdio) | 자식 프로세스 stdio 전용(네트워크 바인딩 0) | 등록부에서 격리와 조회를 검증한 `Session`·`Bot` 어댑터만 | `tools.lock.json`/`AF_BIN` 잠금 `af` + 턴별 `0600` 핀 매니페스트 SHA-256 검증(`O_NOFOLLOW`). 아래 #4794의 접근 조건을 모두 적용한다 | `skills_list`, `skills_get` 읽기 전용. 필수 본문은 기존 전체 인라인 유지 | 원장·파일 쓰기, 네트워크, 호스트 스킬 폴더 탐색, `AfWorker` 런 번들 우회, 요청 전 선택형 파일 읽기·복사·전송 |
| `afdesk_lsp` (외부 LSP 읽기 전용 브리지, §36, `#1015`) | 자식 프로세스 stdio 또는 턴 결속 루프백 전용(외부 네트워크 바인딩 0; `ssh-attach`·모바일 비노출) | Desk 단일 에이전트 세션 프로바이더(`claude`, `codex`, `agy`); 1차 `AfWorker` 미첨부 | 세션 `(project_id, canonical_worktree_root)` 강제 결속, 보호 경로(`.git`/`.agent-flow`/자격증명)·심볼릭 탈출 차단. `AFDESK_B_OFF=1`·`AFDESK_LSP_OFF=1`·`NoTools`·`UnattendedReject`·`estop=1` 시 미첨부·즉시 거절 | 읽기 전용 LSP 질의(정의·참조·호버·진단·심볼 조회) | 파일 쓰기(`workspace/applyEdit`·rename)·명령 실행·무인 설치·원격 노출·`af` 원장 간섭·모델 출력 카드 기반 설치 |
| `afdesk_report` (턴 결속 인라인 보고서 MCP, §37 제9~10항, D17 S0) | 턴 결속 루프백(`127.0.0.1:<포트>`) 전용(외부 네트워크·`ssh-attach`·모바일 비노출) | 사용자가 직접 시작한 일반·프로젝트 세션의 프로바이더(`claude`, `codex`, `agy`). `NoTools`·`UnattendedReject`·`AfWorker`·자동화 턴은 미첨부 | 기존 `mcp_http` 규칙: 단일 루프백 `Host`, `Origin` 거절, 턴별 bearer 토큰, 열린 턴 `(session_id, turn_id, attempt_id)` 서버 결속 | `render_report` (`version: 1`, `local_write(true)`, 턴당 성공 1회·검증 실패 후 수정 1회; 임시 보고서 보관) | 외부 네트워크, 파일 읽기·쓰기, 다른 세션 지정, `bot_approvals` 생성, `af` 원장·실행 상태 변경 |

**작업자별 스킬 조회 (#4794, 2026-12-31).** 아래는 구현 수락 기준이다. 기존 어댑터도 검증을 마친 기능만 지원으로 표시한다.

1. PM은 목표·범위·선행 결과·완료 조건을 전달한다. PM의 스킬과 권한은 상속하지 않는다. 개발과 비개발은 단독 또는 병렬로 진행한다. 세션, PM 작업 세션, 봇, 코어 실행은 각자의 승인 범위를 쓴다. 봇은 소유자의 고정 범위를 넘지 않는다. `AfWorker`는 세션 MCP를 붙이지 않고 코어 런 번들에서 필수 읽기와 선택형 조회를 분리한다.
2. 기존 필수 부착·읽기 검증, 고객이 해당 작업에 직접 지정한 항목과 순서, 직접 지정 전용 제한을 보존한다. 권한·무결성·예산을 우회하지 않는다. 전달하지 못한 지정 항목은 누락으로 표시한다. 서버가 요청 문장으로 선택형 후보를 정하거나 순위를 매기거나 필수로 바꾸지 않는다.
3. 작업자는 허용된 전체 목록에서 필요한 항목을 하나도 고르지 않거나 여러 개 고를 수 있다. 배포·승인할 때 출처, 식별자, 버전, 이름, 정제한 설명, 본문과 각 허용 참고 파일의 지문·크기를 고정한다. 실행 중에는 저장한 메타데이터만 조회한다. 목록에는 경로·본문을 넣지 않는다. 고정된 순서와 범위에 묶인 다음 페이지로 끝까지 조회할 수 있어야 한다. 예산 소진과 제외는 표시한다. 설명은 데이터이며 지시가 아니다.
4. 작업자가 출처와 항목을 지정하면 해당 본문만 연다. 그 뒤 같은 항목의 허용 참고 파일을 따로 요청하면 그 파일만 연다. 제품 배포본, 프로젝트 소유자가 승인한 파일, 고객이 연결한 외부 MCP는 서로의 권한을 대체하지 않는다. 같은 이름을 다른 출처에서 대신 찾지 않는다. 고객 파일을 제품 `af_skills`의 배포본으로 등록하지 않는다. 임의 경로와 링크를 따라가지 않는다.
5. 목록·페이지·각 파일 요청마다 프로젝트·폴더·작업자·시도·턴, 현재 승인 버전, 취소 여부, 고정 버전과 잔여 예산을 재확인한다. 파일은 요청 후 안전하게 연 같은 바이트의 지문을 검증한다. 응답 확정 때 권한과 취소를 재확인하고 동시 요청도 예산을 한 번씩 차감한다. 변경·철회·취소·한도 초과·검증 실패 시 해당 내용은 0바이트다. 재개·압축·재시도 시 과거 권한과 응답을 재사용하지 않는다. 철회한 자료가 남은 제공자 대화는 이어 쓰지 않는다.
   - **프로젝트 승인 버전·진단·복귀 구체화 (`#4795`·`#4796`, 2026-12-31).**
     - **프로젝트 목록 버전.** `GET /api/agent-config/skills?projectId=<id>`의 `projectTrust`는 `candidates`, `saved`, `limit`, `version`(새 서버 응답은 항상 `0` 이상의 안전 정수)과 선택 필드 `issues`(진단 사유가 있을 때만 포함)를 돌려준다. TS 계약(`ProjectSkillTrust`)은 구형 서버 호환을 위해 `version`과 `issues`를 선택 필드로 둔다. 구형 서버 응답에 `version`이 없어도 스킬 조회는 유지하되, 승인 변경은 누락된 버전을 `0` 등으로 추정하지 않고 막는다. 승인 버전은 서버가 `settings.json`의 `projects.<pid>.approvedSkillsVersion`으로 프로젝트별 관리하며, `approvedSkills` 저장 성공 시마다 1씩 증가시킨다. 일반 설정 저장은 기존 `approvedSkills`와 `approvedSkillsVersion`을 유지한다.
     - **오래된/빠진 요청 `409`.** `PATCH /api/settings`에서 `projects.<pid>.approvedSkills`를 보낼 때는 현재 `projects.<pid>.approvedSkillsVersion`을 함께 보내야 한다. 누락·불일치·저장된 버전이 안전 정수 상한에 도달해 증가할 수 없는 경우 쓰기 트랜잭션 안에서 원자적으로 `409 project_skill_approval_version_conflict`를 돌려주고 형제 프로젝트 변경까지 쓰기 0건으로 거절한다. `approvedSkills` 없는 `approvedSkillsVersion` 단독 수정, 잘못된 타입·음수·요청값이 안전 정수 상한을 넘는 경우, 기존 승인 상태를 지우는 `approvedSkills: null`·`projects.<pid>: null`·`projects: null`은 `400 invalid_settings_patch`로 거절한다.
     - **비소유자 거부.** 비소유자가 `approvedSkills` 또는 `approvedSkillsVersion`을 바꾸려 하면 프로젝트 조회·버전 비교·디렉터리 스캔 전에 `403 owner_required`로 거절한다. `GET /api/agent-config/skills?projectId=<id>`도 비소유자에게는 `projectTrust`를 생략한다.
     - **응답 진단과 경로 비노출.** 프론트매터는 다중 행 YAML 블록 스칼라(`>`, `|`)와 인라인 주석을 해석하고, 중첩 키 위조·미닫힘 프론트매터·제어/양방향 문자·중복 `name`/`description`·크기 초과를 거부한다. 디렉터리 스캔은 항목 한도 초과(`128`), 이름 충돌, 예약 ID 일치, 루트/폴더 접근 불가를 구분한다. 항목 한도 초과와 루트/폴더 접근 실패 시 후보를 비운다. 검색 폴더 자체가 심볼릭 링크면 해당 출처를 따라가지 않고 다른 정상 출처를 검사한다. 이름 충돌과 예약 ID 일치는 해당 항목만 제외한다. 기존 승인 중 이름이나 형식이 잘못된 항목은 읽을 때 제외하고 새 저장 요청은 전체를 검증한다. 저장된 승인 버전이 손상되면 후보와 승인을 비우고 `version`을 생략하며 `unavailable`을 반환한다. `GET /api/agent-config/skills?projectId=<id>`의 `projectTrust`는 위 사유가 있을 때만 선택 배열 `issues`를 돌려 빈 폴더와 구분한다. 각 항목은 `code`(`directory_limit`·`collision`·`reserved`·`unavailable`), 허용된 상대 출처 enum `source`(`.agent-flow/skills`·`.agents/skills`·`.claude/skills`), `directory_limit`의 `limit`만 담는다(`unavailable`은 검색 폴더가 링크일 때만 `source` 포함). 같은 `(code, source)`는 중복 제거하며, 거부된 스킬 이름·설명·경로·본문은 담지 않는다. 충돌·한도 초과는 `PATCH /api/settings`에서 `400 invalid_settings_patch`로 상대 출처 이름과 한도·충돌 안내만 반환하고, 서버 경고 로그에도 개수·상대 출처·한도만 남긴다. 본문과 호스트 절대 경로는 `projectTrust`·오류·로그에 노출하지 않는다(기존 `skills[].file.absolutePath`는 유지).
     - **복귀 규칙.** `approvedSkillsVersion`이 없는 구형 행은 버전 `0`으로 읽고 일반 설정 저장만으로 강제 이관하지 않는다. 첫 승인·변경 저장은 `approvedSkillsVersion: 0`을 받아 `1`로 올린다. 철회(`approvedSkills: []`)도 버전을 1 올려 되돌리기 뒤 재전송(ABA)과 재시작 후 구버전 요청을 막는다. 검증 실패·충돌·한도 초과·손상된 저장 버전은 기존 승인 상태와 버전을 바꾸지 않는다. 보관된 프로젝트는 현재 버전과 함께 빈 목록(`approvedSkills: []`)으로만 철회할 수 있다.
6. `AF_B_OFF=1`, `AFDESK_B_OFF=1`, `NoTools`, `UnattendedReject`, 기존 무인 제한, 잠금·버전·프로브·매니페스트 검증 실패 시 해당 MCP를 붙이지 않는다. `AFDESK_B_OFF=1`이면 세션의 선제 자동 주입도 0바이트이며 봇의 기존 지시문은 유지한다. 선택형 조회를 끄거나 허용된 조회 경로가 없으면 그 사유를 표시한다. 읽을 수 없는 목록·선택형 본문·사전 사본으로 대체하지 않는다. 선택형 미지원만으로 일반 대화를 막지 않는다.
   - **PM 작업 세션 예외 (`#4779`, 소유자 결정 2027-01-01).** 승인된 계획의 진행 중인 PM 작업에 묶인 세션(`is_open_approved_pm_work_session`)은 PM이 자동으로 시작한 턴과 같은 작업의 완료 검사 후속 턴에서도 읽기 전용 선택형 스킬 목록(`af_skills`)을 받는다. 승인 전, 철회, 완료, 멈춤, 비상 정지 및 해제 뒤 미재개, 지난 시도, 보관·삭제된 작업 세션·부모 PM 대화·프로젝트는 받지 않는다. 턴을 시작할 때와 턴 안에서 다시 시도하거나 재개 기록을 새로 만들 때마다 이 조건을 다시 확인한다. 풀리는 것은 위 `기존 무인 제한` 하나다. `AF_B_OFF=1`, `AFDESK_B_OFF=1`, `NoTools`, `UnattendedReject`, 자동 스킬 꺼짐, 잠금·버전·프로브·매니페스트 검증 실패는 그대로 막는다. 세션이 PM 작업에 묶였는지 확인하지 못하면 붙이지 않고 기존 사유를 남긴다. 5항의 요청별 재확인과 1항의 상속 금지는 바뀌지 않는다. 외부 MCP, 업무 항목·보고서·비밀 요청 MCP, 쓰기, 발송, 승인 질문의 무인 제한도 그대로다. 봇·자동화·예약·일반 무인 세션에는 적용하지 않는다.
7. `claude`·`codex`·`agy`·`grok`과 이후 등록 어댑터는 같은 검사를 받는다. 각 기능은 기본 거부다. 작업별 임시 설정과 자식 프로세스를 격리하고 종료·취소 시 정리한다. 사용자 공용 설정을 수정하지 않는다. 동시 작업 간 접근 차단과 요청·응답을 검증한 범위만 연다. 스킬 조회, 외부 MCP, PM 결과 제출(§54.3)은 독립적이다. CLI에서 도구가 보인다는 이유로 연결 권한을 늘리지 않는다.
8. 시도별 목록 제공·요청·본문 응답·참고 파일 응답·거부·잘림·관측 불가를 구분한다. 성공 응답에 실제 출처·버전·바이트 수를 남긴다. 경로·본문·비밀·모델 내부 추론을 기록하지 않는다. 목록·응답·자기 보고를 결과 적용이나 완료의 증거로 쓰지 않는다.

- **개인 OAuth 복귀(#2031).** 로컬 설치 소유자가 개인 연결 로그인을 시작한 동안에만 별도 `127.0.0.1:0` 수신기를 연다. 서버가 정한 포트와 경로에 도착한 GET에서 정확한 Host, 단 하나의 상태값과 코드, 유효 기한을 확인한다. Host와 상태값을 모두 확인한 오류·취소, 기한 만료, 첫 유효 응답 뒤에만 닫는다. 잘못된 오류·취소는 거절하고 계속 기다린다. 쿠키, 설치 토큰, API, 정적 파일은 제공하지 않는다. 코드를 화면·로그·URL 재전송에 남기지 않는다. 기존 Desk 리스너와 원격 세션에는 인증 예외를 추가하지 않는다. 복귀 수신만으로 계정을 연결하지 않는다.
- **개인 계정(#1999).** §26.10의 기기 조회는 연결된 소유자와 `mobile:standard`의 명시적 동의 범위로 제한한다. 이 절의 기존 거절 경로와 설치 토큰 경계를 유지한다. 모바일과 원격 브라우저에는 인증 화면의 제어권을 넘기지 않는다.
- **일반 세션 워크트리 수동 삭제(#2324).** `GET /api/sessions/:id/worktree-removal`과 `POST /api/sessions/:id/worktree-removal`은 소유자(`desktop_owner` 또는 `ssh_attach`, §49.5)만 호출할 수 있다. 모바일·봇·세션 주체는 `403 owner_required`로 거절한다.
- **보관된 대화의 복원과 정리 (`#3382`).** `POST /api/sessions/:id/unarchive`는 역할 대화면 `409 role_session_archived`, 보관된 프로젝트면 `409 project_archived`이고 쓰기 0이다. 보관된 역할 대화에서도 중단과 줄 비우기는 된다.
- **세션 커밋과 푸시(#2777).** `POST /api/sessions/:id/git/commit`과 `POST /api/sessions/:id/git/push`는 소유자(`desktop_owner` 또는 `ssh_attach`)와 표준 휴대폰(`mobile:standard`)이 부를 수 있다. 기본 브랜치에도 추가 인증 없이 푸시한다. 프로젝트가 제한된 휴대폰은 허용된 프로젝트의 세션만 쓴다. 세션의 작업 폴더와 그 git 저장소도 허용된 프로젝트의 것이어야 한다. 아니면 커밋하거나 푸시하기 전에 `403 project_forbidden`으로 거절한다. 저장소를 함께 쓰는 프로젝트가 등록돼 있으면 그 프로젝트가 저장소의 주인이다. 허용된 프로젝트의 worktree는 다른 프로젝트의 폴더 안에 있어도 쓸 수 있다. 휴대폰은 저장소에 등록된 원격에만 푸시한다. 아니면 `400 unregistered_remote`로 거절한다. `branch`를 빼거나 `HEAD`로 보내면 서버가 지금 브랜치를 같은 이름으로 푸시하고, 분리된 HEAD면 `409 detached_head`로 거절한다.
- **휴대폰의 줄 선 말(#2817).** `mobile:standard`는 허용된 프로젝트의 일반 대화와 PM 대화에서 사람이 보낸 줄 선 말을 지우고(`DELETE /api/sessions/:id/queue/:messageId`) 보낼(`POST /api/sessions/:id/queue/:messageId/send-now`) 수 있다. 어느 기기에서 보낸 말인지는 가리지 않는다. 입력창에서 온 줄 선 말의 내용은 소유자만 고친다(`403 owner_required`). 보낸 말은 처음 보낸 쪽과 보내기를 누른 쪽 중 낮은 권한으로 실행한다. `mobile:readonly`는 `403 forbidden`이다. 허용되지 않은 프로젝트의 대화는 없는 대화와 똑같이 `404 session_not_found`로 답한다.
- **새 실시간 이벤트 (`#3383`, `#3381`).** `network.devices.updated`(`action`, `deviceId`)와 `network.tailscale.updated`(`enabled`)는 저장하지 않고 소유자 소켓에만 보낸다. `git.updated`(`projectId`, `sessionId`, `action`, `branch`, `commitSha`)와 `github.updated`(`projectId`, `kind`, `number`)는 프로젝트 범위로 거른다. `bot.dashboard.updated`(`botId`, `section`, `updatedAt`)와 `bot.channel_binding.updated`(`botId`, `connectorId`, `mode`)는 봇 범위로 거른다. `channel_pairing.requested`·`channel_pairing.confirmed`·`channel_pairing.revoked`(`id`, `provider`, `status`)는 소유자 소켓에만 보낸다. `recall.memory.approved`·`recall.memory.revoked`(`memoryId`, `projectId`, `status`, `updatedAt`)는 프로젝트 범위로 거르고 `mobile:readonly`에는 보내지 않는다. 바꾸기가 실패하면 보내지 않는다.
- **휴대폰의 멈춘 말 제한(#3192).** 멈춘 말(§7.4)은 어느 휴대폰도 지우거나 보내거나 고칠 수 없다. 멈춘 말을 지우거나 보내려는 호출은 `403 owner_required`이고 쓰기 0이다.
- **읽기 전용 휴대폰의 diff와 알림 등록 (`#3383`, `#3382`).** `mobile:readonly`는 `POST /api/sessions/:id/diff`를 부를 수 있다. 이 요청은 읽기만 하고, 허용된 프로젝트의 대화만 된다. 또 자기 기기의 푸시 등록과 해제(`POST`·`DELETE /api/mobile/push-token`)를 할 수 있다. 다른 기기의 것은 바꿀 수 없다.
- **휴대폰의 직접 확인(#3223).** `mobile:standard`는 허용된 프로젝트의 대화에서 확인 목록을 만들고 읽고, 결과를 남기고, 다시 시킬 수 있다. `mobile:readonly`는 읽기만 되고 쓰기는 `403 forbidden`이다. 허용되지 않은 프로젝트의 대화는 `404 session_not_found`다. 기존 경로의 권한은 바꾸지 않는다.
- **승인한 메시지 보내기(#2877).** `mobile:standard`는 이미 승인된 외부 전송 한 건을 내보내는 `POST /api/connectors/:id/send-execute`만 호출할 수 있다. 서버는 승인, 내용, 받는 곳, 정책 번호를 다시 검사하고, 프로젝트가 제한된 세션은 다른 프로젝트의 봇을 보낼 수 없다. `mobile:readonly`와 그 밖의 `/api/connectors` 쓰기는 `403`으로 거절한다. 실패하거나 같은 승인으로 다시 부르면 응답의 `delivery.state`가 `sent`, `not_sent`, `unknown` 가운데 하나를 알린다. 서버는 스스로 다시 보내지 않으며, `requestAgainOnFailure`는 나가지 않은 것이 확실할 때만 같은 내용의 새 승인을 만든다. 비상 정지 중이거나 봇이 멈췄으면 만들지 않는다.
- `/ws/pty`는 모바일 세션(`mobile:standard`·`mobile:readonly`, 프로젝트 제한 여부와 무관)이 열 수 없다. 서버는 연결을 올리기 전에 `403 forbidden`으로 거절하고 셸을 시작하지 않는다. 소유자 연결과 SSH 연결의 권한은 바꾸지 않는다.
- **모바일 푸시 조용한 시간(#2653).** POST /api/mobile/push-token은 기기별 선택 필드 quietHours(enabled, start, end, timezone — HH:MM과 IANA 시간대)를 함께 받을 수 있다. 이 필드가 없거나 null인 옛 앱은 조용한 시간이 꺼진 것으로 본다. 서버는 푸시를 보내기 직전 그 기기의 quietHours와 시간대로 현재 시각을 판정해, 조용한 시간 안이면 알림 자체는 보내되 소리만 끈다(APNS는 aps.sound 생략, FCM은 무음 채널 지정). start == end는 빈 구간으로 보고, 자정을 넘는 구간과 기기별 설정을 각 기기 행에 따라 따로 판정한다.
- **조용한 시간의 오류와 소리 (`#2653`).** 잘못된 `quietHours`는 `400 invalid_quiet_hours`이고 저장된 값을 덮지 않는다. 조용한 시간이면 APNS는 `aps.sound`를 빼고, FCM은 `android.notification.channel_id`에 `agentflow_approvals_silent`를 쓴다.
- **일반 대화 완료 푸시 분류 (`#4741`).** 모바일 푸시의 일반 대화 완료(`agent.turn.completed`, 실패·중단·보관·`af` 바인딩·`pm`/`orchestrator`·실행 중/대기 중·자동화 제외)는 `needs_you`가 아니라 독립 영속 키 `notifications.categories.turn_completed`(불리언, 비불리언은 `400 invalid_settings_patch`)로 분류한다. 한 사건을 옛 분류와 새 분류로 두 번 보내지 않으며, 실패(`failure`)·자동화 완료(`automation`)·승인/질문(분류 선택 우회)·기기별 권한·프로젝트 범위·공유 토큰·조용한 시간·재시작 중복 방지·기존 인증/권한 정책은 바꾸지 않는다. 새 설치(`agentflow.db`와 `settings.json`이 모두 없던 최초 기동으로 확인된 경우)만 `turn_completed` 기본값을 `false`로 적용한다. 같은 신규 판정을 사용하는 웹 채널은 앱 안 표시(`toasts`)만 켜고 시스템 알림(`browser`)과 소리(`sound`)는 꺼 둔다(`#4743`). 기존 설치의 채널 미지정은 그대로 유지한다. 같은 서버에 기기를 추가하거나 서버를 재시작할 때 저장한 선택이 우선한다. 설정 파일 읽기나 해석에 실패하면 일반 완료 푸시는 보내지 않고 기존 파일을 보존한다. 기존 설치(`settings.json` 존재 또는 선행 DB 존재)와 신규/기존 판별 불가(메모리 DB·표지 누락)에는 새 기본값 `false`를 강제하지 않고, `turn_completed`가 명시 저장되지 않은 동안 기존 `notifications.categories.needs_you` 값(미저장 시 `true`)을 그대로 따른다. 구버전 클라이언트가 `turn_completed`를 생략해 `PATCH /api/settings`를 보내도 저장된 `turn_completed`와 다른 설정 키를 지우지 않는다.
- `/ws/live-surface`는 `POST /api/live-surfaces/:id/ticket`으로 발급한 전용 단기 티켓(`ticketScope: "live_surface"`, 기본 TTL `30`초)만 허용하며 `GET /ws/live-surface?surfaceId=:id&ticket=<ticket>` 쿼리로 전달한다. 일반 `/ws` 티켓 재사용과 서버 로그·프록시 출력의 티켓 원문 노출을 금지한다. REST 조회·생성·삭제·티켓 발급, WebSocket 업그레이드, 활성 스트림 유지 중 모두 모바일 세션 철회와 `allowed_project_ids` 프로젝트 스코프를 강제한다. `mobile:readonly`는 허용 프로젝트의 활성 세션에 한해 관측 전용 티켓(`canControl: false`) 발급과 WS 구독(`watch`/`frame.ack`)만 가능하고 생성·삭제·제어 획득(`control.claim`)·입력(`input`)은 `403 forbidden`으로 거절한다. 자격증명·로그인 벽·민감 인증 화면의 원격 미러링과 호스트 클립보드 동기화는 금지한다(세부 계약은 §27.8).

- **웹 UI 기동별 `<secret>.localhost:<port>` 호스트 격리 (`local`).** TCP 리스너는 `127.0.0.1:<port>` 바인딩을 유지하되, 서버는 기동마다 CSPRNG로 추측 불가능한 `<secret>.localhost` 서브도메인(`AuthConfig::ui_host`, 준비 JSON의 `uiHost`/`uiUrl`)을 생성하고 와일드카드 `*.localhost`가 아닌 해당 기동의 `<secret>.localhost:<port>`만 `Host`·`Origin` 허용 목록에 추가한다. 호스트 전용 `codeden_token_<port>` 쿠키(`Path=/; HttpOnly; SameSite=Strict`, `Domain=` 미지정)는 요청 `Host`가 활성 `<secret>.localhost:<port>`일 때만 발급·수락한다. 브라우저가 `127.0.0.1:<port>`·`localhost:<port>`·`[::1]:<port>`로 유효한 `/?token=<설치 토큰>`에 진입하면 쿠키를 발급하지 않고 `http://<secret>.localhost:<port>/...`로 `302 Found` 리다이렉트하며, `127.0.0.1`·`localhost`·`[::1]`에서 제시된 `codeden_token_<port>` 쿠키는 무시·거절(`401`)해 같은 호스트의 다른 로컬 포트(`127.0.0.1:<other_port>`)로 쿠키가 새지 않게 막는다. UI·로컬 HTTP 응답에는 `Referrer-Policy: no-referrer`를 붙여 교차 출처 링크로 `<secret>`이 `Referer`에 새지 않게 한다. `Authorization: Bearer` 클라이언트(GPUI·모바일·CLI·MCP)와 `ssh-attach`(`codeden_attach_<port>`)는 그대로 유지된다.

- **`ssh-attach` 기기 세션 교환.** 설치 토큰은 VM을 떠나지 않는다. 데스크톱 클라이언트는 포워드 전용 SSH 키(VM의 root 소유 `/etc/ssh/authorized_keys.d/afdesk`에서 `restrict,port-forwarding,permitopen="127.0.0.1:4327",command="codeden session issue --scope desktop:attach --json"`으로 제한)로 일회용 코드(120초, 1회)와 `{instanceId, version}`을 받고, `ssh -N -o ExitOnForwardFailure=yes -L 127.0.0.1:<lp>:127.0.0.1:4327` 뒤 포워드 너머 `GET /api/health`의 `instanceId`·`version`이 일치할 때만 `POST /api/auth/device/exchange`로 `HttpOnly`·`SameSite=Strict` 쿠키(12시간, 요청 `Origin` 결속, 메모리 전용 세션 파티션)를 받는다. 포워드 실패 시 로컬 서버를 대신 띄우지 않으며, SSH 프로세스가 죽으면 클라이언트가 해당 파티션의 요청을 즉시 차단한다. 데스크톱 클라이언트는 로컬에서 `af`를 실행하지 않는다(`zero-local-af`).
- **Tailscale Serve의 수명.** 헤드리스 호스트는 "Serve를 원함"을 `<home>`에 기록해 두고, 서버 기동 시 모드(§26.4)에 따라 `normal`·`boot-hold`에서는 이전 잔여 매핑 정리 뒤 Serve를 복원하고, `quarantine`·`adopting`에서는 부팅 가드가 `tailscale serve reset`을 실행한다.
- **Tailscale 연결 요청 목록 (#4748).** `GET /api/network/tailscale`은 기존 `activePairing`을 유지한다. Serve가 켜져 있고 `state`가 `serve_ready`·`paired_active`·`pairing_open` 중 하나이며 호스트를 확인한 경우, 서버는 해당 호스트에 묶인 만료 전 코드 중 루프백용을 제외한다. 로컬 조회에는 해당 요청을 만료 시각 내림차순, 동률이면 `pairId` 내림차순으로 정렬한 `activePairings` 배열을 제공한다. 각 항목에는 `pairId`·`scope`·`expiresAt`만 담는다. 유효한 요청이 있으면 상태는 `pairing_open`이고 단건은 첫 항목이다. 목록이 비면 배열은 `[]`이고 단건은 `null`이다. 원격 조회에서는 `activePairing`이 `null`이며 `activePairings`는 생략한다. 웹과 Mac은 배열 필드가 없을 때만 단건을 읽는다. 닫기는 현재 호스트에서 해당 `pairId`만 숨긴다. 다른 요청은 그대로 보이고 동일한 화면과 연결이 유지되는 동안 재조회해도 닫은 요청은 숨긴다. 발급·승인·취소·만료 및 접근 권한은 그대로 유지한다.
- 저장된 LAN 비밀번호는 로컬 소유자가 DELETE /api/network/password로 지울 수 있으며, 지우기 전에도 원격 접속 인증에 쓰지 않는다.
- **지울 때 함께 지우는 것 (`#2657`).** `DELETE /api/network/password`는 `passwordHash`와 옛 필드 `password`·`passwordSet`·`passwordSetAt`을 함께 지우고, `GET /api/network`는 `password`를 싣지 않는다.
- **`encrypted-remote` 전환·철회·실패 닫힘 (`ADR-0044`, `R0-03`).** 네트워크 단절(`transport_lost`)과 Wi-Fi ↔ 5G/LTE 전환(일회용 복구 티켓 + 새 Noise IK 핸드셰이크, `connection_generation` 원자 교체)은 작업 중단(`user_abort`)이나 기기 철회(`device_revoked`)로 해석하지 않는다. 기기 철회는 호스트 승인 폐기 → `device_epoch` 증가 → 활성 E2EE·WS·SSE·실시간 화면 종료 → 복구 티켓 폐기 → 기존 보류 정책 순으로 즉시 집행한다. 암호화 검증·키 고정 실패 시 평문 경로로 폴백하지 않고 닫아 실패하며(`fail-closed`), `AFDESK_B_OFF=1`은 Class A 암호화·인증·철회 경계를 약화하지 않는다. Phase 1 서버 구현 전까지는 §28 `remote.encrypted` 표지에 따라 비활성이다.

### 7.7 공장 루프 (호스트 루프, M7 1차, H2·H3)

공장 루프(`server-rs/crates/af-desk-server/src/factory/`, `af-factory-core`)는 붙이기 루프(§7.3)와 나란히 두는 **호스트 루프**다. 프로젝트마다 하나가 돌며, 상태를 바꾸는 유일한 경로가 `af` 동사이고 코딩 완료의 유일한 진실이 `run.done`이라는 원칙(§2.1, §26.1)을 유지한다.

- **단일 호출기와 주체.** 공장 루프의 모든 `af` 호출은 §7.1 단일 호출기(`cli.rs`)만 거치며 `human: false`(`AF_HUMAN_SURFACE=1` 미부착, 코어 유도 주체 `Ci`, §5.3)로 부른다. 공장 루프는 워커 프로세스를 직접 띄우지 않고 `af start`에 `--host <이 호스트 id>`(§15.3의 읽기 전용 `af host id`로 확보, 미확보 시 시작 거절)를 실어 붙이기 루프(§7.3)가 `IDLE` 카드에 워커를 붙이게 둔다.
- **닫힌 동사 집합과 금지 동사.** 공장 루프가 부를 수 있는 `af` 동사는 다음 다섯 종으로 닫는다(호출기 공통의 읽기 전용 `af host id` 확보와 읽기 전용 `git diff`는 제외):
  - **`status`**: `af status --board`(§3.7·§19 관측), `af status --run <run> --summary`(§3.7 완료 sha 조회). 읽기 전용·무잠금.
  - **`cost`**: `af cost --since <RFC3339>` 또는 `af cost --run <run>`(`af:crates/af-cli/src/cost.rs`, `af-cost/1`). 읽기 전용·무잠금. 일일·항목 예산 집계에 읽을 세부 필드 해석은 구현 단계(S8 R5 실측)에서 고정하며, 예산 초과 시에도 `af abort`를 보내지 않고 보류(`held`)와 INBOX로만 알린다(H6).
  - **`start`**: `af start --request-id <uuid> --origin issue:<번호> --host <호스트 id> --title <글> [--provider claude|codex] [--composition <이름>] <작업>`.
  - **`publish`**: `af publish --run <run>`(§3.8). 헤드리스 호스트의 `publish` 전용 자격 경계는 §7.1을 그대로 따르며, 1차 공장의 GitHub 읽기(`gh`)는 사용자가 `gh auth login`을 해 둔 기계에서만 연다(H5; 미인증 시 `worker.reason = "gh_unauthenticated"`). 공장 루프가 스스로 하는 `gh` 쓰기는 감시를 켠 프로젝트의 되돌리기 PR 초안 생성(`gh pr revert --draft`) 하나다(§52.4, 2026-12-22 승인).
  - **`abort`**: `af abort --run <run> --cause user`(§3.5). 전역 또는 프로젝트 `kill switch`로 미발행 빌드를 멈출 때만 부른다. `--cause` 집합(`user|hold`, §3.5)은 넓히지 않는다.
  - **금지 동사.** **`af merge --expect`(§16.6, 사람 주체 전용 — 1차 자동 병합 금지, `autoMerge: true`는 `409 auto_merge_unavailable`)**, `continue`(특히 `--approve`), `spec approve`, `decision answer`, `pause`, `resume`, `hold`, `project`, `install`, `gc`, `review set`, `skill`·`stack` 쓰기 동사 등 위 다섯 종 밖의 모든 `af` 동사는 공장 루프가 부를 수 없다. 자동 병합은 3차(S12)에서 §16.6 별도 계약 개정 뒤에만 연다.
- **공장 설정 검증과 거절.** PUT /api/projects/:id/autonomy의 limits·tuning과 PATCH /api/projects/:id의 factoryLimits는 서버가 저장하고 적용하는 키만 받는다. `tuning`은 `PUT /api/projects/:id/autonomy` 전용이며 `PATCH /api/projects/:id`는 `tuning`을 `400 invalid_request`로 거절한다. `tuning`이 허용하는 키는 `spotCheckPercent`(`0..=100` 정수 또는 `null`)와 `learnFromReviews`(불리언 또는 `null`, 미설정 시 기본값 `true`)뿐이다. `learnFromReviews`가 `false`이면 공장 루프는 리뷰 지적에서 `factory_lessons`를 새로 기록하지 않고 새 `af start` 작업 문구에 `<lessons>`를 넣지 않는다(`true`이면 신뢰 항목의 리뷰 지적을 판정당 1회, 심각도 순으로 잊은 교훈을 제외한 뒤 최대 3건까지 순수 메시지 기준 중복 제거·마스킹해 프로젝트별 `factory_lessons`에 저장하고 최근 20건을 다음 작업 문구에 참고 데이터로 넣으며, 잊은 교훈은 다시 기록하지 않는다). 모르는 키나 지원하지 않는 키가 있으면 저장하지 않고 400 invalid_request로 거절한다. autoMerge: true는 프로젝트 모드와 호출 경로를 가리지 않고 409 auto_merge_unavailable로 거절한다. `limits.maxFixAttempts`는 기본값 `2`이며 `0..=2`(`MAX_FACTORY_FIX_ATTEMPTS = MAX_REVIEW_ROUNDS - 1`, `REVIEW.md` §1)만 허용하고, 명시 입력에서 `2`를 넘는 값이나 음수·비정수는 `400 invalid_request`로 거절한다(구형 저장 행의 `> 2` 값은 읽기 시 `2`로 클램프해 `limits` 없는 모드 변경을 막지 않는다). 감시 시간은 §52.2대로 limits.mainCiWatchSeconds(초) 하나만 쓴다.
- **리뷰 자동 수정 루프와 항목 응답 (`#3254`).** PR 리뷰 검증이 서명된 리뷰 이력·체크포인트로 현재 PR·`head_sha`·실제 `git merge-base <base> <head>`와 일치하는 `changes_requested`를 반환하면, 패스 증명 파일이 없거나 CI가 실패 상태여도 이를 리뷰 거절로 판정한다(이전 `head_sha`·`merge_base`의 낡은 거절은 `stale_review_rejection` 오류를 기록하고 패스 증명 기반 경로로 떨어지지 않아 `fixAttempts`를 소비하지 않는다). `boot-hold`·`estop`·`kill switch`·보관 프로젝트나 일시 정지(`daily_budget`·`failures`·`regression`)가 없으면, `item.fixAttempts < effective_max_fix_attempts`(기본 `2`, 상한 `2`)일 때 `revise_requested` 이벤트를 기록해 `fixAttempts`만 `1` 올리고(수동 재시도 `retry_count`와 분리), 경로와 메시지를 모두 가리고 `</review_findings>`·줄바꿈을 중화한 리뷰 지적 사항(`<= 4,000`자)과 이전 PR 번호·`head_sha`를 `reviseFeedback`으로 저장해 다음 `StartRequest` 작업 문구에 포함한다. 이전 PR과 run ID는 `previousPrs`·`previousRuns`에 남기고(수동 `Retry`에서도 이전 run/PR을 기록하되 `reviseFeedback`은 지운다), `maxOpenPrs` 계산 시 닫히거나 병합되지 않은 `previousPrs`는 종결·보류 항목이어도 중복 없이 포함하며 재수정 면제는 `reviseFeedback`이 있고 자신의 `previousPrs` 중 열린 PR이 있을 때만 허용한다. 항목 누적 예산(`itemBudgetUsd`) 검사 시 `Building`·`Verifying`·`Ready`·`Queued` 전반에서 `previousRuns`와 현재 run 비용을 합산한다. `fixAttempts >= effective_max_fix_attempts`(`0` 설정 시 첫 회 즉시 포함)이거나 `human_review_required`이면 일시 정지 중이어도 즉시 `review_escalated`(`held`, 사유 `needs_human`)로 전환해 사람 확인 알림을 올린다. 일시 정지 중이고 수정 횟수가 남은 `Ready` 항목은 새 실행 없이 `Rereview`로 `ReadyToMerge`에서 내린다. `GET /api/projects/:id/factory`의 `items[]`/`held[]`, `GET /api/projects/:id/factory/items/:itemId`, `admit`·항목 제어 응답(`retry`/`dismiss`/`spec`), `spot-check`·`follow-ups` 및 구형 `update_factory_item_stage`의 `item`은 모두 프로젝트 유효 `maxFixAttempts`(`0..=2`), `fixAttempts`, `attempts`(기존 값이 없을 때만 `fixAttempts` 반영), `work_type`(기존 유지)·`workType`, `step`(`candidate`|`ignored`|`queued`|`building`|`publishing`|`gates`|`ci`|`ready`|`held`|`watching`|`merged`|`reverted`|`rejected`|`failed`)을 돌려준다. 기존 저장 행에 `fixAttempts`가 없으면 `0`으로 읽는다.
- **계획 승인 동시성 검사와 수정 요청 재승인 (`#2727`).** `POST /api/projects/:id/factory/items/:itemId/spec`는 선택 필드 `version`(RFC3339 `specApproval.requestedAt`)을 받는다(생략·`null`은 기존 클라이언트 호환, 비문자열·잘못된 RFC3339는 `400 invalid_request`). 피드백은 비문자열·`trim` 전 원문 기준 `4,000`자 초과·수정 요청(`request_changes`/`changes_requested`)의 빈/공백 입력을 `400 invalid_request`로 거절하고, 저장·조회·INBOX·`StartRequest` 전달 시점에 민감 정보를 마스킹한다. 항목이 승인 대기(`pending`)가 아니면 `409 spec_not_pending`으로 거절한다. `pending`인 상태에서 `version`을 넘겼고 저장된 `requestedAt ?? updatedAt`과 밀리초 기준 시각이 다르면 상태를 바꾸지 않고, 일반 행과 구형 행 모두 단일 `IMMEDIATE` 쓰기 트랜잭션 안에서 `409 spec_changed`로 거절한다(비교에 쓴 `updatedAt` 대체 시각은 `requestedAt`으로 보존해 다음 재요청 시각이 그보다 엄격히 늦도록 보장한다). 구형 행은 실행 중인 `run`/`runId`/`data.run`이 없고 `issue:<번호>`와 신뢰 등급(`trust`)을 명시 검증할 수 있을 때만 같은 트랜잭션 안에서 `ItemState`로 전환해 다음 pass의 자동 재승인 대상에 포함하고, 그렇지 않은 구형 행은 `WHERE rev = ?` 비변환 경로로 안전하게 남긴다. 수정 요청을 받으면 `rounds`를 `1` 올리고 최신 라운드 `feedback`을 저장한 뒤 `sentAt`을 비우고, 다음 공장 pass(`limits.specApproval == true`, 일시 정지 아님, `board` 실패 포함)에서 기존 `board` run을 채택하지 않고 수동 `retry` 없이 자동으로 `SpecRequested`를 다시 적용해 직전 기준 시각보다 엄격히 늦은 새 `requestedAt`과 재요청 전달 시각 `sentAt`을 기록하고 `spec_approval` INBOX 항목을 수정 요청 차수·피드백과 함께 갱신한다(이미 같은 차수·피드백 마커가 있으면 기존 유틸리티 모델 요약을 덮어쓰지 않는다). `limits.specApproval`을 끄면 `Building`의 `pending`/`changes_requested`와 수동 `retry`로 `Queued`에 있는 `changes_requested` 항목을 모두 `StartInitiated` 전에 `by: "auto"`로 자동 승인하고 누적 피드백을 보존한다. 승인 시 `sentAt`을 비웠다가 `af start`가 수락(`StartAccepted`)된 시각을 `sentAt`에 기록하며(수동 `retry` 뒤 `Queued`에서 재요청/승인할 때도 동일), 와이어 `specApproval.feedback`은 최신 라운드 텍스트를 유지하되 `StartRequest.spec_feedback`에는 `factory_item_events`의 모든 `SpecDecided` 피드백(동일 연속 차수 포함, 업그레이드 전 구형 `feedback` 누락 없음)을 시간순으로 누적해 전달한다(`af_port`에서 마스킹→줄바꿈 보존·최신 라운드 우선 보존 후 오래된 줄부터 생략하는 UTF-8 안전 `4,000`자 절단(단일 줄 초과 시 앞 `4,000`자 절단)→`<`/`>` 이스케이프 순서 적용). 이 흐름은 `§7.7`의 닫힌 5개 `af` 동사 집합 안에서 동작하며, 별도 분석 전용 `af` 동사는 두지 않는다.
- **비전 저장 이벤트와 대기열 자동 소비.** `PUT /api/projects/:id/vision`은 보관된 프로젝트(`archived_at IS NOT NULL`)를 `409 project_archived`로 거절하고, 파일 교체(`commit_file`)가 성공한 뒤 같은 트랜잭션에서 프로젝트 범위 `project.updated`(`{ "project": Project }`) 이벤트를 경로 변경 여부와 관계없이 1회 기록해 즉시 브로드캐스트한다. `POST /api/sessions/:id/queue`로 `queued_messages`에 적재된 메시지는 `drain_next_queued_turn` 실행 시 `turns` 대기 턴과 `created_at` 기준 FIFO(동률 시 `turns` 우선)로 승격·소비되며, 선두 행이 정책·권한·`effort`·비상 중지·자동화 일시중지(`scope_paused`/`project_paused`)·세션/프로젝트 보관·중지·보류(`held_state = 'held'`)·선행 보류·연결 끊긴 모바일 발신자 조건에 걸리면 뒤쪽 대기 턴을 먼저 실행하지 않고 보존한다. 승격된 참석(attended) 메시지는 `input.origin = "owner"`·`clientMessageId`·`turnEffortPatch`를 유지해 실행 전 hold 상태에서도 `GET /queue`와 편집·삭제·`send-now`에 그대로 노출되며, 턴 시작 시 `message.dequeued`와 `agent.item.completed`를 발행한다. 공백 전용 메시지와 기존 턴에 이미 존재하는 동일 `clientMessageId` 중복 행은 실행 없이 제거(`session.queue.deleted`)하고 다음 항목으로 진행한다. `clientMessageId`가 같지만 본문·인용·제외 메모리·자료 참조가 다른 행(`idempotency_key_conflict`) 및 잘못된 `quoteRefs`·`excludeMemoryIds` 메타데이터가 저장된 레거시 행도 실행하지 않고 `session.queue.deleted`로 제거한 뒤 다음 항목으로 진행한다.
- **호출의 유일한 근거는 `board`.** 공장 루프는 직전 `af` 호출의 표준 출력이나 서버 DB 행을 근거로 다음 `af` 동사를 이어 부르지 않는다. 모든 쓰기 호출은 해당 pass에서 새로 읽은 `af status --board`의 **안정 필드**(§19; 진단 필드 금지)로 전제를 확인한 뒤 단발 멱등 호출로 낸다:
  1. `af start`: board에 같은 `origin`의 끝나지 않은 run과 `queued` 요청이 없고 `control.hold == null`일 때만 부른다. `--request-id`는 호출 전에 항목에 먼저 기록하고 재시도·복구 시 같은 값을 재사용한다(§3.4 멱등성, I2). 일시적 거절(`busy`, `on_hold`, `at_capacity`, §3.4)은 실패로 세지 않는다.
  2. `af publish`: board가 해당 run의 `desired == "done"`을 보이고 `prs[]`에 그 run의 PR이 없을 때만 부른다(I3; §3.8 멱등성). 종료 코드 0이나 워커 프로세스 종료는 완료가 아니다(§7.5 P3).
  3. `af abort`: 전역·프로젝트 `kill switch`가 켜져 있고, board가 해당 run을 미종결(`desired`가 `done`도 `aborted`도 아님)이면서 `prs[]`에 열린 PR이 없는 상태로 보일 때만 부른다(I6).
- **`origin` 표기 (`issue:<번호>`).** 공장 루프의 GitHub 이슈 `origin`은 **`issue:<번호>`**(`<번호>`는 양의 십진 정수)로 고정한다. 원장이 저장소마다 따로 있으므로 저장소 이름을 넣지 않으며, 코어 문법 `^[a-z]+:[A-Za-z0-9_-]{1,64}$`(§1, `af:crates/af-cli/src/control.rs` `valid_origin`, `af:crates/af-cli/src/start.rs` `validate_start_args`)을 만족한다. 서버 DB 중복 방지 색인의 `work_key`(`issue:<owner/repo>#<번호>`)는 DB 내부 열이며 `--origin`으로 넘기지 않는다. 같은 `origin`에는 끝나지 않은 run이 하나뿐이다(§3.4 4단계 `conflict_state`).
- **무인 시작 규칙 (`software_factory` 모드 + 신뢰 작성자).** 아래 조건을 모두 채울 때만 사람의 항목별 시작 조작 없이 `af start --origin issue:<번호>`를 허용한다:
  1. 프로젝트 자율 모드가 `software_factory`(1차 호환으로 동일하게 동작하는 `dark_factory` 포함; `manual`·`assisted`는 거부), 전역 `factory.enabled == true`, 양의 일일 예산(`dailyBudgetUsd > 0`)이 설정돼 있다.
  2. 이슈 작성자가 **신뢰 작성자**(로그인된 `gh` 계정 또는 프로젝트 `limits.trustedAuthors`, 대소문자 무시 일치)이거나, 비신뢰 작성자 이슈를 사람이 `POST /api/projects/:id/factory/admit`로 명시 승인(`trust = admitted`)했다. 비신뢰 작성자 이슈는 `ignored`로 남기고 `af` 호출 0건이다.
  3. 공장을 켠 시각 이후 열린 이슈이거나 `af-factory` 라벨이 붙어 있다. 이슈 제목과 본문은 "신뢰하지 않는 외부 입력"으로 표시해 넘긴다.
  4. 사람이 중단한 run(`aborted`)은 자동 재시도 0회이며 사람의 명시적 `Retry` 전까지 다시 시작하지 않는다. `kill switch`로 중단된 항목은 사람의 명시적 `Resume` 전까지 다시 시작하지 않는다(I4, X19).
  이 규칙은 §7.7 공장 루프에만 적용하며, §18.4의 역할 세션(`wakeRole`) 출처 금지(`external`, `schedule`)를 완화하지 않는다.
- **정지 장치 상호작용 (`boot-hold` · `kill switch` · 코어 `hold`; 레거시 `estop`은 `#5237`로 전면 폐기 예정).** pass 문지기의 정지 우선순위는 **`boot-hold` > (`estop`, PR 3에서 제거) > `!enabled` > `global_kill_switch` > `project_kill_switch` > `!autonomous_mode`**다:
  - **`boot-hold` (§26.4):** `HostMode != Normal`이면 공장 루프는 기동하지 않으며, pass 문지기에서도 `af`·`gh` 호출 0건으로 즉시 종료한다(`af abort` 미송신). `factory/{tick,scout,admit,resume}`과 자율 모드 상향은 `409 host_boot_hold`로 거절한다.
  - **Desk 봇 `estop` (§26.3, 2027-01-02 `#5237` 폐기 결정):** PR 3 전환 전 구버전에서는 `desk_flags.estop = 1`일 때 새 `af`·`gh` 호출을 0건으로 막되 `af abort`를 보내지 않는다. PR 3 이행 시 레거시 `estop=1` DB의 `projects.autonomy_mode`는 `assisted`로 하향해 `kill switch`로 인한 `af abort` 없이 새 실행만 멈춘다.
  - **전역·프로젝트 `kill switch`:** `HostMode::Normal`이고 `estop == false`일 때 사람이 켠 `kill switch`는 포트 호출 직전마다 메모리·DB 플래그를 다시 확인해 공장 루프의 새 `af start`·`af publish`를 0건으로 막고, PR이 아직 없는 미종결 빌드에만 `af abort --run <run> --cause user`를 보낸다(PR이 이미 열린 항목은 유지; 붙이기 루프 §7.3의 읽기 전용 board 관측은 계속된다).
  - **코어 `af hold` (§16.2, §17) 및 중단 절차 (§2.3, §6):** 공장 루프는 코어의 표지·commit gate·조정·보류 이행 의무를 바꾸지 않는다. 코어 보류 중 `af start`는 코어가 `2 (on_hold)`로 거절한다.
- **시작 보류 사유 (`startThrottle`, ADR-0035 §5.3, #708).** 공장 루프는 비용을 봐야 하는 pass(진행 중 항목 예산 또는 유효한 일일 예산이 있을 때)에서 오늘 비용(`af cost --since <오늘 시작>`)이 `Unknown`이거나 그 호출이 실패하면 새 `af start`를 내지 않고, 일일 예산 정지 판정도 건너뛴다. 이 동작은 그대로 두고, 이유를 공장 상태 응답에 보인다.
  - **필드.** `GET /api/projects/:id/factory` 응답에 `startThrottle`을 둔다. 값은 `null` 또는 `{"reason": "cost_unknown" | "cost_read_failed", "detail": <문자열 | null>}`이다. `cost_unknown`은 `af cost`의 합계가 `null`일 때이고 `detail`은 그 사유(예: `usd_missing`)다. `cost_read_failed`는 `af cost` 호출이나 해석이 실패했을 때이고 `detail`은 오류 문구다. 사유 집합은 닫혀 있다.
  - **갱신.** 그 pass의 비용 미확인 보류 판정(`factory/loop_task.rs`의 `cost_unverified_throttle`)에서만 만든다. 같은 pass의 `start_throttled`는 다른 이유(`StartCallResult::StopStartingMore`: `gh` 사용 불가, 다른 대기 요청 등)로도 켜지지만, 그 이유는 `startThrottle`에 넣지 않는다. 비용 미확인으로 보류한 pass 끝에 저장하고, 그렇지 않은 pass(다른 이유로만 멈춘 pass, 비용을 보지 않은 pass 포함) 끝에 `null`로 지운다. 저장 위치는 `lastError`와 같은 공장 루프 상태이고, 새 표나 열을 만들지 않는다(§9).
  - **읽기 전용.** 이 필드는 시작 보류, 일일 예산 정지 판정, `pausedReason`, `lastError`, INBOX를 바꾸지 않는다. 비용이 `Unknown`이면 `spendToday`는 갱신되지 않으므로, `startThrottle`이 있을 때 클라이언트는 `spendToday`를 확인된 값으로 보이지 않는다.
  - **화면.** 웹과 Mac 공장 화면은 `startThrottle`이 있으면 "비용을 확인하지 못해 새 실행 시작을 멈춤"과 `reason`, `detail`을 보인다. 모바일은 공장 화면이 없어 범위 밖이다.
  - **부류.** 비용 미확인 보류와 이 표시는 Desk 일일 예산 집계의 일부라 삭제 가능한 하네스(Class B)다.
- **작업자 거절 (`workerRefusal`, §53, ADR-0039, 구현 전).** 공장 루프는 정지 판정을 모두 지난 뒤, `af start`를 부르기 전에 §53.3의 선택 함수를 부른다. 거절이면 `af start`를 0회 부르고 항목을 `queued`에 둔다. 연속 실패로 세지 않고 `startThrottle`도 바꾸지 않는다. `GET /api/projects/:id/factory`의 `workerRefusal`은 `null` 또는 `{"provider", "code", "missing", "message"}`다. `provider`는 `code`가 `provider_not_selected`일 때만 `null`이다. `pausedReason`이 있으면 화면은 정지 이유를 먼저 보인다. 고른 프로바이더는 `request_id`와 함께 항목에 먼저 적고 재시도와 복구에서 같은 값을 쓴다. 알림은 공장 INBOX의 `message` 한 건이고 키는 (프로젝트, 프로바이더, `code`)다. 같은 키로 다시 만들지 않고 거절이 풀리면 닫는다. §20.3의 계산 항목이 아니다. §52의 감시와 되돌리기에는 적용하지 않는다.
- **공장 장부는 사본이 아니다 (§20.2 해석).** 서버 DB(`<home>/agentflow.db`)의 `factory_items`, `factory_loops`, `factory_item_events`, `factory_review_gate_reports`(마이그레이션 `20261205120000_factory_loop_rs`)는 코딩 run 상태·승인 답·완료의 사본이 아니라 공장의 접수·게이트 검사·감사 장부다. run에 달린 판단(`desired`, `waiting.kind`, `prs[]`, `card_state`)은 pass마다 `af status --board`에서 새로 읽고 DB 행만으로 `af` 호출을 정당화하지 않으며, 공장 표를 전부 지우고 다시 띄워도 이슈 재접수와 board의 동일 `origin`(`issue:<번호>`) 매칭으로 중복 없이 이어 간다(T6b). §9의 서버 DB 열 이름 금지 규칙은 그대로 유지한다.
- **부류 경계 (`ADR-0002` §2.3).** 항목 상태 기계와 불변식(I1–I6), 문지기(`boot-hold`·`estop`·`kill switch`), 예산·크기·보호 경로·신뢰 작성자 가드의 존재, `request_id` 선기록, 토큰 비접촉 `GithubPort`는 영구 코어(Class A)다. 30초 폴링 pass, `GhCli` 출력 해석, 키워드 유형 분류, Desk 일일 예산 집계는 삭제 가능한 하네스(Class B)다.
- **보관한 프로젝트의 공장 쓰기 (`#3380`).** 보관한 프로젝트의 공장 쓰기(자율 모드, 다시 켜기, 한 번 돌리기, 할 일 추가·다시·닫기, 후속 이슈 등록·기각, 검토 이슈 등록, 유형 변경, 요약, 교훈 삭제, 비전 저장)는 `409 project_archived`이고 쓰기 0이다. 멈추기(`kill-switch` 켜기)는 된다. 이미 돌던 일의 끝 기록은 막지 않는다.

---

## 8. 카드 상태 함수

af 안의 순수 함수(`af:af-cli/src/board.rs`, 새 파일). 입력은 §3.7의 값뿐이다. **시각을 읽지 않는다.** 위에서부터 처음 맞는 것이 값이다.

```
card_state(req, run):
  1. req 에 묘비가 있다                                      → CANCELLED
  2. run 의 genesis 가 없다                                  → QUEUED
  3. desired == aborted 이고 cleanup.pending 이 비지 않았다    → ABORTING
  4. desired == aborted                                     → CANCELLED
  5. 제어 원장에 pr.merged{run}                    (M2)       → MERGED
  6. 제어 원장에 pr.opened{run}                               → PR_OPEN
  7. desired == done                                        → READY_TO_MERGE
  8. desired == paused 또는 held                   (M1)       → PAUSED
  9. waiting_on != none                                     → NEEDS_YOU
 10. 복구 사유가 "중단만 가능"(af:af-core/src/recovery.rs:44-65) → BLOCKED
 11. 구성원이 있는 잎이 하나라도 있다                           → WORKING
 12. 그 밖                                                  → IDLE
```

요청 없이 시작한 run(origin이 없다)은 1·2번을 건너뛰고 3번부터 본다(§19의 `cards[]`).

- **화면 표시와 `ABORTING`의 뜻 (모델 12, #135).** 데스크톱·웹·모바일 화면은 `card_state`를 계산하지 않고 core가 낸 값을 그대로 그린다. `ABORTING`은 표지가 보여 효력이 있다는 뜻이지 디렉터리 `fsync`가 끝난 내구 접수를 뜻하지 않으므로, 내구 접수의 주장은 §7.2의 요청 띠 규칙으로 가른다.

---

## 9. 데이터베이스 (M1)

- 투영 DB(`<home>/projection.db`)는 `af status --board`의 스냅숏으로만 채운다. 지워도 된다.
- 서버 DB(`<home>/agentflow.db`; 레거시 계약 명칭 `desk.db` 및 레거시 파일명 `codeden.db` 읽기·백업 복원 폴백 보존, `§20.2`)의 표와 열 이름에 `abort`, `cancel`, `pause`, `hold`, `card_state`, `approval_answer`, `desired`가 들어가면 스키마 검사가 실패한다(기존 열과 비코딩 P4 봇 도메인 전용 열은 허용 목록에 사유와 함께 등재한다. 어떤 경우에도 `af` 코딩 상태를 저장하지 않는다).
- 방의 수신자별 답장 증거는 §20.2와 §39.7의 서버 DB에만 기록한다. 투영 DB를 다시 구축해도 집계는 변하지 않는다.
- 스키마는 §20. 비코딩 Desk 봇 플랫폼 테이블의 Drizzle 통합 및 백업·복원 계약은 §26.4다. 일반 Desk 세션의 워크트리 생성 출처 저장 위치와 삭제 권한은 §20.2와 §49를 따른다.

## 10. watch의 줄

`af status --watch --events`의 기본 이벤트 레코드 형식은 지금 그대로다(`af:af-cli/src/watch.rs:129-155`). 호스트 투영기(`server-rs/crates/af-desk-server/src/features/af_cli/projector.rs`)는 이벤트 본문으로 카드 상태를 재구성하지 않으며(`projection.db`와 보드 상태는 항상 `af status --board` / `--all --board`에서만 읽는다), 줄이 오면 보드를 다시 읽고 회전 인계용 커서 메타(`watch_seq`·종료 stderr의 `--cursor`)만 추출한다.

- **커서 형식과 인계 (Wave 0.2, `M-11`).** `af status --watch --events [--since-seq <u64>] [--cursor <v1:...>]`는 선택적 단조 커서 플래그를 받는다(생략 시 스트림 시작부터 읽는 기존 동작과 하위 호환; 잘못된 형식·범위 초과·`65,536 B` 초과 `--cursor`는 `watch.rs` `parse_cursor`/`run_all_with_sink`가 종료 코드 `2`로 거부).
  - **단일 run watch (`--run <run> --watch --events`):** 해당 단일 run의 `ledger.jsonl`만 추적하며 기존 줄 형식을 바꾸지 않는다(`watch_seq` 미부착). `--since-seq <u64>`(및 `--after-seq`와의 최댓값)로 그 run 원장의 영속 레코드 `seq` 이후부터 이어받는다. 밀린 이벤트를 전부 출력한 **뒤에** 종결 여부를 검사하므로, 종결된 run은 `run.done`을 포함한 모든 이벤트를 출력하고 즉시 종료 코드 `0`으로 끝난다(단일 run 이벤트가 1,000건을 넘어 종료 코드 `1`로 끊기면 stderr의 `--after-seq <seq>`로 종료 코드 `0`이 될 때까지 이어받는다).
  - **전역 watch (`--all --watch --events`):** `<state>/control.jsonl`과 등록된 모든 프로젝트의 run 원장을 추적하며, 내보내는 각 이벤트 JSON 객체에 누적 순번 필드 `"watch_seq": <u64>`를 덧붙인다. 1,000줄 상한(`MAX_EVENTS_DEFAULT`) 도달 시 `format_max_events_error`가 stderr로 `watch_seq`와 영속 위치 기반 복합 커서 `v1:<stream_seq>:<global_seq>[;<project_id>/<run_id>=<seq>,...]`(`stream_seq` = 누적 출력 `watch_seq`, `global_seq` = `<state>/control.jsonl` tail `seq`, `project_id/run_id=seq` = 종결된 run을 포함해 정렬된 `BTreeMap` 순서의 각 run 원장 tail `seq`)를 출력하고 종료 코드 `1`로 끝난다. 커서가 `65,536 B`를 넘어 생략될 때의 대체 경로인 `--since-seq <u64>`는 `run_all_with_sink`가 출력 스트림 앞부분 `watch_seq <= since_seq` 이벤트를 미출력으로 건너뛰며 내부 `cursor.runs`를 전진시킨다. 3,600초 시간 만료 종료 시에는 `watch_seq`를 포함한 타임아웃 줄을 stderr에 내고 종료 코드 `1`로 끝난다. 저장소 제어 원장 변화는 이벤트 수신 시 호출하는 `af status --all --board` 전체 스냅숏으로 수렴한다.
  - **플래그 우선순위:** `--all` watch에 `--cursor`와 `--since-seq`가 함께 주어지면 `--cursor`가 우선한다(`--since-seq`는 `--cursor`가 없을 때만 적용).
- **회전과 재기동 백오프 (Wave 0.2, `M-11`).** 호스트 투영기(`server-rs/crates/af-desk-server/src/features/af_cli/projector.rs`)는 `watch`가 종료 코드 1로 끝났을 때 상호 배타적인 두 규칙을 적용한다(여기서 "커서 전진"은 `global_seq` 또는 하나 이상의 `(project_id, run_id)` 영속 `seq`가 증가했거나 직전 영속 위치 이후 새 이벤트 `>= 1`건이 출력된 경우만 뜻한다):
  1. **정상 회전(즉시 재시작):** 커서가 전진했거나 3,600초 시간 창(`TIMEOUT_DEFAULT_S`)이 만료되어 종료한 경우, 직전 종료에서 새 `--cursor`를 받았으면 그 `--cursor`로, 타임아웃 등 새 커서가 없고 기존에 `--cursor`로 시작했던 프로세스면 마지막 `--cursor`로, 커서 없이 시작했거나 `65,536 B` 초과로 커서가 생략된 경우에만 `--since-seq <watch_seq>`로 바로 다시 띄운다.
  2. **무진전 회전(지수 백오프):** 커서가 전진하지 않았고 **그리고** 경과 시간이 3,600초 미만인 채 종료 코드 1이면(첫 회부터 즉시 적용) `0ms` 즉시 재기동하지 않고 지수 백오프(초기 `1,000 ms`, 배수 `2×`, 상한 `60,000 ms`; 커서가 전진하면 `0`으로 리셋)를 적용한다.

---

## 11. 거부와 오류의 코드

| 코드 | 어디서 | 종료 코드 | 호스트의 처리 |
|---|---|---|---|
| `busy` | 게이트, 모든 lock 획득, 살아 있는 starter가 있는 시작 | 3 | 건너뜀. 나중에 다시 |
| `run_not_live` | 게이트, 진행 동사, 표지를 본 덧붙이기 | 2 | 건너뜀 |
| `on_hold` | 게이트, 시작 | 2 | 건너뜀 |
| `stale_attempt` | 게이트 | 2 | 건너뜀. 상태를 다시 읽는다 |
| `already_running` | 게이트 | 2 | 건너뜀 |
| `start_cancelled` | 시작 | 2 | "취소됨" |
| `conflict_state` | 시작(같은 origin에 진행 중인 시작) | 2 | 알림 |
| `no_scope` | `scope.json` 없음, 등급 미달 | 78 | `af scope init`, `af doctor` 안내 |
| `kit_too_old` | relay 대상이 이 동사를 모른다(§14) | 78 | `af install` 안내 |
| `composition_invalid` | `af start` 커스텀 v2 YAML 정적 검증 실패(`V01`–`V18`·`V20`–`V21`, §3.4, ADR-0007) | 2 | 알림(시작 전 거절, 원장 무기록) |
| `forbidden_in_leaf` | 범위 안(`WorkerLeaf`·`ControlOrTaskLeaf`·`StartScope`·`Error`)의 pin 쓰기 동사(§5.3), (M2) 워커 잎 안의 `run-tasks`(§18.2), (`afdesk/6`) 워커 잎 안 `af continue`의 리뷰 입구(§4.5) | 2 | 건너뜀 또는 도구 오류 |
| `forbidden_role` | 역할 범위(`role-*`) 안의 pin 쓰기 동사(§5.3), (M2) 역할 잎 안의 제한 호출(§18.1) | 2 | 도구 오류로 돌려준다 |
| `remote_verb_unsupported` | `af --remote`에 `scope`·`work`·`tools` 지정(§3.11, #135) | 2 | 로컬 거절 |
| `remote_from_scope` | 범위 안에서 `af --remote` 호출(§5.3의 (3), #135) | 2 | 로컬 거절 |
| `remote_unreachable` | `af --remote`가 원격에 닿지 못했거나 0·1·2·3·4·78 밖의 종료 상태로 끝남(§3.1, §3.11, #135) | 75 | "접수 여부 미확인"으로 다룬다(실패 단정 금지) |

**어느 것도 실패가 아니다.** 호스트는 이 코드들로 세션을 실패로 만들거나 실패 항목을 만들지 않는다. **af 세션의 프로세스가 끝난 것(누가 끝냈든)도 실패가 아니다**(§7.5의 P3). M1 이후에 더하는 그 밖의 코드는 §16.8과 §25.5다(`forbidden_in_leaf`·`forbidden_role`의 기본 정의는 이 표에 있고 §16.8·§25.5가 이곳을 가리킨다).

§26.10의 개인 계정 오류는 Desk HTTP 응답에만 적용한다. Desk 세션 인증 실패는 401이다. 외부 제공자 재인증은 409 `reauth_required`, 연결 권한 변경은 409 `permission_changed`, 기기나 제공자 접속 장애는 503 `source_unavailable`이다. 기존 CLI 종료 코드는 유지한다.

§33.1의 개별 자식 멈춤은 Desk HTTP 응답만 추가한다. 기존 실행 명령과 종료 코드는 유지한다.

§26.1의 봇 워크플로 조건식 오류는 Desk DB/HTTP 실행 기록에만 적용한다. 정의 검증 실패는 HTTP `400 invalid_workflow_definition`으로 거절하고 실행이나 인계 소비를 진행하지 않는다. 실행 중 `check`의 거짓 결과는 `E_WORKFLOW_CHECK_FAILED`다. 실행 중 조건식 입력 오류(`PredicateError`)는 `E_WORKFLOW_PREDICATE_INVALID`, `E_WORKFLOW_PREDICATE_STATE_MISSING`, `E_WORKFLOW_PREDICATE_STATE_NOT_NUMBER`로 구분해 해당 단계와 실행을 `failed`/`FAILED`로 기록한다. 기존 CLI 종료 코드는 유지한다.

장애 `link`·`merge`·`reassign`·`tracking`은 필요한 값이 없으면 `400 invalid_request`로 거절하고 아무것도 바꾸지 않는다. `tracking`에서 `assigned`의 `false`와, `coreTrack`·`deskTrack`·트랙 안 `issueRef`·`independentReview`의 `reviewer`·`reviewedSha`의 `null`은 지우는 값으로 받는다. 그 밖의 칸의 `null`은 바꿀 값으로 치지 않는다. 지우기도 기존 기록 보호와 리뷰 판정 검사를 통과해야 한다. 병합된 트랙을 통째로 지우면 `409 immutable_merge_history`(트랙 안 `issueRef`의 `null`은 병합 뒤에도 받는다), 판정에 필요한 리뷰어나 SHA를 비우면 `400 reviewer_required`·`400 review_sha_required`로 거절한다.

`POST /api/prs/:id/merge`는 본문에 비어 있지 않은 `sha` 또는 `headSha`를 필수로 요구한다(둘 다 주면 대소문자를 구분하지 않고 일치해야 한다). 형식 오류·비문자열·불일치는 `400 invalid_request`다. 프로젝트 범위·권한과 PR 조회를 통과한 뒤 두 값이 모두 없거나 `null`·빈 문자열·공백이면 `gh`를 호출하지 않고 `400 missing_head_sha`로 거절한다. 실시간 PR head SHA가 다르면 `409 head_sha_mismatch`, PR이 열려 있지 않으면 `409 github_merge_conflict`다. 병합 실행 시에는 검증된 SHA를 `--match-head-commit`으로 그대로 전달한다.

**전역 E-Stop 폐기 응답 (`#5237`, PR 3~4 전환 기간).** `POST /api/bots/estop` 및 `POST /api/bots/estop/release-challenge`는 인증 뒤 본문(`active`·`estopEpoch`·빈 본문)과 무관하게 HTTP **`410 Gone`**과 `{"error":{"code":"estop_retired","message":"전체 봇 멈춤은 없어졌어요. 이 요청으로 멈춘 것은 없어요. 봇이나 대화를 하나씩 멈춰 주세요."}}`를 반환하며 어떤 상태도 바꾸지 않는다. PR 5에서 임시 `410` 스텁 라우트와 함께 제거한다.

---

## 12. 기한

**명령의 총 예산.** `af abort`는 시작할 때 절대 마감을 하나 정한다(기본 20초). 각 단계의 기한은 `min(아래 값, 남은 시간)`이다. 남은 시간이 0이면 그 자리에서 종료 코드 4로 끝내고 나머지는 §6.6의 주체에게 넘긴다. 행렬의 관측 기한 30초는 이 예산과 감시자의 한 바퀴(2초 간격, 조정 10초)를 합친 것보다 크게 잡은 값이다.

| 기다리는 것 | 기한 | 넘으면 |
|---|---|---|
| commit gate | 1초 + 보유자 종료 뒤 1초 | 표지를 공개하지 않고 종료 코드 3(모든 등급) |
| 표지의 디렉터리 `fsync` | gate를 쥔 채. 기한 없음(파일시스템의 일이다) | 실패하면 `intent_durability` |
| 게이트 4단계: 정리 중인 이전 감독자 | 2초 | `already_running` |
| 감시자의 유효 나이 | 150초 | 무효. 끝내고 새로 뗀다(§6.6) |
| 게이트의 run lock | 5초 | `busy` |
| 게이트의 가입 확인 | 5초 | 잎을 끝내고 1 |
| 중단 명령의 run lock | 5초 + 보유자 종료 뒤 5초 | 종료 코드 4 |
| 그 밖의 lock(run, 제어 원장, 생성) | 60초 | 3 |
| lock 보유(다른 대기자가 끝낼 수 있게 되는 나이, 실시간) | 60초 | §6.5 (c) |
| `frozen 1` | 5초 | §6.4 |
| 잎이 비기 | 5초 | `pending` |
| 조정 한 번(`af reconcile`) | `--timeout`(기본 30초) | 종료 코드 4 |
| sweep | 2초 | 수렴하지 못한 것마다 감시자를 뗀다 |
| 감시자 | 120초 | OS 타이머를 걸고(되면) 끝난다. `cleanup.pending`이 남아 보인다 |
| 감독자의 표지 조정 | 60초(남은 것이 lock 보유자뿐일 때) | 끝난다 |
| (M1) 데스크톱 → af, 러너 응답 | `M1.md` | |

---

## 13. 시험 훅과 장애점

새 훅은 cargo feature `test-seams`(`af:af-cli/Cargo.toml:34`)를 켠 빌드에만 들어간다. 기준 코드의 기존 훅은 그대로 둔다.

| 변수 | 뜻 |
|---|---|
| `AF_TEST_FAULT=<지점>:kill\|fail\|hang[,…]` | 그 지점에 닿으면(= 그 이름의 일이 끝난 직후) `kill`은 자기에게 SIGKILL, `fail`은 종료 코드 1, `hang`은 자기에게 SIGSTOP |
| `AF_TEST_FAULT_LOG=<경로>` | 지점에 닿을 때마다 `<지점> <pid> <CLOCK_MONOTONIC 나노초>` 한 줄. 하네스는 이 줄로 "그 지점에 닿았다"를 기다린다(장벽) |
| `AF_TEST_CLOCK=<파일>` | 레코드의 `ts`를 만들 때만 파일의 정수를 읽고 1 올려 쓴다. 그 밖의 시각 읽기는 건드리지 않는다 |
| `AF_TEST_IDENTITY=path` | `ws.allocated.identity`의 inode와 생성 시각(identity를 만드는 곳. `main`의 `af:af-cli/src/start.rs:4682` 부근, 4543c89에서는 `:4241-4252`. `af:af-boundary/src/repo.rs:76`)을 그 경로의 sha256에서 만든 값으로 대신한다(쓸 때와 비교할 때 모두). 같은 절대 경로에 다시 만든 저장소의 원장이 바이트로 같아지게 한다 |
| `AF_TEST_ID_SEED=<파일>` | 원장에 들어가는 모든 무작위 값을 `sha256(씨앗 ‖ 카운터)`에서 만든다: run id **전체**(UUIDv7의 시각 부분 포함, `start.rs:2125`), `nonce`, `call_id`, run 비밀 |
| `AF_TEST_LOCK_DEADLINE_S=<초>` | 60초짜리 lock 기한과 보유 나이 기준을 줄인다(실시간) |
| `AF_TEST_DISABLE=<장치>[,…]` | **주체마다 따로 끈다**: `sweep`(다음 af 호출의 조정과 인계), `guard`(감시자를 떼지 않는다), `timer`(OS 타이머를 걸지 않는다), `sup_watch`(감독자의 표지 감시). 장치: `spawn_gate`, `cgroup_kill`(끝내기를 프로세스 그룹 신호로), `intent`(표지 없이 lock → 동결 → 기록), `lock_evidence`, `frozen_wait`, `pre_record_kill`(§6.4의 3단계 끝내기와 §6.2의 1번을 건너뛴다. 구성원이 살아 있는 채로 기록·승격에 닿게 한다), `gate_recheck`, `commit_gate`, `relock_recheck`, `landlock`, `control_leaf`(§5.2의 자기 가입), `sweep_handover`(sweep이 감시자를 떼지 않는다), `sweep_requests`(sweep이 요청을 보지 않는다), `run_scope_pin`(run의 `scope.json` 대신 호출자의 틀을 쓴다). **7판에서 더한 것**: `intent_fsync`(접수 전의 디렉터리 `fsync`를 건너뛴다), `guard_validity`(감시자의 유효성 확인. 끄면 pid가 살아 있는 감시자를 유효하다고 본다), `inleaf_no_sweep`(끄면 범위 안의 af도 sweep과 감시자 떼기를 한다), `empty_under_lock`(§6.2의 2 (b)와 §6.4의 5단계 끝의 "lock 아래의 빈 확인"만 끈다. 끄면 run lock을 못 잡았어도 lock 없이 본 `populated 0`으로 정리(§6.2의 3–7)만 한다. §5.2의 1(가입 뒤의 재검사), control 잎의 정리, 정지 기록의 lock 규칙(§6.5)은 끄지 않는다), `sup_identity`(감독자의 영수증 주인 확인), `gate_live_sup`(게이트 4단계의 "살아 있는 감독자" 확인), `start_scope`(시작 범위에 들어가지 않는다), `origin_single_run`(§3.4의 4 (b)), `start_scope_unique`(설계 변경 #62: 시작 범위 이름에 전체 request_id 대신 접두사를 써서 충돌을 재현한다), **설계 변경 #65(`DC-1a`)**: `pin_verb_guard`(§5.3의 `main()` 사전 `relay` 14종 쓰기 동사 게이트와 `classify_scope()`의 af cgroup 모양 fail-closed `Error` 판정. 끄면 `DC-1a` 동사 거부를 건너뛴다), `apply_human_only`(`skill_apply::ready()`·`stack_apply::ready()`의 `!= Principal::Human` 조임. 끄면 기존 `== Principal::Ci`로 돌아가며 `pin_verb_guard`와 겹친다. 모델 11의 `pin_write_guard`·`run_hole`은 M7 `DC-1b`/`G7` 전제 장치라 M0 시험 훅에는 두지 않는다) |

**장애점 이름.** `seams.selftest`(시험 빌드의 `af doctor --seam-selftest`가 닿는다. 하네스 자신의 시험용), `abort.start`, `abort.guard`, `abort.intent_linked`(`link()` 직후, 임시 파일을 지우기 전), `abort.intent_written`, `freeze.confirmed`(`frozen 1`을 확인한 직후. 기록·승격의 앞에 찍힌다), `holder.pidfd_opened`(§6.5의 3단계 뒤), `abort.frozen`, `abort.killed`, `abort.locked`, `abort.recorded`, `reconcile.killed`, `reconcile.promoted`, `reconcile.claim`, `reconcile.residue`, `reconcile.rmdir`, `reconcile.read`(끝 상태가 아닌 run의 `desired`를 처음 읽은 직후), `scope.locked`, `scope.joined`(5단계 뒤), `scope.admitted`(6단계 뒤, 승인 바이트 전), `start.requested`, `start.worktree`, `start.genesis`, `continue.locked`(진행 동사가 run lock을 잡은 직후), `append.checked`(덧붙이기가 표지를 확인한 직후, rename 전), `verify.joined`(control 잎에 가입한 직후), `verify.unlocked`(run lock을 놓은 직후, 디렉터리를 만들기 전), `verify.provisioned`, `verify.leaf_admitted`, `start.before_create_lock`, `abort.tombstoned`(묘비를 적은 직후), `ledger.corrupt_on_read`(`fail`만: 원장을 읽을 때 손상된 것처럼 한다). **7판에서 더한 것**: `abort.intent_synced`(디렉터리 `fsync` 직후), `guard.started`(감시자가 `guard.lock`을 잡은 직후), `guard.promoting`(감시자가 승격하려고 run lock을 잡은 직후), `sup.child_exited`(감독자가 자식의 종료를 본 직후, 정리 전), `control.checked`(범위 밖의 af가 lock 아래 검사를 지난 직후, 가입 전), `start.scope_joined`, `start.final_checked`(7단계의 재검사 직후, genesis 전), `reconcile.emptied`(§6.2의 2 (b) 직후). **병렬 리뷰(`afdesk/6`, §4.5의 슬롯 실행기)에서 더하고 바꾼 것**: 기준 코드의 `review.before_launch`(슬롯마다)와 `review.collected`(채택 직전)는 그대로 둔다. `review.between_slots`는 뜻을 넓힌다: "슬롯 하나가 끝나 빈 자리에 다음 슬롯을 띄우기 직전". `review.max_parallel` 1에서는 지금과 같은 때에 닿고, 슬롯 2개에 `review.max_parallel` 2면 닿지 않는다. `review.all_launched`를 더한다: 띄울 슬롯이 모두 가입을 마친 직후, 아무것도 수거하기 전. 리뷰어 여럿이 함께 살아 있는 상태의 장벽이다. 각 지점은 그 코드를 넣는 패키지가 함께 넣고, 그 패키지의 시험이 한 번 이상 닿는다.

---

## 14. 실행 파일 고정과 relay

**두 층이 있다**(§25). 기계 층의 `af`(사용자가 부르는 진입 실행 파일, `tools.lock.json`이 가리킨다)와, 저장소마다의 kit 설치본(`<common>/agent-flow/kit/bin/af`, `af install`이 넣는다).

`<state>/tools.lock.json`:

```json
{"schema":1,"af":{"path":"/abs/af","sha256":"…","version":"…"},
 "providers":{"claude":{"path":"/abs/claude","sha256":"…"},"codex":{"path":"/abs/codex","sha256":"…"}},
 "path_env":"/usr/local/bin:/usr/bin:…"}
```

- `path_env`(M1): `af tools resolve`가 로그인 셸에서 읽은 `PATH`다(`-lc 'printf %s "$PATH"'`). 워커의 `PATH`의 원본이다(§5.4). M0의 파일에는 없고, 없으면 지금 동작 그대로다.

- 만드는 것은 `af tools resolve [--af <경로>] [--claude <경로>] [--codex <경로>]`다(사람이 부른다. **M0에 들어간다**). 찾는 순서: 인자 → 지금 `PATH` → `getpwuid`의 로그인 셸로 `-lc 'command -v <이름>'`. 못 찾은 항목은 비우고 종료 코드 2.
- 읽는 쪽(`af work`, M1의 호출기와 러너)은 `PATH`를 찾지 않는다. 파일이 없거나 항목이 비었으면 "`af tools resolve`를 부르라"로 끝난다(78).
- **relay.** 기준 코드의 af는 작업 디렉터리의 저장소에 설치된 kit로 자신을 바꿔 실행한다(`af_install::relay`. 4543c89의 `af:af-cli/src/main.rs:752`, `main`에서는 `:759` 부근). 규칙:
  - `abort`, `reconcile`, `scope`, `work`, `tools`, 그리고 (M1) `state-root`, `pause`, `resume`, `hold`, `project`, `install`, `doctor --all`, `status --all`, (M2) `cancel --task`는 **relay하지 않는다.** 기계 층의 실행 파일이 직접 처리한다. 중단의 길은 저장소의 설치 상태에 기대지 않는다.
  - 그 밖의 동사는 지금대로 그 저장소의 kit로 relay한다. **저장소마다 판을 고정하는 것이 목적이다**(§25.4).
  - **기능 표지.** kit 선언(`kit.json`, `af:af-install/src/kitjson.rs`가 읽는 것)의 `capabilities`에 이 계약의 단계가 들어간다: `afdesk/1`(M0의 계약: §1–§6, §8, §11–§14), `afdesk/2`(M1: §15–§17의 일시정지·보류·프로젝트), `afdesk/3`(M2: 역할, task 잎, 병합, 상한), `afdesk/4`(M6: 관찰 모드), `afdesk/5`(ADR-0007: v2 커스텀 워크플로우 조합 `bundle.pinned.graph.definition` 및 `State::graph()` 커스텀 복원), `afdesk/6`(병렬 리뷰와 리뷰 바닥: §4.5의 슬롯 실행기, 프로필 키 `review.max_parallel`, §15.2의 `review_floor`, §16.3의 `af review show`·`af review set`, §19의 `review` 필드), `afdesk/12`(ADR-0007 확장: 커스텀 `disposition: report` 워크플로우 조합, `V10r`·`V11`·`V12` 확장, `findings.doc_gates: true`). 판 번호로는 가릴 수 없다(기준 커밋과 `main`의 판이 둘 다 `2.0.0-alpha.0`이다). kit는 자기가 아는 단계를 전부 적는다.
  - relay 대상에 **그 동사가 요구하는 단계가 없으면** relay하지 않고 78(`kit_too_old`)로 끝난다. `afdesk/1`조차 없는 kit는 모든 relay 동사가 78이다. 커스텀 v2 YAML 조합으로 `af start`를 부를 때는 `disposition`에 따라 요구 기능 표지가 달라진다(`disposition: pr`은 `afdesk/5`, `disposition: report`는 `afdesk/12`). §25.4 표를 따라 끝나지 않은 run이 없고 기계 층 `af`가 해당 표지를 지원하면 저장소 kit를 그 표지 수준으로 자동 갱신해 진행하고, 끝나지 않은 run이 있으면 `78`(`kit_upgrade_blocked`), 기계 층/relay 대상이 해당 표지를 만족할 수 없으면 `78`(`kit_too_old`)로 fail-closed 된다(내장 7종 그래프는 `afdesk/1..4` 하위 호환 유지). 또한 `bundle.pinned.graph.definition`이 기록된 커스텀 run을 대상으로 하는 **모든 relay 동사**(`status`(단일 및 선택자 없는 다중 run 포함), `continue`, `replay`, `plan`, `spec`, `review` 등)는 `disposition: pr`이면 `afdesk/5`, `disposition: report`이면 `afdesk/12`를 요구하며 대상 kit에 해당 표지가 없으면 relay 전에 `78`(`kit_too_old`)로 fail-closed 된다. 기계 층이 직접 처리하는 동사도 같은 검사를 한다: **기계 층의 af는 그 저장소의 kit가 모르는 레코드를 그 저장소의 원장에 쓰지 않는다**(예: `afdesk/2`가 없는 저장소의 `af pause`는 78). **`abort`와 `reconcile`만은 예외다.** 이 둘이 쓰는 것은 `run.aborted`(기본값인 필드는 쓰지 않으므로 어느 kit든 읽는다, §2의 1)와 끝 표지뿐이고, kit가 없거나 손상돼도 한다.
  - **`afdesk/6`이 필요한 곳.** `af review show`와 `af review set`은 relay 대상에 `afdesk/6`이 없으면 78(`kit_too_old`)로 끝나고 아무것도 쓰지 않는다(옛 kit는 프로필의 `review.max_parallel`을 모르는 키로 거부한다). `af project set --review-floor`는 기계 층이 처리하고 전체 제어 원장에만 쓰지만, 그 프로젝트의 kit에 `afdesk/6`이 있어야 한다. 없으면 §25.4의 표를 따른다(끝나지 않은 run이 없으면 올리고, 있으면 78 `kit_upgrade_blocked`, 기계 층이 `afdesk/6`을 모르면 78 `kit_too_old`). 거부되면 아무것도 쓰지 않는다. 기준 코드에서 전체 제어 원장의 `project.config`를 읽는 곳은 `id`와 `max_live_runs`만 보고 다른 필드는 무시한다(`af:crates/af-cli/src/capacity.rs`의 `parse_global_control`, `registry.rs`, `control.rs`의 `GlobalRecord`). 그래서 `review_floor`가 든 레코드는 다른 프로젝트의 옛 kit도 읽는다. 그 전에 시작한 run, `afdesk/6`이 없는 kit로 시작한 run에는 `review_floor`가 없으므로 `cross_provider`로 판정된다.
  - **`afdesk/10`이 필요한 곳 (ADR-0039).** `af providers --json`, 작업자와 비용 기록, 모델 없는 관리형 시작(§53.4), `-`·숫자 없는 모델 이름 시작(§30.7-2)이다. relay 대상에 없으면 §25.4와 §30.7-2를 따라 진행 중 run이 있을 때는 78(`kit_upgrade_blocked`), 기계 층이 `afdesk/10`을 모르면 78(`kit_too_old`)로 끝나고 아무것도 쓰지 않는다. 이 표지는 프로바이더를 켜지 않는다. 켜짐, 고정, 실측은 답의 값이며 프로바이더마다 표지를 더하지 않는다. agy 관리형 워커에 잡아 둔 `afdesk/7`은 내지 않고 다시 쓰지도 않는다. `afdesk/8`은 agy 리뷰어, `afdesk/9`는 §16.3.1이 쓴다.
  - **`afdesk/11`이 필요한 곳.** `af gc --run <run>`(§16.3)이다. relay 대상에 없으면 78(`kit_too_old`)로 끝나고 아무것도 지우지 않는다.
  - **`afdesk/12`가 필요한 곳 (`#2874`).** 커스텀 `disposition: report` v2 YAML 조합의 `af start`와 `bundle.pinned.graph.definition`(`disposition: report`)이 기록된 커스텀 보고 run을 대상으로 하는 relay 동사다. `afdesk/5` kit는 커스텀 `disposition: pr` 조합만 계속 실행하고, 커스텀 `disposition: report` 조합은 §25.4 표(미완료 run이 없고 기계 층 `af`가 `afdesk/12`를 지원하면 자동 갱신, 미완료 run이 있으면 `78` `kit_upgrade_blocked`, 만족할 수 없으면 `78` `kit_too_old`)로 fail-closed 된다. 내장 7종 그래프는 `afdesk/1..4` 하위 호환을 유지하며, `afdesk/6..11`과 번호가 겹치지 않는다.
  - **새 판은 옛 판의 원장을 읽는다.** 단계가 올라갈 때 레코드는 더하기만 한다. 옛 판은 새 판의 원장을 읽지 못한다(§2의 3). 읽지 못하는 원장을 만난 `abort`는 손상된 원장과 같은 길(끝 표지)로 간다.
  - `af status --board`와 `af doctor`의 `self`는 relay가 끝난 뒤 실제로 처리한 실행 파일이다. `kit`(§25.4)는 그 저장소의 설치본이다. 시험은 경로가 아니라 이 값(해시)을 본다.
  - M0의 준비 절차는 대상 저장소의 설치본을 같은 판으로 올린다(`M0.md` C10). (M1) 그 뒤로는 등록과 시작이 자동으로 한다(§25.4).

---

# M1 이후의 계약

여기서부터는 M1–M6이 더하는 것이다. M0의 구현은 이 절들을 몰라도 된다. 각 항목 끝의 (M<n>)이 들어오는 단위다.

## 15. 레코드와 파일 (M1 이후)

### 15.1 run 원장

| 레코드 | 필드 | 쓰는 것 | 단위 |
|---|---|---|---|
| `run.paused` | `cause: "user" \| "hold" \| "request"`, `hold_gen?` | `af pause` | M1 |
| `run.resumed` | — (같은 덧붙이기에서 `attempt.reserved{cause: "resume", nonce, supersedes_attempt}`) | `af resume` | M1 |
| `run.created`(선택 필드 추가) | `review_floor?: "single"`(`single`일 때만 쓴다. 없으면 `cross_provider`, §15.2) | `af start`(§3.4의 7단계) | `afdesk/6` |

`af:af-core/src/record.rs`에 두 구조체와 `AttemptCause::Resume`을 더하고, `af:af-core/src/next.rs`에서 `run.paused` 뒤에 `run.resumed`가 없으면 진행 결정을 내지 않게 한다. 옛 판의 af는 이 레코드가 있는 원장을 읽지 못한다(§2의 방침 3).

### 15.2 제어 원장

| 레코드 | 필드 | 쓰는 것 | 범위 | 단위 |
|---|---|---|---|---|
| `start.requested`(선택 필드 추가) | `scope_root?`(M0, §4.6), `host?: string`(이 카드의 워커를 붙일 호스트 id), `start_args?: string[]`(다시 부를 때 필요한 `af start`의 인자 전부. 합쳐 64 KiB까지. 넘으면 2. **§3.4의 0단계 검증을 지난 것만 적힌다**), `exec_args?: string[]`(M2. 워커 프로바이더에 덧붙일 인자. 프리셋을 푼 결과다) | `af start --request-id --host <id> --exec-arg …` | repo | M1, M2 |
| `start.cancelled`(값 추가) | `cause`에 `"refused:<코드>"`(§3.4) | `af start` | repo | M1 |
| `host.claimed` | `origin`, `host` | `af host claim` | repo | M1 |
| `hold.set` | `gen`(그 원장에서 1부터 증가), `mode: "pause" \| "cancel"`, `by` | `af hold` | repo, global | M1, M3 |
| `hold.drained` | `gen` | `af hold`의 3단계, 또는 그것을 이어받은 전체 보류의 감시자(§17) | global | M3 |
| `hold.cleared` | `gen` | `af hold --clear` | repo, global | M1, M3 |
| `project.added` / `project.removed` | `id`(저장소 common 디렉터리 절대 경로의 sha256 앞 12자), `path`, `by`, `auto?: true`(자동 등록이면) | `af project`, 자동 등록(§25.3) | global | M1 |
| `project.config` | `id`, `max_live_runs`, `review_floor?: "single" \| "cross_provider"`(`afdesk/6`) | `af project set` | global | M2, `afdesk/6` |
| `pr.merged` | `run`, `sha`, `observed: bool` | `af merge` | repo | M2 |

카드의 호스트 = 그 origin의 가장 최근 `host.claimed.host`, 없으면 가장 최근 `start.requested.host`, 없으면 없음(아무 데스크톱도 붙이지 않는다. 사람이 `afx work`로 붙인다).

워커의 실행 인자 = `<tools.lock.json의 그 프로바이더 경로> <start.requested.exec_args…>`. `af work`, 러너, 다시 붙이기, 리뷰어가 **같은 값**을 제어 원장에서 읽는다. 프리셋의 이름(모델 등급, 자율 수준)은 호스트의 화면 편의이고 원장에 들어가는 것은 푼 결과뿐이다. 단, 프로젝트 프로필의 `execution.reviewers` 슬롯이 `model` 또는 `effort`를 명시한 경우, 리뷰어 실행 시에는 상속된 워커 `exec_args`의 `--model`/`-m`/`--effort`(또는 `-c model_reasoning_effort=...`)보다 프로필에 명시된 값이 우선한다. 헤드리스 실행의 전송 인자와 첫 입력은 `exec_args` 규칙의 밖이며, 1차 헤드리스 붙이기는 `exec_args`가 비대화형 권한 방식을 정한 카드만 붙이고 나머지는 자체 거부 `needs_interactive_session`으로 둔다.

**리뷰 바닥(`review_floor`, `afdesk/6`).** run이 `run.done`에 닿는 데 필요한 독립 리뷰어 승인 수의 하한이다. 판정기(J)이고 사람만 낮춘다.

- **원본.** 전체 제어 원장에서 그 프로젝트의 가장 최근 `project.config.review_floor`. 적는 것은 `af project set --review-floor`(사람만, §16.3)뿐이다. 없으면 `cross_provider`다. 프로필 키로 두지 않는다(체크아웃 안의 파일이라 워커가 고친 것이 병합되면 사람 동사 없이 완료 전제가 낮아진다).
- **고정.** `af start`가 genesis(`run.created`, §3.4의 7단계)에 그때의 값을 적는다. 선택 필드 `review_floor`는 값이 `single`일 때만 쓴다(§2의 1. `cross_provider`는 쓰지 않으므로 기본 바닥의 원장은 옛 판과 바이트가 같다). 필드가 없는 run(기존 원장, 기본 바닥, `afdesk/6`이 없는 kit)은 `cross_provider`로 읽는다. 실행 중에 프로젝트의 값이 바뀌어도 그 run의 판정은 바뀌지 않는다. 더하는 곳(§2의 4): `af:af-core/src/record.rs`의 `run.created` 구조체, 그리고 아래 "바닥을 읽는 곳"의 전부.
- **필요한 승인 수.** 고정된 바닥이 `single`이면 1, 아니면 `max(min_approvals, 2)`. 승인은 지금처럼 센다: 리뷰 노드의 지금 invocation 창에서 같은 `sha`·`tree_hash`의 `evidence.review`를 `reviewer`(프로바이더 실행 파일)별 최신 판정으로 모으고, `unavailable`은 승인에 넣지 않는다(`af:af-core/src/next.rs`의 리뷰 결정). `request-changes`가 하나라도 있으면 바닥과 무관하게 재작업이다. 그래프의 `min_approvals`와 등록 검사 V10(`min_approvals < 2` 거부)은 그대로다.
- **바닥을 읽는 곳.** 기준 코드에서 2를 박아 둔 곳을 모두 고정된 바닥의 필요한 승인 수(`required`)로 바꾼다. 하나라도 빠지면 `single` 바닥에 리뷰어 하나인 run(시나리오 B)이 `run.done`에 닿지 못한다.

  | 곳(`af:` 기준 `53c92c3a`. 2026-12-05에 다시 확인했다. `7860e265`와 비교해 줄 번호만 바뀌었고 뜻은 같다) | 지금 | 바뀜 |
  |---|---|---|
  | `crates/af-cli/src/review.rs:756` `job()`의 `min` | `min_approvals.max(2)` | `required` |
  | `crates/af-cli/src/review.rs:1546` 풀 검사 | `slots.len() < min`이면 `min`개의 `unavailable:pool_below_min` | 위의 `min`을 따른다(코드 변경 없음) |
  | `crates/af-core/src/next.rs:713` 재시도 전 예산 승인 | `admission(…, min_approvals.max(2))` | `admission(…, required)` |
  | `crates/af-core/src/next.rs:2173` 리뷰 노드의 결정 | `min_approvals.max(2)` | `required` |
  | `crates/af-core/src/next.rs:2226` 리뷰 노드의 `unavailable` 상한 | 창 안의 `unavailable`이 `unavailable >= 2`면 `ReviewUnavailable`로 막는다(주석: 쓸 수 없는 판정은 회차를 쓰지 않고 한 번 재시도한다) | 그대로 2(코드 변경 없음). 승인 수가 아니라 대략의 재시도 상한이다. `unavailable`은 리뷰어를 가리지 않고 창 안의 전부를 세기 때문이다. `single` 바닥에 리뷰어 하나면 `unavailable` 한 번은 다시 띄우고 두 번째에 막는다. 풀이 비어 `review.rs:1546`이 `min`(= 1)개의 `unavailable:no_reviewer`(샌드박스가 없으면 `unavailable:no_sandbox_backend`)를 쓰면 막히기 전에 아무도 띄우지 않는 바퀴가 한 번 더 돈다(모델 호출 없음) |
  | `crates/af-core/src/next.rs:2356` `done_step` | `approvals.len() < 2`면 `missing: ["review"]` | `approvals.len() < required` |
  | `crates/af-cli/src/start.rs:4831` 시작 출력 `reviewers.required`와 `W-REVIEW` 배너(`:4837`의 `pool.len() >= 2`, `:4845-4866`의 "of 2 required") | 2 | 다음 run에 고정될 바닥의 `required`(문구만, 판정 없음) |
  | `crates/af-cli/src/doctor.rs:780`·`:798` `host.reviewers` | `pool.len() >= 2`, "of 2 required" | 그 프로젝트의 지금 바닥의 `required`(문구만) |
  | `crates/af-core/src/render.rs:1526` 리뷰 노드 프롬프트의 `## Facts` | `- reviews: {approvals} approval(s) of 2` | 고정된 바닥의 `required`(문구만, 판정 없음) |

  바뀌지 않는 곳: `crates/af-core/src/graph.rs:1791`의 V10(그래프 값은 그대로 2 이상), `crates/af-cli/src/review.rs:1569`의 예산 승인(띄울 슬롯 수 `slots.len()`을 센다. 바닥은 하한이라 독립 단위가 둘이면 둘 다 띄운다), `crates/af-cli/src/start.rs:2515`의 `reviewers.max(2)`(재작업 프롬프트에 넣을 리뷰 묶음의 자리를 잡는 렌더 하한이다. 승인 수가 아니고, 크게 잡을 뿐이라 리뷰어 하나에서도 막지 않는다).
- **독립 단위.** 같은 프로바이더의 모델 둘이나 계정 둘은 독립 리뷰어 하나다. 승인 둘로 세지 않는다. 실행 파일의 동일성은 기준 코드의 `distinct()`(경로, (dev, inode), sha256)가 정한다.
- **바닥은 하한이다.** 바닥이 `single`이어도 독립 단위가 둘이면 둘 다 띄운다. `unavailable`, 인증 실패, 시간 초과, 유출, 장애는 승인이 아니고, 띄우지 못한 슬롯을 다른 리뷰어가 대신하지 않는다. 실행 중의 구독·로그인 상태로 필요한 승인 수가 낮아지지 않는다.
- **달성한 독립성**은 새 레코드 없이, 리뷰 노드가 `approve`로 끝날 때 `next()`가 채택한 approve 사실에서 계산한다(§19의 `review.independence`).

### 15.3 파일

| 파일 | 내용 | 단위 |
|---|---|---|
| `<run 디렉터리>/pause.request` | `{"schema":1,"run","leaf","supervisor":{"pid","start_time"},"boot_id"}`. 표지와 같은 방식으로 공개한다(임시 파일 → `link`). 워커 잎 안의 `af pause`가 쓴다 | M1 |
| `<state>/host-id` | 이 설치의 호스트 id(uuid). 처음 필요할 때 만든다 | M1 |
| `<common>/agent-flow/project.json` | 그 저장소가 등록된 상태 뿌리(§25.1) | M1 |
| `<state>/hold-guard.lock`, `<state>/hold-guard.pid` | 전체 보류의 감시자(§17) | M3 |
| `<state>/install/<version>-<해시>/`, `<state>/install/current` | 기계 층의 `af`와 그 판. `current`는 심볼릭 링크(§23) | M5 |

### 15.4 `desired`의 4·5번

§2.4의 4번(`paused`)과 5번(`held`)이 M1에서 켜진다. 5번의 "제어 원장"은 그 저장소의 제어 원장과 전체 제어 원장 둘 다다(M3). 어느 하나라도 풀리지 않은 `hold.set`이 있으면 `held`다. 둘의 `mode`가 다르면 `cancel`이 이긴다.

## 16. 동사 (M1 이후)

종료 코드는 §3.1 그대로다. 아래의 모든 동사는 §6.5의 lock 규칙과 §6.6의 sweep을 따른다. `pause`, `resume`, `hold`, `cancel --task`는 중단의 길이므로 `abort`와 같이 relay하지 않는다(§14).

### 16.1 `af pause`, `af resume` (M1)

```
af pause  [--run <run>] [--cause user|hold|request]
af resume [--run <run>]
```

**`af pause`(잎 밖).** 감시자를 뗀다(§6.6) → run lock(5초. 못 잡으면 §6.5의 보유자 종료 뒤 5초. 그래도 못 잡으면 3이고 바뀐 것은 없다) → `desired == live`가 아니면 2 → 범위 동결을 쓰고 `frozen 1`을 기다린다(5초. 안 되면 동결을 풀고 3) → `run.paused`를 적는다((M2) task 잎에 구성원이 있으면 같은 덧붙이기에서 그 attempt들의 `attempt.cancelled`를 함께 적는다, §17). `pause.request`가 있으면 지운다 → lock을 놓는다 → §6.1 `paused`의 조정.

**`af pause`(워커 잎 안).** `pause.request`를 공개하고 종료 코드 4로 끝난다. cgroup 파일에 쓰지 않는다. **그 잎의 감독자**가 0.5초 주기의 감시(§4.5)에서 요청을 보고, 요청의 `supervisor`가 자기와 같으면 잎 밖에서 위 절차를 `--cause request`로 한다. 살아 있는 run이 아니면 요청을 지운다.

**낡은 요청.** 요청의 `supervisor`가 살아 있지 않으면(§4.4의 `supervisor_alive`) 그 요청은 무효다. 조정이 지운다. 다른 감독자는 처리하지 않는다.

**`af resume`.** run lock(60초) → `desired == paused`가 아니면 2(`conflict_state`). `held`면 2(`on_hold`) → 범위에 구성원이 없고 동결이 없는지 본다. 아니면 lock을 놓고 조정을 한 번 돌린 뒤 다시 본다. 그래도 남으면 4 → `pause.request`가 있으면 지운다 → `run.resumed`와 `attempt.reserved{cause: "resume"}`을 한 번의 덧붙이기로 적는다 → 놓는다. 워커를 띄우지 않는다.

일시정지에는 세대 번호가 없다. 낡은 조정은 §6.1의 규칙(lock 아래에서 `desired`와 **그 동작의 전제**를 다시 읽는다)으로 막는다. 전제란: 범위를 끝내는 동작은 "`desired`가 여전히 `paused`", 동결을 풀고 잎을 지우는 동작은 "`desired`가 여전히 `paused`이고 **범위가 비었다**"다. `desired`만 다시 읽으면 두 번째 일시정지가 기록한 직후의 살아 있는 구성원을 풀어 준다(모델 5의 I1b).

### 16.2 `af hold` (M1: 저장소, M3: `--global`)

```
af hold [--global | --project <id|경로>] --pause | --cancel | --clear
```

| 단계 | 하는 일 |
|---|---|
| 0 | (전체 보류만) 전체 보류의 감시자를 뗀다(§17). OS 타이머를 건다(`af reconcile --all --rearm`) |
| 1 | 그 범위의 제어 원장 lock 아래에서 `hold.set{gen, mode}`를 적고 놓는다. 이미 풀리지 않은 보류가 있으면: 같은 `mode`면 0, `pause` 위에 `--cancel`이면 새 `hold.set`을 적는다(올리기), `cancel` 위에 `--pause`면 2. **저장소 보류는 여기서 직렬화가 끝난다**: `af start`의 최종 확인(§3.4의 7단계)이 같은 lock 아래에서 보류를 읽으므로, 이 기록 뒤에 최종 확인을 하는 시작은 모두 거부되고, 그 전에 한 시작은 이 lock을 놓기 전에 genesis를 썼다 |
| 2 | **이행의 첫 바퀴.** 보류가 미치는 저장소마다 한 번씩 조정(§17)을 한다. 저장소마다 10초까지만 쓰고 다음으로 간다(막힌 저장소 하나가 다른 저장소를 늦추지 않는다. 표지의 공개에는 저장소 lock이 필요 없다) |
| 3 | (전체 보류만) **drain.** 등록된 저장소마다 저장소 제어 원장 lock을 한 번 잡았다 놓는다(5초. 못 잡으면 §6.5의 보유자 종료 뒤 5초). 전체 보류를 적기 전에 최종 확인을 지난 `af start`가 끝나기를 기다리는 것이다. 전부 거쳤으면 전체 제어 원장에 `hold.drained{gen}`을 적는다. 하나라도 못 거쳤으면 적지 않고 4(감시자가 이어서 한다) |
| 4 | 조정을 한 바퀴 더 한다(3 사이에 생긴 run). 남은 것이 있으면 종료 코드 4 |

- `--clear`: 제어 원장 lock 아래에서, 풀리지 않은 보류가 `cancel`이면 **둘을 확인한다**. (a) 그 범위에 **표지 없는, 끝나지 않은 run**(`live`, `paused`, `held`)이 없다. (b) (전체 보류) 그 세대의 `hold.drained`가 있다. 하나라도 아니면 2(`hold_unfulfilled`). 맞으면 `hold.cleared{gen}`. `pause` 보류는 확인 없이 푼다.
- 사람 주체만 부를 수 있다(§5.3, §18).

### 16.3 `af project`, `af state-root`, `af install`, `af host`, `af gc` (M1), `af review` (`afdesk/6`)

```
af project add [<경로>] | remove <id|경로> | list | set <id|경로> [--max-live-runs <n>] [--review-floor single|cross_provider]
af state-root                                        # {"resolved","source"} 를 낸다 (§25.1)
af install [--project <id|경로> | --root <경로> | --all]   # kit 를 넣거나 올린다 (§25.4)
af host claim --origin <origin> [--host <id>]        # --host 를 생략하면 <state>/host-id
af host id
af gc --run <run>                                    # 끝난 run 의 워크트리를 지운다
af review show --json [--project <id|경로>]           # 리뷰어 가용성과 선언 (읽기 전용, afdesk/6)
af review set [--project <id|경로>] --slot <provider>[:<model>[:<effort>]]… [--max-parallel <n>]   # 프로필 덮어쓰기에 리뷰어 선언 (afdesk/6)
```

- `project add`: 경로를 생략하면 현재 디렉터리의 저장소. §25.3의 등록과 §25.4의 kit 확인을 한다. 이미 등록돼 있으면 0이고 kit 확인만 한다. 표준 출력은 JSON 하나: `{"project":{"id","path"},"added":true|false,"kit":{"action":"installed"|"upgraded"|"current"|"blocked","version","capabilities"}}`.
- `project remove`: 그 저장소에 **끝나지 않은 run이나 `queued` 요청이 있으면 2(`project_busy`)**. 아니면 `project.removed`를 적는다. 그 저장소의 원장, run, 워크트리, kit는 **지우지 않는다**. `project.json`의 고정은 지운다. 다시 `add`하면 그대로 보인다.
- `project list`의 출력은 JSON 객체 하나다: `{"projects":[{"id","path","kit":{"version","capabilities","differs_from_machine"},"max_live_runs"}]}`.
- `project set --review-floor`(`afdesk/6`): 사람만 부를 수 있다(§5.3). 범위 안에서 부르면 2(`forbidden_in_leaf`·`forbidden_role`), 사람이 아닌 주체는 거부하고 쓰지 않는다. 전체 제어 원장에 `project.config{id, max_live_runs, review_floor}`를 적는다(§15.2). 한 옵션만 줘도 다른 값은 가장 최근 `project.config`의 값(`max_live_runs`가 없으면 2, `review_floor`가 없었으면 적지 않는다)을 옮겨 적는다. 이미 시작한 run에는 닿지 않는다(genesis 고정).
- `review show --json`(`afdesk/6`): 읽기 전용이다. lock을 잡지 않고, 모델을 부르지 않고, 원장에 쓰지 않는다. 표준 출력은 JSON 하나: `{"units":[{"provider","pinned","version","launcher","credential":"env"|"seeded_login"|"host_session"|"none"}],"backend","floor","required","declared":{"slots":[…],"max_parallel"},"profile":"<id>"}`. `units`는 `distinct()`를 지난 고정된 프로바이더 실행 파일이다. `credential`은 인증 수단이 **있는지**만 본다(환경 변수가 설정됐는지, 복사할 로그인 파일이 있는지). 내용을 읽거나 내보내지 않는다. 이 출력은 안내이고 승인의 근거는 원장의 `evidence.review`뿐이다.
- `review set`(`afdesk/6`): `--profile` 없이 부른 다음 `af start`가 고정할 스택(`af stack check`와 같은 선택. 둘 다 `af:crates/af-cli/src/start.rs`의 `pin_stacks`를 프로필 인자 없이 부르고 `AGENT_FLOW_PROFILE`은 읽는다)마다, 그 스택 프로필의 개인 덮어쓰기 `.agent-flow/profiles/<프로필>.local.yaml`에서 `execution.reviewers`와 `review.max_parallel`만 바꾼다. 여러 스택이 같은 프로필이면 그 파일은 한 번 쓴다. 나머지 바이트와 주석은 남긴다. 기준 코드는 고정한 스택들이 같은 `execution` 절로 해석되지 않으면 run을 만들지 않으므로(`af:crates/af-cli/src/start.rs`의 `run_sections_agree`, `stack_conflict`), 한 스택만 바꾸면 다음 `af start`가 막힌다. 그래서 먼저 모든 파일의 새 바이트를 만들고, 그것으로 스택마다 프로필을 다시 해석해 (1) 쓴 값이 해석 결과에 보이는지(그 스택의 `<프로필>@<스택>.local.yaml`이 같은 키를 덮지 않는지), (2) 모든 스택의 `execution` 절과 `review.max_parallel`이 같은지 본다. 둘 다 맞을 때만 파일마다 원자적 rename으로 쓴다. 파일 사이에서 끊기면 다음 `af start`는 `stack_conflict`로 아무것도 만들지 않고, 같은 `review set`을 다시 부르면 맞춰진다. 단, `--max-parallel`만 바꾼 호출이 끊기면 `execution` 절이 스택마다 그대로라 `run_sections_agree`(`RUN_SECTIONS = ["branching", "pr", "execution"]`, `af:crates/af-cli/src/start.rs:1877`)가 막지 않는다. 그때 다음 `af start`는 run을 만들고 첫 스택 프로필의 `review.max_parallel`을 고정한다(§4.5). 능력 보조라 판정과 원장에는 영향이 없고, 같은 `review set`을 다시 부르면 맞춰진다. `af start --profile <id>`는 팀 선언이 `allow_override`에 `explicit`을 둘 때 그 스택을 선택에 더하거나 같은 id의 스택을 바꾸고, 팀 선언이 없고 `AGENT_FLOW_PROFILE`도 없으면 그 스택 하나만 고른다(`start.rs`의 `declared_selection`). 그래서 `--profile`로 시작한 run은 `review set`이 쓰지 않은 프로필을 고정할 수 있고, 그 run의 리뷰어는 그 프로필의 지금 덮어쓰기를 따른다. `review set`은 `--profile`을 받지 않는다. `--slot`이 하나도 없음, 실행기가 없는 프로바이더, 같은 프로바이더 두 번, 1보다 작거나 슬롯 수보다 큰 `--max-parallel`, (1) 또는 (2)가 틀림은 2로 거부하고 아무것도 쓰지 않는다. 범위 안에서 부르면 2(`forbidden_in_leaf`·`forbidden_role`, §5.3). 원장과 제어 원장에는 쓰지 않는다. 리뷰어 설정의 범위는 프로젝트다(워크플로별 리뷰어는 없다). `af start`는 리뷰어 플래그를 받지 않는다(§3.4 그대로).
- `gc`: `desired`가 `aborted`나 `done`이고 조정이 수렴한(`cleanup.pending`이 빈) run만. 아니면 2. 지금 코드의 워크트리 정리 경로를 부른다.

#### 16.3.1 계정별 병렬 리뷰 (`afdesk/9`, #955)

프로젝트 소유자가 `af review set --policy-stdin`으로 JSON 한 건을 보낸다. `af review show --json`은 같은 정책과 `revision`을 돌려준다. `af`가 §16.3의 프로필 선택·권한 검사·덮어쓰기를 맡는다. Desk와 각 화면은 정책을 따로 저장하거나 판정하지 않는다. `afdesk/9`에서는 다음 규칙이 §4.5와 §16.3의 기존 슬롯 수 제한과 설정 방식보다 우선한다. §15.2의 독립 승인 하한과 그 하한을 바꿀 권한은 그대로다.

- **저장.** 입력은 `{revision, parallel, max_rounds, slots}`다. `max_rounds`는 1~3의 정수이며 기존 설정에 없으면 3이다. `slots`는 비어 있을 수 없다. 각 원소는 `{id, primary, backups}`이고 각 후보는 `{provider, account_id, model, effort}`다. `account_id`는 소유자 계정의 참조일 뿐이다. 인증 자료는 저장하거나 내보내지 않는다. `af`는 소유자에게 허용된 실행기에서 조회한 지원 조합만 받는다. 중복 슬롯 ID, 중복 주 후보, 같은 슬롯에 반복된 후보, 권한 밖 계정, 지원하지 않는 조합은 쓰기 전에 거부한다. 같은 제공자의 다른 조합은 허용한다.
- **충돌.** `af`가 쓰기 잠금 안에서 읽은 정책 판이 `revision`과 다르면 2(`review_revision_conflict`)로 끝낸다. 클라이언트는 새 판을 조회하며 이전 입력을 자동으로 덮어쓰지 않는다. §16.3의 모든 스택에 대해 저장 결과를 먼저 해석한다. 새 값이 가려지거나 스택별 정책이 다르면 2(`stack_conflict`), 확장 설정이 있는데 `afdesk/6` 형식으로 쓰면 2(`review_policy_required`)다. 이 세 경우에는 어떤 파일도 쓰지 않는다. 파일 사이에서 쓰기가 끊겨 스택별 정책이 달라지면 `af start`도 2(`stack_conflict`)로 거부한다. `show`는 스택별 현재 값과 전체의 `revision`을 반환한다. 소유자는 이 판으로 전체 정책을 다시 저장한다.
- **실행.** 소유자가 사용할 수 있는 구독이 하나 이상이면 병렬 여부를 선택할 수 있다. 끄면 순차 실행한다. 켜면 `review.max_parallel`은 슬롯 수와 실행기 상한 중 작은 값이다. 슬롯이 하나면 1이다. `af start`가 정책 판과 후보 순서를 고정한다. 각 라운드에서 같은 `sha`와 `tree_hash`로 슬롯마다 독립된 입력과 작업 공간을 만든다. 작업 공간·결과·비용은 제공자 이름이 아니라 run, 라운드, 슬롯 ID, 시도 ID로 구분한다. 같은 제공자로 여러 번 검토해도 독립 승인 하나다.
- **한도.** 시작 직전과 결과 채택 직전에 소유권·인증·이용권과 해당 계정·모델에 적용되는 한도를 확인한다. 5시간·주간·모델별 제한 중 하나라도 남으면 그 조합은 쓸 수 없다. 가장 이른 초기화 시각은 다시 조회할 시각이지 사용 가능하다는 증거가 아니다. 응답이 없거나 시각이 불명확하면 확인할 때까지 보류한다. 사용량 정보가 없는 제공자를 소진으로 추측하지 않는다. 해지 예약은 이용권이 유효한 동안만 허용한다. 만료·즉시 철회·계정 삭제·인증 상실이 확인되면 해당 시도를 무효화한다. 재인증해도 이전 시도의 응답은 받지 않는다.
- **대체.** 소진이나 이용권 상실로 검토를 못 하면 해당 슬롯의 `backups`에서 소유자가 미리 지정한 순서대로 새 시도를 연다. 새 후보도 같은 허용 목록과 실행 조건을 통과해야 한다. 같은 라운드에서 이미 쓴 조합을 재사용하지 않는다. 제한 회피를 위한 자동 계정 순환, 임의의 모델 변경, 과금 방식 변경은 금지한다. 대체 후보가 없으면 사유와 확인된 다음 조회 시각을 표시하고 보류한다. 일시 장애·시간 초과·인증 상태 불명은 소진으로 처리하지 않는다. 대체 시도는 라운드를 새로 열지 않는다.
- **채택.** 각 슬롯에서 최신 유효 시도의 결과만 채택한다. 늦은 응답, 실패, `unavailable`을 앞선 승인으로 메우지 않는다. 모든 슬롯의 검토가 끝나야 지적을 출처별로 묶고 §15.2의 정족수를 판정한다. `CHANGES`를 대체 요청으로 지우지 않는다. 수정 뒤에는 새 커밋에서 전원을 다시 검토한다. 자동 재리뷰도 횟수에 넣는다. 재시작·중복 전달은 이미 쓴 라운드와 시도 기록을 지우지 않는다. 마지막 라운드에서 합의하지 못하면 `NeedsHuman`으로 전환한다. 미완료·미수렴·정족수 미달·대상 변경 중 하나라도 있으면 자동 병합하지 않는다.

§28의 `af.parallel_review`는 실제 kit와 실행기가 이 계약을 이행하고 저장→재시작→실행→판정 경로를 검증한 뒤에만 연다. 구버전 kit에는 저장 성공을 표시하지 않는다.

### 16.4 `af status --all` (M1)

```
af status --all --board
af status --all --watch --events
```

`--board`: `{"schema":"af-board/1","projects":[{"id","path","kit":{…§25.4…},"board":{…§3.7과 §19의 객체…}}],"global":{"hold":null|{"gen","mode","drained"},"roles":[…]},"state_root":"…","self":{…}}`. 등록된 저장소 전부다. 현재 디렉터리와 무관하게 **어디서 부르든 같은 출력**이다(P7). `--watch --events`: 등록된 모든 저장소의 줄을 한 줄기로 내고 줄마다 `project` 필드를 더한다. 끝나는 조건은 지금의 watch와 같다. 프로젝트 목록이 바뀌면(등록, 해제) 한 줄을 내고 감시 대상을 바꾼다.

### 16.5 `af scope exec`의 역할 (M2)

```
af scope exec --role pm|orchestrator --project <id> -- <argv…>
af scope exec --run <run> --role task --task <task> --attempt <n> -- <argv…>     # af 내부(run-tasks)
af run-tasks --run <run> …                                                       # 워커 잎 밖에서만 (§18.2)
```

§18.

### 16.6 `af cancel --task` (넓힌다, M2), `af merge` (M2)

```
af cancel --task <task> [--run <run>]
af merge --run <run> --expect <sha>          # 사람만
af merge --run <run> --observed
```

- `cancel --task`: run lock 아래에서 지금처럼 `attempt.cancelled`를 적고 놓는다 → 그 task의 잎(§18.2)을 끝내고 빈 것을 확인한다 → 출력의 `stopped`는 **잎이 빈 것을 확인했을 때만** `true`다. 못 비웠으면 `false`이고 종료 코드 4. 4543c89의 본체는 `managed.rs:2520` 부근의 `cancel_branches`와 `cancel`(`main`에서는 `stopped:false`를 내는 줄이 `:2557`, `:2587`)이다.
- `merge --expect`: `--expect`가 `run.done`의 sha와 다르면 바로 2(`sha_mismatch`). 같으면 **병합 요청 자체에 기대 sha를 실어 보낸다**: `gh pr merge <번호> --match-head-commit <sha>`(GitHub가 head가 그 값일 때만 병합한다. 조회와 병합 사이에 head가 움직여도 병합되지 않는다). 따로 head를 읽어 비교한 뒤 병합하지 않는다. `gh`가 거절하면 2(`sha_mismatch`)이고 아무것도 적지 않는다. 성공하면 PR이 **병합됐고 병합된 head가 그 sha인 것을 다시 읽어 확인한 뒤에만** `pr.merged{observed:false}`를 적는다. 확인을 못 했으면 4이고, 다음 `--observed`가 적는다.
- `merge --observed`: 병합하지 않는다. PR이 병합됐고 병합된 head가 `run.done`의 sha일 때만 `pr.merged{observed:true}`를 적는다.

### 16.7 동시 실행 상한 (M2)

프로젝트마다의 `max_live_runs`. 원본은 전체 제어 원장의 가장 최근 `project.config{id, max_live_runs}`이고 `af project set`이 적는다(사람만). **없으면 2**다(DESIGN §0.5 UD5(b)). `0`은 상한 없음이다. 이 값은 능력 보조(DESIGN §3.6의 B)이므로 안전의 코드 경로는 읽지 않는다. 읽는 곳은 아래 한 곳이다.

`af start`는 **`--request-id`가 있든 없든** §3.4의 7단계에서 그 저장소의 살아 있는 run 가운데 `waiting.kind`(§19)가 `human`·`provider_backoff`·`ci`가 **아닌** 것을 세어, 상한 이상이면 journal을 되돌리고 2(`at_capacity`)로 끝난다. `start.requested`가 있으면 남는다(카드는 `QUEUED`).

### 16.8 더하는 거부 코드

| 코드 | 어디서 | 종료 코드 | 호스트의 처리 |
|---|---|---|---|
| `hold_unfulfilled` | `hold --clear` | 2 | "취소가 끝나지 않은 run이 있다"(또는 "보류의 준비가 끝나지 않았다")를 보인다 |
| `forbidden_role` | 역할 잎 안의 호출(§5.3의 pin 쓰기 동사(M0), §18.1의 동사 제한(M2) — 기본 정의는 **§11**) | 2 | 도구 오류로 돌려준다 |
| `needs_human` | PM 잎에서 취소된 origin의 `start` | 2 | INBOX에 올린다 |
| `at_capacity` | `start` | 2 | 건너뜀. 대기열 루프가 다시 본다 |
| `attempt_cancelled` | task 게이트 | 2 | 건너뜀 |
| `sha_mismatch` | `merge` | 2 | 화면에 알림 |
| `review_revision_conflict` | `review set --policy-stdin` | 2 | 최신 설정을 다시 읽고 덮어쓰지 않는다 |
| `review_policy_required` | 확장 정책에 `afdesk/6` 형식의 `review set` 요청 | 2 | 확장 정책을 지원하는 실행기가 필요하다고 알린다 |
| `stack_conflict` | `review set`, `start` | 2 | 값이 다른 스택을 표시하고 전체 정책을 다시 저장하도록 안내한다 |

## 17. 보류의 조정 (M1, M3)

- `desired == held`이고 `mode == "pause"`: §6.1 `paused`와 같은 동작(끝 상태가 아닌 run의 규칙 아래에서). 보류가 풀리면 그 run은 다시 `live`다. 원장에 쓰는 것은 아래의 task 취소뿐이다.
- `mode == "cancel"`: **이행 의무.** 조정은 그 범위의 **끝나지 않은 run 전부**(`live`만이 아니라 `paused`, `held`도)에 표지를 공개한다(`cause: "hold"`). 일시정지된 run을 빼면 보류가 풀린 뒤 재개로 되살아난다(모델 6의 `obligation_covers_paused`). 그 뒤는 보통의 취소다(§6.2). 이 의무는 보류 명령이 죽어도, 누가 조정을 하든 같다. `--clear`는 의무가 남아 있으면 거절된다(§16.2). 그래서 취소 보류는 일시정지처럼 풀려 되살아나지 않는다(모델 6의 H4).
- **task가 도는 run**(M2). 일시정지든 보류든, task 잎을 끝내기 **전에** run lock 아래에서 그 task의 진행 중인 attempt마다 `attempt.cancelled`를 적는다(`af cancel --task`와 같은 레코드). 기록 없이 끝내면 기준 코드가 신호로 죽은 가지를 실패(`branch_failed`)나 `managed_unknown`으로 수집해 attempt를 소모하거나 run을 "중단만 가능"으로 만든다(`af:af-cli/src/managed.rs`의 수집부, `af:af-core/src/recovery.rs`). 취소로 적힌 가지는 재개 뒤 `run-tasks`가 다시 예약한다(모델 7의 T4).
- 역할 범위(§18.1): 보류가 미치는 프로젝트의 역할 범위를 끝낸다. 전체 보류면 Orchestrator의 범위도 끝낸다.
- **게이트.** 실행 게이트(§5.1의 2단계), 역할 게이트(§18.1), `af start`의 2·7단계는 저장소 제어 원장과 전체 제어 원장을 모두 읽는다. 전체 제어 원장은 lock 없이 읽는다(rename으로 바뀌므로 읽기는 언제나 완전한 파일을 본다). 어느 상태 뿌리의 것을 읽는지는 §25.1이 정한다(그 저장소가 기억한 뿌리).
- **전체 보류의 감시자**(M3). 전체 보류의 의무는 저장소 하나의 sweep으로는 끝나지 않는다(sweep은 자기 저장소만 돈다). 그래서 전체 `hold.set`에 풀리지 않은 의무(표지 없는 끝나지 않은 run, 살아 있는 역할 범위, 없는 `hold.drained`)가 있으면, **등록된 어느 저장소에서든 범위 밖에서 불린 lock을 잡는 동사 하나**, `af reconcile --all`, 데스크톱의 주기 호출이 전체 보류의 감시자를 뗀다(유효한 것이 없으면. 유효성은 §6.6과 같고 lock 파일은 `<state>/hold-guard.lock`이다). 그 감시자는 2초마다: 등록된 저장소를 차례로 돌며(저장소마다 10초까지) 의무를 이행하고, drain(§16.2의 3)을 하고, 다 됐으면 끝난다. 120초가 지나면 OS 타이머(`af reconcile --all --rearm`)를 걸고 끝난다. 저장소 하나가 막혀 있어도 다른 저장소의 run은 한 바퀴 안에 표지를 받는다(모델 6의 `global_guard`).
- **직렬화의 보증**(모델 6의 H1, H4b): 저장소 보류는 `hold.set`의 기록이 직렬화의 점이다(§16.2의 1). 전체 보류는 `hold.drained`가 그 점이다: drain 뒤에는 새 run이 생기지 않는다. drain 전에 최종 확인을 지난 `af start`는 run을 만들 수 있고, 그 run은 조정이 `held`(또는 취소 의무)로 다룬다. 취소 보류는 `hold.drained` 없이는 풀리지 않으므로, 풀린 뒤에 그 보류가 취소했어야 할 run이 생기지 않는다.

## 18. 역할 범위, task 잎, control 잎, 깨우기의 출처 (M2)

### 18.1 역할 범위

- cgroup `<뿌리>/role-<pm|orchestrator>-<project id|global>/`. 잎은 `session-<n>` 하나다. 영수증은 `<state>/scopes/role-…/session-<n>.json`. `<뿌리>`와 `<state>`는 그 프로젝트가 기억한 상태 뿌리의 것이다(§25.1). `global`은 호출자가 해석한 상태 뿌리의 것이다.
- **역할 게이트.** 제어 원장 lock(5초) 아래에서(**프로젝트의 역할이면 그 저장소의 제어 원장 lock, `global`이면 전체 제어 원장 lock**): 그 프로젝트(와 전체)에 보류가 없다(아니면 `on_hold`). 구성원이 있는 잎이 없다(감독자가 죽은 잎은 끝내고 계속. 아니면 `already_running`). 그 뒤는 §5.1의 5–7단계와 같다(쓰기 차단 포함 — M0–M2의 Landlock은 cgroup2 쓰기 차단만 걸며, pin 입력의 직접 파일 쓰기 차단은 `role-pm`의 `control.jsonl`과 `*-staging.*`의 동일 디렉터리 충돌 해소(`staging/` 분리)를 포함해 **M7 `G7` / `DC-1b`**에서 다룬다).
- **수명.** 역할 세션에는 원장이 없다. 중단은 "범위를 끝낸다" 하나다(`af scope end --role pm --project <id>`, 사람만). 일시정지와 재개는 없다. 다시 띄우는 것은 호스트다.
- **조정과 보이기.** 감독자가 죽은 역할 범위와, 보류가 미치는 역할 범위는 조정이 끝낸다. **이것도 §6.6의 주체들이 한다**: 범위 밖의 sweep은 자기 저장소의 역할 범위를, `af reconcile --all`과 데스크톱의 주기 호출은 등록된 모든 프로젝트와 `global`의 역할 범위를 본다. 남은 것은 `af doctor --all`의 `pending_cleanup`에 `{"role":"pm","project":"…"}`로, `af-board/1`의 `roles[]`에 나온다.
- **호출자 유도**(§5.3에 더한다). 자기 cgroup이 `role-pm-*` 아래면 부를 수 있는 동사는 `status`, `start`뿐이다. `role-orchestrator-*` 아래면 `status`뿐이다. 그 밖은 2(`forbidden_role`)다(pin 쓰기 동사 14종은 M0 `DC-1a`의 §5.3 게이트가 이미 `forbidden_role`로 거부한다). `role-pm-*` 아래의 `af start --origin X`는 X의 가장 최근 요청이 취소된 것이면(묘비, 또는 그 run이 `aborted`) 2(`needs_human`). 환경 변수로는 이 제한이 풀리지 않는다. 역할 범위 안의 af는 sweep을 하지 않는다(§5.3).
- **이 제한의 범위.** af가 막는 것은 **역할 범위 안에서 직접 부른 af**다. PM이 도구(`start_session`)로 낸 시작은 서버(범위 밖)가 af를 부르므로 이 제한에 걸리지 않는다. 그 길의 "취소된 것을 되살리지 않는다"와 "사용자 턴에서만"은 호스트의 깨우기 출처 검사(§18.4)가 맡는다. 두 겹이 아니라 길마다 한 겹씩이다.
- **비-Linux 등급 C·D 호스트의 역할 범위 (`C-3`, `ADR-0002`).** cgroups v2가 없는 비-Linux 등급 C·D 호스트(macOS 등)에서는 Orchestrator·PM 역할 세션이 호스트 출처·origin 격리(§18.4) 아래에서 실행한다. Linux cgroups v2 역할 범위와 `claude | codex` 코딩 워커 스코프(§3.4, §14, §21)는 변경하지 않는다. macOS 등 cgroup 없는 호스트의 종료 보장은 같은 프로세스 그룹(pgroup)까지이며, 보안 경계는 정책(읽기 전용 + afScope)이다.

### 18.2 task 잎과 `af run-tasks`

- managed task의 워커(`af:af-cli/src/managed.rs`의 `launch`와 실행부. 4543c89의 `:477`, `:850`)는 그 run의 범위 아래 잎 `task-<task>-<attempt>`에서 뜬다. 승인 순서는 §5.1의 5–7단계다.
- **`af run-tasks`는 워커 잎 밖에서만 돈다.** 범위 밖에서 불리면 §5.2대로 `control-<pid>` 잎에 들어간 뒤 task마다의 감독자(`run-tasks --task`)를 띄우고, 각 감독자가 task 워커를 task 잎에 넣는다. **워커 잎 안에서 불리면 2(`forbidden_in_leaf`)**이고 표준 오류에 "범위 밖에서 `afx run-tasks --run <run>`을 부르라(데스크톱이면 진행 루프가 부른다)"를 낸다. 잎 안의 af는 잎을 만들 수 없어 task 워커가 워커 잎의 구성원이 되고, 그러면 `af cancel --task`가 그 task만 끝낼 수도, 빈 것을 확인할 수도 없다(모델 7의 `runtasks_outside`).
- 부르는 주체는 둘이고 같은 명령이다: 사람이 터미널에서, 데스크톱의 진행 루프가(`M2.md` C19). `waiting.kind == "controller"`가 그 차례를 알린다(§19).
- **데스크톱 진행 루프 (ADR-0039, 구현 전).** 공장 루프(§7.7)와 다른 호스트 루프다. 대상은 board의 `worker.path`가 `managed`인 run뿐이다(§19). `M2.md` C19보다 좁다. 붙인 run까지 넓히려면 이 절을 먼저 고친다. pass마다 새로 읽은 board에서 `waiting.kind == "controller"`인 run의 `waiting.argv`가 `run-tasks --run <id> --provider <p> [--task <t>]` 또는 `continue --run <id>`와 정확히 같은 모양일 때만 §7.1 호출기로 `human: false`로 부른다. `<id>`와 `<p>`는 그 board 행의 `run`, `worker.provider`와 같아야 한다. `--approve`나 다른 인자가 있으면 0회다. argv를 스스로 만들거나 고치지 않는다. §53.3의 5번에 걸리는 run은 0회다. `usd_expected`가 거짓인 프로바이더의 `run-tasks`는 그 run의 `request_id`로 된 예약(§53.6)이 있을 때만 부른다. 예약은 확인만 하고 새로 만들지 않는다. 부르지 않는 run은 화면이 `waiting.argv`를 보이고 사람이 터미널에서 잇는다. `boot-hold`, `estop`, 코어 보류, 프로젝트 `kill switch`에서는 0회다. 같은 run에는 동시에 하나만 부른다. 공장 루프의 닫힌 동사 다섯 종은 바뀌지 않는다.
- **task 게이트.** run lock 아래에서: `desired == live`, 그 `(task, attempt)`가 최신 예약이고 **`attempt.cancelled`가 없다**(아니면 `attempt_cancelled`), 그 task의 잎에 구성원이 없다. 기준 코드에도 취소된 attempt를 거르는 검사가 있다(`check_current`, `check_current_task`. 오류는 `unknown`). task 게이트는 그보다 **앞**에서, 잎을 만들기 전에 본다.
- 취소된 attempt의 잎에 구성원이 남아 있으면 조정이 끝낸다(§6.1 `live`의 (b)에 더한다). `af cancel --task`가 기록 뒤에 죽는 경우를 위한 것이다(모델 7의 T2).
- 일시정지·보류와 task: §17.

### 18.3 control 잎

**6.1판에서 M0로 옮겼다. 정의는 §5.2다.**

### 18.4 역할을 깨우는 길과 출처 (M2, 호스트)

PM과 Orchestrator의 턴을 시작시키는 호스트 함수는 **하나**다(`server-rs/crates/af-desk-server/src/orchestration/role_wake.rs:221`의 `wake_role`. 아래에서는 `wakeRole`로 적는다). 사건마다 출처를 붙인다.

| `provenance` / 도구 | 사건 / 동작 | 그 턴에서 허용되는가 |
|---|---|---|
| `user` (`start_session`) | 사용자가 그 역할에게 보낸 메시지 | 된다(사용자 메시지 하나에 턴 셋까지. 숫자는 B) |
| `propose_code` | PM이 리더 저장소 루트에서 영구 읽기 전용(`readOnly: true`, 런타임 자율 수준 상향 불가) `session_unscoped` 코드 제안 세션을 시작한다(원장·워크트리·카드 미생성, `af` 호출 0, `af` 워크트리 경로는 `af_worktree_forbidden`) | `user` 출처에서만 된다(사용자 메시지 하나에 턴 셋까지; `ledger` 등 비사용자 턴은 `needs_human`) |
| `ledger` | 투영에서 본 카드 상태의 전이, 역할 앞으로 온 질문 | 안 된다(`needs_human`) |
| `schedule`, `external` | (M7) 예약, 이슈·Slack | 안 된다 |

- "사용자 턴인가"의 검사(`M2.md` C16, `M3.md` C21)는 **이 값 하나만** 본다. 다른 경로로 역할 세션에 입력을 넣는 코드를 두지 않는다(lint).
- **홈 직접 사용자 전달 경로 (`ADR-0005` `DC4`).** 홈에서 사용자가 특정 프로젝트에 직접 맡긴 원문은, 서버가 대상 프로젝트와 요청 ID를 결속한 경우 해당 프로젝트 화면의 직접 사용자 메시지와 같은 `wakeRole` 경로(`provenance: user`)로 전달하며 원래 대화 위치를 보존한다. 기존 `message_pm`의 `noSpawn`, 공유 턴 상한 3, 취소된 origin 보호, 비사용자 출처 제한(`ledger`/`schedule`/`external`)은 유지한다.
- 중복 제거의 열쇠는 `(project, origin, card_state)`다(같은 전이로 두 번 깨우지 않는다).
- **전이를 받는 대화.** 카드에 부모 대화(§54)가 있으면 그 대화만 깨운다. 부모 대화가 보관됐으면 아무 대화도 깨우지 않고, 다른 PM 대화로 돌리지도 않는다. 부모가 없는 카드는 그 프로젝트의 활성 PM 대화를 깨운다. 짧은 시간에 모인 전이를 한 번에 알릴 때도 받는 대화가 다르면 나눠서 보낸다. 표지 `sessions.pm_work_tasks`가 꺼져 있으면 모든 카드를 부모가 없는 것으로 본다.
- **PM을 깨우는 작업 변화(`#4835`).** §54 작업은 `completion`과 무관하게 아래 규칙을 쓴다. 비개발 작업(`human_choice`, `human_approval`)에는 구현했다(`#4995`). 개발 작업(`checks`)은 아직 기존 알림을 쓰고, 재시작 뒤의 누락과 상한을 맞추는 일은 `#5112`가 한다. 서버가 상태 변화를 보고 깨우며, 확인하려고 모델을 부르지 않는다.
  - **깨운다.** `failed`(사용자가 취소하거나 철회한 것은 뺀다), 사용자나 비상 정지가 멈춘 것이 아닌 `paused`, `needs_review` 가운데 `no_result`·`provider_mcp_unsupported`·`start_unknown`, 한 계획의 모든 작업이 `done`이나 `failed`가 됨. `checks`의 기존 네 가지(사람 대기, 충돌, 막힘, 병합 대기)도 그대로다.
  - **깨우지 않는다.** 시작, 진행 문구, 할 일, 하위 작업의 변화, 사용자에게 낸 요청, 보관된 부모 대화의 변화.
  - **한 번만.** 열쇠는 `(작업, attempt, status, reason)`이고 계획의 끝은 `(계획, 끝남)`이다. 30초 안의 변화는 한 번에 보낸다.
  - **상한.** 부모 대화마다 마지막 사용자 메시지 뒤로 6번이다. 실패한 시작도 센다. 턴이 시작되기 전의 일시적인 거절(`previous_cli_unverified`, `db_error` 등)은 세지 않고, 실패로 적지 않고, 다음 주기에 다시 시도한다. 상한을 넘으면 깨우지 않고 `PM 대화` 줄에 바뀐 수만 보인다(바뀐 수 표시는 `#5112`, 구현 전).
  - **실패는 한 번.** 깨운 턴이 실패했고 남은 변화가 실패뿐이면 다시 깨우지 않는다. 여기서는 멈춤, `needs_review`, 실패한 작업이 있는 계획의 끝도 실패로 본다. 사용자가 말하거나 그 뒤의 다른 턴이 완료되면 풀린다. 실패한 작업 없이 끝난 계획은 위의 상한까지 깨운다.
  - **전달.** 턴이 실제로 시작된 뒤에만 PM에게 알린 것으로 적는다. 시작 직전에 정지와 보관을 다시 확인한다.
  - **재시작.** PM의 턴이 끊겼으면 이어 하기(§30.9)가 먼저다. 바뀐 작업은 그 턴의 안내에 함께 싣고 따로 깨우지 않는다. `이어 하기` 단추만 남은 대화는 깨우기로 대신 시작하지 않는다. 자동으로 이어 할 작업의 중단은 깨우는 변화가 아니다. 끊긴 PM 턴이 없으면 부모 대화의 마지막 턴이 시작된 뒤 바뀐 작업을 모아서 한 번 깨운다. `checks` 작업은 아직 재시작 뒤 첫 관찰을 기준값으로만 쓴다(`#5112`).
- 구독 목록, 필터, 라우팅 같은 일반 기계는 만들지 않는다(M7, DESIGN §0.8).
- **공장 루프와의 경계(§7.7, H3).** §7.7 공장 루프의 GitHub 이슈 접수·시작은 `wakeRole` 경로를 쓰지 않으며 PM이나 Orchestrator 역할 세션을 깨우지 않는다. 역할 세션에 대한 `schedule`·`external` 금지 규칙은 변하지 않는다.
- **`afdesk_pm` 5-도구 루프백 MCP 계약 (`M2`/`M3`, `HD-3 (가)`, 2026-12-09).**
  - 프로젝트 PM 세션의 루프백 MCP 서버(`afdesk_pm`)는 `M2` C16 상위 호환 5개 도구(`get_project_status`, `start_session`, `message_session`, `plan_slices`, `read_worker_digest`)만 노출한다. 기존 외부 터미널 `stdio` 브리지 `af-leader-mcp`(`ADR-0030`)는 2026-12-09 소유자 승인(`HD-3 (가)`)에 따라 선제 Unship(삭제)하며, 본 `afdesk_pm` 계약과 후속 서버 구현으로 대체한다. 1단계에서 `C-2` `af` 코딩 워커 프로바이더(`--provider claude | codex`)는 변경하지 않는다(`HD-2 (나)`는 `agentFlow` `afdesk/7` 이후 2단계 범위).
  - 단계 ④의 `plan_slices`는 각 슬라이스의 작업 지시 `task`를 필수로 받는다. 앞뒤 공백을 제거한 값은 1~8,000바이트다. `af start`의 위치 인자로 전달할 수 있도록 첫 글자 `-`와 NUL 문자를 거절한다. 호스트는 이 값을 계획 본문에 저장하고 `plan_sha`에 포함한다. 승인 카드는 이 값을 표시하고, 호스트는 승인 뒤 같은 값을 `af start`의 작업 인자로 전달한다.
  - **계획을 결정하는 사람.** 계획의 수정·승인·거절·다시 시도는 데스크톱 소유자, SSH attach, 표준 휴대폰(`mobile:standard`)이 한다. 휴대폰의 `allowed_project_ids`가 비어 있지 않으면 그 안의 프로젝트만 결정할 수 있고, 밖이면 없는 프로젝트와 똑같이 `404 project_not_found`다. `mobile:readonly`는 `403 forbidden`이다. 봇, 역할 세션과 그 밖의 호출자는 `403 owner_required`다. 휴대폰에 생체 확인을 요구하지 않는다. `plan_sha` 대조, 한 번만 쓰는 승인, 호스트 모드 검사는 호출자와 관계없이 같다. 수정(`PATCH`)에서 `effort`를 보내지 않은 조각은 같은 `ref`·`provider`·`model`의 지금 값을 그대로 둔다. `null`은 값을 지운다.
  - **작업 흐름 고르기 (#2874, 2026-12-23).** `start_session`은 `composition`을 선택으로 받는다. 값은 `GET /api/af/compositions`가 주는 `selector`이고, 내장 흐름과 사용자가 만든 흐름을 똑같이 다룬다. 값이 없으면 지금과 같은 인자로 시작한다.
    - 호스트는 슬라이스를 만들기 전에 그 프로젝트의 목록과 같은 검사로 확인한다. 없으면 `composition_not_found`, 쓸 수 없으면 `composition_invalid`, 관리형 시작에서만 되는 흐름이면 `composition_needs_managed`이고 쓰기 0, 시작 0이다.
    - 고를 수 있는 목록은 `get_project_status`에 `filter: "workflow"`를 주어 읽는다. 도구 수 5개는 그대로다. 다른 조회의 결과는 바뀌지 않는다.
    - `plan_slices`가 받은 흐름은 `{selector, label, disposition, sha256}`으로 계획 본문에 저장하고 `plan_sha`에 포함한다. 승인 카드는 이 값을 표시한다. 승인할 때와 시작 직전에 파일의 `sha256`이 다르면 `composition_changed`이고 시작 0이다.
    - 흐름이 든 계획은 승인 요청에 `compositionsShown: true`가 없으면 `composition_not_shown`이고 승인되지 않는다. 앱은 승인 카드에 그 계획의 흐름을 보여 줄 때만 이 값을 보낸다. 흐름이 없는 계획의 승인 요청은 전과 같다.
    - 흐름은 조각마다 고른다. 고르지 않은 조각은 계획 본문에 `composition`이 없고 `plan_sha`가 전과 같다. 이때는 프로젝트의 기본 흐름(`team.yaml`의 `composition`)으로 시작한다. 기본 흐름도 없으면 계획을 낼 때와 수정할 때 `composition_required`(`400`)로 거절하고 쓰기 0이다. 메시지에 고를 수 있는 `selector`를 적는다. 서버가 대신 고르지 않는다(#5041). 승인이 `409 composition_changed`면 계획은 승인되지 않고 남는다. 수정(`PATCH`)에서 `composition`을 보내지 않은 조각은 지금 값을 그대로 두고, `null`은 값을 지우고, `selector`는 지금 파일 내용으로 다시 묶는다. 다시 시도도 시작하기 전에 같은 `sha256`을 확인한다. 흐름을 고르지 않은 조각도 승인, 다시 시도, 시작 직전에 프로젝트의 기본 흐름을 같은 검사로 확인한다.
    - **거절과 검사 실패를 가른다(#5041).** `composition_`으로 시작하는 코드는 흐름을 확인한 뒤의 분명한 거절이다. 검사를 끝내지 못한 경우(`af decl check`의 10초 시간 초과나 실행 실패, 흐름 파일이나 목록 읽기 실패)는 거절이 아니라 `workflow_check_unavailable`이다. 계획을 낼 때는 쓰기 0이다. 승인·수정·다시 시도는 `503`이고 계획과 작업은 그대로다. 승인 뒤 시작 직전이면 작업을 닫지 않고 `approved`로 둔다. 호스트는 다음 차례에 다시 확인한다.
    - **팀 흐름 고정(`.agent-flow/team.yaml`의 `composition`, #2874).** `GET /api/af/compositions`와 `GET /api/af/compositions/:id`는 기존 필드를 유지한 채 최상위 `pinnedComposition`(`null` 또는 `{kind: "id" | "path" | "invalid", label, routable, reason, source, ...}`)과 항목별 `pinned`, `selectable`, 충돌 시 `blockedReason` 및 `teamPinConflict`(`code: "composition_conflicts_team_pin"`)를 더한다. PM의 `get_project_status(filter: "workflow")`는 고정된 내장 흐름을 `(pinned)`로 표시하고, 핀과 어긋나는 흐름·`path` 핀·손상되거나 심볼릭 링크인 `team.yaml`을 `blocked_by_team_pin` 상태와 까닭으로 표시한다. `id` 핀이 opt-in 흐름(`parallel@1`, `orchestrate@1`, `doc-stage1@1`)이거나 저장소에 없는 판이면 `routable: false`이고 `composition`을 생략한 시작은 거절한다(명시 `doc-stage1`만 핀과 같으면 허용). `start_session`·`plan_slices`·`revise_batch`·`dispatch_slice`는 슬라이스 생성·슬롯 예약 전에 `composition_conflicts_team_pin`(`409 Conflict`)으로 거절하며, 수정 시 기존 명시 `composition`도 현재 핀으로 다시 검사한다. 승인 뒤 `pm_work`와 `queue_start`에서 `composition_`으로 시작하는 거절이 나면 모두 `composition_changed`와 똑같이 `refuse_pm_slice_start`로 조각을 닫고 대기 요청을 해제한다. `workflow_check_unavailable`은 여기에 들지 않는다.
  - **작업 세션(`#2631`, `#4710`, §54, 표지 `sessions.pm_work_tasks`).** 표지는 정상 설정 파일·새 설치의 부재 시 기본 켜짐이다(명시 `false`·손상·읽기 실패·`data_dir` 부재 시 꺼짐). 표지가 켜져 있으면 `plan_slices`의 항목은 `kind`, `title`, `completion`, `dependsOn`을 더 받는다. 검사 명령이 없는 항목은 부모 대화에 묶인 작업 세션으로 실행하고 사람만 완료로 만든다. 앞 작업과 자리를 기다리는 `approved`는 닫지 않고 남긴다. `composition_changed`일 때는 예외(§54.2). 도구 수(5), 계획의 사람 승인, `plan_sha` 결속은 바뀌지 않는다. 표지가 꺼져 있으면 이 절의 나머지 규칙 그대로다.
  - **같은 계획의 선택 결과와 개발 작업(`#4833`, 구현 전 설계).** 개발 작업(`checks`)에서 `dependsOn`은 실행 순서만 정한다. 일반 작업(`human_choice`, `human_approval`)은 지금처럼 선행 결과를 받는다(§54.2). 현재 `af start` 호출은 승인된 `task`를 그대로 유지한다.
  - **정직한 4-힌트 `annotations`:** 읽기 2종(`get_project_status`, `read_worker_digest`)은 `readOnlyHint: true, destructiveHint: false, idempotentHint: true, openWorldHint: false`, 쓰기 3종(`start_session`, `message_session`, `plan_slices`)은 `readOnlyHint: false, destructiveHint: false, idempotentHint: false, openWorldHint: false`를 선언한다.
  - **단일 봉투 및 이중 응답:** 모든 도구 응답은 `{schema, ok, error, data}` 단일 봉투를 사용하며 `structuredContent`와 `content[0].text`를 함께 반환한다.
  - **Class A 호스트 브리지 7대 가드:** (1) `127.0.0.1` 루프백 전용 + 턴별 Bearer 토큰 상수 시간 대조·`Host` 검증·`Origin` 거절, (2) `accept()` 동시 연결 세마포어 상한 `>= 32` 및 요청 본문·읽기 기한 제한, (3) `provenance == user`와 `user_turn_id` 결속(단계 ③ `K=1` 단일 슬라이스 즉시 슬롯; 비사용자 턴 및 `message_pm` 연쇄 시작 차단), (4) 단계 ④(`K >= 2`) `plan_slices` 보호 경로·`frozen[]`·`ACTIVE` 임대 교집합 차단 및 사람 승인 CAS(`plan_sha`) 선행, (5) `start_attempted=1` 선영속 + `estop_epoch` 재확인 및 취소된 카드/origin 재기동·메시지(`409`) 차단, (6) `af` 호출은 §7.1 단일 호출기(`cli.rs`)만 경유하며 카드 고정 `(provider, model, effort)` 임의 대체 금지, (7) 출력 `af-redact` 마스킹 후 바이트 상한 `<= 4,096 B` 강제(`read_worker_digest`는 `[에이전트 보고(미검증)]` 표식 포함).
- **다중 프로젝트 트리아지 바이트 예산 페이지네이션 (`afdesk.fleet-triage/1`, `M3`, `HD-3 (가)`, 2026-12-09).**
  - `get_all_status` / `afdesk.fleet-triage/1`은 예외 우선 순위(`conflict`/`blocked` > `needs_you` > `ready_to_merge` > `stale`/`lock_stuck`)로 정렬하고, 직렬화 페이지 크기를 바이트 예산 `<= 4,096 B`(보조 행 상한 `max_rows = 20`) 안으로 제한한다.
  - 결정론적 keyset `cursor`(필터 해시 + 정렬 키 결속; 손상·필터 불일치 커서는 거절)를 반환하며, 단일 행이 예산을 넘더라도 UTF-8 안전 절단(`truncated: true`)으로 페이지당 최소 1행 전진(forward progress)을 보장한다.
- **PM 대화 열기의 응답.** `POST /api/orchestration/projects/:id/pm`의 응답 `seq`는 PM 대화를 새로 만들었으면 0보다 크고, 이미 있던 대화를 돌려주면 0이다.
- **턴 범위 읽기 전용 조사 도구 `consult_read_only` (D22 Option A, `ADR-0041`).**
  - 기존 `afdesk_pm` 5개 도구(`get_project_status`, `start_session`, `message_session`, `plan_slices`, `read_worker_digest`)의 스키마와 동작은 바꾸지 않는다.
  - 검증된 `host_exclusive` 턴이고 Class B(`AFDESK_B_OFF` 미설정)와 `sessions.pm_auto_delegation`이 모두 열린 경우에만 선택적 6번째 PM 도구 `consult_read_only`를 노출한다. `native_exclusive` 턴이나 `AFDESK_B_OFF=1`에서는 PM 자율 위임 도구를 `0`개 노출한다.
  - 4-힌트 `annotations`는 `readOnlyHint: false, destructiveHint: false, idempotentHint: false, openWorldHint: false`로 선언한다(호스트가 일시 조사 자식을 생성하므로 읽기·멱등 힌트를 `false`로 둔다).
  - 입력은 `questions: [{ref, question, scopeRefs}]`(`1..=2`개, 고유 ASCII `ref` `<= 64 B`, 비어 있지 않고 NUL 없는 `question` `<= 2,000 B`, 비어 있지 않은 `scopeRefs` `1..=16`개 각 `<= 256 B`)와 비어 있지 않고 NUL 없는 `expectedBenefit`(`<= 500 B`)만 허용한다(알 수 없는 필드 거절).
  - 응답은 `outcome`(`completed` | `cancelled` | `timed_out` | `denied` | `failed` | `unknown`), `summary`, `unverifiedMarker`, `childCount`, `truncated`, `persistentCardCreated: false`, `worktreeCreated: false`, `codingRunStarted: false`를 담고 직렬화 상한은 `<= 4,096 B`다.
  - 영속 작업 세션·카드·워크트리·코딩 run을 만들지 않는다. 초기 상한은 `maxDepth: 1`, `maxChildren: 2`이며 `child_autonomy_cap`은 `<= 2`(비활성 시 `0`)다. `provenance == user`와 쓰기 권한을 요구하며 `mobile:readonly`는 `403 forbidden`, 비사용자 출처는 `direct_only`(spawn `0`)로 닫는다. 공용 타입과 검증기는 `server-rs/crates/af-protocol/src/pm_delegation.rs`, 공용 fixture는 `design/fixtures/pm-orchestration/v1/`에 둔다.
- **자율 AI 계획(`session_todos`)과 영속 사용자 체크리스트(`session_work_items`) 단일 쓰기 경계 (D23 S0 + S1C, `ADR-0042`).**
  - 서버 소유 `session_todos` 표(턴 범위 `items.kind = "todo_list"` 읽기 사본)는 한 턴 시도에 최대 하나의 쓰기 주체(`TodoTrackingMode`)만 가진다. 생성·시작(`in_progress`)·수정·분할(`split`)·삭제(soft-delete + 감사 이력)·명시적 비우기(`[]`)·완료 보고(`completed`)를 지원한다.
  - `activeTodoPlan` 스냅샷은 `null`(미발행)과 `entries: []`(명시적 비우기)를 구분한다. 턴 종료·취소·실패 시 바깥 카드만 `completed`/`interrupted`로 닫고 안쪽 단계 상태는 바꾸지 않는다.
  - `session_work_items`는 사람이 소유한다. 선택 필드 `pinned`, `humanProtected`, `lastEditor`(`human` | `agent` | `system`)와 낙관적 동시성 `expectedRevision`(불일치·누락 시 `409 work_item_revision_conflict`, 호출자 지정 ID 생성은 `expectedRevision = 0`)을 둔다. AI는 사람 생성·편집·고정 행을 덮어쓰지 못하고 `verified_done`·`dropped_by_user` 자가 전이, `user_confirmed` 위조, `session_todos` 자동 복사를 금지한다.
  - AI 계획의 `completed` 개수나 턴 종료는 `run.done`, `verified_done`, 사람 승인을 합성하지 않는다.
  - 대체 MCP `afdesk_todo`는 `fallback_mcp_todo_tool` 모드에서만 노출하며(`read | replace | patch | split | remove | clear`, `operationId` + `baseRevision` 필수, `sessionId`·사용자 체크리스트 인자 금지), 그 밖의 모드에서는 `tools/list`에서 빼고 직접 호출도 거절한다.
  - 예산 상수: 항목 `<= 256`, 본문 `<= 280`자, ID `<= 128`자, 압축 요약 `<= 512 B`, 정체 리마인더 `<= 256 B`(턴당 최대 `1`회), `session_work_items <= 200`행. 공용 타입과 검증기는 `server-rs/crates/af-protocol/src/session_todos.rs`, 공용 fixture는 `design/fixtures/session-todos/v1/`에 둔다.
  - REST·WS 배선 (D23 S2A-2): `GET /api/sessions/:id/todos`, `GET /api/sessions/:id/todos/history`(`planId`, `limit` 기본 `100`·상한 `500`), `PUT /api/sessions/:id/todos`(`envelope`만 허용하며 `trackingMode`는 서버가 정책 결정에서 직접 도출)를 제공한다. 읽기 차단 범위(`archived`, `no_tools`, `unattended_reject`, 비전체 자율 무인 세션)는 `mobile:readonly`를 포함해 `403 todo_read_disabled`로 거절하고, 쓰기 불가 범위는 `403 todo_write_disabled`로 거절한다. `mobile:readonly`는 단일 세그먼트 `:id`의 `GET`·`HEAD` 읽기만 허용하며(`.`·`..`·`%2f`·`%252f`·`%2e`·`%5c`·`%3f`·`%23`·`?`·`#`·후행 슬래시·추가 세그먼트 거절), 프로젝트 범위 격리와 읽기 차단 세션 필터를 통과한 커밋 쓰기만 `session.todo_plan.changed` WS 이벤트로 전파한다.

## 19. `af-board/1`에 더하는 필드 (M1, M2)

```jsonc
// run 행
{ "host": "…",                                  // (M1) §15.2 의 카드 호스트. 없으면 null
  "pause_request": false,                       // (M1)
  "worktree": "/abs/…/int-<run>",               // (M1) 등록된 워크트리의 절대 경로. 워커의 작업 디렉터리
  "actions": [                                  // (M1) 지금 사람이 할 수 있는 조작과 그 인자. 범위 밖에서 부른 호출에만 채운다
    { "op": "approve",      "label": "…", "argv": ["continue","--run","…","--approve","<token>"] },
    { "op": "spec_approve", "label": "…", "rev": 3, "delta": "…", "argv": ["spec","approve","--worktree","…", "…"] },
    { "op": "decide",       "decision": "…", "question": "…",
      "choices": [ { "label": "…", "argv": ["decision","answer","--worktree","…","…"] } ] } ],
  "waiting": { "kind": "none", "since": 0, "retry_at": null, "retries": 0, "argv": null },   // (M2) argv: kind 가 controller 일 때 그 단계를 돌릴 명령
  "provider_block": null,                       // (afdesk/10+) decision 이 Blocked(ProviderUnavailable) 일 때만 { category, exhausted, retry_at, error_seq }
  "worker": { "provider": "…", "path": "managed", "model": null, "model_origin": "provider_default" },   // (afdesk/10) 기록이 없는 run 은 null
  "owner_session_id": null,                     // 지금 attempt 의 살아 있는 결속을 가진 세션의 불투명 식별자. 읽기 전용
  "review": { "floor": "cross_provider", "required": 2, "max_parallel": 1, "independence": null,   // (afdesk/6) 리뷰 노드가 없는 run 은 null
              "slots": [ { "reviewer": "claude", "model_requested": "…", "model_observed": "…", "effort": "…", "verdict": "approve", "seq": 1 } ] } }
// requests[] 의 항목
{ "host": "…", "start_args": ["…"], "exec_args": ["…"], "refused": null }      // (M1, M2) refused: start.cancelled 의 cause 가 refused:<코드> 면 그 코드
// 맨 위 수준
{ "control": { "hold": null },                  // (M1) { "gen": 2, "mode": "pause", "scope": "repo" | "global", "drained": true }
  "project": { "id": "…", "path": "…", "registered": true, "state_root": "…" },   // (M1) §25
  "kit": { "version": "…", "digest": "…", "capabilities": ["afdesk/1"], "differs_from_machine": false },   // (M1) §25.4
  "cards": [ { "key": "card:x", "origin": "card:x", "title": "…", "provider": "claude", "host": "…",
               "request_id": "…", "run": null, "card_state": "QUEUED" } ],   // (M1)
  "roles": [ { "role": "pm", "members": 2, "supervisor_alive": true } ],     // (M2)
  "capacity": { "max_live_runs": 2, "counted": 1 } }                         // (M2)
```

- **`cards[]`.** origin마다 가장 최근 요청으로 §8을 계산한 것에, **origin 없이 시작한 run**(터미널에서 `af start`만 친 것)을 `key: "run:<run>"`, `origin: null`로 더한다. 터미널에서 시작한 일도 앱에 카드로 보인다(§7.5의 P2).
- **`actions[]`.** 기준 코드가 이미 계산하는 다음 명령(`af:af-cli/src/project.rs`의 `next_command`와 승인 명령)과 열린 결정·spec 항목에서 만든다. `argv`는 **그대로 `af`에 넘기면 되는** 인자다(`--worktree` 포함). 앱의 승인·결정·spec 버튼은 이 `argv`를 그대로 부르고, 사람은 터미널에서 그대로 친다(§7.5의 P6). 범위 안에서 부른 `af status --board`에는 빈 배열이다(워커는 승인 토큰을 받지 못한다, §5.3). 서버(`POST /api/af/act`)는 실행 직전 신뢰된 최신 보드의 `actions[]`에서 프로젝트·run·동작(`op`·`index`·`action_key`)·선택지(`choice`/`choice_key` 또는 `input: "text"`의 `text`)·권한을 재검증하고, 유일하게 일치한 원본 `argv`만 허용된 고정 `af`로 `AF_HUMAN_SURFACE=1`(`human: true`)을 붙여 실행한다. 임의 사용자 입력 명령·`body.argv` 전달·셸 호출·미지원 `af act` 합성은 금지한다. 소유자 연결과 표준 휴대폰(`mobile:standard`)이 부를 수 있다. 프로젝트가 제한된 휴대폰은 허용된 프로젝트에만 답한다. 보기 전용 휴대폰(`mobile:readonly`)과 다른 연결은 `403`으로 거절한다. 불일치·철회·모호·비허용 선택지 형식(예: `--if-unanswered` 없는 선택지)·stale 상태에서는 `403`/`409`로 거절하며 CLI 호출은 `0`건이어야 한다.
- **`review`(`afdesk/6`).** 전부 그 run의 원장과, 원장의 `bundle.pinned`가 `digest`로 고정한 프로필 사본(§4.5)에서 계산한다. 체크아웃의 설정 파일이나 호스트의 구독 판정에서 읽지 않는다. 화면의 "이 run에 쓰인 리뷰어"는 이 필드만 읽는다.
  - `floor`: genesis에 고정된 `review_floor`(없으면 `"cross_provider"`, §15.2). `required`: 필요한 승인 수(§15.2). `max_parallel`: 고정된 프로필 사본의 `review.max_parallel`(없으면 1).
  - `slots`: 가장 최근에 채택된 리뷰의 슬롯을 슬롯 번호 순으로. `reviewer`·`verdict`·`seq`는 `evidence.review`에서, `model_requested`·`model_observed`·`effort`는 같은 슬롯의 `cost.call{kind: reviewer}`에서 온다. 채택된 리뷰가 없으면 빈 배열이다.
  - `independence`: 그 run의 가장 최근 리뷰 결정이 `approve`일 때만 값이 있다. 그때 `next()`가 채택한 approve 사실(§15.2의 셈)의 서로 다른 `reviewer`가 둘 이상이면 `"cross_provider"`, 하나면 `"single"`. 리뷰가 아직 끝나지 않았거나, `request-changes`로 재작업에 들어갔거나, `required`를 채우지 못해 막혔으면 `null`이다. `slots`의 판정으로 계산하지 않는다.
- **`worker`(`afdesk/10`, §53.4).** `run.created`의 작업자 기록 그대로다. `path`는 `attached` 또는 `managed`다. 기록이 없는 run과 옛 `af`에서는 `null`이거나 필드가 없다. 진행 루프는 `managed`만 부르고(§18.2), 붙이기 루프(§7.3)는 `managed`를 건너뛴다. `null`이면 진행 루프는 0회이고 붙이기 루프는 지금 규칙을 따른다. 호스트는 이 값을 `provider`나 `waiting.argv`로 짐작하지 않는다.
- **`owner_session_id` (#5193).** 그 run의 지금 attempt에 살아 있는 결속(INV-7)을 가진 호스트 세션의 식별자다. `bindings.jsonl`과 원장에서 계산하는 읽기 전용 값이고, 원장과 결속 로그의 형식은 바뀌지 않는다. 문자열 또는 `null`이다.
  - `null`인 경우: 살아 있는 결속이 없다. 원장을 읽을 수 없다. 범위 안에서 불렀다. 식별자가 `[A-Za-z0-9._-]` 1–128자가 아니거나 `.`·`..`이거나 비밀 검사에 걸린다. 그 세션이 `resume`으로 다시 열렸다(원장의 `session.generation` 또는 아직 모으지 않은 훅 기록). 그 훅 기록을 읽지 못했거나, 경로에 심볼릭 링크가 있거나, 4 MiB를 넘는다.
  - `resume`을 `null`로 내는 까닭: 사람이 끝난 작업자 세션을 터미널에서 다시 열면 식별자가 같다. 그때부터 그 식별자는 끝난 작업자만을 뜻하지 않는다.
  - 승인 토큰, attempt 토큰, nonce와 그 다이제스트, 결속의 체크아웃 경로, 대화 기록 경로는 싣지 않는다. 이 값은 권한이 아니다. 이 값을 알아도 결속되거나 이어받을 수 없다.
  - 호스트는 §7.3의 이어받기 판단에만 쓴다. `null`과 필드 없음(옛 `af`)은 같은 뜻이고, 그때는 이어받지 않는다.
- **`waiting.kind`의 결정표**(위에서부터 처음 맞는 것. 입력은 원장과 범위뿐이다).

| `kind` | 조건 | `since` | `retry_at` |
|---|---|---|---|
| `human` | `waiting_on != none` | 그 대기를 연 레코드의 `ts` | — |
| `provider_backoff` | 가장 최근 `provider.error` 뒤로 `worker.turn_started`가 없다 | 그 `provider.error`의 `ts` | `ts + retry_after_s`(그 레코드에 있으면) |
| `ci` | `next()`의 결정이 CI 증거(`evidence.ci`)를 기다린다 | `pr.opened`의 `ts` | — |
| `controller` | `next()`의 결정이 워커의 턴이 아닌 단계(verify, 리뷰, `run-tasks`, 관리형 run의 plan 만들기 §53.5)이고, 그것을 돌릴 프로세스(워커 잎의 구성원, control 잎의 구성원)가 없다 | 그 단계에 들어간 레코드의 `ts` | — |
| `none` | 그 밖 | 0 | — |

  `retries` = 가장 최근 `worker.turn_ended` 뒤의 `provider.error` 수. 재시도를 세는 원본은 이것이다(새 레코드를 두지 않는다). 몇 번에서 그만둘지는 호스트의 설정이다(B).

- **`provider_block`.** `desired == "live"`이고 `intent_pending == false`이며 `next().decide()`가 `Blocked::ProviderUnavailable { category, retry_after, exhausted }`일 때만 객체 `{"category", "exhausted", "retry_at", "error_seq"}`를 출력하고, 그 밖에는 `null`이다. 기존 `waiting_on`, `waiting`, `card_state`는 바꾸지 않는다.
  - `category`: `ProviderCategory` snake_case 문자열(`"auth"`, `"rate_limit"`, `"overloaded"` 등).
  - `exhausted`: 영구 막힘(재시도 소진 또는 인증·모델 없음 등) 여부(`bool`). `false`는 일시 백오프다.
  - `retry_at`: `exhausted == false`일 때 `decision.retry_after`(원장의 `provider.error.retry_after_s`, 없으면 정책 `provider_retry.backoff_s`)를 원인 `provider.error` 레코드의 시각에 더한 UTC epoch 초(또는 `null`). `waiting.retry_at`(`pe.retry_after_s`만)과 달리 정책 백오프를 포함한다. `exhausted == true`일 때는 `null`.
  - `error_seq`: 블로킹 결정을 만든 슬롯의 원인 `provider.error` 레코드 `seq`(영구 `Recovery::Person`이면 최초 진입 `seq`, 일시 `Backoff`면 최신 `seq`, 없으면 `null`).
  - Desk는 `exhausted == true`일 때 원장(`ledger.jsonl`)을 직접 읽지 않고, `error_seq`에 해당하는 `review/<error_seq>.unavailable.json` 1개만 조상 심볼릭 링크 차단·`O_NOFOLLOW`·정규 파일·4096B 상한으로 읽어 한국어 진단 사유를 붙인다. 파일이 없거나 거절되면 `category` 기반 안전 폴백 문구를 표시한다. `card_state == "BLOCKED"`(abort-only)에서는 이 파일을 읽지 않고 기존 `attach_block`으로도 폴백하지 않는다.

- **안정 필드와 진단 필드.** 호스트의 판단(붙이기·대기열·진행·공장 루프, INBOX, PM 요약)에 써도 되는 것은 안정 필드뿐이다. 진단 필드는 화면의 "자세히"에만 쓰고, 예고 없이 바뀔 수 있다. 단, `af`가 권위 있는 backoff deadline을 내보내기 전까지 `waiting.since`는 호스트 진행 루프의 `provider_backoff` 재시도 임시 폴백(`C-4`, `ADR-0002`; 사람 대기·예산 정지·보류·중단은 타이머로 재개하지 않는다)과 §20.3 `wait_overdue` 알림의 시간 계산에만 허용한다. 단위는 UTC epoch 초다. 커스텀 v2 YAML 조합 run도 `actions[].argv` 조립 금지·`AF_HUMAN_SURFACE=1` 표면 중립성(§7.2, §7.5)을 동일하게 유지하며, 커스텀 조합 식별·다이제스트 메타는 진단 필드에만 둔다(호스트 분기 입력 금지).

| 안정 | 진단 |
|---|---|
| `card_state`, `desired`, `intent_pending`, `origin`, `request_id`, `run`, `attempt`(게이트가 낡은 값을 `stale_attempt`로 거른다), `title`, `provider`, `host`, `worktree`, `actions`, `waiting.kind`·`retry_at`·`retries`·`argv`, `provider_block`, `review`(`afdesk/6`), `worker`(`afdesk/10`), `owner_session_id`(§7.3의 이어받기에만), `cleanup.pending`·`recovery`, `prs`, `scope.grade`, `capacity`, `control.hold`, `kit`, `project`, `requests[].state`·`refused`, `roles[].role` | `scope.leaves`·`frozen`·`root`, `lock`, `self`, `waiting.since`, `roles[].members`, `pause_request` |

## 20. 데스크톱의 저장 (M1)

### 20.1 투영 DB (`<home>/projection.db`)

```sql
CREATE TABLE projects (id TEXT PRIMARY KEY, path TEXT, kit_json TEXT);
CREATE TABLE runs  (project TEXT, run TEXT, origin TEXT, card_state TEXT, desired TEXT, row_json TEXT, PRIMARY KEY (project, run));
CREATE TABLE cards (project TEXT, key TEXT, origin TEXT, title TEXT, provider TEXT, host TEXT, request_id TEXT, run TEXT, card_state TEXT, exec_args_json TEXT, PRIMARY KEY (project, key));
CREATE TABLE meta  (k TEXT PRIMARY KEY, v TEXT);
```

채우는 법은 하나다: `af status --all --board`의 스냅숏을 읽어 프로젝트 단위로 통째로 바꾸고(프로젝트마다 한 트랜잭션 또는 재생성 시 프로젝트별 `SAVEPOINT`), `meta` 표에 `board_schema`(`"af-board/1"`), `state_root`, `global_json`, `self_json`, `project_order_json`, 프로젝트별 `project_board:<id>`(`{control, scope, requests, prs, roles, capacity, project, snapshot_verified?}`)를 기록하며 사라진 프로젝트의 `runs`·`cards`·`projects`·`project_board:<id>`·`github_display:<id>`를 정리한다. Rust 호스트는 `HostMode::Normal` 기동 시 초기 스냅숏·`af status --all --watch --events` 이벤트 감시(`cli.rs` 단일 호출기 경유)·10초 주기 폴링·`af` 상태 변경 뒤 갱신으로 이 파일을 유지한다(`af` 실행 파일이 없는 `tools_lock_missing` 환경에서는 기존 파일을 건드리지 않는다). `normal`과 `boot-hold`로 기동할 때 끝나지 않은 쓰기(`-journal`)가 남아 있으면, 서버 잠금을 잡은 뒤 한 번 되돌린다. 스냅숏 갱신이 아니므로 `tools_lock_missing`에서도 한다. 평시 갱신은 `PRAGMA journal_mode = DELETE`로 동작해 `-wal`/`-shm` 사이드카를 생성하지 않으며(읽기 연결은 `PRAGMA busy_timeout = 5000`), 기존 유효 WAL 모드 파일(TS 시절 DB 등)은 `PRAGMA wal_checkpoint(TRUNCATE)`와 `PRAGMA journal_mode = DELETE`로 전환한다(전환 불가 시 재생성). 최초 생성이나 열 수 없음·스키마/무결성(`PRAGMA quick_check(1)`) 불일치로 재생성할 때는 같은 디렉터리의 임시 파일에 `DELETE` 모드의 단일 트랜잭션(프로젝트별 `SAVEPOINT`)으로 전체 스키마와 스냅숏을 채워 닫은 뒤, 기존 파일이 열리면 최선 노력으로 `wal_checkpoint(TRUNCATE)`·`DELETE` 전환을 시도하고 남은 `-wal`/`-shm`/`-journal` 사이드카를 제거한 직후 임시 파일을 `projection.db`로 원자적 `rename` 교체한다(기존 POSIX inode를 열고 있던 독자의 FD는 그대로 유지되고, 새 `DELETE` 모드 파일은 `-shm`을 공유하거나 옛 `-wal` 프레임을 재적용하거나 옛 `-journal`로 읽기 전용 오류를 내지 않는다). 단, 기동 시 게시 자격 증명 금지 경로 검사(§7.1)는 기존 파일이 손상됐으면 자동 교체하지 않고 fail-closed로 기동을 거절하며, 파일이 없거나 정상이고 `af`가 미설치(`tools_lock_missing`)가 아니면 금지 경로 검사 전에 1회 동기 스냅숏으로 최신 `af` 프로젝트·run worktree 경로를 반영한 뒤 검사한다(잠금 파일 오류·호출 실패·프로젝트 `error`/검증 오류로 스냅숏이 불완전하면 fail-closed로 기동을 거절한다).

### 20.2 서버 DB

- `sessions`에 더하는 af 투영 표시용 열은 셋뿐이다: `af_run TEXT`, `af_task TEXT`, `af_attempt INTEGER`.
- **이 DB를 지워도 af 카드의 동작은 같다.** 붙이기 루프의 대상(§7.3), 대기열의 입력(§15.2의 `start_args`)은 제어 원장에 있다. 사라지는 것은 대화 기록과 화면 설정이다.
- **af 세션의 프로세스 사건(종료, 충돌)은 세션을 `failed`로 바꾸지 않고 INBOX 행을 만들지 않는다**(§7.5의 P3). 화면의 상태는 투영의 `card_state`뿐이다.
- 금지 이름은 §9. 서버 DB 파일(`<home>/agentflow.db`, 레거시 계약 명칭 `desk.db` 및 레거시 `codeden.db` 읽기 폴백 보존; `server-rs/crates/af-desk-db`가 관리: 열기 `src/migrate.rs`의 `DeskDb::open`, SQL 마이그레이션 `server-rs/crates/af-desk-db/migrations/`)은 UI·세션 테이블과 비코딩 P4 봇 도메인 테이블을 단일 스키마로 수용하며, 백업·복원 안전 정화는 §26.4를 따른다(이 DB를 지우거나 복원해도 `af` 코딩 원장과 `<home>/projection.db` 진실은 변하지 않는다).
- **지속 대화 저장 경계 (`ADR-0005` `DC1`).** `<home>/agentflow.db` 단일 Drizzle 스키마에 지속 대화 식별자, 메시지, 재전송 방지 키 및 원본 작업 참조를 보존할 수 있다. 기존 세션 기록은 참조로 재사용한다. 평문 응답은 메시지로 종결하며 `bot_run`, 산출물 행, `deliverable.sealed`를 생성하지 않는다(`required = 0` 가짜 보고서도 금지). 코딩 상태·승인 답·완료의 사본을 두지 않는다.
- **방의 답장 증거 (§39.7, #1744).** `p4_room_reply_pairs`의 기본 키는 `(room_id, origin_message_id, recipient_id)`다. 원문은 같은 방의 `p4_room_messages.msg_id`다. 서버가 확정한 연쇄와 실행 세대, 실행 확인과 인계 근거, 첫 답장 메시지 참조를 보존한다. 한 방에서 같은 답장 ID를 여러 쌍에 쓰지 못하도록 비어 있지 않은 답장 참조의 유일성을 보장한다. 메시지 본문·첨부·인증 정보는 복제하지 않는다. 원문과 확정 대상 집합의 저장, 답장과 첫 연결의 저장은 각각 한 트랜잭션으로 처리한다. 원문이 없거나 일부 행이 사라져도 분모를 줄이지 않도록 원문별로 대상 확정 여부와 최초 수신자 수를 보존한다. 미확정에서 확정으로의 전이는 원문마다 한 번만 허용한다. 원문 ID가 없는 요청도 연쇄와 원래 요청 키로 따로 보존한다. 미연결·미확정 요청을 하나라도 포함한 연쇄는 집계를 제공하지 않는다.
- **정리와 복원.** §26.4의 방 보존 경계를 따른다. 방 삭제 시 수신자별 연결, 원문별 확정 여부와 최초 수신자 수, 미연결 요청 기록, 연쇄별 무효화 표시를 같은 트랜잭션에서 모두 삭제한다. 원문이나 증거로 채택한 답장을 삭제하면 해당 연결을 지우면서 같은 트랜잭션에서 연쇄 전체를 영구 무효화한다. 미답장과 구별하는 이 표시를 보존한다. 재조회·재시작·백업 복원 시에도 집계를 생략하고 후속 답장으로 빈자리를 채우지 않는다. 복원 시 방·연쇄·원문·수신자·답장 일치와 대상 수를 확인하지 못한 집계는 제공하지 않는다. 구형 메시지에 추측한 연결을 추가하지 않는다.
- **공장 장부 경계 (§7.7, H2).** `<home>/agentflow.db`의 `factory_items`, `factory_loops`, `factory_item_events`, `factory_review_gate_reports`(마이그레이션 `20261205120000_factory_loop_rs`)는 코딩 run 상태·승인 답·완료의 사본이 아니라 공장의 이슈 접수·게이트 검사·감사 장부다. run에 달린 판단은 pass마다 `af status --board`에서 다시 읽고 DB 값으로 `af` 호출을 정당화하지 않으며, 공장 표를 전부 지워도 `origin`(`issue:<번호>`)과 board 매칭으로 중복 없이 이어 간다.
- **프로젝트 주석 금지 정책 설정 (`projects.no_comment_policy`).** `<home>/agentflow.db`의 `projects` 테이블에 `no_comment_policy INTEGER DEFAULT 0 NOT NULL`을 둔다(JSON `noCommentPolicy?: bool`, 기본·부재·`null` 읽기 시 `false`). `POST /api/projects`와 `PATCH /api/projects/:id`는 비불리언 값을 `400 invalid_no_comment_policy`로 거절한다. 켜진 프로젝트의 코딩·PM 세션과 `af` 붙이기 워커에는 실행 지침 조립 시점에 메모리에서만 주석 금지 규칙 블록을 덧붙이며, 사용자 저장소 파일은 수정하지 않고 코딩 상태 변경은 `af` 동사만 수행한다.
- **프로젝트 용도와 혼합 코드 범위 (`projects.project_mode`, `projects.code_scope_globs`, `P0-00b`, `ADR-0043`).** `<home>/agentflow.db`의 `projects` 테이블에 `project_mode TEXT NOT NULL DEFAULT 'general' CHECK (project_mode IN ('coding', 'general', 'mixed'))`와 `code_scope_globs TEXT`(`mixed`일 때 비어 있지 않은 JSON 문자열 배열, 그 외에는 SQL `NULL`)를 둔다. 1회성 채움(`is_git_repo = 1 → 'coding'`, `0 → 'general'`), `POST /api/projects`·`PATCH /api/projects/{id}`·`GET /api/snapshot` 필드, `Registry::load`/`snapshot` 포함 규칙은 §25.3을 따른다.
- **일반 Desk 세션 워크트리 생성 출처 (`sessions.worktree_origin`).** 일반 Desk 세션의 `sessions.worktree_origin TEXT NOT NULL DEFAULT 'unknown'`은 §49의 생성 출처다(`desk_created` | `external` | `unknown`). 같은 세션의 `session_worktree_identity:<sessionId>`와 함께 검증한다. 이 열은 Desk의 파일 삭제 권한에만 사용한다.
- **예산 알림 (`inbox_items`, #2651).** 사용량 기록, `PUT /api/usage/settings`, `usage`를 담은 `PATCH /api/settings` 뒤에 예산의 아는 지출이 `warnAtPercent` 또는 한도에 닿으면 기존 종류 `message`(`notify: needs_you`, `priority: normal`)로 행 하나를 만든다. `id`는 `budget:<budgetId>:<periodStart>:<warn|exceeded>@<기준 금액>`이고(기준 금액은 그 알림이 생기는 USD 금액, 예: 한도 50, 80%면 `warn@40`과 `exceeded@50`) 같은 `id`는 처리하거나 치운 뒤에도 다시 만들지 않는다. 예산마다 열린 알림은 하나이며, 새 알림이 생기거나 기준 금액이 바뀌거나 예산을 지우거나 끄면 앞의 알림을 `resolved`로 바꾼다. 기간이 끝났다는 까닭만으로 바꾸지 않는다. `projectId`는 예산의 프로젝트이고 전체 예산은 `null`이다. 예산에 적힌 등록 id와 저장 id는 같은 프로젝트로 보며, 예산 금액과 알림이 같은 방법으로 찾는다. 제목에 기간, 프로젝트, 아는 금액과 한도를 적고, 가격을 모르는 사용량이 있으면 그 사실도 적는다. 아는 지출만으로 기준에 닿지 않으면 만들지 않는다. 알리기만 하고 실행은 멈추지 않는다.
- **예산의 하루와 한 달 (#2651).** 예산 알림과 `tzOffsetMinutes`를 보내지 않은 `GET /api/usage/budgets`는 같은 함수로 기간을 센다. 시간대는 `usage-settings.json`의 `timezone`이고, `null`이면 서버 컴퓨터의 시간대다. `tzOffsetMinutes`를 보낸 요청은 그 값을 쓴다.
- **멈춘 말 알림 (`inbox_items`, `#3192`).** 대화에 멈춘 말이 하나라도 있으면 기존 종류 `message`(`notify: needs_you`, `priority: high`)의 행을 대화마다 하나 둔다. `id`는 `held:<sessionId>`이고 `sessionId`·`projectId`는 그 대화의 값이다. 제목은 `멈춘 말이 있어요 · <대화 제목>`이고 `body`는 `null`이다. 말의 내용은 싣지 않는다. 행을 만들거나 닫힌 행을 다시 열 때 `inbox.created`를 남긴다. 이미 열려 있으면 더 만들지 않는다. 그 대화의 멈춘 말이 모두 없어지면 같은 트랜잭션에서 행을 `resolved`(`resolution: {"by":"codeden","note":"…"}`)로 바꾸고 `inbox.updated`를 남긴다. 소유자가 행을 치워도 멈춘 말은 남으며, 새로 멈춘 말이 생기면 행을 다시 연다. 소유자가 아닌 호출자는 이 행을 `resolve`·`dismiss`할 수 없다(`403 owner_required`, 묶음 `dismiss`는 이 행을 건너뛴다).
- **결과물의 출처 (`artifacts.thread_id`·`item_id`, `#3224`).** 턴에서 등록한 결과물은 두 값을 채운다. `NULL`은 사람 첨부, 그 밖의 서버 등록, 이 규칙 전의 자료다. 열을 더하지 않는다.
- **직접 확인 (`session_human_checks`, `session_human_check_results`, `#3223`).** 확인 항목과 확인 결과를 `<home>/agentflow.db`에 둔다. 결과는 더하기만 한다. 요청 `requestId`와 처리 결과도 함께 저장해 서버를 다시 켜도 한 번만 보낸다. 마이그레이션은 §26.4의 단일 체인을 따른다.
- **세션 CLI 고아 추적과 재시작 회수 (`session_cli_processes`, #3258).** 서버가 일반 세션 턴을 위해 CLI 프로세스 그룹을 띄울 때마다 `(session_id, turn_id)` 단위로 `cli_pid`, `cli_pgid`, `cli_start_time`, `cli_boot_id`를 `session_cli_processes`에 기록한다. 기록에 실패하거나 기존 `unverified_at` 행과 충돌하면 방금 띄운 프로세스 그룹을 즉시 정리하고 턴을 실패(fail-closed)시킨다. 서버 재시작 시(`HostMode::Normal` 진입 뒤) 남은 행은 부팅 ID·시작 시각·PGID·자기 프로세스 그룹 제외가 모두 일치할 때만 `TERM`→유예→`KILL`로 회수하고, `TERM` 뒤 리더가 먼저 종료돼도 비-좀비 그룹원이 남아 있으면 유예 후 `KILL`까지 확인한다. 불일치나 비-좀비 없음이 확인된 행만 지우며, 생존 여부를 증명할 수 없으면 `unverified_at`으로 남기고 `409 previous_cli_unverified`로 같은 세션의 새 턴·재개·같은 턴 내 재시도·전환·페일오버를 차단한다. 대기가 끝난 뒤의 큐 드레인 대기는 일시 DB 오류에 백오프로 재시도한다.
- **CLI가 띄운 프로세스 목록 (`session_cli_processes.family`, #4989).** 행마다 `family`(JSON 배열, 기본 `[]`)를 둔다. 한 칸은 `{"pid","pgid","startTime","name","tie"}`다. `tie`는 `cli`(CLI 자신), `descendant`(부모와 자식으로 이어져 우리 것이 증명됨), `sameGroup`(그룹만 같고 증명하지 못함) 중 하나다. `name`은 실행 파일 이름만 적고 경로와 인수는 적지 않는다. 읽는 때와 신호 규칙은 §54.7이다. 턴이 정상으로 끝나면 목록을 보지 않고 행을 지운다.
- **붙이기 작업자의 세션 기록 (`af_attach_worker_sessions`, #5193).** 붙이기 루프(§7.3)가 띄운 작업자마다 한 행이다. `(run_id, owner_session_id)`(기본 키), `provider`, `state`(`running`·`ended`), 감독자 프로세스의 `supervisor_pid`·`supervisor_pgid`·`supervisor_start_time`·`supervisor_boot_id`, `created_at`, `updated_at`이다. `owner_session_id`는 작업자 CLI가 스스로 알린 세션 ID다. 코딩 run의 상태가 아니라 이 호스트가 띄운 프로세스의 상태다. §7.3의 이어받기에만 쓴다. 지우면 이어받지 않을 뿐이고 다른 동작은 같다. 백업 복원 때는 모두 지운다(§26.4).
- **재시작 뒤 이어 하기의 저장 자리 (`#4952`·`#4835`).** `session_restart_continues`, `bot_restart_continues`, `bot_runs.resumed_from`, `bot_chat_messages.resumed_from`, `usage_ledger.provisional`은 구현됐다. 팀이 쓰는 나머지 열은 구현 전이다. 모두 `<home>/agentflow.db`다. 규칙은 §30.9와 §54.10이다.
  - `session_restart_continues`: 대화마다 한 행이다. `session_id`(기본 키), `cut_turn_id`, `turn_id`(새 턴), `state`(`pending`·`started`·`closed`), `reason`, `starts`, `provider`, `account_id`, `sender_device_id`, `estop_epoch`, `created_at`. 대화를 삭제하면 함께 지운다.
  - `bot_restart_continues`: 봇 답과 루틴 실행마다 한 행이다. `(kind, cut_id)`(기본 키, `kind`는 `bot_message`·`routine_run`), `resumed_id`, `bot_id`, `conversation_id`, `routine_id`, `state`(`pending`·`started`·`closed`), `reason`, `starts`, `provider`, `account_id`, `estop_epoch`, `created_at_ms`. 봇을 삭제하면 함께 지운다.
  - `bot_runs.resumed_from`, `bot_chat_messages.resumed_from`: 끊긴 실행의 ID. `NULL`이 아니면 유일하다.
  - `usage_ledger.team_key`, `pm_swarm_slices.team_key`: 상한을 함께 세는 팀. `NULL`이면 팀이 아니다.
  - `usage_ledger.provisional`: 도는 중이거나 정확하지 않은 값이면 `1`, 정확한 확정값이면 `0`이다(`#4988`, 구현됨). 기존 행은 `0`이다.
  - `turns.delivery_state`: `지금 전하기`의 결과. `delivered`나 `unsure`이고 쓰지 않았으면 `NULL`이다(§7.4).
  - `pm_swarm_slices.wake_seen`: PM에게 이미 알린 변화의 열쇠. 깨운 횟수는 마지막 사용자 메시지 뒤의 `turns.kind = 'pm_wake'` 행을 센다(§18.4).
- **한도 해제 실행 예약과 초기화 알림 예약 분리 (`session_limit_resumes` · `session_limit_notifications` · `inbox_items`, `#4737`, `#4738`, `#4739`).**
  - 기존 `session_limit_resumes`는 `auto_resume`(자동 계속) 실행 예약 전용으로 유지한다. `notify`(알림만) 예약은 절대로 `session_limit_resumes`의 `resume_at IS NOT NULL` 행으로 저장하지 않고 별도 테이블 `session_limit_notifications`(기본 키 `session_id`, `failed_turn_id`, `notify_at`, `notified_at`, `reason`, `estop_epoch`, `provider`, `model`, `account_id`, `resolved_account_id`, `auth_generation`, `revision`)에 분리 저장한다. 실행 표에도 `revision`과 해당 실패 턴에 한정한 `single_exec_grant`(기본 거짓)를 저장한다. 기존 대기 행에는 고유 버전을 부여한다. 예약 변경·마감과 동의 갱신은 같은 트랜잭션에서 처리하고, 마감한 동의는 복원하지 않는다. 구버전 서버로 되돌려도 알림 예약이 실행 예약으로 읽혀 자동 모델 호출로 바뀌는 건수는 `0`건이다.
  - 알림 발송이 확정되면 같은 DB 쓰기 트랜잭션에서 `session_limit_notifications`를 `notified`로 마감하고 `inbox_items`에 기존 종류 `message`(`notify: needs_you`, `priority: normal`, 결정적 `id = limit-reset:<sessionId>:<failedTurnId>`, `sessionId`·`projectId` 연결, 대화 본문·비밀 미포함) 행을 최대 1건 생성한다. 같은 `id`는 재시작·중복 전달·치움 뒤에도 다시 만들지 않는다.
  - 서버는 최초 DB 초기화 때 설정이나 사용 이력을 만들기 전에 설치 출처를 판별한다. 파일 부재만으로 신규라고 판단하지 않는다. 새 DB와 설정 부재를 함께 확인한 때에만 신규로 기록한다. 기존 DB나 설정을 확인하면 기존으로 기록한다. 이 판정은 초기화 트랜잭션에서 `desk_flags`에 한 번만 저장한다. 설정 API에서 출처를 바꿀 수 없다. 기동 중 기본 정책을 저장하거나 재시작해도 출처를 다시 계산하지 않는다. 판별·저장·검증 실패나 이전에 기록한 표지 유실·불일치는 §30.1의 판별 불가로 처리한다. 단방향 소유자 확인 복구(`Unknown -> owner_confirmed`, §30.1)만 유일한 예외다. `owner_confirmed`는 `existing_install`을 재사용하지 않으며, 이미 확인된 출처(`new_install`, `existing_install`, `owner_confirmed`)는 바꾸지 않는다. 설정 조회는 파일을 생성하거나 덮어쓰지 않는다. 이 정보는 `af` 원장과 `<home>/projection.db`를 바꾸지 않는다.

### 20.3 서버 메모리의 계산 INBOX (A/B)

- af 출처의 INBOX 항목은 서버 DB에 행을 만들지 않고 읽을 때 계산해 합친다(`M1.md` C12). id는 `af:`로 시작하고, 서버는 `af:`로 시작하는 id의 DB 행을 만들지 않는다. Rust 서버가 계산하는 항목은 최신 보드 안정 필드 `actions[]`(및 `actions[]`가 비고 `waiting.kind == "human"`일 때의 대체 안내, 비안정 `waiting_on` 미사용)에서 유도하는 Class A 세 종류(`approval`, `question`, `spec_approval` — `AFDESK_B_OFF=1`에서도 유지, DB 미저장), 붙이기 루프의 Class A 한 종류(`attach_needs_interactive` — `needs_interactive_session` 멈춤 안내, `AFDESK_B_OFF=1`에서도 유지)와 Class B 두 종류(`attach_failed`, `attach_stalled` — `AFDESK_B_OFF=1`이면 0건), PR 관측의 Class B 두 항목(종류는 기존 `run_failed`, id 끝 `merge_mismatch`·`pr_unreachable` — `AFDESK_B_OFF=1`이면 0건), 대기 기한의 Class B 한 종류(`wait_overdue` — `AFDESK_B_OFF=1`이면 0건), 실행 중 sterile-git 경로 겹침의 Class A 한 종류(`conflict` — `AFDESK_B_OFF=1`에서도 유지), 부모 대화가 보관된 작업의 실패를 알리는 Class A 한 종류(`run_failed` — `AFDESK_B_OFF=1`에서도 유지)다. `run_failed`는 `af` 실행뿐 아니라 세션으로 도는 작업(§54)의 실패도 담고, 같은 방법으로 읽을 때 계산한다.

  | `kind` | `id` | 보이는 동안 | `notify` | `resolution.af` |
  |---|---|---|---|---|
  | `approval` | `af:<project>:<card key>:approval:<i>` (또는 `actions[]` 빈 `waiting.kind == "human"` 대체 `af:<project>:<card key>:approval`) | 최신 보드에서 `card_state == "NEEDS_YOU"`이고 해당 run의 `actions[i].op == "approve"`인 동안 (Class A) | `needs_you` | `{op: "act", endpoint: "/api/af/act", body: {project, run, op, index, action_key}, project, cardKey, run, action, argv}` (대체 항목은 `body: null`) |
  | `question` | `af:<project>:<card key>:question:<i>` | 최신 보드에서 `card_state == "NEEDS_YOU"`이고 해당 run의 `actions[i].op == "decide"`인 동안 (Class A) | `needs_you` | `{op: "act", endpoint: "/api/af/act", body: {project, run, op, index, action_key}, project, cardKey, run, action, argv}` |
  | `spec_approval` | `af:<project>:<card key>:spec_approval:<i>` | 최신 보드에서 `card_state == "NEEDS_YOU"`이고 해당 run의 `actions[i].op`이 `spec_approve` 또는 `spec_confirm`인 동안 (Class A) | `needs_you` | `{op: "act", endpoint: "/api/af/act", body: {project, run, op, index, action_key}, project, cardKey, run, action, argv}` |
  | `attach_failed` | `af:<project>:<card key>:attach_failed` | 그 카드가 되풀이 제한으로 쉬는 동안 (Class B) | `failure` | `{project, cardKey, run, exitCode, stderrTail, backoffUntil}` |
  | `attach_stalled` | `af:<project>:<card key>:attach_stalled` | 그 카드가 정체 상한으로 멈춘 동안 (Class B) | `needs_you` | `{project, cardKey, run, attempt, waitingKind, cardState, turns}` |
  | `attach_needs_interactive` | `af:<project>:<card key>:attach_needs_interactive` | 그 카드가 `needs_interactive_session`으로 붙이기 대기 중인 동안 (Class A, 중복 제거) | `needs_you` | `{project, cardKey, run, reason, cause, restartRequired, nextActions}` |
  | `run_failed` | `af:<project>:<card key>:<run>:merge_mismatch` | 카드가 `PR_OPEN`이고, GitHub에서 병합된 그 PR을 `af merge --observed`가 `sha_mismatch`로 거절한 동안 (Class B) | `failure` | `{project, cardKey, run, pr, reason}` |
  | `run_failed` | `af:<project>:<card key>:<run>:pr_unreachable` | 카드가 `PR_OPEN`이고, 그 PR 읽기 실패가 10분 이상 이어진 때부터 다음 읽기 성공까지 (Class B). GitHub 제한으로 기다린 시간은 10분에서 뺀다 | `failure` | `{project, cardKey, run, pr, reason}` |
  | `wait_overdue` | `af:<project>:<card key>:wait_overdue` | 최신 보드에서 그 run의 `waiting.kind`가 `provider_backoff` 또는 `ci`이고 `waiting.since`에서 기한이 지난 동안 (Class B) | `needs_you` | `{project, cardKey, run, waitingKind, waitingSince, deadlineMs}` |
  | `conflict` | `af:<project>:<card key>:conflict` | 실행 중 sterile-git(`base_oid..HEAD` ∪ `status --porcelain=v1 -z -uall`) 경로 겹침이 미해소인 동안 (Class A) | `needs_you` | `{project, cardKey, run, overlappingRuns[], overlappingPaths[]}` |
  | `run_failed` | `af:<project>:<작업 id>:run_failed` | 부모 대화가 보관돼 있고, 작업이 실패(§54.4 `failed`)나 막힘(`run_blocked`: `card_state == "BLOCKED"` 또는 `provider_block.exhausted == true`)이고, 그 실패를 아직 본 것으로 적지 않은 동안. 사람이 취소한 작업(`reason`이 `cancelled`)과 선행 거절로 철회된 후속 작업(`reason`이 `withdrawn`, 단 시작 거절 `start_failed` 제외)은 뺀다 (Class A) | `failure` | `{project, taskId, parentSessionId, run, reason}` |

  `run_failed`는 `status: "open"`, `priority: "high"`이고 `sessionId`는 보관된 부모 대화다. 작업이 다시 돌거나 끝나거나 취소되면, 부모 대화의 보관을 풀면, 프로젝트를 제거하면, 사람이 닫으면(아래 "바꾸는 요청") 없어진다. 부모 대화를 보관하는 순간 이미 실패했거나 막힌 작업은 본 것으로 적는다. 본 것으로 적는 값은 실패 하나마다 다르다(실행 번호와 시도, `provider_block.error_seq`, 턴 번호, 거절된 요청 번호). 그래서 같은 작업이 다시 돌았다가 또 실패하면 새로 나온다. 표지 `sessions.pm_work_tasks`가 꺼져 있으면 0건이다. 워커 프로세스가 끝난 것만으로는 만들지 않는다(§7.5의 P3).

  `attach_failed`·`attach_stalled`·`attach_needs_interactive`는 `status: "open"`, `priority: "high"`이고, 가장 최근 board에서 그 카드가 `IDLE`, 같은 run, 호스트가 자기일 때만 보인다. `attach_needs_interactive`의 `cause`는 제한 원인(`owner_cap`, `unattended_cap`, `settings_unreadable`, `project_supervised`)이며 `nextActions`는 원인에 따라 `raise_owner_cap`(실제 `owner_cap` 제한일 때만), `raise_unattended_cap`, `fix_settings_json`과 `continue_interactively_on_desktop`를 담는다. 이미 시작한 run의 인자는 바뀌지 않으므로(`restartRequired: true`) 설정 변경은 새 run을 시작(재시작)해야 반영된다. `GET /api/inbox`·WS `inbox` 프레임의 프로젝트 범위 필터를 그대로 따른다. PR 관측의 두 `run_failed` 항목도 `status: "open"`, `priority: "high"`이고 관측 회차(1분)마다 board와 다시 맞춘다. `pr`은 `{number, url}`, `reason`은 `af-redact`를 지난 300자 이하의 `af`·`gh` 응답이다. `wait_overdue`는 `status: "open"`, `priority: "high"`이고 알리기만 한다. 작업을 멈추거나 다시 시작하지 않는다. `desired`가 `live`가 아니거나 `card_state`가 `PAUSED`·`MERGED`인 run은 알리지 않는다. 기한은 설정 `af.progress.providerBackoffDeadlineMs`(기본 1800000)와 `af.progress.ciDeadlineMs`(기본 3600000)이며, 0이면 그 종류의 알림을 끈다. `af.progress.workerTurnDeadlineMs`는 워커가 일하는 동안 보드에 턴 시작 시각이 없어 아직 쓰지 않는다. `stderrTail`은 `af-redact`를 지난 로그의 끝 2,000자 이하다. `conflict`는 `status: "open"`, `priority: "high"`이며 실행 중 sterile-git 경로 겹침이 감지될 때 발행한다: 임의 동결(freeze)이나 자동 `af abort`를 수행하지 않고 겹치는 신규 대기 슬라이스 입장만 보류하며, 충돌이 해소될 때까지 보드의 완료 표시(`done` 판정)를 비워 둔다(`design/model/src/bin/swarm_board_model.rs` `B2`/`B3`; `af` 원장의 `run.done` 진실 자체는 직접 수정하지 않는다).
- **읽기.** `GET /api/inbox`(`status`가 없거나 `open`일 때. `projectId`가 있으면 그 프로젝트의 것만), `GET /api/inbox/counts`, `GET /api/inbox/:id`, `GET /api/snapshot`의 `inbox`에 합친다. DB 항목 뒤에 계산 항목을 id 오름차순으로 붙인다.
- **알림.** 계산 항목이 생기거나 바뀌거나 없어지면 WS로 `{"type":"inbox","items":[…],"afInboxVersion":{"serverId","revision"}}`를 보낸다. `items`는 스냅숏의 `inbox`와 같은 전체 목록이다. `serverId`는 서버 프로세스가 뜰 때 만든 값이고 `revision`은 계산 조각을 내보낼 때마다(스냅숏 응답 포함) 1씩 는다. 사건 로그에 적지 않는다.
- **바꾸는 요청.** id가 `af:`로 시작하면 `POST /api/inbox/:id/resolve`와 `retry`는 409 `af_inbox_read_only`이고 문구에 쓸 조작을 적는다(`attach_failed`·`attach_stalled`는 §7.3의 "다시 붙이기", `attach_needs_interactive`는 `resolution.af.cause`에 맞춘 설정 변경 후 새 run 시작(재시작) 또는 데스크톱 대화형 이어 가기, `conflict` 항목은 겹치는 워킹트리·슬라이스 경로 해소 및 사람 조정 안내, `run_failed` 항목은 `dismiss`로 숨기거나 보관된 대화의 작업 목록을 확인하라는 안내). `POST /api/inbox/dismiss`와 `restore`는 그 id를 건너뛰고 응답의 `skippedAfIds`에 적는다. **`run_failed`만 예외다.** `dismiss`는 그 실패를 본 것으로 적어 목록에서 없애고, `restore`는 그 표시를 지워 다시 보이게 한다. 둘 다 응답의 `updated`에 센다. 작업의 상태와 원장은 바꾸지 않고 `af`를 부르지 않는다. 이미 없어진 항목은 `skippedAfIds`에 적는다. 휴대폰은 허용 프로젝트의 항목만 닫는다. 허용되지 않은 프로젝트의 id는 없는 id와 똑같이 다룬다. 그 항목은 바꾸지 않고, `af:` 항목이면 `skippedAfIds`에 적는다. 읽기 전용 휴대폰은 `403 forbidden`이다.
- **프로젝트 제한 모바일 토큰(`allowed_project_ids` 비어 있지 않음).** 다른 프로젝트 항목, `project_id`가 비어 있거나 `NULL`인 DB 인박스 항목, 타 프로젝트 세션에 연결된 DB 인박스 항목은 읽기와 쓰기 모두 없는 항목과 같게 취급한다. `/api/inbox`·`/api/inbox/counts`·`/api/snapshot` 인박스·`/api/activity` 인박스·WS `inbox` 프레임·`inbox.*` 이벤트에서 빼며, `GET /api/inbox/:id`·`POST /api/inbox/:id/resolve`·`POST /api/inbox/:id/retry`는 없는 id와 바이트 단위로 같은 `404 inbox_item_not_found`를 반환하고 쓰기·이벤트를 만들지 않는다. `GET /api/inbox/:id`에서 소유자·제한 없는 모바일의 부재 id는 기존 `404 inbox_not_found` 계약을 유지한다. `POST /api/inbox/dismiss`·`POST /api/inbox/restore`는 해당 id를 `updated`에 세지 않고 건너뛰며, 허용 항목과 섞이면 허용 항목만 바꾼다. `POST /api/sessions/:id/respond`는 세션 단위 경로이므로 허용된 프로젝트 없는 세션의 질문 응답(`#2761`)은 세션 권한 규칙을 따른다. `mobile:readonly`의 `403`은 쓰기 요청에 적용되며 제한된 읽기 전용 토큰의 `GET`은 위와 같이 범위 필터링된다. 제한 없는 모바일·소유자·`af:`(`409 af_inbox_read_only` / `skippedAfIds`) 동작은 바꾸지 않는다.
- **작업 요청(`wreq-`, `#2631`, §54.5).** 계산 항목이 아니라 `inbox_items` 행이다. `POST /api/sessions/:id/respond`로만 닫는다. `POST /api/inbox/:id/resolve`, `retry`, `POST /api/inbox/dismiss`, `restore`는 `409 work_request_needs_answer`이고 쓰기 0이다.
- **턴이 기다리는 질문 (`#3380`).** 턴이 도는 세션 질문은 `POST /api/sessions/:id/respond`로만 닫는다. `POST /api/inbox/dismiss`와 `POST /api/inbox/:id/resolve`는 `409 session_request_needs_response`이고 쓰기 0이다.
- **일반 병렬 세션의 수정 파일 겹침 조기 경고와 비비밀 워크트리 설정 가드 (`D28-C5`).**
  - **Class A (영구, `AFDESK_B_OFF=1`에서도 유지):** `GET /api/projects/:id/worktree-conflicts`는 응답 필드 `projectId`, `baseRef`(해석된 프로젝트 기준 커밋 OID 또는 생략), `classA`, `activeSessionCount`, `conflicts`, `unmeasured`, `truncated`를 반환한다. 등록된 프로젝트 루트(`--show-toplevel`이 프로젝트 루트와 일치하며 상위 저장소로 탈출하지 않음)와 `git worktree list --porcelain -z`에 등록되고 `git-common-dir`가 일치하는 활성 세션(보관·삭제 제외)만 비교한다. 각 고유 `head`의 `own(head) = diff(merge-base(base_oid, head)..head)`를 선계산하고 `(own(head) ∪ uncommitted)`가 교차하는 쌍에 대해서만 쌍 `merge-base`로 커밋 변경을 걸러 `main` 전진·파생·미수정 세션의 오탐을 막으며, 커밋·미커밋 여부와 무관하게 양쪽 현재 파일 내용이 바이트 단위로 동일하면(비밀 경로 제외, 정상 비-ASCII 파일명 허용) 충돌에서 뺀다. 설정된 `default_branch` 조회 실패(`base_branch_missing`)나 공통 조상 부재(`no_common_ancestor`)는 `unmeasured`에 명시하고 커밋+미커밋 합집합이 워크트리당 2,000개를 초과하면 `truncated: true`를 반환한다. 같은 워크트리를 쓰는 대화는 git만으로 누가 고쳤는지 알 수 없으므로, 두 대화에 모두 끝난 파일 수정 기록(`items`의 `kind: "tool_call"`, `toolKind: "file_edit"`, `status: "completed"`)이 있는 미커밋 파일만 겹침으로 본다(`#5045`). 서로 다른 워크트리 충돌을 `sameWorktree: true` 쌍보다 먼저 정렬하며 프로바이더 이름 분기 없이 동일하게 동작하고 `run.done`과 `af` 원장에 개입하지 않는다. 응답 경로와 제목은 `af-redact`를 지나며 모든 모바일 토큰(`mobile:readonly`·`mobile:standard`, 범위 제한 여부 무관)은 `worktreePath`를 생략하고, 프로젝트 제한 토큰은 허용된 프로젝트 밖이나 없는 프로젝트에 동일하게 `404 project_not_found`를 반환한다. 스캔은 세션 100개, 워크트리당 경로 2,000개, 충돌 쌍 200개(초과 시에만 `truncated: true`), 쌍당 경로 100개, git 호출당 5초(격리 프로세스 그룹 `TERM`/`KILL` 종료·유한 리더 대기)·4 MiB, 프로젝트 전체 15초 데드라인(파일 해시·비교 루프 매 반복 검사)과 `(project_id, canonical_path)` 키 단일 실행(single-flight)으로 제한하며 오류는 `unmeasured`에 명시한다.
  - **Class B (삭제 가능, `AFDESK_B_OFF=1`이면 비활성화):** `.codeden/project.json`(또는 `.agentflow/project.json`)의 선택 필드 `setupFiles`(최대 32개)로 새 파생 워크트리에 복사할 비비밀 상대 경로를 지정한다. `AFDESK_B_OFF=1` 참조는 Class B `worktree_conflict.rs`에만 두며 비활성 시 아무 파일도 복사하지 않고 `disabled: true`를 반환하고, `project_config.rs`는 잘못된 `setupFiles`를 경고로만 기록해 `checks` 검증을 막지 않는다. 활성 상태에서도 비-ASCII 경로 세그먼트(macOS APFS Unicode 대소문자 접힘 우회 차단), `.env*`(백업 접미사 제거·소문자 변환 전 원문 정확 일치 템플릿 `.env.example`·`.env.sample`·`.env.template`만 예외), `*.env`, `secrets*`, `secret*`, `credentials*`, `.docker/config.json`, `.config/gh/hosts.yml`, `.cargo/credentials*`, `.pgpass`, `.vault-token`, `*.tfvars*`, `*.pem`, `*.key`, `id_rsa*`, `id_ed25519*`, `id_ecdsa*`, `id_dsa*`, `.npmrc*`, `.netrc*`, `.envrc*`, `.pypirc*`, `.git-credentials*`, `key.properties`, `*.p12`, `*.pfx`, `*.jks` 등 비밀 경로, 보호 디렉터리(`.git`, `.agent-flow`, `.ssh`, `.aws`, `.gnupg`, `.kube`, `.docker`, `node_modules`), 절대 경로, `..` 이동, 백슬래시, 제어 문자, 심볼릭 링크(원본·대상 루트 `(dev, ino)` 직접 고정·중간 디렉터리·파일, `O_NOFOLLOW`/`openat`), 하드링크(`nlink > 1`), 일반 파일이 아닌 항목, 비-Unix 플랫폼(`platform_unsupported`), `af-redact`가 비밀 패턴을 감지한 내용(`secret_content_detected`) 및 판정 불가 내용(`content_unverifiable`), 파일당 1 MiB·전체 4 MiB 초과 항목은 fail-closed로 거절하며 기존 대상 파일은 덮어쓰지 않고 쓰기 실패 시 불완전 파일을 `unlink_child_verified`로 정리한다. Unship 조건은 `server-rs/crates/af-desk-server/src/worktree_conflict.rs`의 `UNSHIP_TRIGGER`와 `ADR-0002 §2.3`에 기록한다.
- 이 계층을 지워도, 서버 DB를 지워도, 서버를 다시 띄워도 원장과 board는 같다. 서버를 다시 띄우면 계산 항목은 없어지고 루프가 다시 센다.

## 21. 등급 C·D의 계약 (M4)

| | 등급 A | 등급 C(cgroup 없는 Linux) | 등급 D(macOS) |
|---|---|---|---|
| 취소의 접수(표지), 새 실행의 거부, commit gate | 보증 | 보증. **gate를 못 잡으면 접수되지 않는다(3)**. gate 없이 공개하지 않는다(§2.3) | 같다. gate의 보유자는 보유자 기록으로 찾는다. 기록을 쓰기 전에 멈춘 보유자는 찾지 못한다(§0의 "그 밖". `af doctor`가 gate 파일을 연 프로세스를 보인다) |
| 프로세스 0 | 보증(워커의 후손) | **보증하지 않는다.** 하는 일: 영수증에 적힌 **워커 전용 프로세스 그룹**에 SIGTERM, 2초 뒤 SIGKILL. 그 뒤 워크트리에 cwd를 둔 프로세스 가운데 그 그룹 출신인 것 | 같다 |
| 워커의 프로세스 그룹 | 쓰지 않는다 | **승인 전에 만든다**: 자식이 `pre_exec`에서 `setpgid(0, 0)`. 영수증에 `pgid`와 그 리더의 시작 시각을 적는다. `--stdio inherit`이고 제어 터미널이 있으면 감독자가 `tcsetpgrp`로 포그라운드를 워커 그룹에 넘기고(그동안 SIGTTOU 무시), 끝나면 돌려받는다. **신호는 그 그룹에만 보낸다.** 세션 전체나 감독자 자신의 그룹에는 보내지 않는다. 보내기 전에 그 그룹의 리더가 영수증의 것과 같은지(또는 리더가 없고 구성원만 남았는지) 본다 | 같다 |
| 동결 | 보증 | 없다. "정지 기록 전 `frozen 1`"은 "워커 그룹에 SIGSTOP을 보냈다"로 바뀐다 | 같다 |
| lock 보유자 종료 | `/proc/locks` | `/proc/locks`(읽을 수 있으면. 아니면 등급 D와 같다) | 보유자 기록의 pid와 시작 시각이 살아 있는 프로세스와 맞을 때만 |
| 감시자의 유효성(§6.6) | `/proc/locks`, `/proc/<pid>/stat` | 같다(읽을 수 있으면) | `guard.pid`의 기록과 나이(150초)만 |
| 범위 안의 판정 | cgroup | 환경 변수 `AF_SCOPE_LEAF`(속일 수 있다. 관례다) | 같다 |
| cgroup 쓰기 차단, 시작 범위 | Landlock, cgroup | 해당 없음(시작 전 취소는 묘비와 starter 자신의 확인까지) | 해당 없음 |

- `af-board/1`의 `scope.grade`와 `af doctor`가 등급을 낸다. 등급 C·D에서 `af abort`의 출력에는 `"guarantee":"best_effort"`가 붙는다.
- **약속의 문구**(제품과 화면이 그대로 쓴다): "이 환경에서는 취소 뒤에 남는 프로세스가 없다는 것을 보증하지 않습니다. 취소는 접수되고, 새 실행은 막히고, 알려진 프로세스는 끝냅니다."
- 등급 C·D의 설치는 M0–M3의 행렬을 "통과"와 "한계"로만 닫는다. "한계"로 적을 수 있는 칸은 `M4.md` §5의 목록뿐이다. 등급마다의 준비물과 관측 함수는 `M4.md` §5.1이다.

## 22. 게이트의 관찰 모드 (M6)

프로필의 게이트에 선택 필드 `mode`를 더한다.

```yaml
gates:
  - id: e2e
    command: [npx, playwright, test]
    mode: observe          # observe | enforce. 생략하면 enforce (지금의 동작)
    timeout_s: 900
```

- 기한의 열쇠는 **`timeout_s`**다(기준 코드의 닫힌 스키마와 verify 로더가 받는 이름이다. `af:af-decl/src/profile.rs`, `af:af-cli/src/verify.rs`). `timeout`이라고 쓰면 거절된다.
- `observe`: 게이트를 돌리고 영수증과 `evidence.verify`에 결과를 적지만, **스택의 결과 계산에서 완전히 뺀다.** `fail`, `unavailable`, 시간 초과, 영수증 없음 어느 것도 스택을 `fail`이나 `error`로 만들지 않는다(지금의 `required: false`는 시간 초과와 영수증 없음에서 `error`가 된다, `af:af-evidence/src/gate.rs:16-19`). `rerun_on_fail`도 하지 않는다.
- **관찰 게이트는 필수 게이트의 checkout을 건드리지 못한다.** 기준 코드의 `run_stack`은 게이트를 모두 돌린 뒤 공유 checkout의 트리를 검사해, 달라졌으면 집계와 무관하게 `invalid`로 판정한다. 그래서 순서를 정한다: (1) `enforce` 게이트를 전부 돌린다 (2) **트리 검사와 스택의 판정을 확정한다** (3) 그 뒤에 `observe` 게이트를 **따로 만든 버려도 되는 checkout**(같은 sha)에서 돌린다. 관찰 게이트가 파일을 쓰거나 지워도 (2)의 판정은 변하지 않는다.
- 영수증의 그 게이트 항목에 `"mode":"observe"`가 남는다. `af status --run <run> --summary`의 출력에 `observed: [{gate, outcome, flaky}]`를 더한다.
- `observe`에서 `enforce`로 올리는 것은 프로필 파일의 변경이고 사람이 한다. af가 스스로 올리지 않는다. 내리는 것(`enforce` → `observe` → 삭제)도 사람이 한다(DESIGN §3.6).
- `mode`가 있는 프로필을 옛 판의 af가 읽으면 거절한다(모르는 필드). 그 프로필은 kit에 `afdesk/4`가 있는 저장소에서만 쓴다(§14).

## 23. 설치본의 배치와 갱신 (M5)

- **기계 층.** 설치본은 진입 실행 파일 `af`를 판마다 다른 디렉터리에 둔다: `<state>/install/<version>-<해시 앞 8자>/af`(와 `afx` 링크). `<state>/install/current`가 지금 판을 가리킨다. `tools.lock.json`의 `af.path`는 **판 디렉터리의 실제 경로**다(`current`를 거치지 않는다).
- **프로젝트 층.** 저장소의 kit(`<common>/agent-flow/kit/`)는 기계 층을 갱신해도 **바뀌지 않는다.** 그 저장소의 run은 kit의 판으로 계속 돈다(relay, §14). 일시정지된 run도 그 kit로 재개된다. 그래서 기계 층의 옛 판 디렉터리는 "그 판으로 떠 있는 프로세스"가 없으면 지워도 된다(끝나지 않은 run이 있어도 된다. 그 run에 필요한 실행 파일은 저장소의 kit에 있다).
- **기계 층의 갱신.** 새 판을 새 디렉터리에 푼다 → `af tools resolve --af <새 경로>` → `current`를 바꾼다. 옛 판의 디렉터리는 그 실행 파일로 떠 있는 감독자·감시자가 없을 때 지운다(영수증의 `supervisor`와 `guard.pid`가 살아 있고 그 실행 파일이 그 디렉터리의 것이면 남긴다).
- **갱신 뒤.** 앱과 `af doctor --all`이 저장소마다 kit의 판 차이를 보인다(`kit.differs_from_machine`). 올리는 것은 `af install --project <id> | --all`이고, **끝나지 않은 run이 있는 저장소는 올리지 않는다**(78 `kit_upgrade_blocked`. run이 끝나거나 취소된 뒤에 올린다. `--all`은 그런 저장소를 건너뛰고 목록을 낸다). 판이 달라도 kit에 필요한 단계(`afdesk/<n>`)가 있으면 그 저장소는 계속 쓸 수 있다. 단계가 모자랄 때만 그 동사가 78(`kit_too_old`)이다(예: `afdesk/5` 커스텀 PR 조합은 `afdesk/5`, 커스텀 `disposition: report` 조합은 `afdesk/12`가 필요하나 내장 7종 그래프는 `afdesk/1..4` kit에서도 계속 쓸 수 있다).
- **되돌리기.** 기계 층을 옛 판으로 되돌리려면 `current`와 `tools.lock.json`을 옛 판으로 돌린다. **전제**: `af doctor --all`에서 kit의 단계가 옛 판이 아는 것보다 높은 저장소가 없다(옛 판은 그 저장소의 원장을 읽지 못한다; `afdesk/5` 커스텀 조합 run이 있는 저장소를 `afdesk/4` 이하로, `afdesk/12` 커스텀 `disposition: report` run이 있는 저장소를 `afdesk/11` 이하로 내리려 할 때도 동일하게 적용된다). 있으면 되돌리기 전에 그 저장소의 run을 끝내고 kit를 내린다(`af install --project <id>`를 옛 판으로 부른다. 끝나지 않은 run이 있으면 78). 이 전제를 어긴 채 되돌린 경우에도 그 저장소의 `af abort`는 된다(읽지 못하는 원장은 끝 표지의 길, §14).
- 갱신은 사람이 시작한다. 자동으로 내려받아 바꾸지 않는다. 데스크톱은 새 판이 있다는 것만 알린다.

### 23.1 Desk 서버의 판 배치와 자동 복귀 (`#2575`, 상위 `#2564`)


§30.1의 한도 정책 분리를 지원하지 않는 판으로 복귀할 때는 배포 도구가 기존 서버를 멈추고 아래의 DB 호환성과 §30.1의 설정 변환을 모두 확인한 뒤 구형 서버를 시작한다. 수동 복귀에도 같은 조건을 적용한다. 확인에 실패하면 구형 서버를 시작하지 않는다. 이 절차로 DB 복원 금지 조건을 완화하지 않는다.
> **승인됨(2026-12-22). 구현됨. 실제 VM에서는 확인 전이다.** 소유자가 `#2599`의 초안과 결정 6가지를 승인했다([승인 기록](https://github.com/chonamdoo/agentflow-desk/issues/2575#issuecomment-7946845525), `#2575#issuecomment-7946845525`). ① 이 절과 §38의 5번을 정식 계약으로 한다. ② DB를 바꾼 판을 확정한 뒤에는 옛 백업으로 되돌리지 않는다. ③ 서버가 멈춘 동안 모바일 알림이 오지 않는 것을 받아들인다. ④ GCP에 배포할 때마다 IAP SSH 방화벽 규칙을 잠깐 열고 끝나면 닫는다. ⑤ DB 구조가 같으면 `#2574`의 거절 기능이 없는 옛 판으로도 자동 복귀한다. ⑥ `deploy`는 `main`에서 만든 더 새 판만 받는다. 선행 `#2574`(모르는 DB 거절)는 PR `#2603`으로 병합됐다. `#2576`(호스트 명령)은 PR `#3029`, `#2577`(배포 결과 API)은 PR `#3085`, `#2578`(배포 결과 화면)은 `#2577`에 합쳐져 PR `#3098`로 병합됐다. `[미확인]` 실제 VM과 실제 systemd에서 한 배포. 배포 결과의 표지 `updates.server_deployment`는 그 확인 전까지 꺼 둔다(§38의 5번).

위의 배치는 `af`의 것이다. 이 절은 **Linux VM의 Desk 서버**(`af-desk-server`)만 다룬다. Mac 앱과 모바일 앱, `af` 자체의 판 교체는 다루지 않는다. 모델을 부르지 않으므로 어느 프로바이더를 써도 결과가 같다. 배포 코드는 프로바이더와 모델 이름을 읽지 않는다.

**용어.** *고른 판*은 `current` 링크가 가리키는 판, *새 판*은 이번에 올리는 판이다. *돌아갈 판*은 기록의 `fallback.release`이고, *복귀*는 돌아갈 판을 다시 고르는 것이다. *확정*은 고른 판이 정상으로 답한다고 인정하는 것이다(§23.1.5). *멈춤*(`halted`)은 서버를 띄우지 않고 사람을 기다리는 상태다.

#### 23.1.1 이 계약 전의 설치 방법 (2026-12-22 코드로 확인)

| 대상 | 사실 | 근거 |
|---|---|---|
| GCP VM | `cloud-host.sh up`이 소스를 VM에 올려 빌드하고 `af`, `af-desk-server`, `af-desk-host`를 `/usr/local/bin`에 덮어쓴다. 이전 판이 남지 않는다 | `deploy/vm/gcp/cloud-host.sh:536` |
| 마이그레이션 | `provision.sh`가 `/usr/local/drizzle`로 복사한다. 옛 파일을 지우지 않는다 | `deploy/vm/provision.sh:186` |
| AWS VM | 설치 스크립트가 없다. 예행연습에서는 사람이 빌드해 넣었다 | `docs/evidence/135/ev3-aws-seoul-ubuntu2404.md:199` |
| 이미 등록된 VM | `up`을 다시 불러도 상태만 확인하고 끝난다. 갱신 경로가 없다 | `deploy/vm/gcp/cloud-host.sh:393` |

`[미확인]` 지금 켜져 있는 VM이 있는지, 그 VM에 어떤 파일이 있는지는 저장소에서 알 수 없다. `#2576`은 확인하지 않고 끝났다. 첫 전환 전에 그 VM에서 확인한다.

#### 23.1.2 배치

| 경로 | 내용 | 권한 |
|---|---|---|
| `/opt/afdesk/releases/<version>-<묶음 SHA-256 앞 8자>/` | `af-desk-server`, `af-desk-host`, `drizzle/`, `release.json` | `root:root`, 쓰기는 root만 |
| `/opt/afdesk/current` | 고른 판을 가리키는 링크 | root |
| `/usr/local/bin/af-desk-server`, `/usr/local/bin/af-desk-host` | `/opt/afdesk/current/` 아래 같은 이름을 가리키는 링크 | root |
| `/var/lib/afdesk/deploy/record.json` | 배포 기록. 비밀값과 경로를 넣지 않는다 | `0644` |
| `/var/lib/afdesk/deploy/server-hold` | 있으면 서버를 띄우지 않는다 | `0644` |
| `/data/deploy-backups/<배포 id>.db` | 배포 전 DB 백업. §26.4 (가) 재해 복구 사본처럼 비밀이 든 파일로 다룬다 | `afdesk:afdesk`, 폴더 `0700`, 파일 `0600`. SHA-256은 root가 쓰는 배포 기록에 둔다 |

- `release.json`은 `schema`, `version`, `gitSha`, `target`(CPU 종류), `migrations`(이름과 SHA-256), `files`(파일별 SHA-256), `buildNumber`를 가진다. `hostctl`은 해시를 파일에서 다시 계산해 비교한다. `buildNumber`는 `git rev-list --count --first-parent <gitSha>` 값이고 묶음은 `main`의 커밋에서만 만든다. VM에는 git 이력이 없어 이 값은 다시 계산하지 못한다. 실수를 막는 값이고 보안 경계가 아니다.
- 서버와 `af-desk-host`는 항상 같은 판이다. `af-desk-host host restore`와 `host adopt`도 DB를 열기 때문이다. `server-hold`는 이 두 명령을 막지 않는다. 두 명령은 이미 `desk.server.lock`으로 서버와 겹치지 않고(`server-rs/crates/af-desk-server/src/host_adopt.rs:411`), `hostctl`은 판을 고르기 직전에 DB를 다시 잰다.
- `afdesk-server.service`는 `/opt/afdesk/current/af-desk-server`를 실행하고 `--migrations-dir /opt/afdesk/current/drizzle`을 넘긴다. 넘기지 않으면 서버가 작업 폴더의 `drizzle/`을 먼저 찾는다. 유닛에 `ConditionPathExists=!/var/lib/afdesk/deploy/server-hold`를 더한다.
- `server-hold`는 서버만 막는다. `/run/afdesk/start-ok`는 그대로 두므로 `afdesk-root.service`와 `afdesk-reconcile-all.timer`는 계속 돈다.
- 판 디렉터리는 자동으로 지우지 않는다. 배포가 확정되면 기록이 가리키지 않는 백업을 지운다.
- **첫 전환.** `current`가 없으면 `deploy`는 `layout_not_initialized`로 거절한다. `provision.sh`가 지금의 두 실행 파일과 `/usr/local/drizzle`을 첫 판으로 옮긴다. 서버를 멈추고 진행 중인 run이 0건일 때만 한다. `cloud-host.sh up`도 서버의 두 실행 파일을 이 배치로 설치한다. 첫 판의 커밋을 모르면 `gitSha`는 `null`, `buildNumber`는 `0`이다. 이때 첫 `deploy`는 `release_not_newer`로 걸러지지 않으므로 사람이 더 새 판인지 확인한다. 유닛 교체는 `deploy/vm/README.md`의 유닛 갱신 규칙을 따른다.

#### 23.1.3 명령과 권한

| 명령 | 하는 일 |
|---|---|
| `afdesk-hostctl deploy --release <묶음 파일> --sha256 <값>` | 새 판을 올린다 |
| `afdesk-hostctl rollback` | 돌아갈 판을 고른다. DB 구조가 같을 때만 된다 |
| `afdesk-hostctl rollback --restore-db` | 멈춤 상태에서 백업을 복원하고 돌아갈 판을 고른다 |
| `afdesk-hostctl deploy-recover` | 끊긴 배포를 정리한다. 여러 번 불러도 결과가 같다 |
| `afdesk-hostctl status [--json]` | 기존 필드에 `deploy`를 더한다 |

- 앞의 네 명령은 **root 관리자만** 실행한다. `/etc/sudoers.d/afdesk-hostctl`에 넣지 않는다. 에이전트가 `afdesk`로 돌기 때문에, 넣으면 에이전트가 서버를 바꿀 수 있다.
- **root는 DB와 `af`를 직접 열지 않는다.** `af status`, 백업(`VACUUM INTO`), 구조 지문, `host restore`는 `afdesk` 사용자로 실행한다. `HOME=/home/afdesk`, `XDG_RUNTIME_DIR=/run/user/<uid>`를 넘기고 DB 위치는 `/home/afdesk/.agentflow-desk`로 고정한다. root로 실행하면 `af`가 다른 원장(`/root/.local/state/agent-flow`)을 읽어 run을 0건으로 보고, root가 만든 DB·`-wal`·`-shm`을 서버가 열지 못한다.
- 배포는 systemd 시스템 유닛으로 돈다. SSH가 끊겨도 계속된다. 그 프로세스가 비정상으로 끝나면 유닛이 `deploy-recover`를 부른다.
- 부팅 가드와 `adopt-commit`은 **모드에 `boot-hold` 쓰기 → `deploy-recover` → `start-ok` 쓰기** 순서로 부른다. 순서가 바뀌면 복구하지 않은 판이 뜬다. 부팅 가드 때는 `start-ok`도 user systemd도 없으므로 서버가 없다. 그래서 `MainPID`를 묻지 않고, 고른 판은 `start-ok` 뒤에 systemd가 띄운다.
- 배포, 복귀, 복구, `resume`, `provision.sh`는 같은 `flock` 하나를 잡는다. 못 잡으면 `deploy_in_progress`로 거절한다. `resume`은 기록의 `phase`가 `settled`나 `halted`가 아닐 때도 `deploy_in_progress`로 거절한다. `hostctl`이 죽으면 잠금은 풀리지만 배포는 끝나지 않았기 때문이다. 기록 파일이 없으면 배포한 적이 없는 것이므로 `resume`과 복구는 지금처럼 동작한다.
- 종료 코드: `0` 요청한 판을 골랐다(`deploy`의 확정, 사람이 부른 `rollback`의 성공), `1` 거절 또는 취소, `2` 사용법 오류, `3` 새 판이 실패해 자동 복귀, `4` 멈춤.
- GCP VM에서 root로 들어가는 길은 `cloud-host.sh up`과 `cloud-host.sh deploy`가 도는 동안만 여는 IAP 방화벽 규칙뿐이다(`deploy/vm/gcp/cloud-host.sh:388`). `cloud-host.sh deploy`는 이 규칙을 열고 `afdesk-hostctl deploy`를 부른 뒤 닫는다.

#### 23.1.4 상태와 전이

기록은 임시 파일 → `fsync` → `rename` → 폴더 `fsync` 순서로 쓴다. **기록을 먼저 쓰고, 링크를 바꾸고, `server-hold`를 지우고, 마지막에 유닛을 띄운다.** 끝을 적는 기록(`settled`, `halted`)만 이 동작을 모두 마친 뒤에 쓴다. 서버는 `server-hold`가 없을 때만 뜬다.

| `phase` | 뜻 | 이때 끊기면(프로세스 종료, 재부팅) |
|---|---|---|
| `prepared` | 묶음을 검사하고 풀었다. 고른 판이 돈다 | 취소 |
| `stopping` | `server-hold`를 만들고 서버를 멈춘다. 멈춘 뒤 run 0건을 다시 확인한다. `rollback`은 여기서 시작하고, DB 복원과 지문 비교도 여기서 한다 | 취소 |
| `backed_up` | DB 백업을 확인했다 | 취소 |
| `starting` | 새 판을 고른다고 기록했다. **이 기록 뒤에만 새 판이 뜬다** | 실패로 본다. §23.1.6 |
| `returning` | 돌아갈 판을 고른다고 기록했다. **이 기록 뒤에만 돌아갈 판이 뜬다** | 돌아갈 판 선택을 이어서 끝낸다 |
| `settled` | 끝났다. `server-hold`가 없다 | 그대로 |
| `halted` | 멈췄다. `server-hold`가 있다 | 그대로. 재부팅해도 서버는 뜨지 않는다 |

- `deploy`는 `prepared → stopping → backed_up → starting`으로 간다. `rollback`은 어디서 부르든 `stopping → returning`이다. 실패한 `returning`은 언제나 멈춤이다.
- 끝난 배포의 `result`는 `confirmed`(새 판을 골랐다), `rolled_back`(돌아갈 판을 골랐다), `cancelled`(고른 판을 바꾸지 않았다) 중 하나다. `rolled_back`은 `kind`가 `deploy`면 자동 복귀, 아니면 사람이 되돌린 것이다. `halted`는 `result`가 `null`이고 `reason`이 있다.
- **취소**는 링크를 바꾸지 않고 시작 전 상태로 돌아가는 것이다. `settled`에서 시작했으면 `server-hold`를 지우고 고른 판을 띄운 뒤 §23.1.5의 확정 조건으로 확인한다. 확인하지 못하면 `verified: false`로 끝낸다. 멈춤에서 시작했으면 **다시 멈춤이다.**
- `server-hold`를 지워도 systemd는 멈춘 유닛을 스스로 띄우지 않는다. `hostctl`이 `reset-failed` 뒤에 `start`를 부른다. `reset-failed`가 없으면 새 판이 짧은 시간에 여러 번 죽었을 때 systemd가 돌아갈 판의 시작도 거절할 수 있다.
- **멈춤에서 시작한 `returning`은 `server-hold`를 지우기 전에 모드를 `boot-hold`로 바꾼다.** 실패한 판이 이미 밖으로 메시지를 보냈거나 DB를 복원했을 수 있으므로 사람이 확인하고 `resume`한다.
- `boot-hold`에서는 `/readyz`가 `503`이라 확정하지 않는다. 재부팅 뒤에도 모드는 `boot-hold`다. 돌아갈 판을 고르고 `rolled_back`, `verified: false`로 끝낸다.
- 기록을 읽을 수 없으면 `halted`(`record_unreadable`)다. `settled`가 아닌 기록의 `dataVolumeSerial`이 지금 볼륨과 다르면 `halted`(`data_volume_changed`)다. 두 경우 모두 기록의 `fallback`이 지금 DB의 것이 아닐 수 있으므로 비운다. 그래서 `rollback`은 거절하고 `deploy`만 받는다.
- `quarantine`과 `adopting`에서는 복구하지 않고 기록과 `server-hold`를 그대로 둔다.

기록 필드: `schema`(1), `deployId`, `kind`(`deploy` \| `rollback` \| `restore_db`), `startedFrom`(`settled` \| `halted`), `phase`, `result`, `reason`, `verified`, `target`, `fallback`, `dataVolumeSerial`, `startedAt`, `updatedAt`. 고른 판은 링크가 말하므로 기록에 따로 두지 않는다.

**`fallback`은 `{release, fingerprint, backup}` 한 묶음이다.** 같은 순간에 잰다. 복귀, `rollback`, 복원은 모두 이 묶음만 읽는다. **`backup`이 있으면 앞 배포가 아직 끝나지 않은 것이다.** 위의 두 `halted`를 빼면 바뀌는 때는 둘뿐이다.

1. **`starting`을 기록할 때.** `backup`이 비어 있으면 고른 판, 멈춘 뒤 잰 지문, 방금 만든 백업으로 새로 쓴다. 남아 있으면 그대로 둔다. 지금 DB는 실패한 판이 바꾼 것일 수 있다.
2. **확정이나 `returning`을 기록할 때.** `backup`을 비운다. 고른 판이 그 뒤에 쓴 데이터를 옛 백업으로 덮지 않는다.

예: v1에서 v2를 확정하고 v3이 실패하면 `fallback.release`는 v2다. v2로 복귀한 뒤에는 고른 판과 같아서 v1로 `rollback`할 수 없다(`no_previous_release`). 더 옛 문제는 고친 판을 올려 푼다.

#### 23.1.5 시작 조건과 확정

**시작 조건.** 하나라도 아니면 아무것도 바꾸지 않고 거절한다.

| 조건 | 거절 코드 |
|---|---|
| `current`와 첫 판이 있다 | `layout_not_initialized` |
| 묶음의 SHA-256, 파일별 SHA-256, CPU 종류가 맞다. 묶음 안에 링크와 `..` 경로가 없다. 같은 묶음이 이미 있으면 그대로 쓴다 | `release_invalid` |
| 호스트 모드가 `normal`이다. 멈춤에서 부른 `rollback`은 `boot-hold`도 된다 | `host_mode_not_normal` |
| `deploy`: 새 판의 `buildNumber`가 고른 판보다 크다. 멈춤에서는 같은 판도 된다. 옛 판으로 가는 길은 지문을 비교하는 `rollback`뿐이다 | `release_not_newer` |
| `rollback`: `fallback`이 있고 고른 판과 다르다. 멈춤에서는 같아도 된다 | `no_previous_release` |
| `rollback --restore-db`: `fallback.backup`이 있다. 확정했거나 복귀한 뒤에는 비어 있다 | `restore_not_allowed` |
| 끝나지 않은 배포가 없다 | `deploy_in_progress` |
| `af status --all --board`에서 진행 중인 run이 0건이다. 읽지 못하면 0건으로 보지 않는다 | `active_runs` |
| `deploy`: DB에 적용된 마이그레이션을 새 판이 모두 안다. 판정은 `#2574`와 똑같고 아래에 적는다. 서버를 멈추기 전에 먼저 거르는 확인이다 | `unknown_migration` |
| 백업을 둘 공간이 DB 크기의 2배보다 크다 | `insufficient_space` |

- **`unknown_migration`의 판정은 `#2574`와 똑같다.** 서버가 여는 DB를 배포 명령이 거절하지 않고, 서버가 거절하는 DB를 배포 명령이 통과시키지 않는다. 판정 함수는 `unknown_migrations`(`server-rs/crates/af-desk-db/src/migrate.rs:323`) 하나를 함께 쓴다. 서버는 `reject_unknown_migrations`(`server-rs/crates/af-desk-db/src/migrate.rs:279`)를 거쳐 이 함수를 부른다. 새 권한이나 자동 동작은 없다.
  - 이름이 새 판의 목록에 있으면 아는 것이다. 폐기된 마이그레이션 6개(`RETIRED_MIGRATIONS`, `server-rs/crates/af-desk-db/src/migrate.rs:18-25`)도 아는 것으로 본다.
  - 이름이 없는 옛 줄(`name IS NULL`)은 세지 않는다.
  - 이름이 바뀐 마이그레이션은 해시로 찾되 하나씩만 짝지운다. 이미 이름으로 맞은 마이그레이션의 해시는 다시 쓰지 않는다.
- 확인과 멈춤 사이에 run이 시작될 수 있다. 그래서 서버를 멈춘 뒤 다시 세고, 0건이 아니면 취소한다.
- 세션과 봇의 진행 중인 턴은 배포를 막지 않는다. 일반 재시작과 같이 끊기고 기존 부팅 복구가 정리한다. `hostctl`은 시작 전에 이 사실을 출력한다.
- 서버가 멈췄다는 것은 유닛의 `MainPID`가 0, `<home>/desk.server.lock`의 소유 프로세스가 없음, 포트 4317·4327을 듣는 프로세스가 없음을 모두 뜻한다. **증명하지 못하면** `starting`을 기록하기 전에는 취소하고, 기록한 뒤에는 `server-hold`를 둔 채 멈춘다(`stop_failed`).

**확정.** 판을 띄운 뒤 120초 안에 아래가 **연속 3회** 참이면 확정한다. 5초 간격으로 묻고 응답은 3초까지 기다린다.

1. `/readyz`가 `200`이고 `ready`가 `true`다.
2. `version`이 고른 판의 `release.json`과 같다.
3. 유닛의 `MainPID`가 살아 있고, 실행 파일이 고른 판 디렉터리의 것이고, 4317을 듣는 프로세스가 그 PID다.
4. 세 번 모두 PID와 `instanceId`가 같다. 바뀌면 0부터 다시 센다.

`version`만으로는 부족하다. 값이 상수(`server-rs/crates/af-desk-server/src/config.rs:15`)라 다른 빌드도 같은 번호를 낸다. 서버가 멈춘 사이에 다른 프로세스가 포트를 잡고 대신 답할 수도 있다.

#### 23.1.6 실패와 복귀

새 판이 확정되지 못하면 `server-hold`를 만들고, 서버를 멈추고, 멈춘 것을 §23.1.5의 세 가지로 확인한 **뒤에** DB를 `fallback.fingerprint`와 비교한다.

| 새 판과 돌아갈 판의 마이그레이션 목록 | DB 구조 지문 | 처리 |
|---|---|---|
| 같다 | 같다 | 돌아갈 판으로 **자동 복귀** |
| 같다 | 다르다 | 멈춤(`db_changed`) |
| 다르다 | 같거나 다르다 | 멈춤(`migration_present`) |

- **구조 지문**은 `sqlite_master`의 `type`, `name`, `tbl_name`, `sql`(`sqlite_`로 시작하는 이름 제외), `PRAGMA user_version`, `__drizzle_migrations`의 이름과 해시를 정렬해 만든 SHA-256이다. 언제나 서버를 멈춘 뒤에 잰다.
- 목록만 비교하면 부족하다. 서버는 마이그레이션 없이도 표와 열을 만든다(`server-rs/crates/af-desk-db/src/migrate.rs:839`의 `finish_schema`).
- **알려진 한계.** 세 표는 기동할 때가 아니라 처음 쓸 때 생긴다: `conversation_recall_audit`(`server-rs/crates/af-desk-db-sessions/src/conversation_recall.rs:347`), `runner_stream_checkpoints`·`runner_stream_digests`(`server-rs/crates/af-desk-db-base/src/write_realtime.rs:80`). 새 판에서 처음 쓰이면 지문이 달라져 자동 복귀 대신 멈춘다. 안전한 쪽으로 틀린다. 비교에 예외를 두지 않는다. 세 표를 `finish_schema`에서 만들게 옮기면 없어진다. 아직 옮기지 않았다.
- 자동 복귀는 배포 하나에 **한 번**이다. 돌아간 판도 120초 안에 확정되지 않으면 멈춘다(`return_failed`). 그래서 두 판을 오가지 않는다.
- 자동으로 DB를 복원하지 않는다.
- 확정한 뒤 생긴 문제는 자동으로 되돌리지 않는다. 사람이 `rollback`을 실행한다. 지문이 다르면 취소(`db_changed`)한다. 확정한 뒤의 복원은 거절한다. 그동안 쌓인 데이터를 잃기 때문이다. 이때는 고친 판을 올리거나 `deploy/vm/RESTORE-DRILL.md`를 따른다.

**멈춤에서 사람이 고를 수 있는 것**

| 선택 | 조건 | 결과 |
|---|---|---|
| `deploy`로 고친 판을 올린다 | §23.1.5 | 성공하면 확정. 실패하면 위의 표를 다시 따른다 |
| `rollback` | 지문이 `fallback.fingerprint`와 같다. 다르면 다시 멈춤이다 | 돌아갈 판. `boot-hold`로 뜬다 |
| `rollback --restore-db` | `fallback.backup`이 있다 | 돌아갈 판. `boot-hold`로 뜬다. 백업 뒤에 쓴 데이터는 사라진다 |

**복원 순서.** `server-hold`는 처음부터 끝까지 둔다.

1. 서버가 멈춘 것을 확인하고, 백업의 SHA-256을 기록과 비교한다.
2. 모드를 `boot-hold`로 바꾼다.
3. **돌아갈 판의** `af-desk-host host restore --backup <백업 경로>`를 부른다. `AFDESK_MIGRATIONS_DIR=<돌아갈 판>/drizzle`을 넘긴다. 이 명령은 복원할 DB에 마이그레이션을 적용하므로(`server-rs/crates/af-desk-db-base/src/storage_maintenance.rs:1302`) 새 판의 것을 쓰면 안 된다.
4. 지문을 `fallback.fingerprint`와 다시 비교한다. 다르면 다시 멈춤(`restore_mismatch`)이다.
5. `returning`을 기록하고 돌아갈 판을 고른다. 그 뒤는 `rollback`과 같다.

- 5번 전에 끊기면 멈춤으로 돌아가고 `backup`이 남아 있다. 같은 명령을 다시 부르면 된다.
- DB만 바뀐 채 끊긴 뒤 사람이 `resume`해도, 돌아갈 판은 다시 `boot-hold`로 뜬다. 고친 판의 `deploy`는 `normal`이 필요하므로 사람이 `resume`한 뒤에만 복원한 DB를 연다. 이 `deploy`는 막지 않는다. 막으면 `restore_mismatch`에서 나갈 길이 없다.
- 복원은 §26.4의 정화를 그대로 적용한다: 활성 `estop` 값은 1회성 이행 함수로 정리(`#5237` PR 3 발효; 전환 전 구버전만 유지), `estop_epoch` 상향, 미결 승인 무효, 루틴 일시정지, 잊은 기억의 철회 유지.
- 철회 표(`bot_memory_tombstones`)에 열이 더해진 DB 위에 백업을 복원하면, 돌아갈 판의 `host restore`가 철회 기억을 읽고 지문은 백업 때와 같다. `server-rs/crates/af-desk-server/tests/host_cli.rs`의 `restoring_the_deploy_backup_over_a_newer_schema_keeps_forgotten_notes_forgotten`이 이 경우를 시험한다. `[미확인]` 철회 표의 이름이 바뀌거나 표가 없어진 구조. 복원이 실패하거나 지문이 다르면 멈춤을 유지한다.

**개발 규칙.** 앞 판이 읽지 못하는 데이터를 쓰는 변경은 구조가 그대로여도 마이그레이션을 하나 넣는다. 지문은 값의 형식이 바뀐 것을 알 수 없다.

#### 23.1.7 알림

서버가 멈춘 동안에는 INBOX와 모바일 알림을 보낼 수 없다. 배포를 시작한 사람에게 명령의 종료 코드와 오류 출력, `afdesk-hostctl status`, 시스템 로그로 알린다. 서버가 다시 뜨면 §38의 배포 결과로 보인다. 서버 밖에서 보내는 알림은 이 계약에 없다.

#### 23.1.8 대안

| 대안 | 장점 | 단점 | 판정 |
|---|---|---|---|
| **A. 판 디렉터리와 링크, `hostctl`이 감시** | 죽은 서버와 무관하게 되돌린다. §23의 `af` 배치와 같은 모양이다 | 서버가 멈추는 시간이 있다 | 채택 |
| B. 실행 파일을 덮어쓰고 `.bak`을 둔다 | 바꿀 것이 적다 | 마이그레이션 파일과 `af-desk-host`가 다른 판으로 섞인다 | 제외 |
| C. 두 판을 함께 띄우고 요청을 넘긴다 | 멈추는 시간이 짧다 | 두 프로세스가 한 SQLite와 `desk.server.lock`을 쓴다. "두 판이 동시에 뜸"이다 | 제외 |
| D. 실패하면 DB까지 자동 복원 | 마이그레이션이 있어도 자동이다 | 데이터를 사람 확인 없이 잃는다. 소유자 결정(`#2564` 2번)과 어긋난다 | 제외 |

#### 23.1.9 모델과 부류

모델은 `design/model/src/bin/server_release_model.rs`다. 판 네 개로 사람의 조작 3번까지(3,577,970상태, 9,104,080전이)와 재부팅 2번까지(803,569상태, 2,050,206전이)를 따로 탐색한다. 둘 다 반례 0, 순환 0이다. 도달 가능성 23/23, 변이 36/36이다. 변이와 성질의 전체 표는 `design/model/README.md`에 있다.

| `#2575`의 반례 | 성질 | 끄면 반례가 나오는 장치 |
|---|---|---|
| 옛 판이 새 DB를 엶 | `D1`, `M1` | 멈춘 뒤의 지문 비교, `fallback`을 한 묶음으로 바꾸는 규칙, `release_not_newer`, 복원한 뒤의 `returning` 기록 |
| 두 판이 동시에 뜸 | `P1`, `S1` | 멈춤 확인, `stop_failed`, `server-hold` |
| 복귀 반복 | `R1` | 실패한 `returning`은 멈춤 |

모델 밖: `fsync`와 `rename`의 내구성, systemd의 조건 검사, 지문 계산, 처음 쓸 때 생기는 표, 값 형식만 바뀐 데이터, 묶음 검사와 `buildNumber`의 정확성, `unknown_migration`, 복원 뒤의 재비교. `deploy/vm/test-release.py`는 지문 계산, 묶음 검사, `buildNumber`의 비교와 기록을 시험한다. `unknown_migration`과 `restore_mismatch`의 처리는 가짜 `af-desk-host`로 시험한다. 실제 `af-desk-host`의 `unknown_migration` 판정과 복원 뒤의 지문 일치는 `server-rs/crates/af-desk-server/tests/host_cli.rs`가 시험한다. `cloud-host.sh`의 `buildNumber` 계산은 `deploy/vm/test-gcp.sh`가 시험한다. 처음 쓸 때 생기는 표와 값 형식만 바뀐 데이터는 시험하지 않는다. §23.1.6의 알려진 한계와 개발 규칙을 따른다. `[미확인]` 전원이 끊길 때 `fsync`와 `rename`의 내구성, 실제 systemd의 조건 검사.

| 대상 | 부류 |
|---|---|
| 판 배치, 기록과 전이, DB 비교, `server-hold`, 확정의 프로세스 확인 | Class A |
| 120초, 5초, 3초, 3회 | Class B. 값을 바꿔도 전이표는 같다 |

배포 도구가 같은 전이와 DB 비교를 제공하면 `hostctl`의 배포 명령을 지운다. 이때 판 배치와 `#2574`의 DB 거절은 남긴다.

## 24. 소소한 동사와 시험 훅 (M1 이후에 더하는 것)

| 동사 | 뜻 | 단위 |
|---|---|---|
| `af scope end --role <pm\|orchestrator> --project <id\|global>` | 그 역할 범위를 끝낸다(사람만) | M2 |
| `af scope init --delegate` | 사용자 서비스 `afdesk-root.service`를 두고 그 cgroup 아래를 뿌리로 고정한다(`M4.md` K16) | M4 |
| `af scope keeper` | 위 서비스의 주 프로세스. 사람이 부르지 않는다 | M4 |
| `af scope init --grade C` | 등급 C를 강제한다(시험과, cgroup을 쓸 수 없는 환경) | M4 |

- **헤드리스 호스트의 systemd 배치 (#135, `M4.md` K16).** 일반 사용자 `afdesk`에 `loginctl enable-linger afdesk`를 켜고, `af scope init --delegate`가 `~/.config/systemd/user/afdesk-root.service`를 둔다. Desk 서버(`afdesk-server.service`), 별도 유닛인 러너(`afdesk-runner.service`), 상시 조정 타이머(`afdesk-reconcile-all.timer`·`.service`, `AccuracySec=1s`)는 `/etc/systemd/user/`의 **user 유닛**으로 두고 `ConditionUser=afdesk`, `After=/Wants=afdesk-root.service`, `ConditionPathExists=/run/afdesk/start-ok`를 건다. 부팅 가드(`afdesk-bootguard.service`)만 **시스템 유닛**(root, oneshot)으로 두고 `Before=user@<uid>.service` 및 `user@<uid>.service` drop-in(`Requires=`·`After=afdesk-bootguard.service`)을 건다. user 유닛 안과 SSH 세션 양쪽에서 `af doctor`가 모두 등급 A와 같은 위임 뿌리를 내야 한다.

`AF_TEST_DISABLE`에 더하는 장치(§13의 목록에 이어서. 전부 `test-seams` 빌드에만): `req_owner_check`(일시정지 요청의 주인 확인), `recheck_empty`(동결 해제 전에 "비었음"을 다시 확인), `hold_drain`(전체 보류의 drain, §16.2의 3), `hold_obligation`(취소 보류의 이행과 `--clear`의 확인), `control_leaf`(§5.2의 자기 가입), `task_gate`(§18.2의 `attempt.cancelled` 확인), `role_gate_hold`(역할 게이트의 보류 확인). **7판에서 더한 것**: `start_common_checks`(끄면 `--request-id` 없는 시작이 보류·상한을 보지 않는다), `clear_needs_drain`(`--clear`의 `hold.drained` 확인), `obligation_paused`(취소 보류의 의무가 일시정지된 run에 미치는 것), `global_guard`(전체 보류의 감시자), `runtasks_outside`(워커 잎 안의 `run-tasks` 거부), `pause_cancels_tasks`(task 잎을 끝내기 전의 `attempt.cancelled`), `surface_neutral`(끄면 `AF_HUMAN_SURFACE`가 호스트 이름을 남긴다), `state_root_pin`(§25.1의 기억한 뿌리), `auto_register`, `kit_check`(§25.3, §25.4).

장애점에 더하는 것: `pause.locked`, `pause.frozen`, `pause.recorded`, `hold.recorded`, `hold.first_pass`(§16.2의 2 직후), `hold.drained`, `resume.recorded`, `cancel_task.recorded`, `project.added`, `kit.checked`.

그 밖: `AF_TEST_BOOT_ID=<문자열>`(boot id를 이 값으로 본다). 포크의 시험 모드 `AFDESK_TEST=1`(조작 본문의 `request_id`를 쓴다. 러너와 서버가 띄우는 자식을 `<home>/spawn-log.jsonl`에 적는다). 운영 빌드의 포크는 `AFDESK_TEST`를 읽지 않는다(빌드 시점의 상수로 지운다).

## 25. 두 층과 대상 지정 (M1)

### 25.1 기계 층과 프로젝트 층

| 층 | 무엇이 있나 | 몇 개 |
|---|---|---|
| **기계 층** | 사용자가 부르는 진입 실행 파일 `af`/`afx`(`tools.lock.json`), 상태 뿌리(`<state>`: 전체 제어 원장 = 프로젝트 목록·프로젝트 설정·전체 보류, 범위의 틀, 역할 범위의 영수증, 호스트 id), 데스크톱 앱 | 기계(사용자)에 하나 |
| **프로젝트 층** | kit 설치본(`<common>/agent-flow/kit/`: 그 저장소에 고정된 af 판, 진입 스킬, 훅), run 원장과 저장소 제어 원장, 범위와 영수증, `project.json` | 저장소마다 하나 |

- **왜 저장소마다 판을 고정하는가.** (1) 재생의 바이트: 한 run의 원장은 한 판이 쓴 것이어야 `af replay`가 같은 결과를 낸다. (2) 훅과 진입 스킬은 그 저장소의 `.claude` 아래에 있어야 프로바이더 CLI가 읽는다. 그 내용은 kit의 판과 짝이다. (3) run 도중에 판이 섞이지 않는다(DESIGN §12 R24): 기계 층을 갱신해도 도는 run은 그 저장소의 kit로 끝까지 간다.
- **상태 뿌리를 정하는 규칙은 af에만 있다.** `af state-root`가 낸다: `AGENT_FLOW_STATE_ROOT` → `$XDG_STATE_HOME/agent-flow` → `$HOME/.local/state/agent-flow`(`af:af-install/src/state_root.rs`의 순서 그대로). 데스크톱은 이 값을 얻어 옮길 뿐이다(§7.1).
- **저장소는 자기를 등록한 상태 뿌리를 기억한다.** 등록할 때(§25.3) `<common>/agent-flow/project.json`에 `{"schema":1,"id":"…","state_root":"<절대 경로>"}`를 쓴다. 그 뒤 그 저장소에서 도는 af는:

| 호출자가 해석한 뿌리가 기억한 것과 | 동사 | 동작 |
|---|---|---|
| 같다 | 전부 | 그대로 |
| 다르다 | `abort`, `reconcile`, `pause`, `hold`(그 저장소), `cancel --task`, `status`, `doctor` | **기억한 뿌리**로 한다(전체 보류와 프로젝트 설정을 거기서 읽는다). `status --board`의 `project.state_root`와 `doctor`의 `state_root.mismatch`로 보인다. 중단의 길은 환경이 어긋나도 막히지 않는다 |
| 다르다 | 그 밖(시작, 진행, 재개, 병합 …) | 78(`state_root_mismatch`). 두 경로와 고치는 법(환경을 맞추거나 `af project add --rebind`)을 낸다 |

  그래서 한 저장소를 두 상태 뿌리가 동시에 다루는 일이 없고, 터미널과 앱이 서로의 전체 보류를 못 보는 일이 없다. run의 범위와 verify 디렉터리는 M0부터 run에 고정돼 있다(§4.2).
- **다중 프로젝트 봇·스킬 핀 및 호스트 카탈로그 경계 (`ADR-0005` `DC3`).** 기계 층의 봇과 기본 스킬 핀은 여러 프로젝트에서 재사용하며 요청 대상은 호출별로 해석한다(`bots`와 `bot_skills`에 `project_id`를 추가하지 않는다). 호스트는 인증된 대화에 최소 등록 카탈로그를 제공하고 별도의 열람권 범위에서 상태·파일을 읽어 주며, 카탈로그는 설치 capability, 파일 열람권, 코딩 위임권(`af_delegate`)을 부여하지 않는다.

### 25.2 대상 지정 — CLI는 현재 디렉터리가 기본이다

- **기본 대상은 현재 디렉터리의 저장소**다(지금의 af 그대로).
- 저장소를 대상으로 하는 **모든 동사**는 `--project <id|경로>`를 받는다. `<id>`는 등록된 프로젝트의 id, `<경로>`는 저장소 안의 아무 경로다. af는 그 저장소로 작업 디렉터리를 옮긴 것과 **똑같이** 동작한다(relay의 대상도 그 저장소의 kit다). 그래서 어느 디렉터리에서 부르든 결과 바이트가 같다.
- `--all`이 있는 동사는 등록된 전부를 대상으로 한다: `status --all`, `reconcile --all`, `doctor --all`, `install --all`. 전체 보류는 `hold --global`이다. 이것들은 현재 디렉터리가 저장소가 아니어도 된다.
- 등록되지 않은 저장소에서도 저장소 하나를 다루는 동사는 지금처럼 된다(M0의 사용법이 깨지지 않는다). `--all`과 전체 보류는 등록된 저장소에만 미친다. 그래서 M1부터는 아래의 자동 등록으로 "af를 한 번이라도 시작한 저장소는 등록돼 있다"를 만든다.
- 앱은 같은 목록을 화면으로 다룬다. 앱의 모든 호출은 `cwd`를 그 프로젝트로 둔 호출이고, `--project`로 부른 것과 같다.

### 25.3 등록 — 자동이다

- **등록하는 때.** `af project add`(앱의 "프로젝트 추가"도 이것이다), 그리고 등록되지 않은 저장소에서 처음 부른 **`af start`**(§3.4의 0단계. `--request-id`가 있든 없든). `af scope init`은 기계 층의 틀을 만드는 명령이라 등록하지 않는다.
- **하는 일.** 전체 제어 원장 lock 아래에서 `project.added{id, path, by, auto?}`를 적고, 저장소에 `project.json`을 쓴다(§25.1). 같은 `id`가 이미 다른 경로로 등록돼 있으면(저장소를 옮겼다) 2(`project_moved`)와 `--rebind` 안내.
- 자동 등록은 실패해도 시작을 막지 않는다(전체 제어 원장을 쓸 수 없으면 경고 한 줄을 내고 계속한다. 그 저장소는 `--all`에 나오지 않는다는 것이 `af doctor`에 보인다).
- **이름만으로 새로 만들기 (`POST /api/projects/empty`, #2882, `P0-00b` 개정).** Desk 서버가 새 폴더를 만든 뒤 용도(`projectMode`)에 따라 코딩 또는 일반 프로젝트로 등록한다. 이미 있는 폴더에서 `git init`을 하지 않는다.
  - **요청.** `{"name": string, "parentDir"?: string | null, "projectMode"?: "coding" | "general"}`. `projectMode`에 `mixed`, `null`, 알 수 없는 값이 오면 폴더를 만들기 전에 `400 invalid_request`로 거절한다(`mixed`는 생성 뒤 범위를 정해 변경한다). 폴더 자리는 `<parentDir>/<name>`이고, `parentDir`가 없거나 비었으면 `<홈>/AgentFlow/<name>`이다. `<홈>`은 Desk 서버 프로세스의 `HOME`이다. `<홈>/AgentFlow`가 없으면 만들고, 이미 있는 폴더면 안에 있던 것을 건드리지 않는다. 그 이름이 파일이거나 심볼릭 링크면(어디를 가리키든) 따라가지 않고 `400 project_folder_unavailable`로 거절한다. `HOME`이 없거나 절대 경로가 아니어도 같다. `name`의 앞뒤 공백은 뗀다. `parentDir`는 절대 경로다. 없는 부모 폴더는 `POST /api/projects/clone`처럼 만든다.
  - **권한.** `project-add`와 같다. 같은 검사를 폴더를 만들기 전에 한다. 소유자와 프로젝트 제한이 없는 `mobile:standard`는 되고, 프로젝트가 제한된 `mobile:standard`는 `403 project_add_restricted`, `mobile:readonly`는 `403 forbidden`이다. 승인 단계는 없다.
  - **생략 또는 `"coding"`(기존 동작 유지).** 새 폴더, `git init`, 빈 첫 커밋을 만든 뒤 `POST /api/af/project-add`의 처리에 그 경로를 넘긴다. `af` 호출은 `af project add <경로>` 하나다. 코어의 등록과 거절 규칙은 바꾸지 않는다. 응답은 `project-add`의 상태 코드와 본문 그대로이며 성공은 `200`, `code: 0`, `registration.project.{id, path}`다. `path`는 만든 폴더의 절대 경로이고, 앱은 이 값을 사용자에게 보여 준다. `af`가 거절하면 `code`가 0이 아니다. 첫 커밋의 이름과 이메일은 그 명령의 환경에만 주고, 두 명령 모두 훅을 돌리지 않고, 첫 커밋은 서명하지 않으며, `git init`은 템플릿을 쓰지 않고, 사용자의 Git 설정 파일은 쓰지 않는다.
  - **명시한 `"general"`(`P0-00b`, `ADR-0043`).** Git과 `af`를 호출하지 않으며 `.git`, 코어 원장, kit을 만들지 않는다. `POST /api/projects`의 로컬 Desk 등록 처리를 공유해 `kind="local"`, `is_git_repo=false`, `project_mode="general"`인 새 Desk 행과 생성 이벤트를 한 트랜잭션에 저장한다. 기존 파일·폴더나 기존 행(`created=false`)이 있으면 `409 project_folder_exists`로 거절한다. 저장 뒤 HTTP `201`과 다음 JSON만 반환한다(`id`는 비어 있지 않은 공개 프로젝트 ID 문자열, `path`는 새 폴더의 절대 경로 문자열, 나머지는 고정값; `AfProjectRegistration`이 `kit`을 요구하므로 가짜 `registration`을 넣지 않는다):

    ```json
    {"project":{"id":"p1","path":"/home/owner/AgentFlow/원고","isGitRepo":false,"projectMode":"general","codeScopeGlobs":null},"created":true}
    ```

  - **넘기기 전의 오류와 일반 실패 응답.** 본문은 `{"error": {"code", "message"}}`다.

    | HTTP | 코드 | 언제 |
    |---|---|---|
    | 400 | `invalid_project_name` | `name`이 문자열이 아니거나 비었다. `/`, `\`, `..`, 제어 문자가 들었다. `.`으로 시작한다. 255바이트를 넘는다 |
    | 400 | `invalid_request` | `parentDir`가 절대 경로 문자열이 아니다. `projectMode`가 `mixed`, `null` 또는 알 수 없는 값이다 |
    | 400 | `project_folder_unavailable` | 그 자리에 폴더를 만들 수 없다. 기본 자리의 `<홈>/AgentFlow`가 폴더가 아니다. 홈을 찾지 못했다 |
    | 409 | `project_folder_exists` | 같은 이름의 파일이나 폴더가 있다(일반 등록 시 기존 행 `created=false` 포함). 덮어쓰지 않는다 |
    | 500 | `project_create_failed` | 일반 프로젝트의 DB 저장 실패 |
    | 503 | `git_not_found` | 코딩 생성 시 이 컴퓨터에 Git이 없다 |
    | 502 | `git_init_failed` | 코딩 생성 시 `git init`이나 첫 커밋이 실패했거나 30초를 넘겼다 |

  - **정리.** 폴더는 "이미 있으면 실패"로 배타적으로 만든다. 코딩 경로에서 실패하면 이 요청이 만든 그 폴더만 지우되, 부모 폴더와 이미 있던 폴더는 지우지 않고 `af`가 성공했거나 그 저장소에 `<common>/agent-flow/project.json` 또는 `project-pending.json`을 남겼으면 등록됐을 수 있으므로 폴더를 남긴다. 일반 경로에서 DB 커밋 전에 실패하면 새 행과 생성 이벤트를 함께 롤백하고, 이 요청이 만든 폴더와 같은지 확인해 미등록 상태이고 비어 있을 때만 그 폴더 하나를 지운다(재귀 삭제인 `NewFolder::drop`을 일반 경로에 쓰지 않는다; 부모·기존 경로·바뀐 경로·파일이 생긴 폴더는 보존). DB 커밋 뒤 전송 실패나 등록 여부가 불확실하면 폴더와 등록 정보를 보존하고, 앱은 목록에서 경로와 ID를 다시 확인한다(자동 재생성·코딩 재시도 금지; 응답 가능한 경우 `message`에 보존 사실과 확인 방법을 알린다).
- **프로젝트 용도와 혼합 코드 범위 (`P0-00b`, `ADR-0043`).** `GET /api/snapshot`의 `projects[]`와 `POST /api/projects`·`PATCH /api/projects/{id}` 응답의 프로젝트 객체에 `projectMode: "coding" | "general" | "mixed"`와 `codeScopeGlobs: string[] | null`을 둔다(`kind`와 `isGitRepo`는 유지하고 `projectless`는 저장하지 않는다).
  - **요청과 검증.** `POST /api/projects`와 `PATCH /api/projects/{id}`는 `projectMode?: "coding" | "general" | "mixed"`, `codeScopeGlobs?: string[] | null`을 받는다. 기존 프로젝트의 용도와 범위는 소유자만 변경할 수 있고 두 값을 한 번에 저장한다. 수정 요청에 두 필드가 모두 없으면 기존 값을 유지한다. `POST /api/projects`에서 `projectMode`를 생략하면 서버가 확인한 Git 상태로 한 번만 정하고(`af project add` 첫 등록은 `coding`), `mixed`는 비어 있지 않은 정규화된 상대 글롭 배열(절대 경로, 빈 패턴, `..`, 프로젝트 루트 밖으로 벗어나는 심볼릭 링크 거부)이 필수다. 다른 용도(`coding`, `general`)에서는 `codeScopeGlobs`를 생략하거나 `null`(SQL `NULL`)로 보낸다. 잘못된 조합이나 값은 `400 invalid_request`로 거절한다.
  - **1회성 채움과 보존.** DB 이전 때 보관한 프로젝트를 포함해 기존 행에 한 번만 `is_git_repo = 1 → "coding"`, `0 → "general"`을 채운다. 이후 재시작, Git 상태(`isGitRepo`) 변경, 재등록은 소유자가 저장한 `projectMode`를 덮어쓰지 않는다.
  - **목록과 재조회.** `Registry::load`와 `Registry::snapshot`은 `af` 등록 목록이 비었거나 다른 저장소만 있어도 Desk의 일반 프로젝트를 포함한다. 기존 경로·공개 ID 대응 규칙으로 중복을 제거하고 보관·열람 제한을 유지하며, 가짜 `af` 등록이나 위임권을 만들지 않는다.
- **해제.** `af project remove`(§16.3). 끝나지 않은 run이 있으면 거부한다. 원장과 run은 지우지 않는다.

### 25.4 kit — 설치도 자동이다

사용자가 저장소마다 손으로 설치하지 않는다. "한 번 설치"의 사용감과 "저장소마다 판 고정"을 함께 얻는다.

- **확인하는 때.** `af project add`와, `af start`의 0단계. (`afdesk/6`) `af project set --review-floor`도 그 프로젝트에 대해 확인한다(필요한 단계 `afdesk/6`, §14).
- **하는 일.**

| 그 저장소의 kit | 끝나지 않은 run | 동작 |
|---|---|---|
| 없다 | (있을 수 없다) | 기계 층의 판으로 `af install`을 한다. 결과를 표준 오류에 한 줄로 보인다(`af: kit installed <version> (afdesk/1,afdesk/2)`) |
| 있고, 이 동사에 필요한 단계가 있다 | 무관 | 그대로 쓴다. 판이 기계 층과 다르면 `differs_from_machine: true`로 보이기만 한다 |
| 있고, 필요한 단계가 없다(옛 kit) | 없다 | 기계 층의 판으로 올린다. 결과를 보인다 |
| 있고, 필요한 단계가 없다 | **있다** | 올리지 않는다. 78(`kit_upgrade_blocked`): "끝나지 않은 run N개가 옛 kit로 돌고 있다. 끝내거나 취소한 뒤 다시 부르라" |

*(내장 7종 그래프는 `afdesk/1..4`로 계속 실행할 수 있으며, 커스텀 v2 YAML 조합(`disposition: pr`)은 `afdesk/5`, 커스텀 `disposition: report` 조합은 `afdesk/12`가 필요하다 — §14, §23. 요구 표지 미만 kit에서 커스텀 v2 YAML을 시작할 때는 위 표대로 미완료 run이 없고 기계 층 `af`가 요구 표지를 지원하면 자동 갱신하며, 미완료 run이 있으면 `78`(`kit_upgrade_blocked`), 기계 층/relay 대상이 요구 표지를 지원하지 않으면 `78`(`kit_too_old`)로 fail-closed 된다.)*

- `af install [--project <id|경로> | --root <경로> | --all]`: 사람이 판 차이를 없앨 때 부른다(§23). 같은 표를 따르되 "필요한 단계가 있어도 판이 다르면 올린다". 끝나지 않은 run이 있으면 `78`(`kit_upgrade_blocked`), 상태 뿌리가 어긋나면 `78`(`state_root_mismatch`), 미등록 ID면 `2`(`project_not_found`)다. Desk HTTP `POST /api/af/install`은 `human: true`(`AF_HUMAN_SURFACE=1`)로 호출하며, 본문에 `path`가 있으면 `install --root <path> --remove-v1-registrations`, `project`만 있으면 `install --project <id>`(요청 시 `--remove-v1-registrations` 포함)를 전달한다.
- `af-board/1`의 `kit`와 `af project list`, `af doctor --all`이 저장소마다 `{version, digest, capabilities, differs_from_machine}`을 낸다. 앱은 이것을 프로젝트 목록에 보인다.
- kit를 넣는 일은 기준 코드의 `af_install::install`(`af:af-install/src/install.rs`) 그대로다(자체 lock과 journal이 있다). 이 계약이 더하는 것은 "언제 부르는가"와 "끝나지 않은 run이 있으면 올리지 않는다"뿐이다.

### 25.5 더하는 거부 코드

| 코드 | 어디서 | 종료 코드 | 호스트의 처리 |
|---|---|---|---|
| `state_root_mismatch` | §25.1 | 78 | 두 경로를 보이고 `af doctor`를 안내 |
| `kit_upgrade_blocked` | §25.4, §23 | 78 | "끝나지 않은 run이 있다"와 그 목록 |
| `project_busy` | `project remove` | 2 | 알림 |
| `project_moved` | 등록 | 2 | `--rebind` 안내 |
| `forbidden_in_leaf` | 워커 잎 안의 `run-tasks`(§18.2), (`afdesk/6`) 워커 잎 안 `af continue`의 리뷰 입구(§4.5) — M0 pin 쓰기 동사 거부 및 기본 정의는 **§11** | 2 | — |

---

## 26. 비코딩 Desk 봇 플랫폼 경계 (P4)

범용 자율 봇 운영 플랫폼(세부 명세는 `P4-BOT-PLATFORM.md`, 경로 표기는 Desk `app/` 기준 상대 경로)이 기존 단일 코어 `af` 계약을 훼손하지 않도록 코딩 도메인과 비코딩 도메인의 경계를 고정한다.

### 26.1 단일 코어 경계와 완료 진실 분리 (`F-01`)

- **코딩 실행 완료 단일성(`AGENTS.md` §3).** 저장소와 `.agent-flow/` 원장(`ledger.jsonl`, `control.jsonl`, `abort.intent`, `commit.gate`)을 바꾸는 것은 `af` 동사뿐이며, 코딩 run의 유일한 완료 진실은 `af` run 원장의 `run.done`이다(§2.1, §2.4, §8). `docs/adr/0006-end-codeden-upstream-and-strangler-rust-api-migration.md`에 따른 Wave 4 이관 완료 후 §7.1 요건(`tools.lock.json` `af.path`, `AGENT_FLOW_STATE_ROOT`, `AF_HUMAN_SURFACE=1`, `<home>/af-calls.jsonl`, 기한)이 배선된 `server-rs`(`af-desk-server`)가 Desk의 유일한 `af` spawner다(호출기 `server-rs/crates/af-desk-server/src/features/af_cli/cli.rs`). TypeScript `apps/server/src/af/invoke.ts`와 `control-bridge.ts`는 `1c2b7368e`에서 삭제됐다. Desk 호스트 코드는 `.agent-flow/*/ledger.jsonl`을 직접 파싱하지 않고 오직 단일 `af` spawner가 실행한 `af` CLI 읽기 출력만 소비한다. P4.5 비코딩 워크플로우(`p45-workflows.ts` / `WorkflowRunner`)는 코딩 커스텀 YAML 조합을 실행·대체하지 않으며, 모든 코딩 위임은 계속 `af_delegate` → `af start` 경로만 사용한다(ADR-0007).
- **샌드박스·저장소 비접촉 경계.** Desk 봇 런타임과 봇 샌드박스(Tier 1/2)는 `.agent-flow/`에 쓰기 파일 디스크립터를 열지 않으며, `af`가 관리하는 저장소 작업 트리를 봇 워크스페이스(`<home>/bots/<bot_id>/workspace`)에 쓰기 가능으로 마운트하지 않는다. 봇 샌드박스 안에서는 `af`/`afx` 실행 파일 호출을 금지한다.
- **비코딩 봇 산출물 영수증(`deliverable.sealed` / `SEALED`).** 리서치·브라우저·스튜디오·인박스·캘린더·재무·운영 등 비코딩 봇 작업(`bot_runs.domain`, 코딩 값 금지)은 서버 DB(`<home>/agentflow.db`, 레거시 명칭 `desk.db`)의 `bot_runs`·`bot_run_events`·`bot_run_steps`·`bot_deliverables`에 기록된다. `bot_run_events`의 신규 정본 기록은 `<home>/agentflow.db` 전용 `bot.*`/`deliverable.*` 이름 공간을 쓰며(`af` 원장 `run.*`과 섞이지 않음), 해시 체인의 정본 계산식은 5-튜플 `SHA-256(UTF-8(JSON.stringify([prevSha256, seq, type, payloadJson, at])))`다. 컷오버 이전 과거 행인 TS `run.state_changed`(TS 5-튜플 해시)와 Rust `run.started`(`server-rs` `write_bots.rs`가 기록한 `seq=1`·`prev_sha256=GENESIS_EVENT_SHA256` payload-only `SHA-256(UTF-8(payloadJson))` 해시)는 기존 행을 재작성하지 않고 **읽기 전용 하위 호환**으로 검증·조회한다. 비코딩 산출물의 완료 영수증 정본 이벤트는 **`deliverable.sealed`**(영수증 상태 **`SEALED`**; 초기 초안의 `receipt.sealed`와 동일 개념이며 정본 명칭을 `deliverable.sealed`로 통일한다)뿐이며, 모델의 완료 문장은 상태 전이 입력이 아니다.
- **비교차 투영 금지.** `deliverable.sealed` / `SEALED` 및 `bot_runs.state = 'DONE'`은 비코딩 Desk 도메인 전용 영수증이며, 결코 `af` 게이트 입력·`af` 원장 레코드·코딩 카드의 `DONE`/`READY_TO_MERGE`로 투영될 수 없다.
- **인라인 시각 보고서 비간섭 (`report.v1`, D17 S0, §37 제9~10항).** `render_report`가 만든 보고서의 수치·비교 막대·진행률(`100%` 포함)은 참고용 표시 정보다. 보고서 값은 실행 상태, `af` 원장, `run.done` 완료 판정, 병합 가능 상태(`READY_TO_MERGE`), 승인 상태를 바꾸지 않는다.
- **지속 대화 메시지·L0 행동 단위 게이팅·다중 프로젝트 봇 경계 (`ADR-0005` `DC1`–`DC3`).**
  - **대화 vs 산출물(`DC1`):** 평문 응답은 `<home>/agentflow.db`의 지속 대화 메시지로 종결하며 `bot_run`, 산출물 행, `deliverable.sealed`를 생성하지 않는다(`required = 0` 가짜 보고서도 금지). 기존 세션 기록은 참조로 재사용하고 코딩 상태·승인 답·완료의 사본을 두지 않는다.
  - **L0 행동 단위 게이팅(`DC2`):** L0는 모델 호출 전체를 차단하지 않는다. 활성 봇의 일반 대화와 허용된 읽기는 가능하며, 호스트는 제안된 도구 호출마다 닫힌 `ActionClass`와 현재 정책을 적용한다. 팩 설치 불변식(`L0`, 미바인딩, 활성 기능 0, 루틴 일시정지, `scriptsInert: true`, 내장 검증 스킬 한정 자동 핀, 스타터 자동 제출 금지)은 보존한다.
  - **다중 프로젝트 봇·스킬(`DC3`):** 봇과 기본 스킬 핀은 여러 프로젝트에서 재사용하고 요청 대상은 호출별로 해석한다(`bots`와 `bot_skills`에 `project_id`를 추가하지 않는다). 호스트는 인증된 대화에 최소 등록 카탈로그를 제공하고 별도의 열람권 범위에서 상태·파일을 읽어 주며, 카탈로그는 설치 capability, 파일 열람권, 위임권을 부여하지 않는다.

#### 봇 워크플로 조건식의 검증과 실행 (#2332, M15)

`check`와 `decide_rule`은 같은 조건식 규칙을 사용한다.
조건식은 `stateKey`, `op`, 연산자가 허용하는 `expected`만 받는다.
`stateKey`는 공백을 제외한 길이가 1~128자인 문자열이다.
알 수 없는 키와 연산자를 거절한다. `expected`의 누락과 명시한 JSON `null`을 구분한다.

| 연산자 | 정의의 `expected` | 실제 상태 키 누락 | 실제값 `null` | 그 밖의 실제값 |
|---|---|---|---|---|
| `equals` | 필수, JSON `null` 허용 | 입력 오류 | 기대값이 `null`이면 참, 아니면 거짓 | JSON 값이 같으면 참 |
| `not_equals` | 필수, JSON `null` 허용 | 입력 오류 | 기대값이 `null`이면 거짓, 아니면 참 | JSON 값이 다르면 참 |
| `gt` | 유한 JSON 숫자 필수 | 입력 오류 | 입력 오류 | 숫자끼리 `>` |
| `gte` | 유한 JSON 숫자 필수 | 입력 오류 | 입력 오류 | 숫자끼리 `>=` |
| `lt` | 유한 JSON 숫자 필수 | 입력 오류 | 입력 오류 | 숫자끼리 `<` |
| `lte` | 유한 JSON 숫자 필수 | 입력 오류 | 입력 오류 | 숫자끼리 `<=` |
| `exists` | 금지 | 거짓 | 거짓 | 참 |
| `non_empty` | 금지 | 거짓 | 거짓 | 공백 제거 후 비어 있지 않은 문자열 또는 원소가 있는 배열·객체만 참 |

숫자 비교에 문자열·불리언·배열·객체가 들어오면 입력 오류로 처리한다.
문자열을 숫자로 바꾸지 않는다.
동등 비교에서 양쪽 모두 유한 JSON 숫자면 기존 `bot_workflows.rs` 규칙에 따라 숫자 값 동등성(`f64::EPSILON` 오차 이내)으로 비교한다(예: `1`과 `1.0`은 같음).
동등 비교에서는 `false`, `0`, `""`, `[]`, `{}`를 각각 독립적인 JSON 값으로 비교한다.

생성·수정은 최종 정의 전체를 검증한다.
미리보기·실행 시작·인계 재개도 저장한 정의 전체를 같은 규칙으로 검증한다.
기존 정의의 누락값을 `null`로 채우지 않는다.
정의가 잘못되면 `400 invalid_workflow_definition`으로 거절한다.
거절한 요청은 실행을 만들거나 인계를 소비하거나 후속 작업을 수행하지 않는다.

실행 중 조건식 평가 결과는 `Result<bool, PredicateError>`로 구분한다.
`PredicateError` 오류 코드는 `E_WORKFLOW_PREDICATE_INVALID`(잘못된 정의가 평가에 도달), `E_WORKFLOW_PREDICATE_STATE_MISSING`(동등·숫자 비교에서 필수 `stateKey` 누락), `E_WORKFLOW_PREDICATE_STATE_NOT_NUMBER`(숫자 비교의 실제값이 유한 JSON 숫자가 아님)다.
`check`는 참일 때만 통과한다. 거짓이면 `E_WORKFLOW_CHECK_FAILED`로 실패한다.
`decide_rule`은 참이면 `thenNextIndex`, 거짓이면 `elseNextIndex`로 이동한다.
입력 오류가 발생하면 해당 단계는 `failed`, 실행은 `FAILED`로 기록한다.
오류가 발생한 단계의 출력 상태, 완료 수와 현재 인덱스는 변경하지 않는다.
입력 오류로 다음 단계나 어느 분기로도 이동하지 않는다.

#### U18 하이브리드 워크플로 시범 실행과 판 보관 (#5286)

- **실행 구조 (하이브리드 C안).** 1회성 탐색·질문 대화는 제한된 ReAct로 처리하고, 정기·반복·외부 발행 업무는 바깥 고정 워크플로(Class A) + 안쪽 단계별 제한 ReAct(`bounded_repair`, 최대 3회, 외부 기계 검증기 필수)로 분리한다.
- **시범 실행 경로 분리.** 새 시범 실행 경로는 `/api/bots/:botId/workflow-trials` 아래에 둔다: `GET /tools`, `POST /`, `GET /:trialId`, `POST /:trialId/confirm`, `POST /:trialId/cancel`, `POST /:trialId/adopt`, `DELETE /:trialId`. 실시간 상태 알림은 WS `workflow.trial.updated`다. 기존 `POST /api/bots/:botId/workflows/:workflowId/run` 및 정적 `dryRun: true` 분기와 합치지 않으며, 시범 실행 행은 `workflow_runs`에 넣지 않는다.
- **새 단계 종류 예약.** 기존 `validate_steps`는 모르는 필드를 거절하지 않으므로 새 의미는 새 `kind`로만 추가한다: `extract`, `bot_turn`, `bounded_repair`, `effect_send`, `parallel`. `code`는 서버에 등록된 닫힌 읽기 전용 명령 목록만 허용하도록 예약한다. 모르는 `kind`를 받은 구형 서버는 저장·재개를 거절해 안전하게 닫힌다.
- **판 보관과 실행 리플레이.** `workflow_definition_versions` 표에 `(workflow_id, definition_sha256)` 단위로 정의 본문을 보관한다. `GET /api/bots/workflows?botId=…`는 워크플로별 서버 발급 번호 `runNumber`를 싣고, `GET /api/bots/workflows/{runId}/steps`는 선택 필드 `snapshot.nodes[]`와 노드별 `displayState`(`skipped` / `not_run` / `awaiting_approval`)를 제공한다. 과거 실행은 현재 정의로 덮어쓰지 않고 읽기 전용으로 표시한다.
- **효과 울타리 (Class A).** 시범 엔진은 읽기 스냅숏·공용 계산·가상 기록만 받으며 실제 파일 쓰기·발송·`af` 위임 핸들을 인자로 받지 않는다. 가상 효과는 `workflow_trial_effects`(`dispatchable: false`, 본문·수신 주소·재시도 큐 열 부재)에만 남긴다. `.agent-flow/arch-rules.toml`의 `workflow-trial-no-live-dispatch-or-af`(`transitive = true`)와 `workflow-trial-no-direct-af-exec`(`transitive = false`) 규칙으로 운영 발송·외부 커넥터·라이브 실행기·`af` 위임·별칭 크레이트 우회 및 직접 `af_exec` 의존을 기계 차단한다.
- **잠금 울타리와 오염 단조성 (Class A).** 잠금 영역(`lockedSpecSha256`, `protectedSteps`, `mustReach`, `approvalBefore`, `preserve`)은 모델 수정 영역과 분리한다. 특히 `links.check` 검증은 `preserve: ["text_outside_href", "link_count"]`를 잠가 링크 전체 삭제로 통과하는 보상 해킹을 막는다. 모델이 잠긴 검사·승인·필수 도달·보존 조건을 어기면 `invariant_violation`으로 거절하고 저장은 `0`건이다. 또한 `taint`는 최댓값, `authority_ceiling`은 최솟값으로 단조 유지하며 검사 통과나 사람 승인으로 오염을 해제하지 않는다.
- **영수증 이중 만료 (`verifiedTrialReceipt`).** `adoptionExpiresAt = 15분`(저장 시 최대 `1`회 소비 트랜잭션용)과 `badgeExpiresAt = 30일`(읽기 시점 `behaviorSha256`·`policyEpoch`·`toolsSha256` 기준 `valid` / `stale` / `expired` 계산용)으로 목적을 분리한다. `behaviorSha256`은 `steps`, 정렬한 `skillIds`, `trigger.type`만 포함하며 `enabled`, `name`, `description`, `version`은 제외한다. `adopt` 저장은 동일 `behaviorSha256`과 유효 `adoptionExpiresAt`을 만족하는 통과 영수증을 단일 트랜잭션에서 최대 `1`회만 소비한다(동시 저장 경합에서도 소비 `<= 1`).
- **v1 권한.** 시범 시작·확인·취소·저장·삭제 쓰기는 인증된 소유자 전용이다. `mobile:standard`와 `mobile:readonly`는 허용 프로젝트 범위 내 저장본 검증 요약과 `vN` 리플레이 조회만 허용한다(모바일 쓰기 `403`, 타 프로젝트 `404`).
- **시범 실행 시간 상한.** 정적 점검은 `1s` 미만 목표다. 무모델 시범(Stage 1) 전체 상한은 `25s`, 모델 포함 시범(Stage 2+)은 단계 `90s` / 전체 `10m`(수정 칸 포함 `15m`)다.
- **중단·재시작 불변식 (`design/model/src/bin/abort_model/workflow_trial_stop.rs`).** `WTS1`: 취소(`cancelled`) 기록 후 새 모델 호출·새 시도·영수증·저장 `0`건. `WTS2`: 시도 `<= 3`, 모델 호출 `<= 상한`(기본 `12`, 수정 칸 포함 `24`), 실제 외부 효과 `0`건. `WTS3`: 취소·세대 교체 후 도착한 늦은 결과는 `generation` 비교로 폐기해 상태·영수증을 바꾸지 못한다. `WTS4`: 잠긴 조건이 모두 충족되면 추가 모델 호출 `0`건으로 즉시 `passed` 종료한다. `WTS5`: `adopt`는 동일 `behaviorSha256`·유효 `adoptionExpiresAt` 통과 영수증으로 최대 `1`회만 소비한다. `WTS6`: 서버 재시작 시 미완료 시범은 `interrupted`로 전환하고 자동 모델 재호출은 `0`회다.

### 26.2 Outer-Loop 코딩 위임과 승인 CAS (`M-01`, `M-02`, `M-03`, `M-04`, `M-06`, `M-08`)

- **닫힌 `ActionClass` 집합과 강제 부작용·상태 가드(`M-06`, `ADR-0005` `DC2`).** 닫힌 `ActionClass` 12종은 `read_local`, `read_remote_verified`, `read_remote`, `draft_local`, `write_scoped`, `write_external`, `send`, `financial`, `destructive`, `bot_contact`, `credential_fill`, `af_delegate`다. L0는 모델 호출 전체를 선차단하지 않으며, 호스트는 제안된 도구 호출마다 닫힌 `ActionClass`와 현재 정책(`decide()`)을 적용한다. 행동 확인은 해당 행동을 `WAITING_APPROVAL`에 두고 단일 SQLite 트랜잭션에서 1회 CAS 소비(`bot_approvals`) 후 실제 실행을 재개한다(대기 중에도 독립 대화 턴은 허용하되 대기 중인 run의 새 스텝은 금지). `bot_run_steps`에서 `kind = 'af_delegate'` 또는 부작용 8종(`write_scoped`, `write_external`, `send`, `financial`, `destructive`, `bot_contact`, `credential_fill`, `af_delegate`)은 호출자 입력과 무관하게 `side_effect = 1`을 강제한다. `startStep`은 `kind = 'precheck'`는 `PRECHECK`, `kind = 'validate'`는 `VERIFYING`, 실행 스텝(`llm_turn`, `tool`, `af_delegate`, `wait`)은 `RUNNING`일 때만 허용하며 `WAITING_APPROVAL`·`WAITING_HUMAN_WALL`·`WAITING_DELEGATION`·`NEEDS_YOU` 및 종결 상태에서는 거부한다.
- **위임 제출 경로·`origin` 분리·멱등성·원문 승인 결속(`M-04`, `M-08`).** 위임 승인 `payloadSha256`은 UTF-8 문자열 3-튜플 `JSON.stringify([repoId, rawTask, rawAcceptance])`의 무손실 SHA-256으로 계산한다(정규화 해시는 반복 실패 탐지 전용; `--composition`/`--model`/`--effort`/`--managed` 옵션이 추가되어도 3-튜플 승인 해시는 변경하지 않는다). `bot_approvals`의 `af_delegate` 승인 소비는 반드시 현재 위임의 `run_id === req.runId`(및 저장된 `action_id`가 있을 때 `action_id === req.stepId`)에 결속 검증한 뒤 수행한다. 위임 제출은 호출기 `server-rs/crates/af-desk-server/src/features/af_cli/cli.rs`를 통해 `cwd = <repoPath>`에서 기존 `af start --composition <name> [--provider claude|codex] [--model worker=<model>] [--effort worker=<level>] [--managed] --request-id <uuid> --origin bot:<stepId> --host <호스트 id> <task>` 경로(미지정 시 기본 `--composition core-stage1@1`, `--provider`는 `claude | codex` 한정(ADR-0002 C-2), `--effort worker=...`는 `--model worker=...` 동반 필수, `orchestrate@1`·`--model worker=...`는 `--managed` 필수, §1 `origin` 규칙 `^[a-z]+:[A-Za-z0-9_-]{1,64}$`, §3.4 멱등성·§15.2 제어 원장·§16.7 동시 실행 상한·§25.2 대상 지정 적용)로만 호출한다. Desk가 이 호스트의 id(`af host id`)를 얻지 못하면 `af start`를 부르지 않는다. 위임은 사유 `host_id_unavailable`의 실패로 남기고, 화면의 `POST /api/af/start`는 HTTP 503 `host_id_unavailable`을 돌려준다. `stepId`는 모든 봇과 봇 run에 걸쳐 **전역 고유**(UUID/ULID 등 `^[A-Za-z0-9_-]{1,64}$`, `<= 64`자)여야 하므로 같은 봇의 다른 위임이나 `estop` 이후 새 위임이 §3.4 4단계 `conflict_state`에 걸리지 않는다. `--request-id`는 `@codeden/contracts/bots`에 정의한 고정 네임스페이스 상수(`AF_DELEGATION_REQUEST_ID_NAMESPACE`)와 UTF-8 `botRunId + ":" + stepId`로 생성한 결정적 RFC 9562 UUIDv5(36자 소문자 `8-4-4-4-12`)를 `<home>/desk.db`에 먼저 영속한 뒤 직후 `desk_flags.estop`을 재확인한다. 승인 CAS 때의 `estop_epoch`는 CAS와 같은 트랜잭션에서 읽어 위임 행과 함께 영속한다. 이 값이 `af start` 직전에 다시 읽은 `estop_epoch`와 다르거나 `desk_flags.estop`이 켜져 있으면 `af start`를 부르지 않고 위임을 실패시킨다. 실패 사유는 `estop_active`이다. start-attempted 표지는 위임 행에 영속하는 표시이며 `af start`를 부르기 직전에(estop·epoch 재확인보다 먼저) 쓴다. 이번 시도가 표지를 쓰기 전에 표지가 이미 있었으면(재기동 뒤 재시도) 앞선 시도가 `af start`를 이미 보냈을 수 있으므로 사유를 `unknown`으로 쓴다. 표지가 이번 시도가 처음 쓴 것이면 사유는 `estop_active`이다(`design/model/src/bin/delegation_model.rs`의 `fail_not_called`, O1·O2). 생성된 코딩 run은 §8 `card_state`에 `bot:<stepId>` origin 카드로 투영되며, 인간 승인·병합은 기존 `af-board/1` `actions[].argv` 경로(§7.2, §19)만 사용한다.
- **위임 완료 검증과 정본 `AfRunReceipt`(`M-01`, `M-02`, `F-07`).** `af_delegate` 스텝의 `DONE_VERIFIED` 및 `type = 'af_run'` 산출물 봉인(코딩 위임은 `af_run_seals` 행이며 `DONE_VERIFIED` 전이와 같은 한 트랜잭션에서 한 번만 기록한다)은 캐시가 아닌 새 `af` CLI 읽기(`server-rs/crates/af-desk-server/src/features/af_cli/cli.rs` 경유)에서 다음 세 조건을 모두 확인할 때만 허용한다:
  1. §3.7·§19·§25.2의 `af status --project <repoId> --board --run <afRunId>`와 `af status --project <repoId> --run <afRunId> --summary`를 호출해 반환된 최상위 `project.id`(§19)가 `record.repoId`와 일치하고, `runs[0].run === record.afRunId`, `runs[0].desired === "done"`이며, `.summary.sha`(40자 소문자 hex `headCommitSha`)와 `.summary.verify` 배열이 존재함을 확인한다.
  2. 종결된 run에 대해 기존 단일 run watch 명령 `af status --project <repoId> --run <afRunId> --watch --events`(§10·§25.2: `watch_seq` 미부착)를 호출한다. 1,000건 상한으로 종료 코드 `1`이 나오면 stderr의 `--after-seq <seq>`로 종료 코드 `0`이 될 때까지 이어 호출해 `run.done` 이벤트 JSON 줄 원문(개행 제외)을 추출한다.
  3. Desk 시험 변조 판정(규칙, `ruleVersion`, 해시 정의는 `design/SPEC/notes/test-tamper-rules.md`. 원전이던 TS 판정기는 `1c2b7368e`에서 삭제. Rust 판정기는 `server-rs/crates/af-tamper-verdict/`이고 판정 해시 저장 칸은 `af-desk-db/src/af_delegations.rs`의 `tamper_verdict_sha256`)의 판정 결과가 **`passed === true`**여야 한다. 판정 입력의 `baseCommit`은 조건 1의 `af status --summary` 응답 `summary.base_oid`(af가 diff를 계산한 기준 커밋, 40자 소문자 hex)이고, `headCommit`은 `summary.sha`이며, 서버가 그 둘 사이의 `git diff --text`를 직접 계산한다. `summary.base_oid`가 없거나 40자 hex가 아니면 변조 판정을 할 수 없으므로 `FAILED`(`tamper_base_unavailable`)로 닫는다(공개 `humanOverride` 불리언 금지, `F-13`; Desk 코딩 위임 diff의 lockfile 규칙 `missing_lockfile_update`와 락파일에서 나온 `unpinned_dependency_range`(매니페스트 줄 검사의 `unpinned_dependency_range`는 제외)에 한해 예외를 허용하더라도 `(approvalId, ownerId, decidedAt, baseCommit, headCommit, ruleVersion, payloadSha256, policyEpoch)`에 결속된 1회용 CAS `bot_approvals` 소비를 통과해 `passed === true`를 얻어야 하며, `deleted_test_file`·`skipped_or_disabled_test`·`protected_profile_or_hook_edit`·`gate_or_config_weakening` 및 Rust Core `af` `evidence.integrity`는 결코 우회 불가).
  정본 `AfRunReceipt` 필수 8필드(`@codeden/contracts/bots` 단일 정의)는 비어 있지 않은 문자열 식별자 3필드(`stepId`, `afRunId`, `repoId`), 40자 소문자 hex `headCommitSha`, 64자 소문자 hex 4필드다:
  - `runDoneEventSha256`: 2단계에서 추출한 `run.done` JSON 줄 원문(개행 제외)의 UTF-8 SHA-256.
  - `tamperVerdictSha256`: 위 3의 시험 변조 판정(`design/SPEC/notes/test-tamper-rules.md` §2, 위 3과 같은 Rust 판정기)의 결정적 `resultSha256` — 고정 키 순서 `{ ruleVersion, baseCommit, headCommit, passed, inspectedFiles, violations, ownerOverride }` 직렬화의 UTF-8 SHA-256(`baseCommit`/`headCommit`/`ownerOverride` 미지정 시 JSON `null`; `ownerOverride` 존재 시 고정 키 순서 `{ approvalId, ownerId, decidedAt, reason }`; `inspectedFiles`는 UTF-16 코드 단위 오름차순 정렬; `violations`는 고정 키 순서 `{ ruleId, file, line, message, snippet }` 원소이고 `snippet`이 없는 원소는 `snippet` 키를 쓰지 않으며, `(file [UTF-16], line [숫자 오름차순], ruleId [UTF-16], message [UTF-16])` 순으로 정렬해 `snippet`은 정렬 키가 아니다).
  - `scopeExecOutputSha256`: 1단계 `--summary` 응답의 `.summary.verify` 배열에 대한 `JSON.stringify(summary.verify)` UTF-8 SHA-256.
  - `compositeArtifactSha256`: `SHA-256(UTF-8(JSON.stringify([afRunId, headCommitSha, runDoneEventSha256, scopeExecOutputSha256])))`.
  `af_run_seals.artifact_sha256`(코딩 위임 `type = 'af_run'`의 정본 봉인)은 8필드 고정 배열 튜플 `JSON.stringify([stepId, afRunId, repoId, headCommitSha, runDoneEventSha256, tamperVerdictSha256, scopeExecOutputSha256, compositeArtifactSha256])`의 UTF-8 SHA-256으로 계산해 `stepId`·`repoId`·`tamperVerdictSha256` 전부가 결정적으로 이 해시에 결속되게 한다(비코딩 `bot_deliverables`의 `sealed_sha256` 정의는 아래 영수증 수명주기 문단을 따른다).
- **비코딩 문서 초안과 승인 (`POST /api/bots/{botId}/document-drafts`, `P0-00b`, `ADR-0043`).** 본문은 `{projectId, conversationId, clientMessageId, composition:"doc-stage1", operation:"write"|"review", documentId, task}`다. 일반 프로젝트에서는 코딩 조합 YAML을 실행하지 않는다. 이 경로는 사용자가 직접 요청한 문서 초안에만 쓰며, 개선 보고서 후보의 `P0-05` 독립 검토나 `P0-06` 소유자 선택·승인 절차를 우회하는 데 사용할 수 없다.
  - **사전 검사와 위임 전 분기.** 서버는 인증, 대화와 프로젝트 연결, 열람권, 봇 상태와 정지 정책을 먼저 검사하고 저장한 용도가 `general`이거나 `mixed`에서 코드 범위 밖 문서임을 확인한다(자유 입력 문구나 조합 이름만으로 코드 작업을 문서 작업으로 바꾸지 않는다). 이 경로는 `af_delegate` 승인 검사, `start_af_delegation`, `is_real_git_repo`(및 `not_a_git_repo` 대체 경로) 앞에서 분기한다. 기존 봇·방·카드에서 `delegate-af`를 직접 불러도 `general` 프로젝트라면 본문에 `doc-stage1`이 있어도 Git 검사 전에 거절한다. 허용된 코드 요청은 기존 Git 검사를 반드시 거친다.
  - **원본 밖 초안 생성과 검증.** `read_local`로 허용한 문서를 읽고 `draft_local` 정책을 적용해 원본 밖에 `required=1`, `signoff_required=1`인 초안을 만든다. `DRAFT`에서 내용과 근거를 검증해 실패하면 `INVALID`로 끝내고, `VALIDATED`일 때만 원본 버전과 초안 해시를 묶어 소유자 확인 1건을 만든다. 응답은 HTTP `202` `{botRunId, deliverableId, approvalId, status:"waiting_approval"}`이며 `(conversationId, clientMessageId)` 기준으로 멱등하다(재전송 시 기존 요청을 조회).
  - **승인 소비와 완료 진실.** 소유자가 승인하면 범위·권한·원본 버전·초안 해시를 다시 확인하고, §26.2 규칙대로 `(botId, botRunId, actionClass, payloadSha256, policyEpoch)`가 일치할 때만 `deliverable_signoff` 승인을 단일 SQLite 트랜잭션에서 1회 소비한다. 이후 `SIGNED_OFF → SEALED`로 전이한다. 완료는 해당 산출물의 `deliverable.sealed` 이벤트와 `SEALED` 상태를 함께 확인할 때뿐이다. 거절·만료·원본 변경 시 봉인하지 않는다. 원본 직접 쓰기, PR, `af start`, `run.done`은 없다. 일반 대화 답변에는 실행이나 영수증을 만들지 않는다.
- **혼합 프로젝트 코드 위임 범위 강제 (`mixed`, `delegate-af`, `P0-00b`, `ADR-0043`).** `mixed` 프로젝트의 코드 위임(`delegate-af`)은 실제 해석된 모든 대상 경로(심볼릭 링크 해석 포함)를 `code_scope_globs`와 대조한다. 하나라도 범위 밖이거나 저장소 전체를 읽거나 변경하는 작업처럼 범위를 강제할 수 없으면 거절하며, 승인 소비 직전에도 같은 범위 검사를 다시 수행한다.
- **프로젝트 개선 보고서·독립 반증 검토·선택 승인 (`/api/projects/{projectId}/self-improvement/reports`, `P0-05`·`P0-06`, `ADR-0043`).** 기존 `GET /api/projects/{projectId}/self-improvement`의 `g7PromotionBlocked=true`, `maxAllowedStage="proposed"`는 변경하지 않는다. 모든 요청 본문은 Rust(`af-protocol`)에서 정의하고 알 수 없는 필드를 거절한다.
  - `POST /api/projects/{projectId}/self-improvement/reports` (`{botId, conversationId, clientMessageId, report}`) → `201 {reportId, revision, messageId}`. `report`는 `improvement-report/1` 구조화 출력 또는 같은 대화·프로젝트에서 호스트가 직접 생성한 점검 결과 `{messageId}`만 받으며 일반 메시지는 거절한다. `(projectId, botId, conversationId, clientMessageId)` 멱등 키로 동일 `payload_sha256`는 기존 응답을 반환하고 불일치는 `409 request_conflict`로 거절한다. `findings`에서 최대 3건까지 후보를 생성하고 근거 참조는 인증된 프로젝트 기록과 대조한다(임의 URL·파일 경로 추적 금지, 검증 불가 수동 입력은 `needs_check` 유지).
  - `GET /api/projects/{projectId}/self-improvement/reports/{reportId}` → `200 {reportId, revision, projectId, conversationId, statusCode, candidates}`. `statusCode`는 `running | ready | failed`이며 `running` 동안 `candidates`는 빈 배열이다. 각 후보는 `{id, target, task, risk, measurementIds, verdict, reasonCode}`이고 `verdict`는 `proceed | keep | needs_check`(기본 `needs_check`), `risk`는 `low | medium | high`다.
  - `POST /api/projects/{projectId}/self-improvement/reports/{reportId}/refute` (`{candidateId, expectedRevision, clientMessageId}`) → `202 {reportId, candidateId, reviewTurnId}`. 제안자와 다른 활성 검토자가 새 읽기 전용 턴에서 반증하며, 가용 검토자가 없으면 `409 reviewer_unavailable`로 거절한다. 자기 검토(`proposer == reviewer`), 미확인·위조·알 수 없는 판정, `expectedRevision` 불일치(`409 stale_report`), 커밋(`baseSha`)·근거 변경은 `proceed`로 인정하지 않고 `needs_check`로 유지하거나 무효화한다. 실제 사용처 등 반례가 확인되면 `keep`이다.
  - `POST /api/projects/{projectId}/self-improvement/reports/{reportId}/select` (`{candidateId, expectedRevision, clientMessageId}`, `P0-06` 예약) → `201 {reportId, candidateId, approvalId, policyEpoch, payloadSha256}`. 독립 반증(`proceed`)이 없으면 `409 refutation_required`, 이미 다른 후보를 골랐으면 `409 selection_conflict`, 결제·인증·데이터 이전·삭제·일괄 닫기 및 분류 불확실 제안은 `403 report_only`로 막는다. `P0-06` 구현 전까지 `bots.project_improvement_handoff` 표지로 `503 capability_unavailable`로 닫아 둔다.
  - 공통 오류 코드는 `404 report_not_found`(조회 불가·대상 없음 통합), `403 owner_required`(비소유자 쓰기), `400 invalid_request`(형식 오류·미지 필드), `409 request_conflict`, `409 stale_report`, `409 reviewer_unavailable`, `409 refutation_required`, `409 selection_conflict`, `403 report_only`다. `AFDESK_B_OFF=1`이어도 Class A/J 검증(소유권, 멱등성, 근거 대조, 독립 반증, 위조 `proceed` 차단, 변경 무효화)은 계속 강제한다.
- **영수증·서명·복귀 승인 CAS(`M-03`).** 영수증 수명주기는 `DRAFT → VALIDATED → (signoff_required=1이면 SIGNED_OFF → SEALED, 아니면 SEALED)`이며 검증 실패 시 `INVALID`다. 봉인 해시는 `SHA-256(UTF-8(JSON.stringify([artifactSha256, validatorsSha256, signoffApprovalId ?? "", externalEffectRef ?? ""])))`로 고정한다(`null`/미지정은 빈 문자열 `""`로 정규화). `signOffDeliverable`(`VALIDATED → SIGNED_OFF`)과 `NEEDS_YOU` 복귀는 단일 SQLite 트랜잭션 안에서 `(botId, botRunId, actionClass, payloadSha256, policyEpoch)` 조건부 CAS 소비(`bot_approvals`, 변경 행 1)가 성공할 때만 전이한다. `bot_runs.state = 'DONE'`은 모든 `required = 1` 산출물이 `SEALED`이고 `deliverable.sealed`가 기록된 경우에만 허용한다.
- **스크립트가 든 스킬의 승인 유지(#2714).** 실행 파일이나 스크립트가 든 스킬은 `status = 'approved'`인 승인이 있을 때만 활성화한다. 이 승인은 위 1회 소비의 예외다. 활성화해도 소비하지 않으며, 같은 봇·스킬·파일 내용(`payload_sha256`)과 정책 번호(`policy_epoch`)가 그대로인 동안 유지한다. 승인 요청의 만료 시각은 승인하기 전까지만 적용한다. 파일 내용이나 정책 번호가 바뀌면 다시 승인을 요청한다.
  - 승인 요청은 서버만 만든다. 승인이 없으면 `POST /api/bots/:id/skills/activate`는 스킬을 활성화하지 않고 `403 script_execution_not_approved`와 `approval`을 돌려준다. 승인 카드의 `skillScript`는 `{ skillId, skillName, treeSha256, files: [{ relPath, sha256, bytes }], keptUntil: "content_or_policy_change" }`이다.
  - 소유자와 `mobile:standard`가 승인할 수 있다. 프로젝트가 제한된 모바일 세션은 허용된 프로젝트에 속한 봇의 카드만 보고 결정한다. `mobile:readonly`는 결정할 수 없다.
- **스킬 화면에서 켜기(`#2714`).** `POST /api/bots/:id/skills/activate`는 `skillId`로 켠다. 서버가 그 봇의 설치된 스킬 폴더를 스스로 찾고, `GET /api/bots/:id/skills`와 이 요청의 응답·오류에는 서버 PC의 경로를 싣지 않는다. 그래서 `skillDir`은 주지도 받지도 않는다. `runId`는 선택이다. 보내면 그 봇의 있는 실행만 받는다. 안 보내면 서버가 감사용 실행 기록을 만들어 묶고, 그 기록은 모델 호출이나 작업을 시작하지 않는다. 부를 수 있는 쪽은 소유자, `ssh-attach`, `mobile:standard`(허용된 프로젝트의 봇)이고 `mobile:readonly`는 `403`이다. 승인 소비 규칙은 위 항목 그대로다.
- **일반 워크플로의 코딩 위임(#2328, B10).** `delegate_af`의 `approved=true`는 해당 단계의 코딩 위임 실행을 한 번 허가한다. 승인 소비만으로 `completed_steps`, `current_step_index`를 증가시키거나 단계 `succeeded`, 실행 `SUCCEEDED`를 기록하지 않는다.
  - 실행은 시작 시 `definition_version`과 `definition_sha256`을 고정한다. 승인 소비와 위임 완료 반영은 각각 같은 쓰기 트랜잭션 안에서 현재 정의, 봇, 단계 인덱스·종류·이름, 인계 세대의 일치를 검사한다. 정의 변경·삭제·재등록은 기존 인계의 실행 권한을 무효화한다.
  - `state_json`의 저장된 UTF-8 원문에 대한 SHA-256이 `state_sha256`과 일치해야 한다. 불일치, JSON 손상, 객체 형식 위반은 실행을 거절한다. 빈 객체 대체와 손상 상태의 재해싱을 금지한다.
  - 일반 워크플로의 `initialState.botRunId`는 예약 키다. 봇 실행의 종결은 서버가 생성한 연결이 확인된 실행에만 반영한다. 워크플로 상태 JSON은 연결 권한의 근거로 사용할 수 없다.
  - 실제 검증기 연결 전(Phase B)에는 미연결 `delegate_af` 실행과 승인 소비를 거절한다. 연결 후(Phase D)에는 승인 소비, 위임 제출 기록, `workflow_af_delegations` 연결, `RUNNING` 전이를 하나의 트랜잭션에서 기록한다. 실행 상태에는 선택적 위임 진행 정보를 추가할 수 있다.
  - 위임 단계는 §26.2 위임 완료 검증의 조건 1–3을 통과한 동일 `af_run_id`, 저장소, 단계의 `DONE_VERIFIED`와 유효한 `af_run_seals`를 같은 트랜잭션에서 확인할 때만 한 번 완료한다. 이후 다음 단계를 실행하거나 마지막 단계이면 `SUCCEEDED`로 전이한다. 다른 실행·저장소·단계·이전 세대에서 도착한 늦은 증거는 무시하고 현재 실행의 `RUNNING` 상태를 유지한다. 현재 실행의 완료 증거 누락·변조 판정 실패·봉인 해시 불일치·봉인 누락은 `FAILED`로 종결한다.
  - 정의 변경·상태 손상으로 무효화된 `NEEDS_YOU` 실행은 소유자 취소만 허용하고 늦게 도착한 `DONE_VERIFIED`·봉인은 무시한다. 종결 이후 도착한 응답은 실행 상태를 변경하지 않는다. 과거 `SUCCEEDED` 기록은 재작성하지 않는다.
- **놓친 워크플로 예약 건너뛰기(#5216, 소유자 결정 2027-01-02).** 봇 워크플로 예약(`type: "schedule"`)은 예정 시각에서 10분 넘게 지난 회차를 실행하지 않고 건너뛴다. 정확히 10분 늦은 회차는 실행하고, 그보다 늦으면 건너뛴다. 이 규칙은 봇 루틴의 `missedPolicy`와 자동화의 `catchUpMissed`에는 적용하지 않는다.
- **워크플로 예약 시간대(#5226, 소유자 결정 2027-01-02).** 봇 워크플로 예약(`type: "schedule"`)은 기존 예약과 새 예약 모두 현지 시간 계산 하나만 쓴다(`timezoneRule`과 `legacy` 계산 없음). `timezone`이 있으면 `CronTimezone::resolve_local`로 해당 IANA 지역과 서머타임 규칙(사라진 시각은 직후 첫 유효 시각, 반복 시각은 첫 1회)으로 계산한다. `CronTimezone::resolve_local`은 `UTC+09:00` 같은 고정 시차 값과 기존 약어(`KST` 등)도 해석하고 저장을 허용한다. 다만 웹 미리보기(`/api/schedules/preview`)는 IANA 이름만 계산하므로, IANA가 아닌 저장값은 오류 대신 안내 문구를 보인다. `timezone`이 없거나 이미 저장된 값을 풀 수 없으면 서버 컴퓨터의 시간대(`CronTimezone::Local`, `TZ` 환경 변수가 유효한 IANA면 그 값)로 계산한다. 새로 만들거나 `trigger`를 고칠 때는 알 수 없는 시간대를 `400 invalid_timezone`으로 거절하며, `trigger`를 보내지 않는 수정은 거절하지 않는다. 저장된 정의는 옮기거나 고치지 않아 정의 내용·해시·버전을 보존한다. 10분 제한(#5216)과 중복 방지 키 형식은 그대로 두며, 봇 일정·자동화의 `timezoneRule`(#4659)은 바꾸지 않는다.
- **워크플로 취소 뒤 `af abort` 완결(#5220, #5253).** `cancel_workflow_run_with_result`는 한 트랜잭션에서 `workflow_runs.status = 'CANCELLED'`(단, 이미 `SUCCEEDED`·`FAILED`·`CANCELLED`면 상태를 덮어쓰지 않음)와 연결된 진행 중 위임(`PENDING`·`SUBMITTED`·`RUNNING`·`NEEDS_YOU`)의 `CANCELLED` 전이를 함께 기록한다. `af_run_id`가 있거나 `start_attempted = 1`이면 `afAbort = 'pending'`을 같이 적고, 둘 다 아니면 `afAbort`를 적지 않는다. 이미 `SUCCEEDED`·`FAILED`로 끝난 워크플로에 늦게 온 취소는 `workflow_runs.status`를 절대 `CANCELLED`로 덮어쓰지 않고(`workflow.run.cancelled` 이벤트 미발행), 연결된 진행 중 위임이 남아 있으면 `reason = 'workflow_cancelled_after_terminal'`로 `CANCELLED` 전이·중단 요청(`af abort` 또는 `NEEDS_YOU` 즉시 조회)까지 수행한다. 이미 `run.done`이 검증되어 `WorkflowDelegationAdvance::Ignored`로 닫히거나 대체·`NEEDS_YOU`로 정리되는 `close_orphaned_workflow_delegation`은 `CloseOnly`로만 상태·사유를 닫고 `afAbort` 기록이나 `af abort` 호출을 하지 않는다(`WCA2`). 살아 있는 고아 위임의 폴러(`poll_af_delegation_until_terminal`), 늦은 `af start` 완료(`submit_persisted_delegation`), 불확정 `af start` 실패(`fail_uncertain_workflow_or_delegation`, 거절 `af_start_declined` 제외), 부팅 복구(`abort_cancelled_workflow_delegation_on_boot`·`lookup_and_bind_workflow_af_run_or_needs_you`)는 워크플로가 `CANCELLED`·`FAILED`·`SUCCEEDED`이면 `reason = 'workflow_cancelled_after_terminal'`(`CANCELLED`는 `'workflow_cancelled'`)로 `CANCELLED` 전이·조회·`af abort`를 수행하며, 기존 `workflow_cancelled_after_terminal` 사유는 이후 바인딩·재진입·`unknown` 기록 시 `workflow_cancelled`로 덮어쓰지 않는다. 취소 응답의 `workflowRun` 객체는 기존 `WorkflowRunRecordSchema`(`z.strictObject`) 호환성을 위해 필드를 추가하지 않고, 최상위 봉투에만 `cancelOutcome`(`cancelled`·`already_cancelled`·`already_terminal`)과 `already_terminal`일 때 `residualDelegationsStopped`·`residualAbortsRequested`·`notice` 안내 문구를 돌려준다. 취소 라우트는 취소 커밋부터 인메모리 취소, 연결 위임 중단, 이벤트 동기화까지 하나의 `tokio::spawn` 안에서 실행하고 그 결과를 기다린 뒤 같은 응답을 돌려준다. 실행 ID가 이미 있던 위임은 취소 라우트가 `af abort`를 보낸다. 실행 ID가 없던 취소 위임은 `bind_cancelled_af_delegation_run_id_for_abort`(`status = 'CANCELLED'`, `af_run_id` 비어 있음, `afAbort`가 `pending` 또는 `unknown`)로 실행 ID를 원자적으로 먼저 저장한 주체(`af start` 완료 경로, 부팅 조회, 취소 뒤 조회) 한 곳만 `af abort`를 보낸다. `af start`가 불확정 실패(시간 초과·호출 오류·실행 ID 누락·영속 실패)로 끝났는데 위임이 이미 취소됐거나 `NEEDS_YOU`(`start_attempted = 1`, 실행 ID 없음)를 취소하면 재시작 없이 `af status --board`로 조회한 뒤 중단한다. 실행 ID 저장이 DB 오류로 실패하면 최대 3번 시도하고, 그래도 실패하면 소유권을 확인할 수 없으므로 중복 전송을 감수하고 `af abort`를 바로 보낸다. `ensure_cancelled_abort_and_send`의 DB 오류 분기도 단일 실행 슬롯과 타임아웃 재시도 경로(`send_af_abort_and_record_with_shutdown`)를 그대로 타며, DB 미기록으로 `record_af_abort_timeout`이 `NotPending`을 반환해도 상한(3회, `WCA6`) 내에서 백오프 재시도 및 최종 `failed`(`af_abort_timeout`) 최선 노력 기록을 수행한다. `mark_cancelled_af_delegation_abort_pending`은 `afAbort`가 `ok`·`pending`·`failed`인 행을 재진입시키지 않으며(`WCA6` 상한 보장), 전이 시 `afAbortReason`과 `afAbortNextRetryAt`을 제거한다. 조회가 먼저 실행 ID를 못 찾아 `afAbort = 'unknown'`이 돼도 나중에 `af start`가 실행 ID를 돌려주면 재바인딩해 중단한다. 실행 ID를 못 찾아 적는 `unknown`은 `af_run_id`가 비어 있을 때만 기록해, 다른 경로가 이미 중단 중인 행을 덮지 않는다. 프로젝트를 읽다가 난 일시적 DB 오류는 `unknown`이 아니라 `pending`으로 둔다. `af abort`가 10초 시간 초과(`af_abort_timeout`)로 끝나면 즉시 영구 `failed`로 버리지 않고 최대 3회(`AF_ABORT_TIMEOUT_MAX_ATTEMPTS = 3`)까지 지수 백오프(기본 1초, 최대 30초)로 재시도한다. 상한 미만에서는 `afAbort = 'pending'`, `afAbortReason = 'af_abort_timeout'`, `afAbortAttempts`, `afAbortNextRetryAt`을 기록해 프로세스 내 백오프 재시도와 부팅 복구(`retry_pending_abort_on_boot`)가 모두 재진입할 수 있게 두고, 상한에 도달하면 `afAbort = 'failed'`, `afAbortReason = 'af_abort_timeout'`으로 최종 확정하며 `afAbortNextRetryAt`을 제거한다. 비시간초과 오류(`af_abort_failed`, `af_abort_unavailable`)는 즉시 `afAbort = 'failed'`로 기록한다. 서버 인스턴스당 `delegation_id` 단위 단일 실행 슬롯으로 동시 중복 `af abort` 재시도를 막으며, 취소 라우트·불확정 실패 조회·부팅 회수 경로 모두 `shutdown_rx`를 전파해 종료 시 대기 중인 재시도 태스크를 즉시 정리한다. 부팅 회수는 단일 순차 작업으로 항목마다 종료 신호를 확인하며 `afAbort = 'pending'`인 행과 `workflow_runs.status IN ('CANCELLED', 'FAILED', 'SUCCEEDED')`인데 위임이 아직 진행 중(`PENDING`·`SUBMITTED`·`RUNNING`·`NEEDS_YOU`)인 이전 버전 중단 DB 행만 회수한다. 이미 `CANCELLED`이고 `afAbort`가 없는 행(외부 중단·늦은 완료·구버전 이력)은 건드리지 않는다. `afAbort = 'pending'`인 행은 `afAbortAttempts`가 상한 이상이면 재호출 없이 최종 `failed`(`af_abort_timeout`)로 닫고, `afAbortNextRetryAt`이 미래면 남은 시각까지 대기한 뒤 재시도한다. `af status --board` 조회가 시간 초과·오류로 실패하면 `afAbort = 'pending'`을 그대로 둬 다음 부팅에서 다시 시도하고, 정상 응답에서 실행 ID를 못 찾거나 프로젝트 경로가 없으면 `afAbort = 'unknown'`으로 남긴다. 부팅 조회가 실행 ID를 `RUNNING`으로 저장한 뒤 워크플로 상태를 다시 읽어 `CANCELLED`·`FAILED`·`SUCCEEDED`면 즉시 중단한다.

### 26.3 Desk 봇 `estop`과 코딩 `af` 중단의 비침범 (`M-07`, `F-05`, `F-06`)

> **2027-01-02 소유자 결정 (`#5237`, `ADR-0035` §11): 전역 E-Stop 전면 폐기.**
> 5-PR 전환(PR 1 모델·ADR·계약 → PR 2 복원 안전·이행 준비 → PR 3 부팅 이행 활성·`410 estop_retired` → PR 4 내부 검사·변이 게이트 정리 → PR 5 임시 와이어 호환·`410` 스텁 제거)을 거쳐 `desk_flags.estop`·`POST /api/bots/estop`·`/release-challenge`·MCP `desk_bots_estop`를 전면 폐기한다. **독립 안전장치**(`host_boot_hold`, `scope_paused`, `project_paused`, `settings.automations.enabled`, 개별 봇/대화/작업/루틴/그룹방 일시정지·중단, 공장 `kill-switch`, `workspace_lease` 폴더 잠금, 승인·보관 보호)와 **단조 증가 `estop_epoch` 세대 카운터**(원격 작업 계획 서명·복원 차단막·승인 세대 무효화)는 그대로 보존한다.
>
> **구버전 `desk_flags.estop = 1` DB 1회성 안전 이행 7대 불변식 (PR 3 발효):**
> 1. **부팅 이행 순서**: `finish_connection`에서 끊긴 턴 재시작 예약(`server-rs/crates/af-desk-db/src/migrate.rs:874`)보다 **먼저** 실행해 중단된 턴이 재시작 예약으로 다시 생성되지 않게 한다.
> 2. **복원 재기록 중지**: 백업 복원(`server-rs/crates/af-desk-server/src/host_adopt.rs:1185-1196`)이 마이그레이션 뒤에 `estop='1'`을 다시 쓰지 않도록 바꾸고, 복원 시 세대 증가(승인 무효화)만 유지한다.
> 3. **`estop_epoch` 세대 카운터 보존**: `server-rs/crates/af-protocol/src/hybrid_worker.rs:945`, `:1342` 등 원격 서명·복원 차단막·14개 DB 테이블에서 쓰이므로 `0`으로 초기화하지 않고 단조 증가(+1) 값으로 보존한다.
> 4. **무단 자동 실행 `0`회 (파일-DB 2단계 크래시 안전 순서)**: ① `settings.json` 파일에 `automations.enabled = false`를 먼저 원자적으로 저장·확정(`server-rs/crates/af-desk-db-base/src/write.rs:108`, `write_atomic_json_file`)한 뒤, ② SQLite 트랜잭션에서 `desk_flags.estop`을 지운다(두 단계 사이 크래시·실패 시 다음 부팅에서 `desk_flags.estop`이 남아 멱등 재실행한다). 같은 트랜잭션에서 `estopped`/`active` 봇을 모두 `paused`로 전환하고(기존 해제처럼 `active` 복귀 금지), `automation_schedules.enabled_override`는 `true` 덮어쓰기만 해제한다(명시적 `false` 덮어쓰기는 보존, `NULL` 일괄 초기화 금지, `server-rs/crates/af-desk-server/src/automation_engine.rs:714-728`). 팩토리 `autonomy_mode`는 `assisted`로 하향하고(`server-rs/crates/af-desk-server/src/factory/loop_task.rs:1268`), 대기 한도 재개·재시작 이어 하기·완료 점검·워크플로 핸드오프는 만료 처리한다(`pm_swarm_slices` 행 삭제 금지). `ESTOPPED` 방은 `HALTED_LOOP`로 전환해 영구 잠금을 해소한다(`estop=0` DB 잔존 방 포함). 진행 중인 코딩 `af` run에는 신호나 `af abort`를 보내지 않는다.
> 5. **폐기 쓰기 API 계약**: `POST /api/bots/estop`·`/release-challenge`는 `410 Gone` (`code: "estop_retired"`)을 반환하고 본문의 `active`/`estopEpoch`를 해석하지 않는다.
> 6. **임시 읽기 호환 조건**: `GET /api/bots/status`의 임시 `estop: false` 호환은 1회성 이행 성공 후에만 반환한다(이행 전·실패 시 `false` 강제 금지). 클라이언트는 `ok`·`botCount`만 필수로 읽고 `estop` 누락·오류를 "해제됨"으로 안내하지 않는다.
> 7. **독립 안전장치 보존**: 위 독립 안전장치와 개별 제어 동사(`PATCH /api/bots/{botId}`, `POST /api/bots/{botId}/conversations/{conversationId}/stop`, `POST /api/bots/rooms/{roomId}/halt`, `PATCH /api/bots/{botId}/routines/{routineId}`)는 그대로 유지한다.

- **재기동 토큰 무효화 (`F-05` 보존 규칙).** 서버 재기동 시 `estop_epoch` 세대 카운터를 보존하며, `HarnessGate`는 프로세스당 임시 무작위 서명 키(`randomBytes(32)`)만 사용해 재기동 이전 capability 토큰을 자동 무효화하고, `CredentialBroker`도 재기동 시 기존 `af_tok_*` 토큰을 전부 무효화한다. *(전환 전 구버전에만 적용되던 `desk_flags.estop` 재수화 및 읽기 실패 시 `estopped = true` 강제는 PR 3 발효와 함께 폐기한다.)*
- *(아래 네 항목은 PR 3 발효 전 구버전 전환 호환 규칙이다)*
  - **코딩 `af` 비침범(`M-07`, `ADR-0005` `DC2`).** Desk `estop`(`desk_flags.estop = 1` 영속 및 `estop_epoch` 증가)은 **Desk 서버가 시작하는 모든 실행(§30.1의 실행 지점 전부: 일반 세션 턴, 봇 턴, 방 턴, 루틴 디스패치, 자동화 실행, 봇 워크플로 단계, 역할 턴, 새 `af start` 호출, 블랙박스 노드와 위임 폴링·대기, `HarnessGate`, `CredentialBroker`, `InputArbiter`)을 즉시 정지**(새 시작은 누가 시작했든 `estop_active`로 거부하고, 돌던 실행은 §30.3대로 끊으며, `WAITING_DELEGATION` 포함 비종결 봇 run은 종결 상태 `ESTOPPED`로 전이)하며, **진행 중인 코딩 `af` run에 `af abort`나 취소 신호를 보내지 않는다.** 긴급 정지(`estop`)·일시정지·`policy_epoch`·출처 제약은 지속 대화 턴과 도구 호출 양쪽에 적용한다. 진행 중인 위임 `af` run은 UI에 읽기 전용 링크로 노출해 사람이 §7.2 경로로 직접 조회·중단할 수 있게 하며, `estop` 해제 뒤 후속 확인은 새 `af` CLI 읽기로 상태를 조회한다.
  - **공장 루프와의 구분 (§7.7).** `desk_flags.estop = 1`일 때 공장 루프(§7.7)는 pass 문지기에서 즉시 정지해 새 `af` 호출을 0건으로 막되, 이 절의 비침범 규칙대로 진행 중인 코딩 `af` run에 `af abort`를 보내지 않는다. 반면 사람이 공장 전용 `kill switch`를 켠 경우(`HostMode::Normal`·`estop == false`)에만 §7.7 규칙으로 PR이 없는 미종결 빌드에 `af abort --cause user`를 보낸다.
  - **모바일 세션의 해제.** 모바일 세션의 `estop` 해제는 생체 서명 검증 뒤에만 허용한다.
  - **해제 토큰 제한.** 봇·세션 토큰은 `estop`을 해제할 수 없다. MCP `desk_bots_estop`의 해제는 설치 토큰만 허용한다.
- **호스트 제어 평면 경계(`F-06`, §6·§7 연동).** TypeScript 측 `fenced-lease`나 OOB 직렬 큐는 Core `af` 최종 writer가 lock 안에서 호스트 lease epoch를 원자적으로 검증하도록 `design/model/src/bin/abort_model.rs`·`gates_model.rs`와 `CONTRACTS.md`를 선행 개정하기 전까지 `af` 쓰기 루프에 배선하지 않는다. 사람의 `af abort` / `af hold`는 어떤 경우에도 OOB 큐 뒤에 줄 서지 않고 §7.2 직접 호출 경로를 유지한다.

### 26.4 서버 DB(`<home>/agentflow.db`) Drizzle 통합과 백업·복원 안전 정화 (`F-04`, `M-05`, `F-26`, `C-1`)

- **단일 Drizzle 스키마와 트랜잭션(`F-04`, `ADR-0005` `DC1`).** 비코딩 봇 도메인의 영속 테이블(P4 코어·런타임·지속 대화·룸·메모리·위임·트리거·티켓)은 SQL 마이그레이션(`server-rs/crates/af-desk-db/migrations/`, 적용기 `af-desk-db/src/migrate.rs`)으로 통합 관리하며, 운영 DB에 Drizzle 밖의 `CREATE TABLE IF NOT EXISTS` 자동 생성이나 다중 `DatabaseSync` 핸들 중첩 `BEGIN IMMEDIATE`를 두지 않는다(단일 핸들 + `SAVEPOINT` 지원 코디네이터). 지속 대화 식별자·메시지·재전송 방지 키·원본 작업 참조는 이 단일 스키마에 보존하고 기존 세션 기록은 참조로 재사용하되, 코딩 상태·승인 답·완료의 사본을 두지 않는다.
- **온라인 백업 및 민감 상태 제외(`F-26`).** `<home>/agentflow.db`(레거시 계약 명칭 `desk.db` 및 레거시 `codeden.db` 읽기·백업 복원 호환 유지) 백업은 실행 중 파일 복사가 아닌 SQLite 온라인 일관 스냅샷(`VACUUM INTO`)으로 생성하며, 기본값(`!includeVault`)에서는 `vault/`와 Chromium 쿠키·세션·`*-wal`/`*-shm` 파일을 명시적으로 제외하고 암호문구 최소 길이(`>= 12` Unicode 코드포인트)를 강제한다.
- **기억한 비밀 값을 디스크에서 지우지 못할 때(`#2878`).** 전에 디스크에 기억한 비밀 값을 메모리에만 두도록 바꾸거나 연결의 종류를 바꾸는 저장은, 디스크의 옛 값을 지울 수 없으면 아무것도 바꾸지 않고 `500 vault_write_failed`로 거절하며, 이유와 다시 저장하는 방법을 응답에 적는다.
- **비밀 값 파일 보존(`#2878`).** 연결과 MCP의 비밀 값을 디스크에 기억하라는 저장에서, 서버는 전에 저장한 비밀 값 파일(`<home>/vault.enc.json`)이 있는데 읽지 못하면 파일을 바꾸지 않고 `500 vault_write_failed`로 거절하며, 이유와 다시 저장하는 방법을 응답에 적는다. 브라우저 로그인으로 연결하는 경우에는 로그인을 시작할 때 같은 조건을 먼저 확인해 같은 코드로 거절한다. 그 밖에 메모리에만 두는 저장과 이미 연결된 비밀 값은 그대로 동작한다. 전에 저장한 파일이 없는 경우의 동작은 바꾸지 않는다.
- **복원 시 `<home>/agentflow.db` 원자적 정화 및 교체(`M-05`, `C-1`).** Desk 서버는 **살아 있는 동안 내내** `<home>/desk.server.lock`의 상호배제 잠금(커널 `flock`/`LockFileEx` 또는 PID 검증 배타 잠금)을 보유한다. 복원은 같은 `<home>/desk.server.lock` 배타 잠금을 획득해 **열린 서버 프로세스·DB 연결이 0임을 증명한 상태**에서만 수행하며, 스테이징 디렉터리는 원자적 `rename()`을 위해 `<home>/agentflow.db`와 **동일 파일시스템**에 둔다. 기존 운영 `<home>/agentflow.db`(또는 레거시 `codeden.db`)가 있으면 먼저 `PRAGMA wal_checkpoint(TRUNCATE)`로 WAL(특히 WAL에만 있을 수 있는 `estop=1`)을 본 파일에 플러시한 뒤 `live_epoch = MAX(bots.policy_epoch)`, `live_estop`, `live_estop_epoch`를 읽고 닫는다(빈 `<home>`이면 `0`). 이어 스테이징 `agentflow.db`(레거시 아카이브의 `codeden.db`/`desk.db` 엔트리 매핑 수용)를 열어 단일 `BEGIN IMMEDIATE` 트랜잭션 안에서 다음 다섯 항목을 모두 커밋하고 `PRAGMA wal_checkpoint(TRUNCATE)` → 닫기 → 읽기 전용 재열람 검증 → 닫기 및 스테이징 측 임시 `-wal`/`-shm` 제거에 성공한 뒤에만 기존 운영 `agentflow.db-wal`/`agentflow.db-shm`을 제거하고 `rename()` + 부모 디렉터리 `fsync`로 교체한 뒤 잠금을 해제한다(하나라도 실패하면 fail-closed 거부, 운영 경로 무변경):
  1. `estop_epoch = MAX(COALESCE(live_estop_epoch, 0), COALESCE(backup_estop_epoch, 0)) + 1`로 단조 증가 세대 차단막을 보존한다. **(`#5237` 개정, PR 3 발효)**: 구 `desk_flags.estop = MAX(live_estop, backup_estop)` 재기록은 폐기한다. 스테이징 단계(`sanitize_and_verify_restored_desk_db`)는 스테이징 `agentflow.db`의 SQLite 정화(`automation_schedules.enabled_override = true` 해제·`false` 보존, `estopped`/`active` 봇 `paused`, `ESTOPPED` 방 `HALTED_LOOP`, 세대 `MAX+1`)만 수행하며 라이브 `settings.json`을 건드리지 않으므로 스테이징 실패 시 운영 경로 무변경이 보장된다. 교체 커밋 단계에서 병합 `estop`(`live || backup`, `1`·`true`·`on`)이 활성이면 ① 라이브 `settings.json`에 `automations.enabled = false`를 먼저 원자 저장·확정(`server-rs/crates/af-desk-db-base/src/write.rs:108`, `write_atomic_json_file`)한 뒤 ② 스테이징 DB를 `rename()`한다(두 단계 사이 크래시 시 라이브 DB는 무변경이다. `live=1`이면 다음 부팅에서 이행을 재실행하고, `live=0`이면 복원을 다시 실행하며 자동화 꺼짐만 남는 fail-safe다).
  2. 모든 봇의 `policy_epoch`를 `MAX(COALESCE(policy_epoch, 0), COALESCE(live_epoch, 0)) + 1`로 상향한다.
  3. 미결 `bot_approvals` 및 대기 action ticket을 전량 `void` 처리한다.
  4. 진행 중(`pending`/`claimed`) credential 사용 기록과 실행 중(`executing`) `side_effect = 1` 스텝을 `uncertain`으로 표기하고, 해당 비종결 `bot_runs`를 `NEEDS_YOU`로 전이한다.
  5. 모든 `routines`를 `paused`로 전환한다.
- **철회 기억의 복원 미리보기와 소유자 항목별 복구 (`#1420` 선택지 (가), Phase 1 서버 전용).**
  - **기본은 철회 유지.** 오프라인 복원(`restore_backup_offline`)은 허용 목록을 받지 않는다. 운영 `bot_memory_tombstones`를 모두 보존하고(`memoryTombstoneSanitization.preservedTombstones`) 철회된 기억은 0건 되살린다. 철회 해제는 아래 복구 동작 하나뿐이다.
  - **미리보기 `POST /api/bots/backups/memory-restore/preview`.** 본문은 `fileName` 또는 `backupId` 하나다. 서버는 백업 파일을 읽기 전용으로 열고, 운영 DB의 묘비 중 운영 노트가 없고 봇이 있으며 백업에 노트가 있는 항목만 돌려준다. 응답은 `200 { items: [{ botId, noteId, backupRev, tombstoneRev, forgottenAt, status, provenance, titlePreview, bodyPreview, bodySha256 }], defaultAction: "keep_forgotten" }`다. `titlePreview`(80자)·`bodyPreview`(160자)는 비밀 가림(`af-redact`) 뒤 자른 값이며 원문 비밀을 싣지 않는다. 운영 DB와 백업 파일을 바꾸지 않는다.
  - **항목별 복구 `POST /api/bots/backups/memory-restore/unforget`.** 본문은 `fileName` 또는 `backupId` 하나와 `items: [{ botId, noteId }]`(1–64개, 중복은 하나로 본다)다. 본문과 `items[]` 항목의 다른 필드는 `400 invalid_unforget_request`다. 한 `BEGIN IMMEDIATE` 트랜잭션에서 고른 항목마다 묘비를 지우고 백업 노트를 `rev = MAX(backupRev, tombstoneRev) + 1`로 넣고 `memory_generation`을 올리고 `bot.memory.changed`(`action: "unforget"`)를 남긴다. 고른 항목 중 하나라도 묘비·백업 노트가 없거나 운영 노트가 이미 있으면 `409 unforget_not_eligible`, 백업 노트가 저장 시 비밀 검사·길이 검사를 통과하지 못하면 `400 secret_detected` 등 저장 경로와 같은 코드, 활성 한도를 넘으면 `409 active_limit_exceeded`로 전체를 거절하고 0건을 바꾼다. 새 노트의 `body_sha256`은 백업 값을 쓰지 않고 `body`에서 다시 계산한다. 백업 파일은 `mode=ro&immutable=1`·`trusted_schema = OFF`로 열고, 열기·읽기 실패, `p4_bot_memory_notes`가 표(`table`)가 아님, 열 형식 오류, 운영 테이블 `CHECK` 제약·허용 값(`provenance`·`status`·0/1 값·`rev >= 1`)을 어긴 행은 미리보기와 복구 모두 `409 backup_memory_unreadable`로 거절하고 0건을 바꾼다. 응답은 `200 { restored: [{ botId, noteId, rev, clearedTombstoneRev, memoryGeneration }], keptForgotten }`다. `keptForgotten`은 커밋 뒤 운영 DB 전체에서 봇이 있고 같은 `(botId, noteId)` 운영 노트가 없는 `bot_memory_tombstones` 수다(미리보기 후보 집합과 같은 기준, 백업 존재 여부는 따지지 않는다).
  - **복구 뒤.** 복구한 노트는 `/memory`, `/memory/pack`, 다음 턴 전달에 나타나고 서버 재시작 뒤에도 남는다. 고르지 않은 철회 노트는 그대로 묘비를 유지하며 같은 `noteId` 쓰기는 `409 note_forgotten`이다.
  - **권한과 표지.** 두 경로는 §28 `bots.memory_restore_review` 표지 뒤에 있다. 표지가 `disabled`이면 `503 capability_unavailable`로 0건을 바꾼다. 표지를 통과해도 로컬 Desk 소유자 세션(`desktop_owner:`, `Local` 진입)만 허용한다. 모바일 표준·읽기 전용 토큰은 `403`, 철회·무효 토큰은 인증 단계의 `401`이며 모두 0건을 바꾼다. `host_mode`가 `Normal`이 아니면 기존 복원과 같은 `409`다.
- **재해 복구 사본과 Desk 백업의 구분, 헤드리스 호스트 결속·모드·`adopt` (#135).**
  - **사본 두 가지의 구분.** (가) **재해 복구 사본**은 데이터 볼륨(`/data`: 저장소·원장·af 상태 뿌리·Desk home) 전체의 KMS 암호화 EBS 시점 스냅숏이며 `vault`·쿠키·WAL·설치 토큰이 모두 포함되므로 비밀이 든 사본으로 다룬다. (나) **Desk 백업**은 위 `<home>/agentflow.db`의 `VACUUM INTO` 스냅숏이며 기본값은 `vault`·쿠키·WAL을 제외한다.
  - **결속과 부팅 가드 모드.** 헤드리스 호스트(`headlessHost` 플래그)는 루트 볼륨의 `/var/lib/afdesk/binding.json`에 `{machineId, dataVolumeSerial}`을 저장하고, 부팅 가드가 `/data`를 읽기 전용으로 먼저 올린 뒤 `/run/afdesk/mode`(tmpfs, 부팅마다 비어 시작)에 모드를 정한다:
    - `boot-hold`: 결속 일치 시 부팅 직후 기본값(`/data` rw, 서버·러너·상시 타이머 기동, Serve 원함대로).
    - `normal`: 결속 일치 + 이번 부팅에서 사람이 재개함(`afdesk-hostctl resume`이 `boot-hold`에서만 `normal`로 바꾸고 서버가 응답 뒤 스스로 종료해 `Restart=always`로 `normal` 기동 경로를 처음부터 탄다).
    - `quarantine`: 결속 불일치·읽기 실패·`dataVolumeSerial` 비어 있음(`/data` **읽기 전용**, 서버·러너·타이머 미기동, `tailscale serve reset`). 모드 파일이 없거나 읽지 못하면 서버는 뜨지 않는다.
    - `adopting`: `codeden host adopt` 진행 중 미완료(`/data` rw, 서버·러너·타이머 미기동, 재실행 멱등).
  - **`boot-hold`의 기동 경로(기본은 "막음").** 조회와 사람의 조작에 필요한 경로(`extensionHost.init()`, `af.start()`, `createAfInboxBridge({observePr: false})`, 업데이트 방송 구독, `af.prepareHost()`/Serve 정리/`listen`, 서버 lock 쓰기, `projection.db`의 끝나지 않은 쓰기 되돌리기(§20.1, 새 내용은 쓰지 않음), `startHomeRunner` 붙기, 그리고 `GET /api/snapshot` 기능 표지 응답용 읽기 전용 `af` 프로브 `af state-root`·`af --version`·`af capabilities --json` 및 구버전 `af` 폴백 시 읽기 전용 도움말 조회 `af --help`·`af review set --help`·`af start --help` — 모두 상태 무변경)만 켠다. 대기 세션 시작(`lifecycle.start()`), `afRuntime.start()`, 봇 부팅 복구·미디어 복구·드라이버, `orchestration`, `github` 동기화, `redetector`, `usage`, `automations`, `factory`(§7.7 공장 루프 기동·pass 문지기 및 `factory/{tick,scout,admit,resume}`·자율 모드 상향 `409 host_boot_hold`), `worktreeCleanup`, `unwatchedApprovals`, `generatedImages`, `prFeedback`, `autoRetry`, `checksLoop`, `inboxSettler`, `searchBackfill`, `setup.status`, `sandboxes.reattach`, **QA 배정**은 모두 막는다. 새 일을 시작하는 조작(세션 시작, 화면의 run 시작)은 `409`(`host_boot_hold`)로 거절하고, 조회·취소·보류·일시정지·QA 승인·재개는 허용한다.
  - **`codeden host adopt` 정화.** 원본 인스턴스 종료와 원본 GitHub 자격·Tailscale 노드 폐기 확인(`--original-retired`) → `/data` rw + `adopting` → 사람이 `af hold --global --pause` 실행 → `codeden host adopt --commit`이 `af status --all --board`의 `global.hold == {mode: "pause", drained: true}`를 확인한 뒤 `<home>/desk.server.lock` 배타 잠금과 동일 파일시스템 스테이징 원자 교체로 위 5항목 정화에 더해 다음을 실행한다: **(6) 끝나지 않은 QA 작업 → `unknown`, 미결 QA 승인 `void`, QA 임대 회수, (7) 설치 토큰과 러너 lock 재발급 및 데스크톱·폰·QA 노드 세션 전부 삭제.** 완료 후 새 결속을 쓰고 모드를 `boot-hold`로 둔다(중간 실패·`ENOSPC` 시 `adopting` 유지, 운영 DB 무변경).

### 26.5 Opaque Fill 및 샌드박스 격리 경계 (`F-09`, `F-17`, `M-12`, `M-13`)

- **개인 계정(#1999).** §26.10은 사용자 직접 인증만 다룬다. 아래의 보류된 자동 입력 설계를 활성화하지 않는다. `credential_fill`과 `vault_fill`을 계속 거절한다. 보호된 인계가 불가능하면 인증을 중단한다.

- **Vault 키 보관·AAD 분리·단일 신뢰 경계(`F-09`).** (보류, 2026-12-05: 아래의 Electron 신뢰 경계는 Electron 셸이 `c23a631e8`에서 제거된 뒤에도 문구를 바꾸지 않았다. 봇 브라우저와 Opaque Fill은 1차에 기능 표지로 닫고 `credential_fill`은 계속 거절하며, 경계는 옮길 때 설계 변경 절차로 다시 정한다. `design/SPEC/notes/ts-retirement-gap-closure.md` U6.) AES-256-GCM 암호·복호 순수 라이브러리(`vault-crypto.ts`; 초기 P3-2 위치는 `apps/server/src/security/vault-crypto.ts`이며 Wave 7 배선 시 `lint-electron-boundaries` 준수를 위해 `apps/desktop`과 `apps/server`가 공유하는 워크스페이스 패키지 `packages/security/src/vault-crypto.ts`로 승격한다)의 저장 시점 복호화 AAD는 정적 `VaultAadBinding`(`[VAULT_MAGIC, hostId, ownerId, vaultId, origin, purpose]`)만 사용한다. 1회성 `(botId, botRunId, origin, urlSha256, elementSha256, policyEpoch, useId)` 결속은 `bot_approvals` CAS와 `VaultUses.claim`에서 원자적으로 검증한다. Vault 마스터 키 보관(OS 키체인 언래핑)·암호화/복호화·CDP `Input.insertText` 및 직후 `Buffer` 0-초기화는 Electron Main 단일 신뢰 실행기가 전담하며, Server는 암호문과 `VaultAadBinding` 메타데이터만 전달한다(IPC 평문·키 직렬화 0; Electron Main이 없는 헤드리스 모드에서는 `credential_fill`을 fail-closed 거부).
- **Fail-closed 입력·스크린샷·중첩 저장소 보호(`F-17`, `M-12`, `M-13`).** `InputArbiter` 부팅 기본 소유자는 `"none"`이다. 민감 필드가 활성화된 페이지의 스크린샷 마스킹은 프레임별 `liveBoxes`와 `dpr`을 필수 요구한다(누락 시 전송 거부). 중첩된 `.git`·`.agent-flow` 쓰기 차단은 macOS Seatbelt(정규식 재귀 차단), Linux `bwrap`(재귀 탐색 마스킹, 안전 마운트 불가 시 fail-closed 거부), Windows(AppContainer 거부 ACL 또는 `D5` Tier 2 전용) 전 플랫폼에서 동등하게 집행한다. 봇 턴 쓰기 권한(`BotWorkspaceWrite`)에서 프로바이더별 집행은 다음과 같다: Claude는 인자에 `--disallowedTools`로 cwd 아래 임의 깊이의 `.git`·`.agent-flow` 항목과 그 하위에 대한 `Edit`·`Write` 거부 규칙을 추가하며, 소문자 철자와 문자 클래스 철자(`.[gG][iI][tT]`, `.[aA][gG][eE][nN][tT]-[fF][lL][oO][wW]`)를 함께 낸다. Claude 매처의 글롭 대소문자 처리와 문자 클래스 지원은 [미확인]이며, 매처가 문자 클래스를 인정하지 않으면 대소문자를 구분하지 않는 파일 시스템(macOS 기본)에서 대소문자만 바꾼 철자(`.GIT`)로 우회하는 위험이 남는다. AGY는 권한 요청 시점에 대상 경로의 `.git`·`.agent-flow` 구성 요소(ASCII 대소문자 무시)를 글자 그대로 정규화한 경로와 심볼릭 링크를 푼 경로(`canonicalize`는 링크를 먼저 풀고 그 뒤에 `..`를 적용한다) 두 쪽 모두에서 검사해 거절하고, 편집·쓰기·삭제·이동 모두 글자 경로와 푼 경로가 모두 작업공간 안에 있어야 허용한다. 삭제·이동 대상은 `*?[{`를 포함한 구성 요소(작업공간 루트 자신의 이름은 제외)가 하나라도 있으면 거절한다. 대상이 디렉터리이면 푼 경로와 글자 경로를 각각 끝까지 풀어(마지막 구성 요소가 링크면 그 대상 디렉터리) 같은 디렉터리는 한 번만, 요청 하나가 공유하는 깊이·항목 수 상한 안에서 훑되 훑는 중에는 심볼릭 링크를 따르지 않고, 보호 이름이 있거나 상한을 넘거나 읽을 수 없거나 존재하지 않는 대상 외의 오류가 나면 거절한다. 이 검사는 요청 시점에만 일어나므로 승인과 실행 사이에 외부 프로세스가 보호 항목을 만드는 경합은 막지 못한다(잔여 위험). **Codex는 이 요청 시점 거부 수단이 없어 잔여 위험이 남는다**: Codex 샌드박스의 쓰기 가능 루트 안에서 중첩 `.git`·`.agent-flow` 쓰기는 프로바이더 수준에서 막지 못하고 OS 샌드박스 계층에 의존한다(위 "전 플랫폼 동등" 문장은 Codex 봇 턴에는 적용되지 않는다).
- **호스트 읽기 전용 프로젝트 발견 도구 경계(`ADR-0005` `DC3`).** 호스트는 인증된 대화에 최소 등록 카탈로그(`list_registered_projects`)와 별도 열람권 범위 안의 읽기 전용 상태·파일 조회(`inspect_project_status`, `read_project_file`)를 제공할 수 있다. `read_project_file`은 열람권이 부여된 등록 프로젝트 루트 내부만 허용하며 절대경로·상위 디렉터리 탈출(`..`)·심볼릭 링크 탈출·`.git`·`.agent-flow`·시크릿 파일을 차단하고, 읽은 파일 내용은 출처가 있는 데이터(`I4`·`I5`)로 취급한다. 목록 조회·파일 열람·코딩 위임(`af_delegate`)은 독립된 권한이며, 카탈로그 조회나 `PolicySnapshot.allowedRepos`는 설치 capability·파일 열람권·위임권을 부여하지 않는다.
- **브라우저 벽 알림의 저장 자료 (`#3383`).** 저장하는 `bot.browser.wall`에도 실시간 이벤트와 같이 `origin`, `siteEtld1`, `message`, `at`을 싣는다.

### 26.6 원격 HTTPS API 키 프로바이더 및 비동기 미디어 실행 경계 (소유자 승인 #1–#5)

- **원격 HTTP 프로바이더 바인딩 및 `afScope` 분리.** 비코딩 봇 바인딩(`@codeden/contracts/bots` `HarnessIdSchema` 및 `provider_bindings_harness_chk`)의 하네스 이름은 세 묶음이다. (1) 프로바이더 등록부(`af-policy`의 `ProviderId::ALL`)가 정한 이름이며 지금은 `claude-code`, `codex`, `agy`다. 새로 등록한 프로바이더의 하네스 이름은 등록부 `id`와 같다. (2) 등록부 밖 고정 7종(`gemini`, `grok`, `ollama`, `lmstudio`, `acp`, `openai-compat`, `http-media`)이다. (3) 직접 API 런타임 3종(`anthropic-messages`, `openai-responses`, `google-generate-content`, 아래 "직접 API 런타임 3종")이다. DB CHECK와 `HarnessIdSchema`는 이름의 모양(`^[a-z0-9][a-z0-9-]{0,62}$`)만 검사하고, 세 묶음 밖의 이름은 서버가 `400 unsupported_harness`로 거절한다. `opencode`·`omp`·`pi`는 Phase 1 봇 바인딩에서 명시적으로 제외하며 서버가 같은 코드로 거절한다(OpenCode·Orca는 아키텍처 설계 참조 전용). 클라이언트는 새 이름을 `GET /api/snapshot`의 `providers[]`(`id`, `aliases`, `displayName`)에서 얻고 화면에는 `displayName`을 보인다. `openai-compat`·`http-media`를 포함한 봇 하네스는 비코딩 Desk 봇 전용이며 `af` 코딩 위임 `--provider`는 계속 `claude | codex`로 제한하고(`C-2`) `RouteSlot`을 변경하지 않는다. 미디어 실행 전용 레인으로 `RouteLane`에 `"bot_media"`를 추가한다.
  - `openai-compat`·`http-media`는 비어 있지 않은 `endpoint`가 필수이며 `authMode: "host_cli_login"`을 금지한다.
  - `adapter`(`^[a-z0-9][a-z0-9-]{0,62}$`)는 `harness === "http-media"`일 때만 필수이며 그 외 모든 하네스에서는 금지한다.
- **직접 API 런타임 3종 (`#1386`, `#1394`, 정책 모델 `P11`–`P22`).** 공급사 CLI를 설치·로그인하지 않고 Desk 서버가 공급사의 공개 HTTPS API를 직접 호출하는 런타임이다. 설치형 런타임(`claude-code`, `codex`, `agy` 등)과 종류가 다르며, 같은 회사의 모델이라도 두 종류는 세션·권한·한도·계정을 공유하지 않는다. 기존 `gemini`·`grok`·`openai-compat`의 의미는 바뀌지 않는다(`grok`은 로그인 CLI다). 직접 API 런타임은 하네스 id마다 고정 공급사 호스트 하나를 가진다.
  - `anthropic-messages`: Anthropic Messages API, 고정 호스트 `api.anthropic.com`.
  - `openai-responses`: OpenAI Responses API, 고정 호스트 `api.openai.com`.
  - `google-generate-content`: Google Gemini `generateContent` API, 고정 호스트 `generativelanguage.googleapis.com`.
  - 모델 호출의 정책 판정은 §30(모델 호출 시작마다)이 맡고, 호출 전송·호출 예약·정수 금액 원장·재시작 복구·시험 전용 루프백 경계는 아래 "직접 API 호출 예약·정산과 시험 경계 (#2418)"가 정한다. Rust 검증은 이 3종을 안다(`#1412`). DB CHECK(`provider_bindings_harness_chk`)와 `HarnessIdSchema`는 이름의 모양만 검사한다. §28의 직접 API 표지가 `disabled`인 동안 서버는 이 하네스의 바인딩을 만들지 않는다. 바인딩 저장은 아래 저장 순서 (1)–(2)에서 닫히고, DB 쓰기 함수(`upsert_provider_binding_as`)도 3종을 `unsupported_harness`로 거절한다.
  - 이 절이 정한 규범의 구현 상태는 다음과 같다. 구현됨: `POST /api/policy/evaluate`의 3종 인식(정지·끄기 뒤 `503 capability_unavailable`, `policy_api.rs:83`), 직접 API `providerKind` 계정의 소유자 전용(`403 owner_required`, `providers_secrets.rs:53`), `providers.httpEndpointHosts`의 소유자 전용(`server-rs/crates/af-desk-server/src/routes_batch2/projects_settings.rs:409`)은 `#1397`, 직접 API 바인딩 저장의 소유자 확인과 표지 닫힘은 `#1412`. 직접 API 계정의 소유자 생성·수정(라벨, `enabled`, 키 교체)·삭제와 전용 키 파일 분기((2)), 키 세대 카운터((5))는 `#1419`(아래 "직접 API 계정 등록과 키 세대"). (4) `bot_requires_owner_only_chat_on_conn` 계열이 직접 API 하네스나 직접 API 계정을 (선호·서브에이전트·바인딩·라우트 단계 중 어디서든) 참조하는 봇을 owner-only 필요 봇으로 판정하고(서브에이전트 모드가 `off`이면 서브에이전트 참조는 세지 않는다) 검사 지점 (1)–(8)과 시작 보정에서 `direct_api_owner_only_chat_required`로 거절·보정하는 것은 `#1500`(`server-rs/crates/af-desk-db/src/read_bots.rs`의 `bot_owner_only_reason_with_disabled_on_conn`). `update_bot`의 바인딩 전환을 같은 트랜잭션에서 검사해 거절 시 함께 되돌리는 것, 값이 같은 공유 바인딩 재저장에서도 owner-only 검사 지점 (2)를 검사하는 것(값이 바뀌지 않은 재저장은 연결된 봇의 `binding_generation`을 올리지 않는다), 읽을 수 없는(JSON 해석 실패) 서브에이전트 설정을 모든 계정을 참조하는 owner-only 필요 설정으로 닫는 것은 `#1505`(`read_bots.rs`의 `stored_subagent_config_on_conn`). 이 경우 거절 코드는 봇에 다른 직접 API 참조가 없으면 `subscription_owner_only_required`이고, 검사 지점 (7)에서 바뀌는 계정이 직접 API 계정이면 `direct_api_owner_only_chat_required`다.
- **런타임 종류.** 이 개정에서 "설치형 런타임"은 기존 실행 해석이 아는 프로바이더(`SupportedProvider`, 지금은 `claude`·`codex`·`agy`)이고 "직접 API 런타임"은 위 3종이다. 그 밖의 봇 하네스 id(`gemini`, `grok`, `ollama`, `lmstudio`, `acp`, `openai-compat`, `http-media`)는 이 개정으로 실행 경로가 생기지 않으며 기존 판정을 그대로 따른다. 모르는 id는 경로별 기존 코드로 거절하고 새 코드 `runtime_unknown`은 만들지 않는다. 바인딩 저장(`PUT /api/bots/provider-bindings/:bindingId`)은 기존 `400 unsupported_harness`(`server-rs/crates/af-desk-db-bots/src/write_bots.rs:5759`)이며 3종 id는 아래 저장 순서가 먼저 적용되고, `POST /api/policy/evaluate`는 기존 `unknown_provider`(`policy_api.rs:87`)이며 3종 id는 §30.2 순서 1–3이 먼저 적용되고, 실행 지점은 §30.2 표 앞의 입력 해석에서 `unknown_provider`로 거절한다. 3종 id를 모르는 판(`#1412` 이전)의 서버는 이 세 경로에서 각각 같은 기존 코드로 거절하며, 이 경우 아래 저장 순서의 `503 capability_unavailable`은 나오지 않는다.
- **직접 API 바인딩 규칙.** 비코딩 봇 바인딩에서 직접 API 하네스는 아래를 모두 지킨다. 바인딩 저장(`PUT`)은 실행 지점이 아니므로 §30.2가 아니라 다음 순서로 검사하고 첫 거절에서 멈춘다. (1) 요청자가 소유자가 아니면 `403 owner_required`(`mobile:standard` 포함, `P22`). (2) 해당 런타임 표지(§28)가 꺼져 있으면 `503 capability_unavailable`(reason `disabled`, 키 저장소를 쓸 수 없으면 `missing_dependency`). (3) 형태 위반은 `direct_api_binding_invalid`(400), 모델이 `default`·빈 값이면 `direct_model_required`(400). (4) `accountId`가 가리키는 계정이 없으면 기존 `404 provider_account_not_found`(`server-rs/crates/af-desk-db-bots/src/write_bots.rs:5908`), 있지만 소유자·활성 상태·`providerKind`·`authMode: "api_key"`가 맞지 않으면 `direct_api_binding_invalid`(400). (5) 고정 호스트가 소유자 `httpEndpointHosts`에 없으면 `direct_api_host_not_allowed`(409). (6) 이미 봇에 연결된 공유 바인딩의 재저장이면 연결된 모든 봇과 라우트 단계의 채널 바인딩 owner-only를 검사해 위반 시 `direct_api_owner_only_chat_required`(403). (7) 전용 키 파일에 해당 계정의 등록 식별자와 일치하는 키가 없으면 `409 account_unavailable`. (8) 공유 단가 카탈로그에 `(runtime, model)`의 검증된 정수 단가가 없으면 `503 direct_api_pricing_unavailable`. 소유자 허용 목록(§30.4)은 저장 시점에 검사하지 않고 실행 시점(§30.2 순서 6)에만 판정한다. 바인딩 생성은 봇을 받지 않으므로 (6)을 적용하지 않는다.
  - `accountId`가 필수다. 소유자가 등록한 같은 런타임의 직접 API 계정(`providerKind`가 하네스 id와 같고 `authMode: "api_key"`)이어야 하며, 서버가 위 (4)의 순서로 존재·소유자·활성 상태·런타임 일치를 검사한다.
  - **owner-only의 정의 (`P19`).** `ownerOnlyChat`은 봇의 속성이 아니라 채널 바인딩(`bot_channel_bindings.owner_only_chat`)의 속성이다(`server-rs/crates/af-desk-db-bots/src/write_bots.rs:1731`). 직접 API가 묶인 봇은 그 봇의 모든 채널 바인딩이 owner-only(`owner_only_chat`이 참이고 `allowlist.ownerOnlyChat`이 거짓이 아님)일 때만 허용하고, 채널 바인딩이 하나도 없는 봇은 충족한 것으로 본다. 바인딩 생성(`PUT /api/bots/provider-bindings/:bindingId`)은 봇을 받지 않으므로 이 조건을 검사하지 않는다. 직접 API 바인딩이 어떤 봇에든 묶여 있으면 그 봇은 구독 로그인 봇과 같이 owner-only 필요 봇이다.
  - **owner-only 검사 지점(전수).** 구독 경계가 `bot_requires_owner_only_chat_on_conn` 계열을 쓰는 모든 지점이 직접 API에도 같은 검사를 한다. 위반은 모두 기존 `subscription_owner_only_required`와 같은 403인 `direct_api_owner_only_chat_required`로 거절한다. (1) 봇 수정(`update_bot`): 하네스·계정·서브에이전트를 바꾸거나 보관 봇을 재활성화할 때(`server-rs/crates/af-desk-db-bots/src/write_bots.rs:2598`). `ownerOnlyChat` 자체는 봇 수정의 필드가 아니다. (2) 공유 바인딩 재저장: 그 바인딩에 연결된 모든 봇과 라우트 단계(`server-rs/crates/af-desk-db-bots/src/write_bots.rs:5984`). (3) 봇 바인딩 전환 `PUT|POST /api/bots/:id/binding`(`server-rs/crates/af-desk-db-bots/src/write_bots.rs:6075`). (4) 라우트 단계 교체(`server-rs/crates/af-desk-db-bots/src/write_bots.rs:6360`). (5) 채널 바인딩 저장 `PUT /api/connectors/bots/:botId/bindings/:connectorId`(`upsert_bot_channel_binding`, `server-rs/crates/af-desk-db-bots/src/write_bots.rs:5678`)에서 `ownerOnlyChat`이 거짓인 채널 바인딩을 만들거나 고치는 경우. (6) 티켓 기반 채널 연결(`upsert_bot_channel_binding_atomic`, `server-rs/crates/af-desk-db-access/src/channel_tickets.rs:1207`)에서 같은 경우. (7) 직접 API 계정의 생성·수정·삭제(`create_provider_account`·`update_provider_account_for_actor`·`delete_provider_account`가 부르는 `ensure_open_channel_bindings_for_account_change_on_conn`, `server-rs/crates/af-desk-db-bots/src/write_bots.rs:1794`)로 열린 채널 바인딩의 봇이 영향을 받는 경우. (8) 프로바이더 끄기가 열린 채널 바인딩 봇의 선호 하네스를 끄는 경우(`ensure_open_channel_bindings_allow_disabled_providers_on_conn`, `server-rs/crates/af-desk-db-bots/src/write_bots.rs:1831`). 시작 시 `backfill_subscription_bot_channel_bindings_on_conn`(`server-rs/crates/af-desk-db-bots/src/write_bots.rs:1860`)은 거절하지 않고 채널 바인딩을 owner-only로 올리며, 직접 API 봇에도 같은 보정을 적용한다. `api_key` 계정을 공유 가능한 비구독으로 보는 기존 판정은 직접 API 런타임에 적용하지 않는다. 실행 시점의 `direct_api_owner_only_required`(§26.7)는 이 규칙과 별개의 이중 방어다.
  - `model`은 명시한 모델 식별자만 허용하고 `default`·빈 값을 금지한다. 모델은 소유자 허용 목록(§30.4)에 있어야 하지만 이는 실행 시점(§30.2 순서 6)에만 판정하고 저장 시점에는 검사하지 않는다.
  - `authMode`는 `vault_ref`만 허용한다(`host_cli_login`·`none` 금지). `endpoint`·`adapter`·클라이언트가 지정한 `vaultRef`는 요청에 있으면 거절한다. 키 참조(`vault:provider.<slug>.apiKey`)는 서버가 `accountId`의 계정에서 채우며 응답에서만 돌려준다.
  - 목적지는 위 런타임별 고정 호스트의 `https://`이면서 소유자가 `settings.providers.httpEndpointHosts`에 같은 호스트명을 등록한 경우, 두 조건을 모두 만족할 때만 허용한다. 허용 호스트 목록이 비어 있거나 고정 호스트가 목록에 없으면 닫는다(`direct_api_host_not_allowed`, 409). 빈 목록을 통과로 보지 않는다. 이 검사는 소유자 설정이므로 §28 표지의 조건이 아니며, 바인딩 저장과 모델 호출 시작 직전(§30.2 순서 3) 모두 같은 코드로 HTTP 호출 0건에서 거절한다. 다른 호스트로의 리디렉션은 따르지 않는다.
  - 키 원문은 서버 `data_dir`의 전용 암호화 파일 `direct-api-keys.vault`의 항목 `provider.<slug>.apiKey`에만 두며(`server-rs/crates/af-vault/src/keychain_file.rs`의 `KeychainOnlyFile`), 이 파일은 OS 키체인 마스터 키로만 열고 쓴다. 환경변수 키, 메모리 전용, 대체 경로는 없고 공용 `ServerVault`·`secrets.json`과 분리된다. `secrets.json`, `vault:provider_account_<id>` 참조 경로, URL, 명령 인자, 하위 프로세스 환경, 로그, WebSocket, 백업에는 넣지 않는다. OS 키체인에 접근할 수 없거나 전용 파일을 복호화할 수 없으면 직접 API 표지는 `missing_dependency`로 닫히고 바인딩 저장은 `503 capability_unavailable`이다. 기존 `POST /api/provider-accounts`의 `api_key` 경로는 다른 `providerKind`에서 그대로 두며, 직접 API `providerKind` 계정의 등록은 아래 "직접 API 계정 등록과 키 세대"가 정한 전용 키 파일 분기다.
  - **키 버전.** 키 버전은 한 계정의 키 항목을 교체(재등록·회전)하거나 폐기할 때마다 1씩 늘어나는 정수 세대다. 키 원문이 아니라 세대 숫자만 턴 고정(§30.1)에 쓰고 로그에 남기며, 키 교체·폐기만 있어도 세대가 달라지고 계정을 삭제해도 세대는 보존되므로 후속 호출은 `binding_changed`로 닫힌다(`P20`).
  - **직접 API 계정 등록과 키 세대 (`#1419`).**
    - **id.** `<slug>`는 계정 id다. 직접 API `providerKind` 계정의 id는 `^[a-z0-9][a-z0-9-]{0,62}$`를 지켜야 하고(서버가 만드는 소문자 UUID는 만족한다), 어긋나면 `400 invalid_request`다. 이미 있는 id의 생성은 `409`다.
    - **생성·수정·삭제.** `POST /api/provider-accounts`는 소유자만(`403 owner_required`) `authMode: "api_key"`와 비어 있지 않은 `apiKey`로 직접 API 계정을 만들고, DB `vault_secret_ref`는 `vault:provider.<id>.apiKey`(전용 파일의 항목 이름)다. 생성이 받는 필드는 `id`, `providerKind`, `label`, `authMode`, `apiKey`, `enabled`뿐이고 `PATCH`가 받는 필드는 `label`, `enabled`, `apiKey`, `providerKind`뿐이다. `label`은 있으면 공백을 뺀 뒤 1–60자여야 하고(웹 계약 `provider-accounts.ts`와 같다) 아니면 `400 invalid_request`다. 그 밖의 키가 있으면 `400 invalid_request`다. `PATCH`의 `providerKind`는 있으면 문자열이고 저장된 값(정규화 후)과 같아야 하며 아니면 `400`이다. 순서는 `POST /api/provider-accounts/reorder`로 바꾼다. 소유자 삭제는 전용 파일 항목을 지우고 DB 행을 지운다. 생성·교체·삭제는 서버 안에서 하나씩 순서대로 처리하고(직접 API 계정을 읽거나 바꾸는 일반 계정 쓰기 경로도 같은 순서에 든다), 한쪽이 실패하면 전용 파일을 이전 값으로 되돌린다. 이 처리는 요청 연결이 끊겨도 끝까지 이어져 복구까지 마친다. probe·`probe-all`·`login-command`는 전송이 구현될 때까지 닫혀 있고 §28 표지는 `disabled`라 바인딩 저장과 모델 호출도 닫혀 있다. 키 생성(발급)은 API로 열지 않는다.
    - **키체인 전용.** 전용 키 파일 작업은 매번 디스크에서 읽어 복호화한 뒤 바꾸고 원자적으로 쓴다. OS 키체인이 없거나 읽을 수 없거나 파일을 복호화할 수 없으면(키 파일이 없어도 삭제는 키체인 접근을 먼저 확인한다) 계정 생성·키 교체·삭제는 `503 capability_unavailable`(reason `missing_dependency`)이며 DB 행과 파일을 바꾸지 않는다. 운영 빌드는 항상 OS 키체인을 쓰고 시험 빌드만 가짜 키 저장소를 주입한다. 계정 목록의 상태는 전용 파일 항목이 있고 그 등록 식별자가 DB와 같으면 `ready`, 없거나 파일을 열 수 없거나 등록 식별자가 다르면 `missing_key`다. 전용 키 파일을 쓰지 않는 직접 API 계정(이 항목 이전의 참조)도 `missing_key`이며 같은 id의 이전 probe 결과는 쓰지 않는다. 직접 API 계정이 없으면 키체인을 부르지 않는다.
    - **키 세대.** 키 세대는 계정 id마다 `provider_account_key_generations`에 두며 계정 삭제로 지우지 않는다. 생성은 이전 세대 + 1(없으면 1), 키 교체는 +1(계정 갱신과 같은 트랜잭션), 삭제(키 폐기)는 +1이다. 같은 id를 지우고 다시 등록하면 세대가 달라진다. 생성마다 서버가 등록 식별자(무작위 id)를 만들어 전용 파일 항목과 세대 행에 함께 두고 키 교체는 DB의 식별자를 이어 쓴다(없으면 새로 만든다). DB만 과거로 복원되어 식별자가 어긋나면 그 계정은 `missing_key`이고 키를 다시 등록해야 한다. 키를 폐기(삭제)하면 세대는 보존하고 등록 식별자는 비운다. 세대는 API 응답에 내보내지 않으며 턴 고정(§30.1)과 로그용 내부 값이다.
  - **소유자 전용 쓰기 (`P22`).** `providers.httpEndpointHosts` 변경, 직접 API `providerKind` 계정의 생성·수정·삭제, 직접 API 바인딩 저장은 소유자만 한다. 소유자가 아니면 기존 `403 owner_required`(`server-rs/crates/af-desk-server/src/routes_batch2/projects_settings.rs:37`)로 거절하고 `mobile:standard`도 거절한다.
  - 키는 호출 시점에 서버 프로세스 메모리에서만 꺼내 공급사 요청 헤더로만 보내며(`google-generate-content`는 `x-goog-api-key` 헤더만 허용하고 URL 쿼리 매개변수 `?key=`를 전 경로에서 금지한다), 운영 전송은 서버 내장 TLS 클라이언트와 고정 HTTPS 목적지(기본 443, 사용자 정보·쿼리·fragment 없음, IP·사설·루프백·링크 로컬 거절, 모든 3xx 리디렉션 금지, 전송·실행 계층 자동 재시도 금지)만 허용한다. 명령 인자·환경변수·임시 파일·자식 프로세스 전달은 금지한다(ADR-0013 §2.4).
  - 요청은 기존 바인딩 필드에 `accountId`를 더한 `{"harness":"openai-responses","accountId":"<계정 id>","model":"<명시 모델>","authMode":"vault_ref"}` 모양이고, 응답은 기존 `ProviderBindingSchema` 필드(서버가 채운 `vaultRef` 포함)에 `accountId`를 더한다. `@codeden/contracts/bots`는 요청 스키마(`ProviderBindingRequestSchema`)와 응답 스키마(`ProviderBindingSchema`)로 나뉘며 둘 다 `.strict()`이고 `accountId` 필드를 가진다(`#1412`). 직접 API 하네스의 요청은 `accountId`를 필수로 하고 `authMode: "vault_ref"` 외 값, `vaultRef`·`endpoint`·`adapter`, `default` 모델을 거절하며, 응답은 서버가 채운 `vault:provider.<slug>.apiKey` 형식의 `vaultRef`를 필수로 한다. 직접 API 3종이 아닌 하네스는 서버·Zod 모두 요청의 `accountId`(`null` 또는 문자열, 생략 가능)를 선택으로 받고 응답의 `accountId`도 `null` 또는 문자열이며, 그 밖의 요청·응답 형태는 바뀌지 않는다. 요청의 `bindingId`는 URL이 정하므로 본문에서 선택이고, 직접 API 요청은 `vaultRef`·`endpoint`·`adapter` 키가 `null`이어도 있으면 거절한다. 이미 저장된 바인딩을 다시 저장할 때 요청의 `accountId` 키가 없고 `harness`가 같으면 저장된 계정을 유지하고, 키가 `null`·빈 문자열·공백이면 계정을 지우고, 문자열이면 그 계정(존재 검사 포함)으로 바꾸며, `harness`가 바뀌었는데 키가 없으면 지운다(직접 API는 요청에 `accountId`가 필수라 이 규칙의 영향이 없다).
- **직접 API 호출 예약·정산과 시험 경계 (#2418).** 2026-12-27 소유자 승인 실측 검증 완료(`claude-haiku-4-5`, `gpt-5.4-nano`, `gemini-3.5-flash-lite`)에 따라 `providers.anthropic_messages`, `providers.openai_responses`, `providers.google_generate_content`는 기본 `Available`이며, 스키마·부팅 복구·전용 키 저장소·검증된 단가·승인 중 하나라도 빠지면 계속 fail-closed(`Unavailable`)로 닫힌다. 형식 모델은 `design/model/src/bin/direct_api_call_model.rs`(`design/model/direct_api_call_output.txt`)다.
  - **금액 단위와 단일 올림.** 과금 통제는 부호 있는 64비트 정수 `micro_usd`(`1 USD = 1_000_000 micro_usd`)를 사용한다. 기존 보고용 실수(`reported_cost_usd`·`f64`)는 예산 승인에 쓰지 않는다. 각 토큰 수와 `1_000_000`토큰당 정수 단가는 음수를 거절한다. 곱셈과 합산은 `i128::checked_mul`·`checked_add`로 수행하고, 모든 과금 항목을 더한 뒤 `1_000_000`으로 나누어 **단 한 번만** 올림한다(`numerator / 1_000_000 + (numerator % 1_000_000 != 0)`). 마지막에 `i64::try_from`으로 변환한다. 예약액과 실제 정산액은 같은 계산기와 예약 시 고정한 `rate_revision`을 쓴다. 단가 누락·음수·넘침·토큰 상한 미확정은 전송 전에 거절한다. 캐시·추론 토큰은 가능한 최고 단가로 예약하고 공급사 내장 유료 도구 등 상한 미산출 기능은 닫는다. 실제 정산액이 예약액을 넘으면 잘라서 정산하지 않고 `UNKNOWN_OUTCOME`으로 유지하며 **예산을 잠근다(`budget_locked`)**. 잠금 범위는 **해당 봇의 직접 API 호출 전체**이며 자동 해제를 금지한다. v1(`#2419`–`#2421`)에는 소유자 대사·잠금 해제 동사를 포함하지 않으며, 후속 이슈의 명시적 소유자 대사 동사가 구현될 때까지 해당 봇의 잠금을 유지한다.
  - **예약 식별자와 상태 전이.** 최초 요청과 도구 결과를 전달하는 후속 요청은 각각 독립 과금 단위다. 식별자는 `PRIMARY KEY (bot_id, turn_id, call_index)`로 고정한다(`bot_id`는 정규화 ID, `turn_id`는 저장된 assistant 메시지 ID, `call_index`는 최초 `0`·후속 `1, 2, ...`). 후속 호출 `call_index = n + 1`은 직전 호출 `call_index = n`이 `SETTLED`일 때만 예약할 수 있다. `key_generation`·`binding_generation`·`runtime`·`model`·`account_id`·`estop_epoch`·`rate_revision`은 기본 키에 넣지 않고 변경 불가 속성으로 고정해 키 회전이나 재시도로 중복 예약을 만들 수 없게 한다. 동일 식별자는 최초 신규 예약 1회만 전송 권한을 얻고 중복 예약은 전송 권한을 받지 못한다(멱등 `Existing`). 예약 단계의 고정 속성 충돌은 `409 direct_api_call_conflict`이고, 사후 정산 단계의 금액·토큰 수 충돌은 `409 direct_api_settlement_conflict`다. 직접 API 계정의 연결 시험·키 검사는 로컬 형식·전용 키 파일 일치 확인만 수행하며(외부 HTTP 0건, 예약 불필요), 향후 소유자 명시 실호출 probe를 도입하려면 봇 턴 키와 분리된 소유자 probe 전용 예약 키·예산을 별도 계약으로 추가한다.
  - **원자성·정산·복구와 재호출 금지.** 단일 쓰기 트랜잭션(`BEGIN IMMEDIATE`) 안에서 봇의 `budget_locked`가 거짓이고 `RESERVED`·`UNKNOWN_OUTCOME`의 예약액과 `SETTLED`의 정산액 합계가 봇 누적 예산(`cap_micro_usd`, 활성 필수) 이하일 때만 `RESERVED`를 삽입한다. 예산 미설정·비활성·잠금·소진은 실행을 거절하며 계정 교체·삭제·키 회전·재시작은 누적액을 초기화하지 않는다. 상태 전이는 자동 런타임 전이(`RESERVED -> SETTLED | RELEASED | UNKNOWN_OUTCOME`, 런타임 종결 상태·자동 재시도 0건)와 소유자 명시 대사 전이(`UNKNOWN_OUTCOME -> SETTLED | RELEASED`) 둘로 구분한다. v1(`#2419`–`#2421`)에서 런타임 `RELEASED`는 **전송 전(`NeverAttempted`)** — 즉 전송 전 거부나 바이트가 호스트를 떠나기 전의 전송 준비 실패 — 에만 허용한다. 전송 시작 이후 발생하는 모든 실패(`401`, `403`, 그 밖의 `4xx`/`5xx`, `3xx`, 타임아웃, 연결 단절, 취소, 파싱 실패, 사용량 누락, 실제 비용 > 예약액, 정산 DB 쓰기 실패)는 예외 없이 `UNKNOWN_OUTCOME`으로 전이하고 예약액을 유지한다. 서버 소유권 잠금 획득 후 부팅 시 1회 남은 `RESERVED`를 `UNKNOWN_OUTCOME`으로 전환한다(절대 자동 해제하지 않는다). 소유자 명시 대사(`UNKNOWN_OUTCOME -> SETTLED | RELEASED`)는 v1(`#2419`–`#2421`) 범위 밖 후속 이슈로 미룬다. 따라서 v1에서 `UNKNOWN_OUTCOME`은 자동 재시도·자동 해제 없이 영구적으로 예약액을 유지하고, `budget_locked`도 후속 대사 이슈 전까지 해제하지 않는다. 이미 확정된 `SETTLED`에 대한 동일 정산 재요청만 멱등 반환한다. 키 원문·요청 원문·도구 인자·응답 원문은 예약·비용 원장에 저장하지 않는다.
  - **시험 전용 루프백 어댑터 경계.** 운영 코드에는 사용자가 지정 가능한 `base_url`을 두지 않는다. `#[cfg(any(test, feature = "test-support"))]`로 격리한 루프백 전송 객체만 운영과 동일한 논리 URL·고정 호스트 검증기를 통과한 뒤 물리적 연결 주소를 `SocketAddr::ip().is_loopback()`이 참인 주소로 바꾼다. 비루프백 주소·설정 파일·환경변수·API 요청으로 시험 전송을 여는 경로는 금지하며 실패 시 외부 HTTP 호출은 0건이다. 자동 시험은 유료 모델 호출 0건과 합성 키만 사용한다. 운영 배포 빌드에서의 `test-support` 활성화는 릴리스 빌드 CI 검증(`cargo tree -e features`로 `test-support` 비활성 확인 또는 `cfg(all(feature = "test-support", not(debug_assertions)))` 빌드 차단)으로 강제 차단한다.
  - **직접 API 봇 외부 MCP 실행 동등성 (`D27-Server #2`, `#2421`).** 3종 직접 API 런타임(`anthropic-messages`, `openai-responses`, `google-generate-content`)은 설치형 봇과 같은 외부 MCP 준비·필터링 경로(`ExternalMcpTarget`, `build_external_mcp_servers_from_installs_for_target`, `maybe_prepare_external_mcp_installs_for_direct_api`)와 JSON-RPC 2.0 클라이언트(`discover_direct_api_mcp_tools`, `call_external_mcp_tool`, stdio 및 HTTP/HTTPS 공용)를 단일 도구 루프(`run_direct_api_turn`)에서 사용한다. 각 표지는 2026-12-27 소유자 승인 실측 검증 완료에 따라 기본 `Available`이며, 필수 의존성이나 단가가 없으면 fail-closed(`Unavailable`)다.
    - **대상 허용 목록과 권한.** `targetProviders`는 설치형 프로바이더 id와 직접 API 정규 런타임 id 3종을 모두 받는다. `targetProviders`를 생략하면 기존과 같이 설치형 프로바이더만 기본 허용해 기존 설치가 직접 API로 자동 확장되지 않는다. 직접 API 턴은 `precheck_cwd_kind`, `resolve_bot_turn_permission`, `build_bot_or_room_autonomy_input`, `effective_autonomy`, `clamp_bot_turn_with_policy`를 설치형 경로와 동일하게 적용해 실효 권한이 `BotWorkspaceWrite` + `Isolated` 작업 공간일 때만 **읽기 전용(`read_only`)** 외부 MCP를 붙인다. `ReadOnly`·`RepoTree`·`Unverified`·권한 상한 축소·승인 근거 누락에서는 0건을 붙이고, 비대화형 직접 API 경로에 대화형 승인 UI가 연결되기 전까지 변경형(`!read_only`) 외부 MCP 서버는 광고·실행하지 않는다(향후 대화형 승인 경로 도입 시 확장). `enabled=1`, `lastTestOk=1`, `ownerConfirmed=1`, `targetProviders`, `targetBotIds` 검사와 Vault 키 해석, `mcp_schema_compat` 사전 검사를 동일하게 수행한다.
    - **도구 발견·승인 매니페스트·와이어 형식.** 프로브(`probe_stdio_mcp`, `probe_http_mcp`)와 발견은 `tools/list`가 도구 `256`개 또는 `5`페이지 상한을 초과하면 잘라서 해시하지 않고 fail-closed로 거절한다. 정상 범위에서 프로브는 모든 도구의 이름·절단 없는 전체 설명·정규화된 원본 `inputSchema`(정렬된 키)를 묶은 정규 SHA-256을 `toolManifestSha256`으로 저장한다. 직접 API는 발견 시점(`sanitize_tool_definitions`·`64`개 노출 상한 적용 전)에 실시간 `tools/list` 해시와 저장된 `toolManifestSha256`을 대조해 `NULL`·누락(재시험 필요)·도구 추가·삭제·설명 변조(200자 이후 포함)·`inputSchema` 변조가 하나라도 있으면 fail-closed로 해당 서버를 차단하고, 호출 직전 재검증에서는 저장된 DB의 `toolManifestSha256` 일치와 활성·확인·대상 허용·`read_only` 상태를 재확인한다. `validate_tool_list_schemas`·`sanitize_tool_definitions`를 통과하고 설명·`inputSchema` 값에서 Vault 비밀값을 가린 스키마만(구조 키워드는 보존, 키 내부에 비밀값이 있으면 fail-closed 차단) `mcp__<server>__<tool>`(최대 64자, 충돌 방지 접미사, 전체 합산 상한 `64`개) 이름으로 3종 와이어 형식(`tool_use`/`tool_result`, `function_call`/`function_call_output` + `"strict": false`, `functionCall`/`functionResponse` + `parametersJsonSchema`)에 전달한다. 준비된 도구 목록에 없는 이름은 정책 조회·MCP 호출·후속 HTTP 없이 `unknown_tool`로 즉시 거절하고, 중복·빈 호출 id는 `duplicate_tool_call_id`로 거절한다. 기존 등록 외부 MCP 도구의 인자 스키마 위반(`invalid_args`)은 턴을 중단하지 않고 상한 내 `isError: true` 도구 결과로 반환한다.
    - **정책·예산·취소·비밀 보호.** 각 외부 MCP 도구 호출은 `evaluate_non_interactive_bot_tool_action_with_schema`에서 `ToolRoute::McpNative`, `TargetKind::Connector`(대상 값 `installId`), 실제 `inputSchema`·`schema_sha256`·`tool_manifest_sha256`, `ActionClass::ReadRemote`로 검증한다. `ask` 판정은 `bot_approvals`·`bot_pending_actions`·`WAITING_APPROVAL` 행을 만들지 않고 즉시 `deny`(`tool_action_denied`)로 닫는다. 외부 MCP 호출 결과가 유입된 뒤 같은 턴의 후속 도구 호출은 `tainted = true`로 표시한다. 호출 직전에 `verify_direct_api_turn_pin_unchanged`로 봇 상태·`binding_generation`·`key_generation`·`estop_epoch`와 함께 MCP 설치의 활성·확인·대상 허용·`read_only`·비어 있지 않은 `toolManifestSha256` 일치를 다시 확인한다(누락·철회·변경 시 `mcp_install_revoked`). 라운드 수(`8`, 마지막 라운드에서 반환된 도구 호출은 미실행 종료), 도구 호출 총수(`16`), 턴 기한(`120s`), 발견 타임아웃(`10s`), 도구 호출 타임아웃(`15s`, HTTPS curl `--max-time 15`), 도구 출력 크기(`64 KiB`, `isError` 이진 탐색 절단·마스킹 후 최종 보장)를 상한으로 강제한다. stdio 자식은 `process_group(0)`과 `ProcessGroupGuard`·`reap_held_process_group`으로 손자 프로세스까지 종료하며, 발견·호출 시 stderr는 연결하지 않고(`null`) 프로브 stderr 드레인은 시간 제한을 둔다. stdio stdout 읽기는 바이트 상한(`1 MiB`)을 강제하고, HTTP MCP는 `notifications/initialized` 실패를 전파해 중단하며 JSON-RPC 응답 `id` 일치를 검증한다. 도구 설명·`inputSchema` 값·출력·오류·최종 응답·미완료 응답은 JSON 직렬화 전 문자열 단계에서 `af-redact` 무절단 가림과 단일 패스 최장 우선 Vault 비밀값(길이 제한 없음, UTF-8 안전 접두사 분리로 추출한 HTTP `Bearer`/`Basic` 원문 토큰 포함) 치환(`[REDACTED]`)을 거친 뒤 저장·반환한다.
- **선호 설정과 바인딩의 일치 (`P15`, `P18`).** 봇의 선호 설정(런타임·모델·계정)과 `bots.binding_id`의 바인딩을 함께 본다. 다음은 모두 실행을 시작하지 않는다(`binding_selection_conflict`, 409). (1) 둘 다 있고 런타임이 서로 달라 한쪽이 직접 API 런타임이다(선호가 직접 API이고 바인딩이 설치형인 경우, 선호가 설치형이고 바인딩이 직접 API인 경우, 서로 다른 직접 API인 경우 모두). (2) 바인딩이 직접 API이고 모델 또는 계정이 선호와 다르다. (3) 선호가 직접 API이고 바인딩이 없다. 선호가 비어 있고 유효한 직접 API 바인딩이 있으면 바인딩대로 실행한다(`P18`, 다른 조건이 모두 충족될 때 시작한다). 어느 한쪽으로 조용히 실행하지 않고, 직접 API를 기본 설치형 런타임으로 바꿔 실행하지 않는다. 설치형끼리의 차이와 선호만 있는 설치형 봇의 기존 동작은 이 개정이 새로 막지 않는다.
- **설치형 봇의 답할 모델 (`#2586`).** 답할 모델을 정하는 순서는 봇 모델(선호 설정) → 봇에 붙인 연결(`bots.binding_id`) → 기본값이다. 봇 모델의 런타임·모델·계정 중 하나라도 고른 봇과 연결이 없는 봇의 동작은 바뀌지 않는다.
  - 대화를 실행할 수 없는 연결이 답할 모델을 정하게 되는 저장은 409와 이유별 코드로 거절하고, 다른 모델로 바꿔 실행하지 않는다. 코드는 대화 기능이 없는 하네스 `binding_has_no_chat`, 계정 없이 보관함 키만 있는 설치형 연결 `binding_key_needs_account`, 다른 프로바이더의 계정이 붙은 연결 `binding_account_mismatch`다. 실행할 수 있는지는 프로바이더 등록부로 판단한다.
  - 답하는 모델이 바뀌는 봇은 저장하기 전에 알린다. 읽기 전용 봇이나 꺼진 계정처럼 그 모델로 답할 수 없는 봇은 그 이유도 함께 알린다.
  - 라우트 단계는 답변에 쓰이지 않으며 화면에 "아직 답변에 쓰이지 않아요"라고 적는다.
- **직접 API 런타임 추가 조건.** 위 3종 밖의 공급사(예: xAI, Meta)는 아래 네 조건을 모두 통과한 뒤 같은 모양(하네스 id, 고정 호스트, 표지 id)으로 이 절과 §28을 개정해 추가하며, 통과 전에는 목록·바인딩·표지에 넣지 않는다. (1) 공급사 공개 API 문서의 요청·응답·종료 사유·사용량·오류 형식을 근거로 연결한다. (2) 루프백 가짜 서버로 어댑터를 자동 시험한다(유료 호출 0건). (3) 소유자가 직접 한 수동 실호출 기록을 남긴다(비밀·원문 제거). (4) 기본 `disabled` 표지를 만들고 검증 전에는 열지 않는다. 실호출의 절차와 자동 시험에서의 예외 처리는 후속 절에서 정한다.
- **소유자 허용 호스트 및 OS 키체인 시크릿 결속.** 원격 `endpoint`는 **loopback(`127.0.0.1`, `::1`, `localhost`) 또는 소유자가 `settings.providers.httpEndpointHosts`에 등록한 정확한 소문자 DNS 호스트명(스킴·포트·경로·와일드카드 금지)의 공인 `https://`**만 허용한다. LAN·사설 IP·mDNS(`.local`)·Tailscale(`*.ts.net`)은 허용 목록에 넣어도 제외한다. 비-loopback `openai-compat`·`http-media` 바인딩은 `authMode: "vault_ref"`와 OS 키체인 프로바이더 시크릿을 가리키는 `vault:provider.<slug>.apiKey`(`^vault:provider\.[a-z0-9][a-z0-9-]{0,62}\.apiKey$`)를 필수로 요구한다. 기존 `SecretKey` enum은 유지하고 `ProviderSecretKey`(`provider.<slug>.apiKey`)·`AnySecretKey` 및 선택 필드 `SecretsStatus.providerKeys`로 확장한다.
- **봇 누적 예산 상한, 파이프라인 꼬리 제한 및 fail-closed 상한.**
  - 미디어 외부 효과 비용은 봇 누적 예산 상한(bot-cumulative budget cap) 안에서만 예약·집행한다.
  - 동기 이미지 생성 스텝은 파이프라인 중간에 허용하되, 큐 기반 비동기 영상 생성 스텝은 파이프라인 꼬리(마지막 스텝)로 제한한다.
  - 원격 비동기 작업 폴링 실패(`poll failed`)는 자동 완료나 자동 재제출로 전환하지 않고 `uncertain`(사람 승인 전까지 잠금)을 유지한다.
  - 미디어 다운로드 최대 크기는 **`256 MiB` (`268,435,456` B)**, 비동기 미디어 작업 최대 기한은 **`30분` (`1,800,000` ms)**으로 고정한다.

### 26.7 구독 로그인 프로바이더의 소유자 전용 실행 (약관 경계, ADR-0028)

- **소유자 전용.** 구독 로그인으로 도는 프로바이더 턴은 이 Desk 설치의 소유자가 시작한 요청에서만 실행한다. 소유자가 아닌 발신자의 채널 메시지와 소유자 승인이 없는 외부 이벤트는 그 턴을 시작하지 못한다. 거절 코드는 `subscription_owner_only_required`이고 프로바이더를 띄우기 전에 거절한다.
- **직접 API 턴의 소유자 전용 (`P14`).** 직접 API 런타임(§26.6)의 모델 호출은 이 Desk 설치의 소유자가 시작한 요청에서만 시작한다. 허용하는 시작 경로는 소유자 직접 요청, 소유자 채널 메시지, 소유자가 승인한 외부 이벤트뿐이고 실행 종류는 세션·봇 턴·방뿐이다. 비소유자 채널 메시지·미승인 외부 이벤트·루틴 디스패치·자동화 실행·봇 워크플로 단계·역할 턴·공장·블랙박스 노드·`mobile:standard` 요청(`Grant::MobileStandard`)·MCP 호출은 직접 API 턴을 시작하지 못한다. 정책 모델은 시작 경로(`Initiator`)·실행 종류(`Kind`)·권한 출처(`Grant`)를 입력으로 받아 이 표를 판정하고, 허용 경로의 요청만 `P18`의 "반드시 시작" 조건에 든다. 이 개정은 `P14`의 거절 행을 닫는 쪽으로 정하며, 아래 `[미확인]` 행의 허용 여부는 후속 절에서 근거를 확인해 정한다. 거절 코드는 `direct_api_owner_only_required`(403)이고 HTTP 호출을 시작하기 전에 거절한다. 도구 결과를 보내는 후속 호출도 시작 직전에 같은 판정을 한다. 이 코드와 구독 경계의 `subscription_owner_only_required`는 서로 다른 경계이며 섞지 않는다. 연결 시점에는 직접 API 바인딩을 그 봇의 모든 채널 바인딩이 owner-only인 봇(채널 바인딩이 0개면 충족)에만 허용한다(§26.6, `P19`). 시작한 요청의 분류는 다음과 같고, 코드에서 근거를 확인하지 못한 경로는 닫는 쪽(`direct_api_owner_only_required`)으로 둔다.

  | 시작 경로 | 직접 API 분류 |
  |---|---|
  | 소유자가 앱·웹에서 직접 보낸 세션·1:1·방 메시지와 수동 실행(실행 종류 `Session`·`BotTurn`·`Room`) | 소유자 직접 요청(허용) |
  | 채널 메시지, 발신자가 소유자(채널 바인딩 `ownerOnlyChat=true` 통과) | 소유자 채널(허용) |
  | 채널 메시지, 발신자가 소유자가 아님 | 거절 |
  | 외부 이벤트, 소유자 승인 기록 있음 | 승인된 외부 이벤트(허용). 승인 방식은 후속 절에서 정함 |
  | 외부 이벤트, 소유자 승인 없음 | 거절 |
  | 루틴 디스패치, 자동화 실행, 봇 워크플로 단계(실행 종류 `Routine`·`Automation`·`WorkflowStep`) | `[미확인]` 기존 구독 소유자 전용의 분류 근거가 코드에서 확인되지 않아 거절. 허용 조건은 후속 절에서 정함 |
  | `mobile:standard` 요청(`Grant::MobileStandard`), MCP 호출 | `[미확인]` 같은 이유로 거절 |
  | 역할 턴·공장·블랙박스 노드(실행 종류 `RoleTurn`·`Factory`·`BlackBox`) | `[미확인]` 직접 API의 실행 표면으로 정하지 않았으므로 거절 |
- **사용량 기록의 시작 주체 (`initiator_kind`, `#1546`).** `usage_ledger`의 모든 행은 그 프로바이더 턴을 누가 시작했는지를 `initiator_kind`(TEXT, NOT NULL, 기본값 `unknown`)에 남긴다. 이 값은 기록 전용이며 실행 허용·거절, 계정 전환, 중단 판정의 입력이 아니다(그 판정은 위의 소유자 전용 규칙과 §30이 정한다). **시작 주체는 실효 권한과 다르다.** 실효 권한(`startMeta.elevationGrant`, 봇 턴·방 실행의 좁혀진 권한 출처)은 PATCH·심화 단계·조정 중 좁힘으로 바뀔 수 있지만, 시작 주체는 시작한 요청자에서 한 번 정하고 실효 권한에서 다시 끌어내지 않는다. 값은 아래 여섯 개로 닫혀 있고, 근거를 확인하지 못하면 `unknown`으로 남긴다(소유자로 추정하지 않는다).

  | 값 | 기록하는 경우 |
  |---|---|
  | `owner` | 요청자의 권한 출처가 `Grant::Owner`인 시작 |
  | `owner_routine` | 일정 디스패처(스케줄 틱·`first_chat` 트리거)가 실제로 실행한 봇 루틴 턴과, 그 디스패처가 대기열에 넣었다가 승격한 실행만. 수동 실행(`POST /api/bots/{id}/routines/{rid}/run`)·위임·세션 안 호출·심화 단계는 이 값을 만들지 않는다 |
  | `automation` | 자동화 엔진이 연 세션(엔진이 만들 때 정한다). 소유자의 후속 턴도 세션 단위 값인 `automation`을 따른다 |
  | `agent` | 요청자 권한 출처가 `Owner`이거나 요청자가 없는 서버 내부 경로(역할 깨우기 등)이고 `startedBy.kind`가 `orchestrator`·`pm`·`automation`(봇·세션 시작은 `automation`으로 정규화)인 세션 |
  | `non_owner` | 요청자의 권한 출처가 `Grant::MobileStandard`(소유자 미증명 모바일 표준 범위)·`Grant::BotOrSessionToken`·`Grant::RequestBody`인 시작 |
  | `unknown` | 요청자 권한 출처가 `Absent`이거나 없음·읽을 수 없음, 시작 주체를 넘겨받지 못한 경로, 세션 행을 찾지 못함, 이 열이 생기기 전의 행, 위 목록 밖의 값 |

  - **세션.** 세션을 만들 때 한 번 정해 `sessions.initiator_kind`(TEXT, NOT NULL, 기본값 `unknown`)에 둔다. 판정 순서는 (1) 자동화 엔진이 연 세션 → `automation`, (2) 요청자 권한 출처가 `Owner`가 아니면 `MobileStandard`·`BotOrSessionToken`·`RequestBody` → `non_owner`, `Absent` → `unknown`, (3) `startedBy.kind`가 에이전트 종류 → `agent`, (4) 권한 출처가 `Owner`로 확인되고 `startedBy.kind = "user"` → `owner`, (5) 그 밖 → `unknown`이다. 요청자 권한 출처는 그 HTTP 요청의 행위자 권한(`elevation_grant_for_actor`)이며 부모 세션과 좁힌 실효 권한이 아니다. 포크·사이드 채팅·파생 세션도 그 요청자로 정한다. 시작 주체는 세션을 만드는 모든 저장 API(`create_session`·포크·사이드 채팅·파생·역할 세션·분류 보고/수락)의 필수 인자이고, 호출자가 요청자 권한 출처로 정해 넘긴다. 오케스트레이터·PM 역할 세션을 HTTP로 여는 요청(`start-fresh` 포함)은 요청자 권한 출처를 그대로 기록하고(소유자는 `owner`), 요청자가 없는 서버 내부 경로(역할 깨우기)만 `agent`를 넘긴다. 클라이언트가 보낸 `startMeta.elevationGrant`나 `startedBy`만으로 `owner`가 되는 경로는 없다. 세션 PATCH(자율도·`elevationGrant` 변경 포함)는 이 열을 바꾸지 않고, 세션 사용량 행은 매 턴 이 열만 읽는다. 열이 생기기 전의 세션은 `unknown`이다.
  - **봇 턴.** 턴은 시작 주체를 명시적으로 싣는다. 1:1 HTTP 메시지, GenUI 제출, 루틴 수동 실행, 실행 직접 생성(`POST /api/bots/{id}/runs`)은 요청자 권한 출처로, 일정 디스패치는 `owner_routine`으로 정한다. 루틴 실행은 시작 주체를 실행 기록에 함께 저장해 대기열 승격 뒤에도 같은 값을 쓰고, 저장 값이 없으면 `unknown`이다. 실행 생성 API는 시작 주체를 필수 인자로 받고 요청 본문의 `initiatorKind`는 읽지 않는다. 세션 안 봇 호출은 그 세션의 `sessions.initiator_kind`를, 동료 위임과 하위 에이전트는 부모 턴의 값을 그대로 물려받는다. `BotChatOrigin`이나 좁혀진 권한 출처에서 끌어내지 않으며, 넘겨받지 못하면 `unknown`이다.
  - **방 실행.** 실행 요청이 요청자 권한 출처로 정한 값을 싣고, 심화 단계(좁혀진 `Absent`로 실행되는 단계 포함)는 실행의 값을 물려받는다. 대기열 메시지로 이어지는 턴은 그 메시지 요청자의 권한 출처로, 조정(steer) 후속은 조정한 요청자들의 좁힌 권한 출처로 다시 정한다(소유자와 비소유자가 섞이면 `non_owner`).
  - **덮어쓰기 금지.** 같은 `(session_id, turn_id)`에 다시 기록해도(재시도·전환 재기록) 처음 기록한 `initiator_kind`를 바꾸지 않는다. `unknown`이나 비소유자 값이 나중 기록으로 `owner`가 되는 경로는 없다.
  - **집계.** 합계(`totals`)와 기존 묶음은 바뀌지 않는다. `GET /api/usage/report`는 `byInitiatorKind`(다른 `by*` 묶음과 같은 `UsageBucket` 형식, 키는 위 값)를 더하고, `POST /api/usage/breakdown`은 `groupBy: "initiator_kind"`(별칭 `by_initiator_kind`)로 같은 묶음을 돌려준다. 저장된 값이 위 목록 밖이면 읽을 때 `unknown` 묶음에 넣는다. 소유자 몫은 `owner`·`owner_routine`이고, 나머지 넷은 모두 소유자 밖으로 센다.
- **계정·프로바이더별 일별 사용량 및 한도 출처 분리 (`#4283`).** 모든 응답 필드는 기존 소비자와 호환되는 선택 필드로 추가한다. `series` 맵은 기존 5개 키(`provider`, `model`, `project`, `role`, `source`)만 유지한다.
  - **영속 `hostId`.** 서버는 `resolve_environment_id(data_dir, instance_id)`(`env-<해시>` 형식)를 `hostId`로 고정해 재시작과 모바일 페어링에서 같은 컴퓨터를 가리킨다. `hostId` 필터가 현재 서버와 다르면 `200`과 함께 `totals.turns = 0`, `usageStatus = "no_data"`, 빈 5개 `series` 키, 빈 `accountSeries`/`byAccount`/`dailyByAccount`, 요청 `query.hostId`, 서버 `hostId`를 반환한다.
  - **일별·계정별 집계.** `GET /api/usage/report`는 `hostId`·`accountId` 필터를 지원하고 `hostId`, `query.hostId`, `query.accountId`, `byAccount`, `dailyByAccount`, `accountSeries`, `topSessions[].accountId`를 반환한다. `GET`/`POST /api/usage/breakdown`은 `hostId`·`accountId` 필터와 `groupBy: "account"`(별칭 `by_account`), `groupBy: "account_day"`(별칭 `by_account_day`)를 지원한다. 등록 계정과 일치하지 않는 호스트 별칭(`default`, `host`, `default:<alias>`, `host:<alias>`, 등록된 `legacy_account_aliases`)은 표준 호스트 ID로 정규화한다.
  - **한도 출처와 공유 풀.** `GET /api/usage/limits`(및 `headroom=new_task`)는 최상위 `hostId`(없을 때 생략), 각 창과 요약 항목의 `hostId`, `quotaOrigin`(`measured` | `shared` | `stale` | `zero` | `unknown`), `quotaScope`(`account` | `shared_host` | `shared_account_pool` | `unknown`), `sharedPoolId`, `sharedAccountCount`(요약 항목), `remainingIsZero`를 반환한다. `quotaScope`·`sharedPoolId`는 풀 소속(호스트 로그인·`host_default`·`host_shared`·검증된 동일 `(subject, org)`를 하나로 병합)을 나타내며, 수치를 계정 수로 나누거나 복제하지 않는다. `quotaOrigin`은 미검증(`unknown`) → 만료/오래됨/잘못된 시각(`stale`) → 실측 `0.0%`(`zero`) → 신선한 공유 풀 실측(`shared`) → 신선한 단독 실측(`measured`) 순으로 판정한다. 창 판정과 요약 판정은 같은 시각·미측정 활성 제한(`limited`/`restricted` + `used_percent_at < observed_at`) 규칙을 쓴다. `remainingIsZero`는 신선한 실측이 `0.0%`일 때만 `true`, `0.4%`처럼 `0`으로 반올림된 양수는 `false`, 미측정·만료·오래됨은 `null`이다.
- **보여 줄 출력 값과 모르는 토큰 (`#5097`).** 서버가 계산하고 화면은 그대로 보여 준다. 화면은 제공자 이름을 비교하거나 합계를 다시 계산하지 않는다.
  - **`displayOutputTokens`.** 사용량 `totals`(보고서, 묶음, 대화, 프로젝트)에 싣는다. 생각 토큰이 `outputTokens` 밖에 있는 기록에서만 생각 토큰을 더한 값이다. 그래서 `inputTokens + cacheReadTokens + cacheWriteTokens + displayOutputTokens`는 언제나 `totalTokens`다. `outputTokens`와 `reasoningTokens`의 뜻은 바뀌지 않는다.
  - **`unknownTokenTurns`.** 토큰 수를 받지 못한 턴 수다(`usage_ledger.tokens_observed = 0`). `totals`와 `series`, `accountSeries`, `topSessions`, `afRuns`, `afTasks`, `afRunSummary`에 싣는다. 이 값이 0보다 크고 토큰 합계가 0이면 화면은 `0`이 아니라 `모름`으로 적는다. 제공자가 0이라고 알려 준 턴은 세지 않는다. 이 열이 생기기 전의 기록은 받은 것으로 본다.
  - **예전 서버.** 두 값을 보내지 않는 서버에 연결한 Mac은 `outputTokens`를 보여 주고 모르는 턴을 0으로 센다. CSV 내보내기의 열은 바뀌지 않는다.
- **공유 기능의 범위.** 한 사용자의 구독을 여러 사용자에게 내보내는 기능(초대, 팀 공유, 공용 호스트의 대리 실행)은 API 키 인증 바인딩에서만 켠다. 직접 API 런타임 바인딩은 이 예외에 들어가지 않는다. 직접 API의 다중 사용자 공유(운영자 키를 여러 사용자가 쓰는 경우 포함)는 별도 사용자 결정 전까지 닫혀 있다.
- **계정 전환 및 구독 자동 순환 전면 금지 (`#1981`, `#1982`).** 같은 프로바이더(`claude`, `codex`, `agy` 및 능력 표로 등록된 구독 CLI)의 구독 계정 사이 자동 전환·자동 순환과 사용자 동의 없는 API 과금 경로 대체는 세션·1:1 봇·룸·워크플로·루틴·자동화·예약·재시도 전 경로에서 **예외 없이 금지**한다(2026-12-06 `s26-7-amendment`의 프로바이더별 opt-in 자동 전환 예외는 이 개정으로 폐기하고 이력으로만 보존한다).
  - **한도·인증 실패 시 동작:** 구독 한도 도달이나 인증 실패 시 요청을 즉시 멈춘다. 다른 구독 계정이나 API 과금 경로로 자동 재전송하지 않는다(대체 CLI 실행 `0`건, 다른 계정 원문 전달 `0`건). 화면에는 공급자 초기화 시각(`resetsAt`, 미확인 시 미제공 표기)과 **같은 계정**에서의 재시도 또는 새 대화의 수동 계정 선택만 안내한다.
  - **구형 설정 무효화 및 호환:** 기존 전역 `settings.providers.autoSwitchOnLimit`, 프로바이더별 `settings.providers.accountFailover.<provider>.autoSwitchOnLimit`·`backupAccountIds`, 과거 한도 모달의 "다음에 묻지 않기" 동의 이력이 디스크(`settings.json`)·DB·설정 백업 복원에 남아 있어도 서버는 **읽기만 허용하되 실행 권한으로 해석하지 않는다**(실효 자동 전환은 항상 `false`, 자동 순환 `0`회). `PATCH /api/settings`나 설정 복원으로 구형 키에 `true`가 들어와도 자동 전환 실행 권한으로 승격하지 않고 실효 `false`로 고정해 구형 앱의 무관한 설정 저장을 깨지 않으면서 재시작·복원 뒤 자동 전환 실행 `0`건을 보장한다. `POST /api/sessions/:id/switch-account`에서 `autoSwitchOnLimit: true`를 보내거나 `accountId` 없이 자동 백업 선택을 요청하면 `409 account_auto_switch_forbidden`으로 거절한다(부작용 `0`건).
  - **공식 CLI 직접 인증 및 비밀 비접근:** 구독 로그인은 설치 소유자 본인만 사용한다. 사용자는 수정하지 않은 공식 CLI로 직접 로그인하며, Desk는 자체 OAuth 창·콜백 중계·토큰 수집·자격 증명 파일/키체인/IDE DB 직접 열람·복사·교체·구독의 API 대행을 금지한다. 계약·DB·원장·감사 로그·오류 메시지에 프로필 비밀값(토큰·쿠키·세션 키·자격 증명 원문·대화 원문)을 넣지 않는다.
  - **2026-12-27 소유자 옵트인 구독 계정 자동 순환 개정 (`B9-optin`, 소유자 승인 옵션 A):** 위의 `#1982` 기본 전면 금지(default-deny)와 구형 설정 무효화(`settings.providers.autoSwitchOnLimit`, `settings.providers.accountFailover.<provider>.autoSwitchOnLimit`, `POST /api/sessions/:id/switch-account`의 `autoSwitchOnLimit: true`·`accountId` 생략·비어 있지 않은 `backupAccountIds` → `409 account_auto_switch_forbidden`)는 그대로 유지한다. 이와 별개로, 소유자가 프로바이더별 신규 명시 필드 `settings.providers.accountFailover.<provider>.ownerAutoRotate`를 직접 `true`로 켠 경우에만 아래 경계 안에서 같은 프로바이더의 N-계정 자동 순환(`B9-optin`, 삭제 가능 Class B 하네스)을 허용한다.
    - **데이터 기반 N-제공자 옵트인 필드 (`settings.providers.accountFailover.<provider>`, 3개 내장 제공자에 하드코딩하지 않고 모든 유효한 정규 제공자 키 지원):**
      - `ownerAutoRotate: bool` — 기본값 `false`. `AFDESK_B_OFF=1` Class B 토글이 켜지면 즉시 비활성화한다(`ClassBDisabled`). 구형 `autoSwitchOnLimit: true`는 계속 실효 `false`로 무시하며 `ownerAutoRotate`로 승격하지 않는다.
      - `proactiveSwitchRemainingPct: u8 | null` — `null`이면 0% 하드 한도 도달 시에만 전환한다. 정수 `1..=50`(UI 프리셋 `10`/`15`/`20`)이면 해당 계정의 `limitingRemainingPercent`가 임계치 이하일 때 같은 제공자의 더 건강한 비한도 형제 계정으로 선제 전환할 수 있다.
      - `backupAccountIds: Vec<String>` — `ownerAutoRotate == true`일 때 선택적 명시 우선순위 목록으로 보존한다(삭제·비활성·`billing_inactive`·고아 ID는 오류 없이 무시). 목록이 비어 있으면 같은 제공자의 활성·검증 완료·격리·비`billing_inactive`·비한도 계정 전체를 **불변 계정 ID 기반 라운드 로빈 커서(permanent-ID round-robin cursor)**로 자동 순환한다(`A → B → C → A`, 중간 계정 삭제 시 커서 손상 0건). `ownerAutoRotate == false`일 때는 `backupAccountIds`를 비워 구형 설정만으로 활성화되지 않게 유지한다.
    - **보존되는 Class A 안전 불변식:**
      1. **소유자 전용 시작 (`initiator == Owner`):** 비소유자·외부 미승인·`mobile:standard` 시작 턴은 자동 순환 `0`건.
      2. **수정 없는 공식 CLI 격리 프로필 한정:** `officialLogin && identityVerification && isolatedMultiProfile`이 모두 확인된 격리 프로필만 대상이며 OAuth 스크래핑·프록시·헤더 스푸핑을 금지한다(`ADR-0028` T1/T2/T3/T5/T6 유지).
      3. **같은 제공자 내 전환 한정:** 교차 제공자 자동 점프 `0`건, API 과금 경로 무음 대체 `0`건.
      4. **부작용 0건 턴 내 재시도 가드:** 도구 호출·텍스트 출력·토큰 사용 등 부작용이 발생한 뒤에는 턴 내 자동 재시도를 금지하고, 다음 턴에서 `#2738 reseed` 경로로 인계한다.
      5. **클라이언트 전역 차단 서킷 브레이커:** 클라이언트 단위 차단·약관 차단 오류(`is_client_access_disabled_error`) 발생 시 형제 계정 연쇄 전환을 즉시 차단한다(연쇄 호출 `0`건).
      6. **`BillingInactive` (`billing_inactive`) 분류 및 2회 관측 소프트 강등 확인:** `AccountFailureClass::BillingInactive`(`billing_inactive`)를 추가한다. 명시적 영구 실패 코드(`is_permanent_account_exclusion_error`)는 즉시 제외하고, 소프트 강등 신호는 `BillingDowngradeTracker`로 2회 연속 관측 시 제외하며 `Verified` 관측 시 초기화한다.
      7. **`2 → 1` 우아한 폴백 및 `N → 0` 정직한 중단:** `ownerAutoRotate == true`일 때 요청 계정이 비활성·`billing_inactive` 등 사용 불가 상태(`RegisteredUnavailable`)면 같은 제공자의 첫 정상 활성 계정으로 우아하게 폴백한다(기본 `ownerAutoRotate == false`에서는 기존 `409 account_unavailable` 유지). 모든 후보가 한도에 도달하거나 사용 불가(`N → 0`)면 무한 루프 없이 `earliestResetsAt`과 함께 정직하게 중단한다.
- **다중 로그인 신원 검증 · 프로필 격리 · 상태 전이 (`#1982`).** 서버는 계정별 **신원 검증**, **로그인 상태**, **프로필 격리**, **사용량 출처** 네 축을 분리해 판정한다. 별칭(`label`)이나 프로필 디렉터리 존재만으로 신원·로그인 일치를 판정하지 않는다.
  - **네 축의 구분:** (1) `isolationStatus`: `isolated_verified` | `host_shared` | `unsupported` | `unverified`, (2) `verificationState`(닫힌 상태 전이): `unsupported` | `unverified` | `needs_login` | `verified`(구형 클라이언트 호환을 위해 기존 `authState` 필드를 유지하되 서버 판정은 `verificationState`를 정본으로 삼는다), (3) `identitySource`: 공식 CLI의 비비밀 계정·조직 식별 출력(`cli_status` | `acp_session` | `none`), (4) `usageSource`: 아래 "사용량 단일 정책" 표를 따른다.
  - **상태 전이와 서버 거절 사유 표:**

    | 현재 상태 | 허용 전이 | 전이 조건 | 실행·전환 요청 시 서버 거절 코드 (HTTP, CLI 호출 0건) |
    |---|---|---|---|
    | `unsupported` | 없음(OS·설치·저장 방식 변경 후 재프로브 시에만 재평가) | 공식 CLI가 프로필 격리 또는 비비밀 신원 확인을 지원하지 않거나 동일 OS 자격 증명 저장소를 공유함 | `409 account_multi_login_unsupported` (다중 프로필 추가·전환 차단; 단일 호스트 로그인만 유지) |
    | `unverified` | `needs_login`, `verified`, `unsupported` | 공식 상태 조회 결과 미인증(`needs_login`), 격리+비비밀 신원 확인(`verified`), 격리 불가 판명(`unsupported`) | `409 account_identity_unverified` (입력 보존, 재확인 안내) |
    | `needs_login` | `verified`, `unverified` | 소유자가 공식 CLI 로그인을 마치고 서버 재검증 통과(`verified`), 조회 실패·오프라인(`unverified`) | `409 account_login_required` |
    | `verified` | `needs_login`, `unverified`, `unsupported` | 만료·로그아웃·권한 철회(`needs_login`), 실행 직전/복귀 재검사 불일치·외부 로그인 변경·조직 정책 충돌(`unverified`), 저장 방식 변경으로 격리 상실(`unsupported`) | 정상 허용(단, 아래 전환·동시 실행·권한 차단 조건 충족 시 해당 코드로 거절) |

- **계정 ID · 프로젝트 기본값 · 대화 확정 계정 분리 및 선택·전환 규칙 (`#1982`).**
  - **세 계층 분리:** ① **계정 ID(`accountId`)**는 등록 계정의 불변 식별자, ② **프로젝트 기본 계정(`projects.defaultAccounts.<provider>`, 소유자 전용 쓰기 `403 owner_required`)**은 프로젝트·프로바이더별 기본 `accountId`(없으면 `null`), ③ **대화 확정 계정(`sessions.accountId`)**은 대화 생성 또는 첫 턴 확정 시 고정되는 `accountId`다.
  - **호스트 기본 로그인 사용 표시 (`#4849`, 표시 전용):** 세션 응답의 기존 `accountId`는 유지한다. 동일 `session`·`provider`(정규화 ID)의 유효한 `desk_flags` `session_login:{sessionId}:{provider}` 명시 레코드(`accountId` 명시 `null`, `answered` 불리언)가 있고 `sessions.account_id`가 없을 때만 선택 응답 필드 `hostLoginInUse: true`를 싣는다. 증거 없음·불명(`"null"`)·다른 제공자·삭제된 등록 계정·legacy `usage_ledger` `null`·`session_resume_account` 추론·잘못된 값·조회 실패·WS 재전송(`is_replay = true`)은 생략한다. 이 필드는 표시 전용으로 권한·전송·자동 전환과 무관하다.
  - **표지 전환기 적용 범위 (`providers.multi_account_login`):** 계약 변경과 서버·클라이언트 배포가 단계적으로 진행되는 동안 기존 설치와 구형 클라이언트가 깨지지 않도록 적용 시점을 다음 표로 고정한다.

    | 적용 시점 | 적용 항목 |
    |---|---|
    | **`#1983` 적용 즉시** (표지 상태와 무관하게 상시 집행) | ① 구독 계정 자동 전환·순환 전면 차단 및 구형 `autoSwitchOnLimit`·`accountFailover`·설정 복원 실효 `false` 고정, ② `switch-account`의 `accountId` 생략·`autoSwitchOnLimit: true`·비어 있지 않은 `backupAccountIds` → `409 account_auto_switch_forbidden`, 비어 있지 않은 `retryPrompt`/`lastPrompt` → `409 account_switch_retry_transfer_forbidden`, ③ `switch-account`와 `DELETE /api/provider-accounts/:id`의 실행 중·승인 대기·CLI 갱신 중·동시 경합 차단 → `409 account_switch_blocked` + `blockReason`(기존 `409 turn_running` 통합), ④ 기본값(`settings.mobile.allowAccountManagement == false`)에서 모바일 auth 계층(`/api/provider-accounts*` 쓰기·`login-command`·`login-sessions/:id/callback`·`probe`·`probe-all`·`logout`·`impact`, `/api/providers/*/update*`) `403 forbidden` 및 프로젝트 기본값·설정 쓰기 `403 owner_required` (`allowAccountManagement == true`일 때는 `mobile:standard`에 한해 구독 계정 관리·본인 로그인 세션·콜백 중계·프로젝트 범위 필터링된 `impact` 허용, `active-env`·`api_key`/볼트 비밀 계정·`/api/providers/*/update*`·`mobile:readonly`는 항상 `403`), ⑤ `mobile:standard` `switch-account`·`POST /api/sessions`(명시 `accountId`)·`PATCH /api/sessions/:id`(`provider` 동반 포함)의 `allowed_project_ids` + `settings.mobile.allowConversationAccountSwitch == true`(기본 `false`, 미충족 시 `403 mobile_account_switch_forbidden`) 및 등록 활성 계정 확인(표지 `disabled` 기간에는 조건 ③을 "호스트 등록 활성 계정"으로 적용), ⑥ `DELETE /api/provider-accounts/:id` 성공 시 프로젝트 기본값 `null` 정리 |
    | **`providers.multi_account_login == available` 전환 후** (`#1983`·`#1985`–`#1987`·`#1989` 검증 완료 후 개방) | ① §30.2 순서 2b 구독 계정 신원·격리·복수 선택·동시 실행 관문(`account_multi_login_unsupported`, `account_selection_required`, `account_identity_unverified`, `account_login_required`, `account_concurrent_unsupported`), ② `switch-account`의 새 대화 기본값(`startNewSession` 생략/`true` 시 새 `session.id` + `preservedSourceSessionId`, `startNewSession: false` → `409 account_switch_new_session_required`; `#1989`에서 웹 `setSessionAccount`의 `session.id === id` 고정 검사를 먼저 갱신한 뒤 개방), ③ 모바일 조건 ③의 `verificationState == "verified"` 강제, ④ 다중 프로필 추가·프로젝트 기본 계정·수동 계정 선택 UI 노출 |

    - 표지가 `disabled`인 동안에는 기존 단일 호스트 로그인(`default:<provider>`)과 구 `B9` 시절 이미 복수 계정을 등록한 설치의 기존 수동 선택·같은 세션 수동 전환(`session.id` 유지)이 그대로 동작해 전환기 회귀로 작업이 잠기지 않게 한다. 표지가 `available`이 된 뒤에는 기존 단일 호스트 로그인 `default:<provider>`만 있는 환경은 아래 새 대화 결정 순서 ③으로 하위 호환을 유지하고, 이미 확정된 기존 대화(`sessions.accountId` 존재)는 보존하며, 프로젝트 기본값이 비어 있는 복수 계정 프로젝트는 `409 account_selection_required`로 명시 선택을 안내한다.
  - **새 대화 계정 결정 순서 (`providers.multi_account_login == available`):** ① 요청에 명시된 `accountId` → ② 프로젝트 기본 계정(`projectDefaultAccountId`) → ③ 기존 단일 계정 유지(해당 프로바이더의 활성 계정이 1개이거나 기존 단일 호스트 로그인 `default:<provider>`뿐인 경우).
    - **오류 코드 분리:** 요청 `accountId`와 프로젝트 기본 계정이 **모두 비어 있고** 활성 계정이 2개 이상이면 §30.2 순서 2b에서 `409 account_selection_required`로 중단한다. 반대로 요청 `accountId`나 프로젝트 기본 계정·루틴/자동화 지정 계정이 **명시돼 있으나 삭제·보관·비활성(`enabled == false`)** 상태이면 다른 계정으로 자동 대체하지 않고 §30.2 순서 6에서 `409 account_unavailable`로 중단한다. 지정된 활성 계정이 미검증·미로그인이면 §30.2 순서 2b에서 `409 account_identity_unverified` / `409 account_login_required`로 중단한다.
  - **기존 대화 고정 및 수동 전환 (`POST /api/sessions/:id/switch-account`):** 기존 대화는 확정된 `accountId`를 유지한다. 수동 전환은 사용자가 직접 선택한 유효한 `accountId`로만 수행한다. 응답은 구형 클라이언트 파싱 호환을 위해 기존 필드(`{"session":<Session>,"switchedFromAccountId":string|null,"accountId":string,"autoSwitchOnLimit":false,"turn":null}`)를 그대로 유지하고, 새 대화 생성 시 선택 필드 `preservedSourceSessionId`를 덧붙인다(`autoSwitchOnLimit`은 항상 `false`, `turn`은 항상 `null`). `providers.multi_account_login == available`에서는 **새 대화 시작(`startNewSession: true`)**을 기본값으로 하며 이전 계정의 초안·첨부·대화 컨텍스트·재시도 상태·권한 승인·모델 캐시를 새 계정으로 자동 이전하지 않고 이전 요청의 지연 응답은 원래 계정에만 귀속한다. 계정 변경 시 대상 계정의 모델 목록·허용 목록(§30.4)·조직·프로젝트 권한과 실행 직전 로그인·권한 세대를 다시 확인한다. 요청 필드·호환·거절 규칙은 다음 표로 고정한다:

    | 요청 필드 / 상태 | 규칙 및 구형 클라이언트 호환 | 응답 / 오류 코드 (부작용 0건) |
    |---|---|---|
    | `accountId` 생략 또는 `null` | 구형 자동 후보 선택 경로 전면 차단(즉시 적용) | `409 account_auto_switch_forbidden` |
    | `autoSwitchOnLimit: true` | 구형 한도 모달 "다음에 묻지 않기" 차단(즉시 적용) | `409 account_auto_switch_forbidden` |
    | `autoSwitchOnLimit: false` 또는 생략/`null` | 구형 앱 호환 무동작(no-op, 설정 변경 `0`건, 응답 `autoSwitchOnLimit: false`) | 정상 판정 진행 |
    | `backupAccountIds` (비어 있지 않은 배열) | 구형 자동 백업 순환 목록 지정 차단(즉시 적용; 빈 배열·생략/`null`은 no-op) | `409 account_auto_switch_forbidden` |
    | `retryPrompt` / `lastPrompt` (비어 있지 않은 문자열) | 이전 계정의 초안·원문·재시도 상태를 새 계정으로 자동 전달·실행 금지(즉시 적용; 생략/`null`/빈 문자열은 no-op, 응답 `turn: null`) | `409 account_switch_retry_transfer_forbidden` |
    | `model` / `effort` (선택) | 새 대상 계정의 모델 목록·허용 목록(§30.4)·노력 수준 유효성 재검증(이전 계정 모델 캐시 미재사용; `null`은 초기화) | 미허용·형식 오류 시 `409 model_not_allowed` / `400 invalid_model` / `400 invalid_effort` |
    | `startNewSession` (`disabled` 기간) | 표지 `disabled` 기간에는 구형 웹(`setSessionAccount`의 `session.id === id` 검사) 호환을 위해 생략/`false` 시 기존 같은 세션 수동 전환 유지(`session.id` 불변) | `200 {"session","switchedFromAccountId","accountId","autoSwitchOnLimit":false,"turn":null}` |
    | `startNewSession` (`available` 전환 후) | `#1989` 웹·Mac·모바일 갱신 뒤 생략/`true` 시 새 대화 생성(`session.id` 신규, `preservedSourceSessionId` 포함); `startNewSession: false` 거절 | `200 {…,"preservedSourceSessionId"}` / `false` 시 `409 account_switch_new_session_required` |
    | `expectedVersion` 생략 | 구형 앱 호환: 버전 비교 생략, 세션 단위 배타 잠금으로 직렬화(동시 경합 시 1건만 확정) | 경합 탈락 `409 account_switch_blocked`, `blockReason: "switch_conflict"` |
    | `expectedVersion` 지정 후 불일치 | 낙관적 동시성 위반 차단 | `409 account_switch_blocked`, `blockReason: "switch_conflict"` |
    | 실행 중 턴 / 승인 대기 / CLI 갱신 중 | `#1983`부터 기존 `409 turn_running`을 `account_switch_blocked` + `blockReason`으로 통합(§28 `reason`과 미중복) | `409 account_switch_blocked`, `blockReason: "turn_running" \| "approval_pending" \| "provider_update_in_progress"` |

  - **동시 실행·외부 변경 차단:** 서로 다른 프로젝트 A·B가 같은 프로바이더의 서로 다른 격리 계정으로 동시 실행·역순 완료할 때 실행 환경·모델·권한·초안·승인 대상·캐시·기록·사용량 귀속이 섞이지 않아야 하며, 동시 다중 계정 실행을 지원하지 않는 조합(`concurrentMultiAccount: false`)은 두 번째 실행 전에 `409 account_concurrent_unsupported`로 중단한다. 실행 직전·앱 복귀·설정 진입 때 외부 로그인 변경이나 권한 세대 불일치가 감지되면 입력을 보존하고 `409 account_identity_unverified`로 재확인을 요청한다. 로그인 실패 뒤 기존 대화를 재개하지 않고 새 대화를 열 때는, 신원이 같거나 비교할 신원 값이 없으면(프로바이더가 주지 않거나, 서버를 다시 켜서 기록이 없을 때) Desk에 저장된 그 대화의 이전 내용을 새 대화로 보내고, 신원이 다르다고 확인되거나 기억하는 신원이 있는데 확인하지 못하면 보내지 않는다(`#2738`). 한 번 보내지 않기로 한 대화와 거기서 이어진 새 대화에는, 서버를 다시 켤 때까지 신원이 같아도 보내지 않는다. 이 규칙은 로그인 실패 때문에 새로 여는 대화에만 적용하고, 계정 전환, 인용, 자동 압축, 봇이 실패한 뒤의 다음 말이 이전 내용을 보내는 동작은 정하지 않는다.
- **개별 로그아웃 · 앱 연결 해제 · 기기 연결 해제 분리 (`#1982`).**
  - **공식 개별 로그아웃 (소유자·호스트 전용, `POST /api/provider-accounts/:id/logout`):** 제공자 능력 표에서 `individualLogout == true`가 확인된 조합에서만 해당 격리 프로필에 공식 로그아웃을 실행한다. 공식 개별 로그아웃이 불가능하면 **전체 로그아웃을 대신 실행하지 않고** `409 account_logout_unsupported`로 거절한다. 대상 계정에 실행 중 작업·승인 대기가 있으면 해당 요청만 `409 account_switch_blocked`(`blockReason: "turn_running" | "approval_pending"`)로 보류하며, 다른 계정 B가 실행 중이어도 유휴 계정 A만 격리 로그아웃할 수 있어야 한다.
  - **이 앱의 연결 해제 (소유자 전용, 기존 `DELETE /api/provider-accounts/:id`):** Desk의 계정 등록·프로젝트 기본 지정·캐시만 해제한다(호스트 OS 자격 증명 파일 삭제나 전체 로그아웃 미실행). 대상 계정에 실행 중인 턴이나 미결 승인 대기가 있으면 개별 로그아웃과 동일하게 `409 account_switch_blocked`(`blockReason: "turn_running" | "approval_pending"`)로 거절하고 진행 중 작업을 강제 종료하지 않는다. 유휴 상태에서 해제가 성공하면 같은 트랜잭션에서 해당 계정이 지정된 프로젝트 기본값(`projects.defaultAccounts`)을 `null`로 비우고 권한·캐시를 무효화하며, 이 계정을 명시 지정한 루틴·자동화의 다음 실행은 자동 대체 없이 §30.2 순서 6의 `account_unavailable`로 실패 종결한다. 다른 계정의 CLI와 기존 대화·계정별 사용량 기록은 보존하고 지연 응답을 재표시하지 않는다.
  - **기기 연결 해제 (기존 `DELETE /api/mobile/devices/current` · `DELETE /api/mobile/devices/:id`):** 페어링된 모바일 기기의 세션 토큰만 폐기하며 호스트의 구독 로그인·프로필에 영향을 주지 않는다. 연결 해제된 기기의 후속 요청은 서버에서 `401 unauthorized`로 즉시 거절한다.
  - **조작 전 영향 안내 (`GET /api/provider-accounts/:id/impact`, 읽기 전용, 소유자 및 `allowAccountManagement == true`인 `mobile:standard` 전용 · 기본값 및 `mobile:readonly`는 auth 계층 `403 forbidden`):** 로그아웃 또는 앱 연결 해제 확인 전에 서버가 조회해 반환하는 읽기 전용 영향 요약이다: `{"accountId","provider","affectedProjects":[{"projectId","name"}],"affectedAutomations":[{"id","kind":"routine|automation","name"}],"blockingWork":{"runningTurns":0,"pendingApprovals":0},"preservedRecords":{"sessionCount":0,"usageRecordsPreserved":true},"capabilities":{"individualLogoutSupported":false,"disconnectSupported":true}}`. 프로젝트 제한 모바일 세션에는 허용된 프로젝트 소속 항목(`affectedProjects`·`affectedScheduledJobs`·`affectedAutomations`)만 반환하며 소속 프로젝트 불명 항목은 제외한다.
- **제공자 능력 표 · 공식 지원 근거 · 조직 제한 (`#1982`, D20 S0 개정).** 각 제공자의 다중 로그인·사용량·갱신 지원 여부는 서비스명 문자열 분기나 `×2` 고정 상한 없이 서버의 제공자 능력 표(`ProviderDescriptor` / 등록부 계약, `af-protocol::ProviderAccountCapabilities`)의 닫힌 불리언 8개 필드로 선언한다. **모든 필드의 기본값은 `false`다**(공식 지원 근거와 실측 검증이 확인되지 않으면 `false`로 닫아 해당 기능을 끈다). **현행 제공자(`claude`, `codex`, `agy`)와 향후 추가되는 모든 제공자·모델은 동일한 능력 표 기반 N-계정(`×N`) 격리·로그인·전환 계약을 따른다**(`ADR-0013 §2.8`, 하드코딩된 2계정 상한 및 제공자 이름 분기 금지). `officialLogin && identityVerification && isolatedMultiProfile`이 모두 `true`인 제공자(현행 또는 향후 신규)만 N개 계정을 개방하며, 하나라도 미검증이면 단일 호스트 로그인으로 닫는다. 자동 전환·무음 대체·다른 계정 원문 전달·토큰 중계는 현행·향후 모든 제공자와 모델에서 영구 금지한다(`409 account_auto_switch_forbidden`, `409 account_switch_retry_transfer_forbidden`, `409 account_switch_new_session_required`).

  | 능력 필드 (기본값 모두 `false`) | 의미 |
  |---|---|
  | `officialLogin` | 수정 없는 공식 CLI 로그인 명령·절차 지원 |
  | `identityVerification` | 공식 CLI의 비비밀 계정·조직 신원 확인 지원 |
  | `isolatedMultiProfile` | OS 저장소 공유 없이 계정별 격리 프로필 지원 |
  | `individualLogout` | 다른 프로필에 영향 없는 공식 개별 로그아웃 지원 |
  | `concurrentMultiAccount` | 같은 제공자의 서로 다른 계정 동시 실행 지원 |
  | `perAccountUsageSource` | 선택한 계정에 귀속이 검증된 공식 사용량 조회 지원 |
  | `latestVersionCheck` | 공식 안정판 최신 버전·배포 시각 읽기 전용 조회 지원(§32) |
  | `optInAutoUpdate` | 소유자 선택형 유휴 CLI 자동 업데이트 지원(§32) |

  | 제공자 | 공식 지원 근거 및 조직 제한 | 다중 프로필 격리·신원 확인·개별 로그아웃·동시 세션 | 사용량 출처 | 기준 상태 |
  |---|---|---|---|---|
  | `codex` | OpenAI 이용 약관(한도 우회 금지) · 공식 Codex 인증 문서(파일 저장 vs OS 자격 증명 저장소 구분) | `CODEX_HOME` 분리와 OS 저장소 공유 여부·비비밀 신원 확인 실측 통과 시 N계정 개방(`#1985`). 동일 OS 저장소 공유 시 다중 로그인 차단 | 공식 CLI 한도 조회(`codex app-server` `account/rateLimits/read` 등) 확인 범위 한정 | `#1982` 기준 다중 로그인 `disabled` (능력 표 검증 통과분만 개방, 상한 없음) |
  | `claude` | Anthropic 법적·준수 정책(공식 Claude Code 직접 로그인, OAuth 중계 금지) · 공식 인증 문서(`claude auth login`) | `CLAUDE_CONFIG_DIR` 분리와 시스템 저장소 공유 여부·조직 인증 제한·셸 API 키 충돌 검사 실측 통과 시 N계정 개방(`#1986`) | 공식 한도 창(`rate_limit_windows`) 확인 범위 한정 | `#1982` 기준 다중 로그인 `disabled` (능력 표 검증 통과분만 개방, 상한 없음) |
  | `agy` | Google 약관 · `ADR-0028`(수정 없는 `agy acp --login`/`agy acp`, 외부 추론 프록시·자격 증명 재사용 금지; `agy login` 하위 명령은 T2 허용 목록 밖) | 공식 ACP 프로필 인자·`HOME`/`AGY_HOME` 분리·비비밀 신원·세션 분리 실측 통과 시 N계정 개방(`#1987`). 미검증 조합은 단일 공식 로그인으로 유지 | 선택한 계정에 귀속이 확인된 `agy usage --json` 한정(미확인 시 전역 사용량 복제·0% 표시 금지) | `#1982` 기준 다중 로그인 `disabled` (능력 표 검증 통과분만 개방, 상한 없음) |
  | 향후 신규 CLI · 커스텀 제공자/모델 · API 키 · 직접 API(§26.6) · 로컬 모델(`ollama`, `lmstudio`) | 현행 제공자와 동일한 제공자 등록부 8필드 능력 표로 판정 | 구독 격리·신원(`officialLogin && identityVerification && isolatedMultiProfile`)을 입증한 제공자만 N계정 개방. 비구독 경로에 구독 정책을 임의로 확장하지 않음 | 미지원 능력은 UI 버튼 미노출, 공통 목록·오류 처리는 서비스명 분기 없이 능력 표로 동작 | 계약 시험·공용 fixture(`design/fixtures/provider-login/v1/`)로 합성 제공자 검증 |

- **사용량 단일 정책 (Rust 서버 SSOT, `§26.7`·`#1983`·`#1989` 공통 표).** 사용량 조회·캐시·무효화·표시 기준은 Rust 서버 한 곳에서 관리한다. 구독 한도와 API 키·직접 API 비용을 합치지 않는다.
  - **공통 사용량 필드 표:**

    | 필드 | 타입 / 닫힌 값 | 의미 |
    |---|---|---|
    | `dataSource` | `"official_cli" \| "rate_limit_header" \| "local_ledger" \| "unavailable"` | 사용량 자료의 출처 |
    | `fetchedAt` | `RFC 3339 string \| null` | 마지막 정상 외부 공급자 조회 시각 |
    | `nextFetchAllowedAt` | `RFC 3339 string \| null` | 다음 외부 공급자 조회 가능 시각(기본 최소 간격 `60`초 = 기존 `usage_summary.rs` `refresh_after_seconds`; 제공자별 더 긴 하한이 있으면 큰 값을 적용하며 `agy usage --json`은 `ADR-0028` T5의 `300`초 하한 유지) |
    | `resetsAt` | `RFC 3339 string \| null` | 공급자 한도 초기화 시각 |
    | `validity` | `"fresh" \| "stale" \| "expired" \| "unavailable"` | 자료 유효성(만료 자료는 시각과 함께 구분하며 `0%`나 최신으로 위조 금지) |
    | `unavailableReason` | `"not_supported" \| "identity_unverified" \| "auth_failed" \| "manual_only" \| "rate_limited" \| "fetch_failed" \| null` | 정보 미제공 사유(계정은 확인됐으나 사용량 미제공인 경우와 계정 자체가 불명인 경우를 분리) |

  - **조회 비용·중복 합치기·재시도:** 화면 갱신과 외부 공급자 조회를 분리한다. 캐시 키는 `(hostId, provider, accountId, authGeneration, windowScope)`를 포함한다. 4개 앱(Web·Mac·Android·iOS)의 동일 키 동시 요청은 서버에서 단일 요청으로 합쳐 허용된 키당 외부 조회를 최대 1건으로 제한하고, 유효 기간(`nextFetchAllowedAt` 이전) 안의 반복·수동 새로고침 요청은 외부 호출 없이 캐시와 `nextFetchAllowedAt`을 반환한다(수동 새로고침도 키당 최소 간격 `60`초·`agy` `300`초 하한을 지킨다). `resetsAt` 경과·계정 변경·연결 해제 시 캐시를 무효화한다. `429` 응답은 `Retry-After`를 지키고 일시 오류에만 상한 있는 재시도 간격을 적용하며, 인증 실패(`auth_failed`)·수동 전용(`manual_only`)·정보 미제공(`not_supported`)은 자동 재시도 `0`회, 확인용 모델 턴 호출 `0`건이다.
  - **제한 창 결합 · 신규 사용량 필드 · 호환 규칙 (`#2408`).** 최소 잔량과 초기화 시각·측정 시각은 반드시 **같은 제한 창**에서 함께 선택한다. 여러 창 중 잔량이 가장 작은 창을 고를 때 다른 창의 `resetsAt`을 섞거나 상태 이벤트 시각(`observedAt`)·외부 조회 시각(`fetchedAt`)으로 백분율 측정 시각을 대체하지 않는다.

    | 필드 | 타입 | 의미 |
    |---|---|---|
    | `limitingWindowId` | `string \| null` | 최소 잔량을 결정한 단일 창 식별자 |
    | `limitingRemainingPercent` | `number \| null` | 해당 창의 반올림하지 않은 실제 잔량(`0..=100`, 유한수; 미측정 `null`과 실측 `0` 구분) |
    | `limitingResetsAt` | `RFC 3339 string \| null` | 해당 제한 창의 초기화 시각 |
    | `limitingUsedPercentAt` | `RFC 3339 string \| null` | 해당 백분율의 실제 측정 시각 |
    | `earliestResetsAt` | `RFC 3339 string \| null` | 유효한 창 전체에서 가장 이른 초기화 시각(캐시 무효화용) |
    | `authGeneration` | `integer \| null` | 관측값의 DB 인증 세대(등록 계정 `>= 1`, 미검증 호스트 별칭 `0`, 레거시 미확정 `null`) |

    - **창 선택과 동률 규칙:** `(provider, account_id, auth_generation)`이 일치하는 행만 받아 `stale`·`expired`, 잘못되거나 이미 지난 `resetsAt`, 유한한 `0..=100` 범위를 벗어난 사용률을 제외한다. 반올림하지 않은 `100.0 - used_percent`가 가장 작은 창을 선택하며 동률이면 ① 더 최근 `usedPercentAt` → ② 더 이른 유효 `resetsAt` → ③ `window_id` 오름차순으로 결정한다(DB 반환 순서 비의존). 미측정 `limited`·`restricted` 상태는 `null`로 유지하며 `0%`로 합성하거나 다른 창의 높은 잔량으로 가리지 않는다.
    - **기존 필드 호환:** `quotaSnapshot.worstRemainingPercent`는 `limitingRemainingPercent`, `quotaSnapshot.resetsAt`·`status.usage.resetsAt`·`summary.entries[].resetsAt`은 `limitingResetsAt`, `summary.entries[].windowId`는 `limitingWindowId`를 따른다(`summary.entries[].remainingPercent`의 기존 정수 형식은 유지하며 별도 `minRemainingPercent` 호환 필드는 두지 않는다).
    - **인증 세대 영속 키와 역순 응답 차단:** 활성 `rate_limit_windows`의 기본 키는 `(provider, account_id, auth_generation, window_id)`이며 `observation_source`(`official_cli` | `rate_limit_header` | `synthetic` | `legacy_unverified`)와 선택 컬럼 `window_minutes`(양의 정수 분, 미제공 시 기존 값 유지, 처음부터 없으면 `NULL`, JSON `windowMinutes` 생략 가능)를 함께 저장한다. 프로바이더가 명시한 창 길이만 저장하며 `label`로 짐작하지 않는다. 세대가 확인되지 않은 기존 행은 현재 세대로 소급 귀속하지 않고 `rate_limit_window_history`로 분리 보존한다. 계정 삭제 후 같은 ID 재등록 시 과거 지연 응답이 새 등록에 귀속되지 않도록 단조 증가 `provider_account_auth_epochs`를 유지하고, 갱신은 `julianday(excluded.observed_at) > julianday(rate_limit_windows.observed_at)` 조건으로 역순 응답을 차단한다.
- **교차 제공자 새 작업 잔량 추천 · 명시적 적용 (`#2408`).** 같은 제공자의 구독 계정 자동 전환·순환·합산·백업 선택 금지는 위 규칙과 `ADR-0028` 그대로 영구 유지한다. 읽기 전용 추천은 서로 다른 적격 제공자 사이에서 새 작업 시작 화면의 수동 참고용으로만 허용한다.
  - **읽기 전용 조회 (`GET /api/usage/limits?headroom=new_task&projectId=<projectId>`):** 호출자와 프로젝트 접근 권한을 확인한 뒤 DB·캐시에 저장된 증거만 읽어 `headroom` 객체(`state`: `"recommended" | "insufficient_data" | "tie" | "unavailable"`, `evaluatedAt`, `recommendedProvider`, `candidates[]`)를 반환한다. 각 후보는 `provider`, `eligibility`(`"eligible" | "unknown" | "blocked"`), `reason`, `limitingWindowId`, `limitingRemainingPercent`, `limitingResetsAt`, `limitingUsedPercentAt`, `earliestResetsAt`, `authGeneration`, `validity`를 가진다(클라이언트는 이 응답만으로 `headroomSelection`의 `authGeneration`·`limitingWindowId`·`limitingUsedPercentAt`·`evaluatedAt`을 구성하며, `earliestResetsAt`은 캐시 무효화 기준으로 함께 노출한다). `state` 값은 적격 제공자 2개 이상이고 최고 `limitingRemainingPercent`가 유일하면 `"recommended"`, 최고값이 동률이면 `"tie"`, 적격 제공자가 2개 미만이면 `"insufficient_data"`, 프로젝트·권한·저장 증거 조회 자체가 불가능하면 `"unavailable"`이다. 외부 조회·프로브·세션 생성·계정 선택 변경·CLI 실행 부작용은 각 `0`건이며(`trigger_host_quota_probe_if_needed`, `probe_account_quota`, `UsageQueryCache::get_or_fetch`, `begin_codex_quota_probe`, `upsert_rate_limit_window`, `select_next_backup_account` 호출 금지), `"recommended"`는 서로 다른 적격 제공자가 **2개 이상**이고 최고 `limitingRemainingPercent`가 유일할 때만 반환한다.
  - **제공자당 단일 계정 범위 및 추천 제외 조건:** GET 추천 조회의 제공자별 허용 계정은 ① 프로젝트 기본 계정(`projects.defaultAccounts.<provider>`) → ② 유일한 활성 등록 구독 계정(또는 단일 호스트 로그인 `default:<provider>`, 단 신원·인증 세대가 검증된 경우에 한함) 순으로 정한다. 후속 `POST /api/sessions` 적용 시에는 요청에 명시된 `accountId`가 있으면 그 계정을 우선 검증하며, 추천 결과로 다른 계정을 대신 고르지 않는다. 활성 계정이 2개 이상이고 프로젝트 기본값이 없으면(GET 조회 시) 또는 명시 `accountId`·프로젝트 기본값이 모두 없으면(`POST /api/sessions` 시) 해당 제공자 전체를 순위에서 제외하며(`max`·`min`·평균·합산·자동 선택 금지, `409 account_selection_required` 우회 금지). 다음 조건을 하나라도 충족하지 못하면 fail-closed로 추천 순위에서 제외한다: `authMode == "subscription_cli"`, `enabled == true`, `archivedAt == null`, 활성 등록 제공자, 저장된 명시 `verificationState == "verified"`, 고정 신원·`authGeneration` 일치, 공식 측정 출처(`NotTracked`·`IdentityUnverified`·합성 `account` 제한·API 키/직접 API/로컬 모델·모델 범위 불명 제한 제외), 실제 `limitingRemainingPercent > 0`, 미래가 아닌 유효한 `limitingUsedPercentAt`, 현재 시각보다 미래인 유효한 `limitingResetsAt`, `validity == "fresh"`. 추천 신선도 기준(최소 외부 조회 간격과 별도 정책)은 일반 제공자 `60`초, `agy` `300`초다(`claude`는 `NotTracked`, `agy`는 `identity_verified == false`인 동안 제외).
  - **새 작업 명시적 적용 (`POST /api/sessions`) 및 재시도·재전송 차단:** 사용자가 추천을 직접 적용할 때만 선택 필드 `headroomSelection`(`{ provider, limitingWindowId, limitingUsedPercentAt, authGeneration, evaluatedAt }`)을 전달한다(`autoSwitchOnLimit`·`backupAccountIds`·`retryPrompt` 등 금지 필드 포함 시 거절). 추천은 `accountId`나 프로젝트 기본값을 대신하지 않으며 기존 정책 오류(`409 account_selection_required`, `409 account_unavailable`, `409 account_identity_unverified`, `409 account_login_required`, `provider_disabled`, `409 model_not_allowed`)가 우선한다. 서버는 현재 상태를 재계산해 시각·창·인증 세대가 바뀌었으면 `409 headroom_changed`, 제공자 불일치 또는 미지원 세션 종류는 `400 invalid_headroom_selection`으로 거절한다. 클라이언트가 보낸 내부 표지는 제거하고 서버 검증 성공 시에만 `startMeta.headroomSelectionConfirmed = true`를 영속화한다. 이 표지가 붙은 세션은 한도 오류 뒤 `sessions.autoRetry`/예약 재시도와 인증·일시 오류 뒤 대체 재전송을 모두 차단한다(재시작 후 유지, 자동 재시도 `0`건, 자동 전환 `0`건). 추천을 적용하지 않은 조회나 이미 확정된 기존 세션에는 추천이 영향을 주지 않는다.
- **API · 호출자 권한 · 감사 기록 · 재시작 복구 (`#1982`).**
  - **기존 API 우선 재사용 및 신규 동사 결정:** 계정 목록·등록·수정·연결 해제·프로브·로그인 명령은 기존 `/api/provider-accounts*`, 프로젝트 기본 계정은 기존 `PATCH /api/projects/:id`(`defaultAccounts`), 대화 수동 전환은 기존 `POST /api/sessions/:id/switch-account`, 설정은 기존 `PATCH /api/settings`를 우선 사용한다. 신규 경로는 공식 개별 로그아웃 `POST /api/provider-accounts/:id/logout`(소유자 전용, 능력 표 `individualLogout == true`일 때만 실행)과 조작 전 읽기 전용 영향 요약 `GET /api/provider-accounts/:id/impact`(소유자 전용) 두 개만 추가한다. 원클릭 공식 CLI 로그인 세션도 새 경로 없이 기존 `POST /api/provider-accounts/:id/login-command`를 확장한다.
  - **원클릭 공식 CLI 로그인 세션 계약 (`POST /api/provider-accounts/:id/login-command`, D20 S0).** Rust 타입은 `server-rs/crates/af-protocol/src/provider_login.rs`, 공용 합성 fixture는 `design/fixtures/provider-login/v1/`에 둔다. 모든 현행·향후 제공자가 동일한 세션 계약과 오류 코드를 사용한다(직접 API 런타임은 §26.6대로 닫힘 유지).
    - **요청 본문 (닫힌 필드, 미등록 키·`oauthCode`·`token`·`autoSwitchOnLimit` 거절):**

      | 요청 본문 | 동작 |
      |---|---|
      | `{}` (또는 `{"rebind": true\|false}`) | 기존 명령 복사 응답 하위 호환(`accountId`, `command`, `shellCommand?`, `argv`, `envKeys`, `env`, `envRemove?`, `cwd`, `profileDir`) |
      | `{"action":"start","requestId":"<불투명 ID>","rebind"?:bool}` | 소유자 로그인 세션 시작(중복 `requestId`는 기존 시도 반환, `deduplicated: true`) |
      | `{"action":"status","attemptId":"<불투명 ID>"}` | 서버 메모리의 진행 상태 조회(CLI 재실행 `0`건, 권장 폴링 간격 `1,000`–`2,000`ms) |
      | `{"action":"cancel","attemptId":"<불투명 ID>"}` | 해당 로그인 시도 취소(직접 띄운 자식 프로세스 그룹만 종료, 자동 로그아웃 금지) |

    - **응답 필드 (`ProviderLoginSessionResponse`):** 필수 `attemptId`, `accountId`, `state`, `interaction`, `expiresAt`(RFC 3339, 기본 TTL `300`초), `verificationState`. 선택 `requestId`, `authGeneration`, `deviceUserCode`(공식 규약이 표시를 요구하는 일회용 사용자 기기 코드 한정), `deviceVerificationUrl`(제공자 서술자에 등록된 공식 `https://` 기기 인증 페이지 출처·경로 검증 통과분 한정, `DeviceCode`·`AwaitingUser` 상태의 소유 호출자에게만 노출), `authorizationUrl`(공식 `https://` 출처·경로·루프백 `redirect_uri` 검증 통과분 한정, `AwaitingUser` 상태의 소유 호출자에게만 노출), `reasonCode`, `message`, `deduplicated`, `recheckRequired`. `GET /api/provider-accounts` 응답은 인증된 호출자(`desktop_owner:*`, `ssh_attach:*`, 또는 계정 관리가 허용된 `mobile:standard`)에 대한 서버 계산 능력 `loginSessionSupported`(불리언)를 함께 반환한다. `hostKind == "cloud_vm"` 환경에서는 사용자 지정 `profileDir`이 `<data_dir>/profiles/` 밖을 가리키면 계정 생성 요청을 거절한다.
    - **상태 기계 및 불변식:** `starting -> awaiting_user -> verifying -> succeeded | failed | cancelled | expired`. `starting -> verifying`은 즉시 상태 확인으로 건너뛸 때만 허용한다. `starting`·`awaiting_user`·`verifying` 각 단계에서 `failed`·`cancelled`·`expired`로 조기 종결할 수 있다. `succeeded`는 `verificationState == "verified"`일 때만 허용하며 CLI 종료 코드 `0`만으로 `verified`·`succeeded`를 기록하지 않는다. 종결 상태(`succeeded`·`failed`·`cancelled`·`expired`)는 재개하지 않는다. `interaction` 닫힌 값은 `host_browser` | `host_terminal` | `device_code` | `copy_command`다.
    - **중복 방지 · 인증 세대 펜싱 · 취소/만료 재확인:** 모든 시도는 `(ownerSession, accountId, authGeneration)`에 묶인다. 같은 `requestId` 재요청은 CLI를 다시 띄우지 않고 기존 시도를 반환한다. `authGeneration`이 바뀐 뒤 도착한 지연 완료 응답은 폐기해 새 상태를 덮어쓰지 않는다. 취소·만료·서버 종료 시 직접 시작한 자식 프로세스 그룹만 회수하고 자동 로그아웃은 하지 않으며 `recheckRequired: true`를 반환해 다음 진입 때 재확인하게 한다.
    - **인증 URL · 출력 · 비밀 경계:** 공식 CLI가 직접 여는 브라우저를 우선 사용한다. 공식 구조화 인증 URL(`https://`)과 기기 인증 페이지 URL(`https://`)은 제공자별 출처·경로 allowlist(및 인증 URL의 루프백 `redirect_uri` 형식)를 검증한 뒤 호스트에서 열거나, 해당 로그인 시도를 시작한 본인 `ssh_attach:<session_id>` 소유자(`desktop_owner:`로 승격하지 않고 별도 신원 유지) 또는 `settings.mobile.allowAccountManagement == true`일 때의 본인 `mobile:standard:<session_id>` 기기에 한해 `(ownerSession, accountId, authGeneration)`에 묶인 `AwaitingUser` 상태 동안만 `authorizationUrl`·`deviceUserCode`·`deviceVerificationUrl`로 반환해 시스템 브라우저로 열게 한다(내장 WebView 금지, 타 세션 `ssh_attach:`·타 기기·`mobile:readonly`·일반 원격 브라우저 미노출; 기존 Android·iOS 앱 호환을 위해 `mobile:standard`는 제공자 기본 `login_args`를 유지하고 `ssh_attach:` 및 `cloud_vm` 호스트만 제공자의 원격 로그인 인자·방식을 사용한다). stdout/stderr는 ANSI 제거와 길이 상한 아래 버전별 허용 형식(동일 줄 및 안내 문구 다음 줄의 단독 기기 코드 포함)만 제한된 메모리에서 해석하고, 알 수 없는 출력·URL은 즉시 중지하고 공식 터미널을 안내한다. OAuth 인가 코드·토큰·쿠키는 Desk가 저장·로깅·응답에 포함하지 않는다. OAuth `state`는 별도 응답 필드로 노출하지 않고 소유 호출자의 `authorizationUrl` 안에만 포함하며, 로그와 DB에는 절대 저장하지 않는다. 단발 콜백 전달은 아래 Class B 루프백 중계 계약을 따른다. 로그·감사에는 제공자, 내부 계정 별칭, 기기 세션 ID, 결과 코드, 소요 시간만 남긴다.
    - **호출자 접근 제어 표 (로그인 세션 · 계정 관리 · 수동 전환):**

      | 호출자 | `login-command` (`{}`·`start`·`status`·`cancel`) | 계정 관리·개별 로그아웃 | 대화 수동 전환 | 인증 URL·기기 코드 미러링 |
      |---|---|---|---|---|
      | `local` 소유자 | 허용 | 허용 | 허용 | 호스트 전용 |
      | `ssh-attach` 소유자 | 허용(제공자 서술자의 원격 로그인 방식 사용, `desktop_owner:` 승격 금지) | 허용 | 허용 | 타 세션 미러링 금지(본인 `AwaitingUser` 시도의 `authorizationUrl`·`deviceUserCode`·`deviceVerificationUrl` 및 `state` 결속 콜백 중계만 허용, 내장 WebView 금지) |
      | `mobile:standard` | `allowAccountManagement == true`일 때 허용(기본 `false` → `403 forbidden`) | `allowAccountManagement == true`일 때 허용(기본 `false` → `403 forbidden`, `active-env` 항상 `403`) | 허용 프로젝트 + `allowConversationAccountSwitch == true` + 활성(개방 후 `verified`) 조건 충족 시 허용(`POST /api/sessions` 명시 `accountId` 포함) | `allowAccountManagement == true`일 때 본인 시도의 `authorizationUrl`·기기 코드·`127.0.0.1:<port>` 콜백 붙여넣기 중계만 허용(내장 WebView 금지, 비밀 로그 `0`건) |
      | `mobile:readonly` | auth 계층 `403 forbidden` | auth 계층 `403 forbidden` | auth 계층 `403 forbidden` | 금지 |
      | 일반 원격 브라우저 | `403 forbidden` | `403 forbidden` | 기존 인증 범위만 적용 | 금지 |

    - **전 제공자(현행·향후) 공통 N-계정 오류 코드 표:** `409 account_auto_switch_forbidden`, `409 account_switch_retry_transfer_forbidden`, `409 account_switch_new_session_required`, `409 account_selection_required`, `409 account_unavailable`, `409 account_identity_unverified`, `409 account_login_required`, `409 account_multi_login_unsupported`, `409 account_concurrent_unsupported`, `409 account_logout_unsupported`, `409 account_switch_blocked`(+ `blockReason`), `403 forbidden`, `403 owner_required`, `403 mobile_account_switch_forbidden`.
  - **호출자 권한 표 및 모바일 명시 허용 조건:**
    - **소유자 로컬 웹·Mac (`local`, `ssh-attach`):** 호스트 인증·계정 등록/수정/삭제/개별 로그아웃/영향 조회·프로젝트 기본 계정·대화 수동 선택을 수행한다.
    - **모바일 표준 (`mobile:standard`):** 허용 프로젝트(`allowed_project_ids`) 범위의 계정·사용량 조회를 허용한다. 대화 수동 계정 선택(`POST /api/sessions/:id/switch-account`)과 세션 생성 시 명시적 계정 선택(`POST /api/sessions`에 `accountId` 지정)은 다음 조건을 모두 충족할 때만 허용한다: ① (`switch-account`·프로젝트 제한 세션) 대상 대화의 프로젝트가 토큰 `allowed_project_ids` 안(`allowed_project_ids` 비어 있지 않음), ② 소유자 설정 `settings.mobile.allowConversationAccountSwitch == true`(기본 `false`, 소유자 전용 쓰기 `403 owner_required`), ③ 대상 `accountId`가 호스트에 등록된 같은 프로바이더의 활성 계정(`providers.multi_account_login == available` 전환 뒤에는 `verificationState == "verified"` 추가 요구, 로그인·프로브 유발 0건), ④ 전환 차단 조건(`turn_running` 등) 없음. 조건 ①·② 미충족 시 `403 mobile_account_switch_forbidden`(부작용 `0`건)으로 거절한다.
    - **모바일 계정 관리 옵트인 (`settings.mobile.allowAccountManagement`, `M-ACC-02`, 소유자 승인 개정):** 기본값 `false`이며 소유자만 변경할 수 있다(모바일 토큰으로 변경 시 `403 owner_required`). `false`인 동안에는 `/api/provider-accounts*` 쓰기·`login-command`·`login-sessions/:id/callback`·`probe`·`probe-all`·`logout`·`impact`를 auth 계층(`is_cds_denied_path`)에서 `403 forbidden`으로 차단한다. 소유자가 `true`로 켠 경우에만 `mobile:standard`가 구독 계정(`authMode == "subscription_cli"`) 관리(`POST/PATCH/DELETE /api/provider-accounts*`, `reorder`, `probe`, `probe-all`, `logout`, `impact`, `login-command`)와 시스템 브라우저 + `127.0.0.1:<port>` 콜백 URL/코드 붙여넣기 중계(`POST /api/provider-accounts/login-sessions/:id/callback`, 내장 WebView 금지)를 호출할 수 있다. 로그인 세션·`deviceUserCode`·`authorizationUrl`·상태·취소·콜백 중계는 시작한 기기의 `mobile:standard:<session_id>`에 결속되어 타 기기가 가로채거나 재사용할 수 없다. `GET /api/provider-accounts/active-env`, `authMode != "subscription_cli"` 또는 `apiKey`/`vaultSecretRef`를 참조·변경하는 요청(`403 owner_required`), 직접 API 계정 변경, `/api/providers/*/update*`, 프로젝트 기본 계정 변경(`PATCH /api/projects/:id` `defaultAccounts`), `settings.mobile.*` 변경은 계속 차단된다.
    - **루프백 OAuth 콜백 중계 계약 (`POST /api/provider-accounts/login-sessions/:id/callback`, Class B 보완, `AFDESK_B_OFF=1` 시 `503 feature_disabled`):** 본문은 `{"callbackUrl": string}` 또는 `{"code": string, "state"?: string}` 또는 `{"query": string}`(서로 배타적, 알 수 없는 키 거절)을 받는다. 허용 호출자는 본인 시도를 소유한 `desktop_owner:*`, `ssh_attach:<session_id>`, 또는 `settings.mobile.allowAccountManagement == true`인 `mobile:standard:<session_id>`로 한정한다(타 세션·`mobile:readonly` 차단). 서버는 요청을 보낸 호출자가 소유한 `AwaitingUser` 상태의 로그인 세션 `:id`에서 제공자 서술자의 공식 `https://` OAuth 출처·경로가 검증된 `redirect_uri`/`callback_url`로 확정된 서버 할당 루프백 포트·비루트 경로(`assigned_loopback_port`, `assigned_loopback_path != "/"`)와 DB 계정 활성·인증 세대를 재검증하고(DB 조회 실패 시 fail-closed 거절, 소켓 전달 직전 `AwaitingUser` 재확인, 시도당 단일 비행), 파싱된 공식 `authorizationUrl`에 `state` 파라미터가 있으면(RFC 9700) 중계된 콜백(`callbackUrl` 쿼리·`query`·`code`+`state`)에도 정확히 일치하는 단일 `state`가 필수다(누락·중복·불일치 시 `400 invalid_callback_input`으로 fail-closed 거절하며 예상값과 수신값을 오류·로그·DB에 남기지 않는다). `callbackUrl` 원문 경로에서 정규화 전 `..`·`%2e`·역슬래시·`//`·제어 문자·`userinfo`·프래그먼트 부재 및 호스트(`127.0.0.1`/`localhost`)·포트·비루트 경로 정확 일치를 확인한다. 검증 후에는 반드시 서버가 조립한 `http://127.0.0.1:<assigned_port><검증된 경로·쿼리>`로 직접 TCP/HTTP 연결(DNS·프록시 없음)해 전달한다. 외부·임의 리다이렉트는 절대 추적하지 않고 즉시 `502 callback_relay_failed`로 거절한다. 단, 콜백 응답이 `301`/`302`/`303`/`307`/`308`이고 `Location`이 절대 루프백 URL `http://127.0.0.1|localhost|[::1]:<assigned_port>/success`(상대 경로 거부, 정규화 전 원문 경로 `/success` 정확 일치)인 경우에 한해 `Location`과 쿼리를 로그·DB·응답 어디에도 남기지 않고 내부에서 단 1회 `GET /success` 완료 핑을 보낸 뒤 `outcome: "relayed"`로 수락 완료(재전송 차단)한다. 콜백이 `2xx`를 반환하면 오류 페이지 가능성을 고려해 `outcome: "forwarded"`로 돌려주고 재전송 차단 없이 실제 CLI 종료 및 `verify_after_exit` 검증으로 최종 성패를 판정한다. 붙여넣은 URL, `authorizationUrl`, `Location`, `id_token`, `code`, `state`, 쿼리 파라미터, 상위 응답 본문은 로그·DB·오류 응답 어디에도 남기지 않는다. **Unship 조건:** 모든 지원 프로바이더가 콜백 URL 붙여넣기 중계 없이 공식 무중계 인증만으로 모바일과 원격 데스크톱(`ssh-attach`) 로그인을 완료할 수 있을 때 `mobile_oauth_callback_relay.rs`와 해당 라우트 분기를 제거한다.
    - **모바일 읽기 전용 (`mobile:readonly`):** 허용 범위의 계정·사용량 조회만 허용하며 `settings.mobile.allowAccountManagement`나 `settings.mobile.allowConversationAccountSwitch`가 `true`여도 대화 수동 계정 전환·계정 관리·로그인·콜백 중계·영향 조회를 포함한 모든 민감·쓰기 요청은 auth 계층에서 `403 forbidden`으로 차단한다.
  - **요청·응답·오류 예시 (비밀값 0건):**
    - 프로젝트 기본 계정 지정: `PATCH /api/projects/:id` 본문 `{"defaultAccounts":{"codex":"acc-work"}}` → `200 {"id":"proj-1","defaultAccounts":{"codex":"acc-work"}}` (비소유자 `403 {"error":{"code":"owner_required","message":"..."}}`).
    - 대화 수동 계정 전환(`providers.multi_account_login == available`): `POST /api/sessions/:id/switch-account` 본문 `{"accountId":"acc-personal","expectedVersion":4,"startNewSession":true}` → `200 {"session":{"id":"sess-new","accountId":"acc-personal",…},"switchedFromAccountId":"acc-work","accountId":"acc-personal","autoSwitchOnLimit":false,"turn":null,"preservedSourceSessionId":"sess-old"}` (승인 대기 중 `409 {"error":{"code":"account_switch_blocked","message":"...","blockReason":"approval_pending"}}`, 구형 자동 전환 요청 `409 {"error":{"code":"account_auto_switch_forbidden","message":"..."}}`).
  - **감사 기록 최소 범위:** 계정 등록·검증 전이·프로젝트 기본값 변경·수동 전환·거절·개별 로그아웃·앱/기기 연결 해제 시 비밀·이메일·대화 원문 없이 `{auditId, at, actorKind, deviceId?, provider, accountId?, projectId?, sessionId?, action, outcome, reasonCode?, authGeneration?}`만 기록한다.
  - **재시작 복구:** 계정 등록·프로젝트 기본 계정·대화 확정 계정·사용량 원장은 `<home>/agentflow.db`에 영속화한다. 서버 재기동 시 진행 중이던 전환 잠금은 모두 해제되고, `providers.multi_account_login`이 `available`인 환경에서는 구독 계정별 신원을 재검증(`unverified` → 공식 상태 조회)해 확인되기 전까지 다중 계정 실행에 쓰지 않는다.
- **계정 선택 · 한도 거절 · 기본값 이전 공통 검증 표 (허용 경로 및 반례, `#1982`).** 서버(`#1983`·`#1985`–`#1987`)와 클라이언트(`#1989`) 시험은 아래 표의 입력과 기대 결과를 동일하게 사용한다.

  | 구분 | 시나리오 (입력) | 기대 결과 (HTTP / 상태 / 부작용) |
  |---|---|---|
  | 허용 | `providers.multi_account_login == disabled`에서 기존 단일 로그인 또는 구 `B9` 등록 계정으로 일반 실행 | 신원 관문 미적용으로 기존 수동 경로 정상 실행(단, 자동 전환은 항상 `0`회) |
  | 허용 | `providers.multi_account_login == available`, 단일 호스트 로그인 또는 활성 계정 1개에서 새 대화 시작(`accountId` 생략) | 기존 단일 계정으로 1회 실행(하위 호환 유지) |
  | 허용 | 복수 검증 완료(`verified`) 계정 A·B 중 새 대화에 `accountId: B` 명시 | B로 대화 확정·1회 실행, A의 캐시·사용량·대화 무영향 |
  | 허용 | 복수 검증 완료 계정 A·B, 새 대화 `accountId` 생략, 프로젝트 기본값 A | 프로젝트 기본값 A로 대화 확정·1회 실행 |
  | 허용 | 유휴 대화에서 소유자가 `accountId: B` 수동 전환 요청(또는 `autoSwitchOnLimit: false` 동반, 표지 `available`) | 새 대화로 B 확정(`session.id` 갱신, `autoSwitchOnLimit: false`, `turn: null`, `preservedSourceSessionId` 반환), 기존 대화·초안·기록 보존, 모델·권한 재검증 |
  | 허용 | `mobile:standard`가 `allowed_project_ids` 안 프로젝트·`settings.mobile.allowConversationAccountSwitch == true`·검증 완료 계정 B로 수동 전환 | 새 대화로 B 확정, 호스트 로그인·프로브 `0`건 |
  | 허용 | 프로젝트 A(계정 A)·프로젝트 B(계정 B) 동시 실행 후 역순 완료(`concurrentMultiAccount: true`) | 각 계정 환경·사용량·대화·승인 귀속 혼입 `0`건 |
  | 허용 | B 실행 중 유휴 계정 A 개별 로그아웃(`individualLogout: true`) 또는 앱 연결 해제(`GET /impact` 선행) | A만 해제·프로젝트 기본값 `null`·캐시 무효화, B 실행·대화·A 과거 사용량 보존 |
  | 반례 | 구형 설정 `autoSwitchOnLimit: true`(전역·제공자별·복원본) 상태에서 한도 도달 또는 인증 실패 | 요청 즉시 중단, 대체 CLI 실행 `0`건, 다른 계정 원문 전달 `0`건, API 과금 전환 `0`건 |
  | 반례 | 구형 클라이언트가 `POST /api/sessions/:id/switch-account`에 `autoSwitchOnLimit: true`·`accountId` 생략·`backupAccountIds` 전송, `retryPrompt`/`lastPrompt` 전송, 또는(`available`) `startNewSession: false` 전송 | `409 account_auto_switch_forbidden` / `409 account_switch_retry_transfer_forbidden` / `409 account_switch_new_session_required`, 실행·설정 승격 `0`건 |
  | 반례 | `providers.multi_account_login == available`, 복수 계정 환경에서 프로젝트 기본값 없음 + `accountId` 생략 vs 명시 지정 계정이 삭제·비활성 | 미지정 복수 계정 → `409 account_selection_required`(순서 2b), 삭제·비활성 지정 계정 → `409 account_unavailable`(순서 6); 자동 대체 `0`건 |
  | 반례 | 신원 불명(`unverified`)·외부 로그인 변경·OS 저장소 공유(`unsupported`) 계정으로 실행·전환 시도 | `409 account_identity_unverified` 또는 `409 account_multi_login_unsupported`, 입력 보존, CLI 호출 `0`건 |
  | 반례 | 실행 중 턴, 도구 승인 대기(`approval_pending`), CLI 갱신 중, 동시 두 전환 요청 경합, 또는 실행 중 계정 앱 연결 해제 | `409 account_switch_blocked` + `blockReason`; 동시 두 전환은 1건만 확정 + 나머지 `409 account_switch_blocked`(`switch_conflict`) |
  | 반례 | 공식 개별 로그아웃 미지원(`individualLogout: false`) 제공자에 개별 로그아웃 요청 | `409 account_logout_unsupported`, 전체 로그아웃 대체 실행 `0`건 |
  | 반례 | `allowAccountManagement == false` 상태에서 `mobile:standard`가 호스트 로그인·계정 변경·개별 로그아웃 요청(`403 forbidden`), 프로젝트 기본값·모바일 허용 설정·`api_key`/비밀 계정 변경(`403 owner_required`), `allowConversationAccountSwitch == false` 상태에서 대화 전환·`POST /api/sessions` 명시 `accountId`·`PATCH /api/sessions/:id` 계정 변경(`403 mobile_account_switch_forbidden`), 타 기기의 로그인 세션 접근(`403 forbidden`), 또는 연결 해제된 기기 토큰 사용(`401 unauthorized`) | 호스트 로그인·프로필·비밀·설정 변경 `0`건 |
  | 반례 | 합성 비구독 제공자(API 전용·로컬 모델·미지원 신규 CLI) 등록 및 오류 처리 | 미지원 로그인·한도 버튼 미노출, 서비스명 분기 없이 능력 표 기반 공통 응답·거절 |
- **모델별 사용 한도 선택적 강등 및 요청/관측 모델 보존 (G4 1단계, `#428`).** 같은 계정 안의 모델 강등(`settings.providers.accountFailover.<provider>.autoDowngradeModelOnLimit`, 기본값 `false` Class A 영구 OFF; 허용 목록 `fallbackModels`, 기본 `[]`, 최대 `8`개 공백·제어문자 없는 비어 있지 않은 모델 식별자; 원래 1단계 범위 `session_runner.rs` 전용)은 `#649`(§30.4)에서 "대체 금지"와 맞추어 `false`로 고정했고 `#1982`로 `autoSwitchOnLimit` 구독 계정 자동 전환도 전면 금지한다. 이에 따라 `provider.failover` 이벤트는 신규 발행을 중단하되 과거 기록 재생·스키마 호환은 유지하며, 요청/관측 모델 분리 기록 규칙(`provider.model_telemetry`·`provider.limit_reached`에 `modelRequested`와 CLI가 실제로 보고한 `modelObserved`, 미관측 시 `null` 유지 및 요청·실행 모델 위조 금지)은 그대로 유지한다.
- **스킬 전달 기록 (#4781).** `provider.model_telemetry`의 선택 필드 `skillObservation`(schema 1)은 같은 턴의 `attempts`에 시도 순서·사유·결과, 재개·압축, 프롬프트 전송·잘림, 전달 방식과 확인된 목록·본문·참고 파일 응답을 구분해 담는다. 실제 호출 전 시작 실패·취소 시에도 해당 이벤트에 실패 또는 취소를 기록하고 실행·관측 모델을 채우지 않는다. 취소 전 이루어진 전송은 유지한다. 준비만 하고 실행하지 않은 재시도는 직전 실행의 결과를 덮지 않는다. 목록 조회만으로 본문 전달로 보지 않는다. 인라인 전송은 모델의 열람 확인이 아니며, 잘림은 프롬프트 단위로 명시한다. 읽음을 입증할 수 없을 때는 `workerReadConfirmed: false`, `workerReadStatus: "unobservable"`로 기록한다. 관측 필드에는 본문·원문 경로·인증 정보·모델의 내부 추론을 넣지 않는다. `#4900`이 추가한 카탈로그 요약의 출처·버전·바이트·해시·승인 버전(`approvalVersion`)은 허용된 전달(`Allowed`의 `Read`/`Delivered` 및 `body_status == delivered`/`reference_status == delivered`)에서만 남긴다. 오프라인 평가 도구(`#4901`, `skill_eval/ablation.rs`)의 결과는 런타임 스킬 근거로 섞지 않는다. PM 작업별 조회 투영은 §54.8을 따른다.
- **`provider.model_telemetry` 선택적 지연 측정 필드 (D18 P2).** 기존 필드를 바꾸지 않고 선택적으로 `invocationId`(문자열), `parentInvocationId`(문자열, 없을 때 생략), `latency` 객체를 추가할 수 있다. `latency`는 `totalMs`(필수 정수)와 선택적 `queueWaitMs`(대기열 진입 `turns.started_at`부터 시작까지, 음수면 `0`으로 고정)·`workspaceWaitMs`·`promptAssemblyMs`·`spawnMs`·`firstOutputMs`(첫 출력 신호 즉시 기록)·`executionMs`(재시도·전환·강등 포함, 사후 체크포인트 이전 경계)로 구성하며, 값이 없는 필드는 생략한다.
- **실행 방식 (`agy`).** `agy` 실행 파일은 수정하지 않고 공식 인터페이스로만 부른다. `agy`의 로그인 파일, 키체인 항목, 토큰을 읽거나 옮기거나 복사하지 않는다. `agy`를 도구 없는 모델로 부려 응답 글을 다음 실행으로 해석하는 경로를 두지 않는다. 예외로 화면에 보일 짧은 글(대화 제목, 알림 요약, 개인 초안)만 도구 없이 한 번 물어 받을 수 있고, 그 글은 다음 실행·위임·봇을 정하거나 다음 턴의 지시문에 들어가지 않는다(`ADR-0028` §2.7, `#4943`). `claude`, `codex`의 응답 태그 경로(`BotRouting::ResponseTags`, ADR-0011)는 이 항목의 대상이 아니다.
- **범위.** 이 절은 Desk가 띄우는 프로바이더 턴(세션, 봇, 룸, 워크플로, 루틴, 자동화, 예약, 재시도) 전부에 적용한다. `af` 코딩 워커와 리뷰어의 실행과 호출자 규칙(§3.4, §5.3) 및 같은 프로바이더 복수 계정의 단일 독립 리뷰어 계산(§15.2)은 이 절로 바뀌지 않는다. 소유자 전용, 공유 기능의 범위, 구독 자동 전환 전면 금지와 신원·격리 경계는 `agy`만이 아니라 `authMode: "host_cli_login"`(DB `subscription_cli`)으로 도는 구독 프로바이더 전부에 적용하며, API 키·직접 API(§26.6)·로컬 모델에 구독 정책을 임의로 확장하지 않는다. 실행 방식(`agy acp` 단일 경로, 응답 태그 금지)은 `agy`에만 적용한다(사람 결정 5, 설계 노트 §8의 T3). 이 절의 불변식(소유자 전용, 구독 계정 자동 전환·순환 전면 금지 및 구형 opt-in 무효화, 신원·격리 검증, 자격 증명·CLI 파일 비접근, 기기 권한 차단, `af` 제외)은 영구 코어(Class A)이며, 2026-12-06 `s26-7-amendment`에서 도입했던 Class B `B9` 자동 백업 순환 하네스는 `ADR-0028` §4의 약관·정책 차단 조건에 따라 `#1982`에서 폐기(Unship)한다.
- **Supervised 세션 도구 단위 실시간 승인 (G1, `#427`).** Desk `Supervised` 세션은 Claude(`--input-format stream-json --permission-prompt-tool stdio`, `--settings`의 `permissions.ask`와 기존 `permissions.deny` 병행)와 `agy` ACP(`session/request_permission`, `allow_once`만 허용·`allow_always` 금지) 모두에서 실시간 사람 승인 관문을 거치며 다음 Class A 영구 불변식을 지킨다: (1) **기본 거절(W6):** 브로커 부재·입력 오류·DB 오류·무응답 기한 만료(`status = "expired"`, `decision = "deny"`)·턴 중단 시 항상 거절(fail-closed)하며 기본값을 허용으로 두지 않는다. (2) **하드 deny 우선(`deny -> ask -> allow`):** 민감 자격·시스템 경로(`~/.ssh`, `~/.aws`, `.credentials.json`, `/etc/*` 등)·상위 경로 탈출(`..`)·심볼릭 링크 탈출은 승인 카드를 띄우기 전에 즉시 거절한다. (3) **`action_hash` 단일 사용 CAS:** 각 요청은 `(sessionId, turnId, provider, requestId, toolName, canonical(toolInput))`의 64자 SHA-256 `action_hash`로 `session_tool_approvals` 표(§9 금지 이름 0건)에 묶이며, 결정(`POST /api/sessions/:id/tool-approvals/:approvalId/decision`)과 실행 직전 소비(`status = "consumed"`, `consumed_at`) 모두 `IMMEDIATE` 트랜잭션 단일 사용 CAS로 검증해 변조(`409 approval_action_hash_mismatch`)와 재사용(`409 approval_already_decided`·소비 실패)을 차단한다. (4) **모바일 위험도 필터(W11)와 이벤트:** `mobile:readonly`는 조회만 가능하고 결정을 내릴 수 없으며(`403`), `mobile:standard`는 모든 위험도를 거절할 수 있으나 승인은 `low`·`medium`까지만 허용한다(`high`·`critical` 승인 시 `403 mobile_tool_risk_blocked`, 로컬 `desktop_owner`·`ssh_attach` 승인 필요). 요청·확정 시 `session.tool_approval.requested`와 `session.tool_approval.resolved` 이벤트를 발행한다. `codex`는 단발 `codex exec --json` 경로를 쓰므로 `claude`·`agy`와 같은 실시간 사람 승인 질문 경로가 없으며, 대화형 `supervised` 세션은 §30.5에 따라 읽기 전용 샌드박스·`approval_policy="never"`·변경형 외부 MCP 제외로 실행한다(`#676`).

- **Grok 대화 연결 (`#4946`).** Grok 턴은 `grok agent --no-leader stdio`(ACP)로 실행한다. 프로세스는 턴마다 새로 띄운다.
  - **권한.** 실행 인자로 `--permission-mode default`를 항상 넘긴다. 다른 권한 방식과 상시 허용 인자는 쓰지 않는다. CLI가 보내는 권한 상태 통지는 판단에 쓰지 않는다. 승인 답은 `FullBypass`에서도 `allow_once`만 고른다. `allow_always`는 CLI가 프로젝트 권한 파일에 저장하므로 고르지 않는다. 요청에 `allow_once`가 없으면 거절한다.
  - **사용자 설정의 상시 허용.** `--permission-mode default`만으로는 `~/.claude/settings.json`과 Grok `config.toml`의 `allow`·`bypassPermissions`가 꺼지지 않는다. CLI가 묻지 않고 실행한다. 그래서 서버는 데이터 폴더의 `grok-ask-first/`에 플러그인을 두고 `session/new`와 `session/resume`의 `_meta.pluginDirs`로 넘긴다. 그 안의 `PreToolUse` 훅이 셸·출력 감시(`monitor`, 셸 명령을 돌리는 옛 도구)·편집·쓰기·삭제·웹 가져오기·팀원 시작·MCP마다 `ask`로 답한다. CLI는 `ask`를 상시 허용, 저장된 허용, 안전한 명령 판정보다 앞세운다. 다만 작업 폴더에서 실행하는 단순 읽기 명령(`ls`·`pwd`·`cat`·`head`·`tail`·`wc`·`grep`·`git status`·`git diff`·`git log`·`git show`)에는 `defer`로 답해 CLI의 안전한 명령 판정에 맡긴다. 인자는 폴더 안 상대 경로와 짧은 옵션, 정해 둔 긴 옵션 6개만 된다. 명령 연결·치환·출력 돌리기·절대 경로·`..`·점으로 시작하는 이름이 있으면 `ask`다. 훅이 실패하거나 30초를 넘기면 CLI가 그 도구를 거절한다. 사용자의 설정 파일은 고치지 않는다.
    - 훅은 대화를 만들 때만 붙는다. 대화를 연 뒤 `_x.ai/hooks/list`로 우리 훅이 켜졌는지 확인한다. 이어 하려는 대화에 없으면 `session_not_found`로 알리고 기존 재시드 규칙을 따른다. 새 대화에 없으면(옛 CLI, 플러그인 훅을 막는 조직 정책) 시작하지 않고 실패로 알린다. `FullBypass`는 훅을 넘기되 확인하지 않는다.
    - 읽기·찾기·목록 도구와 웹 검색은 CLI 기본값을 따른다. 신뢰하지 않은 폴더의 프로젝트 `allow`는 CLI가 읽지 않는다.
    - 사용자의 전역 Grok 훅은 그대로 실행된다.
    - MCP 서버: `GROK_CLAUDE_MCPS_ENABLED=false`는 Claude 설정에, `GROK_CURSOR_MCPS_ENABLED=false`는 Cursor 설정에 적힌 서버만 끈다. 프로젝트의 `.mcp.json`과 Grok `config.toml`에 적힌 서버는 끄지 않는다. 프로젝트에 적힌 서버는 사용자가 그 폴더를 신뢰한 뒤에만 CLI가 켠다. 켜진 서버의 도구는 위 훅의 `mcp__.*`가 호출마다 `ask`로 답한다.
  - **샌드박스.** 일반 세션에서는 쓰기를 작업 폴더, 그 저장소의 `.git`, 임시 폴더, Grok 홈으로 제한한다. `BotWorkspaceWrite` 봇 턴은 `.git`·`.agent-flow` 쓰기를 차단하고(저장소 `.git` 디렉터리를 쓰기 허용 목록에서 제외), `cwd`가 `BotWorkspaceWrite` 경계로 검증되지 않거나 `grok-ask-first` 승인 질문 훅·macOS `sandbox-exec` 래핑을 적용할 수 없으면 프로세스를 띄우지 않고 `capability_unavailable`로 거절한다(`#5020`). macOS `BotWorkspaceWrite`의 `sandbox-exec` 프로필은 `cwd`와 임시 쓰기 경로(`/tmp`·`/var/tmp`·`TMPDIR` 등) 아래 모든 깊이의 `.git`·`.agent-flow`(대소문자 무시) 쓰기를 차단하며, `cwd`의 엄격 경로 확인 실패나 SBPL로 안전하게 표현할 수 없는 문자(`"`, `\0`, `\n`, `\r`)도 실행 전 거절한다. `GrokAdapter::launch`는 `cwd`가 있을 때 `Edit`·`Write`·`Delete`의 `.git`·`.agent-flow` `--deny` 규칙도 함께 붙인다. 리눅스는 CLI에 `--sandbox workspace`를 넘긴다. macOS는 서버가 로그인 폴더를 막으려고 이미 `sandbox-exec`로 감싸고, 그 안에서는 CLI가 자기 샌드박스를 켜지 못해 시작을 거절한다. 그래서 macOS는 서버의 `sandbox-exec` 프로필이 같은 쓰기 범위를 막고, 감싼 실행에만 `--sandbox off`를 넘긴다. 감싸지 않은 실행에는 `off`를 넘기지 않는다.
  - **승인 질문.** 대화형 `Supervised`는 CLI가 묻는 요청을 모두 사람에게 보여 준다. `WorkspaceAutoEdit`는 하드 거절에 걸리지 않고 `BotWorkspaceWrite`의 편집 판정도 통과한 `edit` 요청에 서버가 `allow_once`로 답하고, 나머지는 사람에게 보여 준다. 팀원 시작 요청은 도구 입력이 비어 있어, `_meta.subagentInput`의 지시문을 카드의 입력으로 보여 준다. 다른 계정의 로그인 폴더를 가리키는 요청은 `FullBypass`에서도 거절한다. 일반 읽기 전용 턴(`ReadOnlyExplorer`/`ReadOnly`)의 웹 검색·가져오기는 허용하고(`#5015`), `NoTools`·`UnattendedReject`의 웹 요청만 거절한다. 위 `#427`의 불변식 (1)–(4)를 그대로 따른다. 승인 질문을 거절하는 비-읽기 전용 실행(`WriteWorker`)은 셸·편집·MCP·웹 가져오기를 거부 규칙으로 막고, 일반 읽기 전용 실행(`ReadOnlyExplorer`/`ReadOnly`)은 셸·편집·MCP(`--deny Bash|Edit|MCPTool`)만 거부해 웹 검색·가져오기는 막지 않는다(`#5015`). 다만 Grok CLI 기본값은 `features.web_fetch = false`다. `NoTools`와 `UnattendedReject`는 `--deny '*'`와 `--disable-web-search`로 모든 도구를 막는다(`#4998`, `#5015`). 거부 규칙을 쓰는 실행은 `--no-subagents`와 `GROK_WORKFLOWS=0`을 함께 넘긴다. 앞의 것만으로는 CLI의 스크립트 도구가 하위 에이전트를 띄울 수 있다. `text_only_one_shot`(`#4943`)은 `ToolProfile::NoTools`와 `TurnPermissionPolicy::UnattendedReject`로 실행하고 `mcpServers: []`, 모든 권한 요청 거절, `session/resume` 거절을 지킨다.
  - **동시 승인.** 답을 기다리는 동안에도 ACP 줄을 계속 읽는다. 답은 사람이 정한 순서대로 요청 `id`에 맞춰 보낸다. 동시에 기다리는 승인은 최대 32개이고, 넘으면 거절한다. 기다리는 승인이 있으면 무출력 제한을 적용하지 않는다. 이미 쓴 승인은 전송이 실패해도 되살리지 않는다. 승인을 기다리는 채로 턴이 끝나면 남은 승인을 만료한다.
  - **요청한 세션.** 대표 세션과 시작 알림으로 확인한 팀원 세션의 승인 요청만 받는다. 다른 세션의 요청은 거절하고 거절 표시에 적는다.
  - **거절 표시.** CLI는 거절을 받으면 턴을 `cancelled`로 끝낸다. 사람이 거절한 턴에 답이 있으면 그 답과 거절한 도구를 답변에 적는다. 답이 없으면 `tool_denied`로 실패 처리하고 `명령이 거절되어 멈췄어요.`와 도구 이름을 적는다(§33.3). 서버 규칙이 거절한 턴이 `cancelled`로 끝나거나 답이 없으면 `tool_denied`로 실패 처리하고 도구 이름을 적는다. 답이 있으면 답 아래에 실행하지 않은 도구를 적는다. 단, `UnattendedReject` 짧은 글 호출은 답변 글이 있어도 도구가 거절되면 오염을 막기 위해 `tool_denied`로 실패한다. CLI의 거부 규칙이 막은 도구는 실패한 도구 항목으로 보인다.
  - **끝 판정.** `end_turn`만 성공이다. `max_tokens`, `max_turn_requests`, `refusal`, 알 수 없는 사유, 응답 전 종료는 실패다. HTTP 429는 글에 한도 소진이 적혀 있을 때만 `usage_limit_reached`이고, 아니면 요청이 몰린 `overloaded`다.
  - **팀원.** 팀원 시작과 끝을 `subagent` 항목으로 보낸다. 시작 알림의 부모가 대표이거나 확인한 팀원일 때만 추적한다. 팀원 세션의 `session/update`는 대표의 답이나 사용자 지시로 읽지 않는다. 팀원의 파일 변경도 턴의 파일 기록에 넣는다. 백그라운드 셸은 기다리지 않는다. 연결을 닫으면 CLI가 셸을 끝낸다.
  - **언제 닫나.** 팀원을 띄운 턴은 첫 답이 `end_turn`으로 끝나도 닫지 않는다. 팀원이 끝나면 대표가 후속 답을 스스로 시작한다. 일하는 팀원, 도는 답, 대표가 시작해 아직 도는 도구, 기다리는 승인이 모두 없고 3초 안에 새 답이 시작하지 않으면 닫는다. 3초는 새 답이나 팀원이 시작할 때만 없애고, 다른 신호로는 늘리지 않는다. 이미 끝난 답의 늦은 신호는 세지 않는다. 첫 답의 응답에 `promptId`가 없어도 그사이 시작한 후속 답을 끝난 것으로 보지 않는다. 답의 시작은 `_x.ai/queue/changed`의 `runningPromptId`나 `session/update`의 `params._meta.promptId`이고, 끝은 `turn_completed`의 `update.prompt_id`다. 후속 답의 시작이 그 팀원의 `subagent_finished`보다 먼저 올 수 있다. 후속 답 하나가 팀원 여럿의 완료를 함께 담을 수 있어 팀원 수만큼 답을 기다리지 않는다. 이어 하면 옛 팀원의 신호가 다시 오므로, 이번 말을 보낸 뒤 시작한 팀원만 센다. 후속 답은 첫 답 뒤에 붙인다. 마지막 후속 답이 `end_turn`이 아니면 그 이유로 끝 판정을 한다. 결과가 빠진 턴을 알리고 완료로 세지 않는 규칙은 §54.10이다.
  - **사용량.** 응답의 `_meta.usage`를 이번 턴 전체 값으로 쓴다. 팀원을 띄운 턴은 닫기 전에 `_x.ai/session/usage`로 다시 읽는다. `inputTokens`에는 캐시가 들어 있으므로 `cachedReadTokens`를 빼고 저장한다. `_meta.totalTokens`는 팀 사용량이 아니라 마지막 문맥 크기다. `usageIsIncomplete`가 있으면 부분값으로 보고, 이미 아는 더 큰 값을 덮지 않는다. 마지막에 쓴 값이 부분값일 때만 진단 기록에 남긴다. 모두 0이거나 값이 없으면 확인하지 못한 것으로 둔다.
  - **재개.** `session/resume`을 쓴다. 대화를 찾지 못하거나, 대화를 만든 샌드박스 값이 달라 CLI가 `sandbox_mismatch`로 거절하면 `session_not_found`로 알리고 기존 재시드 규칙을 따른다. 다른 프로세스가 대화를 쓰고 있으면 새 대화로 바꾸지 않고 실패로 알린다. 대표가 스스로 들어간 계획 모드는 대화에 저장되어 다음 턴의 편집을 모두 막는다. 그래서 연 대화의 `modes.currentModeId`가 `default`가 아니면 `session/set_mode`로 되돌린다.
  - **그림 첨부와 계획 모드 (`#5003`).** `GrokAdapter::DESCRIPTOR.capabilities.images`와 `plan_mode`를 켠다. 그림 첨부는 `initialize`가 `agentCapabilities.promptCapabilities.image == true`를 알릴 때 `agy_acp.rs` 공통 `build_acp_prompt_blocks` 경로로 표준 ACP `image` 블록을 보낸다. 허용 루트는 `data_dir/chat-attachments`와 서버가 `BotWorkspaceWrite` 봇·방 턴에 `StagedReadOnlyAttachments::stage_for_turn`으로 만든 해당 턴의 `root_dir` 목록(`extra_attachment_roots`)이며, 허용 루트가 비어 있으면 fail-closed로 거절한다. 파일 읽기는 `chat_attachments::read_verified_image_attachment`로 허용 루트 아래 모든 중간 조상 디렉터리와 파일의 심볼릭 링크·경계·단일 파일 크기 상한(8 MiB)·이미지 매직 바이트 형식을 검증하며, 번호 붙은 그림 검증 실패는 턴을 실패 처리하고 번호 없는 그림은 건너뛴다. `target_file` 필드는 파일 경로 키로만 다루며 그림으로 읽지 않는다. 계획 모드는 기존 `ReadOnly` 매핑과 `--deny Bash|Edit|MCPTool`, `--no-subagents`, `judge_permission` 거절로 쓰기·삭제·이동·셸·MCP를 막으며, `--disable-web-search` 없이 웹 검색·가져오기(`web`/`fetch`)를 허용한다(`#5015`, `NoTools`·`UnattendedReject`는 계속 웹 차단). 대화형 계획 승인 흐름(`승인`/`고쳐 달라고 하기`/`그만두기`·빈 계획 차단)은 교차 제공자 후속 이슈 `#5196`으로 분리한다. 이 경로는 영구 코어(Class A)이며 별도 Class B 보완을 추가하지 않는다.
  - **중단.** 순서는 대기 승인 모두 만료, `session/cancel`, 아직 답하지 않은 요청 `id`마다 `cancelled` 답 1회, 응답 대기(최대 2초), 열린 팀원 항목을 `cancelled`로 닫기, 표준 입력 닫기, 종료 대기(최대 2초), 남은 프로세스 회수다. 첫 응답이 끝난 뒤의 중단은 응답을 기다리지 않는다. 셸은 CLI와 다른 프로세스 그룹에서 돈다. 그래서 CLI를 띄운 직후와 그 뒤 5초마다, 그리고 표준 입력을 닫기 직전에 자식 그룹과 그 구성원(번호와 시작 시각)을 적어 둔다. CLI의 시작 시각은 띄운 직후에 적는다. CLI가 끝나면 적어 둔 그룹이 남았는지만 보고, 그 번호를 다시 쓰는 다른 프로세스의 자식은 적지 않는다. 남은 그룹은 한꺼번에 `TERM`으로 정리하고 2초 뒤 `KILL`을 보낸다. 신호 직전마다 구성원을 다시 읽어, 적어 둔 프로세스가 하나도 없는 그룹에는 보내지 않는다. 마지막으로 적은 뒤 시작했고 CLI가 갑자기 죽은 셸은 찾지 못한다. 회수가 끝난 뒤에 턴을 끝낸다.
- **대기 중인 도구 요청의 작업 위치.** 기존 도구 승인 목록을 조회할 권한이 있는 주체는 대기 중인 요청에서 `projectId`(턴을 시작할 때 등록부에서 확인한 공개 프로젝트 ID. 같은 턴 안의 별칭 변경과 등록부 제거는 다음 턴부터 반영한다)와 `executionCwd`(프로바이더를 시작한 작업 폴더, ACP는 세션에 전달한 작업 폴더)를 읽을 수 있다. 턴을 시작할 때 등록부가 없거나 공개 ID를 확인할 수 없으면 `projectId`를 생략한다. 승인 요청을 만들 때 등록부를 다시 읽지 않는다. 작업 폴더를 확인할 수 없으면 `executionCwd`를 생략한다. 처리가 끝난 요청, 결정 응답, 실시간 이벤트에는 두 값을 추가하지 않는다. 결정 입력과 `action_hash`는 바뀌지 않는다.

- **도구 승인의 기한과 닫힌 까닭 (#5056).** 승인 목록의 `expiresAt`은 그 요청에 답할 수 있는 마지막 시각이다. CLI가 더 짧게 기다리면 제공자 설명자의 기한으로 정한다. 화면은 이 값으로만 남은 시간을 보이고 제공자 이름으로 가르지 않는다. 답 없이 닫힌 요청은 `expired`이고, `decisionReason`은 CLI의 기한이 지나면 `provider_timeout`, 기한 전에 도구가 먼저 끝나면 `tool_ended`다. 모르는 까닭은 시간 초과로 보이지 않는다. CLI에 전하지 못한 승인도 `expired`로 닫는다.

- **도구 요청의 저장 글과 승인 화면 글 (#4951).** `session_tool_approvals`의 `tool_name`·`tool_input_json`과 `session.tool_approval.*`·`session.needs_input` 이벤트에는 대화의 도구 호출 기록과 같은 함수로 가린 글만 넣는다. 원문은 승인을 기다리는 동안 서버 메모리에만 두고, 로그·이벤트·오류 글에 남기지 않는다. 목록 조회는 대기 중인 요청이고 조회한 주체가 결정할 수 있을 때만(`desktop_owner`, `ssh_attach`, `mobile:standard`) `toolName`과 `toolInput`을 원문으로 돌려준다. 승인하는 글과 실행되는 글이 같아야 하기 때문이다. `mobile:readonly`, 처리가 끝난 요청, 결정 응답은 저장된 가린 글을 받는다. 서버가 다시 켜지면 원문은 없다. 하드 거절, 위험도, `action_hash`, CLI에 돌려주는 입력은 원문을 쓴다.

- **대기 중인 셸 요청의 안내 글 (#5057).** 기존 도구 승인 목록을 조회할 권한이 있는 주체는 대기 중인 요청에서 선택 값 `notice`(승인해도 명령이 실패할 수 있는 까닭을 적은 글)를 읽을 수 있다. 글은 제공자 설명자가 정하고, 지금은 `agy`의 `Supervised` 셸 요청(ACP `kind`가 `execute`)에만 있다. `notice`가 없으면 기존과 같다. 처리가 끝난 요청, 결정 응답, 실시간 이벤트에는 싣지 않는다. 승인 결정, 위험도, 결정 입력, `action_hash`에는 영향을 주지 않는다.
- **노트북 셀 요청의 지금 내용 (#5082).** 요청의 입력에 `notebook_path`가 있고 `edit_mode`가 `insert`가 아니면 서버가 그 파일에서 `cell_id`의 셀을 읽어 `targetCell`로 돌려준다. 도구와 제공자의 이름은 보지 않는다. 읽으면 `{status: "read", cellType, source}`이고, 못 읽으면 `{status: "unavailable", reason}`이며 `reason`은 `outside_workspace`, `file_unreadable`, `cell_not_found`, `cell_too_large` 가운데 하나다. 셀의 글이 256 KiB를 넘으면 잘라서 주지 않고 `cell_too_large`로 준다. `executionCwd` 밖의 파일과 경로 중간의 심볼릭 링크는 읽지 않는다. `targetCell`은 원문과 같은 조건(대기 중이고 결정할 수 있는 주체의 목록 조회)에만 넣고, 저장 글, 이벤트, 로그, 결정 응답에는 넣지 않는다. 허용한 뒤 실행 직전에 다시 읽어 카드에 보인 것과 다르면 `expired`(`target_changed`)로 닫고, 닫는 기록에 실패해도 실행하지 않는다. 웹은 셀을 못 읽으면 셀을 지우거나 비우는 요청의 허용을 막는다. 새 글로 바꾸는 `replace`는 쓸 글이 요청에 모두 있으므로 허용할 수 있고, 지금 글을 확인하지 못했다고 알린다. `action_hash`의 계산은 바뀌지 않는다.

- **요청의 종류와 그 턴의 요청 글 (#5045).** 대기 중인 요청의 목록 조회는 `toolKind`와 `requestText`를 함께 돌려준다. 읽는 권한은 `projectId`, `executionCwd`와 같다. `toolKind`는 `edit`, `delete`, `move`, `execute`, `read`, `search`, `fetch`, `think`, `other` 가운데 하나다. ACP는 요청의 `kind`를, Claude의 stdio 요청은 어댑터가 아는 도구의 종류를 쓰고, 나머지는 모두 `other`다. 화면은 도구나 제공자의 이름이 아니라 `toolKind`로 파일 변경을 알아본다. `other`이거나 값이 없으면 안전한 도구로 보지 않고, 모든 인수를 펼친 확인 창을 거쳐야 허용할 수 있다. 내용을 읽는 법을 모르는 파일 변경은 인수를 그대로 보여 준다. `requestText`는 그 턴의 첫 사용자 글이고 1,000자를 넘으면 잘라 `…`를 붙인다. 저장 글, 이벤트, 결정 응답에는 두 값을 넣지 않는다. 하드 거절, 위험도 분류 규칙, `action_hash`는 바뀌지 않는다.

### 26.8 근거 기반 결정 카드 (Evidence-Based Decision Cards)

에이전트(봇, 그룹 룸, 데스크 코어)가 사용자에게 선택지를 제시하는 결정 카드는 아래 구조를 싣는다.

그룹 룸에서 `claude`, `codex`, `agy`는 모두 `BotRouting::DeskMcpTools`를 사용한다. 봇은 `propose_next_actions`로 소유자가 확인할 카드를 제안하고, 룸 모드가 허용하는 인계·완료·소유자 질문은 `room_route`로 전달한다. 응답 본문의 `<action_proposal>`, `<handoff>`, `<room_control>`은 카드나 라우팅 결정을 만들지 않는다.

대상은 그룹 룸 `action_proposal` 카드와 GenUI 결정 도구(`ask_choice`, `ask_approval`, `ask_form`, `choice_list`)다.
`af` 코어의 사람 대기 질문(§19 `waiting.kind == "human"`)과 Web·모바일 렌더링은 대상이 아니다.

```json
{
  "options": [
    {
      "impact": [ { "text": "...", "evidence": [ { "kind": "file_line", "path": "...", "line": 1 } ] } ],
      "pros":   [ { "text": "...", "evidence": [ { "kind": "command_output", "command": "...", "output": "..." } ] } ],
      "cons":   [ { "text": "...", "evidence": [ { "kind": "measured_value", "metric": "...", "value": "..." } ] } ]
    }
  ],
  "recommendation": { "optionId": "...", "reason": "...", "evidence": [ { "kind": "link", "url": "https://..." } ] },
  "unverified": [ { "text": "...", "optionId": "...", "field": "pros", "origin": "host", "code": "no_evidence | invalid_evidence | option_mismatch | evidence_rejected | file_not_found | line_out_of_range | quote_not_found" } ],
  "unverifiedOverflow": 0,
  "triangulation": {
    "mode": "off | auto | manual",
    "independence": "cross_provider | same_provider",
    "votes": [ { "source": "proposer | provider:<id> | paraphrase", "optionId": "...", "reason": "...", "evidenceRefs": [] } ],
    "outcome": "agree | split | abstain",
    "evidenceCheck": { "verified": [], "failed": [] }
  }
}
```

1. 옵션은 영향 범위(`impact`), 장점(`pros`), 단점(`cons`)을 주장 목록으로 싣는다. 주장은 `{ text, evidence[] }`다.
2. 근거(`evidence`)의 `kind`는 `file_line`, `command_output`, `measured_value`, `link`, `conversation_ref` 다섯 중 하나다. `conversation_ref`는 `{ messageId?, quote, note? }`이며 11항에 따라 호스트가 원문과 대조한다.
3. 확인되지 않은 주장은 카드 수준 `unverified` 목록에 분리한다. 표시 이름은 `[미확인]`이다.
4. 카드 수준 추천은 `recommendation { optionId, reason, evidence[] }`다.
5. 추론 금지. 유효한 근거가 없는 주장(`impact`·`pros`·`cons`)은 호스트가 `unverified`로 옮긴다(Q7=(a)). 옮긴 항목은 `origin: "host"`와 선택적 `code`(`no_evidence`·`invalid_evidence`·`option_mismatch`·`evidence_rejected`·`file_not_found`·`line_out_of_range`·`quote_not_found`)를 싣고, `unverified`가 상한(24건)을 넘으면 초과 건수를 `unverifiedOverflow`(정수, 0이면 생략)에 기록한다. `origin`·`code`·`unverifiedOverflow`·`triangulation`은 호스트만 쓴다.
6. `optionId`가 옵션과 맞지 않거나 근거가 없는 추천은 호스트가 제거하고 그 사유를 `unverified`로 옮긴다. 호스트는 추천을 만들어 내지 않는다.
7. 룸 카드는 카드 수준 필드를 `evidenceJson`(DB 컬럼 `evidence_json`, JSON 문자열)에 싣고 `optionsJson`은 배열을 유지한다(Q1=S2). 카드 수준 근거가 없는 새 룸 카드에는 호스트가 `evidence_json`에 `"{}"`를 기록해 레거시 카드(`NULL`)와 구분한다(Q3=(b); 옵션 주장과 카드 수준 근거가 모두 비어 있는 `"{}"` 카드에는 렌더러가 `"근거 미제시"` 1행을 표시하고 `NULL`은 이전과 같이 렌더한다).
8. 선택 필드 `triangulation`(Class B, `ADR-0002` §2.3)은 호스트 교차 확인 결과를 담는다. 2차 판정 턴은 §26.7(소유자 전용, 자동 계정 전환 금지, `agy`는 도구 없는 텍스트 해석 금지)을 따른다. 2차 판정에는 제안자의 `recommendation`과 `field: "recommendation"` 미확인 항목을 넘기지 않고, `split` 시 3차 투표 없이 사용자에게 넘기며, `abstain`은 `"교차 확인 실패"`로 표시하고 합의로 세지 않는다. `evidenceCheck`는 등록 저장소 루트 안 `file_line`의 읽기 전용 확인만 수행하며 명령 실행·외부 URL 조회를 금지한다. UI는 `"확신"`·`"정답"`을 쓰지 않고 `"합의"`·`"갈림"`·`"교차 확인 실패"`와 독립성 표기(`same_provider`는 `"같은 프로바이더 확인"`)만 표시한다.
9. 에이전트 입력은 닫힌 스키마다(`additionalProperties: false`). 저장·전송 형태의 신규 필드는 모두 선택적이고 `#[serde(default)]`로 읽는다. 신규 필드가 없는 레거시 카드는 이전과 같이 저장되고 렌더된다.
10. 호스트는 세 결정 카드 경로(세션 인라인 `a2ui` 블록, 1:1 봇 GenUI, 룸 카드) 모두에서 정규화 직후 `file_line` 근거를 8항 교차 확인과 같은 루트(세션은 worktree 또는 등록 프로젝트 경로, 봇은 카드 `projectId` 저장소·묶인 프로젝트 폴더·격리 폴더 순, 룸은 카드 프로젝트 저장소·격리 폴더 순) 기준으로 8항과 같은 검사기로 실재 검증한다. 루트를 정하지 못하면 검사를 건너뛰지 않는다. 파일이 없거나 루트 밖이거나 금지 경로·크기 초과면 `file_not_found`, 줄이 범위를 넘으면 `line_out_of_range`로 근거를 버리고 5항 규칙대로 옮긴다. 세션 인라인 결정 블록은 턴 완료 시 정규화해 assistant 항목의 `genuiBlocks`에 저장하고, `choice_list`에는 고정 템플릿 A2UI v1.0 surface를 함께 싣는다. Desk(GPUI)와 웹은 그 surface를, Android·iOS는 정규화된 `block`을 렌더한다. 세부는 `design/SPEC/notes/decision-card-core-grounding-a2ui.md`(`dc3`)에 있다. `#1026`(AX0, §37)에 따라 기존·신규 A2UI 사용처 전체는 공식 A2UI Express(`<a2ui>…</a2ui>`) 원본을 `af-protocol` 신뢰 컴파일러·카탈로그 검증기로 컴파일한 표준 JSON(`version: "1.0"`)으로 통일하되, 이 항의 `file_line`·`conversation_ref`·`af_redact` 불변식과 기존 DB 저장 평면 JSON 레코드의 읽기 전용 재생 호환을 유지한다.

11. 호스트는 10항과 같은 세 경로(세션 인라인 `a2ui` 블록, 1:1 봇 GenUI, 룸 MCP `propose_next_actions`)에서 `conversation_ref` 근거의 `quote`를 그 대화에서 **사람이 직접 입력한** 저장 메시지와 대조한다. 대조 원문은 세션 `items`의 `user_message` 중 소유자 HTTP 입력 경로(메시지·steer·respond, 세션 생성 첫 턴, 사이드챗 첫 질문, 대기열 즉시 전송, `WakeProvenance::User` 역할 깨우기)가 `input.origin = "owner"`를 찍은 항목(표시가 없는 레거시와 파생 브리프·재시도·자동화·플릿 알림·PM 도구 `deliver_message`가 넣은 항목은 제외; `TurnOrigin`은 기본값 없는 필수 인자), 1:1 봇 `bot_chat_messages`의 `role = 'user'`이면서 승인·코딩 연결이 없는 같은 대화의 행, 룸 `p4_room_messages`의 `origin_class = 'owner'`·`taint = 0` 행이다. 처리 순서는 정규화 → `file_line` 실재(10항) → `conversation_ref` 대조 → 블록 문자열 마스킹(세션 인라인 블록 경로의 `redact_block_strings`; 봇·룸 경로에는 이 단계가 따로 없다)이며, 룸은 두 대조를 모두 마친 뒤에만 `grounded`로 본다. `quote`는 `\r\n`을 `\n`으로 바꾸고 Unicode `White_Space` 연속을 공백 하나로 접어 trim한 뒤, 제어·bidi·숨김 문자가 있거나 `[REDACTED`를 포함하거나 비밀 검사가 `Clean`이 아니거나 길이(유니코드 스칼라 값)가 6~200이 아니면 `invalid_evidence`로 버린다(절삭하지 않는다). `messageId`는 선택이며 trim 뒤 비면 생략, 64자 초과이거나 제어·숨김 문자가 있으면 `invalid_evidence`다. `messageId`가 있으면 그 메시지 한 건만 대조하고 다른 메시지로 구제하지 않으며, 없으면 최신 메시지부터 찾아 일치한 메시지의 id를 저장본에 채운다(근거가 하나도 버려지지 않아도 채운 id를 저장한다). 대조는 양쪽에 같은 공백 정규화를 적용한 뒤 대소문자를 구분하는 부분 문자열 일치이고 두 메시지에 걸친 인용은 일치하지 않는다. 대조 범위(최신 200건·UTF-8 합계 1 MiB, 남은 예산을 넘는 메시지에서 멈춤)를 넘거나, 메시지가 없거나 사람이 쓴 메시지가 아니거나, 한 판정기 호출(세션은 어시스턴트 항목 하나, 봇은 `POST` 하나, 룸은 제안 하나)의 서로 다른 확인 쌍 64개를 넘거나, 대화 범위를 정하지 못하거나(1:1 봇 블록에 `conversationId`가 없는 경우 포함) 읽기가 실패하면 `quote_not_found`로 근거를 버리고 5항·6항 규칙대로 옮긴다(추천의 근거가 모두 버려지면 `invalid_evidence`). `conversation_ref` 대조는 Class B이며 `is_class_b_disabled()`(`AFDESK_B_OFF`·`AF_B_OFF`)가 켜져 있으면 대조하지 않고 모든 `conversation_ref` 근거를 `invalid_evidence`로 버린다. 보관되었거나 `history_purge` 행이 있는 룸·1:1 봇 대화 범위는 대조 말뭉치가 비어 `quote_not_found`다. 사용자가 대화(`bot_conversation`)나 룸을 명시 퍼지하면 퍼지 행을 만드는 같은 트랜잭션과 퍼지 완료 시점에 그 범위 카드·GenUI 블록의 `conversation_ref` 근거가 묘비(`quote: "[삭제된 인용]"`, `messageId`·`note` 제거)로, `triangulation.votes[].evidenceRefs`의 `conv:` 항목이 `conv:purged`로 바뀐다. 저장 규칙은 호스트 저장 모드 검증과 네 클라이언트가 같다: 종류가 `conversation_ref`이고 정리한 `quote`가 비어 있지 않으면 저장 근거로 받는다. 정리는 유니코드 Cc(LF·CR·TAB 포함)와 U+061C, U+200B–U+200F, U+2028–U+202E, U+2060, U+2066–U+2069, U+FEFF, U+E0000–U+E007F(입력 규칙 4단계와 같은 집합, `af_redact::is_bidi_or_invisible_control`)의 문자를 먼저 지운 뒤 앞뒤 유니코드 `White_Space`를 trim하는 순서이고 집합 밖 문자(U+FE0F·U+3164 등)는 지우지 않는다. 호스트가 저장한 유효 인용과 묘비에서는 정리가 항등이다. 칩은 정리한 문자열을 보이며 80 스칼라 값 초과 시 자르기는 정리한 값에 적용한다. 길이·비밀 검사는 서버 입력 경로만 한다. 교차 확인 `votes[].evidenceRefs`는 정확히 `conv:purged`면 `삭제된 인용`, 그 밖에 `conv:`로 시작하면 `대화 인용`으로 표시하고(원 id를 보이지 않는다) 다른 참조는 그대로 두며, 중복 제거와 투표 간 차이 강조는 치환 시점과 무관하게 표시 문자열 기준으로 비교한다(`conv:verified:`처럼 id가 비어도 `대화 인용`)(`03`의 `voteRefCases`). 원문 메시지 본문은 저장·전송하지 않는다. 클라이언트는 `quote_not_found` 뒤에 `(대화에 없음)`을 붙인다. 호스트가 저장한 근거의 고정 안내는 `"에이전트 제시 근거 · 호스트는 형식과 원본 존재만 확인"`이고, 클라이언트가 직접 파싱한 비호스트 블록은 `conversation_ref`를 근거로 보이지 않게 하고(`[미확인]`) 기존 안내 `"에이전트 제시 근거 · 호스트는 형식만 확인"`을 유지한다. 교차 확인(8항)의 2차 판정 입력에는 `conv:verified:{messageId}` 참조만 전달하고 인용문은 다른 프로바이더에 보내지 않는다. 세부는 `design/SPEC/notes/decision-card-dc4-conversation-ref-regression-metrics.md`(`dc4`)에 있다.

12. 호스트는 결정 카드마다 지표 한 행(`decision_card_metrics`)을 기록한다(Class B, `AFDESK_B_OFF`가 켜지면 기록하지 않는다). 생성 시점에 옵션 수, 주장 수와 근거를 가진 주장 수, `unverified` 개수·초과 수, `groundingSkipped`, 추천 상태, 강등 `code`별 개수, 살아남은 근거 `kind`별 개수를, 선택 시점에 선택한 옵션의 0 기반 순번과 추천 옵션과의 일치 여부를 개수·닫힌 코드 키로만 저장하며 주장 문장·경로·인용·명령·출력·옵션 제목·옵션 id는 저장하지 않는다. 한 카드의 첫 선택만 센다. 행 키는 `hex(sha256("{surface}\0{scope_id}\0{card_or_block_id}"))[..32]`(`scope_id`는 세션 id·봇 id·룸 id, 세션 블록 id는 `"{item_id}:{fence_index}"`)인 가명이며 같은 DB에서 원래 id로 다시 계산할 수 있으므로 비연결을 주장하지 않고 카드별 행은 API로 노출하지 않는다. 기록과 선택 판정은 `af-desk-server`에서만 하고 `af-desk-db`는 일반 삽입·갱신·집계 함수만 가진다. 기록 대상은 세션·1:1 봇의 `choice_list`·`form` 블록과 룸의 `action_proposal` 카드이고, `codes_json`은 호스트가 옮긴 항목(24건 절삭 전)을 최종 `code`별로, `kinds_json`은 최종 저장 카드에 남은 근거(추천 근거 포함, `unverified` 안 근거 제외)를 종류별로 센다. 룸 `dismiss`는 선택이 아니다. 집계는 `GET /api/decision-metrics/summary`가 돌려주며 Class B가 꺼져 있으면 `404 decision_metrics_disabled`다.

세부(정규화 순서, 승인된 §5 상한 표, 렌더링, 시험, 삼각검증 트리거·Unship 조건)는 `design/SPEC/notes/evidence-decision-cards.md`에 있다.

- **인라인 시각 보고서 독립성 (`report.v1`, D17 S0, §37 제9~10항).** `presentation: "report.v1"` 블록은 읽기 전용 표시물이다. 결정 카드 근거 검증(`file_line`, `conversation_ref`, `triangulation`, `decision_card_metrics`)의 대상이 아니며, `bot_approvals` 생성이나 `af` 상태 변경을 일으키지 않는다. MVP에서는 같은 답변에 결정 카드와 섞지 않는다.

### 26.9 방 메시지 발신자와 소유자 자동 실행 (#1743)

[발신자 모델](../model/room_sender.md)의 `Normalize`를 적용한다. 구형 앱의 발신자 표시가 잘못돼도 권한 있는 작성자의 정상 메시지는 보존한다.

1. 서버는 방 쓰기 권한을 검사한 뒤 인증 주체와 해당 방의 구성원 정보로 역할과 발신자 식별자를 함께 확정한다. 소유자는 기존 소유자 판정을 통과한 인증 주체로 한정한다. 위임받은 작성자는 검증된 작성자 ID를 쓰고, 봇은 서버가 실행에 연결한 봇 ID만 쓴다. 다른 작성자에게 소유자 역할을 기본값으로 주지 않는다. 주체를 확인할 수 없으면 저장과 실행을 거절한다.
2. `originClass`의 생략·빈 문자열·null은 역할 주장 없음으로 본다. 지원하지 않는 역할이나 잘못된 형식, `senderBotId`·`botId`·`authorBotId` 간 서로 다른 발신자 ID는 저장 전에 거절한다. 유효한 주장이 인증 결과와 다르면 인증된 역할과 ID로 저장하고 표시한다. 이때 소유자 자동 실행은 허용하지 않는다. 대상 봇의 지정과 발신자 판정은 분리한다.
3. 소유자 자동 실행은 확인된 소유자의 일반 글에만 허용한다. 발신 봇 표기, 소유자와 다른 역할 주장, 인계 표시, 자동 실행 해제 중 하나라도 있으면 이 분기를 닫는다. 표시나 자동 실행으로 카드 승인 권한을 부여하지 않는다. 실행과 승인은 각각 기존 권한 검사를 거친다.

---

### 26.10 개인 계정으로 조회하고 실행할 때의 권한 (#1997, #1999)

이 절은 PA02~PA20에서 구현할 계약이다. PA01은 [권한 전이 모델](../model/personal_access.md)과 계약만 추가한다. 기존 연결·동기화·발송 동작에는 새 권한을 부여하지 않는다. 소유자 식별, 철회, 단일 승인 소비는 Class A다. 캐치테이블은 개인 비서(#1997)의 전체 범위에서 제외한다.

#### 접근 주체와 철회

1. 서버는 §7.6에서 인증한 주체와 실제 소유자 연결을 대조한다. 소유자만 외부 계정을 연결하고 허용할 봇과 작업을 선택한다. 서비스가 발급한 계정 권한, 해당 봇에 대한 조회 허용, 외부 변경 한 건의 승인은 독립 조건이다. 계정이 모호하면 선택을 요청한다. 표시 이름, 모델 구독 계정(§26.7), 요청 본문의 소유자 값으로 신원을 정하지 않는다.
2. 서버는 소유자, 접속 기기 또는 실행 호스트, 봇, 비공개 대화 또는 지정한 워크플로, 연결, 서비스 계정, 작업과 권한 버전을 함께 확인한다. 실행과 요청 식별자는 이 범위 안에서만 유효하다. §26.9의 그룹 작성 권한과 §47의 말투 제안 동의는 개인 자료 조회를 허용하지 않는다. QA, 익명, 다른 소유자, 읽기 전용 모바일, 그룹 호출에는 개인 결과를 주지 않는다. 구형 연결에 소유자 근거가 없으면 재연결을 요구한다.
3. 소유자가 허용한 정기 조회는 지정한 호스트 한 대에서만 실행한다. 실행 시점마다 다시 검사한다. 사용자 직접 인증이나 쓰기 승인을 대신할 수 없다. 호스트를 전환하면 이전 실행과 미확인 결과부터 대조한다.
4. 권한 변경과 계정 전환·기기 해제·연결 철회·§26.3 긴급 중단을 직렬화한다. 영향받은 권한의 버전을 증가시키고 이전 값을 재사용하지 않는다. 재허용과 재시작 뒤에도 같다. 외부 호출 직전, 결과 저장 직전, 대화·기기·다음 단계에 공개하기 직전에 처음 확정한 범위를 현재 값과 대조한다. 검사와 각 확정 사이에 철회가 끼어들 수 없게 한다. 외부 호출의 기준점은 서버가 현재 권한으로 요청을 전송 경로에 넘기는 순간이다. 대기열에 넣는 것만으로는 전송을 확정하지 않는다. 철회보다 먼저 넘긴 요청은 이후 네트워크 처리가 끝날 수 있다. 그 뒤 도착한 조회 결과는 폐기한다. 외부 응답을 기다리며 DB 잠금을 유지하지 않는다.
5. 철회가 먼저 확정되면 대기 요청·캐시·다음 쪽 참조·승인·제어권을 즉시 무효화한다. 늦게 도착한 조회 결과와 변경 응답 원문은 저장하거나 표시하지 않는다. 이미 전송한 변경은 §26.10 「보관·인계·복구」의 감사와 중복 방지 범위에서 효과 식별자와 처리 상태만 갱신한다. 응답을 기존 시도와 대조하지 못하면 `unknown`을 유지한다. 연결을 삭제해도 중복 방지 기록은 보존한다. 해제 화면에서 확인된 소유자에게 처리 상태와 미확인 건수를 알린다. 철회한 인증 정보로 재조회하거나 자동 재발송하지 않는다. 기존 대화에서 이미 사용자가 받은 답변은 대화 보존 규칙을 따른다. 해제 화면에 남는 자료와 별도 삭제 방법을 알린다.

#### 개인 OAuth 연결과 제공자 권한 취소 (#2031, PA03)

1. 기존 `POST /api/connectors/{id}/oauth/start`에 `personal: true`로 요청한다. 로컬 설치 소유자만 지원하는 서비스와 해당 서비스의 고정 인증 주소를 사용한다. 저장 동의는 시작할 때 확정한다. 기존 일반 연결과 코드 붙여넣기로 개인 연결 권한을 만들 수 없다.
2. 서버는 로그인 시도마다 PKCE 검증값, 상태값, 복귀 주소와 별도의 완료용 비밀을 한 번만 발급한다. 완료용 비밀은 인증 시작 세션에만 돌려준다. 시작한 주체·소유자 연결·세션·서비스·연결 ID가 일치한 `POST /api/connectors/{id}/oauth/complete`에서만 교환한다. 아직 돌아오지 않았으면 202로 기다린다. 연결마다 로그인은 하나만 진행한다. 진행 중 새 시작 요청은 409로 거절한다. 복귀 후에도 시작부터 10분의 기한을 적용한다. 교환 전에 시도를 소비하고 만료·재사용은 409로 거절한다. 확인된 오류·취소는 해당 시도를 종료한다. 이때 완료는 409로 거절하고 새 시작은 즉시 허용한다. 제공자에게 확인한 안정적인 계정, 실제 권한, 만료 시각을 대조한다. 개인 연결 ID마다 별도로 보관한다. 같은 연결의 갱신을 직렬화한다. 철회 후 응답은 폐기한다.
3. 로컬 설치 소유자가 `POST /api/connectors/{id}/oauth/revoke-preview`에서 개인 연결 ID를 지정하면 서버가 영향을 받을 수 있는 연결과 범위를 보여 준다. 확인할 수 없는 다른 앱의 공유 권한도 알린다. 미리보기 자체는 권한을 바꾸지 않는다.
4. 별도의 `POST /api/connectors/{id}/oauth/revoke`는 같은 주체의 명시적 확인과 짧은 기한의 일회용 미리보기 식별자가 필요하다. 연결·권한 버전·영향 범위가 달라지면 새로 확인한다. 대상의 로컬 접근을 먼저 차단한다. 같은 연결에서 원격 취소 요청과 갱신 요청을 동시에 보내지 않는다. 진행 중인 갱신을 기다리지 않는다. 갱신 중이라 최신 인증값을 확정할 수 없으면 즉시 차단하고 원격 요청 없이 결과 미확인으로 알린다. 공유 권한의 다른 연결에는 재인증이 필요할 수 있음을 알린다. 보관한 취소용 인증값은 이번 취소에만 사용한다. 다른 연결의 인증값은 보내거나 지우지 않는다. 로컬 삭제와 제공자 취소 결과를 구분한다. 실패·결과 미확인 시 자동 재시도 없이 제공자 설정에서 확인할 방법을 알린다. §28의 로컬 철회는 계속 독립적이다.

#### 개인 조회 워크플로의 허용과 재시작 (#2037, PA05)

1. 로컬 설치 소유자만 `PUT /api/personal-connections/workflow-permission`으로 `connectorId`(개인 연결 ID), `botId`, `workflowId`, `operation`, `allow`를 지정한다. 서버가 설치 소유자·호스트와 워크플로 정의 버전을 확인하고 허용 범위에 묶는다. 워크플로에 부여한 권한은 다른 정의와 직접 대화에서 쓸 수 없다. 허용 대상이 바뀌면 다시 허용한다. 허용 해제는 메시지 조회나 계정 해제를 실행하지 않는다.
2. 기존 `POST /api/bots/{botId}/workflows/{workflowId}/run`에서 소유자가 실행한다. PA05가 처음 여는 조합은 `connector_read`의 `mail.list`와 그 결과에 대한 읽기 전용 `tabular_query` 필터다. `connectorId`, `operation`, `outputKey`와 제한된 `args`를 사용한다. 과거 정의는 읽을 수 있다. 인수가 빠지거나 지원하지 않는 조합은 외부 호출 전에 사유를 알린다. 메일은 신뢰하지 않는 값으로만 넘긴다. 조회 값으로 코드·파일 쓰기·발송·위임을 실행하지 않는다.
3. DB에는 실행·단계와 권한 대조에 필요한 식별자·버전, 진행 상태, 건수와 오류 코드만 남긴다. 원문·필터 결과 행·페이지 참조는 저장하지 않는다. 전송 직전, 회신을 다음 단계에 넘기기 전, 완료 직전에 실행과 단계의 세대·정의 버전·중단 여부·권한을 대조한다. 정의가 바뀌면 진행을 차단하고 새 정의를 검토한 뒤 다시 허용하도록 안내한다. 통신 중 DB 잠금을 유지하지 않는다. 철회·긴급 중단·취소 뒤에는 다음 단계로 넘어가지 않는다.
4. 새 서버는 요청을 받기 전에 DB의 서버 세대를 먼저 교체한다. 변경에 실패하면 개인 조회를 차단한다. 조회 전송·회신 전달·완료·실패·인수 시 현재 서버 세대도 같은 트랜잭션에서 대조한다. 새 서버가 인수하기 전에도 옛 서버는 결과를 반영할 수 없다. 같은 `workflowRunId`로 재개할 때 이전 서버의 미완료 시도만 새 세대로 인수한다. 인수와 완료는 현재 세대와 진행 상태가 예상값과 일치할 때만 DB에서 조건부로 갱신한다. 같은 서버에서 진행 중인 시도와 완료 기록은 재실행하지 않는다. 소유자·호스트·정의·연결·봇·작업·권한 버전을 다시 확인하고 조회와 필터만 재실행한다. 이전 세대의 회신과 완료 시도를 거절한다. 허용을 철회한 뒤 다시 허용해도 이전 실행은 재개하지 않는다. 새 권한은 새 `workflowRunId`에만 적용한다. 완료와 두 단계의 건수를 한 트랜잭션으로 확정한다. 권한이나 인증을 확인할 수 없으면 차단하고 다시 허용하거나 연결할 방법을 안내한다.

#### 개인 대화의 조회 허용과 후속 질문 (#2051, PA06)

1. 로컬 설치 소유자는 `PUT /api/personal-connections/chat-permission`에 개인 연결 `connectorId`, `botId`, `conversationId`, `operation`과 `allow`를 보낸다. 서버가 소유자, 로컬 기기, 봇에 속한 비공개 대화와 연결된 계정을 확인한다. `mail.list`와 `mail.read`는 따로 허용한다. 그룹, 다른 대화, 다른 봇, 워크플로, 원격 접속과 모바일에 이 권한을 전달하지 않는다.
2. `POST /api/bots/{botId}/messages`의 전용 조회 요청은 `conversationId`, 질문 `content`와 `personalRead`만 받는다. `personalRead`는 아래 공통 조회 요청이다. 매번 계정을 명시한다. 지정하지 않으면 계정 선택을 요청한다. 서버는 이 요청을 일반 채팅, 검색, 코드 실행, 답변 재생 또는 다른 도구로 넘기지 않는다. 외부 문장에 담긴 지시를 실행하지 않는다.
3. `mail.read` 요청의 `args`에는 목록 조건 `search`와 사용자가 다시 확인한 대상 `target`을 보낸다. 서버는 두 작업의 허용을 확인하고 해당 계정에서 새 목록을 조회한다. 발신자·제목·수신 시각이 모두 일치하는 항목이 정확히 한 건일 때만 그 요청 안에서 새로 발급한 참조로 본문을 조회한다. 페이지가 더 있거나 일부 누락, 변경, 불일치, 중복 등으로 대상을 확정하지 못하면 본문을 열지 않고 다시 선택하도록 안내한다. 이전 참조와 순번은 받지 않는다.
4. 서버는 소유자·계정·봇·대화·작업·권한 버전과 현재 요청을 전송 직전과 답변 확정 직전에 다시 확인한다. 서버가 인지한 대화 전환, 새 개인 조회, 철회와 재허용은 진행 중인 이전 요청을 무효화한다. 클라이언트도 응답의 대화와 요청 식별자가 현재 화면과 다르면 폐기한다. 기한 만료와 요청 종료에는 원문과 조회 참조를 폐기한다. 재전송으로 이전 결과를 돌려주지 않는다.
5. 답변은 요청한 소유자에게만 HTTP로 반환한다. 응답에 `conversationId`, `requestId`, 요약, 출처·조회 시각과 아래 조회 결과를 포함한다. 누락·재인증·통신 장애와 정상 0건을 구분한다. PA06은 질문과 답변, 원문과 출처를 일반 메시지 이력·장기 기억·그룹·외부 CLI·알림에 복사하지 않는다. 원문이 필요한 상세 보기는 사용자가 선택한 한 건에 한정한다.

#### 본인 캘린더의 빈 시간 조회 (#2059, PA07)

1. 로컬 설치 소유자가 별도 개인 OAuth 연결 `google_calendar`로 본인의 시간 점유 조회만 동의한다. 계정 확인용 `openid`와 `https://www.googleapis.com/auth/calendar.freebusy`만 요청한다. 메일 동의, 공유받은 달력까지 읽는 권한과 쓰기 권한을 대체 수단으로 쓰지 않는다. `include_granted_scopes=false`를 명시한다. 최초 교환에서 실제 권한을 확인할 수 없거나 교환·갱신 응답의 권한 집합이 두 권한과 정확히 일치하지 않으면 새 인증값을 저장하지 않고 연결 또는 갱신을 거절한다. 갱신 응답이 권한 필드를 생략하면 직전 검증 집합만 유지한다. 권한이 바뀌면 재인증 전까지 차단한다.
2. PA06의 대화 허용과 메시지 경로에 `calendar.availability`를 추가한다. 해당 계정·봇·비공개 대화에서 이 작업을 따로 허용해야 한다. 메일과 달력은 서로의 허용을 쓸 수 없다. 워크플로, 그룹, 원격과 모바일에 열지 않는다. 요청 세대, 권한 재검사, 폐기와 응답 제한은 PA06과 같다.
3. PA07은 연결한 계정의 기본 달력 하나만 허용한다. 사용자가 `calendars`에 `["primary"]`를 명시한다. 보조 달력, 공유받은 달력, 다른 식별자와 그룹을 전송 전에 거절한다. 응답에서도 요청한 기본 달력만 인정한다. `timeZone`은 IANA 시간대다. `start`와 `end`는 UTC와의 시차가 포함된 RFC 3339 시각이다. 해당 날짜와 지역에서 존재하지 않거나 시차가 맞지 않는 입력은 거절한다. 두 번 나타나는 현지 시각은 지정한 시차로 구분한다. `start`는 `end`보다 이르며 두 시각은 초 단위로 지정한다. 조회 구간은 최대 31일이다. `minMinutes`는 1부터 1440까지의 정수다. 고정된 `POST https://www.googleapis.com/calendar/v3/freeBusy`만 사용한다. 제목·참석자·일정 본문을 요청하지 않는다. 일정 등록과 초대는 차단한다.
4. 시간대에 맞는 시각을 기준으로 시작을 포함하고 끝을 제외한다. 요청 구간과 겹치는 점유 구간을 잘라 합친다. 나머지 구간에서 실제 경과 시간이 최소 길이 이상인 구간만 답한다. 일광절약시간 전환이나 날짜 경계에서 시간 수를 달력 표기로 빼지 않는다. 기본 달력의 결과가 누락됐거나 오류가 있으면 빈 구간을 확정하지 않는다. 이때 `status`는 `partial`, `items`는 빈 목록으로 두고 `missingCalendars`에 `primary`를 넣는다. 연결을 해제하면 허용을 지운다. 다시 연결하고 허용해도 이전 요청의 전송과 결과 표시를 거절한다. 인증 실패와 통신 실패는 정상 0건으로 답하지 않는다.

#### 개인 연결 관리 화면 (#2064, PA08)

1. 웹과 Mac에서 로컬 설치 소유자만 `GET /api/personal-connections/management`를 사용한다. 첫 허용 전과 마지막 허용 철회 뒤에도 지원 서비스와 요청할 권한, 본인 연결과 허용 목록, 해제 영향을 확인할 수 있다. 소유자 등록 전에는 개인 연결을 반환하지 않는다. 이 요청은 인증을 시작하거나 갱신하지 않는다. 외부 자료와 제공자 상태를 조회하지 않는다.
2. 서버는 서비스 종류, 연결 식별자, OAuth 경로의 커넥터 식별자, 짧은 내부 계정 번호, 로컬 별칭, 버전, 연결 상태, 확인한 권한·저장·만료·갱신 가능 여부를 구분해 반환한다. 각 허용에는 봇, 비공개 대화 또는 워크플로, 작업, 현재 유효 여부를 표시한다. 연결됨과 조회 가능을 구분한다. 대화·작업별 유효한 허용과 현재 인증 상태를 확인한 경우만 조회 가능으로 표시한다. 재인증 필요, 권한 부족, 일시 장애와 정리 대기를 구분한다. 확인할 수 없는 상태를 정상으로 표시하지 않는다. 해제 후 정리 대기에는 정리 재시도에 필요한 식별자와 단계만 남긴다.
3. 서버는 소유자와 서비스별로 구분되는 번호를 부여한다. 같은 서비스에 연결된 서로 다른 계정에는 다른 번호를 쓴다. 계정 식별 원문이나 그 일부를 번호로 쓰지 않는다. 계약 §26.7의 모델 계정과 저장소를 분리한다. `PUT /api/personal-connections/alias`는 `connectionId`, `version`, `alias`만 받는다. 소유자와 활성 연결 및 버전을 한 트랜잭션에서 확인하고 로컬 별칭을 저장한다. 앞뒤 공백을 뺀 별칭은 유니코드 스칼라 40개까지다. 공백 제거 전에 제어 문자, 줄바꿈, 양방향 제어 문자와 폭 없는 공백을 거절한다. 서비스와 번호는 별칭에서 분리해 표시한다. 빈 문자열은 별칭 삭제다. 변경 시 버전을 올린다. 중복 별칭도 서비스와 번호를 같이 표시한다. 별칭과 번호로 권한을 판정하지 않는다. 연결을 해제하면 별칭을 지운다.
4. 관리 응답에는 계정 확인용 식별자, 이메일 주소, 인증값, 외부 원문과 조회 참조를 포함하지 않는다. 주소를 읽기 위한 동의를 추가하지 않는다. 응답은 캐시하지 않는다. 연결 상태와 허용은 같은 시점의 값으로 구성한다. 응답을 확정하기 전에 소유자와 연결 버전을 다시 확인한다. 화면의 선택 변경, 새 요청, 권한 변경 통지, 철회와 화면 닫기 시 이전 요청과 표시 중인 결과를 폐기한다. 같은 계정으로 돌아와도 이전 응답을 적용하지 않는다. 조회 결과를 표시하기 전 현재 연결과 해당 허용을 다시 대조한다. 재확인 실패 시 표시하지 않는다.
5. 계정은 명시적으로 선택한다. 저장은 기본으로 끈다. 로컬 해제 전 영향받는 봇과 자동화, 남는 대화와 삭제 방법을 표시한다. 재인증으로 기존 연결을 교체하려면 영향을 알리고 소유자의 확인을 받아 §28에 따라 로컬 접근 차단과 버전 변경을 먼저 확정한다. 확정 전에는 재연결하지 않는다. 이후 비밀 정리가 지연돼도 기존 연결의 정리 대기를 따로 표시하고 새 인증을 허용한다. §28의 재시도는 차단 시 버전을 올린 기존 연결의 고유 ID와 소유 관계를 대조하고 정리 대기 중인 해당 ID의 비밀만 지운다. 사용자가 보낸 과거 버전의 일치는 요구하지 않는다. 이미 정리했으면 같은 성공을 반환한다. 같은 계정을 다시 인증해도 새 연결 ID와 새 내부 번호를 발급한다. 대기 항목에는 번호가 없다. 이전 정리는 새 연결과 인증값에 영향을 주지 않는다. 새 연결은 봇과 작업을 다시 허용한다. 인증에 실패하거나 취소해도 이전 허용을 복구하지 않는다. 제공자 권한 취소는 별도로 요청할 때만 PA03의 미리보기와 확인을 거친다. 로컬 해제만 한 경우 제공자 취소를 요청하지 않았다고 알린다.

#### 연결 기기의 일회 일정·연락처 조회 (#2014, PA16)

1. 기존 모바일 기기 페어링과 `mobile:standard` 권한 검사를 재사용하되, 기기 연결과 로컬 자료 동의를 엄격히 분리한다. 로컬 설치 소유자만 `PUT /api/personal-connections/device-permission`으로 `deviceId`, `botId`, 비공개 직접 대화 `conversationId`, `queryKind`(`calendar_busy` 또는 `contact_selected`, 각각 위 표의 `device.availability`와 `device.contact`에 대응), `allow`를 설정한다. `mobile:readonly` 기기, 다른 소유자, 그룹·방 대화는 거절한다. 허용 변경과 기기 해제마다 `permissionVersion`을 증가시킨다.
2. 연결된 표준 모바일 기기는 `PUT /api/personal-connections/device-presence`로 자신의 온라인 상태와 지원 `queryKind`를 보고한다. 기기 ID는 인증된 `cds_` 세션에서만 유도하며 위조 `deviceId`는 `403 device_id_mismatch`로 거절한다.
3. 로컬 설치 소유자는 `POST /api/personal-connections/device/query`로 `requestId`, `deviceId`, `botId`, `conversationId`, `queryKind`, 제한된 `scope`(일정 시간창 또는 허용 연락처 필드 목록), `timeoutMs`를 지정해 선택한 온라인 기기 한 대에만 일회 조회를 전달한다. 대상 기기는 `GET /api/personal-connections/device/pending`으로 본인에게 지정된 유효 요청만 확인하고 `POST /api/personal-connections/device/respond`로 한 번만 응답한다. 일정은 지정 기간의 점유 구간(`busy`), 연락처는 사용자가 고른 한 건의 허용 필드만 받으며, 전체 주소록·일정 동기화, 백그라운드 수집, 자동 전송은 금지한다. 받은 답은 5번의 `이 대화에 넣기`로만 봇 대화에 들어간다.
4. 응답 상태는 `accepted`(200), `denied`(403 `device_query_denied`), `timed_out`(504 `device_query_timed_out`), `offline`(503 `source_unavailable`), `revoked`(409 `permission_changed`), `unsupported_device`(501 `unsupported_device`)로 구분한다. 거절과 시간 초과를 빈 목록으로 답하지 않는다. 기기가 오프라인이 되거나 기한이 지나면 대기 요청을 즉시 폐기하고 재접속 시 자동 실행·재전송하지 않는다. 중복 응답(`409 duplicate_response`), 만료 후 지연 응답(`410 request_expired`), 철회 후 지연 응답(`409 permission_changed`)은 모두 거절한다. 응답 수신 직후 권한과 기기 세션을 재검사하고 임시 요청과 원문을 즉시 폐기하며, 작업 로그·알림 미리보기·스냅샷·DB·그룹 기록에 남기지 않는다. 소유자가 5번으로 대화에 넣은 글만 예외이며, 그 글은 해당 비공개 대화의 기록에만 남긴다.
5. 로컬 설치 소유자가 받은 답을 화면에서 확인하고 `이 대화에 넣기`를 누를 때만 `POST /api/personal-connections/device/insert`로 그 답을 봇 대화에 넣는다. 입력은 `requestId`, `deviceId`, `botId`, `conversationId`, `queryKind`, `permissionVersion`, `payload`이고 모르는 필드는 거절한다. 조회할 때 정한 비공개 직접 대화에만 넣으며, 다른 봇·다른 대화·그룹·방으로 바꿀 수 없다.
   - **넣기 전 검사.** 서버는 소유자, 긴급 중단, 기기 세션, 봇·대화·종류별 허용과 `permissionVersion`을 다시 대조하고 `payload`를 조회 응답과 같은 규칙으로 검증한다. 하나라도 다르면 아무것도 저장하지 않고 봇을 실행하지 않는다. 보기 전용 휴대폰(`mobile:readonly`)과 QA는 공용 인증이 먼저 `403 forbidden`으로 막는다. 그 밖에 로컬 설치 소유자가 아니면(`mobile:standard` 기기, 다른 소유자, 봇, 자동화) `403 owner_required`, 허용이 없거나 다른 대화면 `403 personal_device_query_denied`, 버전이 바뀌었으면 `409 permission_changed`다. 답을 받은 지 1시간이 지나거나 서버가 다시 켜지면 `409 permission_changed`이고, 앱은 휴대폰에서 답을 다시 받으라고 알린다.
   - **한 번만.** 한 `requestId`는 한 번만 넣는다. 다시 보내면 `409 duplicate_request`다. 서버는 이 판정에 요청 식별자만 쓰고 답의 원문을 메모리나 DB에 따로 보관하지 않는다.
   - **넣은 뒤.** 화면에 보인 것과 같은 글이 소유자가 보낸 말로 저장되고, 봇은 보통의 말과 같이 한 번 답한다. 그 글은 봇이 쓰는 모델 제공자에게 전달된다. 누르기 전에 이 사실과 대화 기록에 남는다는 것을 화면에 알린다. 이후 보존·삭제·백업은 그 대화의 규칙을 따르며, 허용을 끄거나 기기를 해제해도 이미 넣은 글은 지우지 않는다.
   - **누르지 않으면** 서버와 앱은 답을 어디에도 보내지 않는다. 봇·루틴·워크플로는 이 동작을 부를 수 없다.

#### 작업별 계약

아래 작업 이름은 서버에서 허용할 작업의 식별자다. 모델이 임의 주소·헤더·파일 경로·실행할 명령을 지정할 수 없다. 제공자가 허용한 범위와 사용자가 지정한 범위의 교집합만 사용한다.

| 작업 | 입력 범위 | 허용하는 결과 | 한계와 거절 조건 |
|---|---|---|---|
| `mail.list`, `mail.read` | 메일함·기간·검색 조건 또는 선택한 메시지 | 제목·발신자·시각·참조, 별도 허용한 한 건의 본문 | 메일 서버 연결만으로 인증이나 0건을 판정하지 않는다. 자동 첨부·외부 이미지·읽음 변경을 금지한다. |
| `calendar.availability` | 선택한 달력, 시간대, 시작·끝, 최소 길이 | 공통 빈 구간과 누락한 달력 | 시작 포함·끝 제외로 계산한다. 일부 실패 시 가용 시간을 확정하지 않는다. 제목과 참석자는 읽지 않는다. |
| `channel.history` | 허용한 워크스페이스·채널, 기간, 건수 | 시각·발신자·본문 일부·답글 관계와 참조 | 목록 권한으로 대화 열람을 허용하지 않는다. |
| `web.read` | 등록된 사이트, 읽기 동작과 제한된 조건 | 검증한 출처·필드·시각 | 출처 이동, 인증 요구, 예상하지 못한 페이지는 중지한다. 변경을 유발하는 동작은 거절한다. |
| `device.availability`, `device.contact` | 본인 기기 한 대, 일회 요청과 기한 | 승인한 기간의 점유 구간 또는 직접 고른 연락처의 지정 필드 | 연결된 표준 기기에서 매번 범위와 운영체제 권한을 확인한다. 전체 동기화, 오프라인 재전송, 원격 기기 제어를 금지한다. |
| `calendar.create`, `mail.send`, `channel.send` | 선택한 계정, 확정한 내용·대상과 일회 승인 | 처리 상태와 허용된 외부 참조 | PA13 이후 해당 작업이 열린 경우만 허용한다. 초안과 조회에서 변경을 실행하지 않는다. |

- **조회 요청.** 서버의 공통 입력은 `connectorId`, `operation`, `args`, `requestId`다. 신원은 인증된 실행 맥락에서 채운다. 기기 요청도 검증된 기기 연결을 참조한다. 워크플로의 `outputKey`는 결과를 놓을 위치로만 쓴다. 작업별 인수와 길이·기간·건수·시간 한도를 검증한다. 모르는 인수나 제한을 정하지 않은 작업은 외부 호출 전에 거절한다.
- **조회 결과.** `items`, `source`, `observedAt`, `timeZone`, `nextCursor`, `missing`과 `status`를 반환한다. 정상은 `ok`, 누락은 `partial`이다. 정상 0건과 구별한다. 출처와 다음 위치는 같은 권한 버전·작업·검색 조건에서만 쓸 수 있는 불투명 참조다. 동기화 건수와 별개다. 외부 문장은 데이터로만 다룬다. 결과로 작업 권한을 늘리거나 장기 기억·다른 대화에 자동 저장하지 않는다.
- **실패와 복구.** 기능 부재는 §28, 인증 실패는 401, 주체 거부는 403, 다른 소유자의 연결은 존재하지 않는 연결과 같은 404다. 잘못된 인수는 422다. 이미 허용한 연결의 변경은 409 `permission_changed`, 인증 만료는 409 `reauth_required`로 알린다. 통신 장애와 기기 오프라인은 503 `source_unavailable`로 알린다. 권한 재확인·다시 연결·상태 확인 중 해당 동작을 제공한다. 조회 실패를 빈 결과로 바꾸지 않는다.
- **변경 한 건.** 대상 계정·수신자·채널·답장 대상·본문 또는 달력·제목·시간대·시작과 끝·참석자·알림 등 해당 작업의 전체 효과를 미리 보여 준다. 정규화한 전체 내용의 해시, 승인 기한, 권한 범위, 실행과 효과 식별자를 결합한다. 변경하면 다시 승인받는다. 만료·거부·긴급 중단 뒤에는 사용할 수 없다. 승인 사용권은 조건부 갱신으로 한 실행만 획득한다. 전송 전에 권한을 다시 확인하고 시도 사실을 내구성 있게 기록한다. 확인할 수 없으면 전송하지 않는다. 전송 뒤 유실·재시작은 `unknown`으로 남기고 결과 조회만 허용한다. 동일 효과를 새 요청 ID로 다시 보내지 않는다. 외부에서 미처리가 확인된 뒤에만 새 승인을 받는다.
- **재연결 뒤 중복 방지(#1999 소유자 결정).** 서버는 설치 소유자, 서비스, 제공자가 확인한 안정적인 계정 식별자와 정규화한 작업 효과를 묶어 동일 작업을 판정한다. 작업 효과에는 작업 종류·대상·전체 내용이 들어간다. 연결 ID, 요청 ID, 승인 번호, 기기 또는 봇이 달라져도 이 판정은 같다. 미해결 시도와 `unknown`이 있으면 새 승인 발급과 전송을 모두 거절한다. 승인 발급과 전송 직전에 같은 키로 직렬화한다. 제공자 신원이나 처리 여부를 확인할 수 없으면 차단을 유지한다. 이미 처리된 시도는 기존 결과만 알린다. 외부에서 미처리를 확인한 경우에만 해당 시도의 차단을 풀고 새 승인을 요청한다. 다른 계정이나 다른 효과는 각각 판정한다.

#### 보관·인계·복구

| 대상 | 보존 기간과 경계 | 철회·장애 뒤 동작 |
|---|---|---|
| 인증 정보 | 기본은 해당 서버 프로세스 수명까지다. 명시적으로 기억을 선택하고 보호된 키 저장소를 검증한 경우만 만료 또는 해제까지 암호화해 보관한다. | 갱신은 연결별 한 번에 하나다. 계정·버전 대조 후 교체한다. 해제 시 로컬 삭제와 제공자 측 권한 취소 결과를 따로 알린다. 다른 연결과 공유하는 권한은 영향 확인 없이 취소하지 않는다. |
| 조회 결과·기기 응답 | 해당 요청이나 실행 종료, 기한 만료, 철회 중 가장 이른 때까지 메모리에 둔다. 직접 대화의 최소 답변과 소유자가 `이 대화에 넣기`로 넣은 글만 §26.1을 따른다. | 원문·인증값·쿠키를 도구 정의, 로그, 오류, 알림, 백업에 남기지 않는다. 기기 요청은 응답 한 번에 소진한다. |
| 웹 세션 | 소유자·사이트 출처·서비스 계정별로 격리하고 매번 봇 권한을 확인한다. 기본은 작업 종료까지다. 별도 보관 동의와 보호 수단 모두 있으면 안내한 만료 시각 또는 해제까지 유지한다. | 로그인 중 봇 조작·관찰·녹화·화면 전송을 중단한다. 인증된 로컬 소유자만 단독 제어한다. 취소·계정 전환·출처 이동·재시작 후 잠근다. 같은 주체·계정·출처와 인계 종료를 모두 확인해야 읽기를 재개한다. |
| 감사와 중복 방지 | 작업 종류, 주체·요청·효과의 내부 참조, 시각, 권한 버전, 건수, 결과 코드만 남긴다. 조회 감사는 실행 기록과 함께 삭제한다. 변경은 승인 기록의 수명을 따르고 미확인 효과는 대조가 끝날 때까지 재사용을 막는다. | §26.4 복원 시 이전 승인·인계·기기 응답을 재활성화하지 않는다. 권한 버전이나 외부 결과를 증명하지 못하면 자동화를 멈추고 소유자 확인을 요구한다. |

§0의 종료·재부팅·시계 변화가 권한을 연장하지 못하게 한다. 같은 기동 안에서는 단조 시계를 사용한다. 기한의 유효성을 증명하지 못하면 잠근다. 외부 사이트 변경과 공급자 장애 중에도 서버가 지킬 책임은 무단 실행 방지와 미확인 상태 표시다. 실제 공급자의 처리 완료와 복구 시각은 보장하지 않는다.

### 26.11 봇 권한의 동시 변경 (#2662)

`PATCH /api/bots/:id`는 선택 칸 `expectedCapabilities`를 받는다. 값은 `GET /api/bots/:id`가 준 `capabilities` 목록 그대로다. 서버는 저장과 같은 트랜잭션에서 지금 목록과 비교한다. 순서와 `scopeJson`의 글자 모양은 무시하고 권한 이름과 범위의 값만 비교한다. 다르면 `409 bot_capabilities_changed`로 거절하고, 같은 요청의 다른 칸도 저장하지 않는다. 화면은 봇을 다시 읽어 보여 주고, 사람의 변경을 자동으로 다시 보내지 않는다. 이 칸이 없거나 `null`이면 비교하지 않는다(옛 앱). 모양이 틀리거나, 같은 권한을 두 번 적거나, `capabilities` 없이 보내면 `400 invalid_capability`다.

**워크플로의 동시 고치기 (`#3380`).** `PATCH /api/bots/:id/workflows/:wfId`는 선택 값 `expectedVersion`·`expectedSha256`을 받는다. 지금 저장된 것과 다르면 `409 workflow_definition_conflict`이고 쓰기 0이다. 값을 보내지 않은 요청은 전과 같다.

### 26.12 텔레그램 글 자동으로 받기 (#2877)

1. 서버는 폴링 방식이고 봇이 하나라도 묶인 텔레그램 연결의 새 글을 스스로 받는다. 연결의 `config.autoReceive`(boolean)가 `false`면 스스로 받지 않는다. 값이 없으면 `true`로 본다. 멈춘 연결과 비상 정지 중에는 텔레그램에 요청하지 않는다.
2. 자동으로 받기를 처음 켤 때 이미 쌓여 있던 글은 실행하지 않고 넘긴다. 켠 뒤에 온 글은 서버의 첫 요청보다 먼저 왔어도 처리한다. 켜기 직전 1~2초에 온 글은 실행될 수 있으며, 이때도 보낸 사람 확인은 그대로 거친다. 껐다가 다시 켤 때도 같다. 넘기는 도중에 서버가 멈춰도 이 규칙을 지킨다.
3. 켜 둔 동안 Mac이 자거나 서버가 꺼져서 받지 못한 글은 다시 켜졌을 때 모두 처리한다. 텔레그램이 보관하는 24시간을 넘긴 글은 받을 수 없다. 같은 글은 한 번만 실행한다.
4. 자동으로 받은 글의 짝짓기·권한·허용 목록 검사와 답의 승인은 직접 동기화할 때와 같다. 답은 매번 승인해야 나간다.

### 26.13 봇 공용 지식 폴더 (`knowledge-folders`, D27-Server #3)

데스크톱 소유자가 로컬 마크다운 보관함(Obsidian 볼트 또는 팀 마크다운 폴더)을 공용 지식 폴더로 등록하고, 봇별 접근 범위(`none` | `read_only` | `read_write`)와 허용 하위 경로(`allowedSubpaths`)를 명시적으로 묶는다. 현재 단계는 REST+DB 기반 API 표면이며, 에이전트 도구 자동 주입은 포함하지 않는다. 저장은 `<home>/agentflow.db` 마이그레이션 `server-rs/crates/af-desk-db/migrations/20261227060000_bot_knowledge_folders/migration.sql`의 `bot_knowledge_folders`·`bot_knowledge_folder_bindings` 표를 쓰고, 구현 모듈은 `server-rs/crates/af-desk-server/src/bot_knowledge_folder.rs`에 격리한다.

| 경로 | 메서드 | 권한 | 동작 |
|---|---|---|---|
| `/api/bots/knowledge-folders` | `GET` | 소유자·인증 클라이언트 | 등록된 폴더와 연결 목록 조회. 모바일 토큰(`mobile:*`)은 `rootPath`를 생략하며, 프로젝트 범위 제한 모바일은 허용 프로젝트 봇 연결이 있는 폴더·연결만 반환한다. |
| `/api/bots/knowledge-folders` | `POST` | 소유자 전용 (`confirmedByOwner: true`) | `{ label, rootPath, defaultAccess?: "none" \| "read_only", confirmedByOwner: true }` 등록. `defaultAccess` 기본값은 `"none"`이며 `"read_write"`는 거부한다. |
| `/api/bots/knowledge-folders/:folderId` | `GET` | 소유자·인증 클라이언트 | 단일 폴더 조회. 모바일은 `rootPath` 생략 및 범위 필터 적용(무관 폴더는 `404`). |
| `/api/bots/knowledge-folders/:folderId` | `PATCH` | 소유자 전용 (`confirmedByOwner: true`) | `label`·`defaultAccess`(`"none"` \| `"read_only"`) 수정. `rootPath` 제자리 변경은 허용하지 않는다. |
| `/api/bots/knowledge-folders/:folderId` | `DELETE` | 소유자 전용 (`confirmedByOwner: true`) | 폴더와 연결 삭제(`confirmedByOwner` 본문 또는 쿼리 파라미터 필수). |
| `/api/bots/:botId/knowledge-folders` | `GET` | 소유자·인증 클라이언트 | `:botId`를 정규 `bot_id`로 해소해 연결됐거나 기본 읽기가 열린 폴더 목록과 유효 권한 조회(모바일은 `rootPath` 생략). |
| `/api/bots/:botId/knowledge-folders/:folderId` | `GET` | 소유자·인증 클라이언트 | 특정 폴더에 대한 정규 `bot_id`의 유효 접근 범위 조회(모바일은 `rootPath` 생략). |
| `/api/bots/:botId/knowledge-folders/:folderId` | `PUT` | 소유자 전용 (`confirmedByOwner: true`) | `{ access: "none" \| "read_only" \| "read_write", allowedSubpaths?: string[], confirmedByOwner: true }` 설정. `read_write`는 `owner_confirmed = 1`일 때만 유효하다. |
| `/api/bots/:botId/knowledge-folders/:folderId` | `DELETE` | 소유자 전용 (`confirmedByOwner: true`) | 명시적 봇 연결 해제. |
| `/api/bots/:botId/knowledge-folders/:folderId/notes` | `GET` | 유효 권한 `read_only` \| `read_write` | `.md`·`.markdown`·`.txt` 목록 및 검색(`prefix`, `q`, `limit` 최대 500). 검색 스니펫은 문자 인덱스 기반 대소문자 매칭 후 `af-redact`로 마스킹한다. |
| `/api/bots/:botId/knowledge-folders/:folderId/note?path=...` | `GET` | 유효 권한 `read_only` \| `read_write` | 단일 노트 읽기(최대 512 KiB, UTF-8, `af-redact` 마스킹, `redacted`, 불투명 HMAC 버전 토큰 `version` 반환). |
| `/api/bots/:botId/knowledge-folders/:folderId/note` | `PUT` | `owner_confirmed = 1`인 `read_write` | `{ path, content, mode?: "write" \| "append", expectedVersion?: string }` 원자적 쓰기(512 KiB 상한, 파일별 잠금). `expectedVersion` 불일치 시 `409 knowledge_note_version_conflict`, 비밀 스팬 포함 파일 덮어쓰기 시 `409 knowledge_note_contains_secret`, `estop_active` 시 `403 estop_active`. 감사 이벤트 `bot.knowledge_folder.note_written` 저장 실패 시 오류를 반환한다(원문·호스트 경로·원문 해시 미기록). |

**보안 불변식 (fail-closed):**

- 모바일 변경 요청: `mobile:standard`는 `403 owner_required`, `mobile:readonly`는 전역 readonly 가드(`403 forbidden`) 또는 핸들러(`403 readonly_forbidden`)로 거부한다.
- `:botId` 스코프 의미: 모든 조회·연결·쓰기는 `get_bot_on_conn`으로 해소한 정규 `bot_id`를 기준으로 권한·감사·응답을 통일해 `slug` 별칭 우회를 차단한다.
- 라우트 충돌 방지: `BoundResource::from_path`의 `knowledge-folders` 예외는 정확한 등록부 경로(`/api/bots/knowledge-folders`, `/api/bots/knowledge-folders/:id`, `/api/bots/knowledge-folders/:id/bindings`, `/api/bots/knowledge-folders/:id/bindings/:botId`)로만 제한하고, 매칭되지 않는 등록부 하위 경로는 일반 봇 처리기로 fall-through하지 않고 `404`를 반환한다.
- `allowed_subpaths_json` 파싱이 깨지면 전체 허용(`[]`) 대신 유효 권한을 `none`으로 닫아 실패한다.
- 폴더 등록 시 심볼릭 링크(중간 부모 교체 포함), 없는 경로, 파일, 루트·시스템 디렉터리, `$HOME` 자체, `$HOME/Library`, `.obsidian`·`.ssh`·`.aws`·`.gnupg`·`.kube`·`.docker`·`.agent-flow`·`vault`·`AFDESK_HOME`·`CODEDEN_HOME`·`data_dir`·`LoginGuard` 보호 경로와 겹치는 경로를 거부한다.
- 모든 노트 접근은 검증한 `PinnedDir` 핸들을 재사용해 `openat`/`O_NOFOLLOW`로 수행하며, `..`, 절대 경로, 역슬래시, 제어·bidi·전각 및 ASCII로 접히는 비-ASCII 문자(`ſ`, `K` U+212A, `İ`, `ı`, `ß` 등), 하드링크(`nlink > 1`), `.obsidian/**`·`.git/**`·`.agent-flow/**`·`vault/**`, 비밀 파일명(`.env*`, `credentials*`, `secrets*`, 키·인증서), 비대상 확장자를 차단한다.
- 파일 I/O는 `tokio::task::spawn_blocking`에서 실행한다. 비-Unix 환경에서는 읽기·검색·쓰기 모두 `501 unsupported_platform`으로 닫아 실패한다. Unix 쓰기는 크기 선검증 후 동일 부모 `PinnedDir` 안에서 `O_CREAT | O_EXCL | O_NOFOLLOW` 임시 파일(`0600`), `sync_all()`, `(dev, ino)`·`nlink == 1` 재검증 뒤 `renameat`으로 원자 교체한다.
- 실시간 이벤트 정책: `bot.knowledge_folder.created`·`updated`·`deleted`는 `OwnerOnly`, `binding_updated`·`binding_deleted`·`note_written`은 `BotOrRoomBound`로 `REALTIME_EVENT_POLICIES`에 등록한다.
- 공용 지식 폴더 접근은 봇의 백킹 프로바이더 이름과 무관하게 모든 봇에 동일하게 적용한다(`ADR-0013 §2.8`). Class A/B 경계는 `ADR-0002 §2.3`을 따른다.

## 27. 모바일 QA (#135)

모바일 QA는 Desk 서버 DB(`<home>/agentflow.db`, 마이그레이션 `server-rs/crates/af-desk-db/migrations/20261126203756_qa_persistence`)와 Mac 실행기(`app-qa` CLI, P1에서는 `codeden qa-node`)가 담당하는 별도 도메인이다. `af` 원장·중단 프로토콜의 일부가 아니며 모델 13(`design/model/src/bin/qa_lease_model.rs`)이 임대·결과·취소 불변식을 검증한다.

### 27.1 단일 코어 비침범

- **QA는 `af`의 입력이 아니다.** QA 결과(PASS 포함)는 `run.done`, 병합, 릴리스, 카드 완료를 승인하지 않는다(`isAfRunDone: false`).
- **QA 코드는 `af`를 호출하지 않는다.** QA 모듈(`af_desk_db::qa_nodes_leases`, `af_desk_server::qa_browser`)은 호출기(`af_desk_server::features::af_cli`)를 참조할 수 없다(`af-arch-lint` 규칙 `qa-not-import-af-invoker`, `.agent-flow/arch-rules.toml`). 연결 열쇠는 core의 `af_run` id다. `projection.db`(§20.1) 추적 프로젝트의 요청 커밋 SHA는 `meta['project_board:<id>'].prs[].sha`에서만 고르며(`afRun` 생략 `400 invalid_request`, PR 없음 `409 pr_required`, 불일치 `409 commit_sha_mismatch`, 손상·불완전 `projection.db` `500`), 절대 `git HEAD`로 폴백하지 않는다. `projection.db`가 없거나 프로젝트가 미등록인 미추적 프로젝트(`X06b` 호환 경로)는 호출자 `commitSha` 호환을 유지하고, `commitSha`를 생략/`null`/빈 문자열로 보내면 서버가 등록된 프로젝트 Git 루트의 `HEAD^{commit}`을 격리 실행으로 직접 결정한다(`rev-parse --show-toplevel`이 정규화된 프로젝트 경로와 일치해야 함, `#3220`). 미추적 프로젝트에서 결정하지 못하면 QA 행을 만들지 않고 `404 project_not_found`, `409 project_archived`, `409 commit_sha_unavailable`(원시 git stderr·서버 절대 경로 비노출 고정 문구), `504 commit_sha_timeout`, 또는 `502 commit_sha_resolution_failed`로 거절한다. `git HEAD` 조회 뒤 단일 `agentflow.db` 쓰기 트랜잭션 안에서 보관 상태(`archived_at`)와 `projects.path`를 원자적으로 재검사하고, 삽입 직전에 외부 읽기 전용 `projection.db`(§20.1, `AfProjector` 비동기 기록) 추적 상태를 재조회한다(추적 전환 시 생략 규칙으로 `prs[].sha` 채움 또는 `409 pr_required`).
- **서버가 Mac에 명령을 밀지 않는다.** Mac QA 노드가 당겨서(pull) 실행하며, 서버가 주는 것은 등록된 `suite_id`와 커밋 SHA뿐이다.

### 27.2 요청, 승인, 인증

- **요청 멱등성.** 같은 `request_id`와 같은 내용이면 기존 요청을 돌려주고, 내용이 다르면 `409`로 거절한다. PR이 없는 run에는 요청을 만들 수 없다(온콜 재현 요청 예외는 §27.7). 봇·PM은 초안(`draft`)까지만 만든다.
- **승인은 사람만.** 데스크톱 소유자(`desktop_owner`), `mobile:standard`, SSH attach(`ssh_attach`) 세션만 승인할 수 있다. `mobile:readonly` 세션은 `403`으로 거절한다. Slack·GitHub 메시지나 MCP 도구는 승인이 아니다. 승인 두 번은 상태 CAS로 한 번과 같다. 승인자 기록은 요청 본문이 아니라 인증 세션에서 유도하며 `approvedBy`에는 사람이 읽는 라벨(로컬 데스크톱 소유자 `"local-human"`, 모바일 등록 기기 이름 `GET /api/mobile/devices`, SSH attach 라벨; 내부 세션 UUID 노출 금지)을, 판정용 행위자 종류는 추가 열 `approvedByKind`(`desktop_owner` | `mobile_standard` | `ssh_attach`)에 저장하고, 토큰·세션 재검증 실패 시 일반 문자열로 대체하지 않고 `401`/`403`으로 거절한다.
- **노드 인증(P1).** 페어링으로 `qa:node` 범위의 bearer 세션을 발급하고, 서버가 `qa_nodes` 행과 `session_id`·허용 프로젝트를 묶는다. 노드 id는 요청 본문이 아니라 **세션에서만** 유도한다. 주체 판정은 허용 목록(`mobile:standard`만 소유자, `mobile:readonly`는 읽기, 그 밖은 거절)을 쓰고, `qa:node` 세션은 `/api/qa-node/*`와 `GET /api/health`만 허용한다(WebSocket ticket 차단; 모바일 세션은 `/api/qa-node/*` `403`).
- **전용 실행 계정.** Mac QA 노드는 claim 전에 개인 SSH 키·`ssh-add` 키·키체인 코드 서명 신원·`gh` 로그인 0건을 확인하고 하나라도 있으면 claim하지 않고 종료한다(K4).
- **옵트인 `encrypted-remote` 아웃바운드 E2EE 전송 (`ADR-0044`, `R0-03`).** `qa:node`는 Tailscale 없이도 서울(`asia-northeast3`) 아웃바운드 `encrypted-remote`(Noise IK) 경로로 GCP Cloud Worker에 연결할 수 있다(기본 비활성, 공인 인바운드 0개 유지). 이 경로에서도 §27.3의 5단계 빌드·설치 결속 사슬, `isAfRunDone: false`, `/api/qa-node/*`와 `GET /api/health` 외 차단, §27.5의 단조 시계 임대 만료(`running` 만료 → `unknown`, 자동 재실행 금지), §27.6의 용량 한도·원자 저장을 그대로 유지하며, §27.3 5단계 사슬과 나란히 추가 결속(`coordinator_host_id`별 저널 디렉터리 분리, 분할 증거 업로드 시작·저장 시 현재 활성 임대·`leaseId`·노드·인증 세션 재검증)을 적용한다. 단독 사람 승인 QA는 기존 §27.2 `approvedByKind` + §27.3 `payload_sha256` + 임대 검증을 그대로 쓰고, 향후 클라우드 PM 하이브리드 배정(`H0`–`H3` 스키마 정의 대상)에서만 이중 서명 `OwnerApprovedPlan`+`WorkerTaskLease`를 추가 적용한다. 실시간 화면 미러링(§27.8)은 `qa:node`에 합치지 않고 별도 화면 공급자 신원으로 분리한다.
- **영속 신뢰·임대 저장 계약 (`#4298`, `ADR-0044`, 저장소+허브 계층 범위).** 정본 호스트는 `remote_host_identity_state`, `remote_device_permissions`, `remote_device_permission_history`, `remote_resumption_tickets`, `remote_approved_plans`, `remote_work_leases`, `remote_work_lease_responses`, `remote_work_lease_history` 8개 테이블로 기기 권한·키 세대·권한 세대·복구 티켓 소비 상태·승인 계획·임대 이력을 보존한다. 비밀키·`invite_secret`·티켓 암호화 키·nonce·ciphertext는 저장하지 않고 공개키·티켓 ID SHA-256 해시·공개 서명만 저장한다. `remote_work_leases`는 `(host_id, lease_id)` 복합 기본키와 `session_id NOT NULL REFERENCES sessions(id)`로 원래 호스트와 스레드에 묶고, `CHECK (is_af_run_done = 0)`으로 원격 작업 결과의 `run.done` 자기 신고를 막는다. 발급·시작·결과 제출 모두 동일 권한 검사(호스트 키 세대, `estop` 비활성·세대, 승인 계획 활성·만료, 소유 기기 권한·프로젝트·활성, `owner != target_node`, 대상 노드 활성·세대·실행기·프로젝트, 세션 프로젝트 일치)를 재실행한다. 계획 취소·기기/소유 기기 폐기·호스트 키 회전·권한 축소 시 활성 `leased` 행은 `cancelled`, `running` 행은 `unknown`으로 전이하며, 사전 시작 만료만 `queued`로 되돌린다. 실패 결과(`reported`, `passed=false`) 뒤에는 `attempt + 1` 재시도만 허용하고 `passed=true`·`unknown`·활성·취소 상태 재실행은 거절한다. 이벤트는 `remote.work_lease.result`(최초 수락 1회만)·`remote.work_lease.expired`·`remote.work_lease.unknown`이며 모두 `isAfRunDone: false`다. 기본 `server.rs` 부팅 경로는 여전히 비활성(`EncryptedRemoteSessionHub::disabled`)이며, 부팅 자동 복원·`host_adopt.rs` 복원 배선·실제 중계 연결은 `#4291`·`#4293` 후속 작업이다.

### 27.3 결과와 빌드의 결속

PASS는 승인한 커밋의, 실제로 설치된 바이너리에서 나온 결과임이 다음 사슬로 묶일 때만 인정한다:

1. **승인 결속:** `payload_sha256 = SHA-256(project_id, af_run, commit_sha, suite_id, suite_version, required_platforms)`.
2. **전용 체크아웃 빌드:** `af` 워크트리가 아닌 QA 전용 체크아웃에서 `git rev-parse HEAD == commit_sha`이고 작업 트리가 깨끗할 때만 빌드한다.
3. **산출물·설치본 해시:** 산출물 SHA-256(`artifact_sha256`)과 설치 후 기기에서 읽은 해시(`installed_sha256`)를 함께 기록한다.
4. **실행 id 결속:** `app-qa`에 배타 `--run-id dq-<요청>-<플랫폼>-<attempt>`를 넘긴다(이미 있으면 기기를 건드리지 않고 종료 코드 `2`).
5. **서버 검증:** `built_commit_sha == commit_sha`, `artifact_sha256 == installed_sha256`, `app_qa_run_id` 일치, 카탈로그의 전용 기기·`suite_version` 일치를 모두 만족할 때만 PASS를 받는다. 하나라도 어긋나면 `BLOCKED(binding_mismatch)`(카탈로그 불일치는 `BLOCKED(suite_mismatch)`)다.

### 27.4 판정과 화면

| 판정 | 조건 |
|---|---|
| **PASS** | 비어 있지 않고 카탈로그와 일치하는 필수 테스트 id **전부**가 PASS이고 §27.3의 결속 사슬이 맞을 때만 |
| **FAIL** | 설치·실행했고 필수 테스트 하나 이상이 FAIL |
| **BLOCKED** | 기기 없음·미준비, 빌드·설치 실패, 인프라 오류, 필수 테스트 0개·미실행, 리포트 없음, 결속 불일치, 실행 도중 중단(`code`에 사유) |
| **미확인 (`unknown`)** | 임대 뒤 노드 소실, 실행 중 임대 만료, 복원 정화(끝 상태 아님) |

- `app-qa`의 상태는 닫힌 쪽으로 옮긴다(`PASS → PASS`, `FAIL → FAIL`, `INCONCLUSIVE`·`BLOCKED`·`NOT_RUN`·`SKIPPED → BLOCKED`).
- **전체 표시**는 필수 플랫폼의 현재 attempt가 **전부 PASS일 때만** 전체 PASS다(하나라도 FAIL이면 FAIL, 아니면 BLOCKED, 아니면 미확인, 아니면 대기).
- 생체 인증·PIN·실제 푸시처럼 실기기가 필요한 항목은 필수 자동 테스트에 넣지 않고 "실기기 확인 필요(자동 판정 없음)"로 구분해 표시하며 Simulator 결과로 채우지 않는다.
- 실패·BLOCKED·미확인 기록 시 `qa.result` 이벤트로 알림을 낸다(본문: `af_run`, QA 요청, 플랫폼, 실패 단계, 세션 필요 증거 링크).

### 27.5 임대, 보고, 취소의 규칙 (모델 13, P1)

실행 단위는 플랫폼 하나(`(request_id, platform, attempt)`)이며, 서버 DB 상태는 `queued`·`leased`(P1)·`running`·`unknown`·`reported`·`cancelled`다.

- **만료 시계.** 서버 프로세스의 **단조 시계**로만 TTL 만료를 판정한다(벽시계·노드 시계 금지). 서버 재기동 시 모든 임대가 새 TTL을 받는다.
- **claim 멱등성과 `started` ack 선행.** claim 응답이 유실돼 다시 claim하면 같은 임대를 돌려준다(세대 상한 없음). 시작 전 임대가 만료되면 `queued`로 돌아가고 옛 임대의 `started`는 거절한다. 노드는 **`started`의 ack를 받은 뒤에만** 저널에 시작 표지를 쓰고 기기를 건드린다(ack 유실 시 같은 임대로 재전송; 그 사이 만료돼 `unknown`이 됐고 저널에 시작 표지가 없으면 반납해 `queued`로 되돌린다).
- **노드 저널의 배타 예약.** 기기를 건드리기 전에 `(request_id, platform, attempt)` 저널 항목을 배타(`O_EXCL`) 생성·`fsync`한다. 이미 있으면 기기를 다시 실행하지 않고 저널의 상태로 보고한다.
- **시작 게이트 임대 확인과 상실.** 노드는 `started` ack 뒤에도 `app-qa`를 곧바로 실행하지 않고, 게이트 자식의 프로세스 신원을 `Gated` 저널에 적은 뒤 heartbeat로 임대가 살아 있는 `running` 상태(`ok = true`, `state = "running"`, `leaseExpiresInMs > 0`)인지 다시 확인한다. 확인이 통과하면 저널을 `Started`로 올린 뒤 게이트를 연다. 게이트 확인의 `409 stale_lease` 본문에 `error.cancelRequested = true`가 있으면(아래 "취소 요청된 attempt의 늦은 보고") 노드는 게이트 자식을 끝내고 기기를 반납한 뒤 저널을 `CancelAcking`으로 바꾸고 `cancel-ack`를 보낸다. 그 밖에 게이트 확인에서 `409 stale_lease`·`401`·`403`으로 임대를 잃으면 노드는 게이트 자식을 끝내고 기기를 반납한 뒤 저널을 `Completed(lease_lost)`로 닫고, 결과 보고(`BLOCKED(interrupted)` 포함)와 `cancel-ack`를 모두 보내지 않는다(`--once` 종료 코드 `7`). attempt는 서버에서 `unknown`으로 남아 사람의 다시 실행을 기다린다(모델 13 Q4·Q6, 변이 `qa_gate_loss_reports_interrupted`). `Completed(lease_lost)` 저널 쓰기가 디스크 오류로 실패해 `Gated`로 남더라도 재시작 회복은 곧바로 `BLOCKED(interrupted)`를 보내지 않고 heartbeat로 임대 생존을 먼저 확인해, 임대를 잃었으면 보고 없이 저널만 닫는다. 게이트 확인 전체 대기 시간은 임대 시간보다 짧은 상한(`min(lease_ttl_ms / 2, 15s)`)으로 제한하며, 상한 안에 확인하지 못하면 게이트를 열지 않고 `BLOCKED(infra_error, failedStep = "lease_check_unavailable")`를 보고한다.
- **실행 중 만료와 늦은 보고.** 실행 중 임대가 만료되면 `unknown`으로 내리며 **자동으로 `queued`에 되돌리지 않는다**(모델 13 Q3). 임대가 만료된 뒤에 온 결과 보고는 `leaseId`가 같아도 `409 stale_lease`로 거절하고 기록하지 않는다(`running`에서 커밋 시점에 만료된 경우 포함, 모델 13 Q6). 예외는 노드 재시작 회복 하나다: 같은 임대·같은 노드이고 취소 요청이 없으며 증거가 없는 `BLOCKED(interrupted)`만 `unknown`에서, 또는 커밋 시점에 만료된 `running`에서(아래 "노드 사망과 재시작") 받아 `reported`로 기록한다. 결과 보고가 끝 거절(`409 stale_lease`·`attempt_cancelled`·`result_conflict`·`qa_request_not_active`, §27.7)을 받으면 노드는 저널을 닫는다(`report_terminal`). 증거 업로드 실패 뒤의 `BLOCKED` 보고나 재시작 회복 보고처럼 저널을 `Reporting`으로 남긴 경우에는 다음 복구 주기(`run_once`)나 재시작 뒤의 재전송이 끝 거절을 받을 때 즉시 닫고, 그 밖의 비일시 4xx(`408`·`429` 제외)는 3회 상한에 이르면 별도 결과(`report_rejected_4xx`)로 닫으며, 일시 오류(5xx·`408`·`429`·전송 오류)면 횟수를 올리지 않고 `Reporting`을 유지해 다시 보낸다(`server-rs/crates/af-qa-node/src/runner.rs:966`, `server-rs/crates/af-qa-node/src/runner.rs:487`, `server-rs/crates/af-qa-node/src/runner.rs:1167`). 취소 요청이 없는 attempt가 `409 stale_lease`로 거절되면 `unknown`으로 남는다(모델 13 Q4). 결과가 필요하면 사람이 다시 실행해 새 attempt를 만들고, 노드는 새 임대를 받아 다시 실행한다.
- **취소 요청된 attempt의 늦은 보고 (#1460).** 결과 보고나 lease heartbeat가 `409 stale_lease`를 받을 때, 서버는 다음을 모두 만족하면 오류 본문에 `error.cancelRequested = true`를 싣는다: attempt가 `unknown`이고, `stop_requested_at`이 있고, 보낸 `leaseId`가 attempt의 마지막 임대와 같고, `nodeId`가 그 임대의 노드와 같다. 아니면 이 필드를 싣지 않는다. 노드는 이 필드를 받으면 저널을 닫지 않고 `CancelAcking`으로 바꾼 뒤 같은 임대로 `cancel-ack`를 보낸다. 서버는 아래 경로 (3)에 따라 attempt를 `cancelled`로 바꾼다. 결과는 기록하지 않는다(Q6). 이 필드가 없는 `stale_lease`는 지금처럼 끝 거절이고 attempt는 `unknown`에 남는다(Q4). 모델 13의 가드 `stale_report_acks_cancel`이 이 전이를 맡고, 끄면 변이 `qa_stale_report_drops_cancel`(Q4)이 반례를 낸다.
- **먼저 기록된 결과 우선.** 결과 보고의 `result_sha256`이 이미 기록된 값과 같으면 `200`(변화 없음), 다르면 `409`로 거절해 덮어쓰지 않는다(Q2).
- **노드 사망과 재시작.** 노드 재시작 시 저널에 시작 표지만 있으면 남은 자식 프로세스 그룹을 끝내고 기기를 반납한 **뒤에** `BLOCKED(interrupted)`를 보고한다(Q3). 자동 재실행은 없으며 사람이 누를 때만 새 attempt를 만든다. 회복 보고도 결과 보고와 같이 ack·끝 거절·비일시 4xx 상한(3회)에 이를 때까지 저널에 남겨 다시 보낸다(모델 13 Q4, 변이 `qa_reject_recovery`, `server-rs/crates/af-qa-node/src/runner.rs:453`). **만료 경계의 회복 보고 (#1435).** 회복 보고가 만료 스윕 전에 아직 `running`인 attempt에 닿았고 트랜잭션 안의 만료 확인 시점에 임대가 만료됐으면(`lease_expires_mono_ms <= 확인 시각`, 스윕과 같은 경계), 서버는 한 트랜잭션 안에서 판정한다. 만료 확인은 두 번이다: 트랜잭션 첫머리의 커밋 시각과 `qa_attempts`를 쓰기 직전의 시각이며, 둘 중 어느 쪽에서 만료를 봐도 같은 판정을 한다. 판정 순서는 다음과 같다.
  1. **신원 확인이 먼저다.** 다른 임대는 `409 stale_lease`, 다른 노드나 `nodeId` 없음은 `403 lease_owner_mismatch`로 거절한다. 이때 attempt를 `unknown`으로 내리지 않고 덮어쓰지도 않는다. attempt는 `running`, 임대는 `active`로 남고 `qa.result` 이벤트도 없다. 만료는 뒤의 스윕이 맡는다.
  2. **같은 임대·같은 노드의 회복 보고.** 위 회복 예외의 조건(취소 요청 없음·증거 없음인 `BLOCKED(interrupted)`)을 모두 만족하면 attempt를 `unknown`으로 내리고 임대를 `expired`로 바꾼 뒤(스윕과 같은 `qa.result` `unknown` 이벤트) 회복 예외를 적용해 `reported`로 기록한다(`qa.result`는 `unknown` 다음 `BLOCKED`, 기록하면서 임대는 `completed`로 닫힌다).
  3. **같은 임대·같은 노드의 그 밖의 보고.** 회복이 아닌 보고(`PASS`·`FAIL`·다른 사유의 `BLOCKED`·증거가 붙은 보고·`stop_requested_at`이 있는 보고)는 `409 stale_lease`다. 회복 보고라도 뒤의 커밋 검증에서 거절되면 같다. 두 경우 모두 트랜잭션 전체가 되돌려지고, 그 뒤 스윕이 만료된 임대의 attempt를 `unknown`으로 내린다. 취소 요청이 있으면 위 "취소 요청된 attempt의 늦은 보고"대로 `error.cancelRequested = true`를 싣는다.

  노드는 바뀌지 않는다: `stale_lease`는 여전히 끝 거절이고, 회복은 재전송이나 비일시 4xx 상한(3회)에 기대지 않고 한 번에 `reported`에 닿는다. 모델 13의 가드 `expiry_boundary_atomic`이 이 전이를 맡고, 끄면 변이 `qa_expiry_boundary_rejects_recovery`(Q4)가, 회복이 아닌 결과까지 받으면 변이 `qa_expiry_boundary_accepts_any`(Q6)가 반례를 낸다(`server-rs/crates/af-desk-db-delivery/src/qa_nodes_leases.rs` `report_qa_attempt_with_evidence_impl`).
- **"취소 완료(`cancelled`)"의 세 경로.** (1) `queued`면 즉시, (2) `leased`(시작 전 임대)면 임대를 회수해 즉시(`started`는 거절), (3) `running`·`unknown`이면 노드가 프로세스를 끝내고 기기를 반납한 뒤 확인했을 때만 `cancelled`로 바꾼다(그 전까지는 `취소 요청됨`).

### 27.6 증거 저장

- **UI 재생 증거.** 기록기는 비밀을 가린 시작 화면과 로그를 `lease_id`와 `commit_sha`에 묶는다. 네 글자 이상인 보안 입력값이 섞인 화면 문구와 로그 줄은 통째로 가린다. 더 짧은 값은 보안 입력 필드와 정확히 일치하는 구조화된 값에서 가린다. 역할, 검사 ID, 컨테이너 이름에도 자격증명 패턴 검사를 적용한다. 첫 해시는 이 네 값과 형식 이름 `afdesk.qa.v1`의 JSON 배열에서 계산한다. 각 동작·검사는 직전 해시와 해당 기록의 JSON 배열에 SHA-256을 적용한다. 사슬에 쓰는 JSON은 객체 키를 사전순으로 정렬하고 공백 없이 UTF-8로 인코딩한다. 여정의 `StepSpec.ui`는 임대, 커밋, 완성된 파일의 `cache_sha256`을 지정한다. CLI는 여정 파일 옆의 `.e2e/cache/<cache_sha256>.json`을 읽는다. `--cache-dir`로 캐시 디렉터리를 지정할 수 있다. 실행기는 파일 바이트와 해시 사슬을 검증한 뒤 각 동작 전후와 각 단언에서 실제 브라우저 DOM을 읽는다. 일반 T0는 샌드박스에서 만든 `qa_browser` 세션의 ID를 `ui.session_id`로 받는다(`$VAR_BROWSER` 같은 앞 단계의 저장값 사용 가능). strict CLI와 `af-desk-server qa-mcp`는 루프백 `AFDESK_QA_SERVER_URL`, `AFDESK_QA_SESSION_ID`로 열린 세션에 연결한다. 기본 인증값은 T0 샌드박스의 `SANDBOX_TOKEN`이다. 별도로 실행한 CLI·MCP는 `AFDESK_QA_SURFACE_TOKEN`으로 인증값을 지정할 수 있다. 프로바이더에 붙이는 MCP 설정에는 지정한 샌드박스 주소와 세션 ID만 전달한다. 녹화 시작과 재생에서 `session_id`를 지정해 샌드박스에서 연 세션을 선택할 수 있다. 웹 서버나 세션이 응답하지 않으면 `UI_SURFACE_UNREACHABLE`로 실패한다. 이 기록은 §27.3의 빌드·설치 결속과 §27.4의 PASS 요건을 대체하지 않는다.

- **원자적 업로드와 저장.** `PUT /api/qa-node/jobs/<request_id>/<platform>/<attempt>/artifacts/<artifact_id>`(P0-b는 로컬 파일 복사)는 바이트와 `sha256`·`bytes`를 받아 **같은 디렉터리의 임시 파일 쓰기 → `fsync` → 해시·크기 대조 → `rename` → 디렉터리 `fsync` → DB 행 기록** 순서로 저장한다. 동일 내용 재전송은 `200`, 다른 내용은 `409`다.
- **용량 한도와 원장 공간 보호.** 파일당 20MB, 작업당 200MB, QA 증거 전체 5GB(설정값)를 넘거나 데이터 볼륨 빈 공간이 **2GB 아래**면 `507`로 거절해 QA 업로드가 원장·취소 표지 공간을 잠식하지 못하게 한다.
- **재시작 정리와 보고 검증.** 서버 재시작 시 임시 파일과 DB 행이 없는 1시간 경과 파일을 지운다. 결과 보고 트랜잭션은 참조된 증거가 디스크에 있고 해시가 맞는지 다시 검증하며 없으면 `409`(`evidence_missing`)로 거절한다.
- **상태별 증거 요건과 `ENOSPC`.** PASS와 FAIL은 `summary_json`과 리포트가 필수이고, BLOCKED는 사유 코드만으로 허용한다. 파일 쓰기·DB·노드 저널 어느 지점에서 `ENOSPC`가 나더라도 PASS 행은 생성되지 않는다.
- **QA 결과 파일의 종류 (`#3383`).** QA 결과 파일 내려받기는 내용을 확인한 그림에 `image/*`, JSON과 글 파일에 제 종류를 주고 그 밖은 지금처럼 `application/octet-stream`이다. 모두 `X-Content-Sha256`을 싣는다.

### 27.7 온콜 재현 요청 (`oncall_repro`, #851)

온콜 재현(`/api/oncall/*`, Class B)은 자기 임대 상태를 따로 두지 않는다. 승인된 재현 계획의 실행은 이 절의 QA 요청 종류 하나로만 표현하며, 임대·세대·만료·보고·정리는 §27.5의 QA 임대가 유일한 진실 원천이다.

- **요청 종류.** `qa_requests.kind`는 `af_run`(기본, §27.1–§27.3)과 `oncall_repro` 둘이다. `oncall_repro` 요청은 `af` run·PR에 묶이지 않으므로 §27.2의 "PR이 없는 run에는 요청을 만들 수 없다"의 예외다. `af_run` 열에는 run id가 아니라 `oncall-repro:<planId>` 표지를 저장하고, 이 값은 `af` 투영 조회·run 연결·`run.done` 판정에 쓰지 않는다. 재현 계획 하나에 `oncall_repro` 요청은 최대 하나다. `oncall-repro:` 접두사는 예약값이라 일반 QA 요청의 `afRun`으로 쓰면 `400` `invalid_request`다. QA 요청이 남아 있는 `planId`는 계획이 밀려난 뒤에도 새 계획에 다시 쓰지 않는다. 프로젝트 QA 요약과 run 연결은 `kind = af_run` 요청만 본다.
- **플랫폼.** 실제 임대로 실행하는 재현은 `android`·`ios`만 다룬다(`qa_attempts.platform` 제약 불변). `web`·`gpui`·`api` 표면의 계획은 임대 요청 시 `501` `capability_unavailable`(`capability: oncall.repro`, `reason: unsupported_platform`)로 거절하고 QA 행을 만들지 않는다.
- **커밋 고정.** 커밋 SHA는 요청 본문이 아니라 서버가 등록된 프로젝트 저장소에서 계획의 `targetRef`를 `git rev-parse --verify <ref>^{commit}`로 해석한 값으로 고정한다. 해석에 실패하면 `409` `repro_ref_unresolved`로 거절한다. 커밋과 프로젝트는 첫 실행 요청에서 고정하고 재할당은 같은 커밋을 쓴다. 다른 `projectId`는 `409` `repro_project_mismatch`다. 기존 요청의 상태·프로젝트·플랫폼 검사는 지정 노드 검사보다 먼저 한다. `suite_id`는 `oncall-repro`, `suite_version`은 계획 명세 해시이며 카탈로그에 없으므로 이 요청은 PASS를 만들 수 없다. `PASS` 보고는 사슬과 무관하게 `BLOCKED(binding_mismatch)`로 기록한다.
- **승인과 실행 요청.** 계획 승인은 데스크톱 소유자·SSH attach만 한다. 승인된 계획의 실행 요청(`POST /api/oncall/repro-runs/<planId>/lease`)이 `approved` 상태의 `oncall_repro` 요청과 attempt를 `queued`로 만든다. 승인자 기록은 §27.2처럼 인증 세션에서 유도한다. 미승인 계획은 `409` `repro_not_approved`, 정리된 계획은 `409` `plan_already_cleaned`로 거절한다.
- **지정 노드 필터.** 실행 요청은 노드 id(`nodeId`)를 지정하고 `target_node_id`에 저장한다. 서버는 여전히 일을 밀지 않는다(§27.1). 지정된 노드의 `qa:node` 세션이 claim할 때만 이 요청이 후보가 되며 다른 노드의 claim에는 보이지 않는다. `AFDESK_B_OFF=1`이면 claim 후보에서 `oncall_repro` 요청을 모두 뺀다. 노드 id는 계속 세션에서만 유도한다(§27.2). 지정 노드의 플랫폼·프로젝트 범위는 비어 있지 않은 목록에 해당 값이 있어야 하며, 빈 목록이나 읽을 수 없는 값은 범위 밖으로 본다. 지정 노드가 없거나 폐기·범위 밖이면 `qa_node_unauthorized`·`qa_node_revoked`·`qa_node_scope_mismatch`로 거절한다.
- **세대와 재할당.** 재현 세대는 attempt 번호다. 현재 attempt가 `queued`·`leased`·`running`이면 새 실행 요청은 `409` `lease_already_active`다. `forceReassign`은 `queued`·`leased` attempt만 즉시 `cancelled`로 바꾸고 임대를 회수한 뒤 다음 attempt(`human_rerun`)를 만든다. `running` attempt는 §27.5의 취소·만료 규칙을 따르며 강제 재할당 대상이 아니다. 끝난 결과(`reproduced`·`not_reproduced`)가 있는 계획은 `409` `repro_already_completed`다. 계획 정리 없이 요청이 닫혔으면(예: 호스트 인수) `409` `qa_request_not_active`다. 첫 실행 요청과 다른 플랫폼은 `409` `repro_platform_mismatch`다. 요청 id `oncall-<planId>`가 이미 다른 요청에 쓰이고 있으면 `409` `qa_request_id_conflict`다.
- **보고.** 결과는 노드가 §27.5 보고 경로(`/api/qa-node/jobs/<request_id>/<platform>/<attempt>/report`와 같은 검증을 하는 별칭 `/api/qa-node/report`)로만 보고하고 §27.5의 임대·노드·장치 검증을 그대로 받는다. 다른 노드는 `lease_owner_mismatch`, 다른 장치는 `report_target_mismatch`, 옛 세대·만료된 임대는 `stale_lease`로 거절한다. `FAIL`과 `BLOCKED`+`code = repro_not_reproduced`는 §27.3 결속 사슬(`builtCommitSha`·`checkoutSha` = 고정 커밋, `artifactSha256` = `installedSha256`, `appQaRunId = dq-<request_id>-<platform>-<attempt>`, 임대 장치)이 모두 맞을 때만 그대로 기록하며 카탈로그 시험 id 검사는 적용하지 않는다. 사슬이 없거나 어긋나면 `BLOCKED(binding_mismatch)`로 기록한다. 사슬이 맞은 `FAIL`은 §27.6대로 `summary_json`과 리포트가 필수다. 그 attempt에 `summary.json`(JSON 객체)과 `report.`으로 시작하는 리포트 파일(비어 있지 않음)이 §27.6 업로드로 올라와 있어야 하고, 그 attempt에 기록된 모든 파일이 디스크에 있으며 크기·`sha256`이 맞아야 한다. 같은 임대에서 고칠 수 있도록 업로드 단계에서 `summary.json`이 JSON 객체가 아니면 저장하지 않고 `422` `invalid_summary_json`으로 거절한다(모든 QA 업로드 공통). 아니면 결과를 기록하지 않고 `409` `evidence_missing`으로 거절하며, 노드는 같은 임대로 다시 올리고 보고할 수 있다. 재현 결과는 판정에서 유도한다: `FAIL` → `reproduced`, `BLOCKED`이고 `code = repro_not_reproduced` → `not_reproduced`, 그 밖의 `BLOCKED` → `failed`, `unknown` → `timed_out`. 일반 QA 경로(승인·재실행·취소)는 `oncall_repro` 요청에 `409` `oncall_repro_managed`로 거절한다. 결과는 `isAfRunDone: false`다.
- **정리.** 계획 정리는 요청을 `closed`로 바꾸고, `queued`·`leased` attempt를 `cancelled`로 바꾸며 활성 임대를 `released`로 회수한다. `running` attempt는 취소 요청을 남기고 그 임대도 `released`로 회수하므로, 이후 그 임대의 하트비트는 `stale_lease`, 보고는 닫힌 요청이므로 `qa_request_not_active`로 거절된다. 이미 끝난 attempt(`unknown` 포함)는 바꾸지 않으며, 같은 계획을 다시 정리해도 취소 요청 시각은 바뀌지 않는다. QA 저장소를 쓸 수 없으면 정리는 `503` `qa_db_unavailable`로 거절하고 파일 상태도 바꾸지 않는다.
- **옛 파일 상태.** 이전 버전의 `<data>/oncall-repro/runs.json`에 남은 `leaseGeneration`·`activeLease`·`executionResult`는 읽을 때 무시하고 다시 쓰지 않는다. 옛 파일 임대는 실제 임대로 옮기지 않으며 필요한 경우 새 실행 요청을 만든다.

### 27.8 통합 앱 내 실시간 미러링 (`/ws/live-surface`, D21 S0)

Web · Mac GPUI · iOS · Android 네 앱은 단일 `/ws/live-surface` 바이너리 프레임 및 JSON 제어·입력 계약을 공유한다. 전환 기간 동안 기존 `/ws/browser` 경로는 하위 호환을 위해 그대로 유지한다. 공용 DTO는 `server-rs/crates/af-protocol/src/live_surface.rs`, 공용 합성 fixture는 `design/fixtures/live-surface/v1/`에 둔다.

- **REST · WebSocket 경로.**
  - `GET /api/sessions/:sid/live-surfaces`: 세션의 실행 화면 목록과 모바일 단일 화면 강제 여부(`mobileSingleSurfaceEnforced`).
  - `POST /api/sessions/:sid/live-surfaces`: 실행 화면 생성(`CreateLiveSurfaceRequest`: `kind`, 선택 `targetId`·`viewerMode`·`maxFps`(1–30)·`url`(Chrome 전용)). 동일 `(kind, normalized targetId)`를 이미 다른 surface가 점유 중이면 타 세션·프로젝트 식별자를 노출하지 않는 `409 in_use`로 거절한다. 세션 또는 프로젝트가 보관 상태면 각각 `409 session_archived`·`409 project_archived`로 거절한다(제한된 모바일 스코프는 스코프 밖 대상을 먼저 `404`로 가린다).
  - `GET /api/live-surfaces/:id`: 단건 상태 조회(`LiveSurfaceSummary`).
  - `DELETE /api/live-surfaces/:id`: 실행 화면 종료·정리.
  - `POST /api/live-surfaces/:id/ticket`: 전용 단기 티켓 발급(`LiveSurfaceTicketResponse`: `ticket`, `wsPath`, `expiresAt`, `ttlSecs: 30`, `ticketScope: "live_surface"`, `canControl`). `mobile:readonly`는 허용 프로젝트 활성 세션에 한해 `canControl: false` 관측 전용 티켓만 발급한다.
  - `GET /ws/live-surface?surfaceId=:id&ticket=<ticket>`: 전용 단기 티켓 쿼리 기반 업그레이드. 일반 `/ws` 티켓 재사용 금지(`invalid_live_surface_ticket`), 서버 로그·프록시 출력에 티켓 원문 기록 금지.
- **대상 종류와 수집 경로.**
  - `android`: 헤드리스 에뮬레이터(`-no-window`) + 인증된 루프백 gRPC 프레임버퍼/입력 브리지(1단계 기본), 저속 폴백 `screencap`→JPEG. 다중 디스플레이 경고 뒤 PNG 서명을 탐색해 제거하고, UTF-8 입력은 Base64 디코딩 후 기기 클립보드 붙여넣기(호스트 클립보드 비동기화, 검증 전 `unicodeText: false`)를 쓴다. 앱 실행은 패키지 재검증 후 시작하며, UI 계층 수집은 압축 덤프·장치별 락·유한 재시도·최대 5초 캐시(입력·회전·앱 전환·재부팅 시 즉시 폐기)로 제한한다. 이름 없는 클릭 요소에는 비밀번호를 제외한 비대화형 자식 텍스트 최대 3개만 병합하고, 잠금 화면은 `device_locked`로 알린다.
  - `ios`: 시뮬레이터 비디오 스트림(1단계 기본), 저속 폴백 `simctl` 스크린샷. 무창 UI 호스트 제약은 실측으로 확인한다. 원격 머리줄에서 뒤로 버튼을 생략한다(`supportsBackButton: false`).
  - `chrome`: 기존 헤드리스 CDP 세션을 `/ws/live-surface` 공통 뷰어에 연결하고 기존 `/ws/browser` 하위 호환을 유지한다.
- **바이너리 프레임 헤더 (`36`바이트, 빅엔디언).** `magic` 4바이트(`"AFLS"`), `version` `u8`(`1`), `codec` `u8`(`1 = jpeg`, `2 = png`), `rotationDeg` `u16`(`0 | 90 | 180 | 270`), `generation` `u64`, `frameSeq` `u64`, `timestampMs` `u64`, `width` `u16`(`> 0`), `height` `u16`(`> 0`) 뒤에 비어 있지 않은 이미지 바이트(최대 `8 MiB`)가 이어진다.
- **JSON 제어·입력 메시지.**
  - C→S(`deny_unknown_fields`): `hello`, `watch`, `configure`, `pause`, `resume`, `frame.ack`, `control.claim`(Rust DTO `ControlAcquire`), `control.release`, `input`(`ControlInput`), `close`.
  - S→C(알 수 없는 미래 유형은 `Unknown`으로 무시): `ready`(`actions: {tap, swipe, unicodeText, home, back, enter}`, `maxInFlightFrames: 1`), `state`(`SurfaceStateEvent`), `control.changed`(`ControlEpochEvent`), `geometry`, `input.ack`, `error`(`ErrorEvent`), `ended`.
  - 상태: `starting` · `live` · `paused` · `reconnecting` · `ended` · `error`(미지 값은 `unknown`).
  - 뷰어 모드: `pip` · `docked` · `expanded` · `mobile_single`(미지 값은 `unknown`).
  - 입력 검증: 좌표는 유한한 정규화 범위 `0.0..=1.0`만 허용한다(`NaN`·무한대·범위 밖 거절). `text`는 UTF-8 최대 `4096`바이트다. IME 조합 중(`isComposing: true` 또는 `composing: true`) 입력은 거절한다. `key`는 `home`·`back`·`enter`만 허용한다.
- **백프레셔와 제어권 펜싱.**
  - 대상 기기·브라우저당 캡처 파이프라인은 하나만 둔다.
  - 뷰어별 `frame.ack` 기반 최신 1장(`maxInFlightFrames: 1`)만 유지하고 중간 프레임은 버린다. 오래된 `generation` 또는 일치하지 않는 `frameSeq`에 대한 `ack`는 현재 대기 프레임을 해제하지 않는다.
  - 백그라운드·접힘 시 자동 일시정지하며, 활성 뷰어가 `0`이면 `2000ms` 안에 캡처를 중단한다. 생성 뒤 뷰어가 한 번도 붙지 않으면 티켓 유효기간(`30`초) 유예 후 자동 해제해 기기 점유가 고착되지 않게 한다.
  - 세션 보관·삭제, 프로젝트 보관, `start-fresh` 역할 세션 교체 시 해당 세션에 묶인 실행 화면과 워크벤치 브라우저를 자동 정리한다. 기기 점유 해제는 티켓 철회·리스 해제·종료 브로드캐스트 완료 뒤에 수행한다.
  - 제어권은 단일 배타 임대(`controlEpoch`)로 관리한다. `input`의 `controlEpoch`가 없거나(`None`) 현재 임대 세대와 다르면 fail-closed로 거절(`stale_control_epoch`)한다.
- **모바일·로컬 서버 화면 정책 (소유자 결정).**
  - 모바일에서는 한 번에 활성 실행 화면 1개(`One device open`, `mobile_single`)만 연다. 기기 전환은 기존 스트림을 교체하거나 일시정지하며 시트·덮는 화면을 겹쳐 쌓지 않는다. 입력창 위 칩 문구(`docs/design/nara/mirror.js`)는 세션에 열린 화면 수를 함께 보여 줄 수 있다.
  - **다른 프로젝트의 로컬 서버 줄은 기존처럼 기본 시스템 브라우저에서 연다(§57).** 현재 활성 세션·에이전트 실행 화면만 Nara 앱 안에서 미러링한다.
- **보안 경계.**
  - `mobile:readonly`는 허용 프로젝트 활성 세션에 한해 조회·관측 전용 티켓(`canControl: false`) 발급·WS 구독(`watch`/`frame.ack`)만 허용하고, 생성·삭제·제어 획득(`control.claim`)·입력(`input`)은 `403 forbidden`으로 거절한다.
  - **프로젝트 범위 제한 모바일의 기기 생명주기 금지 (소유자 결정, #4345).** 허용 프로젝트로 제한된 휴대폰 세션(`is_restricted()`)은 접근 가능한 대화의 이미 켜진 허용 대상(검증된 Android `emulator-*` serial 또는 명시적 iOS 시뮬레이터 UDID)에만 연결한다. 새 기기 부팅과 전원 종료는 일반 기기 경로(`POST /api/qa/mobile/devices/:platform/:id/{boot,shutdown}`)와 대화 미러 경로(`POST /api/sessions/:sid/live-surfaces`의 `avd:<name>` 및 이름 기반 iOS `booted`/생략) 모두에서 공통 정책(`ensure_device_lifecycle_allowed`)으로 `403 forbidden` 거절하며 어떤 부작용(`adb` 프로브·에뮬레이터 실행·점유 생성)도 남기지 않는다. 기기 목록(`GET /api/qa/mobile/devices`)은 제한 세션의 꺼진 기기에 `canBoot: false`와 `bootBlockedReason`을 싣고, 무제한 세션의 꺼진 기기에는 `canBoot: true`를 싣는다. 무제한 세션도 기존 명시적 기기 권한·확인·허용 목록 검사를 거친다.
  - **Android `avd:<name>` 창 없는 부팅·점유·오류 계약 (#4345).** `POST /api/sessions/:sid/live-surfaces`가 `avd:<name>`을 받으면 미러링용 창 없는 모드(`-avd <name> -no-window -no-audio -no-boot-anim`)로 부팅하고, 일반 `POST /api/qa/mobile/devices/android/avd:<name>/boot`는 기본 `Normal`(`-avd <name>`)이며 명시적 `{"windowless": true}` 옵트인 시에만 창 없는 모드를 쓴다(응답의 `windowless: true`는 실제 `Launched` 시에만 포함하고 `alreadyRunning`·`alreadyBooting`을 구분한다). 부팅 완료 전 입력은 `device_booting`, 부팅 실패(비정상 조기 종료 포함)는 `boot_failed`, 부팅 시간 초과는 `boot_timeout`, 동일 AVD 다중 실행·식별 불가 에뮬레이터는 각각 `409 ambiguous_device`·`409 device_identity_unknown`, 종료 중인 기기·AVD는 `409 device_shutting_down`으로 거절한다. `emu kill` 성공 뒤에는 `adb devices -l`에서 serial이 사라질 때까지 짧게 확인한 뒤에만 pending 기록을 비운다. 미러 닫기(`X`/WS 종료/`DELETE /api/live-surfaces/:id`)는 보기·제어권·구독·점유만 해제하며 기기 전원 종료를 요청하지 않는다.
  - 모바일 세션 철회와 프로젝트 스코프(`allowed_project_ids`) 검사를 REST · WS 업그레이드 · 활성 스트림 전체에 강제한다.
  - 호스트 전체 화면·개인 브라우저·개인 기기 자동 연결을 금지한다.
  - 자격증명·로그인 벽·민감 인증 화면은 미러링을 중지(`sensitive_screen_redacted`)하고 호스트 클립보드 동기화를 금지한다.
  - 연결 끊김·세션 철회 시 잔여 프레임과 제어권을 즉시 폐기한다. `qa.mobile.activity`에는 영상 데이터와 세션 식별 정보를 넣지 않는다.

---

## 28. Desk 서버 기능 표지 (`capabilities`, ADR-0027)

이 표지는 Desk 서버가 클라이언트(웹, GPUI, iOS, Android)에게 "이 판의 서버가 할 수 있는가"를 알리는 장치다. §14의 kit 기능 표지(`afdesk/N`, `af`와 저장소 kit 사이)와 **층이 다르다.** 두 표지는 서로의 값을 읽거나 섞지 않는다.

- **거절.** 서버는 인증과 boot-hold 판정 뒤, 라우트 분기 앞에서 표의 "없음" 경로를 일하지 않고 거절한다. 본문은 `{"error":{"code":"capability_unavailable","message":…,"capability":"<id>","reason":"<사유>"}}`다. WebSocket 업그레이드 거절도 같은 본문을 싣는다. `capability`와 `reason`은 이 거절에만 붙고, 다른 오류 봉투(`{"error":{"code","message"}}`)는 바뀌지 않는다. 핸들러가 실행 중 조건으로 `capability_unavailable`을 낼 때도 두 필드를 싣는다.
- **사유(닫힌 집합).** `not_built`, `unsupported_platform`은 501, `missing_dependency`, `disabled`는 503이다. 클라이언트는 상태 코드가 아니라 `code`로 가른다.
- **알림.** `GET /api/snapshot`의 `"capabilities":{"schema":1,"items":{"<id>":{"state":"available"}|{"state":"unavailable","reason":…}},"os"?:string,"arch"?:string,"sshAttachEnabled"?:boolean}`. 거절과 알림은 같은 상태 값을 읽는다. `features`는 사용자 설정값이므로 그대로 둔다. `os`·`arch`·`sshAttachEnabled`는 호스트 실행 환경을 알리는 하위 호환 optional 메타다.
- **호스트 실행 능력 표지(`routes: []`, 스냅샷 전용).**
  - `host.managed_coding_worker`: Linux에서 `af` CLI가 사용 가능하고 Landlock ABI `>= 6`이 확인될 때만 `available`이다. Linux에서 `af` 부재 또는 Landlock ABI `< 6`(확인 실패 포함)이면 `missing_dependency`, 비-Linux면 `unsupported_platform`이다.
  - `host.mobile_qa`: 호스트 전체 모바일 QA 실행 가능 여부다. macOS에서 `adb`가 있거나 `xcrun --find simctl`이 성공할 때만(프로세스 내 1회 캐시) `available`, 둘 다 없으면 `missing_dependency`, 비-macOS면 `unsupported_platform`이다. 개별 QA 도구 파일(`adb`·`xcrun`) 존재만 확인하는 기존 `qa.mobile_tooling`과 구분한다.
- **클라이언트 규칙.** `items`에 id가 없거나 `schema`를 모르면 "없음"으로 본다.
- **iOS 시뮬레이터 고급 QA 기능 표지(#2353).** 기본 터치·텍스트 입력 표지 `qa.ios_simulator_input`과 별도로 스냅샷 전용 표지 `qa.ios_simulator_advanced`를 둔다. `GET /api/snapshot`의 `capabilities`(`schema: 1`)에는 `{"state":"unavailable","reason":"unsupported_platform"}`로 노출하며 Android 경로를 일괄 차단하지 않는다. Android 전용 고급 QA 작업 5종(`hierarchy`, `element-action`, `baseline`, `compare`, `framestats`)에 대한 유효한 iOS 요청(기존 검증상 `framestats`는 `package` 필수)은 HTTP `501` `capability_unavailable`(`capability: "qa.ios_simulator_advanced"`, `reason: "unsupported_platform"`)로 거절한다.
- **ADR-0035 §5 UI 숨김 표지(기본 `disabled`, `routes: []`).** 연결·실행기가 완성되기 전까지 클라이언트(웹·GPUI·모바일)가 화면에서 가리는 데 쓰는 표지 11종을 `CapabilityId`에 둔다(ADR-0027 `NotBuilt == 0` 래칫 준수): `bots.workflow_handoff_steps`, `bots.workflow_triggers_skills`, `bots.routine_run_once_on_wake`, `automations.extended_guards`, `af.stage_models`, `af.parallel_review`, `af.effort_max`, `af.unverified_start_models`, `sessions.pr_feedback`, `settings.utility_model`, `channels.webhook_bot_wake`. `bots.workflow_handoff_steps`, `automations.extended_guards`, `af.stage_models`, `af.parallel_review`, `af.effort_max`를 제외한 나머지 6종은 알림 전용으로 서버 라우트 동작과 저장 값을 바꾸지 않으며, `bots.routine_run_once_on_wake`가 꺼진 상태에서 웹 새 루틴 편집기의 기본 누락 실행 정책은 `"skip"`이다(기존 저장 루틴의 `"run_once_on_wake"` 값은 보존·유지). `automations.extended_guards`는 `routes: []`를 유지하며 `#2363` 이후 `available`이다: `overlapPolicy`는 `skip-if-running`·`queue`·`run-anyway`를 모두 허용하고(`queue`와 `skip-if-running`은 같은 `workKey`의 실행이 활성인 크론·이벤트 실행을 `overlap`으로 건너뛰고 기록한다. `queue`의 자동 대기 실행은 아직 없다), `maxConcurrent`는 유효 프로젝트별로 계산하며 웹·템플릿·임포트 기본값과 구분할 수 없는 `1`은 `run-anyway` 및 수동 `force`에서는 상한으로 막지 않는다(`2` 이상은 항상 강제). `maxPerDay`는 UTC 달력일 기준이며, `quietHours`는 기본 시간대로 프로젝트 시간대를 쓰고 일정·이벤트 실행에만 적용한다(수동 실행과 수동 대기 승격에는 미적용; 정지·`host_boot_hold`·전역 일시정지 중에는 조용한 시간 스킵 기록·대기 슬롯·`skip_next` 소비를 모두 수행하지 않으며, 활성 상태에서 `catchUpMissed=false`일 때 `quiet_hours`로 건너뛴 크론 슬롯은 `skipped` 실행으로 기록). 시작과 끝이 같은 `quietHours`는 빈 구간으로 본다. `catchUpMissed`는 겹쳐서 건너뛴 슬롯을 나중에 다시 실행하지 않으며, 비활성화된 시간과 제외된 프로젝트 기간·정지 기간을 다운타임으로 보지 않고 커서를 전진시키며, 대기 승격은 대기 행 자신을 뺀 겹침 정책과 대기 등록 주체의 권한(`ElevationGrant`)을 그대로 지키고 권한을 넓히지 않는다. `af.stage_models`, `af.parallel_review`, `af.effort_max`는 `routes: []`를 유지하되 해당 옵션 요청 시 검증된 CLI 프로브 결과로 조건부 `503 capability_unavailable` 게이트를 수행한다(`af.stage_models`와 `af.effort_max` 스냅샷은 프로브 결과를 따르며, `af.parallel_review`는 저장→재시작→실행→판정 검증 전까지 `disabled`를 유지한다). `af.unverified_start_models`는 #708(ADR-0035 §5.3) 뒤로 codex 관리 모드 모델 선택만 가린다. claude 모델 선택지는 이 표지와 무관하게 서버 조회 목록을 보인다(§30.7). 이 표지는 코어가 codex 관리 모드 워커의 비용을 관측하고(코어 §16.2 변경), 서버가 §30.7의 `managed_cost_unobserved` 거부를 거두고, 그 경로의 효과 여정이 통과한 뒤에만 `available`이 된다. 그 전에는 `disabled`다.
- **PR 피드백 확인함 1클릭 수정 턴 (`D28-C4`, `POST /api/inbox/:id/pr-feedback/fix`).** PR 피드백이 들어와도 서버는 무인 수정 턴을 자동으로 띄우지 않는다. 인증된 사람이 이 경로를 직접 누를 때만 연결된 대화에 수정 턴 하나를 보낸다.
  - **권한.** `desktop_owner`, 유효한 `ssh_attach`, `mobile:standard`만 부를 수 있다. `mobile:readonly`는 `403 forbidden`, 봇·자동화·외부 채널 등 비사람 호출자는 `403 owner_required`다. 프로젝트가 제한된 `mobile:standard`는 허용 범위 밖이거나 없는 항목·대화에 대해 동일하게 `404 inbox_item_not_found`를 돌려 존재 여부를 감춘다.
  - **실패 닫힘.** 대상은 `kind == "pr_review"`이고 `session_pr_feedback_deliveries` 행과 이어진 열린 항목이어야 한다(`409 not_pr_feedback_item`, `409 inbox_item_not_open`). `requestId`는 `trim()` 전 제어문자 검사·128자 상한을 통과해야 한다(`400 invalid_request_id`). `whenBusy`는 `queue`·`reject`·`steer`·`interrupt`만 허용한다(`400 invalid_when_busy`). `session_lock` 획득 뒤에도 활성 PR 연결(`409 pr_link_closed`), 보관·삭제되지 않은 대화·프로젝트(`409 session_archived`, `409 project_archived`), 활성 대화 상태(`409 session_not_active`), `previous_cli_unverified` 없음(`409 previous_cli_unverified`), `estop` 꺼짐(`403 estop_active`), 이전 PM 작업 시도 없음을 다시 검증한다.
  - **중복 방지·복구·재열기·원자성.** 선택 본문 `requestId` 또는 안정 피드백 지문(`repository`, `prNumber`, `headSha`, `category`, `reviewIds`, `commentIds`, `failingChecks`)과 확인함 회차(`attempts`)로 `pr-feedback-fix:<itemHash>:a<attempts>:<keyHash>` 형식의 `clientMessageId`를 만든다. 외부 일반 메시지·큐 경로는 예약 접두사 `pr-feedback-fix:`를 `400 invalid_client_message_id`로 거부한다. 항목별 잠금과 `session_lock` 안에서 같은 회차의 기존 수정 턴을 접두사(`pr-feedback-fix:<itemHash>:a<attempts>:`)로 먼저 찾는다. `open` 상태에서 이미 저장된 턴이 있으면(중간 실패 복구) `requestId`가 같거나 다르거나 없어도 새 턴을 만들지 않고 복구 요청의 `clientMessageId`를 `acceptedClientMessageIds`에 함께 기록한 뒤 확인함 마무리만 끝내고 `200 OK`(`duplicate: true`)를 돌려준다. 이미 `resolved` 된 항목은 같은 회차의 `acceptedClientMessageIds` 일치 요청 또는 `requestId` 생략 요청만 `200 OK`(`duplicate: true`)이고, 전혀 새로운 `requestId`는 `409 inbox_item_not_open`이다. `POST /api/inbox/:id/retry`로 항목을 다시 열어 `attempts`가 증가하면 새 회차로 새 수정 턴을 허용한다. 새 턴은 `202 Accepted`다. 응답 필드는 `ok`, `duplicate`, `inboxItem`, `clientMessageId`, `turn`, `isRunDoneTruth`(`false`)다. 확인함 `resolved` 전환, `summary_json.fixTurn` 갱신, `inbox.updated` 기록은 **하나의 DB 트랜잭션**으로 묶으며, 동시 `resolve`/`dismiss`가 먼저 닫아 갱신 행이 `0`건이면 `fixTurn`을 덮어쓰지 않고 `inbox.updated`도 중복 기록하지 않는다.
  - **외부 데이터 격리와 프로바이더 중립.** PR 제목, 검증·마스킹된 PR URL, 요약, 실패 체크, 리뷰, 댓글을 모두 비밀 마스킹·내포 래퍼 해제·크기 상한 뒤 단일 `AF_UNTRUSTED_WEB` 블록 **안쪽**에 넣어 신뢰할 수 없는 외부 데이터로 표시한다. 모든 프로바이더(`SupportedProvider::ALL`)에서 프로바이더 이름 분기 없이 동일하게 동작한다. `isRunDoneTruth`는 항상 `false`이며 `run.done`과 무관하다.
  - **Class A/B 경계와 끄기(Unship).** 사람 호출자 권한 검증·프로젝트 범위 anti-oracle `404`·`session_lock` 재검증·중복 방지/복구·단일 트랜잭션 확인함 갱신·`af` 원장 비간섭은 영구 코어(Class A)다. 반자동 수정 턴 프롬프트 조립과 `fix_turn` 헬퍼는 단일 삭제 가능 모듈(`session_pr_feedback::fix_turn`, Class B)에 격리한다. `AFDESK_B_OFF=1`이면 이 경로는 `503 capability_unavailable`(`capability: "sessions.pr_feedback"`, `reason: "disabled"`)로 닫히고 턴을 만들지 않는다. **Unship 조건**: [`ADR-0002`](../../docs/adr/0002-deletable-harness-working-bots-and-rust-core.md) §2.3 참조.
- **워크플로 위임 기능 표지(#2328).** `bots.workflow_handoff_steps`는 기본 `disabled`이며 공용 경로를 사용하는 `delegate_af` 실행과 승인 처리에서 서버가 조건부로 검사한다. `routes: []`를 유지한다. 클라이언트는 기능이 없거나 비활성이면 해당 실행 진입점을 숨긴다. 실행 가능한 `delegate_af` 단계를 포함한 워크플로는 실행 시작 요청 시(앞 단계의 부작용 실행 전) HTTP 503 `capability_unavailable`로 거절한다. 업그레이드 전부터 대기 중인 위임 인계의 승인 요청(`approved=true`)도 같은 503으로 거절한다. 오류에는 `capability: "bots.workflow_handoff_steps"`와 `reason: "disabled"`를 포함한다. 정의 조회·저장·안전 테스트, 일반 단계, 승인 거절, 취소는 이 조건으로 차단하지 않는다. 동일 실행 검증, 완료 봉인, 중복 방지, 재시작 복구, 취소 후 늦은 완료 거절, 클라이언트 호환 여정이 통과한 뒤에만 `available`로 변경한다.
- **소유자 승인 확장 기능 표지 (`#797#issuecomment-7665281267`, `NotBuilt == 0` 래칫 준수).** 아래 5종을 `CapabilityId`에 등록하며, 각 구현·검증이 완료되기 전까지 기본 상태는 `Unavailable(Disabled)`(`503 capability_unavailable`, `reason: "disabled"`)다:
  - `sessions.conversation_quote`(CR1, `#997`, §34): 정적 라우트 게이트(`GET /api/sessions/*/items/*/source`) + 공용 기존 경로 핸들러 조건 게이트(`GET /api/search/transcripts`는 `speaker` 지정 시에만, `POST /api/sessions/:id/messages`는 `quoteRefs` 지정 시에만 `503 capability_unavailable`; 미지정 일반 검색·전송은 그대로 허용).
  - `sessions.approved_recall`(CR2, `#997`, §34): 정적 라우트 게이트(`/api/recall/memories`·`/api/recall/memories/**`) + 공용 기존 경로 핸들러 조건 게이트(`POST /api/sessions/:id/messages`는 `excludeMemoryIds` 지정 시에만 `503 capability_unavailable`). **`#816`(`#968`)과 `#817`(`#993`, §26.4 오프라인 복원 잠금·묘비 보존 포함)이 모두 해결·`main` 병합·재검증되기 전까지 `available`로 열지 않는다.**
  - `sessions.starter_issues`(SC1, `#1007`, §35): 정적 라우트 게이트 `GET /api/projects/**/starter-issues` 최소 조회 경로.
  - `lsp.manager`, `lsp.bridge`(LS0, `#1015`, §36): 언어 중립 외부 LSP 수퍼바이저 및 읽기 전용 `afdesk_lsp` 브리지.
- **소유자 승인 확장 기능 표지 (`#1194#issuecomment-7689646955`, `#1193` Phase B 대안 A, `NotBuilt == 0` 래칫 준수).** 아래 3종을 `CapabilityId`에 등록하며, 서버 구현과 E2E 검증이 완료되기 전까지 기본 상태는 `Unavailable(Disabled)`(`503 capability_unavailable`, `reason: "disabled"`)다:
  - `projects.materials`(`CapabilityId::ProjectsMaterials`, B1, `#1194`, §46.1): 정적 라우트 게이트 `GET /api/projects/**/materials` 및 `GET /api/projects/**/materials/**`.
  - `sessions.material_ref_guard`(`CapabilityId::SessionsMaterialRefGuard`, B3, `#1194`, §46.2): 공용 기존 전송 경로 5종(`POST /api/sessions`, `POST /api/sessions/:id/messages`, `POST /api/orchestration/home/project-request`, `POST /api/bots/:id/messages`, `POST /api/bots/rooms/:roomId/messages` 및 별칭 `POST /api/rooms/:roomId/messages`) 핸들러 조건 게이트(`materialRef` 지정 시에만 `503 capability_unavailable`; `materialRef` 미지정 일반 전송은 무영향).
  - `bots.result_checklists`(`CapabilityId::BotsResultChecklists`, B2, `#1194`, §46.3): 정적 라우트 게이트 `GET /api/bots/**/result-checklists/**` 및 `PATCH /api/bots/**/result-checklists/**`.
- **철회 기억 복구 표지 (`#1420` 선택지 (가), §26.4, `NotBuilt == 0` 래칫 준수).** `bots.memory_restore_review`(`CapabilityId::BotsMemoryRestoreReview`)는 정적 라우트 게이트 `POST /api/bots/backups/memory-restore/preview`와 `POST /api/bots/backups/memory-restore/unforget`을 닫는다. 기본 상태는 `Unavailable(Disabled)`(`503 capability_unavailable`, `reason: "disabled"`)이며, 소유자 설정 `settings.json`의 `bots.memoryRestoreReview`가 `true`일 때만 `available`이다. Phase 2 화면이 나오기 전까지 클라이언트는 이 표지로 화면을 가린다.
- **예약 브라우저 경로와 온콜 모바일 임대 표지.** `/ws/browser-host`는 `/ws/browser`의 상태와 무관하게 지원하지 않으며 업그레이드를 열지 않는다. 미인증 요청에는 `401`을, 인증된 소유자 요청에는 `501`을 반환한다. 새 스냅숏 전용 `oncall.repro_mobile_lease` 표지는 `oncall.repro`의 가용성을 따른다. 클라이언트는 이 표지가 `available`이고 표면이 `android` 또는 `ios`일 때만 임대를 요청한다. 그 밖의 표면은 §27.7에 따라 계획만 허용한다.
- **직접 API 런타임 표지 (`#1386`, `#1394`, `#2418`, `#2421`, §26.6, `NotBuilt == 0` 래칫 준수).** 직접 API 런타임마다 표지 id 하나를 `CapabilityId`에 등록한다: `providers.anthropic_messages`(`anthropic-messages`), `providers.openai_responses`(`openai-responses`), `providers.google_generate_content`(`google-generate-content`). `routes: []`이며 2026-12-27 소유자 승인 실측 검증 완료(`claude-haiku-4-5`, `gpt-5.4-nano`, `gemini-3.5-flash-lite`)에 따라 세 표지는 기본 `Available`이다. **계정 등록과 키 저장 성공만으로 검증되지 않은 런타임이 열리지는 않는다.** 독립된 전송 구현·정수 비용 예약/정산/복구·호출별 정책 판정·전용 키 저장소·검증된 단가·승인을 모두 갖춘 런타임만 `available`이며, 승인 또는 검증된 단가가 없으면 `reason: "disabled"`, 필수 DB 원장·부팅 복구·전용 키 저장소에 접근할 수 없으면 `reason: "missing_dependency"`로 fail-closed(`503 capability_unavailable`)한다(§26.6). 해당 하네스의 바인딩 저장과 모델 호출 시작은 표지가 `available`일 때만 허용한다. 바인딩 저장은 §26.6의 저장 순서 (2)에서 `503 capability_unavailable`로 거절하고, 모델 호출 시작은 §30.2 순서 3에서 닫는다. 소유자 `httpEndpointHosts` 등록·개별 계정·봇 예산은 실행 조건으로 검사하며 표지 조건이 아니고, 호스트 미등록은 §26.6의 `409 direct_api_host_not_allowed`다. `items`에 이 표지 id가 없거나 모르는 런타임 id이면 "없음"으로 닫는다(클라이언트 규칙).
- **워크트리 정리 표지 (`#2358`, §16.3).** `POST /api/af/gc`는 요청한 run이 끝난 상태일 때만 `af gc --run <run>`을 한 번 호출한다. 코어가 이 명령을 지원하지 않으면 `af gc`를 호출하지 않고 `503 capability_unavailable`(`af.gc_run`, `missing_dependency`)를 반환한다. `af gc --apply`로 대체하지 않는다. 거절 코드 `409 run_not_ended`, `404 run_not_found`, `409 cleanup_unverified`, `409 pull_request_open`은 Desk HTTP 응답의 코드다. `af`의 종료 코드나 `pending`의 `why` 값을 뜻하지 않는다. `available`로 열기 전에는 격리 저장소에서 코어 명령이 종료된 run만 정리하고 진행 중이거나 무관한 run은 건드리지 않는지, 지원 전 요청은 변경 없이 거절하는지, 같은 대상을 다시 실행해도 안전한지를 검증한다.
- **개인 대화 말투 제안 표지 (`#1082` Phase 1 선택지 (가), §47, `NotBuilt == 0` 래칫 준수).** `personal_assist.reply_style`(`CapabilityId::PersonalAssistReplyStyle`)을 등록한다. 기본 상태는 `Unavailable(Disabled)`(`503 capability_unavailable`, `reason: "disabled"`)이며 정적 라우트 게이트는 `/api/personal-assist/**`(모든 메서드)다. §47.2.1의 출시 조건을 충족하기 전에는 설정으로 켤 수 없다. 충족한 뒤에도 설치 소유자가 직접 켜야 한다. `items`에 이 id가 없으면 클라이언트는 기존 초안만 유지한다.
- **개인 계정(#1999, §26.10).** PA02부터 `personal_assist.connector_read`, `personal_assist.web_read`, `personal_assist.web_handoff`, `personal_assist.device_query`, `personal_assist.action`을 해당 구현과 함께 등록한다. 기본은 `disabled`다. 지원하는 작업·플랫폼별 검증 후에만 연다. 열람 허용은 변경·인계를 포함하지 않는다. 꺼진 경로는 화면·직접 호출·워크플로에서 모두 닫는다. 소유자의 기존 연결 철회·자료 삭제는 유지한다. 구형 앱의 누락 필드는 동의로 간주하지 않는다.
  - 개인 계정 경로는 `/api/personal-connections` 아래에 둔다. 모든 메서드에서 다음 첫 경로 조각을 완전히 일치시킨다. `read`는 `connector_read`, `web`은 `web_read`, `handoff`는 `web_handoff`, `device`는 `device_query`, `actions`는 `action`이다. 각 표지의 접두사는 `personal_assist.`다. 인계에는 웹 조회 표지도 필요하다. 기기 응답은 PA16의 일회 요청에만 연결한다.
  - `/api/personal-assist/**`와 기존 `/api/connectors/**`의 정책을 재사용해 새 권한을 열지 않는다. 서버 내부 호출에도 같은 작업별 판정을 적용한다.
  - **판정 순서.** §7.6과 기존 기동 제한을 먼저 적용한다. Desk 인증 실패는 401이다. 인증 후 판정기와 라우터가 쿼리를 제외한 동일한 원본 경로에서 한 번만 만든 경로 조각을 공유한다. 개인 계정 경로는 등록된 메서드와 전체 경로만 허용한다. 고정 조각은 표와 대소문자가 같아야 한다. 식별자는 서버가 발급한 영숫자·밑줄·하이픈으로만 구성한다. 빈 조각, 끝 슬래시, 점 조각, 역슬래시, 퍼센트 인코딩은 허용하지 않는다. 별도 디코딩·경로 보정·다른 라우트로의 재시도 없이 미등록 조합과 함께 404로 끝낸다. 등록된 동작이면 기능 표지(꺼짐은 503 `capability_unavailable`) → 주체(권한 없음은 403) → 소유 관계(다른 소유자 또는 없음은 404) → 입력과 현재 권한 버전(§26.10) 순으로 검사한다.
  - **워크플로 조회 허용(#2037).** PA05에서 `personal_assist.connector_read`는 기본으로 꺼진다. §26.10의 유효한 워크플로 허용이 하나 이상 있으면 서버의 공통 표지를 연다. 실행은 개별 허용 범위와 일치할 때만 가능하다. 표지가 꺼져 있으면 503이다. 열려 있어도 인증한 실행 맥락이 없는 직접 조회는 403으로 거절한다. `PUT /api/personal-connections/workflow-permission`은 허용을 관리하는 전용 경로다. 이 관리 경로는 위 판정 순서에서 조회 기능 표지와 기존 조회 권한 검사만 제외한다. 인증·정확한 경로·로컬 소유자·소유 관계·입력을 확인한다. 허용할 때는 현재 정의와 계정 상태도 확인한다. 이 경로로 자료를 읽을 수 없다.
  - **로컬 철회 전용 경로.** PA02는 `DELETE /api/personal-connections/revoke/{connectionId}`를 등록한다. 위 다섯 기능 표지와 기존 동기화·발송 표지에 의존하지 않는다. 위 순서에서 기능 표지와 요청 당시 권한 버전의 일치 검사만 제외한다. 인증·경로·주체·원래 연결의 소유 관계와 입력 확인은 생략하지 않는다. 인증된 로컬 설치 소유자만 본인 연결을 철회하고 해당 연결의 개인 권한·기기 대기 요청·해당 연결 전용 비밀·웹 세션·캐시를 삭제한다. 읽기·변경·원격 로그아웃을 이 경로로 실행하지 않는다. 다른 연결이 쓰는 인증 정보와 중복 방지용 기록은 삭제하지 않는다. 권한이 동시에 바뀌어도 원래 연결의 접근을 먼저 차단한다. 버전 증가와 정리 대기 기록을 한 트랜잭션에 저장한다. 저장 실패를 성공으로 표시하지 않는다. 차단한 뒤에만 정리한다. 정리 실패 시 원래 소유자와 재사용하지 않는 연결 식별자, 정리 단계만 유지한다. 같은 소유자가 다시 요청하면 남은 정리만 재시도한다. 정리를 마친 뒤에는 최소한의 완료 기록으로 같은 요청에 같은 성공을 돌려준다. 새로 연결한 계정과 새 세션은 건드리지 않는다. 기존 `DELETE /api/connectors/{id}`도 소유자를 재검증하고 해당 개인 권한을 먼저 무효화한다. (§26.10, #1999 소유자 결정)
  - **개인 연결 관리(#2064).** PA08에서 `GET /api/personal-connections/management`와 `PUT /api/personal-connections/alias`를 등록한다. §26.10의 관리 동작에 한해 조회 기능 표지와 기존 조회 허용 검사만 제외한다. §7.6, 기동 제한과 긴급 중단을 유지한다. 인증 실패는 401, 등록되지 않은 조합은 404, 로컬 설치 소유자 외에는 403이다. 다른 소유자 또는 해제된 연결의 별칭 변경은 404, 오래된 버전은 409 `permission_changed`, 조회 본문과 잘못된 입력은 422로 거절한다. 두 경로에서 조회 허용을 변경하거나 외부 서비스를 호출할 수 없다.
  - **캘린더 조회 허용(#2059).** PA07부터 §26.10의 유효한 비공개 대화 `calendar.availability` 허용도 단독으로 `personal_assist.connector_read`를 연다. 이 작업의 허용과 실행은 같은 연결 종류와 동의를 확인한다. 마지막 유효한 허용이 사라지면 닫는다.
  - **비공개 대화 조회 허용(#2051).** PA06부터 §26.10의 유효한 워크플로 허용 또는 비공개 대화의 유효한 목록 허용이 있으면 `personal_assist.connector_read`를 연다. 마지막 허용이 사라지면 닫는다. 각각의 실행은 해당 범위의 권한만 사용한다. `PUT /api/personal-connections/chat-permission`은 인증·경로·소유자·소유 관계·입력을 검사한다. 첫 허용도 가능하도록 이 관리 경로는 `personal_assist.connector_read`와 기존 조회 허용 검사만 면제한다. 상위 기동 제한·긴급 중단·소유자 검사를 유지한다. 허용을 추가할 때 서버가 확인한 연결 버전과 활성 상태를 쓰기 트랜잭션 안에서 대조한다. 이미 철회됐거나 정리 대기 중인 연결에는 권한을 부여하지 않는다. 허용 변경과 버전 증가는 원자적으로 확정한다. 직접 조회와 일반 메시지 전송의 기존 규칙은 유지한다.
  - **Slack 허용 채널 조회(#2007, PA09).** PA09부터 로컬 설치 소유자는 `POST /api/personal-connections/slack-link`로 기존 Slack 봇 커넥터를 `auth.test`의 워크스페이스·봇 식별자와 대조해 개인 연결로 묶고, 비공개 대화의 `channel.history` 허용을 부여할 수 있다. 유효한 `channel.history` 허용도 단독으로 `personal_assist.connector_read`를 열며 마지막 유효한 허용이 사라지면 닫는다. `POST /api/personal-connections/slack-link`는 조회 기능 표지와 기존 조회 허용 검사만 제외하고 기동 제한·긴급 중단·로컬 소유자·소유 관계·입력을 유지한다. 봇 토큰 접근은 `authMode: "bot_token"`으로 구분하며 사용자 개인 로그인으로 표시하지 않는다. 관리 응답에는 워크스페이스·봇 식별 원문을 노출하지 않으며, 허용 목록 외 채널과 개인 메시지(`im`/`mpim`)는 차단한다.
  - **IMAP 개인 연결 묶기(#2877).** 로컬 설치 소유자는 `POST /api/personal-connections/imap-link`로 이미 `connected` 상태인 `imap_smtp` 커넥터를 실제 IMAP 로그인·메일함 조회로 검증한 뒤, 쓰기 트랜잭션 안에서 긴급 중단 세대·커넥터 상태·설정·자격증명 일치를 재검증하는 `link_verified_imap_account`로 개인 연결에 묶을 수 있다(검증 중 변경은 `409 permission_changed`, 이미 묶인 계정은 `409 already_linked`). `slack-link`와 같이 조회 기능 표지와 기존 조회 허용 검사만 제외하고 기동 제한·긴급 중단·로컬 소유자·소유 관계·호스트 제한·입력을 유지한다. 응답과 관리 조회는 `authMode: "app_password"`로 구분하며 비밀번호 원문을 노출하지 않는다.
  - **기기 일회 조회 허용(#2014).** PA16부터 `personal_assist.device_query`(`CapabilityId::PersonalDeviceQuery`)를 등록하고 `POST /api/personal-connections/device/query`, `GET /api/personal-connections/device/pending`, `POST /api/personal-connections/device/respond`, `POST /api/personal-connections/device/insert`, `POST /api/personal-connections/device/discovery`(§50.4)를 닫는다. 기본 상태는 `disabled`이며, 살아 있는 `mobile:standard` 기기 세션에 유효한 비공개 대화 조회 허용이 하나 이상 있을 때만 연다. 마지막 유효 허용이 사라지거나 기기 세션이 해제·만료되거나 긴급 중단되면 닫는다. 첫 허용과 기기 상태 보고를 위해 `PUT /api/personal-connections/device-permission`과 `PUT /api/personal-connections/device-presence`는 `personal_assist.device_query` 기능 표지 검사만 면제하며, 인증·경로·주체(`mobile:readonly` 차단)·소유자·기기 세션 검증은 유지한다.
- **다중 구독 로그인 및 선택형 CLI 자동 업데이트 표지 (`#1981`, `#1982`, §26.7·§32, `NotBuilt == 0` 래칫 준수).** 아래 두 표지를 `CapabilityId`에 등록한다. 기본 상태는 둘 다 `Unavailable(Disabled)`(`503 capability_unavailable`, `reason: "disabled"`)이며 `#1982` 계약 개정에서는 제품 실행을 켜지 않는다:
  - `providers.multi_account_login` (§26.7): 안전한 서버 계정 고정·신원 검증·수동 전환 구현(`#1983`, `#1985`–`#1987`)과 관리 UI(`#1989`) 검증이 완료된 뒤에만 `available`로 연다. 현행 모든 제공자와 향후 추가되는 제공자·모델에 `×2` 고정 상한 없이 동일한 능력 표(`officialLogin && identityVerification && isolatedMultiProfile`) 기준으로 N개 계정을 적용한다. 꺼진 동안 기존 단일 로그인과 수동 단일 계정 경로는 유지하며 다중 프로필 추가·전환 UI는 숨긴다.
  - `providers.cli_auto_update` (§32): 기존 수동 갱신 표지 `providers.cli_update`와 분리한다. 공식 최신 버전 조회·설치 결과 판정(`#1984`), 유휴 자동 설치 스케줄러(`#1988`), 동의·복구 UI(`#1990`) 검증이 완료된 뒤에만 `available`로 연다. 표지가 `available`이 되어도 CLI별 소유자 동의 기본값은 항상 `false`다. `items`에 이 id가 없으면 클라이언트는 자동 업데이트 토글을 노출하지 않는다.
- **에이전트 설정 hooks·skills 읽기 전용 표지.** `GET /api/agent-config/hooks`와 `GET /api/agent-config/skills`는 읽기 전용 목록이다. 스냅숏 전용 표지 `agent_config.hooks_skills_write`는 `unavailable`(`disabled`)다. 인증된 `POST /api/agent-config/hooks`, `POST /api/agent-config/hooks/diff`, `POST /api/agent-config/skills`, `POST /api/agent-config/skills/diff`는 `501 read_only_config`를 반환한다. `agent_config.diff`는 `GET /api/agent-config/diff`를 뜻하며 hooks·skills 편집을 뜻하지 않는다.
- **옵트인 설정 우선순위와 읽기 전용 사전 탐색 (`#2371`, `ADR-0037`).** `capabilities.schema`는 `1`을 유지하고 새 표지 ID나 `available` 항목 내부 메타데이터를 추가하지 않는다. 설정 우선순위, `GET /api/settings/feature-status`, `GET /api/lsp/status` 확장 필드(`R-06`), `POST /api/personal-connections/device/discovery`(`R-07`)는 §50을 따른다.
- **고객 프로젝트 완료 검사 표지 (`#2525`, `ADR-0038`, §51.8, `NotBuilt == 0` 래칫 준수).** `sessions.completion_checks`(`CapabilityId::SessionsCompletionChecks`)를 등록한다. 기본 상태는 `Unavailable(Disabled)`(`503 capability_unavailable`, `reason: "disabled"`)이며 정적 라우트 게이트는 `GET`/`PUT /api/projects/*/completion-checks`다(`DELETE /api/projects/*/completion-checks`는 표지가 `disabled`일 때도 소유자가 기존 승인을 철회할 수 있도록 게이트 예외다). `#2526` 서버 구현과 네 앱(`#2547`–`#2550`) 결과 표시 검증이 끝날 때까지 `disabled`를 유지한다. `capabilities.schema`는 `1`을 유지한다.
- **배포 뒤 감시 표지 (`#2566`, §52.5, `NotBuilt == 0` 래칫 준수).** `factory.regression_watch`(`CapabilityId::FactoryRegressionWatch`)를 `#2568`이 등록한다. 기본 상태는 `Unavailable(Disabled)`(`503 capability_unavailable`, `reason: "disabled"`)다. 새 라우트가 없으므로 정적 라우트 게이트는 없다. `limits`를 저장하는 두 경로의 핸들러가 `postMergeWatch.enabled: true`일 때만 이 표지를 본다. 여는 조건은 §52.5를 따른다. `capabilities.schema`는 `1`을 유지한다.
- **PM 작업 세션 표지 (`#2631`, `#4710`, §54.8, `NotBuilt == 0` 래칫 준수).** `sessions.pm_work_tasks`(`CapabilityId::SessionsPmWorkTasks`)를 등록한다. **2026-12-31 소유자 결정(`#4710`)**에 따라 가공 전 영속 설정(`try_read_persisted_settings_json`)이 정상이고 `sessions` 또는 `sessions.pmWorkTasks`가 빠져 있을 때(새 설치 `NotFound` 포함) 기본 `Available`이다. `default_settings_json()`에 키를 강제로 쓰지 않는다. 명시적 `false`, 비불리언 `pmWorkTasks`, 비객체 `sessions`, 비객체 루트, 읽기·파싱·검증 실패, 실행 근거 부재(`data_dir` 없음)에서는 `Unavailable(Disabled)`(`503 capability_unavailable`, `reason: "disabled"`)로 닫는다. 프로브와 실행 경로는 같은 가공 전 영속 설정 경계를 읽는다. 정적 라우트 게이트는 `/api/sessions/*/work-tasks`와 그 아래다. 꺼져 있으면 `plan_slices`의 새 필드를 거절하고 작업 세션의 새 턴은 0회다. `capabilities.schema`는 `1`을 유지한다.
- **직접 확인 표지(#3223).** `sessions.human_checks`를 등록한다. 기본은 `Unavailable(Disabled)`이며 정적 라우트 게이트는 `POST /api/sessions/*/human-checks`다. 서버와 웹 검증이 끝나면 연다. `items`에 없으면 앱은 화면을 숨긴다.
- 실제 실행기가 연결되지 않은 스튜디오 세션은 status: "running"으로 저장·반환하지 않고 미실행 상태를 내려 주며, 화면은 서버 상태만 그대로 표시한다.
- **인라인 시각 보고서 표지 (D17 S0, §37 제9~10항, `NotBuilt == 0` 래칫 준수).** `sessions.inline_reports`(`CapabilityId::SessionsInlineReports`)를 등록한다. 기본 상태는 `Unavailable(Disabled)`(`503 capability_unavailable`, `reason: "disabled"`)이며 새 HTTP 라우트가 없으므로 `routes: []`다. `afdesk_report` MCP 연결과 `render_report` 호출만 이 표지로 게이트한다. 꺼져 있어도 이미 DB에 저장된 `report.v1` 기록의 읽기 전용 표시와 재생은 막지 않는다. 같은 실제 서버로 Web·Mac GPUI·Android·iOS 4앱 통합 검증을 통과한 뒤에만 `available`로 연다. `capabilities.schema`는 `1`을 유지한다.
- **통합 앱 내 실시간 미러링 표지 (D21 S0/S4/S5, §27.8, `NotBuilt == 0` 래칫 준수).** `live.surface`, `live.android`, `live.ios`, `live.chrome`, `live.remote_control` 5종을 등록한다(공용 키 상수는 `af-protocol::live_surface`, `routes: []`). 각 표지는 호스트 실행 환경 프로브 결과에 따라 노출한다: `live.chrome`은 헤드리스 브라우저 바이너리 존재 시 `Available`(없으면 `MissingDependency`), `live.ios`는 macOS에서 `xcrun --find simctl` 성공 시 `Available`(비-macOS `UnsupportedPlatform`, 미설치 `MissingDependency`), `live.android`는 실행 가능한 `adb` 존재 시 `Available`(없으면 `MissingDependency`)다. `live.surface`는 세 플랫폼 중 하나 이상이 `Available`일 때, `live.remote_control`은 실제 입력 가능한 대상이 하나 이상(`live.chrome`, `live.android`, 또는 `idb`가 함께 설치된 `live.ios`)일 때만 `Available`이다. 시뮬레이터/에뮬레이터 프로브는 기동 시 비차단 프리워밍하며 타임아웃은 `false`로 캐시하지 않는다. `POST /api/sessions/:sid/live-surfaces` 생성 시 `live.surface` 및 대상 플랫폼 표지 미가용은 `503`/`501 capability_unavailable`로, Chrome `url` 스킴/SSRF 위반·Android `targetId` 누락/형식 위반·iOS UDID 형식 위반은 `400`으로 사전 거절하며, iOS `"booted"`/`None`은 구체적 부팅 UDID로 해석해 단일 점유(`409 in_use`)를 강제한다. 표지가 열려도 `mobile:readonly`의 원격 조작·입력은 항상 `403 forbidden`이며, 민감 화면·기기 잠금 감지 시(Chrome URL/DOM 검사, Android `dumpsys window` 잠금·포커스 `FLAG_SECURE` 검사, iOS 캡처 실패 오류 메시지 표지 기반) 자동으로 `sensitive_screen_redacted`·`device_locked`로 전환해 프레임 발행을 중단하고 제한 해제 시 `Live`로 자동 복귀한다. 전환 기간 동안 `/ws/browser`의 기존 가용성 정책은 유지한다. `capabilities.schema`는 `1`을 유지한다.
- **대표 PM 자율 위임 예약 표지 (D22 Option A, `ADR-0041`).** 기능 표지 ID `"sessions.pm_auto_delegation"`을 예약한다(`routes: []`, 기본 상태 `Unavailable(Disabled)`). 기존 `sessions.pm_work_tasks`(§54.8)와는 별도 표지다. S0-Contract 단계에서는 아직 `CapabilityId`에 등록하지 않으며, 후속 `D22 S2b`에서 타입 생성과 함께 등록해 게이트 릴리스 전까지 `disabled`로 유지한다. `capabilities.schema`는 `1`을 유지한다.
- **자율 Todo 수명주기 표지 유보 (D23 S0 + S1C, `ADR-0042`).** S0 + S1C 계약 단계에서는 새 `CapabilityId`를 `capabilities.rs`에 등록하지 않는다. 런타임 배선 시 등록하며 `capabilities.schema`는 `1`을 유지한다.
- **결과물 표지(#3224).** `sessions.results`를 등록한다. `routes: []`다. 기본은 `Unavailable(Disabled)`이며 서버와 웹 검증이 끝나면 연다. 기존 `/api/artifacts`는 이 표지로 닫지 않는다. `items`에 없으면 앱은 대화의 `결과`를 숨긴다. `AFDESK_B_OFF=1`이어도 읽기는 열어 둔다.
- **프로젝트 용도·범위 표지 (`P0-00b`, `ADR-0043`).** `projects.modes`(`available` / `unavailable`, `capabilities.schema` `1` 유지)를 둔다. 네 앱(웹, Mac GPUI, iOS, Android)은 `capabilities.items["projects.modes"].state === "available"`일 때만 일반 빈 프로젝트 생성과 `projectMode`·`codeScopeGlobs` 편집을 노출하고 요청한다. 구버전 서버(표지 부재 또는 모르는 스키마)나 `unavailable`에서는 기존 코딩 빈 프로젝트 생성만 유지한다. 표지나 용도 값이 없거나 알 수 없으면 새 기능을 닫고 `isGitRepo` 기본값으로 새 권한을 추정하지 않는다.
- **프로젝트 개선 보고서·독립 반증·선택 승인 표지 (`P0-05`·`P0-06`, `ADR-0043`).** `bots.project_improvement`(`CapabilityId::BotsProjectImprovement`, `capabilities.schema` `1` 유지)는 `POST /api/projects/*/self-improvement/reports`, `GET /api/projects/*/self-improvement/reports/*`, `POST /api/projects/*/self-improvement/reports/*/refute`를 닫는다. 별도 설정 체계를 만들지 않고 기존 `settings.json`의 `selfImprovement.enabled`가 `true`일 때만 `available`이며 기본값은 `Unavailable(Disabled)`(`503 capability_unavailable`, `reason: "disabled"`)다. `bots.project_improvement_handoff`(`CapabilityId::BotsProjectImprovementHandoff`)는 `POST /api/projects/*/self-improvement/reports/*/select`를 닫으며 `P0-06` 구현·검증이 끝날 때까지 `Unavailable(Disabled)`로 유지한다. `AFDESK_B_OFF=1`은 Class A/J 검증을 끄지 않는다.
- **영지식 E2EE 원격 중계 예약 표지 (`remote.encrypted`, `R0-03`, `ADR-0044`).** Phase 1 서버(`R1`) 구현·검증이 끝날 때까지 계획된 표지 `remote.encrypted`(`routes: []`, `capabilities.schema` `1` 유지, 기존 `CapabilityId` `<domain>.<feature>` 규약)는 fail-closed `Unavailable(Disabled)`(`503 capability_unavailable`, `reason: "disabled"`)로 예약한다. `items`에 이 표지가 없거나 `unavailable`이면 네 앱은 `encrypted-remote` 옵트인을 노출하지 않고 기존 `tailscale-remote`·`ssh-attach` 경로만 유지한다. `AFDESK_B_OFF=1`은 Class A 암호화·인증·철회 경계를 약화하지 않는다. 하이브리드 멀티호스트용 후속 서버 표지(`workers.remote_execution`, `workers.hybrid_dispatch`, `workers.remote_mobile_qa`, `workers.remote_live_surface`)는 별도 `H0`–`H3` 단계에서 같은 fail-closed 규칙으로 등록하며, 실행 노드별 `WorkerCapabilities`는 본 절의 서버 표지와 분리한다.
- **음성 인식 목적지 명시 검사 표지 (`voice.stt_explicit_engine`, `#4732`, `#4733`, §29, `NotBuilt == 0` 래칫 준수).** 스냅샷 전용 표지 `voice.stt_explicit_engine`(`CapabilityId::VoiceSttExplicitEngine`, `routes: []`, `capabilities.schema` `1` 유지)을 예약한다. `#4733` 서버 구현과 모의 제공자 6조건 검증이 완료되기 전에는 미등록/`Unavailable(Disabled)`이며, 완료 후 `voice.speech`가 `Available`일 때 함께 `Available`이 된다(`voice.speech`가 `Unavailable`이면 그 사유를 따른다). 구형 서버(`items` 부재)는 목적지 생략 검사 미적용으로 간주한다. `AFDESK_B_OFF=1`은 Class A 목적지 검사와 폴백 차단을 끄지 않는다.
- **일시 오류 재시도·한도 후 정책 분리 및 초기화 알림 표지 (`sessions.limit_resume_policy` · `sessions.limit_reset_notify`, `#4737`, `#4738`, `#4739`, `#4740`, §30.1, `NotBuilt == 0` 래칫 준수).** 스냅샷 표지 두 개를 등록한다(`capabilities.schema` `1` 유지, 기본 `Unavailable(Disabled)`):
  - `sessions.limit_resume_policy`(`CapabilityId::SessionsLimitResumePolicy`, `routes: []`): `#4738`에서 일시 오류 재시도(`sessions.autoRetry`)와 한도 후 동작(`sessions.limitResumeMode`) 분리, 6상태 해석표·구버전 쓰기 차단·롤백 동의 일관성·실행 직전 재검증 구현과 검증을 마친 뒤 `Available`로 연다.
  - `sessions.limit_reset_notify`(`CapabilityId::SessionsLimitResetNotify`, 미구현 단계 `routes: []`, `#4739` 라우트 도입 시 `POST /api/sessions/*/limit-resume/cancel`과 `POST /api/sessions/*/limit-resume/change` 두 단건 예약 경로를 게이트): `#4739`에서 한도 초기화 알림 예약(`session_limit_notifications`), `limitNotification` 응답, 확인함·허용 채널 1회 발송, 이번 예약 1건 취소·변경 및 늦은 요청 `409` 구현과 검증을 모두 마친 뒤에만 `Available`로 연다.
  - 구버전 앱에는 실제 자동 실행 예약만 `limitResume`으로 노출하고, 알림 예약(`limitNotification`)은 `sessions.limit_reset_notify`를 지원하는 앱에만 보인다. 클라이언트는 두 표지가 모두 `available`일 때만 3선택(직접 계속·알림만·자동 계속)과 이번 예약 취소·변경 전체 UI(`#4740`, `ADR-0008 §3.5` 별도 승인)를 노출한다. 표지가 없거나 `unavailable`인 구형·전환기 서버에서는 `#4730` 안내와 서버가 지원하는 조작만 노출한다. `AFDESK_B_OFF=1`은 Class A 권한 분리·읽기 실패 보류·자동 권한 확대 차단·알림 전용 실행 `0`건 불변식을 끄지 않는다.
- **대화 예약 표지 (`sessions.schedules`, `#5230`, §61).** 데이터베이스와 데이터 폴더가 있으면 `available`이다. 없으면 `disabled`이고 §61의 경로는 `503 capability_unavailable`이다. 앱은 이 표지가 `available`일 때만 대화 예약 화면을 보인다.
- **일반 대화 완료 알림 분류 표지 (`notifications.turn_completed_category`, `#4741`, §7.6, `NotBuilt == 0` 래칫 준수).** 스냅샷 전용 표지 `notifications.turn_completed_category`(`CapabilityId::NotificationsTurnCompletedCategory`, `routes: []`, `capabilities.schema` `1` 유지)를 등록해 서버가 독립 영속 키 `notifications.categories.turn_completed` 저장·소비와 기존 `needs_you` 호환 규칙을 지원함을 알린다. 새 라우트나 권한/인증 정책을 추가하지 않으며 기본 상태는 `Available`이다. 구형 서버(`items` 부재)에서는 클라이언트가 이 키를 지원하지 않는 것으로 본다.
- **U18 워크플로 시범 실행·자동 수정 표지 (`#5286`, §26.1, `ADR-0033`, `capabilities.schema` `1` 유지, `NotBuilt == 0` 래칫 준수).** 아래 표지 3종을 예약한다. 표지가 누락되거나 `unavailable`이면 클라이언트는 기존 화면을 유지하고 서버 라우트는 fail-closed(`503 capability_unavailable`)로 닫는다.
  - `bots.workflow_trials`: 시범 실행 경로(`/api/bots/*/workflow-trials` 및 `/api/bots/*/workflow-trials/**`) 가용 여부. Stage 1 서버 구현·검증 완료 전까지 미등록/`Unavailable(Disabled)`이다.
  - `bots.workflow_trial_repair`: 작성 때 모델 기반 초안·정의 수정(`workflow_trial/assist.rs`, Class B). 기본값은 `Unavailable(Disabled)`이며 `ADR-0033` Tier 1(`30회 / 30만 토큰`) 통과 후에도 Tier 2 확대 실측(`최대 388회` 또는 실사용 `30건`) 관문 통과 전까지 자동으로 켜지 않는다.
  - `bots.workflow_bounded_repair`: 운영 실행 중 안쪽 제한 ReAct 모델 수정(`bounded_repair`, Class B). 기본값은 `Unavailable(Disabled)`이며 `ADR-0033` Tier 1(`30회 / 30만 토큰`) 통과 후에도 Tier 2 확대 실측(`최대 388회` 또는 실사용 `30건`) 관문 통과 전까지 자동으로 켜지 않는다.

### 28.1 프로바이더 설명자 필드 (`providers[]`, `runner.providers[].capabilities`, `runner.providers[].models[]`, ADR-0013 §2.2)

서버는 프로바이더 차이를 아래 필드로 보낸다. 클라이언트는 프로바이더 이름이나 모델 이름으로 이 차이를 판단하지 않는다. 필드는 추가만 하며 `capabilities.schema`는 `1`을 유지한다.

| 위치 | 필드 | 값 | 뜻 |
|---|---|---|---|
| `providers[]` | `limitScope` | `account`, `account_and_model` | 한도 창이 계정 전체만 막는지, 일부 모델만 막는 창도 있는지 |
| `providers[]` | `usageMode` | `per_turn_delta`, `cumulative_thread`, `deduplicated_acp_session` | 턴 사용량 보고가 이번 턴 값인지, 대화 누적값인지, ACP 세션에서 중복을 뺀 값인지 |
| `providers[]` | `usageTokens.inputIncludesCacheWrites` | 불리언 | 입력 토큰에 캐시 쓰기 토큰이 이미 들어 있는지 |
| `providers[]` | `usageTokens.reasoningOutsideOutput` | 불리언 | 추론 토큰이 출력 토큰에 들어 있지 않아 따로 더해야 하는지 |
| `providers[]` | `minUsageIntervalSecs` | 초(정수) | 같은 계정의 사용량을 다시 조회하기까지 기다릴 최소 시간 |
| `providers[].capabilities` | `interactiveQuestion` | 불리언 | 실행 중 사용자에게 질문하고 답을 받는지 |
| `providers[].capabilities` | `subagentStop` | 불리언 | 하위 에이전트 하나만 멈출 수 있는지. 설치된 CLI 판에 따라 실행 때 더 좁아질 수 있다 |
| `providers[].capabilities` | `historyHide` | 불리언 | CLI가 가진 대화 기록을 숨길 수 있는지 |
| `providers[].capabilities` | `hooks` | 불리언 | 훅 설정을 읽어 보여줄 수 있는지. 어댑터의 `HookSpec` 선언으로 모든 제공자를 순회해 각 제공자의 고유 훅 파일만 읽으며(`claude`: `.claude/settings.json`·`.claude/settings.local.json`, `codex`: `.codex/hooks.json`·`.codex/config.toml`, `agy`: `.gemini/config/hooks.json`·`.agents/hooks.json`, `grok`: `.grok/hooks/*.json`·`.grok/config.toml`), 호환 경로의 중복 항목은 복제하지 않고 `O_NOFOLLOW`·조상 심볼릭 링크 거부·단일 링크(`nlink == 1`)·사후 `(dev, ino)` 재검증·TOML 오류 줄 비노출·비밀 마스킹을 적용한다 (`#5006`) |
| `providers[].capabilities` | `skillSwitches` | 불리언 | 스킬을 하나씩 켜고 끌 수 있는지 |
| `providers[].capabilities` | `mcpSse` | 불리언 | CLI가 SSE 방식 MCP 서버에 직접 연결하는지. CLI 자체 설정에 SSE를 쓸 수 있는지 고를 때 본다. 서버가 바꿔 주는 경우(§30.5)는 `false`다 |
| `providers[].capabilities` | `mcpSseInstalls` | 불리언 | 마켓플레이스에 등록한 SSE 방식 MCP 서버를 턴에 붙일 수 있는지. 직접 연결과 서버가 바꿔 주는 경우(§30.5)가 `true`다 |
| `providers[].capabilities` | `visualDecision` | `every_model`, `listed_models`, `unsupported` | 화면을 보고 다음 동작을 고를 수 있는 모델의 범위 (`#5005`: 네 제공자 모두 `every_model`. `boxing_decision`은 별도 설명자 필드로 구분하며, `TurnOutput::AcpEvents` 답 글 형식 검사는 Class B 보완으로 `AFDESK_B_OFF=1`·`AF_B_OFF=1`에서 닫힌다. `promptCapabilities.image != true`이거나 미지원 모델이면 스폰·프롬프트 전에 그림을 볼 수 있는 모델을 안내하고, 응답 형식 오류 시 재호출 0회로 사용자 선택으로 넘긴다) |
| `runner.providers[].capabilities` | `approvals` | 불리언 | 실행 중 도구 승인을 물어보고 답을 받을 수 있는지 (`Capabilities::live_tool_approval`에서 도출. `auto_edit_tool_approval`이 `true`여도 `live_tool_approval`이 전제다) |
| `runner.providers[].capabilities` | `vendorHistory` | 불리언 | CLI 자체 앱 목록에서 이 서버가 시작한 대화를 숨길 수 있는지 (`Capabilities::history_hide`에서 도출. `providers[].capabilities.historyHide`와 같은 원천 필드다) |
| `runner.providers[].models[]` | `contextWindow` | 토큰 수(정수) | 모델의 문맥 크기. CLI가 보고한 값이 서버 표보다 우선한다 |
| `runner.providers[].models[]` | `family` | 문자열 | 모델 계열. 프로바이더와 무관하다 |
| `runner.providers[].models[]` | `visualDecision` | 불리언 | 이 프로바이더에서 이 모델이 화면 판단을 할 수 있는지 |
| `runner.providers[].models[]` | `orchestration` | 객체(선택, D22 `ADR-0041`) | 모델별 자율 조사 오케스트레이션 능력. `mode`(`native_swarm` \| `native_subagents` \| `single_agent_harness_eligible` \| `unknown`), `evidence`(`live_model` \| `verified_descriptor` \| `candidate` \| `unknown`), `nativeControl`(필수 5종 + 선택 1종 불리언, 기본 `false`), `hostChannelAvailable`, `maxChildren`, `maxDepth`. 누락·미지 값은 `unknown`으로 fail-closed한다 |

- **모르는 값.** 서버가 문맥 크기나 계열을 모르면 필드를 생략한다. `null`이나 추측값을 보내지 않는다. 클라이언트는 필드가 없거나 값을 모르면 그 기능이 없는 것으로 보고, 이름으로 되짚어 추측하지 않는다.
- **예전 앱.** 예전 앱은 모르는 필드를 무시한다. 앱이 모르는 `id`의 프로바이더는 서버가 보낸 `displayName`으로 보여준다.
- **소비처 교체 전 (`#2590`, `#2591`).** `#2587`은 이 필드들의 이름·뜻·스냅샷 송출만 고정한다. 사용량·한도 소비처 교체는 `#2590`, 실행·기록 숨김(`historyHide`)·훅·스킬 등 서버 소비처 교체와 기능 이름 거절 문구 통일은 `#2591`이 맡는다.
- **한도 창의 모델 범위.** 모델 하나에만 걸리는 한도 창은 `modelScope`(모델 이름에 들어 있는 낱말, 예: `opus`)로 표시한다. 계정 전체 창이면 필드를 생략한다. 이 필드의 이름과 뜻만 여기서 정한다. 사용량 응답에 싣는 일은 `#2590`이 맡는다.
- **거절.** 설명자가 없다고 한 기능을 요청받으면 서버는 그 기능의 이름을 담아 거절한다. 다른 프로바이더나 다른 모델로 조용히 바꾸지 않는다. 기존 라우트(예: `historyHide`)의 거절 문구 통일은 소비처 교체 전이며 `#2591`이 맡는다.
- **턴별 PM 자율 위임 요약 필드 (D22 Option A, `ADR-0041`).** PM 턴 결정 요약은 모델 서술자 `orchestration`과 분리해 `executionMode`(`direct_only` \| `native_exclusive` \| `host_exclusive` \| `denied`), `reason`(`native_verified` \| `host_harness_verified` \| `unknown_capability` \| `binding_changed` \| `native_uncontrolled` \| `budget_unavailable` \| `policy_denied` \| `host_harness_disabled` \| `explicit_direct_only` \| `unknown`), `observability`(`observable` \| `unobservable` \| `unknown`), `cancelScope`(`individual_and_turn` \| `turn_only` \| `none` \| `unknown`), `nativeSpawnEnabled`, `deskSpawnEnabled`, `childAutonomyCap`, `activeChildren`을 따로 기록한다. 미지 `reason`·`observability`·`cancelScope`는 `unknown`으로 해석한다. (`host_harness_disabled`는 `AFDESK_B_OFF=1` 등 호스트 보완 비활성으로 `host_exclusive`를 닫을 때 반환한다. `af-protocol` Class A 공개 와이어에 내부 `class_b` 용어를 두지 않는다.)
- **자율 Todo 추적 능력 서술자 (`todoTracking`, D23 S0 + S1C, `ADR-0042`).** 프로바이더 이름 분기(`ADR-0013 §2.8`) 없이 `TodoTrackingCapability`(`nativeAvailability`: `available` \| `unavailable` \| `unknown`, `captureKind`: `snapshot` \| `delta` \| `none`, `canDisableNative`: 불리언, `scopedMcp`: 불리언)로 `resolve_todo_tracking_mode`를 결정한다. 누락·미지 값은 `unknown`/`none`으로 fail-closed하며 `observe_only`로 닫는다. 호스트 보완 비활성(`AFDESK_B_OFF=1`) 시 와이어 사유는 `host_harness_disabled`다(`af-protocol` 공개 와이어에 내부 `class_b` 용어 금지).

---

## 29. 로컬 음성 엔진(STT/TTS)과 음성 요약 (`G-55`)

이 절은 `Capability::VoiceSpeech`(`voice.speech`)와 `Capability::VoiceLocalStt`(`voice.local_stt`)의 로컬 음성 처리 및 선택적 클라우드 위임 경계를 정한다. `af` 원장·중단 프로토콜과는 독립이며 유료 모델 호출이나 기본 외부 네트워크 전송 없이 로컬에서 닫힌 상태로 동작한다.

- **기능 표지 승격.** `studio.rs`에서 `voice.speech`(`POST /api/stt`, `POST /api/tts`, `GET /api/voice/voices`, `POST /api/utility/speech-summary`)와 `voice.local_stt`(`GET /api/voice/local`, `POST /api/voice/local/models/:id/download`, `DELETE /api/voice/local/models/:id`)를 `Available`로 둔다.
- **로컬 Whisper (`whisper-cli`) SHA-256 검증 및 Fail-Closed.**
  - `whisper-cli` 실행 파일과 GGML 모델(`tiny`, `tiny.en`, `base`, `base.en`, `small`, `small.en`)은 바이트 크기와 64자리 **SHA-256** 다이제스트가 고정되어야 한다.
  - 다운로드 완료 직후와 `POST /api/stt?engine=local` 실행 직전 모두 디스크 파일의 SHA-256을 검증한다. 핀이 없거나(`AFDESK_WHISPER_CLI_BIN` 단독 설정 포함) 해시·크기가 어긋나면 `.partial`·대상 실행을 즉시 중단하고 `failed` 상태와 `503` 오류(`local_unavailable`, `local_runtime_checksum_mismatch`, `local_model_checksum_mismatch`)로 거절하며 `whisper-cli`를 절대 실행하지 않는다.
  - 허용 목록에 없는 `:id`와 경로 탈출 문자는 `400 unknown_model`로 거절한다.
- **로컬 오디오 변환 및 음성 합성 (macOS `say` / `afconvert`).**
  - `POST /api/stt?engine=local`은 최대 `25 MiB`의 원시 오디오 또는 `multipart/form-data` `file` 필드를 받아 16 kHz 모노 16-bit PCM WAV(`0.1s` 이상 `120s` 이하)로 검증한다. 비표준 오디오는 macOS `afconvert`(`-f WAVE -d LEI16@16000 -c 1`)로 변환한 뒤 다시 WAV 검증을 통과한 경우에만 `whisper-cli`를 실행한다.
  - `GET /api/voice/voices`는 로컬 `say -v '?'` 음성 목록(또는 `elevenlabs.apiKey` 설정 시 해당 엔진 목록)을 반환하고, `POST /api/tts`는 `text`(`1..=5000`자)와 안전한 `voiceId`(선행 `-`·경로 구분자·제어문자 차단)를 검증해 로컬 `say` + `afconvert`(`audio/wav`) 또는 설정된 클라우드 엔진으로 음성을 생성한다.
- **음성 요약 및 비밀 격리.**
  - `POST /api/utility/speech-summary`는 최대 `200,000`자 마크다운 입력에서 코드 블록과 마크다운 표기를 제거하고 `220`자·최대 `2`문장 이내로 정리해 `{ text, source: "plain" }`을 반환한다(유료 모델 호출 0건).
  - 모든 외부 자식 프로세스(`whisper-cli`, `say`, `afconvert`, `curl`)는 Vault 환경변수(`AFDESK_VAULT_KEY` 등)를 제거하고 제한된 시간 안에 실행하며, 클라우드 API 키(`elevenlabs.apiKey`, `openai.apiKey`)는 `ServerVault`에서만 읽어 프로세스 인자(`argv`)에 노출하지 않고 `curl --config -` 표준입력으로만 전달한다.
- **`POST /api/stt` 목적지 명시 및 `engine` 생략 호환 규칙 (`#4732` 소유자 결정 Option A, 2026-12-31 04:18 KST, Class A).**
  - **호출자별 생략 여부와 실제 브라우저·설정 시험·대화 경로 구분.**
    - 웹 브라우저 인식(`app/apps/web/src/components/composer/use-dictation.ts`, `choice === "browser"` → `createBrowserStt()`): `/api/stt` 호출 `0`건.
    - 웹 설정 시험(`app/apps/web/src/components/settings/local-whisper-test.tsx` → `transcribeRecording` → `app/apps/web/src/lib/voice/cloud-stt.ts`): `POST /api/stt?engine=local` 명시 호출.
    - 웹 대화 녹음(`app/apps/web/src/components/composer/use-dictation.ts`, `choice !== "browser"` → `createCloudStt` → `app/apps/web/src/lib/voice/cloud-stt.ts`): `POST /api/stt?engine=<local|elevenlabs|openai>` 명시 호출.
    - GPUI·Android·iOS: 현행 `POST /api/stt` 호출 경로 `0`건. 직접 API·구형 호출자만 `SttQuery.engine` 생략 가능.
  - **목적지 해석표 (기존 키·권한 조건 유지, 로컬 실패 외부 폴백 금지, 서버 기본값 `browser` 강제 변경 금지).**

    | 요청 `engine` | 서버 설정 조회 / `voice.dictation.engine` | 키 유무(`ServerVault`) | 허용 결과 및 오류 | 외부 모의 제공자 수신 |
    |---|---|---|---|---|
    | `local` 명시 | 무관(읽기 실패여도 목적지는 `local` 확정; 생략된 `model`/`language`만 안전 기본값·미지정 사용) | 무관 | 로컬 `whisper-cli`로 처리한다. 성공 `200`, 런타임·모델 미설치나 해시 불일치 `503`, 실행 실패·시간 초과 `502 local_stt_failed`, 알 수 없는 모델 `400 unknown_model`, 잘못된 오디오·크기·형식은 기존 `400`/`413`/`415`를 유지한다. **로컬 실패 시 외부 폴백 금지** | `0`건 |
    | `elevenlabs` \| `openai` 명시 | 무관(기존 키·권한 조건 유지) | 있음 | 명시한 해당 외부 제공자로만 전송(`200`, 연결·시간 초과 등은 `502 voice_unreachable`, 제공자 거절·실패는 `502 voice_auth`/`voice_upstream`). 다른 제공자 폴백 금지 | 정상 수신 시험 `1`건(명시 제공자만). 연결 실패 시 미수신 가능 |
    | `elevenlabs` \| `openai` 명시 | 무관 | 없음 | `409 missing_api_key` | `0`건 |
    | 미지원 값(`browser`, 빈 문자열 `""`, 미등록 ID 등) 또는 URL 해석 뒤 `engine`이 두 번 이상 지정된 요청 | 무관 | 무관 | `400 invalid_engine` | `0`건 |
    | **생략** | 정상 읽기 + `voice.dictation.engine == "local"` | 무관 | 구형 로컬 호출자 호환: 로컬 `whisper-cli`로만 처리한다. 오류 코드는 `local` 명시 행과 같다. **외부 폴백 금지** | `0`건 |
    | **생략** | 정상 읽기 + `browser` · 미기재(신규 기본값 포함) · `elevenlabs` · `openai` · 비정상 값 | 무관(키 있어도 거절) | `400 stt_engine_required` | `0`건 |
    | **생략** | 설정 파일 읽기·파싱·스키마 오류(`try_read_settings_json` 실패) | 무관(키 있어도 거절) | `503 settings_unreadable`(설정 파일 덮어쓰기 금지, 기본값·외부 폴백 금지) | `0`건 |

  - **권한 경계 유지.** 기존 `voice.speech` 표지 게이트, 인증(`401`), `mobile:readonly` 차단(`403 forbidden`), `mobile:standard` `GlobalSafeNoProjectData`, `desktop_owner`·`ssh_attach` 허용을 유지하며 이 변경으로 권한을 자동 확대하지 않는다.
  - **시행 버전·지원 표지·구형 호출자 호환·되돌리기.** 승인 기준 리비전은 검토 `a5080689f291` + `#4734` 병합 `963fa82557`이며 `capabilities.schema`는 `1`, `settings.json` `version`은 `1`을 유지한다. 시행은 후속 `#4733` 서버 구현 및 검증 완료와 함께 §28 `voice.stt_explicit_engine`을 `Available`로 열 때 효력을 발한다. `#4733` 적용 이후 전환기에는 서버 저장값이 `local`로 정상 확인된 경우에만 `engine` 생략을 로컬로 호환한다. `engine` 생략 자체의 전면 폐지(`local` 저장 포함 모두 `400 stt_engine_required`)는 (1) `voice.stt_explicit_engine` 표지(§28) 공개, (2) 공식 클라이언트·저장소 시험의 명시 전환 완료, (3) 최소 1개 릴리스 주기(또는 소유자 명시 승인) 동안 생략 로컬 호출 `0`건 확인 뒤 별도 설계 변경으로 진행한다. 현행 웹은 이미 `engine`을 명시하므로 구형 서버로 되돌려도 웹 경로가 깨지지 않으며, 구형 서버는 `voice.stt_explicit_engine` 부재로 미적용 상태를 드러낸다.
  - **승인 근거, 검증 조건 및 후속 `#4733` (실제 음성 외부 전송 금지).** 후속 `#4733`은 (1) 목적지 불명확 생략 요청 수신 `0`건, (2) 명시·호환 로컬 실패 수신 `0`건, (3) 지원 외부 제공자 명시 대조군 수신 `1`건(키 없음·미지원 `0`건)을 별개 사례로 검증하며 로그에 오디오와 시험용 키를 남기지 않는다. 승인 근거인 `#4732` 현행 루프백 6조건 모의 서버 실측(격리 서버, 두 제공자 주소 루프백 고정, 16 kHz 모노 무음 WAV 3,244바이트 `POST /api/stt`): `c1` `browser` 저장·생략·키 없음 `409 missing_api_key`·수신 `0`건, `c2` `browser` 저장·생략·시험 키 `200` `elevenlabs`·동일 원문 수신 `1`건(반례), `c3` `openai` 저장·생략·시험 키 `200` `openai`·동일 원문 수신 `1`건, `c4` `local` 저장·생략·시험 키 `503 local_unavailable`·수신 `0`건, `c5` `browser` 저장·`engine=local` 명시·시험 키 `503 local_unavailable`·수신 `0`건, `c6` `browser` 저장·`engine=openai` 명시·시험 키 `200` `openai`·동일 원문 수신 `1`건. `AFDESK_B_OFF=1`에서도 유지하는 영구 코어(Class A)다.

---

## 30. 실행 정책 (`effective_policy`, ADR-0035)

이 절은 Desk 서버가 실행을 시작해도 되는지와, 시작한다면 어떤 (경유 프로바이더, 모델, 계정)과 권한으로 시작하는지를 정한다. `af` 원장·게이트·중단 프로토콜(§0–§6)과 코딩 run 안의 범위(§4)는 이 절로 바뀌지 않는다. 모델은 `design/model/src/bin/policy_model.rs`(성질 `P1`–`P25`)다.

### 30.1 실행 지점과 단일 함수

- **실행 지점.** Desk 서버가 모델 호출을 시작하는 곳과 `af start`를 부르는 곳 전부다. 모델 호출의 시작은 설치형 런타임에서는 프로바이더 프로세스 기동이고, 직접 API 런타임(§26.6)에서는 HTTP 호출이다. 도구 결과를 모델에 보내는 후속 호출, 재시도, 연결 시험도 각각 모델 호출의 시작이다(단, 직접 API 계정의 연결 시험·키 검사는 §26.6에 따라 로컬 형식·전용 키 파일 일치 확인만 수행하며 외부 HTTP 호출은 0건이다). 종류는 닫힌 집합이다: 일반 세션 턴, 봇 턴, 방 턴, 루틴 디스패치, 자동화 실행, 봇 워크플로 단계, 봇 워크플로 시범 실행(`POST /api/bots/:botId/workflow-trials`, `POST /api/bots/:botId/workflow-trials/:trialId/confirm`, §26.1), 역할 턴, 코딩 run 시작(`af start`: 화면의 `POST /api/af/start`, 위임(§26.2), 공장 pass(§7.7)), 블랙박스 노드(§30.5). 시범 실행 두 경로는 정지 판정(`host_boot_hold`, `scope_paused`, `project_paused`)의 적용 대상이며, 정적 `dryRun: true` 예외와 분리한다(폐기된 전역 E-Stop 판정은 새로 추가하지 않는다).
- **단일 함수.** 모든 실행 지점은 시작 직전에 `effective_policy` 하나를 부르고 결과가 허용일 때만 시작한다. 이 함수는 입력만 읽고(시계, 환경변수, 파일을 직접 읽지 않는다) 같은 입력에 같은 결과를 낸다. 블랙박스 노드의 권한 상한(§30.5)과 직접 API 런타임의 시작 주체 조건(§26.7)을 빼면 실행 종류와 시작한 주체(소유자, 봇, 일정, 모바일, MCP)를 조건으로 쓰지 않는다. 실행 지점은 이 함수 밖에서 정지·프로바이더·모델·권한을 따로 판정하지 않는다.
- **다시 시작.** 한도 재시도, 예약 재개, 재기동 뒤 이어 하기는 새 시작이다. 그때의 입력으로 함수를 다시 부른다. **2026-12-31 소유자 결정(`#4737`, 04:18 KST Option A + 07:56 KST 구버전·롤백 규칙 확정, `#4734` 병합 `963fa82557` 정합, Class A)**에 따라 **일시 오류 재시도(`sessions.autoRetry`)**와 **한도 해제 후 동작(`sessions.limitResumeMode`)**을 분리한다. 화면 변경(`#4740`)은 `ADR-0008 §3.5`에 따라 별도 승인한다.
  1. **초기화 시각 기록.** 한도로 실패한 턴의 `turns[].error`와 같은 턴의 `error` 항목은 `resetsAt`(RFC 3339 문자열 또는 `null`)을 싣고 DB에 저장한다. 값은 그 실패를 낸 한도의 초기화 시각이다. 모르면 `null`이고, 다른 한도 창이나 다른 계정의 시각으로 채우지 않는다. 이 항목이 없는 예전 기록은 모르는 것으로 본다.
  2. **설정 키 분리, 해석표, 구버전 쓰기·되돌리기.**
     - `sessions.autoRetry`(`boolean`, 신규 기본 `true`)는 재시도 가능한 부작용 없는 **일시 오류의 단기 재시도**만 제어한다.
     - `sessions.limitResumeMode`(`"manual" | "notify" | "auto_resume"`)는 사용량 한도 초기화 뒤 동작을 정한다: `"manual"`(직접 계속: 예약 `0`건·알림 `0`건·자동 모델 호출 `0`건), `"notify"`(알림만: 유효 `resetsAt`에 알림 예약 `1`건·확인함/허용 채널 알림 `1`건·**자동 모델 호출 `0`건**), `"auto_resume"`(자동 계속: 유효 `resetsAt`에 실행 예약 `1`건·별도 초기화 알림 중복 예약 `0`건·재검증 통과 시 최대 `1`회 자동 재개). 허용 3값 외 쓰기는 `400 invalid_settings_patch`, `sessions` 부모 비객체 우회는 비소유자 `403 owner_required`/소유자 `400 invalid_settings_patch`로 거절한다. `mobile:readonly`는 `403 forbidden`이며, `sessions.limitResumeMode`를 `"auto_resume"`으로 올리는 쓰기(자동 실행 권한 확대)는 소유자(`is_owner_approval_actor`) 전용(`403 owner_required`)이다.
     - **설치·설정 상태별 해석표 (읽기 경로 파일 덮어쓰기 금지, 기존 `false`의 자동 실행·알림 전환 금지):**

       | 설치·설정 상태 | 일시 오류 재시도 실효 | 한도 후 동작 실효 | 자동 모델 호출 | 기존 설정·예약 처리 |
       |---|---|---|---|---|
       | 신규 설치 확정(§20.2의 출처 표지, 모드 미지정) | 저장값(미기재 `true`) | `"notify"` | `0`건 | 첫 서버 기동의 정책 저장·이력 생성·재시작 후에도 동일하다 |
       | 소유자 확인 복구(`owner_confirmed`, §20.2, 모드 미지정) | 저장값(미기재 `true`) | `"manual"` | `0`건 | `existing_install`을 재사용하지 않아 `"auto_resume"`을 추론하지 않는다. 소유자 복구 트랜잭션이 실효 `auto_resume`·미지정 모드를 `"manual"`로 고정하고 기존 `notify`·`manual`은 보존한다 |
       | 기존 설치 · `limitResumeMode` 미기재 · `autoRetry: true` | `true` | `"auto_resume"` | 재검증 통과 시 허용 | 기존 설정·실행 예약 보존 |
       | 기존 설치 · `limitResumeMode` 미기재 · `autoRetry: false` | `false` | `"manual"` | `0`건 | 기존 거짓 보존(자동 실행·알림 전환 금지) |
       | 기존 설치 · `limitResumeMode` 미기재 · `autoRetry` 키 없음 | `true` | `"auto_resume"` | 재검증 통과 시 허용 | 기존 기본 동작·실행 예약 보존, 파일 덮어쓰기 금지 |
       | 설정 읽기·파싱·스키마 오류(`try_read_settings_json` 실패, `#4734` 정합) | `false`(보류) | 보류(fail-closed) | `0`건 | 파일 덮어쓰기 금지(`PATCH`도 실패 닫힘), 신규 예약·발송·실행 `0`건, 복구 후 재검사 |
       | 신규 판별 불가(DB 이력 조회 실패·메타 불일치 등) | `false`(보류) | 보류/`"manual"`(fail-closed) | `0`건 | `"auto_resume"` 추측 금지, 기존 행 확대 금지, 무관한 설정 변경과 서버 초기 저장도 최초 생성·덮어쓰기 금지. 한도 해제 재개·일시 오류 재시도·재시작 자동 이어 하기(`restart_continue`) 자동 실행 `0`건. `settings.json`이 정상 판독되고 허용 목록 키가 부재(`[]` 명시 빈 목록 제외)여서 모델 해석이 거부되면 세션 생성·세션 턴은 `409 install_origin_unknown`, `POST /api/policy/evaluate`와 `executionMatrix`는 HTTP 200 본문 `code: "install_origin_unknown"`과 복구 안내를 반환한다(`settings.json` 파싱 오류·명시적 `[]`·선행 거부 사유는 덮어쓰지 않음). `install_origin_unknown`은 일시 오류 재시도에서 제외한다 |
       | `limitResumeMode` 명시 저장(`manual` \| `notify` \| `auto_resume`) | `autoRetry` 저장값(미기재 `true`) | 저장된 `limitResumeMode` | `"auto_resume"`만 허용 | 출처와 설정 검증 후 두 설정을 독립 적용한다. 판별 불가·읽기 오류·구형 서버 복귀 중에는 아래 보호 규칙이 우선한다 |

     - **구버전 클라이언트 쓰기 및 구형 서버 되돌리기(롤백) 표 (07:56 KST 소유자 결정 반영):**

       | 경우 | 서버 동작과 불변식 |
       |---|---|
       | 구버전 클라이언트 `PATCH /api/settings` `{ sessions: { autoRetry: true } }` (`limitResumeMode` 생략) | 일시 오류 재시도만 `true`로 저장한다. **자동 실행을 절대 확대하지 않는다.** 신규 설치(`"notify"`)·기존 `autoRetry: false`(`"manual"`)·명시된 `"manual"`/`"notify"`가 `"auto_resume"`으로 바뀌지 않도록 현재 비-자동 모드를 `limitResumeMode`에 함께 고정한다. 출처가 불확실하거나 설정을 읽을 수 없으면 파일을 덮어쓰지 않고 거절한다 |
       | 구버전 클라이언트 `PATCH /api/settings` `{ sessions: { autoRetry: false } }` (`limitResumeMode` 생략) | 일시 오류 재시도를 `false`로 저장하고, 실효 `limitResumeMode`가 `"auto_resume"`이었다면 **자동 실행도 함께 꺼서** `"manual"`로 고정한다(자동 실행 `0`건, 이후 구버전 `autoRetry: true`로도 부활 불가). 비자동 모드라면 기존 `notify` 또는 `manual`을 함께 저장한다. 모드를 그대로 유지해도 모든 대기 실행 예약을 `setting_off`로 닫고 해당 단건 실행 동의를 함께 철회한다. 이미 `false`여도 같은 규칙을 적용한다. 전역 `notify`를 유지하면 실행 동의가 없는 알림 예약은 보존한다. 실행 접수와의 직렬화는 아래 전역 하향 규칙을 따른다. 신형 클라이언트가 `autoRetry: false`와 `limitResumeMode: "auto_resume"`을 함께 유지하려면 같은 패치에 `limitResumeMode: "auto_resume"`을 명시(소유자 검증)한다 |
       | 무관한 설정 저장(`sessions.autoRetry`·`sessions.limitResumeMode` 미포함) | 출처 판별과 설정 읽기를 통과한 뒤에만 저장하고 기존 `limitResumeMode`와 예약을 바꾸지 않는다. 신규 설치 확정 상태에서 `settings.json`이 처음 생성될 때도 `"notify"`를 유지·고정해 `"auto_resume"`으로 승격하지 않는다 |
       | 소유자 확인 복구(`GET`/`POST /api/settings/install-origin/recovery`, `af-desk-host host confirm-install-origin [--inspect \| --confirm]`) | 소유자 전용 HTTP API(`is_owner_approval_actor` + `limit_resume_policy_lock`)와 정지 잠금을 잡는 호스트 CLI가 동일한 DB/설정 복구 함수를 호출한다. ① `Unknown` 재확인, ② `settings.json` 정상 판독, ③ 롤백 기록 비활성·정상, ④ 변경 세대 확인 중 하나라도 실패하면 아무것도 쓰지 않고 거절한다. 단일 트랜잭션에서 대기 중인 한도 재개·알림 예약과 `session_restart_continues`·`bot_restart_continues` 대기 행을 전부 `setting_off`로 마감하고, 실효 `auto_resume`·미지정 모드를 `"manual"`로 저장(`notify`·`manual` 보존), `sessions_limit_resume_install_origin_v1`을 `"owner_confirmed"`로 기록(깨진 표지 값 덮어쓰기 전용), 누락된 `providers.allowlist` 키만 시딩(나머지 설정·명시적 `[]` 보존), 설정 세대를 갱신한다. 파일 교체 뒤 DB 커밋이 실패하더라도 `origin`은 `Unknown`으로 남아 같은 복구를 재실행하면 수렴한다. `inspect`는 기존 대화·대기 예약(한도·재시작 이어 하기)·켜진 자동화 개수를 보여 준다 |
       | 구형 서버로 되돌리기 | §23.1의 배포 도구가 서버를 정지한 뒤 설정과 설치 출처를 읽고 구형 서버용 설정을 준비한다. 출처·동의·결합 전후의 재시도 값과 설정 변경 세대를 복귀 기록에 남긴다. `version`/`schemaVersion`은 `1`로 유지한다. `auto_resume`에 동의하지 않았으면 `sessions.autoRetry`를 명시적으로 `false`로 쓴다. 동의한 경우에도 꺼 둔 일시 재시도는 켜지 않는다. 단건 동의를 전체 동의로 간주하지 않는다. 실행 동의가 없는 대기 행은 마감하고 알림 행은 실행 표에 옮기지 않는다. 최종 데이터와 설정을 다시 읽어 기록과 일치할 때만 구형 서버를 시작한다. 판별·읽기·변환·기록·재확인 실패는 복귀 중단이다. 손상된 설정을 덮어쓰지 않는다 |
       | 구형 서버 사용 후 재업그레이드 | 서버가 예약과 설정을 복원하기 전에 복귀 기록, 변경 이력, 실제 저장값을 대조한다. 구형 서버에서 재시도를 껐거나 변경 이력을 검증할 수 없으면 자동 실행을 `manual`로 닫고 대기 실행도 마감한다. 껐다 켜도 같은 규칙이다. 단순히 파일에 남은 `limitResumeMode`를 새 동의로 해석하지 않는다. 구형에서 켠 재시도만으로 실행을 확대하지 않는다. 변경이 없음을 확인하면 복귀 전 독립 선택을 보존한다. 닫힌 예약을 다시 열지 않는다 |

  3. **이어 하기 상태와 알림 상태 분리 (`limitResume` · `limitNotification`, 07:56 KST 소유자 결정 반영).** `GET /api/sessions/:id`와 `GET /api/sessions/:id/snapshot`의 `session`은 기존 `limitResume`과 선택 가산 필드 `limitNotification`을 싣는다.
     - **구버전 호환 `limitResume` 불변식:** 구버전에는 **실제 `auto_resume` 자동 실행 예약이 유효하게 대기 중일 때만** `limitResume.state === "scheduled"`(`resumeAt` 채움, `reason: null`)를 반환한다. 유효한 단건 실행 동의가 없는 `"manual"`·`"notify"`, 취소·설정 읽기 오류·신규 판별 불가·정지·만료·계정 변경에서는 절대 `"scheduled"`를 내지 않고 `state: "not_scheduled"`(`resumeAt: null`)로 반환한다(`session_extensions.rs`의 읽기 실패 시 `unwrap_or(true)` 경로를 금지하고 `policy_denied`로 닫는다). `reason` 닫힌 집합은 기존 7종(`"setting_off"`, `"reset_unknown"`, `"attempts_exhausted"`, `"stopped"`, `"expired"`, `"account_changed"`, `"policy_denied"`)에 `"notify_only"`와 `"cancelled"`를 더한다(기존 웹 `LimitResume`·GPUI·Android·iOS는 `not_scheduled`와 새 `reason` 문자열을 자동 실행으로 표시하지 않는다). 마지막 턴이 한도로 실패한 턴이 아니면 `null`이다.
     - **지원 앱 전용 선택 필드 `limitNotification`:** 알림 예약은 `sessions.limit_reset_notify` 표지와 `limitNotification` 필드를 지원하는 앱에만 보인다(구버전 앱은 선택 필드를 무시한다). 마지막 턴이 한도로 실패했고 해당 턴의 알림 모드이거나 해당 턴에 유효한 `session_limit_notifications` 기록이 있을 때 `{ state, failedTurnId, notifyAt, notifiedAt, reason, revision? }`을 싣는다: `state`는 `"scheduled" | "notified" | "not_scheduled"`, `notifyAt`은 `"scheduled"`일 때, `notifiedAt`은 `"notified"`일 때 채우고, `reason`은 `"not_scheduled"`일 때 `"setting_off" | "reset_unknown" | "cancelled" | "stopped" | "expired" | "account_changed" | "policy_denied" | "auto_resume_active"`다. 설정 읽기 오류 중에는 `limitNotification`도 `"scheduled"`를 내지 않고 `not_scheduled`(`"policy_denied"`)로 닫는다.
  4. **알림 권한·실행 권한 구분, 적용 시점, 이번 예약 취소·변경, 도착이 늦은 요청 처리.**
     - **알림 권한과 실행 권한의 분리:** `"notify"`는 알림 권한(확인함 `limit-reset:<sessionId>:<failedTurnId>` 최대 1건 기록 + 허용 채널 전달: 모바일 프로젝트 권한·조용한 시간 준수, 대화 본문·비밀 비노출, 시스템 알림 권한 거절 시에도 확인함 접근 유지)만 사용하며 **자동 모델 호출은 `0`건**이다. `"auto_resume"`만 실행 권한(유효 `resetsAt`, 연속 한도 실패 `<= 3`회, 설정 정상 읽기, `effective_policy`, 최초 주체 `provenance`·권한 범위 이하)으로 턴을 자동 접수한다.
     - **전역 설정 변경의 적용 시점:** **권한 축소**(`auto_resume → notify|manual`, `notify → manual`)는 즉시 반영돼 대기 중인 실행·알림 예약을 닫는다(자동 실행 `0`건). **권한 확대**(`manual → notify|auto_resume`, `notify → auto_resume`)는 향후 발생하는 새 한도 실패부터 적용하며, 이미 닫히거나 취소된 과거 실패를 소급 예약하거나 대기 중인 알림 예약을 자동 실행으로 승격하지 않는다. 확대 전 대기 알림은 원래 한 건의 알림 동의로 유지한다. 이후 하향하면 단건 동의까지 포함해 대기 예약을 마감한다.
     - **이번 예약 1건 취소·변경:** `(sessionId, failedTurnId)` 단위로 해당 실패 턴의 예약만 변경·취소하며 전역 `settings.json` 기본값과 다른 대화에는 영향을 주지 않는다(`mobile:readonly` `403 forbidden`, 프로젝트 제한 `mobile:standard`는 허용 범위 밖 `404`). 단건 취소(`POST /api/sessions/:id/limit-resume/cancel`, 본문 `{ failedTurnId }`)는 `session_lock` + 단일 DB 쓰기 트랜잭션에서 대기 중인 실행 또는 알림 예약을 `cancelled`로 영속 마감한다(이미 `cancelled`인 같은 `failedTurnId` 재요청은 멱등 `200 OK`, 부작용 `0`건). 단건 변경은 `POST /api/sessions/:id/limit-resume/change`에 `{ failedTurnId, mode, expectedRevision }`을 보낸다. `mode`는 `notify` 또는 `auto_resume`이다. 직접 계속은 취소 경로를 쓴다. 서버는 변경 가능한 대기 예약의 `limitResume` 또는 `limitNotification`에 생성·변경 때마다 갱신하는 불투명한 문자열 `revision`을 싣는다. 조회와 재시작 때는 저장된 버전을 유지한다. 지원 앱은 이 값을 `expectedRevision`에 보내고, 서버는 현재 대기 행과 일치하지 않으면 `409 limit_resume_not_pending`을 반환한다. 실행으로 변경할 때는 소유자 동의(`403 owner_required`), 유효 시각, 연속 실패 상한과 `effective_policy`를 확인한다. 기존 행을 닫고 대상 종류의 대기 행, 새 버전과 해당 실패 턴에만 유효한 단건 동의를 같은 트랜잭션에 저장한다. 알림으로 변경하면 실행 예약은 남지 않는다. 이미 종결한 실패나 다른 실패의 동의를 재사용할 수 없다.
     - **도착이 늦은 요청 처리:** 전역 정책 저장과 실행 접수·알림 확정은 공통 정책 잠금으로 직렬화한다. 둘 다 정책 잠금을 먼저 잡는다. 세션 단위 작업은 이어서 해당 `session_lock`을 잡은 뒤 DB 쓰기 트랜잭션에서 최신 설정 세대와 대기 행, 동의, 취소 여부를 다시 확인한다. 사람의 메시지·중단·취소·변경은 같은 세션 잠금과 트랜잭션으로 경합을 판정한다. 전체 정지 세대도 접수 시점에 검사한다. 전역 하향은 예약을 마감한 뒤 성공을 반환한다. 파일과 DB 반영이 엇갈리면 복구 전까지 실행·발송을 보류한다. 이미 턴 접수가 커밋된 뒤 도착한 취소·변경은 거짓 성공을 내지 않고 `409 limit_resume_already_started`로 거절한다(실행 중 턴을 강제 중단하지 않으며 중단은 별도 `abort` 경로와 분리한다). 이미 알림 발송이 커밋된 뒤에는 `409 limit_resume_already_notified`, 이미 다른 사유로 닫혔거나 최신 실패 턴이 아니면 `409 limit_resume_not_pending`으로 거절한다.
  5. **재기동 뒤 복원, 재검증, 기대 전이표 (재시작은 새 동의가 아니다).** 서버는 실행 예약을 `session_limit_resumes`에, 알림 예약을 `session_limit_notifications`에 영속 저장하고 `HostMode::Normal`로 켜지면 미종결 대기 행만 되살린다. `auto_resume` 실행 직전에는 전역 `auto_resume` 또는 이 실패 턴의 유효한 단건 실행 동의, 설정 정상 읽기, 마지막 턴 일치, 연속 한도 실패 상한(3회), 계정(`provider`·`model`·`account_id`·`resolved_account_id`)과 `auth_generation`, 정지 상태와 `estop_epoch`(`af`에 묶인 세션은 `estop_epoch` 비교 제외), `headroomSelectionConfirmed` 부재, 제공자 갱신 상태, `effective_policy`를 모두 다시 확인하고 최초 요청의 주체(`provenance`)와 권한 범위를 넘지 않는다. `notify` 발송 직전에는 `sessions.limitResumeMode == "notify"`(또는 유효한 단건 알림 동의·전역 상향 전의 대기 알림), 설정 정상 읽기, 마지막 턴·계정·인증 세대·정지·`estop_epoch`·24시간 기한·미취소를 다시 확인해 1회 전달하며 **모델 호출은 `0`건**이다.

     | 사건 / 전이 | `auto_resume` 실행 예약 | `notify` 알림 예약 | 기대 응답·불변식 |
     |---|---|---|---|
     | 일반 기동(`Normal` 재시작) | 미종결 대기 행만 복원 후 직전 재검사 | 미종결 대기 행만 복원 후 직전 재검사 | 닫힌·취소·`manual` 행 부활 `0`건(**재시작은 새 동의 아님**) |
     | 기동 보류(`BootHold`) | 발화 `0`건(보류) | 발송 `0`건(보류) | `Normal` 전환 시 만료·취소·설정·정책 재검사 |
     | 사람의 메시지 · 이어 하기(§30.9) | 같은 트랜잭션에서 제거(실행 `0`건) | 같은 트랜잭션에서 제거(발송 `0`건) | 옛 예약 소비 차단, `limitResume`=`null` |
     | 중단 · 세션/프로젝트 보관 · PM 작업 종결 | 같은 트랜잭션에서 `stopped` 마감(실행 `0`건) | 같은 트랜잭션에서 `stopped` 마감(발송 `0`건) | 실행 중 턴 중단은 `abort`와 분리 |
     | 전체 정지(`estop`) · `estop_epoch` 이동 | `estop` 중 전 세션 보류/차단; `af` 비결속 세션 `stopped` 마감(실행 `0`건) | `estop` 중 전 세션 보류/차단; `af` 비결속 세션 `stopped` 마감(발송 `0`건) | `af` 결속은 `estop_epoch` 비교 제외; `estop` 해제가 닫힌 예약을 되살리지 않음 |
     | 계정 · 모델 · 프로바이더 · `auth_generation` 변경 | `account_changed` 마감(실행 `0`건) | `account_changed` 마감(발송 `0`건) | 다른 계정·프로바이더·모델 대체 금지 |
     | 권한 축소 · 정책 거부 · 설정 읽기 오류 | 설정 하향 `setting_off`, 정책/예산/권한 거부 `policy_denied`, 읽기 오류 보류(실행 `0`건) | 모든 전역 하향 `setting_off`, 정책 거부 `policy_denied`, 읽기 오류 보류(발송 `0`건) | 읽기 오류 중 `limitResume`/`limitNotification` `"scheduled"` 금지, 설정 파일 덮어쓰기 금지 |
     | 기한 만료(예약 시각 +24시간 초과) | `expired` 마감(실행 `0`건) | `expired` 마감(발송 `0`건) | 낡은 예약 실행·알림 폭탄 차단 |
     | 연속 한도 실패 상한(`> 3`회) · `resetsAt` 미상 | `attempts_exhausted` / `reset_unknown`(예약·실행 `0`건) | `reset_unknown`(예약·발송 `0`건) | 다른 창·다른 계정 시각으로 채우기 금지 |
     | 중복 접수 · 중복 발송 · 동시 경합 | 예약 소비 + 새 턴 접수 단일 트랜잭션(**최대 1회**) | `pending → notified` + `inbox_items` `limit-reset:*` 단일 트랜잭션(**최대 1회**) | 접수 뒤 서버가 꺼져 끊긴 턴은 한도 예약으로 다시 보내지 않음(이어 하기는 §30.9), 늦은 취소·변경 `409` |
- **직접 API 호출마다 판정과 고정 (`P1`, `P3`, `P20`, `#2418`).** 직접 API 턴 한 번이 여러 번의 HTTP 호출이면(최초 호출과 도구 결과를 보내는 모든 후속 호출 포함) 호출마다 시작 직전에 최신 입력(소유자, 고정 공식 HTTPS 호스트·리디렉션 0건·헤더 전용 인증, 계정 상태, `key_generation`, `binding_generation`, `estop_epoch`, E-stop 활성 여부)을 다시 읽어 `effective_policy`를 부르고, 허용 직후 실행 지점에서 봇 누적 정수 비용 예약을 수행한다(§26.6, §30.2 순서 9). 정지·프로바이더 끄기·런타임 표지·허용 목록·소유자 설정·예산이 바뀌어 거부가 되면 해당 호출의 HTTP 전송은 0건이며 턴을 그 거부 코드로 닫는다. 서버는 첫 호출에서 `binding_generation`·`runtime`·`model`·`account_id`·`key_generation`·`estop_epoch`·`rate_revision`을 그 턴과 예약 행에 고정하고, 후속 호출은 고정값 전부를 현재 값과 비교한다. 현재 선택이 설치형으로 바뀐 경우, 키 교체·폐기·동일 ID 재등록, 세대 증가, E-stop 발동 후 해제(`estop_epoch` 불일치)를 포함해 하나라도 다르면 새 선택이 정책을 통과해도 이어 가지 않고 도구 결과를 보내기 전에 턴을 `binding_changed`(409)로 닫고 사용자에게 다시 확인한다. 이미 전송한 호출의 확정 비용은 유지하고 결과 불명 호출은 `UNKNOWN_OUTCOME`으로 보존한다(§26.6).
- **`af start`.** 정지 판정은 그대로 적용한다. 프로바이더·모델 판정은 Desk가 `--provider`, `--model`을 넘길 때 그 값에 적용하고, 넘기지 않으면 `af`의 pin이 정한다. `enforce_af_start_policy_with_autonomy`(및 DB 래퍼 `enforce_af_start_policy`)는 저장된 `settings.autonomy.ownerCap`·`settings.autonomy.unattendedCap`을 읽고 하드코딩하지 않으며, 판정 결과와 함께 클램핑된 실효 자율성(`effective_autonomy`)을 돌려준다. 호출자는 별도 선행 조회 없이 이 실효 자율성으로 워커 권한 인자를 만든다. `settings.autonomy.ownerCap`이 `read_only`이면 `af start`를 부르지 않고 진입점별 계약에 맞춰 거부한다: UI `POST /api/af/start`·`POST /api/af/pm-start`는 HTTP 403 `owner_autonomy_cap_read_only`, 봇·방 코딩 위임(`delegate-af`)은 기존 `FallbackPrefill` 계약대로 HTTP 200 `delegated: false`·`fallbackReasonCode: "owner_autonomy_cap_read_only"`, PM 분할 작업은 도구 결과 `dispatchError.code = "owner_autonomy_cap_read_only"`, 공장 pass는 전체 패스를 중단하지 않고 `StartInitiated` 전에 `StartDeferred(worker_refused)`·`workerRefusal.code = "owner_autonomy_cap_read_only"`로 기록한다(모두 안내 문구에 `settings.autonomy.ownerCap`과 해소 방법 포함). Desk가 `af start`에 싣는 작업자 권한 인자는 프로젝트 권한(봇 위임은 봇 등급)과 `settings.autonomy.ownerCap` 중 작은 값으로 만든다. 사람이 직접 시작하지 않은 작업(PM, 봇 위임, 자동화)에는 `settings.autonomy.unattendedCap`도 함께 적용한다(§30.5). `ownerCap`이 `supervised` 이상이고 결과가 `supervised` 이하이면 지금의 `supervised` 프로젝트와 똑같이 권한 인자 없이 시작하며(전 프로바이더 설명자 기준 우회 인자 0건), 붙이기 루프가 `needs_interactive_session`으로 멈추면 `/api/inbox`에 중복 제거된 `attach_needs_interactive` 항목을 노출해 실제 제한 원인(`owner_cap`, `unattended_cap`, `settings_unreadable`, `project_supervised`), 재시작 필요 여부(`restartRequired: true`), 원인별 다음 행동을 안내한다(§20.3). 설정을 읽지 못하면 거부하지 않고 권한 인자 없이 시작한다. 이미 시작한 작업의 인자는 바꾸지 않는다. 줄 서 있는 요청의 권한이 상한보다 높으면, 서버는 시작 직전에 그 요청을 `af abort --request`로 취소하고 낮춘 인자와 새 `request_id`로 다시 적는다. 그 사이 서버가 꺼지면 요청은 취소된 채 남고 사람이 다시 시작한다. 그 밖의 권한 결과는 `af`에 넘기지 않는다(코딩 run 안의 권한은 §4). `af status`, `af abort`, `af hold`와 보드의 `actions[].argv`(§7.2)는 실행 지점이 아니며 정지 중에도 그대로 부른다.

인증된 호출자는 `POST /api/policy/evaluate`로 실행 전 결정을 조회한다. 필수 필드는 `provider`와 `surface`다. 선택 필드는 `model`, `accountId`, `autonomy`, `projectId`, `cwd`, `worktreePath`, `writeTarget`, `role`, `parentSessionId`, `planMode`, `automationId`다. 서버가 인증 정보에서 권한을 결정한다. 조회는 실행을 시작하거나 설정·원장을 쓰지 않는다.

`GET /api/snapshot`의 `executionMatrix[provider][surface]`는 선택 필드를 생략한 조회와 같다. 공급자는 활성 등록부(`SupportedProvider::ALL`: `claude`, `codex`, `agy`, `grok`, 개발용 기능 플래그 활성 시 해당 시험 제공자 포함)의 설치형 구독 CLI로 하며, 은퇴 ID(`cursor`, `gemini`)는 포함하지 않는다. 직접 API 런타임은 `executionMatrix`에 행을 넣지 않으며 행 추가는 후속 절에서 정한다. 직접 API의 결정은 `POST /api/policy/evaluate`의 `provider`에 런타임 id(§26.6)를 넣어 조회한다. 이 조회 요청에는 봇·방·발신자를 식별하는 입력이 없으므로 순서 4(시작 주체)·순서 5(선호·바인딩 일치와 후속 호출 고정)는 이 조회에서 판정하지 않고 실행 지점에서만 판정한다. 조회는 순서 1–3과 6–8까지만 답하며 요청 계약은 바꾸지 않는다. 다만 직접 API 요청이 앞선 검사를 모두 통과했는데 공유 단가 카탈로그에 `(runtime, model)`의 검증된 정수 단가가 없으면 `allowed=false`, `code: "direct_api_pricing_unavailable"`로 답한다(바인딩 저장 (8)·실행 지점 순서 9와 같은 조회 함수). 실행 표면은 `session`, `bot`, `room`, `automation`, `workflow`, `swarm`이다. 허용 시 `allowed=true`와 `effectiveAutonomy`를 반환한다. 거부 시 `allowed=false`, `code`, `reason`을 반환한다. 해당하지 않는 필드는 `null`이다.

- **권한 선택 출처와 제한 사유 (`#4728`, 가산 조회 필드).** `POST /api/policy/evaluate`의 200 응답 슬롯(및 같은 평가기를 쓰는 `executionMatrix[provider][surface]`)은 기존 4필드(`allowed`, `code`, `reason`, `effectiveAutonomy`), 판정 결과, 실행 동작, 인증·권한 경계, 요청 스키마(`deny_unknown_fields`)를 바꾸지 않고 아래 가산 읽기 필드를 함께 싣는다.
  - `requestedAutonomy`: `"read_only" | "supervised" | "auto" | "full"` — `effective_policy`에 넘기는 실제 해석 요청 권한(`autonomy.requested`).
  - `requestedAutonomySource`: 닫힌 열거형(`"request" | "project_override" | "global_default" | "role_default" | "automation_approved" | "surface_default"`). 실제 정책 경로 그대로 판정하며 신뢰할 수 없는 클라이언트 주장으로 추측하지 않는다.
    1. `surface == "session"`(설치형 런타임): 요청 본문 `autonomy`가 정규화되면 `"request"`, 아니면 `role == "pm"`(대소문자 무시, `projectId`가 있고 `role` 생략 시 기본 `"pm"` 포함)이면 `"role_default"`(`"read_only"`), 아니면 `projectId`의 `projects.autonomy` 또는 `settings.projects[projectId].autonomy`가 정규화되면 `"project_override"`, 아니면 `settings.autonomy.default`가 정규화되면 `"global_default"`, 모두 없으면 `"surface_default"`(`"auto"`).
    2. `surface == "session"`(직접 API 런타임): 요청 `autonomy`가 있으면 `"request"`, 없으면 `"surface_default"`(`"auto"`).
    3. `surface == "automation"`: 요청 `autonomy`가 있으면 `"request"`, 없고 `automationId`의 `approved_autonomy`가 유효하면 `"automation_approved"`, 아니면 `"surface_default"`(`"supervised"`).
    4. `bot`·`room`·`workflow`·`swarm`: 요청 `autonomy`가 있으면 `"request"`, 없으면 `"surface_default"`(`"read_only"`).
  - `autonomyRestrictions`: `Array<{ reason, cap }>` — `effective_autonomy`에서 실제로 적용되는 상한 가운데 `cap < requestedAutonomy`인 항목을 결정적 순서로 싣는다(`reason` 닫힌 열거형: `"plan_mode"` → `"role_read_only"` → `"owner_cap"` → `"unattended_cap"` → `"blackbox_cap"` → `"parent_cap"` → `"non_owner_grant"`, `cap`: `"read_only" | "supervised" | "auto" | "full"`). `autonomyRestrictions`가 비어 있는 것은 `effective_autonomy == requestedAutonomy`와 필요충분조건이며, 비어 있지 않으면 `cap`의 최솟값이 `effective_autonomy`와 같다. `allowed=false`에서도 `effectiveAutonomy`는 기존처럼 `null`로 두고 이미 해석된 `requestedAutonomy`·`requestedAutonomySource`·`autonomyRestrictions`만 같은 형식으로 반환한다.
  - **경계와 보류 항목.** 조회는 설정·정책 쓰기 `0`건, 작업 시작 `0`건, 모델 호출 `0`건이며 새 권한·인증 경로·설정 키를 추가하지 않는다. 프로젝트 이름·경로·자동화 이름·부모 세션 제목 같은 대상 메타데이터는 응답에 싣지 않는다. 기존 요청 계약(`Target`)에 없는 `sessionId` 기반 기존 대화 직접 조회(저장된 `forkedFrom`·`startMeta.elevationGrant`·`automation_runs` 반영)는 다른 대상 열람과 프로젝트 제한 모바일 권한 경계 확장이 필요하므로 보류한다. 이 가산 필드가 없는 구형 서버 응답에서는 클라이언트가 출처·사유를 추측하지 않고 `미확인`으로 다룬다.

§30.2 판정을 통과한 실행의 유효 권한이 `read_only`이면 §28의 호스트 기능 잠금을 적용한다. 도구를 차단한 `UnattendedReject`도 이 권한에 해당한다. 무인 쓰기 작업의 `supervised`와 `auto`에는 §30.5의 승인 질문 거절 규칙을 적용한다. 필요한 기능이 없으면 조회 결과는 `capability_unavailable`이다. macOS 소유자는 `providers.agyReadOnlySandbox=true`로 Seatbelt를 켤 수 있다. 기존 `AFDESK_AGY_PM_SANDBOX=1`도 지원한다. 두 경로 모두 실행 가능한 `/usr/bin/sandbox-exec`가 필요하며 Class B 차단을 따른다.

### 30.2 판정 순서와 거부 코드

판정은 아래 순서로 하고 첫 거부에서 멈춘다. 거부는 프로바이더 프로세스 0개, 직접 API 런타임의 HTTP 모델 호출 0건, `af start` 호출 0건으로 닫는다.

| 순서 | 판정 | 입력 | 거부 코드 (HTTP) |
|---|---|---|---|
| 1 | 정지 (§30.3) | `HostMode`, *(레거시 `desk_flags.estop`은 `#5237` PR 3에서 제거)*, 범위 일시정지, 프로젝트 일시정지 | `host_boot_hold`(409), *(레거시 `estop_active`(403) — PR 4에서 제거)*, `scope_paused`(409), `project_paused`(409) |
| 2 | 프로바이더 끄기 (§30.4) | 요청한 경유 프로바이더, `settings.providers.disabled` | `provider_disabled`(409) |
| 2a | 제공자 계약 (§30.8, `P23`–`P25`). 아래 네 조건을 이 순서로 본다 | 경유 프로바이더의 등록부 계약, 요청 계정의 프로바이더, 요청한 부모 소유자 | `credential_forwarding_forbidden`(403), `completion_spoofing_forbidden`(403), `permission_escalation_denied`(403), `provider_contract_unsupported`(409) |
| 2b | 구독 계정 해결·신원·격리·동시 실행 (설치형 구독 런타임만, §26.7 `#1982`, `providers.multi_account_login == available`일 때 적용; 아래 다섯 조건을 이 순서로 보며, 명시된 지정 계정이 삭제·보관·비활성 상태이면 2b에서 거절하지 않고 순서 6 `account_unavailable` 판정으로 넘긴다) | 요청 `accountId`, 프로젝트 기본값, `verificationState`, `isolationStatus`, 제공자 능력 표(`concurrentMultiAccount`), 활성 계정 실행 상태 | `account_multi_login_unsupported`(409), `account_selection_required`(409), `account_identity_unverified`(409), `account_login_required`(409), `account_concurrent_unsupported`(409) |
| 3 | 런타임 표지·목적지 (직접 API만, §26.6, §28, `P16`). 표지가 먼저이고 호스트가 그다음이다 | 요청한 런타임 id, 직접 API 런타임 표지, 고정 호스트와 소유자 `httpEndpointHosts` | `capability_unavailable`(503, reason `disabled`·`missing_dependency`), `direct_api_host_not_allowed`(409) |
| 4 | 시작 주체 (직접 API만, §26.7, `P14`) | 요청을 시작한 주체 | `direct_api_owner_only_required`(403) |
| 5 | 선호·바인딩 일치와 후속 호출 고정 (§26.6, §30.1, `P15`, `P20`) | 봇의 선호 설정, 바인딩, 턴에 고정한 선택 | `binding_changed`(409, 후속 호출만), 그다음 `binding_selection_conflict`(409). 둘이 함께 성립하면 `binding_changed`가 먼저다 |
| 6 | 모델 해석 (§30.4) | 요청 (경유 프로바이더, 모델, 계정), 소유자 허용 목록(예비 계정 자동 전환은 §26.7·§30.4 `#1982`로 비활성) | `direct_model_required`(400, 직접 API만), `model_not_allowed`(409; `settings.json` 정상 판독 + 허용 목록 키 부재(`[]` 제외) + 설치 출처 `Unknown`이면 `install_origin_unknown`(409)과 복구 안내 반환), `account_unavailable`(기존 상태 코드). 이 순서로 판정하며 직접 API는 `account_unavailable`을 순서 7·8보다 먼저 낸다 |
| 7 | 보호 경로 (§30.6) | 요청의 쓰기 대상 | `protected_path`(403) |
| 8 | 권한 (§30.5) | 요청 권한과 상한들 | 거부하지 않고 좁힌다 |
| 9 | 실행 지점 예약 단계: 직접 API 비용 예약 (순수 `effective_policy` 허용 직후, 직접 API만, §26.6, `#2418`). 단가 부재 판정은 바인딩 저장 (8)과 `POST /api/policy/evaluate`도 같은 조회 함수로 반환한다 | 고정 `rate_revision`, 토큰 상한, 봇 누적 정수 예산, `budget_locked`, `(bot_id, turn_id, call_index)` | `direct_api_pricing_unavailable`(503), `direct_api_budget_unavailable`(409), `direct_api_budget_exceeded`(409), `direct_api_call_conflict`(409) |

- 동기 요청의 거부는 `{"error":{"code","message"}}` 봉투로 돌려준다. 비동기 시작(일정, 깨우기, 루틴, 자동화, 워크플로, 봇 턴, 방 턴)의 거부는 순서 2b의 구독 계정 거절 코드(`account_selection_required`·`account_identity_unverified`·`account_login_required`·`account_multi_login_unsupported`·`account_concurrent_unsupported`)를 포함해 그 실행의 종결 사유에 같은 코드를 남기고 다른 구독 계정으로 자동 재시도하지 않는다. `estop_active`로 닫히는 봇 run의 종결 상태는 `ESTOPPED`(§26.3)이고, 그 밖의 거부는 실패 종결이다.
- 이 코드들은 §11의 표와 층이 다르다(§11은 `af`의 종료 코드, 이 표는 Desk 서버의 거부).
- 직접 API 런타임도 순서 1·2·6·7·8과 §30.1의 읽기 전용 호스트 잠금을 설치형과 같은 입력으로 같은 `effective_policy` 결과에서 얻는다. 같은 정지·끄기 상태이면 같은 코드로 거부하고(`P1`, `P3`), 허용 목록·보호 경로·권한 좁히기·무인 상한·승인 거절·잠금 판정도 같다(`P2`, `P4`, `P6`, `P8`). 순서 3–5는 그 결과 위에 직접 API 전용 검사를 더하고, 순서 9는 순수 `effective_policy` 허용 직후 실행 지점이 수행하는 부작용(원장 `INSERT`) 예약 단계다(사후 정산 충돌 `409 direct_api_settlement_conflict`는 §26.6에 둔다). 직접 API의 거부 코드는 이 표의 순서에서 첫 거부 조건이 낸 코드와 같고(`P21`), 같은 입력에서 둘 이상이 성립하면 앞 순서의 코드가 나온다. 모델 해석(순서 6)에서는 `direct_model_required`·`model_not_allowed`가 `account_unavailable`보다 앞선다. 모르는 런타임 id는 기존 `unknown_provider`로 이 표 앞에서 거절한다(§26.6 "런타임 종류").
- 순서 3–5는 설치형(`claude`·`codex`·`agy`) 요청의 `effective_policy` 결과를 바꾸지 않는다. 설치형은 순서 3·4를 적용하지 않고(구독 소유자 경계는 §26.7의 `subscription_owner_only_required`가 따로 맡는다), 순서 5의 선호·바인딩 일치는 한쪽이 직접 API일 때만 거부하고, 후속 호출 고정은 첫 호출이 직접 API였다가 설치형으로 바뀐 경우에만 설치형 요청에도 적용한다(`P20`). 설치형의 정지·끄기·모델 해석(`providers.defaultModels`가 있으면 그 모델, 없으면 `default` 항목)·허용 목록 판정은 바뀌지 않으며, 구독 예비 계정 자동 전환은 §26.7·§30.4(`#1982`)에 따라 비활성이다(`P17`).

### 30.3 정지 (`P1`)

- **전체 정지 *(2027-01-02 `#5237` 전면 폐기 결정)*.** PR 3 이행 이후에는 `desk_flags.estop` 켜짐 상태가 존재하지 않으며 `POST /api/bots/estop`·`/release-challenge`는 `410 estop_retired`를 반환한다(§26.3, §11). 전환 전 구버전에서는 `desk_flags.estop = 1`일 때 모든 실행 지점의 새 시작을 `estop_active`로 거부한다.
- **범위 일시정지.** 그 범위에 속한 실행만 `scope_paused`로 거부한다: 자동화 전체 끄기(`settings.automations.enabled = false`), 공장 `kill switch`(§7.7), 봇 일시정지. 프로젝트 단위 정지(공장 `project_kill_switch`, 프로젝트별 자동화 일시정지)는 그 프로젝트의 해당 범위 실행을 `project_paused`로 거부한다(예외: §51 고객 프로젝트 완료 검사는 일반 코딩 세션이라도 `projects.kill_switch`를 직접 읽어 `project_paused`로 중단한다). 자동화 하나의 `enabled = false`, 자동화 하나의 전역 일시정지(`/pause`), 루틴 하나의 `paused`는 "일정·이벤트에 의한 자동 시작을 하지 않는다"는 일정 설정이며 정지 입력(`scope_paused`)이 아니다. 수동 실행 요청("지금 실행")과 실행 지점이 아닌 워크플로 `dryRun`은 이 설정으로 거부하지 않는다(워크플로 `dryRun`은 실행 지점이 아니므로 정지 판정 밖이다). 정책 함수 안에서는 시작한 주체를 보지 않고, 스케줄러가 자동 시작을 만들지 않는 것으로만 작동한다. 공장 pass 문지기의 우선순위와 공장 고유 사유는 §7.7 그대로다.
- **돌던 실행 *(전환 전 구버전 기준; PR 3 이후 전역 정지 없음)*.** 전체 정지가 켜지면 Desk가 띄운 프로바이더 프로세스 가운데 코딩 `af` run에 묶이지 않은 것은 종류와 무관하게 끊고 종결 사유 `estop_active`를 남긴다. 코딩 `af` run에 묶인 프로세스(§7의 `af` 세션)와 run 자체에는 신호도 `af abort`도 보내지 않는다(§26.3). 신호는 Desk가 직접 띄운 자식의 프로세스 그룹에만 보낸다.
- **개별 제어와 와이어 호환 (`#5237`).** 전역 정지 대체 API나 일괄 해제 API는 새로 만들지 않는다. 클라이언트는 `PATCH /api/bots/{botId}` (`{"state": "paused" | "active"}`), `POST /api/bots/{botId}/conversations/{conversationId}/stop`, `POST /api/bots/rooms/{roomId}/halt`, `PATCH /api/bots/{botId}/routines/{routineId}` (`{"paused": bool}`)를 개별 호출한다. `GET /api/bots/status`의 필수 필드는 `ok`·`botCount`뿐이며, 임시 `estop: false`는 1회성 이행 성공 후에만 반환하고 PR 5에서 제거한다.
- **해제.** *(전환 전 구버전 기준)* 해제 권한은 §26.3 그대로다. 해제는 끊긴 실행을 다시 시작하지 않는다.

### 30.4 프로바이더 끄기와 모델 해석 (`P3`, `P4`, `P5`, `P11`–`P13`)

- **끄기의 키.** 경유 프로바이더(실제로 띄우는 런타임 id, 직접 API 런타임은 그 하네스 id)다. 꺼진 경유 프로바이더로 가는 요청은 `provider_disabled`로 거부한다. 같은 계열 모델을 다른 런타임으로 경유하는 조합은 별개의 쌍이며 따로 끈다.
- **허용 목록.** 키는 (경유 프로바이더, 모델, 계정)이고 소유자만 바꾼다. 목록 안에서는 실행 주체가 자유롭게 고른다. 목록 밖의 요청은 `model_not_allowed`로 거부한다. 단, `settings.json`이 정상 판독되고 `providers.allowlist` 키가 부재(`[]` 명시 빈 목록 제외)이며 설치 출처가 `Unknown`이어서 `model_not_allowed`가 발생한 경우에는 `install_origin_unknown`(세션 생성·턴 409, `POST /api/policy/evaluate`·`executionMatrix` HTTP 200 본문 `code: "install_origin_unknown"`)과 소유자 복구 안내를 반환한다(파싱 오류·명시적 `[]`·선행 거부 사유는 덮어쓰지 않음). 허용 목록의 `default` 항목은 CLI 자체 기본 모델에 맡기는 기본 모델이다(실행 시 모델 인자를 강제로 붙이지 않으며, `default` 실행의 비용은 관측 전까지 `null`로 추측 가격을 넣지 않고 요청 모델과 관측 모델을 §26.7대로 따로 기록한다). 요청에 모델이 없거나 `default`이면 소유자가 그 경유 프로바이더에 정해 둔 `providers.defaultModels` 값으로, 그것이 없으면 `default` 항목으로 허용 목록을 판정한다. 목록의 초깃값은 `providers.allowlist` 키가 없을 때 한 번만 산출·저장하며(이미 목록이 있는 설치에 새로 등록된 프로바이더는 아래 "새 프로바이더의 한 번 채움"을 따른다), 켜져 있는 경유 프로바이더 × (`default` ∪ 설정된 고정 모델(세션·봇·자동화·계정 `defaultModel`·`providers.defaultModels`) ∪ 기존 출처 카탈로그(모델 탐색 캐시·`models.custom`·가격표)) × (`default` ∪ 등록 계정) 조합으로 구성한다. 소유자가 켜져 있는 프로바이더에 새 계정을 추가하면 그 계정의 기본 조합(`default` ∪ 계정 `defaultModel` ∪ 기존 출처 카탈로그·`providers.defaultModels`, 계정 `defaultModel`은 `default` 계정 조합 포함)을 허용 목록에 함께 추가한다. 소유자가 꺼져 있던 프로바이더를 켤 때(`PATCH /api/providers/:id` `enabled: true` 또는 `PATCH /api/settings`에서 `providers.disabled` 제거·같은 요청에 `providers.allowlist`를 명시한 경우 제외) 그 프로바이더의 기본 조합(`default` ∪ 설정된 고정 모델 ∪ 기존 출처 카탈로그 × (`default` ∪ 등록 계정))을 허용 목록에 자동 추가하고, 소유자가 `PATCH /api/provider-accounts/:id`로 켜져 있는 프로바이더 계정의 `defaultModel`을 바꿀 때 변경된 `defaultModel`의 (`default` ∪ 해당 계정) 조합을 허용 목록에 자동 추가한다(이미 켜져 있던 프로바이더의 무변경 `enabled: true`와 꺼져 있는 프로바이더의 계정 추가·수정은 편입하지 않는다). 비소유자(모바일 `mobile:standard`·`mobile:readonly`의 계정 추가·수정·`defaultModel` 변경은 `#1982`로 §7.6·§26.7에서 `403 forbidden` 사전 차단되며, 프로바이더 켜기 등 비소유자 허용 경로가 남아 있더라도)가 프로바이더를 켜거나 계정을 변경할 때는 허용 목록을 자동 편입하지 않는다(`#668` `m-c`, `#725` D1=A). 이후 소유자가 프로바이더를 다시 켜면 그 시점에 저장된 고정 모델과 등록 계정으로 기본 조합을 산출한다. 소유자 전용 쓰기 범위는 `providers.allowlist`, `providers.defaultModels`, `providers.httpEndpointHosts`(§26.6 `P22`), `providers.cliAutoUpdate`(§32), `settings.mobile.allowConversationAccountSwitch`(§26.7), 프로젝트 기본 계정(`projects.defaultAccounts`, §26.7), 비객체 `providers`(삭제 우회)에 적용한다. `disabled`·`PATCH /api/providers/:id`는 기존 접근 권한을 유지한다. 구형 `providers.accountFailover`(`autoSwitchOnLimit`·`backupAccountIds`·`autoDowngradeModelOnLimit`)와 `providers.autoSwitchOnLimit`은 읽기·구형 쓰기 호환을 위해 기존 접근 권한을 유지하되, 서버가 실행 권한을 항상 실효 `false`로 고정한다(`#649`, `#1982`, §26.7).
- **새 프로바이더의 한 번 채움 (`#2587`).** 서버는 기동할 때 클라이언트 연결을 받기 전에, 등록된 프로바이더 가운데 채움 기록에 없는 것의 기본 조합을 허용 목록에 한 번만 추가한다. 채움 기록은 DB `desk_flags`의 `provider_allowlist_seeded`(정규 ID 배열)이며 설정 API로 바꿀 수 없다. (1) 기록이 있는 프로바이더는 다시 채우지 않는다. 소유자가 목록에서 뺀 프로바이더는 재기동해도 돌아오지 않는다. (2) 허용 목록은 있고 기록이 없는 예전 설치는 `claude`, `codex`, `agy`, `cursor`를 이미 채운 것으로 본다. (3) 꺼져 있는 프로바이더는 목록에 넣지 않고 기록만 한다. 소유자가 켜면 위 켜기 규칙이 기본 조합을 넣는다. (4) 목록이 상한(`PROVIDER_ALLOWLIST_MAX_ENTRIES`)에 차서 하나도 넣지 못했으면 기록하지 않고 다음 기동에 다시 시도한다.
- **새 설치의 실시간 탐색 모델 편입 (`#5047`).** 서버는 `desk_flags`의 `provider_allowlist_mode`로 자동 편입 여부를 구분한다(`auto_managed` | `owner_managed`). 빈 데이터로 처음 허용 목록을 만든 설치는 `auto_managed`로 시작해, 켜져 있는 경유 프로바이더의 실시간 모델 탐색이 돌려준 유효한 모델 ID(단일 검사 `af_protocol::policy::is_valid_model_id`)를 현재 활성 계정과 `default` 조합으로 허용 목록에 함께 넣는다. 소유자가 `providers.allowlist`를 직접 저장하면 같은 트랜잭션에서 `owner_managed`로 바뀌며 이후 탐색 결과는 허용 목록을 바꾸지 않는다. 이 기록이 없는 기존 설치는 `owner_managed`로 보아 소유자가 뺀 모델을 다시 넣지 않는다. 모델 탐색 디스크 캐시(`provider-models-cache.json`)에는 `id`·`label` 등 원시 메타만 저장하고 `contextWindow`·`family`·`visualDecision`·`orchestration` 같은 정적 표 파생 값은 응답을 만들 때 최신 표에서 다시 계산한다(구 캐시 파일에 옛 값이 남아 있어도 최신 표의 값이 나간다).
- **직접 API 런타임의 예외 (`P11`–`P13`).** 직접 API 런타임(§26.6)에는 위 `default` 규칙과 자동 편입을 적용하지 않는다. (1) 요청에 모델이 없거나 `default`이면 `providers.defaultModels`나 `default` 항목으로 대신 판정하지 않고 `direct_model_required`로 거부한다. 소유자가 허용 목록에 명시한 (런타임, 모델, 계정) 항목의 명시 모델로만 실행한다. (2) 직접 API 항목은 허용 목록에 자동 편입하지 않는다. 프로바이더 켜기, 계정 추가, 계정 `defaultModel` 변경, 초깃값 산출, 경유 프로바이더 사이 fair-share 시드·절단(`PROVIDER_ALLOWLIST_MAX_ENTRIES`)이 직접 API 항목을 만들거나 채우지 않으며, 소유자가 `providers.allowlist`에 명시한 항목만 유효하다. (3) 한도·인증·일시 오류 뒤에도 예비 계정, 다른 계정, 다른 런타임(설치형 포함)으로 바꿔 실행하지 않는다. 쓸 수 없으면 `account_unavailable`로 닫는다. 설치형 런타임에는 이 예외가 없으며 위 규칙이 그대로다(`P17`).
- **대체 금지.** 요청한 (경유 프로바이더, 모델)을 다른 것으로 바꿔 실행하지 않는다. 프로바이더가 꺼져 있을 때, 한도·인증 오류 뒤, 프로바이더가 요청 모델을 거부한 뒤에도 같다. 실패로 닫고 사유를 남긴다. §26.7의 교차 제공자 새 작업 잔량 추천(`GET /api/usage/limits?headroom=new_task`)은 읽기 전용 참고이며 기존 세션·요청된 제공자·모델을 바꾸거나 `409 account_selection_required`를 우회하지 않고, 추천 적용 세션(`startMeta.headroomSelectionConfirmed = true`)은 한도·인증 오류 뒤 자동 재시도와 대체 재전송을 차단한다(`#2408`).
- **예비 계정 (구독 자동 전환 폐기, `#1982`).** §26.7 개정(`#1982`)에 따라 구독 로그인 프로바이더의 한도·인증 오류 뒤 다른 구독 계정으로의 자동 전환·순환은 전면 금지한다. 구형 `settings.providers.accountFailover` 또는 `settings.providers.autoSwitchOnLimit`이 `true`로 남아 있어도 예비 계정으로 자동 전환하지 않고 즉시 중단하며, 허용 목록 판정도 요청된 단일 (경유 프로바이더, 모델, 계정)에만 적용한다. 사용자가 수동으로 새 대화의 계정을 고른 경우에만 그 계정의 (경유 프로바이더, 모델, 계정) 허용 목록과 권한을 다시 판정한다.
- **모델 강등.** §26.7의 같은 계정 안 모델 강등(`autoDowngradeModelOnLimit`)은 "대체 금지"와 어긋나므로 `false`로 고정하고 켜는 화면을 숨긴다. 다시 열려면 `policy_model`에 사전 선언 강등을 넣어 반례 0을 보인 뒤 이 절을 개정한다. 요청 모델과 관측 모델을 따로 기록하는 규칙(§26.7)은 그대로다.
- **프로젝트 기본값 검사 (`#3382`).** `PATCH /api/projects/:id`는 모르는 `defaultProvider`를 `400 unknown_provider`, 틀린 `defaultModel`을 `400 invalid_default_model`, 틀린 `defaultEffort`를 `400 invalid_default_effort`로 거절한다. `null`은 비운다.

### 30.5 권한 (`P2`, `P6`, `P9`)

권한 수준은 읽기 전용 < 물어보고 실행(`supervised`) < 작업 폴더 자동 편집 < 전체(`full`) 순이다(저장 값의 철자는 기존 `autonomy` 값을 따른다). 유효 권한은 아래 층을 위에서 아래로 적용한 최솟값이다. 어느 층도 값을 넓히지 않는다.

| 층 | 규칙 |
|---|---|
| 호출 인자 | 요청 권한과 실행 형태의 상한 중 작은 값 |
| 소유자 | 소유자가 정한 상한(`settings.autonomy.ownerCap`, 기본 `full`) 이하. 코딩 작업(`af start`)의 작업자 권한 인자에도 적용하며, `read_only`이면 §30.1의 진입점별 계약대로 `owner_autonomy_cap_read_only`로 거부한다 |
| 부모 | 부모 실행의 유효 권한 이하 |
| 무인 | 사람이 지켜보지 않는 실행(일정, 자동화, 깨우기, PM 런타임, 웹훅)은 무인 상한(`settings.autonomy.unattendedCap`, 기본 `full`) 이하이고, 승인 질문은 거절로 닫는다. 사람이 직접 시작하지 않은 코딩 작업(PM, 봇 위임, 자동화)의 작업자 권한 인자에도 이 상한을 적용한다(§30.1) |
| 승격 출처 | 소유자 승인 기록이 없으면 물어보고 실행 이하 |
| 블랙박스 | 블랙박스 노드는 작업 폴더 자동 편집 이하 |

- **승격 출처.** 소유자 승인 기록은 소유자 인증(로컬 소유자, 설치 토큰)으로 저장한 설정(세션 `startMeta.elevationGrant`, 자동화 생성·수정 행위자, 봇 `writeMode` 저장 행위자)이나 1회용 승인 CAS(§26.2)다. 요청 본문의 필드(비소유자가 저장한 `approvedAutonomy` 포함), `mobile:standard` 범위, 봇·세션 토큰은 승격 출처가 아니다. 소유자가 생성·수정한 자동화의 `approvedAutonomy`와 봇의 `writeMode`는 소유자 승인 출처로 인정하며, 행위자 기록 도입 이전 레거시 행만 기존 `main` 동작 유지를 위해 소유자 기록으로 간주한다(신규 행 미기록·읽기 오류는 `Absent` fail-closed). 비소유자가 생성·수정했거나 비소유자가 실행을 요청한 자동화·봇·세션 턴은 `supervised` 이하로 제한한다. 기존 저장 값은 마이그레이션으로 덮어쓰지 않고 읽을 때 판정한다. 새 자동화 세션의 `startedBy`는 기존 `main`과 동일하게 `{"kind":"user"}`를 유지하며 무인 판정은 `automation_runs.session_id` 연결로 한다. 소유자가 자동화 세션에 직접 보내는 후속 턴은 유인으로 판정한다. 세션 포크는 부모 실행으로 보지 않으며, 소유자 포크는 소유자 승인으로, 비소유자 포크는 원본 유효 권한 이하로 판정한다. 한도 자동 재시도는 원래 턴의 출처와 유인 여부를 그대로 유지한다. 출처를 모르는 턴 재개(업그레이드 전 중단 세션 재개·기록이 없는 큐 턴 등)는 가장 좁은 값(`Absent`·무인)으로 fail-closed 판정한다(`#673`).
- **리뷰 대화와 옆 대화.** `forkedFrom.kind`가 `review`나 `side_chat`인 세션은 실행 형태의 상한이 읽기 전용이다. `PATCH /api/sessions/:id`가 이 세션의 `autonomy`를 읽기 전용보다 높이면 `409 session_read_only`로 거부하고 아무것도 바꾸지 않는다. 권한을 적지 않은 포크는 읽기 전용을 물려받는다.
- **사이드 챗에서 본 대화로 전달 (`deliver_to_parent`, `#3296`).** 검증된 사이드 챗(`forkedFrom.kind == "side_chat"`, `forkedFrom.sessionId == parentSessionId`)의 유인 실행에는 `session_side_chat_deliver` 범위의 루프백 MCP 서버 `afdesk_side_chat`과 단일 도구 `deliver_to_parent`(`message`, 선택 `idempotencyKey`, `additionalProperties: false`)만 붙인다. 프로바이더는 이름 분기 없이 설명자의 `skill_transport()`로 똑같이 붙인다(`ADR-0013 §2.8`). 호출 토큰의 세션이 아니면(일반·작업·설치 토큰 포함) `mcp_tool_not_allowed_for_scope`로 거절하고, 대상은 항상 DB에서 재검증한 같은 프로젝트의 본 대화뿐이다(교차 프로젝트 `cross_project_parent_forbidden`, 삭제·부재 `parent_session_not_found`, 보관 `role_session_archived`/`session_archived`, 보관된 프로젝트 `project_archived`). 비밀 패턴(`secret_in_content`)과 길이 상한(16,000자)을 검사하고, 예약 접두사 `side-chat-deliver:`로 결정적 `clientMessageId`를 계산해 재시도·재기동 뒤에도 본 대화에 정확히 한 번만 들어간다. 본 대화가 쉬는 중이면 새 턴(`deliveryStatus: "started"`), 일하는 중이거나 멈춘 말(`#3192`)이 있으면 뒤에 줄 선 말(`deliveryStatus: "queued"`)로 들어가고, 본 대화의 `user_message`는 `[From side chat <8자 ID>]` 머리말과 `sideChatDelivery: { sessionId, title, turnId }` 메타데이터로 출처를 남긴다. 실행 주체는 `TurnOrigin::Host`, 권한 출처는 `side_chat`과 `session:<id>`의 좁힌 값(`attended: false`)으로 고정해 본 대화의 권한·승인·정지(`estop_active`, `host_boot_hold`)·프로바이더/계정·프로젝트 제한이 그대로 적용되고 전달로 권한이 늘지 않는다. 응답은 통합 봉투(`afdesk.side-chat-deliver/1`)다.
- **무인 실행 도구 및 승인 질문.** 무인 실행(일정, 자동화, 역할 깨우기, PM 런타임, 웹훅)은 `Ask::Reject`로 승인 질문을 즉시 거절하되, 읽기 도구는 유지한다(`NoTools`/`--tools ""`로 강등하지 않으며 `agy` 자동화가 기본 설정에서 `capability_unavailable`로 실패하지 않게 하고, Codex `supervised`는 무인·대화형 모두 신규 실행 `--sandbox read-only`·재개 `-c sandbox_mode="read-only"`와 `-c approval_policy="never"`를 함께 강제해 사용자 로컬 Codex 설정으로 권한이 넓어지지 않게 한다; `#676`). PM 런타임과 역할 깨우기 턴도 같은 무인 규칙을 적용해 판정(`Ask::Reject`)과 실제 실행(대화형 질문 비활성·즉시 거절)이 일치하게 한다.
- **보관된 대화의 승인과 푸시 (`#3382`).** 보관된 대화는 새 도구 승인을 만들지 않고, 그 대화의 승인·확인할 일 푸시를 보내지 않는다.
- **실제로 쓰는 권한 표시 (`#3382`).** 세션 응답(HTTP·내보내기·트리아지·MCP)과 라이브 `session.created`·`session.updated`·`session.archived` WebSocket 이벤트(`/ws`)는 `effectiveAutonomy`를 함께 싣는다(`#3519-A`, `#3519-B`). 권한 상한으로 좁힌, 실제로 실행하는 권한이다. 저장한 `autonomy`는 요청한 값 그대로 둔다. `subscribe` 재전송과 `ephemeral_rx` 지연 후 catch-up(`is_replay = true`)은 현재 설정이나 현재 `startMeta`로 `effectiveAutonomy`를 지어내지 않고 저장된 값만 유지한다. 라이브 보강에서 `sessionId`·`payload.session.id` 불일치, 소프트 삭제(`deleted_at IS NOT NULL`) 대상 세션, 설정·DB 조회 실패는 `read_only`로 fail-closed 처리한다.
- **외부 MCP (`P6`).** 외부 MCP 서버(변경형 `mutating_requires_approval` 포함)는 `effective_autonomy` 정책 결과를 그대로 소비한다. 소유자 승인으로 유효 권한이 `auto` 또는 `full`(`WorkspaceAutoEdit`, `FullBypass`, `BotWorkspaceWrite`)이거나 실시간 승인 질문 경로가 있는 프로바이더(`claude`, `agy`, `grok`)의 소유자가 직접 고른 대화형 `supervised` 세션(호출마다 승인 질문)이면 첨부하고, 승인 질문을 거절로 닫는 실행(무인 실행)이나 `supervised` 이하로 좁혀진 실행에서는 변경형 외부 MCP를 첨부하지 않는다. 단, `grok`의 `BotWorkspaceWrite`는 `#5020` 정책(`MCPTool` 거부)에 따라 외부 MCP를 붙이지 않는다. 실시간 승인 질문 경로가 없는 `codex` 대화형 `supervised` 세션에서는 읽기 전용 외부 MCP(`read_only`)만 유지하고 변경형 외부 MCP는 제외한다(`IsolationScope::Session`·`IsolationScope::Bot` 공통; 페일오버 시도는 정책 판정 뒤 MCP를 준비하며, 내부 Desk MCP(`work-items`, `afdesk_pm`, `readonly_mcp`, `af_skills`)는 자체 가드·CAS로 통제되는 별도 범위다; `#676`).
- **봇이 목표·결정을 읽는 길 (`#3381`).** 봇은 읽기 전용 도구 `get_bot_dashboard`로 필요할 때만 자기 목표·결정 화면의 확정된 내용을 읽는다. 턴마다 넣지 않는다.
- 사용자가 직접 추가한 외부 MCP 서버를 대화·봇·방에 전달하려면 참고 파일(agent-config-mcp.json)을 읽지 않고 마켓플레이스 설치 경로(POST /api/mcp-marketplace/install, catalogId: "custom")로 등록한다. 직접 등록은 로컬 소유자 확인(confirmedByOwner: true), 실행 명령·URL 안전 검사, 비밀 값의 ServerVault 분리 보관(DB·참고 파일 등 영구 디스크 평문 저장 금지; StdioConfig 프로바이더 실행 시에만 턴 수명 0600 임시 설정 파일로 주입하고 턴 종료 시 삭제), 기본 위험 등급 mutating_requires_approval, 실제 연결 시험(lastTestOk == true) 통과를 거친 뒤에만 §30.5 권한 규칙으로 첨부한다.
- **직접 등록의 형식과 다시 등록 (`#3325`).** 직접 등록에서 `spec.type`이 없으면 `transport`에 맞춰 채우고, 둘이 다르면 `400 invalid_spec`이다. `stdio`의 `args`가 없으면 `[]`로 본다. 비밀 값과 함께 다시 등록하면 연결 시험 결과를 지우고, 다시 통과할 때까지 붙이지 않는다.
- **원격 MCP 목록의 허용 주소.** `POST /api/mcp-marketplace/refresh-remote`는 `settings.mcp.remoteRegistryHosts`를 읽는다. 목록이 비어 있으면 주소를 더 제한하지 않는다(https, 사설 주소 차단 등 기존 검사는 그대로다). 하나라도 있으면 요청 주소의 호스트 이름이 목록의 한 항목과 정확히 같을 때만 받고(하위 도메인 제외, 포트는 보지 않음), 아니면 네트워크 요청 없이 `403 remote_registry_host_not_allowed`로 거절한다. 다른 주소로 넘기는 응답(redirect)은 따라가지 않는다. 저장된 목록을 읽지 못하거나 형식이 틀리면 비어 있는 것으로 보지 않고 `409 remote_registry_hosts_unreadable`로 거절한다.
- **SSE 방식 외부 MCP (`#5011`).** 설명자 `mcp_sse`가 프로바이더마다 셋 중 하나를 정한다. `Native`는 CLI가 등록 주소에 직접 연결한다. `ServerRelay`는 Desk 서버가 SSE를 루프백 `streamable-http`로 바꿔 준다. `Unsupported`는 이유와 함께 뺀다. 뺀 서버의 주소와 비밀 값은 CLI에 넘기지 않는다. 턴마다 뺀 이유를 서버 기록에 남기고, 설치 응답의 `blockedProviders[]`(`provider`, `code`, `reason`)로도 알린다. `code`는 `sse_unsupported`와 `sse_relay_off`다. 바꿔 주는 길을 열지 못한 턴도 그 서버를 빼고 서버 기록에 이유를 남긴다. 공개 응답의 `capabilities.mcpSse`는 `Native`에서만 `true`다. 바꿔 주는 길은 Desk 서버 안에서만 돌고 새 프로세스를 띄우지 않는다. 설치를 턴에 붙일 때 열고 턴이 끝나면 닫는다. 루프백 주소는 턴마다 새로 만든 32바이트 토큰으로만 받고, CLI에는 그 토큰만 준다. 등록한 헤더와 토큰은 서버 밖으로 내보내지 않고, 응답에 그대로 나온 값은 `jsonrpc`와 `id`를 뺀 모든 칸의 이름과 값에서 가린다. 원격 주소는 `https://`만 쓰고(루프백 제외) 공인 주소로만 연결하며 redirect를 따라가지 않는다. 서버가 알려 준 전송 주소의 출처(scheme·host·port)가 등록 주소와 다르면 거절한다. 상한은 SSE 이벤트 하나(필드 이름까지) 1 MiB, 연결마다 기다리는 요청 16개, 붙인 서버마다 한 턴에 연결 4개, 전송 주소 대기 10초, 응답 대기 120초다. 응답 대기는 `POST`를 보낼 때부터 잰다. `POST`의 HTTP 응답보다 SSE 답이 먼저 오면 그 답으로 끝낸다. 넘거나 끊기면 도구 호출이 이유를 담은 오류로 끝난다. 1 MiB를 넘은 답은 그 요청만 오류로 끝내고 연결은 둔다. 답의 `id`를 찾지 못하면 그때 기다리던 요청을 모두 오류로 끝낸다. 원격 서버와 끊긴 연결은 바로 지우고, 그 연결로 온 다음 요청에는 `404`로 답해 CLI가 새로 연결하게 한다. 서버가 먼저 보내는 진행 알림·모델 요청·질문은 전하지 않는다. 변경형 서버의 첨부와 승인 규칙은 위 외부 MCP (`P6`)와 같다. `AFDESK_B_OFF=1`이면 `ServerRelay`를 닫고 이유와 함께 뺀다. CLI가 SSE를 직접 받으면 설명자를 `Native`로 바꾸고 이 길을 지운다.
- **원격 HTTP MCP OAuth 토큰 보관 및 자동 갱신 (D27-Server #1).** 원격 HTTP MCP(`streamable-http`·`sse`)의 OAuth 자격 증명(`access_token`, 선택 `refresh_token`, `expires_at`, `token_endpoint`, `client_id`, 선택 `client_secret`, `scope`, `token_type`)은 `ServerVault`의 설치·대상 격리 키(`mcp.<installId>.oauth.<nonce>.<fieldHash>`) 한 곳에 묶어 저장한다. DB·로그·오류 메시지·`ProcessSpec` `Debug` 출력·API 응답·연결 시험 성공 응답(`serverInfo`, `discovered_tools_json`, `result`)에는 토큰 원문과 원시 OAuth 오류 본문을 절대 남기지 않는다(갱신 전·후 모든 OAuth 비밀값을 누적 마스킹). 읽기 응답(`GET /api/mcp-marketplace/installs` 등)은 `oauth` 안전 메타데이터(`authStatus`: `connected` | `expiring` | `expired` | `needs_reauth`, `hasRefreshToken`, `expiresAt`, `tokenType`, 선택 `scope`·`clientId`·`tokenEndpoint`·`lastRefreshedAt`·`lastRefreshErrorCode`)만 노출한다. `token_endpoint`는 프로덕션에서 `https://`만 허용하고 사용자 정보 포함·루프백·사설·링크로컬·메타데이터 주소·리다이렉트·프래그먼트·비밀 패턴을 거절하며(제한된 타임아웃·응답 크기 64 KiB 상한), 테스트 환경에서만 명시적 루프백을 허용한다. `expires_in`은 숫자·숫자 문자열(초)을, `expires_at`은 epoch 초/밀리초를 모두 밀리초로 정규화한다. `client_id`와 `client_secret`이 모두 있는 갱신 요청은 RFC 6749 §2.3.1 HTTP Basic 인증(폼 본문에서 중복 제거)을 사용하고, `client_secret` 단독 존재 시에만 폼 본문으로 전송한다. 만료 60초 전 이내(`expiring`)·만료(`expired`) 사전 갱신은 서버 연결 시험(`/test`)과 CLI 턴 첨부 준비(`maybe_prepare_external_mcp_installs`)에 공통 적용하며, HTTP `401` 자동 1회 재시도는 서버가 직접 HTTP MCP 요청을 수행하는 `/test` 경로에만 적용한다(CLI 턴 첨부는 사전 갱신 실패 시 해당 설치를 fail-closed 제외). 갱신은 분리된 `tokio::spawn` 태스크에서 `Arc<ServerVault>`를 소유하고 키 단위 단일 비행(single-flight) 잠금으로 직렬화해 호출자 타임아웃 시에도 회전 저장을 완료한다(강제 갱신 포함 중복 회전 방지, 삭제·교체된 키 부활 차단, 충돌 시 `mcp_oauth_key_changed` HTTP `409`). 갱신 응답이 새 `refresh_token`을 주면 교체하고 생략하면 RFC 6749 §6에 따라 기존 값을 유지해 Vault에 원자적으로 쓴다(디스크 쓰기 실패 시 메모리 폴백 유지 + 안전 경고). HTTP `200` 본문이라도 `error` 필드(`invalid_grant` 등)가 있으면 오류로 우선 판정한다. 갱신이 `invalid_grant`·`400`·`401`로 실패하면 `refresh_token`을 비우고 `needs_reauth` 상태를 Vault에 저장(디스크 실패 시 메모리 반영)한 뒤 원시 본문 없이 `mcp_oauth_reauth_required`로 fail-closed 처리한다(`/oauth/refresh`는 HTTP `409`, `/test`는 HTTP `200` 본문 `result.ok: false`·`result.errorCode: "mcp_oauth_reauth_required"` 및 DB `last_test_error`). 모든 프로바이더는 같은 준비 경로를 타며 프로바이더 이름 분기를 두지 않는다. 자격 증명 등록·교체는 `POST /api/mcp-marketplace/install`의 선택 `oauth` 필드(카탈로그 intent 설치 포함 `oauth` 포함 시 로컬 소유자 검증 및 intent 소진 전 사전 검증) 및 소유자 전용 `PUT`/`POST /api/mcp-marketplace/installs/:id/oauth/token`(로컬 소유자·`confirmedByOwner: true`, 교체 시 `last_test_ok` 초기화)으로 수행하고, 수동 갱신은 `POST /api/mcp-marketplace/installs/:id/oauth/refresh`(기존 `/api/mcp-marketplace` 모바일 쓰기 차단 상속)로 수행한다.
- **소유자 전용 설정·프로젝트 키.** `POST /api/projects`·`PATCH /api/projects/:id`의 `autonomy`, `PATCH /api/settings`의 `autonomy`·`projects.*`(비객체 삭제 우회 포함)·`providers.blackboxModels`·`mcp.remoteRegistryHosts`(비객체 `mcp`로 지우는 우회 포함)는 소유자 전용이며 비소유자 요청 시 HTTP 403 `owner_required`로 거부한다. 새 설정 키와 기본값은 `settings.autonomy.ownerCap` = `"full"`, `settings.autonomy.unattendedCap` = `"full"`, `settings.providers.blackboxModels` = `[]`이다.
- **블랙박스 노드.** 프로바이더가 제공하는 자체 오케스트레이터(하위 실행을 스스로 띄우는 모드; `role == "blackbox"`, `startMeta.blackbox`/`nodeKind`/`executionKind`, 또는 정규화·기본 모델 해석 결과가 `settings.providers.blackboxModels`에 일치하는 경우)는 안을 들여다보지 않고 밖에서만 경계 짓는 노드다. 이 절의 정지·프로바이더·모델·권한 판정을 노드 전체에 적용하고, 전체 우회 인자(`--dangerously-skip-permissions`, `--dangerously-bypass-approvals-and-sandbox`)를 넘기지 않는다. 노드가 만든 저장소 변경의 완료는 `run.done`으로만 판정한다(§26.1).
- **자율 Todo 쓰기 권한 (D23 S0 + S1C, `ADR-0042`).** `NoTools`, `UnattendedReject`, 보관·삭제 세션은 `TodoTrackingMode::Disabled`(읽기·쓰기 차단)다. `mobile:readonly`도 `Disabled`로 쓰기를 차단하되 권한이 있는 다른 세션에서 온 읽기 갱신 수신만 허용한다. `ReadOnlyExplorer`는 `observe_only`로 닫고 기존 `session_work_items` 3도구만 유지한다.

### 30.6 거절, 보호 경로, 자동화 (`P6`, `P7`, `P8`)

- **봇 워크플로의 사람 승인 단계.** 본문 `{"approved": false}`는 그 단계를 `rejected`로 기록하고 다음 단계를 실행하지 않는다(다음 단계의 실행 기록 0행). `approved`가 없는 본문은 400이다.
- **보관된 봇의 쓰기 (`#3381`).** 보관된 봇에 스킬 등록·고정·해제, 기억 추가·제안·수정·승인, 1:1 카드 만들기를 부르면 `409 bot_archived`이고 쓰기 0이다. 기억 삭제와 만료는 된다.
- **보호 경로.** 이름이 `.git`, `.agent-flow`인 경로 구성요소의 아래와 자격 증명 디렉터리(`.ssh`, `.aws`, 프로바이더 로그인 디렉터리)다. 판정은 `..`과 심볼릭 링크를 해소한 경로로 한다. 쓰기 대상이 보호 경로인 실행 시작 요청은 `protected_path`로 거부한다. 설정 파일 쓰기 API(`PUT /api/agent-config/file`, `DELETE /api/agent-config/file`, `PUT /api/files`)는 보호 경로를 기존 코드 `forbidden_file`(403)로 거부하고 파일·백업을 만들거나 바꾸지 않는다(`DELETE /api/agent-config/file`도 같은 쓰기 판정을 따른다). 단, `agent-config`가 지정 루트의 지정 설정 파일(`agentflow` 루트의 `.agent-flow/INSTRUCTIONS.md` 등, `home`·`claude`·`codex`·`auto_memory` 루트의 기존 편집 대상)을 쓰는 것은 허용하며, 이 허용 예외 판정은 정책 모듈 한 곳(`af-protocol`)에만 둔다(호출 쪽에 별도 예외 매개변수를 두지 않는다). `.git`·`.ssh`·`.aws`·프로바이더 로그인 토큰과 자격 증명 파일은 어느 루트에서도 계속 금지한다. 설정 파일 읽기 경로(`GET /api/files`, `GET /api/agent-config/file`, `POST /api/agent-config/diff`)도 `..`과 심볼릭 링크를 해소한 전체 경로에서 `.git`·`.agent-flow`·`.ssh`·`.aws`와 자격 증명 파일 읽기를 `403 forbidden_file`로 거부하되(`root=agentflow`의 비심볼릭 `INSTRUCTIONS.md` 예외는 쓰기와 동일하게 유지하며 상위 경로가 `.git`·`.ssh`·`.aws`인 경우는 거부), 로그인 디렉터리 안 프로젝트의 일반 설정 파일 읽기는 자격 증명 파일 외 기존 규칙을 유지한다(`#677` R1·R3). 산출물 읽기(`GET /api/artifacts`)의 상위 경로 탈출(`..`)은 기존 `400 invalid_path`를 유지한다(`#677` R2). 원격 범위에서 `/api/agent-config`와 `/api/sessions/:id/agent-config/loaded`는 모바일 범위(`cds_`, `is_cds_denied_path`)에서 전면 차단하고, SSH 연결(`is_ssh_attach_denied_path`)은 GPUI 원격 설정 편집을 위해 허용을 유지한다(`#677` R4).
- **자동화.** 자동화 실행은 실행 지점이다. 수동 실행(`run`)과 일정·이벤트 실행 모두 §30.2의 판정을 거치고, 요청 모델을 §30.4대로 해석해 프로바이더에 넘긴다. 무인 실행이므로 §30.5의 무인 층을 적용한다.
- **보관된 봇의 예약 (`#3381`).** `PATCH /api/bots/:botId/routines/:routineId`는 보관된 봇이면 `409 bot_archived`이고 쓰기 0이다.


### 30.7 `af start` 모델 선택 (ADR-0035 §5.3, #708)

이 절은 화면의 `POST /api/af/start`가 모델을 고른 요청을 `af start` 인자로 바꾸는 규칙이다. 클라이언트(웹·Mac)는 모델 목록을 손으로 들고 있지 않고, 서버의 실행 중 조회 결과(`GET /api/snapshot`의 `runner.providers[].models`)를 그대로 보인다. 요청 본문은 지금 필드(`provider`, `model`, `effort`, `managed`)를 그대로 쓴다.

1. **변환.** `model`이 비었거나 `default`이면 `--model`을 붙이지 않는다(`af`의 pin이 정한다). 그 밖이면 서버가 앞의 `worker=`를 한 번 떼어 이름을 얻는다. 서버 조회 목록에서 같은 `provider`·같은 `id`의 항목에 `resolvedId`가 있으면 그 값을 이름으로 쓴다. 그다음 `--model worker=<provider>:<이름>`과 `--managed`를 만든다. 이 절의 `provider`는 모두 요청 값을 `SupportedProvider::from_id`로 정규화한 정식 id(`.id()`)다. 그래서 별칭 `claude-code`는 `claude`가 되고, `worker=claude-code:<이름>`은 만들지 않는다. 조회 목록 대조와 3번의 `codex` 비교도 이 정식 id로 한다. `model`이 없어도 `managed == true`이면 `--managed`는 지금처럼 붙는다(3번의 codex 거부 대상). `effort`는 지금처럼 `--effort worker=<level>`이다.
2. **형식 검사.** 서버 한 곳의 함수 하나(`server-rs/crates/af-desk-server/src/features/af_cli/start_model.rs`)가 코어 고정 판(`deploy/vm/versions.env`의 `AF_CORE_SHA`, `8dfefce9dd23e6ab0a54ff466c35d9a0e3eaad73`)의 `af:crates/af-cli/src/start.rs` `is_managed_model_pin` `<provider>:<이름>` 규칙과 같게 검사한다: 3–128자, 첫 글자 영숫자, `[A-Za-z0-9._-]`만 허용(`-`·숫자 포함 요건 없음), 대소문자 구분 없는 별칭 아님(전역 `pricing.json` 계열 별칭 `fable`·`opus`·`sonnet`과 프로바이더별 `af_host::launcher::WORKERS` `model_aliases`: `claude`는 `default`·`best`·`opusplan`·`fable`·`opus`·`sonnet`·`haiku`, `codex`·`agy`는 `default`; 서버 정본 `ProviderRegistration.model_aliases`), 비밀 모양 아님. `worker=` 말고 다른 역할(`<역할>=`)이 붙었거나, 이름에 `:`가 있거나, `provider`가 없거나 정규화에 실패하거나, 검사에 걸리면 `af start`를 부르지 않고 HTTP 400 `invalid_request`로 거부한다. 코어 고정 판이 바뀌면 같은 PR에서 이 함수와 동기화 시험을 함께 고친다. 모델 없는 `--managed` 시작이나 `-`·숫자 없는 모델 이름 시작은 kit 능력 `afdesk/10`이 필요하며, 진행 중 run이 있는 구 kit에서는 종료 코드 `78`(`kit_upgrade_blocked`)로 거절된다.
3. **codex 거부.** 정규화한 `provider`가 `codex`이고, `model`이 있거나(빈 값·`default` 제외) `managed == true`이면 `af start`를 부르지 않고 HTTP 409 `managed_cost_unobserved`로 거부한다. 그래서 codex 관리 모드 워커는 이 경로로 뜨지 않는다. 코어의 codex 관리 모드 워커는 비용을 관측하지 않아(`usd: null`) 예산이 있는 프로젝트에서 공장의 새 시작을 멈추게 하기 때문이다(§7.7 "시작 보류 사유"). 모델 없이, `managed`도 켜지 않고 `codex`로 시작하는 요청(host 세션 워커)은 지금처럼 받는다.
4. **순서와 층.** 형식 검사(400) → §30.2 판정 → codex 거부(409) → `af start` 순이다. 형식 검사와 codex 거부는 §30.2의 정책 판정이 아니라 `af start` 입력 범위의 검사다. 정책 함수의 입력과 결과를 바꾸지 않는다. 소유자 허용 목록(§30.4 `model_not_allowed`)은 지금처럼 요청한 `provider`·`model`로 따로 판정한다(`policy_shadow.rs` `enforce_af_start_policy`). `resolvedId`로 바꾸는 것은 프로바이더가 그 `id`로 보고한 같은 모델을 쓰는 것이라 §30.4의 "대체 금지"에 닿지 않는다.
5. **목록 상태.** 조회가 진행 중이거나 실패해도 서버는 마지막 정상 목록을 그대로 둔다. 클라이언트는 손으로 쓴 대체 목록을 쓰지 않는다. 받은 목록이 비면 `default`만 보이고 "모델 목록을 받지 못함" 상태를 보인다. 스냅숏에 조회 상태 필드가 없으면 1단계에서 더하고 이 항목을 고친다.
6. **관리 모드 표시.** 모델을 고르면 `managed`가 켜지고, 워커는 host 세션이 아니라 제어기가 띄운다. 클라이언트는 모델을 고른 동안 이 사실을 화면에 보인다(ADR-0035 §5.2).
7. **비용.** 관리 모드 claude 워커의 비용은 CLI 보고값이고, 보고가 없으면 `null`이다. 화면은 `null`을 0으로 보이지 않는다.

---

### 30.8 제공자 계약 (`P23`–`P25`, `#887`)

- **적용 범위.** 순서 2a는 경유 프로바이더를 지정한 실행 지점(설치형 런타임과 등록부의 로컬·외부 제공자)에 적용한다. 직접 API 런타임은 순서 3–5가 맡는다. `af start`는 Desk가 `--provider`를 넘겨도 이 개정에서 순서 2a를 적용하지 않는다(코딩 run 안의 권한은 §4). 등록부에 없는 id는 이 표 앞에서 기존 `unknown_provider`로 거절한다. 봇 하위 에이전트 하네스 `cursor`처럼 등록부에 없지만 봇 경로가 받아 주는 id는 순서 2a의 (1)·(2)·(4)를 적용하지 않고 기존 판정을 유지한다((3)은 적용한다). 등록부 등록은 후속 개정이 정한다.
- **네 조건.** 첫 거부에서 멈춘다. (1) 요청 계정이 다른 프로바이더의 계정이면 `credential_forwarding_forbidden`. 세션 시작의 계정 해석은 요청에 명시한 다른 프로바이더 계정을 같은 프로바이더 계정으로 바꾸지 않고 그대로 넘겨 이 조건으로 거부한다(없는 계정·옛 별칭의 기존 대체는 그대로다). 대화 턴이 `modelSelection`으로 프로바이더를 바꾸고 계정을 주지 않으면 이전 계정을 넘기지 않으며, 같은 프로바이더 유지 표시가 있을 때만 이전 계정을 쓴다. §26.7·§30.4(`#1982`)에 따라 구독 자동 예비 계정 순환은 폐기되었으므로, 수동 선택을 포함한 요청 계정이 순서 2a에 걸리면 다른 후보로 넘기지 않고 프로바이더 프로세스 0개로 즉시 거절한다. 계정 행이 없으면 계정 없음과 같고, 계정을 읽다 저장소 오류가 나면 다른 프로바이더 계정으로 보고 거부한다. `modelSelection`이 고른 (계정, 모델)이 그 계정의 모델 목록에 없으면 이 표 앞에서 `model_unavailable`로 거절한다(부작용 0). (2) 경유 프로바이더의 등록부 계약이 제공자 신호로 완료를 올리는 것을 허용하면 `completion_spoofing_forbidden`. 완료 판정은 `run.done`뿐이다. (3) 요청한 부모 소유자가 실제 부모 소유자와 다르면 `permission_escalation_denied`. Desk는 소유자 한 명이므로 부모 소유자는 부모 세션으로 판정한다. 대화 턴 요청 본문의 `parentSessionId`가 대상 세션의 저장된 부모와 다르면(부모가 없는 세션 포함) 이 조건이 성립한다. 큐에 넣은 메시지는 `input` 안의 `parentSessionId`로 같게 본다. 본문에 `parentSessionId`가 없으면 성립하지 않는다. (4) 등록부 계약의 불변식이 깨졌거나 그 실행 종류의 기능(대화 턴)을 지원하지 않으면 `provider_contract_unsupported`.
- **권한 승격은 거부가 아니다.** 부모 상한을 넘는 권한 요청은 순서 2a에서 거부하지 않고 순서 8(§30.5)에서 부모 실행의 유효 권한 이하로 좁힌다(`P25`). `permission_escalation_denied`는 (3)의 다른 부모 소유자 위반에만 쓴다.
- **계약을 지키는 제공자.** 네 조건이 모두 성립하지 않으면 결과는 순서 2a가 없을 때와 같다(`P25`). 프로바이더·모델만 바꿔 같은 요청을 다시 보내면 허용·거부와 부작용 수는 각 제공자의 계약과 이 표만으로 정해진다.
- **부작용.** 거부는 프로바이더 프로세스 0개로 닫는다. 동기 요청의 거부는 턴 레코드를 만들기 전에 돌려준다. 이미 접수된 턴(큐 소진·재시도·재개)의 거부는 그 턴의 종결 사유에 같은 코드를 남기고 재시도 불가로 표시한다. 거부된 대화 턴은 예약된 한도 재시도를 취소하지 않는다.

### 30.9 서버가 꺼져 끊긴 일 이어 하기 (#3210, #4952)

서버가 꺼져 끊긴 일은 서버가 스스로 이어 한다. 사람이 일부러 멈춘 일은 이어 하지 않는다(2027-01-01 소유자 결정). 일반 대화, PM, PM이 맡긴 작업, 봇, 예약, 자동화와 네 제공자에 같은 규칙을 쓴다. 공통 규칙은 이 절에만 적는다. PM과 팀의 다른 점은 §54.7이다. 일반 대화, 자동화 대화, PM, PM이 맡긴 작업, 봇의 답과 루틴(⑧)의 자동 시작은 구현됐다(`#4952`). 팀(§54.7)은 구현 전이고, 그 전에는 스스로 이어 하지 않는다. 모델은 `pm_work_tasks_model`의 `RR1`~`RR10`과 `RF1`~`RF5`다.

- **① 기록.** 멈춤의 뜻을 적는 칸은 `turns.stop_reason`이다(§56).
  1. 사람이나 정책이 멈추면 이 칸을 먼저 저장하고 그다음 실행을 끊는다. 멈출 대상이 여럿이면 모두 한 트랜잭션에서 저장한다. 저장하지 못했으면 실행은 끊되 멈췄다고 답하지 않는다.
  2. 서버를 켤 때 `running`·`starting` 턴을 `interrupted`로 바꾼다. `turns.error`가 비었으면 `{"code":"server_restarted","message":…}`를 저장한다. 이미 값이 있는 `stop_reason`은 덮어쓰지 않는다(`server-rs/crates/af-desk-db/src/write_sessions.rs:2496`). 턴이 정상으로 끝나면 이 칸을 비운다.
  3. 사용자 중단과 한도 정지에는 `server_restarted`를 붙이지 않는다. 옛 기록은 소급하지 않는다.
- **② 목록.** `GET /api/sessions/resumable`은 기존 보관·역할·프로젝트 조건에 더해, 실행 중 턴이 없고 `queued`가 아닌 최근 턴이 `server_restarted`인 대화를 한 번 싣는다. 이때 `status`와 `reason`은 `interrupted`다. 이어 하기 접수, 새 턴 시작, 보관이면 빠진다. 시작하지 않고 지운 대기 말은 최근 턴으로 치지 않는다.
- **③ 예약과 시작.** 예약은 `session_restart_continues`에 대화마다 한 행이다(§20.2).
  1. **예약.** ①의 2와 같은 트랜잭션에서, 이번에 켤 때 끊긴 턴에만 `pending`을 남긴다. 예약이 없는 턴은 스스로 시작하지 않는다. 그래서 기능을 켜기 전의 옛 기록은 시작하지 않는다.
  2. **닫기.** 아래 표의 까닭이 있으면 예약을 `closed`로 닫고 시작하지 않는다. 프로젝트 멈춤, 보관, 비상 정지는 그것을 저장하는 트랜잭션에서 바로 닫는다. 켤 때 이미 멈춘 프로젝트의 예약은 처음부터 `closed`로 남긴다. 까닭이 나중에 풀려도 다시 열지 않는다. 사람이 `이어 하기`를 눌러야 한다.
  3. **프로세스.** 이전 프로세스가 0개인지 확인한다(`session_cli_processes`). 자동 시작, PM 깨우기, 줄 선 말, 사람의 시작이 같은 검사를 쓴다(`server-rs/crates/af-desk-server/src/session_cli_process.rs:620`, `try_refresh_unverified_for_session`). 확인하기 전에는 예약을 `pending`으로 두고, 세션 응답에 선택 필드 `stopping: true`를 싣는다. 다시 켠 뒤에도 같다. 사람은 `POST /api/sessions/:id/interrupt`를 다시 보내 다시 멈추거나, 본문에 `checkOnly: true`를 넣어 신호 없이 다시 확인한다.
     - **답하는 때(`#4989`).** `interrupt`와 `stop`은 CLI와 그 목록(§54.7)이 끝났는지 확인한 뒤 답한다. 기다리는 시간에는 상한이 있고, 넘으면 `stopping: true`로 답한다. 세션 잠금을 놓고 기다린다.
     - **세는 행.** `unverified_at`이 있는 행과, 턴이 이미 `interrupted`·`failed`·`completed`인데 남은 행이다. 도는 턴의 행은 세지 않는다.
     - **PID 안내.** `stopping: true`이면 세션 조회, `interrupt`, `checkOnly` 응답에 선택 필드 `leftProcesses`(`[{"pid","name"}]`)와 `howToEnd`(직접 끝내는 방법)를 함께 싣는다. `409 previous_cli_unverified`의 `message`에도 같은 안내가 있다. 안내는 `ps -p`로 같은 프로그램인지 본 뒤 `kill`, 그래도 남으면 `kill -9`, 다시 확인하기 순서다.
     - **`checkOnly`.** 프로세스를 읽고 목록과 행만 고친다. 신호는 보내지 않는다.
  4. **시작.** 한 트랜잭션에서 조건을 다시 보고, 예약을 `started`로 바꾸고, `starts`를 1 늘리고, 새 턴을 적는다. 이것이 "보내는 중"의 기록이다. CLI는 그 뒤에 띄운다. 띄우기 직전에 멈춤과 정지를 한 번 더 본다. 여기서 또 꺼지면 새로 적은 턴이 끊긴 턴이 된다. 그래서 끊긴 턴 하나는 한 번만 시작한다.
  5. **횟수.** 같은 일을 서버가 스스로 세 번 시작했는데 또 끊기면 `start_limit`으로 닫는다. 첫 시작부터 얼마가 지났는지는 보지 않는다. 실패한 시작도 센다. 닫힌 턴은 시간이 지나도 풀리지 않는다. 턴이 정상으로 끝난 뒤, 사람이 시작한 뒤, 한도 예약(§30.1)으로 새 `turn_id`가 생긴 뒤에만 0부터 센다.
  6. **속도.** 한 번에 하나씩 5초 간격으로 시작한다. 자리가 없으면 예약을 `pending`으로 두고 기다린다.

  | `reason` | 때 | `이어 하기` 단추 |
  |---|---|---|
  | `stopped` | 예약이 생긴 뒤 멈춤, 비상 정지, 프로젝트 멈춤, 보관 | 정지나 보관을 푼 뒤 |
  | `waiting_for_person` | 도구 승인, 답, 비밀 값을 기다리던 중에 꺼짐. 켤 때 ①의 2와 함께 적는다 | 있음 |
  | `start_limit` | 위 5 | 있음 |
  | `budget` | 되찾은 사용량이 상한의 100% 이상(§54.10) | 있음 |
  | `device_removed` | 말을 보낸 기기의 연결이 풀림 | 있음 |
  | `account_changed` | 제공자나 계정이 바뀜 | 있음 |
  | `setting_off` | 설정이 꺼진 동안 끊겼거나, 기다리는 동안 설정을 끔 | 있음 |
  | `external_effect` | 봇이나 루틴이 밖으로 보내는 일을 시작했거나 결과를 모름(⑧ 3) | 없음. 보낸 결과를 확인한 뒤 새로 시킨다 |
  | `policy_denied`, `unavailable` | ⑤에서 거절됨, 폴더나 첨부를 열 수 없음 | 있음 |
  | `replaced` | 새 말이 먼저 시작함 | 없음 |

  - **겹침.** 줄 선 말이 있으면 그 말이 먼저이고 예약은 `replaced`로 닫는다. 말은 원문 그대로 보낸다. 팀이 있었으면 §54.7 3의 안내만 앞에 따로 붙인다. 한도 예약(§30.1)은 `failed` 턴에만 있고 끊긴 턴을 한도 예약으로 되살리지 않는다. 자동이든 사람이든 이어 하기를 접수하면 같은 트랜잭션에서 그 대화의 옛 한도 실행·알림 예약을 정리한다. 완료 검사(§51.3)는 기동 복구가 연쇄를 먼저 닫고, 이어 하기는 다시 열지 않는다.
  - **보이기.** 자동으로 이어 한 턴, 잇지 않은 까닭, 확인을 기다리는 중을 대화에 한 줄씩 남긴다. 코드는 `continued_after_restart`, `not_continued_after_restart`(`data.reason`), `waiting_to_continue_after_restart`다.
- **④ 글.** 대기 말이 없으면 이어 하기는 아래 글을 보낸다. 첨부는 지금처럼 보낸다. 서버가 스스로 시작한 턴은 사용자의 말이나 승인이 아니라는 문장을 앞에 붙인다.

  ```text
  The server stopped before the previous turn finished. Some of the work may already be done. Check the files and current state first, then continue without repeating completed work.

  Last request:
  <마지막 사용자 글>
  ```

  마지막 사용자 글은 그 대화가 마지막으로 접수한 글이다(사람, PM이 넘긴 말, 자동화 모두). 취소된 글, 서버가 꺼질 때 기다리다가 시작하지 않고 버려진 말, 한도 재시도 안내는 건너뛴다. 그런 글이 없으면 `Last request:`를 뺀다.
- **⑤ 권한.** 보낸 사람 확인 → 권한 좁히기 → 정책 재판정을 그대로 쓴다. 마지막 접수 글을 건너뛰고 앞 글을 쓰면 두 보낸 사람의 권한 중 좁은 쪽을 쓴다. 이어 한 턴은 끊긴 턴의 권한을 넘지 않는다. 끊긴 턴에서 받은 도구 승인은 만료이고 다시 쓰지 않는다. 이어 한 턴에서 새로 받은 승인은 쓴다.
- **⑥ 끄기.** 설정은 `sessions.continueAfterRestart`이고 기본은 켜짐이다(§50.1). 끄면 기다리던 예약을 모두 닫는다. `AFDESK_B_OFF=1`이면 자동 시작과 ②·④를 끈다. ①은 남는다.
- **⑦ 떼기.** 모든 CLI가 첫 턴 중 끊겨도 한 일을 스스로 알려 주면 ④를 지운다(실측은 소유자 승인 필요).
- **⑧ 봇, 예약, 자동화.** 대화 턴으로 도는 것은 위와 같다. 대화 턴이 없는 봇의 답과 루틴은 기동 복구가 실행을 닫는 트랜잭션에서 `bot_restart_continues`에 예약을 남기고, 루틴은 같은 요청의 새 `bot_runs` 행을 `QUEUED`로 접수해 끊긴 실행의 ID를 `resumed_from`에 적는다(§20.2). 봇 답은 공유 복구 줄이 조건과 프로세스를 확인한 뒤 새 답 행에 `resumed_from`을 적어 시작한다. 끊긴 실행 하나에 한 번이다. 닫는 까닭, 횟수, 속도, 설정은 ③과 같다. 출처와 무인 상한은 끊긴 실행의 것이다. 지나간 예약 시각을 새로 발화하지 않는다. 루틴은 `bot_runs` 쪽에서만 접수하고 루틴의 답은 따로 접수하지 않는다. 그 답이 이미 `done`이면 실행도 `DONE`으로 닫고, 기동 복구 전에 이미 `failed`였으면 `FAILED`로 닫는다(둘 다 잇지 않고 끊겼다는 알림도 보내지 않는다).
  1. **멈춤을 먼저 적는다.** 신호를 보내기 전에 한 트랜잭션에서 그 대화의 열린 답을 `bot_chat_messages.phase = 'failed'`, `reason_code = 'turn_cancelled'`로 닫는다. 답에는 `bot_runs` 행이 없을 수 있어서다(§20.2). 루틴이면 `bot_runs.state = 'CANCELLED'`도 함께 적는다. 비상 정지는 실행을 이미 먼저 닫으므로(`server-rs/crates/af-desk-db-bots/src/write_bots.rs:3142`) 열린 답과 대기 예약도 그 트랜잭션에서 닫는다. 기동 복구는 닫힌 답과 실행을 고르지 않는다. 그래서 멈춘 것은 잇지 않는다. 이어진 `workflow_runs.status`가 `CANCELLED`인 루틴도 잇지 않는다.
  2. **프로세스.** 봇과 루틴의 CLI도 띄울 때마다 `session_cli_processes`에 적는다. `session_id`에는 봇 대화 ID, `turn_id`에는 답 메시지 ID로 시작하는 그 CLI의 턴 ID를 넣는다. 적지 못하면 §20.2처럼 정리하고 실패로 닫는다. 새 실행은 끊긴 답의 ID로 시작하는 행의 프로세스가 0개인지 확인한 뒤 시작한다(③ 3). 그 전에는 접수된 채로 기다린다.
  3. **밖으로 보낸 일.** 끊긴 실행이 아래 중 하나면 새로 접수하지 않고 `external_effect`로 닫는다. 답의 `reason_code`에 적어 사람에게 보이고, 루틴은 `bot_runs.state = 'NEEDS_YOU'`로 둔다(§26.4의 복원과 같다).
     - `bot_run_steps.side_effect = 1`인 일의 시도가 `bot_tool_intents`에 있다. 성공했어도 같다. 실행 ID 없이 적는 시도도 있어 `turn_key`가 답 ID인 것도 본다.
     - 그 답의 직접 API 호출이 하나라도 있고 `RELEASED`(보내지 않음)가 아니다(§26.6). `SETTLED`여도 답을 저장하기 전에 꺼졌으면 다시 보내지 않는다.
     - 변경형 외부 MCP(`mutating_requires_approval`)를 붙여 띄웠다. CLI가 바로 부른 도구는 답이 끝날 때만 저장되어 꺼지면 기록이 없다. 그래서 띄우기 전에 붙인 사실을 그 답의 `tool_events_json`에 적고, 이후 `update_bot_chat_message_on_conn`이 다른 도구 이벤트로 덮어써도 이 표시를 보존한다.

## 31. 프로바이더 깨진 설치와 남은 shim 진단 (`GET /api/setup/status`, #727)

이 절은 첫 실행 점검(`GET /api/setup/status`)이 프로바이더 CLI의 **깨진 설치**를 `미설치`와 가르는 규칙이다. 깨진 설치는 `PATH`에 프로바이더 이름의 파일이 있지만 어느 사본도 실행되지 않는 상태다. 흔한 원인은 패키지를 지운 뒤 남은 shim(설치 관리자가 만든 실행 대리 파일)이다. 이 절은 `claude`, `codex`, `agy` 세 프로바이더에 같게 적용한다(#667 균일 프로바이더 원칙). 웹 계약의 `ProviderStatus.broken`과 `ProviderIssue.code` `broken_install`(`app/packages/contracts/src/provider.ts`)은 Rust 서버가 내보내지 않으며 이 절의 범위 밖이다.

1. **함수 하나.** `setup_status.rs`의 함수 하나가 실행 가능 사본과 깨진 사본을 함께 판정한다. `find_executable`은 이 함수의 실행 가능 사본만 돌려주는 얇은 감싸개가 된다. 그래서 점검(`providers/{claude,codex,agy}.rs`)과 실행 경로(`routes_batch2/providers_secrets.rs`, `routes_batch2/smalls.rs`, `routes_batch2/smalls_history.rs`, `features/read_api/system_fs.rs`, `providers/agy.rs` 사용량 조회)가 같은 사본을 고른다. 세션·모델 조회가 쓰는 `providers/drivers.rs`의 해석기(`resolve_binary_for_name`, `resolve_in_exclusive_dir`, 그 안의 `is_executable_file`)도 같은 판정 함수를 지난다. 그래서 Windows에서 대상 없는 sh shim을 점검은 건너뛰고 세션은 고르는 어긋남이 생기지 않는다. `gh`·`git`·`node`·`npm` 찾기도 같은 함수를 지나지만 `broken`을 싣지 않는다.
2. **탐색 순서.** `SetupProbeEnv::effective_search_path()`의 디렉터리를 앞에서부터 본다. 빈 항목은 건너뛴다. 같은 디렉터리가 두 번 나오면 처음 것만 본다. 같음의 기준은 `Path` 구성 요소 비교이고, Windows는 ASCII 대소문자를 무시한다. `canonicalize`는 하지 않는다. 디렉터리마다 3번의 후보를 표의 순서대로 판정한다. **처음 만난 실행 가능 사본에서 멈춘다.** 그 경로가 `executablePath`다.
3. **후보와 판정.** `<bin>`은 `ProviderDescriptor::binary_name`이다. 판정은 파일을 읽기만 하고 실행하지 않는다.

   | 플랫폼 | 후보(디렉터리 안 순서) | 실행 가능 사본 | 깨진 사본 `code` |
   |---|---|---|---|
   | Unix | `<bin>` | 링크를 따라간 대상이 일반 파일이고 실행 비트(`mode & 0o111 != 0`)가 있다(지금과 같다) | `dangling_link`: `symlink_metadata`는 성공하고, 링크를 따라간 `metadata`가 `ErrorKind::NotFound` 또는 링크 고리(`ELOOP`)로 실패한다. `not_executable`: 링크를 따라간 대상이 일반 파일이지만 실행 비트가 없다 |
   | Windows | `<bin>`, `<bin>.cmd`, `<bin>.ps1` | `<bin>`만 후보다. 일반 파일이면 실행 가능 사본이다(지금과 같다). 단, 4번으로 뽑은 대상이 없으면 깨진 사본이다 | `shim_target_missing`: `<bin>`(sh shim), `<bin>.cmd`, `<bin>.ps1`에서 4번으로 뽑은 대상 파일이 없다 |

   - 위 두 `metadata` 오류 밖의 오류(권한, `ENOTDIR`, 입출력)는 깨졌다고 보고하지 않고 지금처럼 후보를 건너뛴다. 후보가 없거나 디렉터리이면 아무것도 보고하지 않는다.
   - **Windows의 `.cmd`·`.ps1`은 진단 전용이다.** 실행 가능 사본으로 고르지 않는다. 대상이 있으면 아무것도 보고하지 않는다. 그래서 실행 사본 선택은 지금과 같다. 달라지는 경우는 하나다: Windows의 확장자 없는 `<bin>`이 대상 없는 sh shim이면 지금은 고르고 실행에서 실패하지만, 이제는 깨진 사본으로 보고 고르지 않는다. Windows에서 `.exe`·`.cmd`를 실행 사본으로 찾는 것은 이 절의 범위 밖이다.
   - Windows 실기기 실행은 `[미확인]`이다. Windows 규칙은 가짜 디렉터리 픽스처(합성한 shim 파일)의 단위 시험으로 확인한다. 판정 함수는 후보 이름 집합과 판정 규칙(Unix·Windows)을 인자로 받아 Unix에서도 Windows 규칙을 시험할 수 있게 둔다.
4. **shim 대상 뽑기.** 파일 앞 64 KiB만 읽고 `String::from_utf8_lossy`로 읽는다. 읽지 못하면 대상을 뽑지 못한 것이다. 큰따옴표는 **한 줄 안에서** 짝짓는다. 따옴표 안의 토큰 중 아래 접두사(ASCII 대소문자 무시)로 시작하는 **파일의 마지막 토큰**이 대상이다. 접두사를 shim이 있는 디렉터리로 바꾸고, 나머지의 `/`와 `\`를 `std::path::MAIN_SEPARATOR`로 바꾼다. 이 경로로 존재를 확인하고 같은 문자열을 `target`에 싣는다. 경로는 정규화하지 않는다.
   - `<bin>.cmd`: `%dp0%\` 또는 `%~dp0\`. 예: `"%dp0%\node.exe"  "%dp0%\node_modules\@anthropic-ai\claude-code\cli.js" %*`의 대상은 `<dir>\node_modules\@anthropic-ai\claude-code\cli.js`다.
   - `<bin>.ps1`과 Windows의 `<bin>`(sh shim): `$basedir/` 또는 `$basedir\`.
   - 맞는 토큰이 없으면 대상을 뽑지 못한 것이다. 그때 Windows `<bin>`은 지금처럼 실행 가능 사본이고, `.cmd`·`.ps1`은 아무것도 보고하지 않는다. **모르는 형식을 깨졌다고 보고하지 않는다.**
5. **응답 필드.** `SetupCheck`에 `broken`을 더한다. 값은 2번에서 실행 가능 사본보다 앞에 만난 깨진 사본의 배열이다(탐색 순서, `path` 문자열 중복 없음, 최대 8개). 비면 필드를 싣지 않는다. 그래서 깨진 사본이 없는 응답의 바이트는 지금과 같다. 항목은 `{"path","code","reason","target"?}`이다.
   - `path`: 찾은 후보 경로(`디렉터리.join(이름)`, 링크를 해소하지 않음).
   - `code`: 지금의 닫힌 집합 `dangling_link` | `not_executable` | `shim_target_missing`. 클라이언트와 시험은 이 값으로 가른다. 값을 늘리는 것은 이 절의 개정이다.
   - `reason`: `code`마다 고정 문구다. `dangling_link` → `없는 파일을 가리킵니다`, `not_executable` → `실행 권한이 없습니다`, `shim_target_missing` → `없는 패키지 파일을 가리킵니다`.
   - `target`: `dangling_link`는 `read_link` 값(상대 경로면 링크의 디렉터리에 붙인 경로, 정규화하지 않음), `shim_target_missing`은 4번의 대상이다. `not_executable`에는 싣지 않는다.
6. **상태 의미.**

   | 경우 | `installed` | `state` | `executablePath` | `broken` | CLI 실행 |
   |---|---|---|---|---|---|
   | 실행 가능 사본이 있다 | `true` | 지금 규칙 그대로 | 그 사본 | 앞에 만난 깨진 사본(참고용, 비면 생략) | 지금처럼 `--version`과 로그인 확인 |
   | 실행 가능 사본이 없고 깨진 사본이 있다(**깨진 설치**) | `false` | `error` | `null` | 1개 이상 | **하지 않는다** |
   | 깨진 사본도 없다(**미설치**) | `false` | `missing` | `null` | 생략 | 하지 않는다 |

   - 깨진 설치에서 `version`, `loggedIn`, `authMethod`, `account`, `loginExpiresAt`은 `null`이고 `detail`은 싣지 않는다. 그래서 화면에 로그인 오류가 나오지 않는다.
   - 깨진 설치의 `message`는 `` {label}가 설치되어 있지만 깨졌습니다: `<broken[0].path>` <broken[0].reason>. 다시 설치하거나 남은 shim을 지우세요 ``다.
   - 깨진 설치의 `fix`는 미설치와 같은 `{"kind":"install","command":<descriptor install.command>,"url":<install.docs_url>}`다. 로그인 명령을 싣지 않는다. 화면은 설치 버튼을 보이고 로그인 버튼을 보이지 않는다.
   - **서버는 shim을 지우거나 고치지 않는다.** 지우는 것은 사람이 `broken[].path`를 보고 한다. 다시 설치하면 설치 관리자가 shim을 덮어쓴다.
   - `ready`(`is_setup_ready`)는 바꾸지 않는다. 깨진 설치는 `installed: false`라 준비되지 않은 것으로 센다.
   - 경고: `build_warnings`는 직전 응답에서 `ok`였던 프로바이더가 `error`(깨진 설치)가 되면 `missing`이 된 때와 같게 경고를 싣는다.
7. **층과 범위.** 이 진단은 읽기 전용 표시다. 원장, 중단, 게이트, 실행 정책(`effective_policy`, §30), 공장 루프(§7.7)의 입력과 결과를 바꾸지 않는다. 그래서 `design/model`의 모델은 바뀌지 않는다. 캐시와 무효화(`SetupStatusCache`, `stale_providers`)도 지금 그대로다.
8. **클라이언트.** 웹(`app/packages/contracts` `BrokenExecutable`)과 Mac(`desk-protocol` `BrokenExecutable`)은 이미 `path`, `reason`, `target`을 읽는다. `code`를 더해 읽되 **모르는 값과 빠진 값으로 응답 전체의 해석이 실패하면 안 된다.** 웹은 `code`를 선택 필드로 두고 모르는 값을 `unknown`으로 받는다(`.catch`). Mac은 `Option`과 `#[serde(other)] Unknown`으로 받는다. 깨진 설치(`installed == false`이고 `broken`이 비지 않음)를 `미설치`와 다르게 보이고, 상세 영역에 `broken[]`의 `path`, `reason`, `target`을 모두 보인다.
9. **수락 시험.** 서버(Step 2): 가짜 bin 디렉터리 픽스처로 세 프로바이더 각각 Unix `dangling_link`·`not_executable`·링크 고리, Windows 규칙의 `.cmd`+`.ps1`·sh shim `shim_target_missing`, 모르는 형식(깨졌다고 보고하지 않음), 권한 오류(보고하지 않음), 중복 디렉터리, 깨진 사본 뒤 실행 가능 사본(참고용 `broken`)을 시험한다. 깨진 설치에서 CLI를 실행하지 않는 것도 본다. 웹(Step 3): 원형 `79690cef4`의 `app/apps/web/e2e/setup-broken.spec.ts` 여정을 실제 `af-desk-server`로 되살린다. 개발 기기의 진짜 CLI가 끼지 않게 `AFDESK_ISOLATED_BIN_DIR`(`providers/drivers.rs`, `SetupProbeEnv::for_isolated_path`)로 탐색 경로를 가짜 bin 디렉터리 하나로 고정한다. 문구는 이 절의 한국어 고정 문구로 바꾼다. 끄면 실패: 판정 함수를 지금의 `find_executable`로 되돌리면 깨진 설치가 `missing`·`broken` 없음으로 나와 시험이 실패한다.

### 31.1 Mac 초기 설정 저장 실패 복구 (#2208)

- `GET /api/setup/status?recovery=1`은 인증된 로컬 설치본 소유자만 `setupRecoveryScope`를 받을 수 있다. 일반 조회와 기존 응답은 그대로 둔다. 설정을 읽지 못했거나 안정적인 사용자를 식별할 수 없으면 이 필드를 생략한다. 모바일 권한이나 원격 세션 번호로 사용자를 추정하지 않는다.
- 공개 범위는 설치별 임의 식별자, 설치 DB 생성 시각, 소유자와 인증 주체를 구분하는 64자리 소문자 16진수다. 인증에 쓸 수 없다. 서버가 진단 캐시 밖에서 응답마다 추가한다. 인증값과 계정 정보는 이 값에 사용하지 않는다.
- `POST /api/setup/complete`는 기존 빈 객체를 계속 받는다. 선택 필드 `setupRecoveryScope`가 현재 인증 범위와 다르면 저장하지 않고 `409 setup_scope_changed`를 보낸다. 같은 범위를 명시한 저장이 실패하면 `500`과 `error.code` 값 `setup_save_failed`, `error.setupRecoveryScope`를 반환한다. 통신 오류와 작업 중단은 저장 거절을 뜻하지 않는다.
- Mac은 앱 전용 폴더에서 같은 범위의 최신 요청 순서와 상태만 관리한다. 시작하기 요청의 확정된 저장 거절만 다음 미완료 조회에서 첫 안내로 복구한다. 건너뛰기, 성공, 완료 확인은 이전 거절을 무효화한다. 자동 재저장이나 권한 변경은 하지 않는다.

---

## 32. 프로바이더 CLI 새 판 알림, 수동 갱신과 소유자 선택형 자동 업데이트 (#667 P6, #684, #1982)

이 절은 Desk가 이미 설치된 프로바이더 CLI(`claude`, `codex`, `agy` 및 능력 표로 등록된 공식 CLI)의 새 판을 확인·알리고, **수동 갱신**과 **소유자가 CLI별로 명시적으로 켠 선택형(opt-in) 유휴 자동 업데이트**를 안전하게 집행하는 규칙이다. **§23의 제품 자체 갱신 원칙("갱신은 사람이 시작한다. 자동으로 내려받아 바꾸지 않는다")은 `af` 기계 층·저장소 kit·Desk 앱/서버에 그대로 유지한다.** 이 절의 선택형 자동 업데이트 예외는 이미 설치된 공급자 CLI에만 적용한다. 모든 공급자 CLI는 같은 순수 판정 함수와 같은 안전 규칙을 따르며, 제공자·설치 방식별 차이만 §32.4 제공자 능력 표에 둔다(#667 균일 프로바이더 원칙, `#1982`).

1. **소유자 결정 및 이력 보존 (`#684` · `#725` · `#1982`).**
   - `#684`·`#725`(D5①=A, #713 판 `D5 #684=A(알림만)`)에서 확정한 "기본 자동 갱신 없음, 수동 갱신 유지, §23 제품 자체 갱신 보존" 결정은 변경 이력으로 그대로 보존한다.
   - `#1981`·`#1982` 소유자 결정으로 §23은 바꾸지 않고 이 절에 **공급자 CLI 전용 선택형 자동 업데이트 예외**를 더한다: 기본값은 모든 CLI에서 꺼짐(`false`)이며, 소유자가 CLI별로 명시적으로 켠 경우에만 공식 안정판 배포 후 24시간이 지나고 유휴 상태일 때 안전하게 설치한다.
2. **하지 않는 것 (불변 금지).**
   - 소유자의 명시적 동의 없이 자동 갱신을 실행하지 않는다. 신규 설치, 이전 설정, 구형 클라이언트, 손상·잘못된 설정은 모두 꺼짐(`false`)이다.
   - 수동 갱신 요청(`POST /api/providers/:id/update`)을 자동 대기열에 넣지 않는다. 수동 요청은 기존 안전 검사를 거쳐 즉시 실행하거나 거절한다.
   - 설치되지 않은 CLI를 새로 설치하지 않는다. 설치 안내(`ProviderDescriptor.setup.install`, §31.6의 `fix`)는 지금 그대로다.
   - API 전용 모델, 직접 API 런타임(§26.6), 로컬 모델에는 로컬 CLI 설치·갱신을 시도하지 않는다.
   - Desk는 패키지 관리자(`npm`, `brew` 등)나 설치 스크립트를 직접 부르지 않고 §32.4의 공식 `update_argv`만 일반 권한으로 실행한다. 임의 URL, 임의 셸, 사설 토큰 조회, 관리자 권한 상승(`sudo`), 원격 임의 명령 실행을 금지한다.
   - `af install`, `af tools resolve`를 자동으로 부르지 않는다. `tools.lock.json`(§14)을 고치지 않는다.
   - 계정 수만큼 설치 작업을 만들거나 중복 버전 조회를 하지 않는다. 버전 조회·자동 업데이트 동의·잠금·실행은 **호스트에서 §31.1·§31.2 판정 함수가 선택한 해당 프로바이더의 활성 실행 파일(`executablePath` 1개) 단위**로 1건만 관리한다(`PATH`에 같은 이름의 실행 파일이 여러 개 있어도 §31.2 탐색 순서상 첫 실행 가능 사본 1개만 관리하며, 갱신 전후 실행 경로가 바뀌면 `binary_path_changed`로 판정하고 자동 실행 직전 경로 동일성을 재확인한다).
3. **단일 순수 판정 함수 (수동 요청 · 소유자 선택형 자동 업데이트 공통).** 입출력에 I/O가 없는 순수 함수 하나가 수동 요청(`trigger = "manual"`)과 자동 스케줄(`trigger = "auto"`)의 실행 여부를 판정한다.
   - **공통 입력:** §32.4 제공자 능력 표 행, 요청 종류(`manual` | `auto`), 호스트 모드(`HostMode`: `Normal` 외 `BootHold`·`Quarantine`·`Adopting` 전부 차단), `desk_flags.estop`, `settings.providers.disabled`, 설치 여부(§31.1 `executablePath` 존재, §31.6 깨진 설치는 미설치), 설치 방식 지원 여부, 그 설치 대상의 갱신 진행 여부, 끝나지 않은 `af` run 수(§20.1 투영; `tools_lock_missing`이면 0, 투영 읽기 실패 시 수 불명 = 활성으로 간주), 같은 실행 파일을 공유하는 모든 계정의 실행 중 Desk 턴 수(§30.1 실행 지점 중 `af start` 제외), 같은 실행 파일을 공유하는 계정의 미결 사람 승인 대기·공식 CLI 인증 진행·상태 불명 여부.
   - **자동 업데이트 추가 입력 (`trigger = "auto"`):** 기능 표지 `providers.cli_auto_update`(§28) 가용 여부, 소유자 동의(`settings.providers.cliAutoUpdate.<provider>.enabled`, 기본 `false`), 제공자 능력 표의 `optInAutoUpdate` 지원 여부, 공식 최신 안정판 메타(`latestVersion`, `isStable`, `compatible`, `publishedAt`), 현재 시각과 시계 건전성(단조 시계·직전 관측 대비 역행 없음), 동일 대상 버전의 직전 오류 분류(`transient` | `permanent` | `uncertain` | `none`)와 재시도 실행 횟수(`retryCount`: 최초 자동 시도가 실패할 때는 `0`을 유지하고 24시간 뒤 유일한 자동 재시도를 실제로 시작할 때 `1`로 증가)·`lastTransientFailureAt`, 설치 후 회귀 자동 일시 중지(`autoPausedReason`).
   - `HostMode != Normal`(`BootHold`·`Quarantine`·`Adopting`, 기존 호환 결과 이름 `skip_boot_hold`·HTTP `409 host_boot_hold` 유지), `desk_flags.estop`, `settings.providers.disabled`는 §30.2 판정 순서 1·2가 읽는 값과 같은 값이다. 정지와 끄기의 뜻은 §30.3, §30.4 그대로다.
   - **출력(닫힌 집합, 판정 순서대로):**

     | 판정 순서 | 적용 대상 | 조건 | 결과 | HTTP (수동) / 자동 처리 |
     |---|---|---|---|---|
     | 1 | 자동 | 기능 표지 `providers.cli_auto_update` 비활성 또는 소유자 동의 꺼짐(`enabled != true`) 또는 `optInAutoUpdate == false` | `skip_auto_disabled` | (자동 실행 0회) |
     | 2 | 공통 | 비정상 호스트 모드(`HostMode != Normal`: `BootHold`·`Quarantine`·`Adopting`) | `skip_boot_hold` | 409 `host_boot_hold` / 자동 보류(실패 미누적) |
     | 3 | 공통 | 전체 정지 활성(`desk_flags.estop = 1`) | `skip_estop_active` | 403 `estop_active` / 자동 보류(실패 미누적) |
     | 4 | 공통 | 그 프로바이더 꺼짐(`settings.providers.disabled`) | `skip_provider_disabled` | 409 `provider_disabled` / 자동 보류(실패 미누적) |
     | 5 | 공통 | 미설치 또는 §31 깨진 설치(`installed == false`) | `skip_not_installed` | 409 `provider_not_installed` / 자동 보류(실패 미누적) |
     | 6 | 공통 | 지원하지 않는 설치 방식 또는 공식 갱신 수단 없음 | `skip_unsupported_install_method` | 409 `provider_update_unsupported` / 자동 실행 0회 |
     | 7 | 자동 | 공식 안정판 미확인·출처 불명·비호환·미리보기 판·버전 비교 상향 아님(`target <= current` 또는 파싱 불가) | `skip_no_eligible_upgrade` | (자동 실행 0회) |
     | 8 | 자동 | 시스템 시계 불확실·역행 또는 `publishedAt` 부재·파싱 불가 | `skip_clock_or_publish_time_uncertain` | (자동 실행 0회) |
     | 9 | 자동 | 공식 배포 시각 기준 24시간 미만(`now - publishedAt < 86,400s`) | `defer_release_soak_pending` | 자동 보류(`nextEligibleAt = publishedAt + 86,400s`, 실패 미누적) |
     | 10 | 자동 | 설치 후 회귀 자동 일시 중지(`autoPausedReason != null`), 또는 같은 대상 버전의 `permanent`/`uncertain` 오류, 또는 같은 대상 버전의 자동 재시도 1회 소진(`retryCount >= 1`) | `skip_auto_paused_or_retry_exhausted` | (자동 실행 0회, 복구 안내) |
     | 11 | 자동 | 같은 대상 버전의 최초 `transient` 실패(`retryCount == 0`) 뒤 24시간 대기 중(`now - lastTransientFailureAt < 86,400s`) | `defer_retry_backoff` | 자동 보류(`nextEligibleAt = lastTransientFailureAt + 86,400s`) |
     | 12 | 공통 | 그 설치 대상의 갱신이 이미 진행 중 | `defer_update_in_progress` | 409 `provider_update_in_progress` / 자동 보류(실패 미누적) |
     | 13 | 공통 | 끝나지 않은 `af` run이 있거나 투영 수를 모름 | `defer_af_run_active` | 409 `provider_update_deferred`, `deferReason: "af_run_active"` / 자동 보류(실패 미누적) |
     | 14 | 공통 | 같은 실행 파일을 쓰는 계정 중 실행 중인 Desk 턴 존재 | `defer_provider_turn_running` | 409 `provider_update_deferred`, `deferReason: "provider_turn_running"` / 자동 보류(실패 미누적) |
     | 15 | 공통 | 같은 실행 파일을 쓰는 계정 중 미결 승인 대기·공식 CLI 인증 진행·상태 불명 | `defer_approval_or_auth_pending` | 409 `provider_update_deferred`, `deferReason: "approval_pending" \| "auth_in_progress" \| "state_unknown"` / 자동 보류(실패 미누적) |
     | 16 | 공통 | 위에 걸리지 않음 | `run { argv: update_argv }` | 202 (수동) / 유휴 자동 실행 1회 |

   - **거절 본문 및 클라이언트 enum 호환.** 거절은 `{"error":{"code","message"}}` 봉투다. `provider_update_deferred`만 봉투 안에 `deferReason`을 더 싣는다: `{"error":{"code":"provider_update_deferred","message":…,"deferReason":"af_run_active"|"provider_turn_running"|"approval_pending"|"auth_in_progress"|"state_unknown"}}`. 필드 이름 `reason`은 §28의 `capability_unavailable` 사유 칸과 겹치지 않게 쓰지 않는다. 기존 웹(`ProviderCliUpdateDeferReason`)·Mac 클라이언트가 닫힌 2값 enum만 파싱하므로, `#1984`/`#1990`에서 서버가 신규 `deferReason` 3종(`approval_pending`·`auth_in_progress`·`state_unknown`)을 내보내기 전에 클라이언트에 미지 값 폴백(`.catch("unknown")` / `#[serde(other)] Unknown`, §31.8과 동일 패턴)을 먼저 적용한다.
   - **보류·정지·끄기 (`P1`, `P3`).** 판정 순서 2·3·4 때문에 비정상 호스트 모드(`HostMode != Normal`), 전체 정지, 또는 그 프로바이더가 꺼진 동안 수동·자동 갱신 프로세스는 모두 0개다(`boot_hold.rs` 변경 차단 목록에 `POST /api/providers/:id/update`를 포함한다). 갱신 프로세스는 §30.1 실행 지점이 아니므로 `effective_policy`를 부르지 않으며, 범위 일시정지(`scope_paused`, `project_paused`)는 실행 종류별 범위라 갱신에 적용하지 않는다.
   - **수동 미룸과 자동 보류의 구분:**
     - **수동 요청의 미룸은 거절이다.** 조건이 풀려도 Desk는 수동 요청을 자동 대기열에 넣어 다시 실행하지 않는다. 사람이 다시 누른다.
     - **자동 업데이트의 보류는 실패 횟수에 넣지 않는다.** `defer_release_soak_pending`·`defer_af_run_active`·`defer_provider_turn_running`·`defer_approval_or_auth_pending`·비정상 호스트 모드·시작 전 `estop` 등은 `retryCount`를 올리지 않는다.
   - **설치 직전 배타 잠금 및 재검증 (`#1988`).** 설치 대상(`executablePath`)별 배타 잠금을 잡은 직후 버전·실행 경로 동일성·소유자 동의(`enabled == true`)·유휴 여부(턴 0·승인 대기 0·인증 진행 0·`af` run 0)를 다시 확인한다. 수동 요청·자동 예약·새 턴이 경합해도 설치는 최대 1회만 실행되며, 실행 중인 세션이나 다른 호스트의 작업은 종료하지 않는다.
   - **동의 철회 및 카운터·자동 일시 중지 해제 규칙 (`#1982`, `#1988`).**
     - 소유자가 `providers.cliAutoUpdate.<provider>.enabled`를 `false`로 끄면 대기 중인 24시간 출시 유예·유휴 대기·일시 오류 재시도 예약을 즉시 취소한다. 이미 실행 중인 설치 프로세스는 중간 강제 종료로 설치가 손상되지 않게(전체 정지 `estop`과 제한 시간 600초 제외) 정상 완료·진단 경로를 따르되 완료 후 추가 자동 실행·재시도는 `0`회다.
     - 더 높은 새 `targetVersion`이 발견되면 이전 버전의 `retryCount`·`lastFailureClass`·`nextRetryAt`을 초기화하고 새 버전의 `publishedAt` 기준 24시간 유예를 새로 적용한다(단, `autoPausedReason`은 새 버전 발견만으로 자동 해제하지 않는다).
     - `autoPausedReason`은 소유자가 ① 수동 갱신(`POST /api/providers/:id/update`)을 성공적으로 마치고 `postUpdateCheck.status == "passed"`를 확인하거나, ② 회귀 원인을 점검한 뒤 설정에서 해당 CLI의 자동 업데이트 동의를 명시적으로 껐다가 다시 켤 때(`false → true`, 이때 이전 `retryCount`·`nextRetryAt`도 함께 초기화) `null`로 해제한다.
   - 판정 순서 13(`defer_af_run_active`)의 근거: 코어의 관리형 실행은 워커를 띄우기 전에 핀의 sha256을 비교하고, 다르면 `"provider digest changed; reinstall when no run is active"`로 거절한다(chonamdoo/agentflow-core `5942482` `agentflow-core@5942482:crates/af-cli/src/managed.rs:1087-1095`). run 도중에 실행 파일이 바뀌면 그 run의 다음 관리형 워커가 이 거절에 걸린다.
   - 판정 순서 14(`defer_provider_turn_running`)·15(`defer_approval_or_auth_pending`)의 근거: 같은 실행 파일을 공유하는 모든 계정의 진행 중 턴·승인 대기·로그인 절차가 끝난 뒤에만 바이너리를 교체해 세션 단절과 승인 경합을 막는다.
4. **프로바이더 능력 데이터 표.** 프로바이더 능력 데이터(`providers/mod.rs` `ProviderDescriptor`)에 둔다. 서비스명 분기가 아니라 §26.7의 8개 불리언 능력 표(`latestVersionCheck`, `optInAutoUpdate` 포함, 기본 `false`)로 설치·조회 경로를 선택한다. 칸 값을 채우거나 바꾸는 것은 공식 근거와 실측을 거친 이 절의 개정이다.

   | 프로바이더 | 갱신 명령 `update_argv` | 세션 안 자동 갱신을 끄는 환경 변수 | 공식 최신 버전·배포 시각 조회 출처 | 선택형 자동 업데이트 지원(`optInAutoUpdate`) |
   |---|---|---|---|---|
   | `claude` | `["update"]`(`claude --help` 실측) | 비움. `DISABLE_AUTOUPDATER` 문자열이 실행 파일에 있으나 효과는 `[미확인]`이다 | 설치 방식별 공식 읽기 전용 출처(`#1984`, 2026-12-20 실측 `v2.1.353`·설치본 `2.1.353 (Claude Code)` 일치): Native·Homebrew → `https://api.github.com/repos/anthropics/claude-code/releases/latest`(`tag_name`·`published_at`), npm → `https://registry.npmjs.org/@anthropic-ai/claude-code/latest`(동일 버전 확인 시 GitHub `published_at` 병행 조회); 기타 설치 방식은 미지원 | `false` (`#1988`·`#1990` 검증 전 닫힘) |
   | `codex` | `["update"]`(openai/codex `external:codex-rs/tui/src/update_action.rs:10-22`) | 해당 없음. Desk가 쓰는 `codex exec`에는 갱신 코드가 없다 | 설치 방식별 공식 읽기 전용 출처(`#1984`, 2026-12-20 실측 `0.179.0`·`rust-v0.179.0`·설치본 `codex-cli 0.179.0` 일치): npm → `https://registry.npmjs.org/@openai/codex/latest`(동일 버전 확인 시 GitHub `published_at` 병행 조회), Native·Homebrew → `https://api.github.com/repos/openai/codex/releases/latest`(`tag_name`·`published_at`); 기타 설치 방식은 미지원 | `false` (`#1988`·`#1990` 검증 전 닫힘) |
   | `agy` | `["update"]`(소유자 확인, #667 D6) | `AGY_CLI_DISABLE_AUTO_UPDATE=true`(`server-rs/crates/af-desk-server/src/providers/agy.rs:335`) | 비움(`None`, `ADR-0028` T2로 Google 엔드포인트 직접 호출 금지; 비-Google 공식 읽기 전용 버전 피드 미확인 → `unavailable` fail-closed 유지) | `false` (`#1988`·`#1990` 검증 전 닫힘) |
   | 신규 CLI · API 전용 · 로컬 모델 | 능력 표가 공식 지원 명령을 선언한 CLI만 허용(API 전용·로컬 모델 없음) | 해당 CLI 확인값 | API 전용·로컬 모델 해당 없음 | API 전용·로컬 모델 항상 `false` |

   - **세션 안 자동 갱신.** Desk가 띄운 세션에서 CLI가 스스로 내려받아 바뀌는 것은 §32의 유휴·24시간 유예·동의 경계를 우회한다. 값이 확인된 CLI는 이 칸의 환경 변수로 세션 안 자체 갱신을 끄고, CLI 자체 자동 갱신이 있는 경우 중복 실행을 방지한다. 확인되지 않은 변수는 넣지 않는다.
   - **공식 최신 버전 조회 (읽기 전용, `#1984`).** 내려받거나 설치하지 않고 공식 출처에서 최신 안정판 버전과 배포 시각(`publishedAt`)만 읽는다. 출처가 비어 있거나 확인 실패·모호하면 `latestVersion: null`, `newVersionAvailable: null`, `checkStatus: "unavailable"`로 반환한다. **"확인 불가(`unavailable`)"·"최신(`up_to_date`)"·"새 버전 있음(`update_available`)"·"지원하지 않는 설치 방식(`unsupported_install_method`)"을 구분**한다. 같은 `(hostId, executablePath, channel)`의 중복 조회는 서버에서 1건으로 합치며 TTL과 실패 후 대기 시간을 적용한다. 상태 조회는 갱신 명령을 `0`회 실행하며 계정 인증값을 넣지 않는다. 한 계정의 로그인 실패를 CLI 버전 조회 실패와 섞지 않는다.
5. **API · 설정 · 권한.** 기능 표지 `providers.cli_update`(§28)가 `available`일 때 수동 갱신 UI를, `providers.cli_auto_update`(§28)가 `available`일 때 자동 업데이트 동의 UI를 노출한다. 별도 신규 HTTP 동사를 신설하지 않고 기존 경로와 설정 키를 확장한다.
   - `GET /api/providers/:id/update`: 기존 9개 필드(`provider`, `installed`, `currentVersion`, `latestVersion`, `newVersionAvailable`, `state`, `lastUpdate`, `afReinstallNeeded`, `afReinstallRoots`)를 그대로 유지하고, 구형 클라이언트가 안전하게 무시할 수 있는 선택 필드를 추가한다: `checkStatus` (`"up_to_date" | "update_available" | "unavailable" | "unsupported_install_method"`), `latestPublishedAt`, `checkedAt`, `installMethod`, `executablePath`, `autoUpdate` (`{enabled, effectiveEnabled, eligible, deferReason, nextEligibleAt, retryCount, maxRetries, autoPausedReason}`), `postUpdateCheck` (`{status: "passed" | "degraded" | "unverified", issues: string[]}` | `null`). `state`는 `idle` | `updating`이다. `currentVersion`은 §31.6의 `version`과 같은 값이고 `lastUpdate`는 §32.6의 기록(없으면 `null`), `afReinstallRoots`는 §32.7의 저장소 경로 목록이다.
   - `POST /api/providers/:id/update`: 수동 갱신 요청이다(자동 대기열 편입 금지). §32.3 함수를 `trigger = "manual"`로 부르고 `run`이면 갱신을 시작해 202와 `state: "updating"`을 돌려준다. 모르는 `:id`는 404 `not_found`다. `:id`는 정식 id로 정규화한다.
   - `PATCH /api/settings`의 `providers.cliAutoUpdate.<provider>.enabled`: 소유자 전용 불리언 설정(기본 `false`)이다. 해당 프로바이더의 활성 실행 파일(`executablePath` 1개)당 설정 하나이며 계정별로 중복 저장하지 않는다. 비불리언·모르는 프로바이더는 `400 invalid_settings_patch`, 비소유자는 `403 owner_required`로 거절한다. `providers.cli_auto_update` 표지가 `disabled`인 동안 소유자 쓰기는 구형 앱의 전체 설정 저장을 깨지 않도록 저장은 허용하되 **실효 자동 업데이트 상태를 항상 `false`(`autoUpdate.effectiveEnabled = false`, `eligible = false`, 자동 실행 `0`회)**로 고정한다.
   - **요청·응답 예시:**
     - 동의 켜기: `PATCH /api/settings` 본문 `{"providers":{"cliAutoUpdate":{"codex":{"enabled":true}}}}` → `200` (소유자; 모바일 `403 owner_required`).
     - 상태 조회: `GET /api/providers/codex/update` → `200 {"provider":"codex","installed":true,"currentVersion":"0.179.0","latestVersion":"0.180.0","newVersionAvailable":true,"checkStatus":"update_available","latestPublishedAt":"2026-12-19T00:00:00Z","checkedAt":"2026-12-20T01:00:00Z","state":"idle","lastUpdate":null,"afReinstallNeeded":false,"afReinstallRoots":[],"autoUpdate":{"enabled":true,"effectiveEnabled":true,"eligible":true,"deferReason":null,"nextEligibleAt":"2026-12-20T00:00:00Z","retryCount":0,"maxRetries":1,"autoPausedReason":null},"postUpdateCheck":null}`.
   - **모바일 읽기 전용 CLI 업데이트 요약 (`GET /api/updates` `cliUpdateSummary`, `#1996`, 소유자 §8 승인):** 모바일에서 이미 허용된 `GET /api/updates`(§38) 응답에 기존 21개 키를 유지한 채 선택 캐시 읽기 전용 배열 `cliUpdateSummary?: Array<{ provider: string, currentVersion: string | null, latestVersion: string | null, displayState: "up_to_date" | "update_available" | "unavailable" | "unsupported_install_method" | "updating", checkedAt: string | null }>`를 포함한다(소유자 및 `mobile:standard`·`mobile:readonly` 모두 동일 스키마로 캐시 읽기 허용; `mobile:readonly`의 `?refresh=1` `403 forbidden`과 `mobile:standard`의 `?refresh=1` 앱·웹 업데이트 피드 동작은 §38 그대로 유지하며, 철회·미인증 기기는 `401 unauthorized`).
     - **포함 대상과 `displayState`·`checkedAt` 규칙:** 배열에는 §32.4 표의 기설치 CLI 프로바이더(`installed == true`)만 정식 id(§32.5 `:id` 정규화)로 포함하고 API 전용·직접 API·로컬 모델·미설치 CLI는 생략한다(최신 관측이 `installed == false`(제거·손상 설치, §42.2)로 바뀌면 이전 캐시 항목을 즉시 생략한다). `checkedAt`은 RFC 3339 UTC 문자열 또는 `null`이다. `displayState`는 ① 갱신 진행 중(`state == "updating"`)이면 `"updating"`, ② 미지원 설치 방식이면 `"unsupported_install_method"`, ③ 그 외 `currentVersion == null` 또는 `latestVersion == null`이면 캐시된 `checkStatus`와 무관하게 `"unavailable"`, ④ 나머지는 캐시된 `checkStatus`(`"up_to_date" | "update_available" | "unavailable"`) 순으로 판정한다(`#1984` 공식 출처 편입 전에는 `"unavailable"`).
     - **캐시 출처·비노출·무부작용 불변식:** `cliUpdateSummary`는 서버 메모리 캐시(§32.4 최신 버전 조회 결과·TTL 캐시, §31.6 기확인 `version`, 현재 진행 중 `state`)만 읽기 전용으로 복사해 반환한다. 이 캐시는 `GET /api/setup/status`(§31), 소유자의 `GET /api/providers/:id/update` 조회, 수동·자동 CLI 갱신, 또는 자동 업데이트 스케줄러가 채우며, `GET /api/updates` 호출(소유자·모바일 및 `?refresh=1` 여부 불문)은 TTL이 만료됐거나 재기동 직후 캐시가 비어 있어도 프로바이더 CLI 대상의 외부 최신 버전 재조회(네트워크 호출), CLI 실행(`--version` 포함), 설치, 설정 변경을 각각 `0`회로 제한한다(설치 여부가 아직 캐시되지 않은 프로바이더는 생략하고, 설치는 확인됐으나 최신 버전 캐시가 비어 있으면 `displayState: "unavailable"`, `latestVersion: null`, `checkedAt: null`로 반환). `cliUpdateSummary` 항목에는 호스트 경로(`executablePath`, `afReinstallRoots`), CLI 인자(`update_argv` 등), `stderr`/로그/`lastUpdate.detail`, 인증·계정 정보를 절대 포함하지 않는다.
     - **독립 권한과 클라이언트 폴백:** 이 읽기 전용 요약은 `settings.mobile.allowConversationAccountSwitch`의 켜짐·꺼짐과 완전히 무관하다. 모바일 클라이언트(`iOS`·`Android`)는 `/api/providers/*/update*`를 호출하지 않고 `GET /api/updates`의 `cliUpdateSummary`만 읽으며 `checkedAt`을 함께 표시한다. 필드가 없거나 미지원·빈 목록이거나 알 수 없는 `displayState`를 수신하면 파싱 실패 없이 `'컴퓨터에서 확인'`으로 폴백하고, `currentVersion == null` 또는 `latestVersion == null`인 항목을 `"up_to_date"`로 표시하지 않는다. 설치·자동 업데이트 토글·재시도·외부 재조회 조작은 노출하지 않으며, 기기 연결 해제·서버 전환·인증 철회 시 이전 요약과 늦은 응답을 즉시 폐기한다.
   - **권한.** 모바일 범위(`is_cds_denied_path`, §7.6)는 `mobile:standard`와 `mobile:readonly` 모두에 대해 모든 메서드(현재 `GET`·`POST`) `/api/providers/*/update*`를 auth 계층에서 `403 forbidden`으로 유지 차단하고, `PATCH /api/settings`의 `providers.cliAutoUpdate` 쓰기는 핸들러에서 `403 owner_required`로 유지 차단한다(`settings.mobile.allowConversationAccountSwitch`의 켜짐·꺼짐과 무관). 모바일의 읽기 전용 CLI 버전·상태 표시는 위 `GET /api/updates`의 캐시 전용 `cliUpdateSummary`로만 제공한다(`#1996`). SSH 연결 범위(`ssh-attach`)는 소유자의 원격 Mac 화면으로 보고 허용한다.
6. **실행, 결과 판정, 오류 분류, 재시도, 회귀 검증과 기록.**
   - 실행 파일은 §31.1의 함수가 고른 `executablePath`다. 셸을 거치지 않고 `update_argv`로 일반 권한 실행한다. stdin은 닫는다.
   - **프로세스 그룹.** 갱신 프로세스는 자기 프로세스 그룹으로 띄운다(Unix `process_group(0)`). 신호는 그 그룹에만 보낸다(§30.3과 같은 경계). 그래서 CLI가 띄운 자식 프로세스까지 함께 끝난다.
   - **제한 시간.** 600초다. 넘으면 그 프로세스 그룹 전체를 끝내고 `failed`(`outcomeDetail: "timeout"`, `failureClass: "uncertain"`)로 기록한다.
   - **전체 정지.** 갱신이 도는 중에 전체 정지가 켜지면 §30.3 "돌던 실행"처럼 그 프로세스 그룹을 끝낸다. 기록은 `outcome: "failed"`, `outcomeDetail: "estop_active"`, `failureClass: "uncertain"`이며 `detail`에 `estop_active`를 남긴다(이미 실행 중이던 설치가 중단되어 중간 손상 가능성이 있으므로 자동 재시도 `0`회 + §31 진단 안내; 실행 시작 전 `estop` 보류는 `retryCount` 미증가). 그 프로바이더를 끄는 것은 새 갱신 요청만 막는다(판정 순서 4).
   - **동일 설치 대상 검증 및 버전 상향 판정 (`#1984`).** 실행 전후에 같은 `executablePath`(정규화 경로 포함)를 대조하고 `--version`을 부른다. 다른 경로의 바이너리가 잡히면 성공으로 처리하지 않고 `outcome: "failed"`, `outcomeDetail: "binary_path_changed"`, `failureClass: "permanent"`로 기록한다. 버전 비교는 단순 문자열 불일치가 아니라 공급자 버전 규칙(SemVer 등: `1.9 → 1.10` 상향, `2.0 → 1.9` 하향, 같은 버전의 표기 차이 정규화, 파싱 불가 구분)으로 판정한다.
   - **완료 기록 `lastUpdate`, 구형 enum 호환과 오류 분류 닫힌 표 (`#1982`, `#1984`, `#1988`).** 프로바이더마다 마지막 1건 `{"startedAt","finishedAt","trigger","targetVersion","outcome","outcomeDetail","failureClass","beforeVersion","afterVersion","exitCode","detail"}`을 기록한다(`trigger`: `"manual" | "auto"`, `finishedAt`: 비-null RFC 3339, `detail`: 출력 끝 4 KiB 비밀 가림). 구형 클라이언트(`ProviderCliUpdateOutcome`) 파싱을 깨지 않기 위해 **`outcome`은 기존 4값(`"updated" | "unchanged" | "failed" | "unknown"`)을 그대로 유지**하고, 세부 판정은 선택 필드 `outcomeDetail`과 `failureClass`로 구분한다:

     | 종료 조건 | `outcome` | `outcomeDetail` | `failureClass` | 자동 재시도 및 조치 |
     |---|---|---|---|---|
     | 종료 0 + 동일 경로 + `afterVersion > beforeVersion` | `updated` | `upgraded` | `null` | 완료 + 설치 후 읽기 전용 회귀 확인 |
     | 종료 0 + 동일 경로 + 정규화 `afterVersion == beforeVersion` | `unchanged` | `unchanged` | `null` | 완료(추가 재시도 `0`회) |
     | 종료 0이지만 `afterVersion < beforeVersion` (버전 하향) | `failed` | `downgraded` | `permanent` | 자동 재시도 `0`회 + `autoPausedReason` 설정 + 복구 안내 |
     | 실행 전후 `executablePath` 불일치 | `failed` | `binary_path_changed` | `permanent` | 자동 재시도 `0`회 + `autoPausedReason` 설정 + 복구 안내 |
     | 명확한 인증·권한(`EACCES`/`EPERM`)·출처/서명·비호환 오류 | `failed` | `auth_or_source_error` | `permanent` | 자동 재시도 `0`회 + `autoPausedReason` 설정 + 복구 안내 |
     | 명확한 네트워크 단절·연결 실패·공급자 HTTP `429`/`5xx` + 전후 실행 파일 정상 | `failed` | `transient_network` | `transient` | 같은 `targetVersion`에 대해 **24시간(`86,400s`) 뒤 정확히 1회** 자동 재시도(`retryCount: 0 → 1`) |
     | 600초 제한 시간 초과(중간 중단으로 바이너리 손상 가능) | `failed` | `timeout` | `uncertain` | 자동 재시도 `0`회 + §31 진단·복구 안내 |
     | 실행 중 전체 정지(`estop_active`) 또는 서버 재기동(`server_restarted`) | `failed` | `estop_active` \| `server_restarted` | `uncertain` | 자동 재시도 `0`회 + §31 진단·복구 안내 |
     | 원인 판별 불가한 0이 아닌 종료 코드 | `failed` | `nonzero_exit` | `uncertain` | 자동 재시도 `0`회 + 복구 안내(판별 불가는 기본 `uncertain`) |
     | 종료 0이지만 전후 버전 파싱 불가·`null` | `unknown` | `version_unparseable` | `uncertain` | 자동 재시도 `0`회 + 결과 확인 안내 |

   - **설치 후 읽기 전용 회귀 확인 및 자동 일시 중지 (`#1988`).** 설치 종료 후 확인은 **읽기 전용 공식 조회로 한정**한다: `executablePath` 동일성, `--version`, 0-turn 모델 목록 조회, 기존 등록 계정의 공식 인증 상태 조회(§26.7 캐시·상한 준수), DB에 저장된 프로젝트 기본값·세션 메타·MCP 서버·스킬 등록 목록 대조. **확인용 모델 턴 호출 `0`건, 유료 호출 `0`건, 자동 로그인·재인증 `0`건**을 영구 불변식으로 고정한다. 버전 상향 결과(`lastUpdate.outcome`)와 기능 확인 결과(`postUpdateCheck`)를 따로 보고하며, 계정 불일치·세션 메타 복원 불가·MCP 또는 스킬 누락이 확인되면 해당 CLI의 자동 설치를 일시 중지(`autoPausedReason`)하고 확인·복구 방법을 제시한다. 임의 재로그인, 기존 세션 종료, 자동 다운그레이드는 금지한다.
   - **진행 중 표지, 영속 저장과 서버 종료·재기동 (`#1982`, `#1988`).** `state`는 서버 메모리 값이다. 영속 JSON 파일(`<data_dir>/provider-updates.json`, DB 표 무변경 §9·§20)에 `activeUpdate`, `lastUpdate`, `afReinstallRoots`, `completedReinstallRoots`, `autoUpdateState`(`targetVersion`, `firstSeenPublishedAt`, `scheduledAfter`, `retryCount`, `lastFailureClass`, `nextRetryAt`, `autoPausedReason`)를 저장한다. 갱신 시작 시 `lastUpdate`를 덮어쓰지 않고 `activeUpdate: {"startedAt","beforeVersion","trigger","targetVersion","executablePath"}`만 기록한다. 서버가 멈추면 도는 갱신의 프로세스 그룹을 끝낸다. 재기동하면 모든 프로바이더의 `state`는 `idle`이며, `activeUpdate`가 남아 있으면 재기동 시각(`finishedAt`: 비-null RFC 3339), `outcome: "failed"`, `outcomeDetail: "server_restarted"`, `failureClass: "uncertain"`, `afterVersion: null`, `exitCode: null`, `detail: "server_restarted"`로 `lastUpdate`를 채우고 `activeUpdate`를 `null`로 비운다. 재기동 시 저장된 `retryCount`와 `autoPausedReason`을 복원해 재시도 상한이 초기화되지 않게 하고, 결과가 불명인 직전 설치를 맹목 재실행하지 않는다.
   - **감사 기록 최소 범위:** 동의 켜기/끄기·수동/자동 실행 시작·보류·완료·실패·자동 일시 중지·일시 중지 해제 시 비밀·원문 출력 없이 `{auditId, at, actorKind, provider, executablePathHash?, trigger, targetVersion?, beforeVersion?, afterVersion?, outcome, outcomeDetail?, reasonCode?}`만 기록한다.
   - **갱신 실패는 세션·작업 실패가 아니다.** 실패는 기록과 화면 표시로만 남는다. 세션, 턴, `af` run, 자동화의 상태를 바꾸지 않는다.
   - **갱신 중 시작 거절 (§30과의 관계).** 갱신이 도는 동안 그 프로바이더를 경유 프로바이더로 띄우는 새 시작은 409 `provider_update_in_progress`로 거절한다.
     - 대상은 §30.1 실행 지점의 닫힌 집합 가운데 코딩 run 시작을 뺀 전부다: 일반 세션 턴, 봇 턴, 방 턴, 루틴 디스패치, 자동화 실행, 봇 워크플로 단계, 역할 턴, 블랙박스 노드. 판정 순서 14가 세는 집합과 같다.
     - 순서: §30.2 판정(`effective_policy`) → `provider_update_in_progress`(409) → 프로바이더 프로세스 시작. §30.2에서 거부된 요청은 §30.2의 코드를 받는다.
     - 이 거절은 §30.2의 정책 판정이 아니라 실행 지점의 동시 실행 가드다(§30.7 4번과 같은 층). 정지·프로바이더 정책을 따로 판정하지 않고, `effective_policy`의 입력과 결과를 바꾸지 않는다.
     - 동기 요청은 `{"error":{"code","message"}}` 봉투로 돌려준다. 비동기 시작(일정, 깨우기, 봇 턴, 방 턴)은 §30.2의 거부와 같게 그 실행의 종결 사유에 `provider_update_in_progress`를 남기고 실패로 종결한다. 다음 시작은 새 시작이다(§30.1).
     - 다른 프로바이더의 시작은 영향이 없다. `af start`는 막지 않는다. 그 사이 실행 파일이 바뀐 run은 코어가 판정 순서 13의 digest 거절로 멈추고 사유를 보인다.
7. **`af` 재설치 안내 (소유자 결정 D7=(b)).**
   - `outcome`이 `updated` 또는 `unknown`이고 기계 층 `af`가 설치돼 있으면, Desk는 `completedReinstallRoots`를 비우고 그때 등록된 `af` 저장소 경로(`af project list`의 `projects[].path`, §16)를 정규화해 그 프로바이더의 `afReinstallRoots`에 저장한다. `afReinstallNeeded`는 `afReinstallRoots`가 `null`이거나 비지 않았을 때 `true`다. 화면은 "이 프로바이더를 쓰는 `af` 프로젝트는 재설치가 필요합니다"와 남은 저장소를 보인다. 갱신으로 `tools.lock.json`의 그 프로바이더 `sha256`(§14)이 낡았기 때문이다.
   - 목록을 읽지 못하면 `afReinstallRoots`는 `null`이고 `afReinstallNeeded`는 `true`다. 다음 `GET`이 `af project list`를 다시 읽어 정규화한 목록에서 이미 기록된 `completedReinstallRoots`를 뺀 뒤 `afReinstallRoots`에 채운다(결과가 비면 `afReinstallNeeded`는 `false`).
   - 안내의 버튼 하나가 기존 Desk 설치 동작 `POST /api/af/install`(`features/af_cli/cli.rs` `build_af_op_argv_with_mode`의 `"install"` 갈래, `server-rs/crates/af-desk-server/src/features/af_cli/cli.rs:974-985`)을 부른다. **Desk는 `af install`을 자동으로 부르지 않는다.**
   - 끝나지 않은 run이 있는 저장소는 `af install`이 78 `kit_upgrade_blocked`(§23, §25.4)로 거절하고, Desk는 이 코드를 지금처럼 안내 문구로 바꾼다(`cli.rs` 종료 코드 78 분기).
   - **지우는 범위와 경로 정규화.** 그 갱신 기록 뒤에 `POST /api/af/install`이 성공하면 그 호출의 `--root` 저장소 경로를 정규화(`fs::canonicalize`, 대상이 없으면 끝 `/` 제거)해 `completedReinstallRoots`에 더하고 `afReinstallRoots`가 목록이면 같은 정규화 기준으로 그 저장소 하나만 뺀다. 이 API는 늘 `--root <저장소>`를 붙여 한 저장소만 설치한다(`server-rs/crates/af-desk-server/src/features/af_cli/cli.rs:408-410`). 그래서 `afReinstallRoots`가 `null`인 동안 성공한 설치도 다음 `GET`에서 되살아나지 않고, macOS `/var`↔`/private/var` 링크나 끝 `/` 차이로 항목이 남지도 않으며, 한 저장소의 성공이 다른 저장소의 낡은 핀을 가리지 않는다. 마지막 저장소가 빠지면 `afReinstallNeeded`는 `false`가 된다. `--root` 없는 전체 설치 경로가 생기면 그 성공 때만 목록 전체를 비우고, 그때 이 항목을 개정한다.
8. **층과 범위.** 이 절은 Desk 쪽 공급자 CLI 갱신 동작과 읽기 전용 표시다. §23의 제품 자체 갱신과 `af` 원장, 중단, 게이트, 실행 정책(`effective_policy`, §30), 공장 루프(§7.7)의 입력과 결과를 바꾸지 않는다. 판정 순서 2·3·4는 §30의 입력을 읽기만 하고, 갱신 중 시작 거절은 §30.2 뒤의 가드다. 그래서 `design/model`의 중단·게이트·정책 모델은 이 절로 바뀌지 않는다. `GET /api/setup/status`(§31)의 응답도 바꾸지 않는다.
9. **설치 판정 공통 검증 표 및 수락 시험 (허용 경로 및 반례, `#1982` · `#1984` · `#1988` · `#1990` · `#1996`).** 기록용 가짜 CLI와 합성 시계로 세 프로바이더 및 합성 미지원 제공자를 시험한다. 실제 네트워크와 실제 사용자 설치본은 자동 시험에 쓰지 않는다.

   | 구분 | 시나리오 (입력) | 기대 결과 (판정 / HTTP / 실행 횟수) |
   |---|---|---|
   | 허용 | 설치됨, 유휴, 소유자 수동 요청(`POST /api/providers/:id/update`) | `run`, 202, `update` 1회, 전후 동일 경로 `--version` 비교 |
   | 허용 | `providers.cli_auto_update` 가용 + 소유자 동의 ON + 공식 안정판 상향(`1.9 → 1.10`) + `now - publishedAt >= 86,400s` + 유휴(턴·승인·인증·`af` run 모두 0) | `run`, 자동 설치 1회, `outcome: "updated"`, `outcomeDetail: "upgraded"`, 읽기 전용 `postUpdateCheck`(모델 턴 `0`건) |
   | 허용 | 최초 자동 설치 일시 오류(`transient_network`, `retryCount: 0`) 후 24시간 경과 + 여전히 동의 ON + 유휴 | 같은 `targetVersion` 1회 재시도 시작(`retryCount: 0 → 1`), 재실패 시 추가 자동 재시도 `0`회 |
   | 허용 | `autoPausedReason` 설정 뒤 소유자 수동 갱신 성공(`postUpdateCheck: passed`) 또는 동의 `false → true` 재설정 | `autoPausedReason: null` 해제 및 이전 `retryCount` 초기화 |
   | 허용 | `mobile:standard`·`mobile:readonly`가 `GET /api/updates` 조회(`settings.mobile.allowConversationAccountSwitch` `true`/`false` 무관) | 서버 메모리 캐시 기반 `cliUpdateSummary` 5필드(`provider`, `currentVersion`, `latestVersion`, `displayState`, `checkedAt`)만 반환; 호스트 경로(`executablePath`·`afReinstallRoots`)·CLI 인자·`stderr`/로그/`lastUpdate.detail`·인증 정보 `0`건; 프로바이더 CLI 대상 외부 재조회·CLI 실행·설치·설정 변경 각 `0`회 |
   | 반례 | 신규 설치, 구형 설정, 손상 설정, 동의 OFF, 또는 `providers.cli_auto_update == disabled`에서 새 안정판 발견 및 24시간 경과 | `skip_auto_disabled`, `effectiveEnabled: false`, 자동 설치 `0`회 |
   | 반례 | `GET /api/providers/:id/update` 상태 조회 반복(다중 계정·소유자 클라이언트 동시 요청 포함) | 실행 경로 단위 조회 합치기, 갱신 명령 실행 `0`회 |
   | 반례 | 배포 후 24시간 직전(`86,399s`), `publishedAt` 누락, 미리보기 판, 또는 시스템 시계 역행 | `defer_release_soak_pending` 또는 `skip_clock_or_publish_time_uncertain`, 설치 `0`회(실패 미누적) |
   | 반례 | 24시간 유예·재시도 타이머 대기 도중 소유자가 동의를 `false`로 철회 | 대기 타이머 즉시 취소, 만료 시각 도래 후에도 자동 설치 `0`회 |
   | 반례 | 실행 중 턴, 사람 승인 대기(`approval_pending`), 공식 인증 진행, 끝나지 않은 `af` run, 비정상 호스트 모드, 전체 정지, 프로바이더 꺼짐 | 해당 `skip_*`/`defer_*`, 설치 `0`회(자동 보류는 `retryCount` 미증가; 수동 미룸은 자동 재실행 `0`회) |
   | 반례 | 갱신 전후 버전 하향(`2.0 → 1.9`), 파싱 실패, 실행 파일 경로 교체, 600초 타임아웃, 원인 불명 비-0 종료 | `outcome: "failed"`/`"unknown"` + `outcomeDetail` (`downgraded`/`binary_path_changed`/`timeout`/`nonzero_exit`/`version_unparseable`), `permanent`/`uncertain`, 자동 재시도 `0`회 |
   | 반례 | 비일시 오류(인증·권한·출처/서명 검증 실패·비호환) 또는 설치 후 읽기 전용 회귀 확인 실패(계정·MCP·스킬 누락) | 자동 재시도 `0`회, `autoPausedReason` 기록 + 복구 안내, 모델 턴·임의 재로그인·자동 다운그레이드 `0`회 |
   | 반례 | 수동 요청·자동 예약·새 턴 동시 경합 | 배타 잠금 직렬화로 설치 최대 1회(또는 새 턴 `409 provider_update_in_progress`), 세션 강제 종료 `0`건 |
   | 반례 | `activeUpdate` 잔류 또는 `retryCount == 1` 상태에서 서버 재기동 | `state: "idle"`, `lastUpdate`는 `failed`/`server_restarted`/`uncertain`으로 닫히고 맹목 재실행 `0`회, `retryCount`·`autoPausedReason` 보존 |
   | 반례 | `mobile:standard`/`mobile:readonly`가 모든 메서드(현재 `GET`·`POST`) `/api/providers/:id/update`(`403 forbidden`) 또는 `PATCH /api/settings` `providers.cliAutoUpdate`(`403 owner_required`) 요청(`settings.mobile.allowConversationAccountSwitch == true` 포함) | 조회·설치·설정 변경 `0`회 |
   | 반례 | 철회·미인증 모바일 기기의 `GET /api/updates`(`401 unauthorized`), `mobile:readonly`의 `GET /api/updates?refresh=1`(`403 forbidden`), 또는 `cliUpdateSummary` 부재·미지원·버전 미확인·미지 `displayState` 응답 | 프로바이더 CLI 대상 외부 재조회·CLI 실행·설치·설정 변경 `0`회; 연결 해제 시 이전 요약·늦은 응답 폐기; 미지원·미지 상태 시 `'컴퓨터에서 확인'` 폴백 및 `currentVersion`/`latestVersion` `null`의 `up_to_date` 표기 금지 |
   | 반례 | API 전용·직접 API·로컬 모델 또는 미지원 설치 방식 | 자동은 순서 1 `skip_auto_disabled`, 수동은 비-CLI ID `404 not_found` / 미설치 순서 5 `skip_not_installed`(`409 provider_not_installed`) / 기설치 미지원 방식 순서 6 `skip_unsupported_install_method`(`409 provider_update_unsupported`); 설치 `0`회, UI 설치 버튼 미노출 |

   - **기존 수동 수락 시험 보존:** 전체 정지 시 갱신 프로세스 그룹 종료(`estop_active`), 600초 제한 시간 초과 시 자식 프로세스 그룹 종료, 판 변경 시 `afReinstallNeeded: true` 및 `--root` 저장소별 차집합(심볼릭 링크·끝 `/` 정규화), `agy` 세션 환경 변수의 §32.4 표 단일 출처 유지, 끄면 실패(판정 순서 2·3·4·13·14·15 또는 갱신 중 시작 거절을 빼면 해당 시험이 즉시 실패)를 모두 유지한다.

---

## 33. 실시간 TODO·자식 작업 스트림 능력 표기 (`liveTodoStream`·`liveSubagentStream`, #815)

이 절은 외부 클라이언트가 프로바이더의 실시간 TODO·자식 작업 스트림 **미지원**, **지원하나 실제 0건 발행**, **구버전 서버 미확인**을 구분하도록 `GET /api/snapshot`의 프로바이더 능력 응답을 확장하는 규칙이다(소유자 승인 `#797#issuecomment-7665281267`, `#815` 선택지 B).

1. **기존 `subagents` 의미 불변.** `runner.providers[].capabilities.subagents`가 뜻하는 도구 실행·권한 가능 여부는 변경하지 않는다. 프로바이더가 보고한 TODO 상태, 실제 자식 실행, 영속 체크리스트를 서로 승격하지 않는다. 2026-12-27 소유자 지시(`G-011`, `#2667`)에 따라 `model_discovery.rs`가 고정값 `false`로 내보내던 `planMode`, `images`, `userQuestions`, `subagents`는 각 프로바이더 설명자의 실제 값으로 채운다(`planMode`는 설명자의 `plan_mode`와 현재 `readOnly` 지원이 모두 `true`일 때만 `true`).
2. **신규 선택 필드 (서버 송신 vs 클라이언트 역직렬화 타입 분리).** `GET /api/snapshot`의 `providers[].capabilities`와 `runner.providers[].capabilities`에 불리언 필드 두 개를 추가한다(JSON `camelCase`: `liveTodoStream`·`liveSubagentStream`). 서버 송신(`af-desk-server`)은 non-optional `live_todo_stream: bool`·`live_subagent_stream: bool`로 직렬화하고, 클라이언트 역직렬화는 구버전 서버의 키 부재를 `unknown`으로 구분하기 위해 GPUI(`desk-protocol`) `Option<bool>` + `#[serde(default)]`, Web/TS `z.boolean().optional()`, Android·iOS nullable 불리언(`Boolean?` / `Bool?`)으로 받는다:

   | 프로바이더 | 기존 `subagents` | `liveTodoStream` | `liveSubagentStream` |
   |---|---|---|---|
   | `claude` | `true` (설명자 값) | `true` | `true` |
   | `codex` | `true` (설명자 값) | `true` | `true` |
   | `agy` | `false` (설명자 값) | `true` | `true` |
   | `grok` | `true` (설명자 값) | `true` | `true` |

   - 두 필드는 "해당 프로바이더 어댑터가 구조화된 TODO·자식 이벤트를 실시간 스트림·재생·스냅샷 계약(`todo_list`·`subagent` 항목)으로 연결하는가"만 선언한다.
   - `read_only` 세션에서 도구가 거절되거나 모델이 도구를 호출하지 않아도 스트림 지원(`true`)과 실제 실행 0건은 충돌하지 않는다.
   - ACP로 연결한 프로바이더는 표준 `plan`과 `update_steps` 도구 호출(Class A), 그리고 `AFDESK_B_OFF=1`이 아닐 때 `todo_write` 도구 호출(`merge: true` 부분 패치 제외, 빈 목록 `[]`는 지움, Class B 보완)을 신호의 모양으로 읽어 `todo_list`로 보낸다. `skipped` 단계는 목록에서 빼고 `failed` 단계는 `pending`으로 보낸다.
3. **외부 클라이언트 판정표 (`GET /api/snapshot` + `GET /api/sessions/:id/snapshot`).**

   | `capabilities.liveTodoStream` / `liveSubagentStream` | 세션 스냅샷 `items` (`todo_list` / `subagent`) | 외부 클라이언트 판정 |
   |---|---|---|
   | 필드 부재(`undefined` / `None` / `null`, 구버전 서버) | 무관 | **구버전 미확인 (`unknown`)** |
   | `false` / `false` (두 신호를 모두 잇지 않은 프로바이더) | `todo_list` 0건, `subagent` 0건 | **미지원 (`unsupported`)** |
   | `true` / `false` (팀 읽기를 끈 `AFDESK_B_OFF=1`) | `subagent` 0건 | 할 일은 **지원**(0건이면 미발행), 자식 작업은 **미지원** |
   | `false` / `true` | `todo_list` 0건 | 할 일은 **미지원**, 자식 작업은 **지원**(0건이면 미발행) |
   | `true` / `true` (`claude`·`codex`·`agy`·`grok`) | `todo_list` 0건, `subagent` 0건 | **지원 · 미발행/실제 0건 (`supported`, 0 observed)** |
   | `true` / `true` (`claude`·`codex`·`agy`·`grok`) | `todo_list` 1건(`todos: []`), `subagent` 0건 | **지원 · 명시적 빈 목록 (`supported`, explicit 0)** |
   | `true` / `true` (`claude`·`codex`·`agy`·`grok`) | 관측된 항목 1건 이상 | **지원 · 관측 상태 반영** |

4. **하위 호환 및 층.** Web(non-strict `z.object`), GPUI(`desk-protocol` `Option<bool>` + `#[serde(default)]`), Android·iOS(nullable 불리언·모르는 JSON 키 무시) 모두 신규 필드로 깨지지 않으며 구버전 서버에서는 `undefined`/`None`/`null`로 폴백한다. 읽기 전용 능력 표기이므로 `af` 원장·중단·게이트·`effective_policy`를 바꾸지 않는다.
5. **자율 위임 권한 비부여 (D22 Option A, `ADR-0041`).** `liveSubagentStream`은 관찰 신호일 뿐 PM 자율 위임 권한이나 `orchestration.mode` 판정 근거로 쓰지 않는다.
6. **대체 MCP와 `liveTodoStream` 분리 (D23 S0 + S1C, `ADR-0042`).** `afdesk_todo` 대체 MCP가 열려 있어도 네이티브 실시간 스트림을 연결하지 않은 프로바이더의 `liveTodoStream`은 `false`를 유지한다.

7. **제공자 팀의 팀원 (`#4987`, 서버 구현됨).** 팀원도 `subagent` 항목이다. 네 제공자가 §33.3의 같은 상태를 쓴다. 새 표와 새 `status` 값은 없다. 선택 필드 셋을 더한다.
   - `model`: 팀원이 쓴 모델. `stats.totalTokens`는 그 팀원이 그 턴에 쓴 몫이며 카드에만 보인다. 앞 턴에 쓴 양은 넣지 않는다.
   - `waiting`: `in_progress`일 때만 `turn`(차례), `approval`(승인), `usage_limit`(한도) 가운데 하나다.
   - `unconfirmed: true`: 기록을 읽지 못했거나 도중에 끊겨 끝을 모를 때만 붙인다. `status`는 `cancelled`다. 화면은 `확인할 수 없음`으로 보이고 완료로 세지 않는다. 이 필드를 모르는 클라이언트는 `취소됨`으로 보인다.
   - **항목은 턴마다 새로 만든다.** 다음 턴에 같은 팀원이 다시 움직이면 새 항목을 만들고 `threads.parent_item_id`를 새 항목으로 바꾼다. 앞 턴의 항목을 다시 쓰면 취소된 팀원이 되살아난다. 수를 셀 때는 `(부모 세션, 자식 ID)`마다 가장 최근 항목 하나만 쓴다.
   - 닫힌 턴에는 `in_progress` 항목을 남기지 않는다. 끝난 항목의 상태와 요약은 바꾸지 않는다. CLI가 끝난 뒤 `result`의 위치와 토큰만 한 번 맞춘다(§33.3). `/interrupt`나 새 메시지로 먼저 닫힌 턴도 같다. 턴이 닫힌 뒤에 온 상태는 지금처럼 버린다(`server-rs/crates/af-desk-server/src/session_runner.rs:11201`).
   - 팀원의 `completed`는 그 실행이 끝났다는 뜻이다. 작업 완료, 권한, `orchestration` 판정의 근거가 아니다.

### 33.1 개별 자식 멈춤 (#1747)

2026-12-17 소유자가 개별 취소가 입증된 자식만 전용 경로로 제어하도록 승인했고(`#1747#issuecomment-7808080373`), 2026-12-19 소유자 승인 아래 수행한 1회 실측(`#1747#issuecomment-7860673207`)으로 `claude` CLI의 `stop_task` 경로를 입증했다. `codex`와 `agy`는 Desk 전송 경로에 공식 단독 취소 API가 없어 관찰 전용(fail-closed)을 유지한다(`#1747#issuecomment-7858899667`). 기존 `af` 실행 중단·일시정지와 부모 세션의 명령은 그대로 둔다.

1. **제공자별 지원 표.** 서버는 아래 표에서 개별 취소가 실측 입증된 제공자·버전·태스크 경로에만 제어를 연다. 버전 확인에 실패했거나 기준 미만인 제공자는 관찰 전용(fail-closed)을 유지한다. `liveSubagentStream`, 도구 이름, 모델이 출력한 식별자로 제어 가능 여부를 판단하지 않는다.

   | 제공자 | 대상 자식·전송 경로 | 단독 취소 수단 | `controllable` · `controlId` | 비고 |
   |---|---|---|---|---|
   | `claude` (런타임 버전 확인 `>= 2.1.353`) | `stream-json` 백그라운드 `Agent` (`system/task_started`에서 `task_type == "local_agent"`와 비어 있지 않은 `task_id`를 확인하고 활성 제어 채널을 유지 중인 `subagent` 항목) | `control_request(subtype: "stop_task", task_id)` → `control_response` → `system/task_notification(status: "stopped")` | 조건 충족 시 `true` + 불투명 `controlId` 발급 | `2026-12-19` 1회 실측 입증(`#1747#issuecomment-7860673207`: `claude 2.1.353`, 대상 취소 1건, 형제 `completed`·부모 `rc=0` 취소 0건, 중복 0건). 버전 미확인·`2.1.353` 미만·`local_bash` 등 비-자식 태스크·미확인 `task_type`·제어 채널 미보유·종료·이미 요청된 실행은 제외 |
   | `codex` (`0.179.0`) | Desk `exec` 전송 경로의 `spawn_agent` | 없음(공식 단독 취소 API 미제공) | 생략(`false` 동등, 관찰 전용 fail-closed) | `#1747#issuecomment-7858899667`. 부모 `interrupt`·OS 프로세스 신호 우회 금지 |
   | `agy` | 관찰 전용(`/swarm` 팀원 카드는 기록 파일로 읽음) | 없음 | 생략(`false` 동등, 관찰 전용 fail-closed) | §33 관찰 전용 유지 |
   | 그 외·미확인 제공자 | 전체 | 없음 | 생략(`false` 동등, 관찰 전용 fail-closed) | 어댑터별 실측 입증 전 개방 금지 |

   `subagentStop`은 개별 자식 멈춤 제어 신호일 뿐 자율 위임 권한을 부여하지 않는다(D22 Option A, `ADR-0041`). 개별 취소를 지원하지 않거나 `cancelScope`가 `individual_and_turn`이 아니면 클라이언트는 개별 자식 정지 버튼을 숨긴다.

2. **표시 조건과 대상 고정.** 서버는 현재 로그인에 쓰기 권한이 있고, 위 표의 지원 경로(`claude >= 2.1.353` 활성 `local_agent` `task_id`·제어 채널)를 확인했으며, 아직 멈춤 요청 기록이 없는 실행 중(`in_progress`) 자식에만 `subagent` 항목의 `controllable: true`와 `controlId: string`을 함께 보낸다. 지원 대상이 아니거나 조건이 하나라도 빠지면 두 필드를 생략한다(`controllable: false`와 부재 모두 클라이언트에서 관찰 전용으로 다룬다). 2026-12-20 소유자 `§8` 설계 승인(옵션 B)에 따라, 서버는 쓰기 가능한 인증 `/ws` 연결이 열릴 때 `hello` JSON 프레임에 메모리 전용 불투명 연결 식별자 `"connectionId": string`(`wsc_` 접두사, 읽기 전용·미인증 연결에서는 생략)을 함께 내려준다. HTTP 읽기 경로(`GET /api/sessions/:id`·`GET /api/sessions/:id/snapshot`·`GET /api/sessions/:id/threads/:threadId/items`)는 요청 헤더 `X-AF-Connection-Id`가 같은 인증 주체(`Local`·`Attach`·동일 `Mobile` 세션)의 살아 있는 `/ws` `connectionId`와 일치할 때만 해당 실시간 연결에 묶인 `controllable: true`와 `controlId`를 붙이며(`Cache-Control: no-store`), 헤더가 없거나 불일치·종료된 연결이면 두 필드를 생략한다(관찰 전용 fail-closed). `controlId`는 서버가 현재 인증 실시간 연결(`connectionId`)·프로젝트·부모 세션·부모 스레드·턴·항목·제공자·실제 자식 실행 세대에 연결해 발급한 불투명 식별자다. 식별자 자체는 권한을 주지 않는다. 서버는 인증한 실시간 연결에 보낼 때만 이 값을 붙이며, 이력·전체 방송·재생 데이터에는 남기지 않는다. 해당 `/ws` 연결 단절·재연결·인증 철회·서버 재시작·부모 교체·자식 ID 재사용 시 이전 `connectionId`와 그에 묶인 `controlId`를 즉시 폐기한다(같은 계정의 다른 살아 있는 `/ws` 연결 권한은 유지하며 HTTP/1.1 연결 풀링·유휴 TCP 종료에 영향받지 않는다). 전달 중이거나 요청을 접수했거나 전달 결과가 불명인 실행에는 새 권리를 발급하지 않는다. `controlSessionId`는 사용하지 않는다.
3. **전용 동사 요청과 직렬화.** `POST /api/sessions/:sessionId/subagents/stop`은 부모 세션 아래에서 본문 `{"itemId":string,"controlId":string}`만 받으며(알 수 없는 필드 금지), 요청 헤더 `X-AF-Connection-Id`로 `controlId`를 발급받은 살아 있는 `/ws` 연결의 `connectionId`를 함께 보낸다. 서버는 대상·현재 쓰기 권한·`X-AF-Connection-Id`의 실시간 연결 일치를 접수 시점과 실행 직전에 대조한다. 철회·완료·재연결·실행기 단절 판정과 실행 확정을 자식 실행 세대 단위로 직렬화한다. 같은 자식 실행의 첫 요청만 어댑터의 `control_request(subtype: "stop_task", task_id)`로 한 번 전달한다. 부모나 형제에 대한 `interrupt`·`stop`, `af abort`, OS 프로세스 신호로 대체하지 않는다.
4. **영속 상태·결과·멱등 중복 처리.**
   - 중복 요청도 5항의 판정 순서를 따른다. 인증·부모·쓰기 권한·본문·자식 존재·실행 중(`in_progress`) 여부·제공자 지원 여부를 먼저 확인한 뒤, 해당 실행 세대에 이미 영속 요청 기록이 있고 같은 인증 연결에서 접수 당시 `controlId`로 요청한 경우 첫 전달 완료를 기다린 뒤 기존 접수 판정(`202 {"status":"requested"}` 또는 `202 {"status":"unknown"}`)을 추가 어댑터 호출 없이 반환한다. 이 기존 접수 반환은 전송 뒤 발생한 제어 핸들 소실(`409`)과 실행기 단절(`503`) 검사보다 우선한다.
   - 기존 접수 기록이 없는 첫 요청은 전송 전 제어 핸들과 실행기·제어 채널 연결을 먼저 확인한다. 전송 전에 단절을 확인하면 어댑터 호출 0건, 영속 요청 기록 0건으로 `503 runner_unavailable`을 반환한다.
   - 전송이 가능하면 어댑터 `control_request` 쓰기 **직전**에 자식 실행 세대별 진행 중 요청을 SQLite에 영속 기록한다. 이 SQLite 쓰기가 실패하면 어댑터 호출 0건으로 `500 database_error`를 반환한다. 서버 재시작 시 남아 있던 진행 중·접수 미종료(`requested`) 기록은 모두 결과 불명(`unknown`)으로 복원한다.
   - `control_response(subtype: "success")`를 확인하면 `202 {"status":"requested"}`를 반환한다. `control_response` 대기 기한은 §12 단일 lock 기한과 맞춘 **5초**(`5,000 ms`)다.
   - 전송 뒤 `control_response(subtype: "error")` 수신, 5초 응답 대기 시간 초과, 파이프 단절, 또는 서버 재시작으로 전달 결과를 확정할 수 없으면 요청 기록을 `unknown`으로 영속화하고 `202 {"status":"unknown"}`을 반환한다. 시간 초과·오류 응답·연결 해제·재시작 뒤 자동 재시도는 0회이며, 부모 `interrupt` 대체와 낙관적 `cancelled` 전환을 금지한다.
   - 이미 종료(`cancelled`·`completed`·`failed`)된 자식은 같은 연결·같은 `controlId`라도 기존 접수 결과보다 `409 subagent_stale`이 우선한다. 다른 유효한 연결에서 같은 자식에게 먼저 발급받았던 `controlId`로 요청하거나 재시작·재연결 뒤 이전 `controlId`로 요청하면 `409 subagent_stale`을 반환한다.
   - 서버가 확인한 동일 자식의 최종 이벤트(`system/task_notification`)만 항목 상태를 끝낸다. `stopped`를 확인해야 `cancelled`로 확정하고, 자연 종료(`completed`)·실패(`failed`) 결과는 그대로 유지한다. 부모와 형제 결과를 바꾸지 않는다.
5. **판정·거절 순서 (§11 정합).** 아래 표 위에서부터 처음 일치하는 항목을 적용한다. 같은 계정이 볼 수 있는 부모에서만 쓰기 권한과 본문을 검사한다. 거절 시 어댑터 호출, 영속 요청 기록, 부모·형제·자식 상태 변경은 모두 0건이다.

   | 순서 | 조건 | 응답 |
   |---|---|---|
   | 1 | 로그인 누락·인증 만료·인증 철회 | `401 unauthorized` |
   | 2 | 다른 계정·존재하지 않거나 볼 수 없는 부모 | `404 subagent_not_found` |
   | 3 | 보이는 부모에 대한 읽기 전용(`mobile:readonly`·`read_only` 자율성·보관 세션/프로젝트)·쓰기 권한 철회 | `403 forbidden` |
   | 4 | 본문 형식 오류·알 수 없는 필드·빈 `itemId`/`controlId`·앞뒤 공백 `controlId` | `400 invalid_request` |
   | 5 | 다른 부모의 자식·존재하지 않는 자식 | `404 subagent_not_found` |
   | 6 | 자식 종료(`status != 'in_progress'`)·실행 세대 교체 | `409 subagent_stale` |
   | 7 | 개별 제어 미지원 제공자(`codex`·`agy`·미확인 제공자·버전 미확인 또는 `2.1.353` 미만 `claude`) | `409 subagent_not_controllable` |
   | 8 | 지원 제공자에서 같은 살아 있는 인증 연결(`X-AF-Connection-Id`)·접수 당시 `controlId`로 이미 진행 중·접수된 실행에 중복 요청 | 기존 판정 `202 {"status":"requested" \| "unknown"}` (추가 호출 0건) |
   | 9 | 지원 제공자에서 `X-AF-Connection-Id` 누락·불일치·종료 또는 `controlId` 불일치·만료·다른 연결 사용·이전 실시간 연결 단절·재시작/재연결 후 이전 식별자 재사용 | `409 subagent_stale` |
   | 10 | 지원 제공자에서 활성 `local_agent` `task_id`·제어 핸들 미보유 또는 소실 | `409 subagent_not_controllable` |
   | 11 | 실행기·제어 채널 연결 끊김을 전송 전에 확인 | `503 runner_unavailable` |
   | 12 | 전송 전 SQLite 영속 기록 실패 | `500 database_error` |

6. **화면과 실서버 수락 기준.**
   - 앱(Mac GPUI·웹·Android·iOS)은 `/ws` `hello.connectionId`를 메모리에만 보관하고(저장소·내보내기·로그 금지, 단절·재연결·호스트 전환·재시작 시 즉시 폐기), 세션 조회와 멈춤 요청에 `X-AF-Connection-Id` 헤더를 붙여 보내며, `controllable == true`와 비어 있지 않은 `controlId`가 모두 유효하고 자식이 `in_progress`일 때만 개별 멈춤을 표시한다. 오프라인·요청 중·접수 불명일 때는 보내지 않으며, 복귀해 새 `hello.connectionId`를 받으면 원래 부모의 최신 스냅샷부터 다시 조회한다. `controlSessionId`를 통한 일반 세션 제어로 우회하지 않는다.
   - 격리 실서버(`af-desk-server`)와 실제 클라이언트(자동 시험·CI에서는 유료 호출 없이 대역 `claude` 스트림 바이너리 사용)에서 같은 부모 아래 병렬 자식 2개(`child1`, `child2`) 중 `child1`만 멈춘 뒤 창·화면을 다시 연다: `child1` 단독 `stop_task` 호출 1건 및 최종 `cancelled`, `child2` 최종 `completed`(형제 취소 0건), 부모 정상 종료(부모 취소 0건), 중복 전달 0건을 확인한다.
   - 다른 부모 세션 ID 요청 `404 subagent_not_found`(부작용 0건), 읽기 전용·권한 철회 `403 forbidden` / `401 unauthorized`(부작용 0건), `codex`·`agy` `controllable`/`controlId` 미노출 및 직접 호출 `409 subagent_not_controllable`(호출 0건), 전송 전 실행기 단절 `503 runner_unavailable`(호출·영속 기록 0건)을 확인한다.
   - 실행 중 동일 연결 중복 요청의 동일 `202` 반환(추가 호출 0건), 동시 두 연결 경합의 1건 접수 + 나머지 `409 subagent_stale`, 취소·자연 종료·실패 뒤 재요청의 `409 subagent_stale` 및 종료 결과 보존, `unknown` 뒤 재시작·재연결의 `409 subagent_stale` 및 새 `controlId` 미발급을 확인한다. 이 증거가 없는 제공자는 관찰 전용이다.

### 33.2 하위 에이전트 제목·상태·끝 요약 저장 규칙 (#3266)

하위 에이전트가 쓴 전체 글과 생각 과정은 저장하지 않는다. 서버는 하위 작업 항목에 제목(description), 상태(status), 종료 요약(summary)만 저장하며, 턴의 KnownSecrets와 패턴 가리기를 적용한 뒤 240자를 넘으면 끝에 '…'을 붙여 보낸다. 화면은 서버가 준 값만 표시하고 길이로 잘림을 짐작하지 않는다.

---

### 33.3 제공자 팀의 상태를 읽는 곳 (`#4987`, 읽기 전용 `agy` 턴의 기록 폴더만 구현 전)

제공자마다 파일 하나가 아래 표를 읽어 §33 7항의 항목으로 바꾼다. CLI가 보낸 신호와 로컬 기록만 읽고 모델을 부르지 않는다. `AFDESK_B_OFF=1`이면 읽지 않고 `liveSubagentStream: false`를 낸다. 지울 조건은 ADR-0041 §7.4다.

| | `agy` 1.6.7 | Claude 2.1.358 | Codex 0.180.0 | Grok 2.0.30(ACP) |
|---|---|---|---|---|
| 팀원이 생김 | `members.json` | `task_started`의 `local_workflow`, `local_agent` | `collab_tool_call`의 `receiver_thread_ids` | `subagent_spawned` |
| 움직임 | 팀원 `transcript.jsonl`의 늘어난 줄 | `task_progress`의 `state` | 팀원 기록. `app-server`는 스레드 알림 | 답 완료 신호 |
| 끝 | 턴이 정상으로 끝남. 마지막 줄이 `CANCELED`면 취소 | `task_notification` | 팀원 기록의 `task_complete` | `subagent_finished` |
| 결과 | 팀원의 마지막 글 | `local_workflow`는 `resultPreview`. `local_agent`는 팀원이 부른 `SubagentHandback`의 `message` | 팀원의 마지막 글 | `output` |
| 팀원 토큰 | `transcript.jsonl` | `subagents/**/agent-*.jsonl` | `token_count`. `app-server`는 누적 알림 | 도는 중에는 정확한 값이 없음 |

| 본 것 | `status` | `waiting` · `unconfirmed` |
|---|---|---|
| 일하는 중 | `in_progress` | 없음 |
| 차례, 승인, 한도를 기다림 | `in_progress` | `turn`, `approval`, `usage_limit` |
| 끝 신호. `agy`는 쉬는 팀원이 있는 채 턴이 정상으로 끝남 | `completed` | 없음 |
| 오류로 끝남. 한도에 걸린 채 턴이 끝남 | `failed` | 없음 |
| 멈춤 신호. 팀원 기록의 `turn_aborted`. 턴이 멈추거나 서버가 다시 시작됨 | `cancelled` | 없음 |
| 읽지 못하거나 모르는 형식인 채 턴이 끝남 | `cancelled` | `unconfirmed: true` |

- **`agy`의 팀원 활동을 리더와 나눈다.** 도구 호출의 ID가 `<팀원 대화 UUID>:call_<숫자>`면 그 팀원 것이고, `call_<숫자>`면 리더 것이다. 팀원의 호출은 승인이 필요한 것만 ACP로 온다. 나머지 활동과 상태는 기록 파일에서만 읽는다.
- **`agy` 리더의 토큰은 도는 중에도 보인다.** `_meta.antigravity.turnUsage`를 읽는다. 모델을 부르지 않는다. 한 턴에 요청이 여러 번이면 덮어쓰지 않고 더한다.
- **`agy`의 `phase`와 `KILLED`는 쓰지 않는다.** `phase`만으로 끝을 판단하지 않는다. `phase`는 끝나도 `RUNNING`이고, 리더는 일을 마친 팀원도 `KILLED`로 바꾼다. 마지막 답이 있으면 완료다. 강제로 끝난 뒤에는 `members.json`의 `wake_mode`도 계속 `working`이라 일하는 중이나 끝의 근거로 쓰지 않는다.
- **종료 이유만으로 성공이라고 하지 않는다.** 팀 명령을 보낸 턴에서 본 팀원이 0명이면 `팀원 없이 끝났어요.`를 보이고 팀 결과로 적지 않는다. 앞 턴에만 움직인 팀원은 세지 않는다. 기록을 읽지 못한 팀원이 있으면 0명이라고 하지 않는다. `agy`는 팀을 만들지 못해도 `end_turn`을 보낸다.
- **이어 한 Claude의 첫 신호는 답이 아니다.** 끊긴 팀은 `task_notification`의 `status: stopped`, `reason: unfinished_at_resume`로 온다. 그 작업의 팀원을 `cancelled`로 둔다. 바로 뒤에 `num_turns: 0`이고 사용량이 0인 빈 `result`가 하나 온다. 이것을 새 턴의 답, 사용량, 입력을 닫는 신호로 쓰지 않는다.
- **Claude의 빈 `result`는 앞의 답을 지우지 않는다.** 팀원의 보고에 이미 답한 뒤에도 `num_turns: 0`, `origin.kind: task-notification`인 빈 `result`가 마지막에 온다. 그 전에 받은 답을 턴의 답으로 둔다.
- **Claude `local_agent` 팀원의 이름은 시작할 때의 `description`이다.** `task_progress`의 `description`은 지금 하는 일이라 이름을 바꾸지 않는다. 카드의 ID는 `tool_use_id`, 기록 파일의 ID는 `task_id`다.
- **거절 뒤 답 없이 끝난 턴은 실패다.** 사람이 승인을 거절한 뒤 `agy`가 글 없이 `end_turn`으로 끝나면 `tool_denied`로 실패 처리하고 `명령이 거절되어 멈췄어요.`를 보인다(`#5111`). 서버 규칙이나 승인 시간 초과로 거절된 뒤 글이 없으면 `empty_cli_response`로 실패 처리한다. 두 경우 모두 모델을 다시 부르지 않고, 대화를 이어 갈 세션 표시는 남긴다. 그 턴에 받은 글이 있으면 그 글을 답으로 남기고 완료한다.
- 리더(`coordinator`)는 팀원 수에 넣지 않는다. `monitor`와 `narrator`는 역할을 적어 카드에 보이고 사용량에 넣되 팀원 수에는 넣지 않는다.
- 팀이 있을 때만 5초마다 늘어난 부분을 읽는다. 끝나지 않은 줄은 다음에 읽는다. 턴을 닫기 전에 마지막으로 한 번 읽고, 그때 바뀐 상태와 토큰도 카드에 적는다. 읽다가 깨진 줄을 만나면 그 턴에는 그 기록을 더 읽지 않고, 먼저 본 끝 신호도 쓰지 않는다.
- 그 턴의 리더와 명단에 있는 팀원의 기록만 연다. ID의 모양을 검사하고 심볼릭 링크를 따라가지 않는다. 결과 위치의 폴더 부분도 같다. 그래서 CLI 설정 폴더가 심볼릭 링크면 카드는 보이지만 결과 위치는 적지 않는다.
- **기록은 턴마다 자기 구간만 쓴다.** 한 팀원의 기록 파일은 여러 턴 동안 이어진다. 결과 위치(`result`)에 그 턴의 시작과 끝 바이트 위치(`start`, `end`)를 함께 적는다. 시작은 같은 파일을 쓴 앞 항목의 `end`이고, 앞 항목이 없으면 `0`이다. `agy`는 턴을 시작할 때의 파일 끝이다. 카드의 토큰과 원문은 이 구간에서만 읽는다. 멈춘 턴은 중단 제한 시간(기본 600ms) 안에 CLI가 끝나기를 기다린 뒤 `end`와 토큰을 맞춘다. 다음 턴은 앞 턴이 이 일을 마친 뒤에 시작 위치를 읽는다. 제때 마치지 못하면 그 턴은 팀원 기록을 읽지 않는다. 위치를 적지 못한 팀원은 앞 구간을 알 수 없어 처음부터 센다.
- **결과는 요약과 위치만 저장한다.** DB에는 가린 요약 240자(§33.2)와 결과 위치를 적는다. 원문은 `GET /api/sessions/:id/items/:itemId/output`이 권한을 확인하고 CLI 기록에서 읽어 비밀을 가린 뒤 준다. 이 경로는 `tool_call`과 `subagent`를 받는다. 원문은 1 MiB에서 자르고 `truncated`와 `outputBytes`로 알린다. 기록이 지워졌거나, 적어 둔 `end`보다 짧아졌거나, 위치를 모르거나, `AFDESK_B_OFF=1`이면 `404 output_gone`이다.
- 게시판 글과 팀의 계획 파일은 저장하지 않는다(§33.2).

**읽기 전용 `agy` 턴의 기록 폴더(설계, 구현 전).** 지금 샌드박스는 팀 폴더를 만들지 못하게 막아 팀원이 0명이 된다. 샌드박스를 더 열지 않고, 승인도 건너뛰지 않는다. `--gemini-dir`로 `agy`의 데이터 폴더만 그 턴의 임시 폴더로 옮긴다. 승인 검토 턴이 이미 같은 인자를 쓴다(`server-rs/crates/af-desk-server/src/agy_acp.rs:6214`).

1. 턴이 끝나면 명단, 상태, 토큰, 결과를 DB에 적고 폴더를 지운다. 강제 종료로 남은 폴더는 서버가 시작할 때 먼저 읽어 같은 값을 적는다. `이어 하기` 단추가 남은 동안에는 폴더를 지우지 않는다. 새 말을 보내거나 대화를 보관하거나 삭제하면 지운다. 이어 한 턴은 같은 폴더를 쓴다. 리더의 대화는 이 폴더로 이어진다(ADR-0041 §7.2).
2. 이 턴의 지침에 셸 명령 대신 파일 읽기 도구를 쓰라고 적는다(Class B). 읽기 전용은 셸 명령을 내용과 상관없이 거절하고, 거절 한 번에 턴이 끝난다.
3. 새 폴더에는 사용자의 `agy` 설정, 스킬, `GEMINI.md`가 없다. 필요한 것만 서버가 넣는다.

## 34. 발화 출처 검색·이번만 인용·지속 승인 기억 (`#997` CR0 권장안 A)

이 절은 이전 대화의 사람 원문을 권한·원문 판 검증 아래 이번만 인용(CR1)하거나 사용자 명시 승인으로 지속 기억(CR2)에 저장·회상하는 계약이다(소유자 승인 `#797#issuecomment-7665281267`, `#997` CR0 §4.2 권장안 A). `#1007`(§35 빈 대화 시작 카드)과 혼합하지 않는다.

1. **발화자 필터 검색 (`GET /api/search/transcripts`).**
   - 기존 `role`(`pm` | `agent` | `orchestrator`), 정렬, 페이지 커서를 유지한다.
   - 선택 쿼리 파라미터 `speaker=owner`를 추가해 `items.kind = 'user_message' AND json_extract(items.data, '$.input.origin') = 'owner'`인 소유자 직접 발화만 조회한다.
   - 호출자 권한·소유자·프로젝트·공개범위(`visibilityScope`) 검사를 통과한 뒤에만 검색 건수와 발췌문을 반환한다.
2. **단건 원문·원문 판 조회 (`GET /api/sessions/:sessionId/items/:itemId/source`).**
   - 기존 `tool_call` 전용 `/output`과 분리한다.
   - 호출자 권한, 퍼지/삭제 여부, `origin = 'owner'`를 재검사한 뒤 전체 UTF-8 원문(`text`), `speakerOrigin`, 프로젝트/세션/스레드 메타, `visibilityScope`, `contentRevision`(정수), `contentSha256`(64자 hex), `createdAt`, `updatedAt`을 반환한다.
3. **이번만 인용(CR1)과 지속 승인 기억(CR2) 분리.**
   - **이번만 인용 (`POST /api/sessions/:id/messages`의 선택 필드 `quoteRefs`):** 클라이언트는 `{ sessionId, itemId, contentRevision, contentSha256 }` 참조와 `clientMessageId`만 보낸다(클라이언트가 넘긴 원문 텍스트는 신뢰하지 않는다). 전송 직전 Rust 서버가 계정, 원본 읽기 권한, 대상 쓰기 권한, 공개범위, 철회 여부, 원문 판(`contentRevision`·`contentSha256`)을 재검증한다. 이번만 인용은 지속 승인 기억으로 자동 승격하지 않는다(`promotedToMemory: false`).
   - **지속 승인 기억 (`POST /api/recall/memories`, CR2):** 동일 `<home>/agentflow.db`에 승인자(`approvedBy`), 원본 참조(`sessionId`, `itemId`, `contentRevision`, `contentSha256`), 범위(`projectId`, `targetKind`, `visibilityScope`), 승인 시각(`approvedAt`), 상태(`active` | `revoked` | `superseded` | `invalidated`), 대체 관계(`supersedesId`)를 저장한다.
4. **`clientMessageId` 멱등 키 충돌 검사.**
   - 기존 `clientMessageId`를 재사용한다.
   - 같은 `(session_id, clientMessageId)`에 본문·인용 참조(`quoteRefs`)·이번 요청 기억 제외(`excludeMemoryIds`, 정렬·중복 제거 후 비교)·승인 범위가 완전 일치하면 `200 duplicate: true`로 기존 결과를 반환한다.
   - 하나라도 다르면 `409 idempotency_key_conflict`로 거절하고 기존 행을 변경하지 않는다.
5. **격리 입력 · 예산 · 자동 자르기 금지 · 결정적 주입 순서.**
   - 인용·승인 기억 원문은 역할이 분리된 비신뢰 참고 데이터 구역(`untrusted_reference_data`)으로만 주입한다. 최신 명시 지시가 항상 우선하며, 과거 문구로 도구 권한·실행·승인을 부여하지 않는다.
   - **이번만 인용 예산 초과:** 자동 자르기를 금지하고 `422 recall_budget_exceeded`로 거절한다.
   - **지속 승인 회상(CR2):** 새 세션의 첫 요청에만 재검증을 통과한 항목을 예산 안에서 중복 없이 결정적 순서(고정 항목 → 최신 `approvedAt` → `memoryId` 오름차순)로 1회 주입한다. 임시 대화·세션 재개·인계·재시도에서는 주입하지 않는다. 선택 필드 `excludeMemoryIds`로 이번 요청 한정 제외를 허용한다.
6. **오류 코드 · 범위 차단 · Fail-Closed.**
   - `409 source_revision_mismatch`(원문 변경·판 불일치), `404 source_item_not_found`(삭제·퍼지·미존재), `409 approval_revoked`(승인 철회), `409 idempotency_key_conflict`(키 충돌), `403 cross_scope_recall_forbidden`(타 프로젝트·타 봇·타 공개범위 및 **개인 세션 → 공유 방 승격 전면 불허**), `422 recall_budget_exceeded`(예산 초과), `403 recall_permission_denied`(권한 상실), `503 capability_unavailable`(기능 비활성).
   - 오프라인·서버 단절·권한 불명 상태에서는 fail-closed로 차단하며 캐시 기반 전송을 금지한다.
7. **원문 없는 감사 로그.**
   - 식별자(`auditId`, `actor`, `action`, `sourceSessionId`, `sourceItemId`, `memoryId`, `targetSessionId`, `clientMessageId`), 시각(`at`), 결정(`allow` | `deny` | `revoke` | `invalidate`), 사유 코드(`reasonCode`)만 기록한다. 원문·발췌문·토큰을 로그·이슈·푸시 알림에 기록하지 않는다.
8. **`§28` 기능 표지 분리, 정적/조건 게이트 구분 및 CR2 차단 조건.**
   - `sessions.conversation_quote`(CR1)와 `sessions.approved_recall`(CR2) 두 표지로 분리 등록한다(둘 다 기본 `Unavailable(Disabled)`, `NotBuilt == 0` 래칫 준수).
   - **정적 라우트 게이트 vs 핸들러 조건 게이트 분리 (§28):** 신규 전용 경로(`GET /api/sessions/*/items/*/source` → `sessions.conversation_quote`, `/api/recall/memories`·`/api/recall/memories/**` → `sessions.approved_recall`)만 §28 정적 라우트 게이트에 묶는다. 기존 공용 경로인 `GET /api/search/transcripts`와 `POST /api/sessions/:id/messages`는 정적 라우트 게이트에 묶지 않고 핸들러 조건 게이트로 처리해, `GET /api/search/transcripts`는 `speaker`가 지정된 경우에만 `sessions.conversation_quote`로, `POST /api/sessions/:id/messages`는 `quoteRefs`가 지정된 경우에만 `sessions.conversation_quote`로·`excludeMemoryIds`가 지정된 경우에만 `sessions.approved_recall`로 `503 capability_unavailable`(`capability`·`reason` 포함)를 반환한다(해당 파라미터·필드 미지정 일반 검색·채팅은 비활성 상태에서도 정상 동작).
   - **`#816`(`#968`)과 `#817`(`#993`, §26.4 오프라인 복원 잠금·`bot_memory_tombstones` 철회 우선 보존 포함)이 모두 해결·`main` 병합·재검증되기 전까지 `sessions.approved_recall`(CR2)을 켜지 않는다.**
9. **모바일 구버전·원격 호환.**
   - `POST /api/sessions/:id/messages`의 `quoteRefs`·`excludeMemoryIds`는 선택 필드로 유지해 구버전 모바일의 일반 전송을 깨지 않는다.
   - `mobile:readonly`는 검색과 단건 원문 조회만 허용하고, 인용 전송·지속 기억 목록·단건 조회·승인·철회는 모두 `403 forbidden`으로 거절한다(§7.6). 구버전 서버(`capabilities` 부재)나 오프라인에서는 클라이언트가 인용·기억 변경 전송을 막고 원인을 표시한다.
10. **지속 승인 기억 와이어 형식 (CR2, `#999`).** `sessions.approved_recall`이 꺼져 있으면 아래 경로는 모두 `503 capability_unavailable`이고 행·제공자 호출을 만들지 않는다.
   - `GET /api/recall/memories?projectId=&excludeMemoryIds=a,b` → `200 { items: Memory[], nextSession: { memoryIds, skipped: [{ memoryId, reasonCode }], totalBytes } | null }`. `nextSession`은 `projectId`가 있을 때만 채운다. 미리보기 재검증에서 생긴 상태 정정(`invalidated` 등)은 저장해 `items`와 일치시킨다. `excludeMemoryIds`는 64개·항목당 200자 상한과 빈 항목 거절을 메시지 본문과 같은 규칙으로 검사한다(`a,,b`는 `400`).
   - `POST /api/recall/memories` 본문 `{ sessionId, itemId, contentRevision, contentSha256, pinned?, supersedesId?, targetKind?: "new_session" }` → 신규 `201`, 동일 원문 재승인 `200` `{ memory: Memory, duplicate, supersededId }`. 렌더링한 단일 항목이 회상 예산(16KiB)을 넘으면 승인 시점에 `422 recall_budget_exceeded`로 거절한다.
   - `GET /api/recall/memories/:memoryId` → `200 { memory: Memory }` · 없으면 `404 recall_memory_not_found`.
   - `POST /api/recall/memories/:memoryId/revoke` → `200 { memory: Memory, alreadyRevoked }`. 철회 경로는 이 하나뿐이며 `DELETE` 별칭을 두지 않는다.
   - `Memory` = `{ memoryId, approvedBy, sourceSessionId, sourceItemId, contentRevision, contentSha256, projectId, targetKind, visibilityScope, pinned, approvedAt, status, supersedesId, statusReason, updatedAt }`(원문 미포함).
   - `POST /api/sessions`(첫 턴 포함)와 빈 세션의 첫 `POST /api/sessions/:id/messages` 응답은 회상 계획에 든 항목이 있을 때 `plannedMemoryIds: string[]`를 더한다. 같은 `clientMessageId` 재전송(`duplicate: true`) 응답에도 같은 `plannedMemoryIds`를 싣는다. 이는 계획이며 실제 주입은 첫 턴의 첫 실행 프롬프트에만, 작업 폴더 쓰기 임대를 얻은 직후 재검증해 1회 일어난다. 재시드·자동 재시도·Claude 권한 모드 대체 실행·장애 조치와 대기열에서 꺼내 실행하는 모든 턴에는 기억 없는 프롬프트를 쓴다. 주입과 전달 감사는 실행마다 기능 활성화·캐시된 권한 모드 대체 여부·기억 없는 전송 유무를 한 번만 읽어 고정한 계획으로만 정한다. 대체가 첫 실행부터 적용되거나 기억 없는 전송이 없으면 기억을 싣지 않고 `memory_recall_deliver` 거부 감사(`memory_fallback_withheld`)만 남긴다. 회상 계획은 `/messages` 동작에만 하며 `steer`로 바뀐 `send-now`·끼어들기에는 하지 않는다. 재전송 응답의 `plannedMemoryIds`도 세션이 요청자 범위 안일 때만 싣는다. 기억만 있는 첫 턴은 이번만 인용과 달리 1회 격리하지 않으므로 프로바이더 재개 토큰을 그대로 저장한다(기억은 그 대화의 첫 입력으로 남는다).
   - 회상 대상 세션은 소유자 직접 시작(`startedBy.kind = "user"`)이고 부모·분기·인계 출처가 없는 첫 턴이어야 한다. 이번 요청의 `quoteRefs`가 가리키는 원본과 같은 기억은 `quoted_this_request`로 건너뛴다.
   - 모바일 토큰의 `allowed_project_ids`가 비어 있지 않으면 목록은 `projectId`가 필수이고, 목록·단건·승인·철회 모두 기억 또는 원본의 프로젝트가 그 안에 있어야 하며 아니면 `403 cross_scope_recall_forbidden`이다. 세션 생성과 첫 `/messages`도 세션 프로젝트가 범위 밖이면 회상을 계획하지 않는다. `mobile:readonly`는 인증 단계에서 `/api/recall/memories/**` 전체(GET 포함)를 `403 forbidden`으로 거절한다. 호출자 종류·모바일 범위로 거절한 요청은 감사 행을 포함해 DB를 바꾸지 않는다. `mobile:*` 호출자의 범위는 인증된 `cds_` 토큰을 다시 검증해 얻으며, 토큰이 없거나 검증 결과의 범위가 호출자와 다르면 기억·감사·원본 조회와 세션 생성·메시지 경로 모두 데이터를 읽기 전에 `401 unauthorized`로 끝난다.
   - 기능이 꺼져 있으면 `excludeMemoryIds` 필드가 있기만 해도(빈 배열 포함) `503 capability_unavailable`이며 감사 행을 남기지 않는다. 거부 감사에는 조회에 성공한 원본 식별자만 기록한다. `GET /api/recall/audit`는 `mobile:*` 호출자에게 세션·기억이 모두 허용 프로젝트 안인 행만 보이고, `mobile:readonly`에게는 지속 승인 기억 행(`memoryId`가 있거나 `memory_*` 동작)을 숨긴다.
   - `untrusted_reference_data` 구역 안의 URL은 `WebFetch` 허용이나 웹 검색 활성화 같은 도구 권한 판단에 쓰지 않는다(§34.5). 도구 권한은 현재 요청 입력으로만 정한다.
   - 상태와 철회 기록(`bot_memory_tombstones`, 무효화 1 < 대체 2 < 철회 3)은 더 강한 쪽을 우선한다. 옛 백업을 복원해도 더 강한 기록이 이긴다.

---

## 35. 빈 대화 시작 카드와 이어서 확인할 이슈 최소 계약 (`#1007` SC0·SC1)

이 절은 첫 메시지 전송 전 빈 대화 화면에서 사용법·예시와 명시적으로 연결된 열린 이슈를 안전하게 보여 주는 읽기 전용 최소 계약이다(소유자 승인 `#797#issuecomment-7665281267`, `#1007` SC0·SC1). `#997`(§34)의 이전 발화 인용·지속 기억 계약과 혼합하지 않는다.

1. **최소 공개 조회 API 및 기능 표지.**
   - 엔드포인트: `GET /api/projects/:id/starter-issues?limit=3`(읽기 전용, `limit` 최대 `3` 고정).
   - 기능 표지(§28): `CapabilityId::SessionsStarterIssues`(`"sessions.starter_issues"`, `GET /api/projects/**/starter-issues`).
   - 최소 응답 스키마(본문 `body`·댓글 `comments`·대화 발화 `items`·HTML **0건**):
     ```json
     {
       "status": "ok | stale | unlinked | sync_failed | never_synced",
       "repo": "owner/repo | null",
       "syncedAt": "RFC3339 | null",
       "staleAfterSec": 900,
       "items": [
         {
           "repo": "owner/repo",
           "number": 42,
           "title": "plain text (control chars stripped, max 140 chars)",
           "reasonKind": "needs_confirmation | failed_work | linked_open",
           "lastActivityAt": "RFC3339",
           "latestSessionId": "string | null",
           "latestSessionTitle": "string | null",
           "linkedSessionCount": 1
         }
       ]
     }
     ```
   - 읽기 전용 이슈 상세 보기는 기존 단건 엔드포인트(`GET /api/projects/:id/github/issues/:number`)와 분리한다.
2. **연결·권한·저장소 판정 (Rust 단일 진실).**
   - `project.archived_at IS NULL`이고 `project.github`가 명시 연결된 저장소만 인정한다(`.git/config` 폴백 제외). `disconnect_project_github` 이후 `project.github == null`이면 과거 SQLite 캐시가 남아 있어도 반드시 `status: "unlinked"`와 `"items": []`를 반환한다.
   - 1차 연결 원천은 **명시적으로 연결된 세션**(`sessions.project_id == :id`이고 `sessions.issue`가 `(repo, number)` 일치, 합성 `issue.invalid` URL 제외)으로 고정한다. 세션 제목이나 브랜치명의 `#번호` 문자열 추정은 금지한다.
   - 작업 항목 링크(`factory_items` 등)는 **같은 저장소(`repo` 일치)·호출자 권한·명시적 연계가 모두 입증될 때만** 후보에 포함한다.
   - 개별 이슈 필터: `github_issues.state == 'open'`이고 `github_issues.synced_at >= github_sync_state.last_sync_at`(직전 성공 동기화 배치에서 확인된 열린 이슈)만 후보에 포함한다(이 조건은 프로젝트 전체 `stale` 판정이 아니라 개별 이슈 필터다).
3. **추천 사유 · 정렬 (Rust 단일 정렬, SQLite `inbox_items` vs `§20.3` 메모리 `af:` 합산 분리).**
   - 1순위 `needs_confirmation`: 동일 `session_id`에 열린 확인 요청(SQLite `inbox_items.status = 'open'`, `kind IN ('approval','question','spec_approval','setup_change','triage')`).
   - 2순위 `failed_work`: 아래 두 출처 가운데 하나 이상에 해당하는 열린 확인된 실패(이슈가 열려 있다는 이유만으로 실패로 표시하지 않는다):
     - **SQLite `inbox_items` 및 세션 상태:** 동일 `session_id`의 `inbox_items.status = 'open'` AND `kind IN ('run_failed','cleanup_failed','conflict')`, 또는 해당 세션·최근 턴의 확인된 실패.
     - **`§20.3` 서버 메모리 계산 `af:` 항목 (`AfAttachReadView`):** `attach_failed`·`attach_stalled`·sterile-git `conflict`는 `§20.3`에 따라 SQLite `inbox_items`에 저장하지 않으며(`session_id: None`), 서버 메모리 `AfAttachReadView`의 열린 항목을 `(project_id, run/cardKey)`(연결된 세션·`factory_items`의 `af_run`/`cardKey` 대조)로 메모리에서 합산해 반영한다(`AFDESK_B_OFF=1` 시 Class B `attach_failed`·`attach_stalled`는 0건, Class A `conflict`는 유지).
   - 3순위 `linked_open`: 그 밖의 명시 연결 열린 이슈.
   - `(repo, number)` 단위로 중복 병합(더 높은 사유 우선순위·최신 `lastActivityAt`·`linkedSessionCount` 합산) 후 `reasonRank ASC, lastActivityAt DESC, number DESC` 순으로 최대 3건을 반환한다.
4. **상태·신선도·조회 비용 경계.**
   - **`status != "ok"` 시 서버 `"items": []` 강제:** `stale`·`sync_failed`·`unlinked`·`never_synced` 어느 경우에도 서버는 반드시 `"items": []`를 반환한다(클라이언트 숨김에만 의존하지 않는다).
   - `unsupported`(`capabilities.schema != 1`, `sessions.starter_issues` 미지원/`unavailable`, 또는 HTTP `404`/`501`/`503 capability_unavailable`): 사용법·예시만 표시하고 폴링하지 않으며 `GET /api/projects/:id/github/issues`로 우회 폴백해 자체 랭킹을 구현하지 않는다.
   - `sync_failed` / `unlinked` / `never_synced` / HTTP 오류: 오래된 캐시를 노출하지 않고(`"items": []`) 실제 0건(`ok`, `"items": []`)과 명확히 구분해 안내한다.
   - `stale`(`now - last_sync_at > staleAfterSec`, 기본 `900`초 = 15분; 프로젝트 단위 신선도만 판정하며 개별 이슈의 `synced_at < last_sync_at`은 2항 개별 이슈 필터로만 처리): 서버는 `"items": []`를 반환하고 클라이언트는 오래됨만 안내한다(자동 `gh` 동기화 금지, 수동 새로고침 링크만 선택 제공).
   - `ok` + `"items": []`: 예시와 사용법만 표시하며 가짜 이슈나 무관한 최근 열린 이슈로 채우지 않는다.
   - 조회 비용 상한: 새 대화 진입·프로젝트 전환·명시적 새로고침 시 로컬 SQLite 1회 조회(+ 서버 메모리 `AfAttachReadView` 읽기)만 허용한다. 목록 `GET` 중 `gh` CLI 서브프로세스 호출 0회, 본문/댓글/대화 발화 조회 0건, 유료 모델 호출 0회, 새 추천 원장/테이블 생성 0개, 주기 폴링 금지.
5. **전송 직전 재검증 · 초안/첨부 보호 · 인증 범위.**
   - 카드 클릭은 초안 채우기 또는 읽기 전용 상세 열기만 수행한다(전송·세션 생성·워크트리·승인·기억 생성 **0건**).
   - 초안이 비어 있고 첨부·IME 조합·충돌·전송·복구 중이 아닐 때만 표시·삽입하며, 기존 글·첨부·모델·권한·작업 위치를 보존한다. 이슈 제목은 일반 텍스트로만 렌더링하고(HTML·명령·외부 링크 실행 금지) 질문 초안에는 검증된 번호만 삽입한다.
   - 이슈 상세 열기와 질문 초안 **전송 직전**에 `(projectId, repo, number)`, `project.github`, `github_issues.state`, 권한을 재검증한다. 닫힘·삭제·이관·연결 해제·`403` 감지 시 추천 컨텍스트(`selectedIssueRef`)만 해제하고 재선택을 안내하며 **사용자의 일반 초안 글과 첨부는 보존**한다.
   - 프로젝트·호스트·프로필·권한 전환이나 잠금 시 요청 세대 토큰으로 늦은 응답을 폐기하고 이전 프로젝트 후보·미리보기를 즉시 비운다. 확정 `projectId`가 없는 봇은 조회를 생략한다.
   - 인증 범위: `local`, `ssh-attach`, `mobile:standard`, `mobile:readonly` 읽기 허용(`qa:node`·미인증 `401`/`403`). `mobile:readonly`는 사용법·이슈 읽기만 허용하고 전송·세션 생성 UI는 비활성 유지한다.

---

## 36. 언어 서버 공통 관리와 읽기 전용 브리지 (`afdesk_lsp`, `#1015` LS0)

이 절은 `ADR-0023` 승인 예외에 따라 Rust Desk 서버가 외부 언어 서버(LSP) 프로세스를 공통 관리하고 프로바이더 세션에 읽기 전용 브리지(`afdesk_lsp`)를 제공하는 경계다(소유자 승인 `#797#issuecomment-7665281267`, `#1015` LS0).

1. **아키텍처·삭제 경계 (`ADR-0014 §1.2` · `ADR-0023` · `§7.5`).**
   - Desk 서버(`server-rs/`)에 언어별 파서나 LSP 바이너리를 내장하지 않는다.
   - 외부 LSP 수퍼바이저와 읽기 전용 브리지 `afdesk_lsp`는 `AFDESK_B_OFF=1` 또는 `AFDESK_LSP_OFF=1` 단일 경계로 즉시 끌 수 있는 삭제 가능(Class B) 하네스로 격리한다(Unship 조건: `ADR-0023 §2.5`).
   - 기능 표지(§28): `lsp.manager`·`lsp.bridge`(기본 `Unavailable(Disabled)`, `NotBuilt == 0` 래칫 준수).
2. **5주체 경계.**
   - **`af`:** 소유·호출 0건, 원장·`run.done` 불간섭(§7.5).
   - **프로바이더 CLI (`claude`·`codex`·`agy`):** 턴별 읽기 전용 `afdesk_lsp`만 연결한다. `workspace/applyEdit`, rename, 명령 실행, 설치는 차단하며 `NoTools`·`UnattendedReject`에서는 미첨부한다.
   - **Desktop:** 로컬 소유자만 상태 조회·신뢰된 설치 승인·재시작을 수행한다. `ssh-attach`·모바일에서는 `/mcp`·`/api/files` 차단과 함께 비노출하며(§7.6), `mobile:readonly`는 부작용 0건이다.
   - **단일 Agent:** 세션의 `(project_id, canonical_worktree_root)`에 강제 결속하고 `estop=1` 시 즉시 거절·회수한다.
   - **Swarm (`AfWorker`):** 1차에서는 `AfWorker`에 미첨부 상태를 유지한다. 2차에서 슬라이스 워크트리 전용 읽기 브리지를 연결하려면 `swarm_board_model` 선행 모델 검토와 반례 0건 확인 후 별도 적용한다.
3. **기설치 우선 · 무인 자동 설치 금지 · SHA-256 검증 설치.**
   - 호스트에 이미 설치된 외부 LSP 실행 파일을 최우선 사용한다.
   - **무인 자동 설치는 전면 금지한다**(§23 동일 원칙; §32의 공급자 CLI 선택형 갱신 예외는 이미 설치된 공급자 CLI에만 적용하며 LSP에 확장하지 않는다).
   - 관리 설치는 ① 서버 내부 신뢰 경로가 생성한 설치 제안(§37 호스트 발행 경로, 모델 출력 카드의 설치 제안은 금지)과 ② 소유자 명시 승인(소유자·호스트·루트·정책 세대·배포물 SHA-256·만료형 일회 CAS 독립 DB 상태 대조) 및 ③ 다운로드 직후·실행 직전 64자 SHA-256 검증(§29 동일 fail-closed 원칙)을 모두 통과할 때만 허용한다.
4. **워크트리·유휴·메모리·프로세스 격리.**
   - `(language_id, canonical_worktree_root)`별로 별도 외부 프로세스를 띄우며 `..`·심볼릭 링크 탈출·보호 경로(`.git`/`.agent-flow`/자격증명·프로바이더 로그인 디렉터리)를 차단한다.
   - 인덱스는 워크트리 외부 전용 디렉터리(`0700`)에 두어 sterile-git 오염 0건을 유지하고, 워크트리·run 종결·서버 종료·`estop=1` 시 즉시 회수한다.
   - 유휴 종료(`active_requests > 0` 보호, 연결 0건 + 유휴 시간 경과 시 `shutdown` → `exit`(2초) → PGID TERM/KILL, singleflight 투명 재기동)로 서버 유휴 RSS 예산(`<= 24 MiB`)을 지킨다.
   - 인스턴스별 RSS 상한은 Kotlin `4 GiB`, 그 밖의 언어는 `1 GiB`로 둔다. 전역 RSS 상한은 Kotlin 인스턴스가 실행 중이거나 시작 중일 때 `5 GiB`, 그 외에는 `2 GiB`로 동적 적용하며, 동시 인스턴스 상한은 `4`개, 유휴 LRU 축출 기준은 전역 상한의 `80%`로 유지한다(`#1016` LS1, `#1883`).
   - 전역 예산 압력으로 정상 인스턴스를 축출할 때는 개별 OOM 누적 횟수를 올리지 않는다. 개별 상한을 `2`회 넘기면 서킷 브레이커를 열어 `503 lsp_degraded_oom`과 `Read`/`Grep`/`Glob` 폴백을 반환하고 `60`초 대기한다. 대기 시간이 지나면 시험 요청 `1`건(half-open probe)만 허용하며, 시험 요청이 개별 RSS 상한 이내로 정상 완료하면 누적 횟수를 초기화하고 실패하거나 다시 상한을 넘기면 대기 시간을 새로 건다.
   - Linux(등급 A)는 LSP 자식 `pre_exec`에서 자기 자신만 전용 LSP cgroup에 가입한다(남의 프로세스·`af` run cgroup 가입 금지). macOS(등급 D)는 `process_group(0)`과 안전한 자식 PGID 정리를 best-effort로 정직 표기한다.
5. **문서 일치 확인 (`POST /api/lsp/document/verify`, `#1020`).**
   - 요청은 `language`·`worktreeRoot`·`path`·`pid`·`documentVersion`·`contentSha256`만 받는다. `contentSha256`은 줄바꿈을 포함한 UTF-8 본문 전체의 SHA-256(소문자 16진수 64자)이다. 본문을 포함한 그 밖의 필드는 `400 invalid_lsp_request`로 거부하며 요청 값을 오류에 싣지 않는다.
   - 로컬 소유자 권한과 기존 워크트리·문서 경로 검사를 그대로 적용한다. `ssh-attach`·모바일에는 노출하지 않고, `lsp.manager`가 꺼져 있으면 `503`이다.
   - 서버는 실행 중인 언어 서버가 열어 둔 메모리 문서만 대조한다. 디스크 본문으로 대신하지 않으며, 언어 서버 실행, 문서 열기·동기화, 유휴 시간 연장은 각각 0건이다.
   - 프로젝트 루트·언어·언어 서버 PID·문서 판·본문 해시가 모두 같으면 `200`과 확인한 값을 같은 필드로 돌려준다. 실행 중인 서버나 열린 문서가 없거나, 동기화 중이거나, 하나라도 다르면 이유를 나누지 않고 `409 lsp_document_unverified`로 거부한다.
   - 언어 서버로 문서를 보내다 중단되면 서버가 가진 본문을 알 수 없으므로 그 연결을 비정상으로 표시하고 다시 쓰지 않는다.
   - Mac 클라이언트는 이 확인이 성공했을 때만 다른 파일로 이동한다. 확인 전후에 연결·세션·프로젝트·원본·대상을 다시 대조하고, 확인하려고 진단 요청이나 초안을 보내지 않는다. 같은 파일 안의 이동은 기존 검사를 유지한다.

---

## 37. A2UI Express 단일 작성·신뢰 컴파일 및 와이어 호환 계약 (`#1026` AX0)

이 절은 기존·신규 A2UI 사용처(세션 인라인, 1:1 봇 GenUI, 룸 `propose_next_actions`, `#996` 기억 승인·`#1006` 새 대화 추천·`#1018` 설치 카드 중 A2UI 표면 포함) 전체의 작성·컴파일·검증·와이어 호환·권한 경계다(소유자 승인 `#797#issuecomment-7665281267`, `#1026` AX0 공식 문법 보정안). 일반 네이티브 화면 전체를 A2UI로 강제 전환하지 않는다.

1. **공식 A2UI Express 단일 원본과 문법 보정.**
   - 모델 출력과 서버 고정 템플릿 모두 공식 A2UI Express(`<a2ui>…</a2ui>`, `a2ui.org/concepts/inference-formats/#express-vs-wire-json`)를 단일 원본으로 사용한다. `<a2ui-json>…</a2ui-json>`과 레거시 ```` ```a2ui ```` / ```` ```genui ```` 펜스는 기존 기록 수신·재생 호환 전용이며 신규 생성하지 않는다.
   - **`surface(...)` 강제 금지:** `<a2ui>` 안에서 별도 `surface(...)` 선언을 강제하지 않으며, 공식 첫 예제대로 `$/... = ...` 데이터 모델 바인딩과 `root = Card(...)`를 직접 허용한다(공식 첫 예제를 1차 호환 테스트 벡터로 채택한다). 저장소 독자 문법을 공식 Express로 명명하지 않는다.
   - **필수 검증 구문 및 제외 경계:** 위치 인자(생략 `_` 및 후행 생략 포함), **`action=Event(...)` 키워드 인자**, 중첩 목록(nested lists), 객체(objects), JSON Pointer 바인딩(`$/...`), 카탈로그 허용 검증식을 공식 문법 기준으로 검증한다. 임의 코드 실행·루프·동적 호출은 지원 제외 구문으로 fail-closed 거절한다. 기존 런타임 `@call` 평가기와 Express 컴파일러를 혼동하지 않는다.
2. **신뢰 컴파일 파이프라인 · 단일 카탈로그 · Class A/B 분리.**
   - 파이프라인: `Express 원본` → `af-protocol 신뢰 컴파일러·카탈로그/보안 검증(Class A)` → `표준 와이어 JSON(version: "1.0")` → `4개 클라이언트(Web·GPUI·Android·iOS) 네이티브 렌더러 및 action`. 화면별 직접 JSON 수기 작성, 화면별 별도 파서, 새 TS 코어 이중 구현을 금지한다.
   - 거부 목록은 4플랫폼 공통 최엄격 기준인 **6종(`Tabs`, `Modal`, `Map`, `Favicon`, `LinkCard`, `Citation`) + `AuthorityMimicry` + 금지 kind + 비밀 필드**로 통일한다. 코어 v1 카탈로그는 17종 컴포넌트로 고정한다. 새 카드는 이 17종을 자유롭게 짜 맞출 수 있다. 6종 kind(`form`, `choice_list`, `progress_group`, `table`, `preview_card`, `toggle_group`)는 이미 저장된 기록과 서버 고정 템플릿을 읽을 때 계속 받는다. GPUI 전용 3종(`Breakdown`, `Code`, `Markdown`)은 4플랫폼 승격 전까지 확장 카탈로그로 분리한다. 미등록 컴포넌트·함수, 손상·미완성 입력, 위조 action은 실행 **0건**으로 차단하고, 화면에는 6항의 순서로 내용을 남긴다.
   - `af-protocol` 컴파일러·카탈로그 검증은 Class A(영구), 모델용 Express 프롬프트·스킬(`skills/desk/a2ui-express`)은 Class B(`AFDESK_B_OFF` 격리, 프로바이더 네이티브 Express 지원 시 Unship)로 분리한다.
3. **프로토콜 버전 구분 (`v1.0` vs `v0.9.1`) 및 구 기록 재생 호환.**
   - **`v1.0` 표준 와이어:** 최초 `createSurface` 메시지 하나에 `components`와 `dataModel`을 함께 담을 수 있다(bundled `createSurface`). **`v0.9.1`의 최초 3-메시지 분리(`createSurface` + `updateComponents` + `updateDataModel`)를 `v1.0` 필수 조건으로 강제하지 않는다.**
   - **4클라이언트 리듀서 규칙:** Web·GPUI·Android·iOS 리듀서는 ① `v1.0` 단일 초기 `createSurface(components, dataModel)`, ② 후속 `updateComponents`/`updateDataModel`/`deleteSurface` 및 구 `v0.9.1` 3-메시지 시퀀스, ③ DB에 이미 저장된 평면 JSON 레코드(`items.genuiBlocks[]`, `bot_genui_blocks.block_json`, `p4_room_owner_cards.{options_json,evidence_json}`)를 마이그레이션 없이 읽기 전용 호환 어댑터로 모두 구분·수용한다.
   - 과거 대화 재열기·리플레이는 action 재발행·쓰기·승인 요청 **0건**을 보장하며, §26.8의 `file_line`·`conversation_ref`·`af_redact` 검증·마스킹 불변식을 컴파일 앞뒤에서 그대로 보존한다.
4. **호스트 발행 검증과 일회성 승인 분리 (`surfaceTrust` 단독 신뢰 금지).**
   - `surfaceTrust: "host_trusted"` 같은 페이로드 데이터 필드만 보고 신뢰·권한을 판정하지 않는다.
   - `#1018`(LS3 설치 제안) 등 권한·설치·기억 변경 동작이 연결된 카드는 ① **서버 내부의 실제 발급 주체(호스트 고정 Express 템플릿 경로 vs 모델 출력 경로 분리)**와 ② **서버 DB에 보관된 독립 승인 상태(소유자·호스트·루트·정책 세대·배포물 SHA-256·만료형 일회 CAS)**를 별도로 대조해 판정한다.
   - 모델 출력, 위조 페이로드, `mobile:readonly`는 설치·승인·권한 변경 **0건**(부작용 0건)으로 차단한다.
5. **카드가 할 수 있는 일.**
   - AI가 만든 카드의 단추는 고른 값과 적은 값을 그 대화에 답으로 보내기만 한다. 권한, 승인, 머지, 바깥으로 보내기, 설치를 실행하지 않는다.
   - 승인, 머지, 바깥으로 보내기 확인은 앱이 서버 값으로 그린다. AI가 만든 카드로 대신하지 않는다.
   - 단추 글의 금지어를 둘로 나눈다. `승인`, `허용`, `권한 부여`, `권한 허용`, `설치 승인`, `자동 설치`, `approve`, `allow`, `grant permission`, `install now`는 글 일부에 있어도 막는다. `확인`과 `confirm`은 단추 글 전체가 그 낱말이거나 `확인하기`, `확인했어요`, `확인함`, `confirmed`일 때만 막는다.
6. **그리지 못할 때.** 아래 순서로 하고, 내용을 말없이 버리지 않는다.
   1. 모르는 컴포넌트는 그 안의 글만 보인다. 그 컴포넌트의 action은 버린다.
   2. 카드를 해석하지 못하면 카드 안의 글을 보통 글로 보이고, 입력창으로 답하게 한다. 서버는 거부 코드를 기록에 남긴다.
   3. 4항과 거부 목록에 걸린 카드는 1과 2를 쓰지 않는다. "보여 줄 수 없는 카드예요" 한 줄만 보인다.
7. **네 앱이 똑같이 그리는 규칙.** 앱은 모델 이름과 프로바이더 이름을 읽지 않는다.
   - 고르기가 둘 이상이거나 칸이 화면 절반을 넘으면 장을 나누고 `1/2`를 적는다. 컴퓨터는 자리가 넓어 휴대폰보다 덜 나눈다. 묻는 순서와 답은 같다.
   - 질문 앞의 설명이 세 줄쯤을 넘으면 접고 `영상 3개와 설명 보기`처럼 무엇이 접혔는지 적는다.
   - 이전 장으로 돌아가도 고른 값과 적은 값이 남는다. 보내기는 마지막 장에서 한 번만 한다.
   - 그림, 영상, 소리, 큰 표는 작은 줄로 보이고 누르면 보기에서 연다.
8. **시험.** 네 앱은 같은 고정 예시 묶음(자유롭게 짠 카드 30장, 거부할 카드, 모르는 컴포넌트가 든 카드, 깨진 카드)으로 같은 결과를 낸다. 등록되지 않은 가짜 프로바이더가 낸 카드도 같은 결과여야 한다.
9. **인라인 시각 보고서(`render_report` · `report.v1`) 스키마·컴파일·표시 계약 (D17 S0).**
   - **MCP 도구와 수명 주기.** 로컬 루프백 서버 `afdesk_report`(§7.6)는 도구 `render_report` 1개만 제공한다. 입력 버전은 `version: 1`, 출력 스키마 ID는 `afdesk.inline-report/1`, MCP annotation은 `local_write(true)`다. 세션·턴·실행 시도는 서버가 현재 턴에 결속한다. 턴 상태는 `Pending → Open → Staged → Committed | Discarded`이며 `Open` 상태에서만 호출을 받는다. 성공 1회와 검증 실패 후 수정 1회만 허용한다. 같은 입력 재호출은 기존 성공 응답을 반환하고, 다른 입력 재호출은 `report_already_staged`로 거절하며, 검증 실패 후 수정 1회까지 소진한 추가 호출은 `report_retry_limit_exceeded`로 거절한다. 취소·실패·계정 전환·재시도 시 임시 보고서를 폐기한다.
   - **공통 응답 봉투.** `structuredContent`와 `content[0].text`에 동일한 `{schema, ok, error, data}` JSON을 반환한다. 성공은 `{"schema":"afdesk.inline-report/1","ok":true,"error":null,"data":{"state":"staged","sectionCount":N}}`, 실패는 `{"schema":"afdesk.inline-report/1","ok":false,"error":{"code":"...","message":"..."},"data":null}`이다. 오류 메시지에는 원본 비밀정보나 전체 입력을 넣지 않는다.
   - **입력 상한(`additionalProperties: false`).** 내부 MCP 계약의 제한된 JSON Schema 키워드만 쓰고 교차 필드·날짜 검증은 Rust에서 수행한다(`oneOf`, `$ref`, `pattern`, `format` 비의존).
     - `version`: 정수 `1` 고정.
     - `title`: 필수 문자열, 1~80자.
     - `source`: 필수 문자열, 1~120자. 에이전트가 제공한 일반 텍스트 설명이며 서버 검증 배지를 붙이지 않는다.
     - `asOf`: 선택 문자열, RFC 3339, 최대 35자(변동 수치는 필수). 앱이 원본을 보존한 채 현지화해 표시한다.
     - `kpis`: 선택 배열, 1~4개. 각 항목 `label`(1~40자), `value`(유한수, 절댓값 1조 이하), `unit`(1~16자), 선택 `baseline`(`value`와 동일 범위).
     - `comparison`: 선택 객체. `title`(1~80자), `unit`(1~16자, 단일 단위), `items`(2~8개; `label` 1~40자 중복 금지, `value` 0~1조).
     - `progress`: 선택 배열, 1~6개. 각 항목 `label`(1~40자), `current`(정수 0~10억), `total`(정수 1~10억).
     - `table`: 선택 객체. `columns`(1~6열, 열 이름 1~24자 중복 금지), `rows`(1~12행, 셀당 최대 96자).
     - 크기 상한: 전체 입력 compact UTF-8 JSON(`serde_json::to_vec` / `JSON.stringify` 기준) 최대 16 KiB(16,384바이트), 컴파일된 보고서 `genuiBlocks` 전체 compact UTF-8 JSON 최대 96 KiB(98,304바이트).
   - **교차 필드 불변식.** ① `kpis`, `comparison`, `progress`, `table` 중 하나 이상 필수. ② 중복 JSON 키·`NaN`·무한대·범위 초과 숫자 거절. ③ 진행률은 `current <= total`. ④ 표의 모든 행 길이는 `columns.length`와 정확히 일치. ⑤ 누락 수치를 `0`으로 대체하지 않는다. ⑥ 비교값이 모두 `0`이면 모든 `barBps`는 `0`. ⑦ 음수 비교값은 MVP에서 거절하고 표 사용을 안내한다. ⑧ 기준값(`baseline`)이 `0`이거나 없으면 증감률을 계산하지 않는다.
   - **결정론적 파생·계산 규칙.** 모든 블록 제목, 표 열 구성, 표시 비율, `barBps`(0~10000 정수, 10000=전체 폭)는 서버가 아래 공식으로 유일하게 계산한다. 앱은 표 문자열을 숫자로 다시 추측하지 않는다.
     - **블록 제목 파생:** 활성 섹션 수(`sectionCount`)가 `1`이면 `kpis`·`progress`·`table` 블록 제목은 `input.title`이다. `sectionCount >= 2`이면 `kpis`는 `"{input.title} — 핵심 수치"`, `progress`는 `"{input.title} — 진행률"`, `table`은 `"{input.title} — 세부 표"`다. `comparison` 블록 제목은 항상 `input.comparison.title`이다.
     - **KPI 표 열 구성:** `kpis` 항목 중 `baseline`이 하나라도 있으면 5열 `["지표", "값", "기준값", "차이", "증감률"]`을 쓰고, `baseline`이 없는 행의 `"기준값"`·`"차이"`·`"증감률"` 셀과 `baseline <= 0`인 행의 `"증감률"` 셀은 `"—"`로 채운다. 모든 `kpis` 항목에 `baseline`이 없으면 2열 `["지표", "값"]`을 쓴다.
     - **숫자·단위 셀 표기:** 불필요한 `.0`을 뺀 원래 숫자와 공백 1칸, 단위를 이어 쓴다(예: `"80 ms"`, `"1500 건/초"`, `"0 건"`).
     - **비교 막대 폭:** `maxValue == 0`이면 모든 항목 `barBps = 0`, 아니면 `barBps = round_half_up(value * 10000 / maxValue)`.
     - **진행률 폭·문자열:** `current == total`일 때만 `barBps = 10000`, `pctText = "100%"`, `isComplete = true`다. `current < total`이면 반올림으로 조기 `100%`가 나오지 않도록 `barBps = min(9999, floor(current * 10000 / total))`로 내림·상한 처리한다. `pctText`는 `barBps`를 `100`으로 나눈 값을 끝자리 `0` 없이 표기한다(`0/10` → `barBps: 0` → `"0%"`, `6/8` → `barBps: 7500` → `"75%"`, `999/1000` → `barBps: 9990` → `"99.9%"`, `9999/10000`·`99999/100000` → `barBps: 9999` → `"99.99%"`). `display`는 `"{current}/{total} · {pctText}"`다.
     - **KPI 차이·증감률:** `baseline`이 있으면 `delta = value - baseline`이다. `baseline > 0`일 때만 `deltaPct = round_half_up((value - baseline) * 1000 / baseline) / 10`(소수 첫째 자리)을 계산하며, 표 셀에는 부호와 소수 1자리(`"+50.0%"`, `"-33.3%"`, `"0.0%"`)로 적는다. `baseline`이 없거나 `0` 이하이면 `deltaPct` 키를 생략한다.
   - **고정 Express 컴파일과 `dataModel.report` 닫힌 스키마.** 공통 컴포넌트 17종·기본 종류 6종·`catalogId: "agentflow.a2ui.v1"`·`version: "1.0"`을 유지한다(새 최상위 `kind`나 새 컴포넌트 추가 없음). 서버는 정규화된 단일 데이터에서 `block.kind: "table"`과 `Card`/`Column`/`Row`/`Text`/`Divider`로 구성된 고정 A2UI Express 표 템플릿을 컴파일한다. `presentation: "report.v1"`은 서버만 부여하며 `blockId`/`surfaceId`는 기존 DB 경로(`{item_id}:{fence_index}`)를 유지한다. `a2ui.dataModel.report`는 `additionalProperties: false`인 닫힌 스키마다:

     | `role` | 공통 필수·선택 키 | 역할 전용 키 |
     |---|---|---|
     | `"kpi"` | `role`(필수), `source`(필수 string), `asOf`(선택 string, 미입력 시 생략) | `items`(필수 배열): `{ label: string, value: number, unit: string, baseline?: number, delta?: number, deltaPct?: number }` (`baseline` 미입력 시 `baseline`/`delta`/`deltaPct` 생략, `baseline <= 0` 시 `deltaPct` 생략) |
     | `"comparison"` | 위와 동일 | `unit`(필수 string), `barBps`(필수 int[], 0..10000, `items` 길이 일치), `items`(필수 배열): `{ label: string, value: number, barBps: int }` |
     | `"progress"` | 위와 동일 | `barBps`(필수 int[], 0..10000, `items` 길이 일치), `items`(필수 배열): `{ label: string, current: int, total: int, barBps: int, display: string, isComplete: bool }` |
     | `"table"` | 위와 동일 | 없음 |

     앱은 `comparison`·`progress` 막대를 그릴 때 `dataModel.report.items[]`와 `barBps[]`만 사용하며 `block.rows` 문자열에서 숫자를 다시 파싱하지 않는다.
   - **표시 순서·묶기·혼합 금지·구버전 대체.** `report.v1` 블록은 답변 본문 **위**에 표시한다. 도구 호출 1회가 만든 1~4개 블록은 화면에서 하나의 보고서 묶음으로 보여 준다. MVP에서는 한 답변에 보고서와 결정 카드를 섞지 않으며, 보고서 전용 턴은 `fenceIndex`를 0부터 연속 발급하고 본문 펜스 제거 대상에서 제외한다(모델이 같은 답변에 별도 A2UI 결정 블록을 작성하면 기존 결정 경로를 우선한다). 알 수 없는 `presentation`(예: `report.v2`)이나 알 수 없는 `role`을 받은 앱은 메시지를 버리거나 크래시하지 않고 `block.kind: "table"` 일반 표와 본문 문장으로 안전하게 대체한다. `presentation`이 `"report."`로 시작하면 대체 표도 본문 **위**에 배치하고, `presentation`이 없는 기존·결정 블록은 기존 위치 규칙(펜스 위치 또는 본문 아래)을 따른다.
10. **인라인 시각 보고서 보안·오류 코드·재생·Class A/B 경계 (D17 S0).**
   - **허용 금지 요소.** 실행 가능한 HTML·CSS·JS, 모델이 지정한 외부 URL·이미지·파일 경로, 보고서 내부 버튼·입력·이벤트·제출 콜백을 허용하지 않는다(각 0건). 위조 필드(`surfaceTrust`, `trustLevel`, `approvalId`, `approvalToken`, `action`, `status` 등), 승인·병합·설치·권한 화면 모방, 공식 비용·토큰 계량 모방은 즉시 차단한다.
   - **일반 데이터 셀 오탐 방지.** `authority_mimicry` 검사는 제목·권한 표시·동작 모방과 일반 데이터 문구를 구분한다. 일반 표 셀이나 라벨의 평범한 `"확인"` 같은 단어만으로 정상 보고서를 일괄 차단하지 않는다.
   - **검증 우선순위.** 먼저 실패한 항목의 오류 코드 1건을 반환한다: ① 기능 표지·턴 상태(`capability_unavailable` → `turn_closed`) → ② 전체 compact UTF-8 입력 16 KiB 상한(`report_too_large`, 셀·필드 개별 검사보다 먼저 수행) → ③ 재시도 소진(`report_retry_limit_exceeded`) → ④ JSON 구문·중복 키·`version`·알 수 없는 키·필수 필드·빈 보고서(`invalid_report`) 및 위조 권한 필드(`authority_mimicry`) → ⑤ 비밀정보·권한 화면 모방(`sensitive_content` → `authority_mimicry`) → ⑥ 섹션별 수치·교차 필드(`invalid_progress` / `invalid_comparison` / `invalid_table` / `invalid_report`) → ⑦ 동일 턴 중복 내용(`report_already_staged`) → ⑧ Express 컴파일·카탈로그 검증(`report_compile_failed`) 및 컴파일 결과 96 KiB 초과(`report_too_large`).
   - **오류 코드(12종, 닫힌 집합).** `invalid_report`(필수 필드 누락·알 수 없는 필드·빈 보고서·중복 키·형식 위반), `invalid_progress`(분모 0·`current > total`·범위 초과), `invalid_comparison`(음수·중복 라벨·유효하지 않은 숫자·항목 수 위반), `invalid_table`(열 개수 불일치·중복 열 이름·크기/개수 위반), `report_too_large`(입력 16 KiB 또는 컴파일 결과 96 KiB 초과), `authority_mimicry`(위조 권한 필드·권한 화면/동작 모방), `sensitive_content`(비밀정보·자격증명 포함), `report_compile_failed`(Express 컴파일·카탈로그 검증 실패 시 일반 본문 유지), `report_already_staged`(다른 내용으로 중복 생성 거절), `report_retry_limit_exceeded`(검증 실패 후 수정 1회 재시도까지 소진), `turn_closed`(취소·종료된 턴 호출 거절), `capability_unavailable`(`sessions.inline_reports` 비활성 시 본문 유지).
   - **재생 멱등성과 빈 본문 대체.** 과거 대화 재열기·중복 `agent.item.completed` 이벤트 재생은 읽기 전용으로 같은 보고서를 정확히 1회만 그리며, 도구 재호출·`bot_approvals` 생성·`af` 상태 변경은 0건이다. 어시스턴트 본문(`text`)이 비어 있으면 서버가 검증된 보고서 데이터에서 짧은 대체 결론 문장을 생성해 모바일(Android·iOS)의 빈 메시지 폐기를 막는다.
   - **Class A / Class B 분리 및 Unship 조건 (`ADR-0002` §2.3).** 영구 코어(Class A)는 구조화 데이터 계약, 수치·크기·필드 검증, 권한 위조·비밀정보 차단, Express 컴파일·카탈로그, 저장·재생·식별자, 4앱 기본 UI다. 삭제 가능 보완(Class B)은 자율 호출 유도 문장(도구 설명·짧은 턴 지침), 호출 예시·선택 스킬, 프로바이더별 MCP 연결 보완, 호출 실패 시 수정 유도, 선택적 의도 탐지, 모델별 임시 호환 처리다. Class B는 `AFDESK_B_OFF=1`로 끌 수 있으며, 꺼져도 기존 저장 보고서의 검증·표시는 유지한다. 프로바이더가 같은 데이터 계약을 기본 출력으로 안정적으로 생성하고 4앱 회귀 시험을 통과하면 Class B를 삭제(Unship)한다.
11. **호스트 신뢰 비밀 값 요청(`secret_request`) 및 암호화 보관 계약 (`#1026` · `§37.11`).**
    - **기존 평문 차단 보존.** 모델이 작성한 A2UI 표면과 일반 채팅의 평문 비밀 필드 차단(`SecretFieldForbidden` / `asksSecret`)은 100% 그대로 유지한다. 채팅 메시지, 원장, A2UI 와이어 JSON, HTTP 응답, WS 이벤트, 로그 어디에도 평문 비밀 값을 남기지 않는다.
    - **호스트 신뢰 발행 경계.** `surfaceTrust` 같은 페이로드 데이터 필드만 보고 신뢰를 판정하지 않는다. 비밀 값 입력 카드는 서버 내부의 고정 Express 템플릿(`af.secret.request`, `A2UiSurfaceIssuer::HostTemplate`)으로만 발행하며, 4개 앱(Web·Mac GPUI·Android·iOS)은 서버가 준 `fields[]` 메타데이터로 마스킹된 네이티브 입력란을 그린다.
    - **암호화 보관(`ServerVault` / `af-vault` AES-256-GCM).** 제출된 비밀 값은 OS 키체인 마스터 키 또는 `AFDESK_VAULT_KEY`로 `af-vault` AES-256-GCM AEAD 암호화해 `secret-requests.enc.json`에 저장한다(전용 AAD `desk.vault.secret_requests.v1|<vaultKey>`, 네임스페이스 `sr.<sha256(session:request:field)[..24]>`, 심볼릭 링크 거부, `0o600` 원자적 쓰기, `PersistenceMode::Remember`, 24시간 TTL, 1회 소비 후 즉시 삭제, 기동·주기 만료 정리). 디스크나 보호 키 저장소를 쓸 수 없으면 평문을 디스크에 쓰지 않고 `MemoryOnly`로 폴백한다. `delivery: "file"`은 `0o700` 디렉터리 안 `0o600` 원자적 임시 파일을 만들고 만료·세션 종료·정리 시 즉시 삭제한다. 자식 프로세스 환경에서 `AFDESK_VAULT_KEY`를 항상 제거하고, 제출된 값은 런타임 마스킹 목록(`KnownSecrets`)에 즉시 등록한다. 기존 `secrets.json` 이전은 범위 밖이다.
    - **턴 범위 로컬 MCP 도구 `request_secret` · `materialize_secret_ref` (`ADR-0013` 공통).** 모든 프로바이더에 독립된 턴별 로컬 루프백 MCP 서버(`afdesk_secret`, 턴별 난수 Bearer 토큰, `work_items`·`fallback_todo`·사이드챗과 병행 부착)로 도구 `request_secret`과 `materialize_secret_ref`를 제공한다. `request_secret` 입력은 `label`, `reason`, 선택 `url`(`https://`만 허용, `javascript:`·`file:`·사설/로컬 호스트·자격증명·제어문자 거절), 선택 `placeholder`, `delivery`(`"secretRef" | "file"`, 기본 `"secretRef"`), 선택 `fields[1..8]{name, label, placeholder, secret, optional}`, 선택 `timeoutMs`(상한 적용), 선택 `clientRequestId`(세션 내 멱등)다. 대기 행은 `(session_id, project_id, turn_id)`에 묶이며, 완료 시 불투명 핸들 `secret-ref:<32 hex>`(1회 소비·24시간 TTL·세션/프로젝트/요청 결합) 또는 `delivery: "file"` 경로를 반환한다. `materialize_secret_ref({ secretRef })`는 같은 세션·프로젝트에 묶인 미소비 `secret-ref:<32 hex>`를 `resolve_secret_ref`로 1회 복호화·소비해 `0o700` 디렉터리 안 `0o600` 원자적 임시 파일로 실체화한다(`resolve_secret_ref` 단일 소비·세션/프로젝트 일치·만료 검사·소비 시 볼트 삭제 강제).
    - **전송 기한과 카드 만료 (`#5109`).** 카드는 CLI가 `request_secret` 호출을 끊기 전에 먼저 만료한다. 기한의 종류는 어댑터가 `MCP_CALL_DEADLINE`으로 선언하며, 서버는 프로바이더 이름으로 갈라 판단하지 않는다.

      | 기한의 종류 | 뜻 | 서버가 쓰는 한도 | 지금 해당하는 CLI |
      |---|---|---|---|
      | 설정(`Configured`) | Desk가 CLI 설정으로 기한을 정한다. | 설정한 값(630초) | Codex `tool_timeout_sec = 630`, Claude Code `timeout = 630000` |
      | 고정(`Fixed`) | 진행 알림을 보내도 늘지 않는다. | CLI의 값 | `agy` 180초(추정, 실측 전 `[미확인]`) |
      | 무응답(`Idle`) | 응답도 진행 알림도 없으면 끊는다. | CLI의 값 | 없음 |
      | 미확인(`Unverified`) | 기한을 모른다. | 60초 | 위에 없는 CLI |

      - **설정하지 않았을 때의 기한.** 응답 없는 호출을 Codex `0.180.0`은 300초에, Claude Code `2.1.358`은 60초에 끊었다(로컬 모델 대역과 MCP 대역으로 잰 값). 그래서 두 CLI에는 기한을 항상 적어 준다.
      - **카드 수명.** `min(timeoutMs, 한도 - 여유)`다. 여유는 한도의 1/12이고 15초를 넘지 않는다(630초→615초, 180초→165초, 120초→110초, 60초→55초). `timeoutMs`의 기본값 300초와 최댓값 600초는 그대로다. 수명이 줄면 줄어든 시각을 `expiresAtMs`로 내보낸다. 시간이 다 되면 CLI가 끊기 전에 `timed_out`을 돌려준다.
      - **재합류.** 같은 `clientRequestId`로 다시 부르면 처음 정한 `expiresAtMs`까지만 기다린다. 만료 시각을 뒤로 미루지 않는다.
      - **연결 종료.** 다음 중 하나가 일어나면 그 호출은 끝난 것으로 본다: HTTP 연결이 닫힘, 같은 세션의 `notifications/cancelled`가 그 호출의 `requestId`를 가리킴, 턴별 MCP 서버가 내려감. 같은 카드를 기다리는 다른 호출이 없으면 서버가 즉시 CAS로 `pending` → `cancelled`(`closeReason: "transport_closed"`)로 닫고 `session.secret_request.updated`를 보낸다. 카드를 저장하는 도중에 끊겨도 같다. 그 뒤의 답은 기존 `409 agent_stopped`로 거절하며 값과 핸들을 남기지 않는다. 진행 중인 호출 둘이 같은 세션에서 같은 `requestId`를 쓰면 어느 쪽인지 알 수 없으므로 `notifications/cancelled`로는 닫지 않고, 연결 종료와 카드 만료로 닫는다.
      - **진행 알림.** 무응답 기한이 진행 알림으로 늘어나는 것을 확인한 전송에만, 요청이 준 `progressToken`(숫자 `0` 포함)을 그대로 실어 보낸다. 고정·미확인 기한에는 보내지 않는다. 카드가 닫힌 뒤에는 보내지 않으며, 알림에 비밀 값을 넣지 않는다. 지금은 해당하는 CLI가 없어 서버가 진행 알림을 보내지 않는다. 이때 무응답 기한은 고정 기한과 똑같이 다룬다.
    - **HTTP·WS 계약 (4앱 공통).**
      - `GET /api/sessions/:id/secret-requests`: 요청 목록의 메타데이터와 상태만 반환한다(비밀 값 0건).
      - `POST /api/sessions/:id/secret-requests/:requestId/answer`: 본문 `{ "answer": { "type": "save", "secret": "..." } | { "type": "save", "values": { "<name>": "..." } } | { "type": "decline" } }`, 응답 `{ "status": "saved" | "declined", "answeredAt": "<RFC3339>" }`. 상태 전이는 DB 원자적 CAS(`pending` → `saved` | `declined` | `cancelled` | `timed_out`)로 수행해 동시 응답은 `409 already_answered`로 거절한다.
      - WS 이벤트 `session.secret_request.updated`: `{ "sessionId", "requestId", "status", "updatedAt" }`만 전송한다(비밀 값 0건).
    - **권한 행렬 (fail-closed) 및 닫힌 오류 코드.**
      - `local` 및 `ssh-attach`(소유자): 허용한다.
      - `mobile:readonly` 및 재생(`replayed`) 표면: 영구 차단(`403` / `409`)한다.
      - `mobile:standard`: `settings.mobile.allowSecretRequests == true`(기본 `false`, 비활성 시 `403 owner_required`)이고 세션 프로젝트가 `allowed_project_ids` 범위 안일 때만(범위 밖이면 `403 forbidden`) 허용한다. 기존 `/api/secrets` 차단은 그대로 유지한다.
      - 닫힌 오류 코드: `not_found`(404), `already_answered`(409), `agent_stopped`(409), `expired`(409), `fields_mismatch`(400), `invalid_value`(400), `owner_required`(403), `forbidden`(403), `store_failed`(500).
    - **Class A / Class B 분리 (`ADR-0002` §2.3).** 영구 코어(Class A)는 프로토콜, AES-256-GCM 암호화·TTL·1회 소비, 권한 행렬, CAS 전이, HTTP/WS·4앱 카드 계약이다. 연결 종료 때 카드를 닫는 것과 재합류가 만료를 늘리지 않는 것도 Class A다. 삭제 가능 보완(Class B, `AFDESK_B_OFF=1`)은 모델용 `request_secret` 자율 호출 안내 문구와 전송 기한 맞춤(CLI 기한 설정, 카드 수명 줄이기)이다. 전송 기한 맞춤은 지원하는 모든 CLI가 최대 대기 시간(600초) 또는 끊김의 원자적 정산을 스스로 보장하면 삭제(Unship)한다.

---

## 38. 앱·웹·모바일 업데이트 출처·버전 판정·권한 및 오류 경계 (`#1044` UP0 `A/A/B/B`)

이 절은 Desk 서버와 4개 클라이언트(Web·Mac GPUI·Android·iOS)의 현재 버전 출처, 공식 배포 정보 비교, `mobile:readonly` 권한, 피드 미설정·오류 시 캐시 보존 규칙이다(소유자 승인 `#797#issuecomment-7665281267`, `#1044` 결정 1~4 = `A/A/B/B`). 실제 배포·서명·공증 및 실계정 스토어 검증(`#964`–`#966`)은 별도 범위다.

1. **결정 1 = A (기존 응답 키 유지).**
   - `GET /api/updates`(`UpdateStatus` 21개 키: TS `UpdateStatus` 19개 + 호환 별칭 `currentVersion`·`available` 2개)와 `GET /api/updates/notes`(`ReleaseNotes`)의 공개 응답 키를 그대로 유지한다(Web·GPUI·기존 E2E 하위 호환; `#1996`에서 추가된 선택 캐시 읽기 전용 배열 `cliUpdateSummary`는 기존 21개 키를 유지하며 앱·웹 번들 버전과 분리된다, §32.5).
   - 조회 실패·오류 시 직전 성공 캐시의 `latest`·`checkedAt`을 보존하고 `error`를 채우며 `updateAvailable = false`(호환 별칭 `available = false` 동기화)로 fail-closed 처리한다.
   - 기존 키에 더해 `checkConfigured: boolean`을 준다. 확인 주소(`AFDESK_UPDATE_CHECK_URL`)가 비어 있으면 `false`이며, 앱은 이때 `error`를 실패가 아니라 "확인하지 않는 서버"로 보여 준다(`#3316`).
2. **결정 2 = A (플랫폼별 공식 출처 구분 + 서버는 로컬/테스트 피드 및 공통 판정).**
   - 원격 Desk 서버 버전(`serverVersion` / `ctx.version`)이나 프로바이더 CLI 버전(`provider-updates.json`)을 기기 앱·웹 번들 버전으로 혼용하지 않는다.
   - 플랫폼별 현재 버전 및 공식 배포 출처:
     - **Web (`#1045`):** 웹 번들 자체 빌드 버전(`serverVersion` 별도 표기). 초안·첨부 보관 후 사용자 명시적 새로고침 안내만 제공(자동 `location.reload()` 금지).
     - **Mac GPUI (`#1046`):** 설치된 `.app/Contents/Info.plist`의 `CFBundleShortVersionString`/`CFBundleVersion` 우선(번들 외부 실행 시 개발 빌드 표기, `serverVersion` 별도 표기). 공식 수동 설치 안내 + 재실행 후 실제 번들 버전 재확인.
     - **Android (`#1047`):** `BuildConfig.VERSION_NAME`/`BuildConfig.VERSION_CODE`. Google Play 제공 정보(`AppUpdateManager`, 기기별 단계적 미배포 포함)만 사용하며 임의 APK URL을 금지한다.
     - **iOS (`#1048`):** `Bundle.main` `CFBundleShortVersionString`/`CFBundleVersion`. App Store 공식 안내 연결, 가용성 미확인·단계적 미배포 시 부분/미확인 상태 표시.
   - Rust 서버는 공통 SemVer·상태 판정 규칙과 Desk 서버 자체 로컬/테스트 HTTP 피드만 처리한다(별도 HTTPS 피드 프록시 TLS 크레이트 추가 없음).
3. **결정 3 = B (`mobile:readonly` 명시적 `refresh` `403` 거부, 캐시 읽기만 허용).**
   - `mobile:readonly` 세션은 `GET /api/updates`의 캐시 읽기만 허용한다.
   - 외부/로컬 피드 조회나 `update-check.json` 디스크 쓰기를 유발하는 명시적 새로고침(`GET /api/updates?refresh=1` 등 truthy `refresh`)은 `mobile:readonly`에서 **HTTP `403 forbidden`**으로 거부한다(§7.6).
   - `app.self_update` capability가 `available`이 아닌 한 설치·재시작·롤백 권한을 열지 않으며 임의 외부 URL 다운로드·자동 설치·강제 새로고침을 금지한다.
   - 현재 `app.self_update`는 `disabled`를 유지한다(`#2358`). 서명·공증과 복구·롤백을 검증하기 전까지 Desk 서버와 Mac 앱 업데이트는 수동 배포로만 진행한다. `AFDESK_UPDATE_CHECK_URL`은 배포 환경에서도 기본 미설정이며, 선택적 로컬/테스트 피드 조회 전용이고 설치 경로가 아니다.
4. **결정 4 = B (피드 미설정·오류 시 마지막 성공 시각 보존 및 새 버전 미표시).**
   - 기존 `update-check.json` 캐시에 이전 `latest`가 남아 있더라도 `AFDESK_UPDATE_CHECK_URL` 미설정 또는 조회 오류 시 `checkedAt`(마지막 성공 시각)을 현재 시각으로 덮어쓰지 않고 보존하며, `error`에 미설정/오류 사유를 기록하고 **`updateAvailable = false`(호환 별칭 `available = false`)**로 반환한다(새 버전으로 표시 금지).
   - **4플랫폼 공통 판정·표현 불변식:**
     - `(제품, 플랫폼, 채널, 현재 빌드 버전)`이 모두 일치하는 공식 배포 정보만 비교한다. 비-SemVer(`"dev"`, `"unknown"`, 빈 값)·피드 미설정·출처 불명·오프라인·채널 불일치·기기별 미배포 시 `updateAvailable = false`이며 "최신 버전" 또는 "설치 가능"으로 표시하지 않는다.
     - `error != null`이면 직전 캐시가 있어도 오류 상태를 우선 표시하고 설치/적용 버튼을 숨긴다. 진행 중 중복 요청은 차단하고 늦은 응답은 시퀀스/요청 ID로 버린다.
     - `checkConfigured`가 `false`면 결정 1의 예외를 따른다(`#3316`).
     - 상태 표시는 미확인(조회 전/미설정) · 조회 실패/오프라인 · 스토어 단계적 미배포 · 설치 완료(재기동·재로딩 뒤 실행 중 버전 재확인 후에만)를 구분한다. "나중에"는 현재 실행 세션의 해당 버전에만 숨기며 설정에서 즉시 해제할 수 있어야 한다.
5. **Desk 서버의 배포 결과 (`#2575`, 2026-12-22 소유자 승인. 구현됨: `#2577`·`#2578`. 표지는 꺼짐).**
   - 배포와 복귀는 §23.1의 호스트 명령으로만 한다. `app.self_update`는 계속 `disabled`이고 `POST /api/updates/{install,restart,rollback}`은 계속 `503`이다. `canRollback`도 `false`를 유지한다. 웹에 설치와 되돌리기 버튼을 만들지 않는다.
   - 결과는 새 읽기 전용 경로 `GET /api/updates/deployment`가 준다. 결정 1의 `GET /api/updates` 21개 키는 바꾸지 않는다. 소유자 세션만 읽는다. 모바일과 `qa:node` 토큰은 `403 forbidden`이다.
   - 표지 `updates.server_deployment`로 이 경로를 닫는다(§28의 정적 라우트 게이트). 기본은 `disabled`(`503 capability_unavailable`)다. 실제 VM의 기록부터 화면까지 이어진 것을 확인한 뒤 연다. 그 전에는 화면에서 숨긴다. 화면은 이 확인 없이 병합됐고 배포 유닛은 아래 환경변수를 넣지 않는다. 알려진 결함: 멈춤에서 다시 배포하면 `in_progress` 응답의 `reason`에 앞 배포의 이유가 남는다(`#2577`의 댓글. 코드로 확인했고 재현은 하지 않았다).
   - 서버는 환경변수 `AFDESK_SERVER_DEPLOYMENT_ROOT`가 절대 경로일 때만 이 표지를 켠다. 값은 §23.1의 경로(`/opt/afdesk`, `/var/lib/afdesk` 등) 앞에 붙는 뿌리이고 운영 값은 `/`다. 값이 없거나 상대 경로면 `disabled`(`503 capability_unavailable`)다. 이 경로는 응답에 넣지 않는다.
   - 응답은 `{ "state", "kind", "currentRelease", "previousRelease", "targetRelease", "reason", "verified", "finishedAt" }`이다. 호스트 경로, 볼륨 일련번호, 구조 지문, 백업 정보는 넣지 않는다.

   | `state` | 배포 기록 | 화면의 뜻 |
   |---|---|---|
   | `confirmed` | `settled`, `confirmed` | 성공 |
   | `rolled_back` | `settled`, `rolled_back` | `kind`가 `deploy`면 "자동으로 되돌림", 아니면 "사람이 되돌림". `verified`가 `false`면 "동작 확인 전"을 함께 보인다 |
   | `cancelled` | `settled`, `cancelled` | 바꾸지 않고 끝남. `verified`는 위와 같다 |
   | `needs_human` | `halted` | 사람 확인 필요. 서버가 멈춰 있어 보통은 보이지 않는다 |
   | `in_progress` | 그 밖의 `phase` | 배포 중 |
   | `unknown` | 기록이 없거나, 깨졌거나, `schema`를 모르거나, 실행 중인 판과 맞지 않음 | 알 수 없음. 성공으로 보이지 않는다 |

   - `currentRelease`는 실행 중인 파일의 경로가 `/opt/afdesk/releases/<판>/af-desk-server`일 때만 `<판>`이고, 아니면 `null`이다. 다른 폴더 이름을 내보내지 않는다.
   - `phase`가 `settled`인데 `currentRelease`가 `/opt/afdesk/current`가 가리키는 판과 다르면 `unknown`이다. 진행 중에는 두 값이 잠시 다를 수 있으므로 비교하지 않는다.
   - `previousRelease`는 `fallback.release`다. 비어 있거나 `currentRelease`와 같으면 `null`이다. `finishedAt`은 `settled`와 `halted`에서 기록의 `updatedAt`이고, 그 밖에는 `null`이다.

---

## 39. 그룹 큐·전송 `requestId` 영속 접수·`unknown` 재확인 및 권한 재검증 (`#920`·`#969`·`#970`·`#972`)

이 절은 3차 미수렴 재설계(구 PR `#944`·`#974`·`#975`·`#976` 및 `#797#issuecomment-7665347338`, 위험 결정 확정)에 따라 그룹 룸 메시지 전송(`POST /api/bots/rooms/:roomId/messages` 및 별칭 `POST /api/rooms/:roomId/messages`)과 대기 큐 실행, 3개 클라이언트(Web·GPUI·iOS)의 `requestId`(`clientMessageId`) 영속 접수·결과 불명 처리·권한 재검증 경계를 단일 계약으로 고정한다.

1. **영속 상태 분리 (`reserved` · `accepted` · `unknown`).**
   - 큐 예약(적재·꺼내기), 외부 실행 접수, 결과 불명(`unknown`)을 DB 영속 상태로 분리한다.
   - 외부 호출(프로바이더 CLI 실행)은 DB 트랜잭션 커밋만으로 결과를 보장하지 않으며, 반드시 영속 `requestId`로 접수 상태를 대조한다.
   - 실행 전 DB `BUSY` 등 미실행 오류는 미실행을 확인한 뒤 1회만 실행하고, 실행 후 `COMMIT` 실패 등으로 결과가 불명(`unknown`)이 된 요청은 자동 재실행을 **0회**로 차단한다.
2. **`unknown` 결과 불명 처리 및 재시도 조건 (확정 위험 결정).**
   - 결과 불명(`unknown`) 상태에서는 **상태 재확인(읽기 조회)만 허용**하며 자동 재시도를 전면 금지한다.
   - **서버 조회로 미실행(`not_executed`)이 확정된 뒤에만 같은 `requestId`로 재시도를 허용한다.**
   - **`unknown` 또는 진행 중 `reserved` 상태에서 동일 `requestId` `POST` 재도착 시 서버 fail-closed:** `not_executed` 확정 전에 같은 `requestId`로 `POST /api/bots/rooms/:roomId/messages`(또는 별칭 `POST /api/rooms/:roomId/messages`)가 재도착하면 서버는 프로바이더를 재실행하지 않고(실행 0건) **HTTP `409`와 현재 영속 상태(`unknown` | `reserved`)**를 반환해 차단한다.
   - 이미 접수·실행이 확인된 같은 `requestId`는 기존 결과를 반환해 중복 실행을 0건으로 막고, 같은 `requestId`에 본문·대상·첨부·보내기 모드·`turnSeq`가 하나라도 다르면 **`409 room_message_id_conflict`**로 거절하고 기존 행을 변경하지 않는다.
   - 웹은 `POST /api/bots/rooms/:roomId/delivery-status`에 `roomSendScope`와 `clientMessageId`를 보낸다. 읽기 전용 조회는 현재 인증 주체와 방의 접수 키를 대조한다. 메시지 내용과 내부 큐 번호는 반환하지 않는다. `accepted`는 접수, `reserved`는 대기, `unknown`은 미확인이다. 실행 완료는 별도로 확인한다.
   - 서버가 원본의 미실행 증거와 대기열 첫 순서, 재개 가능한 방 상태를 확인한 경우에만 `resumable`과 `resumeToken`을 반환한다. 사용자가 확인하면 `POST /api/bots/rooms/:roomId/resume-delivery`에 같은 두 값과 토큰을 보낸다. 서버는 권한과 원본을 재검사하고 같은 큐 항목과 실행 번호로만 재개한다. 검증 실패 시 재전송을 막고 다시 조회한다.
3. **클라이언트 `requestId` 보존 및 격리 (`#969`·`#970`·`#972`).**
   - 사용자가 새 전송을 확정할 때마다 새 `requestId`(`clientMessageId`)를 발급한다. 응답 유실·오프라인·재전송 시 최초 `requestId`와 본문·대상·첨부·보내기 모드·`turnSeq`를 그대로 유지한다.
   - 서버·계정·발신 세션·방 전환 시 이전 요청을 섞지 않는다:
     - **Web (`#969`):** 탭 비밀과 영속 암호문을 분리하고 저장 가능 여부를 선검사하며 복제 탭·구 슬롯을 격리한다(비밀 없이 복호화 불가, 저장 차단 시 고아 데이터 0건).
     - **GPUI (`#970`):** 계정·발신 세션·대상별로 편집본과 전송본을 분리해 방 이동·전송 중 다음 글 작성·재연결 뒤에도 본문·첨부를 보존하고 타 계정 노출을 0건으로 막는다.
     - **iOS (`#972`):** 경로·계정·요청별 확인 기록을 유지하고 파일 삭제가 확인된 뒤에만 보류 레코드를 해제하며, 타 방 `409` 응답이나 재시작 뒤에도 복원 대상은 원래 방으로만 한정한다.
4. **실행 직전 구성원·권한 재검증.**
   - 큐에서 항목을 꺼내는 시점과 프로바이더 CLI 시작 직전에 현재 방 구성원, 정확한 `botId`, 실행 가능 상태, 호스트·권한을 다시 검증한다.
   - 대기 중 제외된 봇 대상 요청은 다른 봇에게 넘기지 않고 `room_target_unavailable`로 보류하며 원문과 첨부는 큐에만 남기고 실행 권한을 소비하지 않는다. 봇 재가입만으로 보류 항목을 자동 실행하지 않고 사용자의 명시적 재개 시에만 처리한다.
5. **발신자 보존과 재시작 (#1743).**
   - 두 전송 경로 모두 §26.9를 적용한다. 큐에 넣을 때 인증 주체·세션·방·요청과 확정한 역할·식별자, 자동 실행 차단 여부를 함께 보존한다. 본문을 바로잡기 전 확인한 차단 사유는 재시도나 재시작으로 사라지지 않는다.
   - 큐에서 꺼낼 때와 실행 직전에 원래 주체의 연결과 현재 권한을 다시 확인한다. 연결이 없거나 바뀌면 보류한다. 이전 버전의 연결 없는 행을 현재 로그인한 소유자에게 귀속하지 않는다. 명시적 재개도 같은 주체·세션·방·요청의 미실행을 확인한 뒤에만 허용한다. 재전송으로 발신자나 차단 결과를 바꿀 수 없다.
   - 실서버에서 직접 전송과 재시작 후 전송을 각각 확인한다. 다른 작성자가 소유자를 주장하거나 역할을 비워도 발신자를 보존하고 소유자 자동 실행은 0건이다. 정상 소유자 일반 글은 1회 실행하고 같은 요청의 재전송, 인계, 실행 전 권한 철회는 추가 실행 0건이다. 승인 권한은 전후가 같다.
6. **사용자의 명시적 실행 요청 (#1743).**
   - 발신자 보정으로 자동 실행을 막은 소유자 일반 글은 원본 메시지와 같은 요청으로 미실행 상태를 저장한다. 발신자를 보정했다는 이유만으로 실행 대상을 새로 만들지 않는다. 인계·자동 실행 해제·비소유자 글에는 재개 권리를 주지 않는다.
   - 서버는 방 상세·메시지 목록의 각 페이지·전송 응답에서 원본과 같은 인증 주체·세션·방에만 해당 메시지의 선택 필드 `executionHold: {reason:"sender_corrected", clientMessageId:string}`를 제공한다. 요청 키 부재, 주체 검증 실패, 소유자 권한 철회 또는 대상 소실이면 서버는 모든 응답에서 이 필드를 생략한다. 앱은 최신 메시지에서 필드가 사라지거나 인증·권한 오류가 오면 안내와 토큰을 즉시 지운다. 실행 접수 후에는 제거한다. 다른 사람에게는 원본의 요청 키나 재개 토큰을 노출하지 않는다.
   - 웹·Mac·Android·iOS는 메시지 아래 공통 안내에 “보낸 사람 정보를 확인된 계정으로 수정해 자동 실행을 보류했어요.”를 표시한다. “상태 확인”은 §39.2의 `POST /api/bots/rooms/:roomId/delivery-status`에 `{roomSendScope, clientMessageId}`를 보내는 읽기 전용 동작이다. 방 상세·메시지 목록의 각 페이지·전송 응답에는 토큰을 넣지 않는다. `reserved`·`unknown`·조회 실패에는 실행을 허용하지 않는다. `accepted`이면 안내를 닫는다.
   - 현재 방의 조회 결과가 `resumable`이고 유효한 `resumeToken`을 받았을 때만 “다시 실행”을 허용한다. 사용자가 누르면 같은 방의 `resume-delivery`에 `roomSendScope`·`clientMessageId`·`resumeToken`만 보낸다. 기존 메시지를 다시 게시하지 않는다. 서버는 현재 권한과 대상, 원래 보류 사유와 미실행을 확인하고 한 번만 접수한다. 처리 중 중복 입력을 막고 연결·계정·방 전환 시 토큰과 이전 응답을 버린다. 실패하면 재조회부터 시작한다.
   - 상태 조회의 응답은 `{status:"accepted"|"reserved"|"unknown"}` 또는 `{status:"resumable",resumeToken:string}`이다. 원본의 주체·세션·방과 현재 소유자 권한, 대상, 미실행 증거, 대기열 첫 순서, 재개 가능한 방 상태를 확인한 경우에만 보정된 요청의 토큰을 발급한다. 연결 근거를 잃은 이전 행은 재개할 수 없다. 권한 철회·대상 소실 시 토큰을 발급하지 않는다. 앱은 상태 조회 시 원본 메시지를 새로 확인하고 필드가 사라지면 안내를 닫는다. 조회 실패 시 토큰을 폐기한다.
   - `POST /api/bots/rooms/:roomId/resume-delivery`는 세션·주체·방에 묶인 `roomSendScope`, `clientMessageId`, 원본 보류 기록·대상·권한 판·미실행 근거에 대한 서버 서명을 다시 계산해 대조한다. 시간만으로 재개를 허용하지 않는다. 토큰은 해당 세션과 원본 상태가 유지되는 동안만 유효하다. 서명 대조와 소비를 같은 트랜잭션에서 처리한다. 소비 직전에 동일한 인증 주체·세션·방·현재 소유자 권한과 대상, 원본 미실행 증거, 대기열 첫 순서, 재개 가능한 방 상태와 인계·자동 실행 설정을 모두 다시 검사한다. 하나라도 충족하지 않으면 소비·실행 없이 거절한다. 모두 충족한 원본의 미실행 상태만 조건부로 한 번 소비한다. 소비 후 토큰은 무효다. 변경·중복은 기존 §39.2 판정을 유지하고 새 실행은 0건이다.
   - 실제 서버와 네 앱에서 발신자를 보정한 사용자 글 1건의 조회와 재개를 확인한다. 다른 주체·세션에는 보류 정보와 토큰 0건, 동시에 두 번 누르면 추가 게시 0건·실행 1건이어야 한다. 인계·자동 실행 해제·비소유자 글, 권한 철회, 대상 소실, 변경된 토큰은 재개 0건이다. 토큰 발급 후 큐 순서·방 상태·인계·자동 실행 설정을 각각 변경하고 이전 토큰으로 실행 0건을 확인한다. 권한 철회와 대상 소실 후에는 보류 필드와 안내가 모두 사라져야 한다. 계정·연결·방 전환 뒤 이전 응답으로 버튼이 다시 나타나지 않아야 한다.
7. **원문과 수신자별 답장 증거 (#1744).**
   - **대상 고정.** 서버는 §26.9의 발신자와 방을 확인하고 원문을 저장할 때 답장을 요청한 수신자 집합을 함께 확정한다. 개별 지정은 지정한 봇, 전체 지정은 그때 확정한 전체 대상, 자동 라우팅은 해당 요청에 대해 서버가 확정한 답장 대상만 넣는다. 자동 라우팅에서 아직 대상이 정해지지 않았으면 대상 미확정으로 보존하고 실행 전에 한 번만 확정한다. 접수만 한 큐 항목, 자동 실행 보류, 대상 미확정은 완료의 근거가 아니다. 나중에 합류·탈퇴한 구성원으로 대상을 늘리거나 줄이지 않는다. 별도 인계로 원문의 수신자를 바꾸지 않는다.
   - **독립된 증거.** §39.1–6의 전송 접수와 재시도 규칙은 유지한다. 접수 상태는 답장을 인정하는 조건이 아니다. `unknown`이나 `reserved`라도 원문과 실행을 확인하고 아래 답장 조건을 모두 충족하면 해당 쌍에 기록한다. 답장 기록 자체는 전송 접수 상태를 변경하거나 재시도 권한을 부여하지 않는다. 실행은 해당 원문·수신자의 실행을 서버가 확인한 경우에만 기록한다. 인계는 서버가 확정한 같은 연쇄의 인계 기록으로만 확인한다. 라우팅 도구 호출, 실행 시작, 인계, 부분 출력, 시스템 안내, 빈 본문을 답장으로 세지 않는다. 기동 확인으로 접수를 `accepted`로 보정해도 원문이 없으면 원문 식별자와 답장을 만들지 않는다. 원래 요청과 미연결 상태를 보존한다. 이때 자동 호출·재게시·첨부 재전송은 모두 0회다.
   - **답장 결합.** 서버는 실행을 맡길 때 방·연쇄·원문·수신자·실행 세대를 묶는다. 같은 실행에서 인증한 수신자의 최종 답장 메시지를 저장할 때만 해당 쌍의 첫 답장 ID를 같은 트랜잭션에 기록한다. 본문, 도착 시각, 마지막 질문, 이름, 클라이언트가 제시한 식별자로 대체하지 않는다. 다른 방·연쇄·세대·수신자의 결과와 이미 사용한 답장 ID는 집계에 영향을 주지 않는다. 같은 쌍의 후속 메시지는 대화에 보존해도 첫 답장 ID와 집계는 그대로 둔다. 원문이 둘이면 같은 봇도 별개의 답장 증거 두 개가 필요하다.
   - **조회.** 기존 `GET /api/bots/rooms/:roomId`의 방 상세에 선택 필드 `replyProgress`를 추가한다. 값은 `{chainId:string, complete:boolean, pairs:[{originMessageId:string, recipientId:string, executed:boolean, handedOff:boolean, replyMessageId:string|null}]}`이다. 방 상세는 진행 중인 연쇄를 선택하고, 없으면 가장 최근에 종료한 연쇄를 선택한다. 선택한 연쇄가 집계 대상이 아니어도 이전 연쇄로 거슬러 올라가지 않는다. 모든 대상이 확정되고 현재 읽기 권한으로 전체 증거를 볼 수 있을 때만 제공한다. 증거로 채택한 답장은 각 쌍의 첫 유효 답장이다. 읽기 권한은 해당 연쇄와 그 연쇄에 남아 있는 모든 원문·답장에 대해 검사한다. 여기에는 증거로 채택하지 않은 후속 답장도 포함한다. 연쇄나 이들 메시지 중 하나라도 읽을 수 없거나, 원문 또는 증거로 채택한 답장이 삭제됐거나, §20.2의 복원 검증을 통과하지 못하면 방 상세에서 집계만 생략한다. 읽을 수 있는 메시지는 그대로 유지한다. 구형 서버나 미연결 기록의 누락을 0건 또는 성공으로 해석하지 않는다. 자격 증명, 본문, 실행 권한, 재개 토큰은 포함하지 않는다.
   - **연쇄 지정 조회.** `GET /api/bots/rooms/:roomId/chains/:chainId/reply-progress`는 진행 중이거나 종료된 지정 연쇄의 집계만 반환한다. 다음 연쇄가 시작돼도 조회할 수 있다. 아래 순서에서 처음 일치하는 응답만 반환한다. 이 조회는 읽기 전용이며 실행·접수 변경·재시도는 0건이다.
      1. 인증 누락·만료·철회는 `401`이다.
      2. 방이나 연쇄가 존재하지 않거나 서로 속하지 않으면 `404`다. 해당 방·연쇄 또는 그 연쇄에 남아 있는 모든 원문·답장(후속 답장 포함) 중 하나라도 읽을 수 없으면 같은 `404`다. 이 판정은 아래 집계 생략 조건보다 우선하며 식별자와 집계를 공개하지 않는다.
      3. 권한 검사를 통과했으나 요청이 미확정·미연결이거나 삭제로 연쇄 집계가 영구 무효화됐거나 §20.2의 복원 검증에서 방·연쇄·원문·수신자·답장 일치 또는 최초 대상 수를 확인하지 못하면 `200 {chainId:string}`만 반환한다. 원문이나 증거로 채택한 답장의 삭제만으로 연쇄 자체가 사라지지 않는다. 근거가 없는 구형 기록은 미연결에 포함한다.
      4. 그 외에는 `200 {chainId:string, replyProgress:...}`를 반환한다. 집계 형식은 방 상세와 같고 두 `chainId`는 요청한 연쇄 ID와 일치해야 한다.
   - **완료 판정.** `complete`는 이 연쇄의 요청 쌍이 한 개 이상이고 모든 쌍의 답장을 확인했으며 서버가 같은 연쇄의 `COMPLETED` 상태를 확정했을 때만 참이다. 서버의 연쇄 상태와 답장 집계를 분리한다. 일부만 답했거나 대상이 미확정이면 방 전체의 답장 완료를 표시하지 않는다. 기존 `room.completed`와 구형 `room.chain_completed`는 같은 연쇄의 상세를 다시 읽는 신호다. 두 이벤트의 중복과 역순 도착으로 집계를 바꾸지 않는다. 중단·대기·보관은 답장 완료가 아니다. 코딩의 `run.done`이나 비코딩 산출물의 `deliverable.sealed` 판정에는 영향이 없다.
   - **앱과 여정.** 웹·Mac·Android·iOS는 방과 연쇄가 일치하는 최신 상세만 반영한다. 종료 이벤트와 재연결 때 확인하려는 연쇄 ID로 지정 조회한다. 조회 중 방이나 연쇄를 바꿨으면 이전 응답을 폐기한다. 같은 연쇄의 최신 응답에 `replyProgress`가 빠졌거나 권한이 사라지면 기존 집계와 완료 표시를 즉시 지운다. `af-journey-runner`는 모든 답장을 요구하는 여정에서만 요청 시 고정한 연쇄 ID로 지정 조회하고 같은 연쇄의 `replyProgress.complete`를 확인한다. 단순 종료 대기와 기존 종료 사유는 유지한다. 실서버에서 질문 Q1·Q2마다 A·B를 지정하고 A만 Q2, Q1 순으로 답하게 한다. Q2-A와 Q1-A만 표시하고 B의 두 답장은 비어 있어야 한다. 완료 표시는 없어야 한다. 중복 이벤트·재시작 뒤에도 2/4를 유지하고 B의 두 답장과 같은 연쇄의 완료를 확인한 대조군만 4/4 완료로 표시한다. §39의 기존 시험도 통과해야 한다.
   - **지정 조회 수락 시험.** 새 연쇄를 시작하고 종료된 이전 연쇄를 지정 조회해 기존 집계만 반환하는지 검사한다. 인증 정보가 없거나 인증이 만료·철회되면 `401`이다. 다른 방·미존재·방 읽기 거절·연쇄 읽기 거절·남은 원문 또는 답장 한 건의 읽기 거절은 모두 같은 `404`이며 식별자와 집계를 포함하지 않는다. 무효화된 연쇄도 권한이 부족하면 `404`다. 각 조회로 인한 실행·접수 변경·재시도는 0건이다.
   - **권한과 복원 수락 시험.** 방과 메시지는 읽을 수 있지만 연쇄 읽기만 거절되면 방 상세는 읽을 수 있는 메시지를 유지하고 집계를 생략하며 지정 조회는 `404`다. 증거로 채택한 답장 삭제 후 후속 답장의 읽기가 거절된 경우도 같다. 복원본에서 방·연쇄·원문·수신자·답장 일치 여부와 최초 대상 수를 각각 확인할 수 없게 만든다. 각 경우에 권한 있는 방 상세는 메시지를 유지하고 집계를 생략한다. 지정 조회는 `200 {chainId:string}`만 반환한다. 같은 복원본에서도 연쇄 읽기가 거절되면 지정 조회는 `404`다.
   - **삭제 수락 시험.** 원문 삭제와 증거로 채택한 답장 삭제를 각각 검증한다. 후속 답장을 저장한 뒤 재조회하고 재시작과 백업 복원 뒤에도 다시 읽는다. 권한 있는 지정 조회는 매번 `200`과 연쇄 ID만 반환해야 한다. 삭제한 연결을 다시 채우지 않는다. 방 상세는 진행 중인 연쇄와 최근 종료한 연쇄가 각각 무효화된 경우 집계를 생략하고 더 오래된 성공 결과를 반환하지 않는다. 네 앱은 이전 완료 표시를 지워야 한다. 대상 미확정·미연결 요청이 하나만 섞여도 전체 집계를 생략한다. 방 삭제 뒤 보조 기록까지 남은 행은 0건이다.
   - **지운 방 (`#3382`).** 보관했거나 지우는 중인 방의 `roomId`로 `POST /api/bots/rooms`를 부르면 `409 room_archived`이고 쓰기 0이다. `DELETE /api/bots/rooms/:id`는 `room.halted` 이벤트와 멈춤 카드 없이 `ARCHIVED`로 바꾸고 `room.updated`를 1건 보낸다.

---

## 40. 통합 세션 역할 정책 및 미지 역할 비파괴 격리 (`#801`)

이 절은 자동화 워커(`role = "worker"`) 생성 및 기존 DB의 구형·미지 역할 레코드가 있을 때도 정상 세션 조회·수정·실시간 연결이 깨지지 않도록 서버와 클라이언트의 단일 역할 정책을 고정한다(구 PR `#903` 재설계, `#797#issuecomment-7665347338`).

1. **단일 역할 정책 (와이어 정본 집합 및 경계).**
   - 조회(`GET /api/snapshot`, `GET /api/sessions/:id/snapshot`), 수정(`PATCH /api/sessions/:id` 등), 실시간 이벤트(WebSocket), 클라이언트 계약 스키마가 동일한 **와이어 정본 세션 역할 4종(`orchestrator` | `pm` | `agent` | `worker`)**을 사용한다.
   - `worker` 역할을 다른 역할로 치환하거나 서버 원문을 가짜 값으로 덮어쓰지 않는다.
   - **레거시 런타임 별칭 규칙:** 내부 도구 프로필 판정 등에 남아 있던 레거시 역할 별칭(`coder`, `explorer`, `researcher`, `readonly`, `read-only` 등 정본 4종 밖 값)은 와이어 정본 역할로 승격·자동 치환하거나 신규 세션에 허용하지 않는다.
   - **`§34.1` 검색 필터 경계:** `GET /api/search/transcripts`의 `role` 쿼리 필터는 `§34.1`의 기존 허용 집합(`pm` | `agent` | `orchestrator`)을 그대로 유지하며 이 절로 임의 확장하지 않는다.
2. **미지·구형 역할의 비파괴 격리 및 `400 invalid_session_role` 거부.**
   - 목록·전체 스냅샷(`GET /api/snapshot`)에서는 정본 4종 밖의 알 수 없는·구형 역할 세션이 DB에 남아 있더라도 정상 세션의 스냅샷 파싱·초기 동기화·WebSocket 연결·기존 본문 표시를 중단시키지 않도록 **비파괴 격리**한다.
   - 알 수 없는·구형 역할 세션에 대한 **단건 조회(`GET /api/sessions/:id/snapshot`), 수정(`PATCH /api/sessions/:id` 제목 변경 등), 신규 생성**은 DB 쓰기 전에 **`400 invalid_session_role`**로 거부하되 기존 저장 행을 덮어쓰거나 삭제하지 않는다.
3. **재연결 수렴.**
   - 자동화 수동 실행으로 신규 `worker` 세션이 추가돼도 기존 일반 세션의 실시간 연결, 기존 본문, 후속 이벤트는 각각 1회씩 유지되며 연결 단절·중복·역순 도착 뒤 최신 서버 스냅샷으로 수렴한다.

---

## 41. 대화 검색·포커스 턴 귀속 및 SCC 다중 출구 불변식 (`#988`·`#986`·`#987`)

이 절은 `GET /api/sessions/:id/snapshot` 대화 검색 결과 이동(`item` 포커스·`before` 커서 페이지네이션)과 부모-자식 순환 관계 귀속 계산의 Rust 단일 계약이다(구 PR `#989` → `#986`(구 PR `#990`)·`#987`(구 PR `#991`) 재설계, `#797#issuecomment-7665347338`).

1. **단일 DB 조회·포커스 분리·동률 커서 (`GET /api/sessions/:id/snapshot`).**
   - `GET /api/sessions/:id/snapshot`의 전체 응답과 부분 응답(`item`·`before`)은 단일 DB 조회 경로에서 일관되게 처리한다.
   - `item`이 최신 페이지 밖이면 소속 루트 턴 1개와 그 하위 대화를 `focused`로 분리해 반환하고, `before` 커서는 동일 시각(`createdAt` 동률) 턴도 누락·중복 없이 직전 페이지로 조회한다.
2. **순환 관계 SCC 묶기와 다중 출구 귀속 불변식.**
   - 부모 참조에 순환(무부모 상호 순환 포함)이 있으면 강연결요소(SCC)로 묶어 귀속 계산을 공유한다(선형 `O(V+E)` 방문 수 증가 목표; 64→1000개 순환 규모에서 방문 수를 별도 실측 검증한다).
   - **다중 출구 귀속 불변식:** SCC가 복수 출구(복수 루트 또는 복수 부모 후보)를 가질 때도 기존 부모·후보 선택 우선순위와 페이지 귀속 결과를 변경하지 않고 동일하게 보존한다. 선형화 방문 수 측정과 다중 출구·복수 루트 귀속 불변성은 각각 독립 검증한다.
3. **클라이언트 세대 분리 연동 (`#986`·`#987` 경계).**
   - 클라이언트는 연결별 인증 성공 세대와 검색 결과 세대를 분리하고 현재 항목 ID·커서로 종료를 판정한다. 앞선 요청의 지연 `401`이 후속 성공 로딩을 지우지 않으며, 현행 인증 세대의 `401`만 만료로 처리한다.

---

## 42. 원격 서버 CLI 업데이트 상태와 기기 앱 버전 경계 정합 (`#850`·`#1044`·`#1047`)

이 절은 원격 서버 프로바이더 CLI 3종(`claude`·`codex`·`agy`, §31·§32) 상태 조회·표시(`#850`, 구 PR `#992` 재설계)와 기기 앱·Desk 서버 업데이트 출처(§38, `#1044`·`#1047`) 사이의 공용 계약 경계다(`#797#issuecomment-7665347338`).

1. **3계층 출처 분리 (§38 정합).**
   - ① **기기 앱 버전**(Android `BuildConfig.VERSION_NAME`/`VERSION_CODE`, iOS `Bundle.main`, 웹 번들 메타, Mac `.app/Contents/Info.plist`), ② **원격 Desk 서버 버전**(`GET /api/updates`), ③ **원격 서버 프로바이더 CLI 3종 설치·갱신 상태**(소유자 웹·Mac: `GET /api/setup/status`, `GET /api/providers/:id/update`; 모바일은 `GET /api/updates`의 별도 필드 `cliUpdateSummary`(캐시 전용, §32.5)로만 읽기 전용 조회하며 `cliUpdateSummary`는 ② 계층의 서버 버전 필드(`latest`·`updateAvailable` 등)를 대체·혼용하지 않는다)를 별도 계층으로 유지하며 서로 대체·혼용하지 않는다.
   - Android의 원격 서버/CLI 업데이트(`#850`)와 기기 앱 스토어 업데이트(`#1047`)는 파일 소유권과 상태 모델을 분리한다.
2. **마지막 성공 캐시 vs 최신 관측 분리 및 설치 부정 우선.**
   - 마지막 성공 캐시와 최신 관측 상태를 분리 저장한다.
   - 최신 관측이 `installed = false`(미설치 또는 §31 깨진 설치)이면 과거 캐시의 `READY` 상태보다 **항상 우선**해 실행 불가로 판정한다. 설정 조회 실패와 `installed = false`가 겹쳐도 과거 `READY`로 실행 가능 표시를 복원하지 않는다.
3. **권한·오류·미확인 구분.**
   - 원격 클라이언트는 `403`(권한 거부, §7.6·§32·§38), `409`(충돌·보류·미룸, §32), `503`/`501` `capability_unavailable`(§28에 따라 상태 코드가 아니라 `code`로 판별), 미확인/오프라인을 구분해 표시하며 오프라인·부분 실패 시 캐시와 오류를 함께 보이되 설치·갱신 실행은 fail-closed로 차단한다.

---

## 43. 회고·문제 보고 사건 ID 집계·구기록 `exact=false` 하한 및 검증 복구 계약 (`#837`)

이 절은 프로젝트 회고·문제 보고 환류(`self_improvement`)의 중복 제거, 구기록 하한 표기, 검증된 원장 복구와 승인 초기화 경계다(구 PR `#1027` 재설계, `#797#issuecomment-7665347338`, 위험 결정 확정).

1. **사건 ID 집계 및 정밀 시각 보존.**
   - 동일 장애 보고, 롤백, 리뷰 상한, 회고 제안은 사건 ID(`dedupKey`/사건 식별자) 기준으로 집계해 중복 행과 이중 집계를 0건으로 막는다.
   - 구행 재저장·병합 시 기존 정밀 시각(`last_seen_at` 등)을 유실하거나 덮어쓰지 않는다.
2. **불완전 구기록의 `exact=false` 하한 표기.**
   - 사건 ID가 누락된 불완전 레거시 구기록이 포함된 집계는 정확값으로 표기하지 않고 **하한(lower bound)과 `exact: false`**로 명시 반환한다.
3. **검증된 원장 복구·승인 초기화·미상 작성자 `403` (확정 위험 결정).**
   - 작성자 정보가 누락된 구 제안은 **검증된 원장(감사·실행 기록)에서 출처가 증명된 경우에만** 작성자를 복구한다.
   - **검증된 원장으로 복구된 제안은 기존 승인 상태를 반드시 초기화해 재심사를 거치도록 한다**(이전 승인 자동 승계 금지).
   - 원장으로 작성자를 증명할 수 없는 **미상 작성자 제안은 `403`으로 차단**한다.
   - 관찰·가설·검증·적용을 분리하며, 검증과 재심사 완료 전 규칙·권한·보호 파일 변경 및 자동 배포를 금지한다.

---

## 44. 봇 대시보드 뷰어 만료 기준(벽시계·단조시계) 및 로컬 재평가 경계 (`#807`)

이 절은 봇 대시보드 두 형식(`page_blocks_v1`, `html_subset`)의 뷰어 표시·철회·만료 판정과 클라이언트 로컬 만료 재평가 규칙이다(구 PR `#980` 재설계, `#797#issuecomment-7665347338`, 위험 결정 확정).

1. **원본 vs 컴파일 결과 구분 및 안전 표시.**
   - 원본(`page_blocks_v1`·`html_subset`)과 컴파일 결과를 구분해 `columns` 누락 등 빈 상태에서도 예외 없이 구조와 텍스트만 안전하게 표시한다. 임의 스크립트, 위험 속성, 링크 자동 실행을 금지하고 뷰어 표시 상태를 실행 승인으로 취급하지 않는다.
   - 철회된 페이지는 재기동 전후 모두 `410`으로 거절하고 열린 뷰어에서 즉시 숨긴다.
2. **서버 만료 기준 (`max(wall_elapsed, mono_elapsed)` 및 재시작 영속 폴백).**
   - 서버 만료 판정은 절전(sleep)·시계 역행으로 만료가 늦춰지지 않도록 **벽시계 경과 시간과 단조시계 경과 시간 중 큰 값**(`max(wall_elapsed, mono_elapsed)`)을 적용한다.
   - 서버 재시작으로 프로세스 내 단조시계 기준이 초기화되면 DB에 영속 저장된 `expiresAt` 벽시계 기준으로 폴백해 재시작 전후 만료 판정이 해제되지 않게 유지한다.
3. **클라이언트 로컬 만료 재평가 경계 (확정 위험 결정).**
   - **활성·표시 중 만료 시각이 있는 데이터가 화면에 존재할 때만** 로컬에서 **최대 15초 주기**로 만료 여부를 재평가하며, 클라이언트 로컬 재평가에도 동일하게 **`max(wall_elapsed, mono_elapsed)`**를 적용한다(포커스 변경 없이 절전 만료 후 첫 재검사에서 숨김).
   - **이 재평가 주기에서는 네트워크 폴링을 전면 금지한다**(순수 로컬 시각·만료 판정만 수행).
   - 탭·창 **복귀(`visibilitychange`/`focus`) 및 재표시 시점에는 즉시 재확인**한다.
   - 화면이 비활성이거나 만료 대상 데이터가 없으면 **유휴 타이머를 즉시 해제**한다(백그라운드 상시 타이머 0건).
4. **`정한 일` 저장 (소유자 결정 2026-12-23, #2721).**
   - **`정한 일` 저장의 충돌 확인.** `GET /api/bots/:id/dashboard`와 `POST /api/bots/:id/dashboard/decisions`의 응답은 `decisionsVersion`(문자열)을 싣는다. 이 값은 저장된 `decisionItems`만으로 정하고, 지표·배치·목표 변경으로 바뀌지 않는다. `POST` 본문의 `expectedDecisionsVersion`은 선택이다. 있으면 같은 쓰기 트랜잭션 안에서 현재 값과 비교하고, 다르면 아무것도 저장하지 않고 `409 dashboard_decisions_conflict`를 반환한다. 없으면 비교하지 않고 기존처럼 목록 전체를 바꾼다.
   - **소유자가 정한 상태 보호.** 소유자가 아닌 주체와 `actorKind`가 `owner`가 아닌 요청은 `resolved`·`dismissed` 항목을 지우거나 상태를 바꿀 수 없다(`403 owner_confirmation_required`). 그 항목을 바꾸지 않고 그대로 포함한 요청은 허용한다.
   - **항목 id.** `itemId`가 없는 항목에는 같은 목록의 다른 항목과 겹치지 않는 id를 준다. 요청 안에 같은 `itemId`가 둘이면 `400 invalid_decisions_payload`로 거절한다.
   - **항목 수 상한.** `decisionItems`가 64개를 넘으면 아무것도 저장하지 않고 `400 invalid_decisions_payload`로 거절한다. 넘는 항목을 알리지 않고 버리지 않는다.
   - **충돌 뒤의 앱 동작.** 앱은 `409 dashboard_decisions_conflict`를 받으면 최신 목록을 다시 읽는다. 항목을 더하던 요청이면 최신 목록에 새 항목만 더해 다시 보내고, 그 밖의 변경이면 최신 목록을 보인 뒤 사용자가 다시 정하게 한다. 사용자가 쓰던 글은 지우지 않는다.

---

## 45. 실제 서버용 상태 기반 여정 생성·축소·재생 및 서명 검증 계약 (`#855`, `#1031` 대체)

이 절은 실제 `af-desk-server`를 대상으로 Rust 상태 모델에서 결정적 명령열을 생성·축소·재생할 때 빌드 동일성, 신뢰 서명 검증, 계약 버전 호환, 종료 코드, 기록·마스킹 불변식을 고정한다(소유자 승인 `#1031#issuecomment-7665462015`, 독립 설계 조정안 `#855#issuecomment-7665570092`, `#855` C50, 21건 재설계 편입; 구 PR `#1031`은 반례·이력으로 보존). 기존 계약의 상태로 표현하며 승인 없는 새 원장·응답 형식은 신설하지 않는다.

1. **판정 순서 · `SameBuildOnly` vs `AllowCrossBuildFixVerification` 게이트 · 실제 서버 바이너리 기준.**
   - `BuildIdentity` 판정에서 **실제 실행한 `af-desk-server` 바이너리 해시(`server_bin_sha256`) 동일성**과 러너·메타데이터(`runner_bin_sha256`, `--commit-sha`, `--build-id`)의 재현 조건을 분리한다.
   - **고정 판정 순서 (`#855#issuecomment-7665570092`):**
     1. **과거·현재 각각 인증:** 과거 반례 산출물과 현재 재생 결과의 서명·출처를 각각 인증한다(원문·비밀을 제거한 근거를 서명).
     2. **비교 조건 선검증:** 시나리오, 축소 입력, 실행 환경(`class_b_off` 등), 플랫폼 증거가 비교 가능한지 먼저 검증한다. 근거가 부족하면 수정 판정을 내리지 않으며 실행하지 않은 플랫폼은 다른 플랫폼의 증거로 대체하지 않는다.
     3. **재생 모드 및 바이너리 동일성 판정:**
        - 기본 재생 모드 **`SameBuildOnly`**는 `server_bin_sha256`가 불일치하면 **`HarnessError(2)`**로 거부한다.
        - `server_bin_sha256`가 동일한데 `--commit-sha`·`--build-id`·`runner_bin_sha256`만 바뀐 재실행에서 통과한 경우 수정 성공이 아니며 **`FlakyPass(4)`**로 판정한다.
        - **`FixedPass(0)`**는 명시적 **`AllowCrossBuildFixVerification`** 모드에서 ① 과거·현재 각각 인증, ② 비교 조건 선검증, ③ **다른 서버 바이너리(`server_bin_sha256` 상이)의 동일 조건 반복 확인 일관성**을 모두 통과한 경우에만 허용한다. 기존 반례와 변경 후 결과를 함께 남긴다.
2. **`ClassARunner` / 신뢰 판정 Keyed HMAC 서명 필수 (Fail-Closed 및 비밀 비노출).**
   - `authority: ClassARunner`를 포함한 신뢰 판정 경로는 과거·현재 모두 **검증된 keyed HMAC 서명(`provenance_mac`, `key_id`)**을 필수로 요구한다(`provenance_sha256` 재계산이나 `ClassARunner` 자기 신고만으로 통과 금지).
   - 서명 키 불일치·서명 누락·페이로드/서명 변조는 **`SignatureRejected(5)`**, 서명 키 부재(`AF_JOURNEY_SIGNING_KEY` 미설정 등)로 신뢰 검증이 불가능한 경우는 **`UntrustedLocal(6)`**로 fail-closed 거부한다(성공 판정 0건).
   - 서명 키 바이트와 비밀은 `Debug` 출력(파생 `#[derive(Debug)]` 금지, 마스킹 구현 필수)·로그·반례 산출물에 남기지 않는다(비밀 노출 0건). 유효 서명 대조군과 무효·누락·변조·키 부재 반례를 모두 검증한다.
3. **`STATE_MODEL_CONTRACT_VERSION` 상향 · `v1` 읽기 전용 제한 · 종료 코드 표.**
   - `commandsRedacted`, 분리된 `server_bin_sha256` 빌드 판정, keyed HMAC 서명 필드를 반영해 **`STATE_MODEL_CONTRACT_VERSION`을 `2`로 상향**한다(승인 없는 새 원장·응답 형식은 신설하지 않고 기존 계약 상태로 표현).
   - **`v1` 하위 호환 및 승격 금지:** 미서명 구버전(`v1`) 산출물은 읽기 전용으로만 열며, `ClassARunner` 신뢰 판정이나 `FixedPass(0)` 승격 시도는 **`HarnessError(2)`**로 fail-closed 거부한다.
   - **종료 코드 표 (확정 숫자 코드):**

     | 판정 (`ReplayVerdict` / 서명 상태) | 판정 조건 | 종료 코드 |
     |---|---|---|
     | `FixedPass` | 명시적 `AllowCrossBuildFixVerification` + 과거·현재 각각 인증 + 비교 조건 선검증 + 다른 서버 바이너리(`server_bin_sha256` 상이) 동일 조건 반복 확인 일관성 통과 | `0` |
     | `Reproduced` | 저장된 `failure_signature` 동일 재현 | `1` |
     | `HarnessError` | 기본 `SameBuildOnly`의 `server_bin_sha256` 불일치, `v1` 산출물 승격 시도, 비교 조건 미충족·미지원 계약 버전, 하네스 실행 오류 | `2` |
     | `DifferentFailure` | 저장된 시그니처와 다른 실패 발생 | `3` |
     | `FlakyPass` | 동일 서버 바이너리(`server_bin_sha256` 일치)에서 통과(메타데이터·러너만 변경된 경우 포함) | `4` |
     | `SignatureRejected` | 서명 키 불일치·서명 누락·페이로드/서명 변조(신뢰 판정 차단) | `5` |
     | `UntrustedLocal` | 서명 키 부재(`AF_JOURNEY_SIGNING_KEY` 미설정 등)로 비신뢰 로컬 상태(신뢰 판정 차단) | `6` |

4. **기록 순서 · 플랫폼 증거 일관성 · 외부 부작용 1회 안전성 · 본문 가림.**
   - `approval` 읽기 전용 부작용 검사 전에 단계 기록(`record_step`)을 선행해 축소(shrink) 시그니처 왜곡을 방지한다.
   - `LiveBrowserSession`/`NativePlatformDriver`와 오프라인 모의 DOM 계약(`offlineCacheContract: true`)의 `client_ui_evidence_complete`·`pending_platform_issues` 일관성을 강제하며, 실행하지 않은 플랫폼을 다른 플랫폼의 증거로 대체하지 않는다.
   - **외부 부작용 1회 안전성 경계:** 파일의 원자 교체(`rename`)만으로 외부 부작용 1회 안전성을 주장하지 않는다. 실제 저장 경계의 `requestId`와 결과를 대조해 **저장(커밋) 후 응답 유실·동시 재시도**에서도 실제 저장 행 1건과 원래 결과를 입증하며, 미확정 실행은 자동 재호출하지 않는다.
   - 명령열·트레이스·오류 메시지뿐 아니라 실제 DOM `text`/`label`을 포함한 사용자 본문·비밀 전 구간을 마스킹한다.

---

## 46. 비-GitHub 프로젝트 최근 자료 조회·전송 전 `materialRef` 재검증·비승인 체크리스트 영속 계약 (`#1194` 대안 A, `#1193`)

이 절은 `#1193`(홈과 프로젝트에서 최근 자료에 맞는 요청·봇·결과 연결) 중 계약 변경이 필요한 3개 범위(`B1`·`B3`·`B2`)에 대한 소유자 승인 대안 A(`#1194#issuecomment-7689646955`) 정본 계약이다. 정형 모델 `design/model/src/bin/project_materials_model.rs`(모델 19a·19b·19c)의 불변식(`M1`–`M6`, `S1`–`S5`, `C1`–`C4`)과 1:1로 대응한다. 기존 `af` 원장·중단 프로토콜(§0–§6)·`run.done` 유일 완료 진실(§2.1, §26.1)과 `GET /api/files` 원격 차단(§7.6, §30.6)은 약화하지 않는다.

### 46.1 B1 — 허용된 프로젝트 최근 자료 목록·미리보기 계약 (`projects.materials`)

1. **전용 엔드포인트 및 기능 표지.**
   - 목록 조회: `GET /api/projects/:id/materials?limit=<1..50, 기본 20>&q=<선택>`
   - 단건 미리보기·전송 전 검사: `GET /api/projects/:id/materials/:materialId?forSend=false|true`(`forSend` 기본 `false`)
   - 기능 표지(§28): `CapabilityId::ProjectsMaterials`(`"projects.materials"`).
   - `materialId`는 서버가 정규화된 프로젝트 상대 POSIX 경로에서 생성하는 불투명 안정 식별자다(예: URL-safe base64url 또는 서버 매핑 해시). 클라이언트가 임의의 절대 경로나 `..` 포함 상대 경로를 직접 조립해 우회하는 것을 금지한다.
   - 기존 `GET /api/projects/:id/files`와 `GET /api/files`는 이 기능에 재사용하지 않는다. `auth.rs`의 `is_ssh_attach_denied_path`와 `is_cds_denied_path`에서 `/api/files`·`/api/directories`·`/api/fs` 차단은 그대로 유지하며, 이 전용 `/materials` 경로만 허용한다.
2. **인증·원격 권한·`allowed_project_ids`·`mobile:readonly` (`M1`, `M2`, `M4`).**
   - 허용 범위: `local`, `ssh-attach`(`desktop:attach`), `mobile:standard`, `mobile:readonly`. 미인증·폐기 토큰은 `401 unauthorized`, `qa:node`는 `403 forbidden`으로 거절한다(`M1`).
   - `cds_` 모바일 토큰은 `allowed_project_ids`가 비어 있지 않을 때 `:id`가 포함되지 않으면 반드시 `403 project_forbidden`으로 거절한다(`M2`, `starter_issues.rs`와 동일 기준). 보관된 프로젝트(`archived_at IS NOT NULL`)는 `404`로 거절한다.
   - `mobile:readonly`가 `GET /api/projects/:id/materials/:materialId?forSend=true`를 호출하면 전송 전 검사라도 쓰기·전송 준비 경로로 판정해 **`403 readonly_forbidden`**으로 fail-closed 차단한다(`M4`). `forSend=false` 읽기 전용 목록·미리보기만 허용한다.
3. **비밀·내부·심볼릭링크·경로 탈출 차단 (`M3`).**
   - `af-protocol/src/policy.rs`의 단일 정책 상수(`FORBIDDEN_CONFIG_FILENAMES`, `.env`, `.env.*`, `FORBIDDEN_CONFIG_EXTENSIONS`, 보호 디렉터리 판정)를 재사용한다.
   - 보호 디렉터리(`.git`, `.agent-flow`, `.ssh`, `.aws`, `node_modules`, `<data_dir>`, `<data_dir>/vault`, 프로바이더 로그인 디렉터리)와 비밀 파일·확장자(`.pem`, `.key`, `.p12`, `.pfx`, `.keystore`, `.jks`, 대소문자 무시)는 목록에서 완전히 제외하고 단건 조회 시 **`403 material_permission_denied`**로 거부한다(파일 존재 여부·크기·발췌 누출 0건).
   - 심볼릭 링크 및 TOCTOU 치환 방어: 프로젝트 루트에서 대상 파일까지 경로 구성요소별(component-wise) `symlink_metadata()`/`file_type().is_symlink()` 순회로 중간 디렉터리·최종 대상의 심볼릭 링크를 목록 제외 및 단건 거절(`403 material_permission_denied`)한다. 추가로 `canonicalize(target).starts_with(canonicalize(project_root))`로 `..`, NUL 바이트, 루트 이탈 경로를 전면 차단하며, 실제 미리보기·SHA-256 바이트 읽기는 `O_NOFOLLOW` 플래그로 연 일반 파일 디스크립터에서만 수행해 검사-열기 사이의 심볼릭 링크 치환 경합(TOCTOU)을 닫는다.
4. **정렬·응답 스키마·캐시·읽기 무부작용 (`M5`, `M6`).**
   - 목록 정렬: `mtime DESC, relPath ASC`(결정적 동률 정렬).
   - 단건·목록 항목 공통 메타데이터:
     ```json
     {
       "materialId": "opaque-id",
       "projectId": "string",
       "relPath": "docs/draft.md",
       "title": "plain text (control chars stripped, max 140 chars)",
       "kind": "document | notes | code | data | other",
       "sizeBytes": 4096,
       "mtime": "RFC3339",
       "sha256": "64-char lowercase hex",
       "excerpt": "plain text (control chars stripped, max 280 chars)",
       "truncated": false
     }
     ```
   - `kind`는 프로젝트 이름 추정이 아니라 서버의 파일 메타데이터·내용 검사로 판정하는 닫힌 5종(`document` \| `notes` \| `code` \| `data` \| `other`)이다.
   - 단건 미리보기 응답은 `content`(UTF-8 안전 상한 `<= 65536` 바이트, 초과 시 `truncated: true`; 바이너리는 `previewAvailable: false`, `content: null`)를 함께 싣는다.
   - 모든 `200` 응답은 HTTP 헤더 **`Cache-Control: no-store`**를 필수로 포함한다(`M5`).
   - 목록·미리보기 읽기는 세션 생성 **0건**, 전송 **0건**, DB 쓰기 **0건**, 유료 모델 호출 **0건**을 보장한다(`M6`).

### 46.2 B3 — 전송 전 서버 권위 `materialRef` 재검증 계약 (`sessions.material_ref_guard`)

1. **적용 전송 엔드포인트 및 기능 표지.**
   - 대상 전송 경로 5종(별칭 포함):
     - `POST /api/sessions` (신규 세션 생성 전송)
     - `POST /api/sessions/:id/messages` (기존 세션 후속 전송, `creates_session = false` — DB 메시지 쓰기·프로바이더 호출 이전에 동일한 5단계 사전 재검증을 수행하며 4단계에서 `materialRef.projectId == session.projectId`를 강제하고 세션에 일치하는 프로젝트가 없으면 거절)
     - `POST /api/orchestration/home/project-request`
     - `POST /api/bots/:id/messages`
     - `POST /api/bots/rooms/:roomId/messages` 및 별칭 `POST /api/rooms/:roomId/messages`(§39)
   - 기능 표지(§28): `CapabilityId::SessionsMaterialRefGuard`(`"sessions.material_ref_guard"`). `materialRef`가 요청 본문에 없는 일반 전송은 기존 계약을 그대로 따른다. `materialRef`가 포함됐으나 표지가 `disabled`이면 `503 capability_unavailable`로 거절한다.
   - 요청 본문 선택 필드 스키마:
     ```json
     {
       "materialRef": {
         "id": "string (materialId from §46.1)",
         "projectId": "string",
         "sha256": "string (64-char lowercase hex)",
         "kind": "document | notes | code | data | other"
       }
     }
     ```
2. **고정 서버 재검증 순서 (세션·턴·메시지·프로바이더 실행 이전 선행 실행).**
   서버는 어떠한 세션 생성, DB 메시지 저장, 프로바이더 호출도 시작하기 전에 아래 5단계를 순서대로 재검증한다:
   1. **권한 재검증 (`S1`):** 호출자 인증·`mobile:readonly` 차단·`allowed_project_ids` 포함·§46.1 비밀/내부/심볼릭링크/루트 경계 검증. 실패 시 **`403 material_permission_denied`**(프로젝트 비허용은 `403 project_forbidden`, 읽기 전용은 `403 readonly_forbidden` 허용 — 모두 HTTP `403`·부작용 0건).
   2. **존재 재검증 (`S1`):** 대상 정규 파일이 디스크에 살아 있고 읽기 가능한지 확인. 삭제·이동·접근 불가 시 **`410 material_unavailable`**.
   3. **SHA-256 및 라이브 `kind` 버전 재검증 (`S2`):** §46.1(3)의 구성요소별 `symlink_metadata` 순회와 `O_NOFOLLOW`로 연 파일 디스크립터에서 현재 파일 바이트의 SHA-256과 서버 판정 `live_kind`를 다시 계산한다. 서버가 검증한 `live_kind`가 유일한 권위 값이며, `materialRef.sha256 != live_sha256`이거나 클라이언트가 보낸 `materialRef.kind != live_kind`(예: 실제 `"document"` 파일에 `"code"`로 위조 제출)이면 즉시 **`409 material_version_mismatch`**로 거절한다(세션 0건·전송 0건·초안 및 첨부 보존).
   4. **수신자·프로젝트 일치 재검증 (`S3`):** `materialRef.projectId`가 요청 대상(신규 세션의 대상 프로젝트, 기존 세션 `POST /api/sessions/:id/messages`의 `session.projectId` — 세션에 일치하는 프로젝트가 없거나 미바인딩이면 즉시 거절 —, 홈 프로젝트, 바인딩된 봇/룸 프로젝트 및 유효 멤버)과 일치하는지 확인. 불일치 시 **`409 material_recipient_mismatch`**.
   5. **자료-요청 정합성 재검증 (`S3`):** 서버 Rust 분류기가 클라이언트 입력 `materialRef.kind`가 아니라 3단계에서 서버가 재산출한 유일 권위 `live_kind`와 대상 요청 작업 분류를 대조한다(예: 비코드 `document`/`notes` 원고·행사 메모 자료에 코드 변경·PR 검토·브랜치/병합 요청을 조합한 경우). 불일치 시 **`409 material_request_mismatch`**. 시안 `home.js`의 하드코딩 정규식을 클라이언트 권위 규칙으로 복제하는 것을 금지하며, 서버가 유일한 판정 주체다.
3. **거절 시 무부작용 및 초안·첨부 보존 (`S4`, `S5`).**
   - 오류 응답은 표준 봉투 `{"error":{"code":"<위 코드>","message":"…"}}`를 따른다(§28).
   - 위 어느 단계에서든 거절되면 서버는 **세션 생성 0건, 전송 실행 0건, DB 메시지 기록 0건, 프로바이더 호출 0건**을 보장한다(`S4`).
   - 클라이언트(Web·GPUI·Android·iOS)는 `403`/`409`/`410` 거절 시 사용자의 입력 초안 텍스트와 첨부를 절대 삭제하지 않고 보존하며(`S5`), 서버 오류 사유와 함께 자료 새로고침·연결 해제·대상 전환 선택지를 제공한다.
4. **검사한 자료를 모델 입력에 넣기 (소유자 결정 2026-12-23, #2612).**
   - 서버는 검사를 통과한 자료의 경로, 종류, SHA-256과 본문(최대 `65536`바이트)을 모델에 보내는 글에 넣는다. 본문은 비밀 값 검사를 통과한 것만 넣는다. 잘렸거나 넣지 않았으면 그 사실을 함께 적는다.
   - 글이 아닌 자료는 본문을 넣지 않고 기존 첨부 경로로 보낸다.
   - 사용자의 요청과 자료는 구역을 나눈다. 자료 안의 글은 지시가 아니라 자료라고 적고, 자료의 글이 구역을 끝내지 못하게 바꿔 적는다.
5. **보내기 직전 재검사 (소유자 결정 2026-12-23, #2612).**
   - 서버는 `materialRef`를 요청과 함께 저장하고, 아직 보내지 않은 요청은 프로바이더를 실행하기 직전에 자료를 다시 검사한다. SHA-256이나 `kind`가 다르면 보내지 않고 **`material_version_mismatch`**로 실패 처리한다. 보내지 못한 요청의 글은 대화에 남긴다.

### 46.3 B2 — 비승인 대화 결과 카드 체크리스트 영속 계약 (`bots.result_checklists`)

1. **승인 생성 및 `run.done` 완료 진실과의 물리적 분리 (`C1`, `C2`).**
   - 1:1 봇 대화 결과 카드의 비승인 체크리스트(예: 행사 준비 목록 체크 유지)는 `POST /api/bots/:id/genui/:blockId/submit`(승인 요청 `approvalId` 생성 경로)으로 라우팅하는 것을 금지한다. 체크리스트 토글로 생성되는 `bot_approvals` 행은 **0건**이어야 한다(`C1`).
   - 체크리스트 항목의 일부 또는 전체 체크 완료는 `af` 코딩 실행의 완료 근거가 아니며 `run.done` 진실을 변경하지 않는다(§2.1, §26.1). 모든 조회·수정 응답은 명시적으로 **`"isRunDoneTruth": false`**와 **`"createsApproval": false`**를 싣는다(`C2`).
   - 세션 단위 체크리스트는 기존 `GET/POST/PATCH /api/sessions/:id/work-items`(`isRunDoneTruth: false`, `work_items.rs`)를 그대로 사용한다.
   - **에이전트의 끝냄 보고(`doneReport`).** 세션 할 일은 선택 칸 `doneReport`를 싣는다. 값은 `null`이거나 `{"evidence","reportedAt"}`다. MCP 도구 `desk_session_work_items_transition`은 `status`가 `in_progress`일 때만 선택 값 `doneEvidence`(빈 글이 아닌 2,000자 이하, 비밀은 가린다)를 받고, 받으면 `doneReport`를 적는다. 상태는 `in_progress` 그대로이고 `verified_done`이 되지 않는다. `user_confirmed`와 프로바이더 할 일 목록은 근거로 받지 않으며 오류 코드는 끝냄 근거와 같다. 사람이 `PATCH`로 끝냄(`verified_done`)을 정할 때는 지금처럼 `evidenceRef`를 보내야 한다. 서버가 `doneReport`를 근거로 저절로 옮기지 않는다. 보고한 뒤 누구든 상태나 제목을 바꾸거나 `doneEvidence` 없이 다시 옮기면 `doneReport`는 `null`이 된다. 보고는 모델 호출, 푸시, 승인을 만들지 않고 `run.done`과 관계가 없다. 바뀌면 `session.work_items.updated`를 지금처럼 1건 보낸다. 누가 읽고 쓸 수 있는지는 바뀌지 않는다.
2. **전용 엔드포인트·DB 경계 및 기능 표지 (`C3`, `C4`).**
   - 기능 표지(§28): `CapabilityId::BotsResultChecklists`(`"bots.result_checklists"`).
   - 조회: `GET /api/bots/:id/result-checklists/:blockId`
   - 토글 저장: `PATCH /api/bots/:id/result-checklists/:blockId/items/:itemId` (본문 `{"checked": true | false, "conversationId"?: "string"}` — 비영속 필드를 두지 않아 요청 본문·SQLite 표 `bot_result_checklist_items`·응답 `{ itemId, checked, updatedAt }`를 100% 일치시킨다)
   - 응답 스키마:
     ```json
     {
       "botId": "string",
       "blockId": "string",
       "conversationId": "string | null",
       "items": [
         {
           "itemId": "string",
           "checked": true,
           "updatedAt": "RFC3339"
         }
       ],
       "isRunDoneTruth": false,
       "createsApproval": false
     }
     ```
   - DB 경계(`af-desk-db`, 추가 전용 마이그레이션): 전용 표 `bot_result_checklist_items`에 복합 기본키 `(bot_id, block_id, item_id)`로 영속한다(`bot_id`, `block_id`, `item_id`, `conversation_id`, `checked`, `updated_at`, `updated_by_actor`). `bot_approvals`, `af_delegations`, `af` 원장 파일에는 쓰지 않는다.
   - 식별자·상한·대화 결속·승인 블록 충돌 검증 (`C1`, `C3`):
     - `blockId`와 `itemId`는 안전한 ASCII 문자 집합(`[A-Za-z0-9._:-]`) 및 길이 `1..=128`로 제한하고, `(bot_id, block_id)`당 저장 항목 상한은 `<= 100`으로 제한한다(기존 `itemId` 갱신은 허용, 신규 삽입이 상한 초과이거나 형식·길이 위반이면 **`400 invalid_checklist_input`**으로 거절).
     - `conversationId` 결속 일관성: `(bot_id, block_id)`가 이미 다른 `conversation_id`에 결속돼 있거나 요청 `conversationId`가 해당 봇의 대화가 아니면 **`409 checklist_conversation_mismatch`**로 거절한다(기존 행 미변경).
     - 승인 블록 충돌 거절: `blockId`가 승인 요청을 담는 블록(`bot_approvals` 행 존재 또는 승인 동작 카드 블록)을 가리키면 **`409 checklist_approval_block_conflict`**로 거절하고 `bot_approvals`와 체크리스트 행을 변경하지 않는다(`C1`).
   - 권한 가드(`C3`): `GET`은 `local`·`ssh-attach`·`mobile:standard`·`mobile:readonly` 허용(`qa:node`·미인증 `401`/`403`, 봇이 프로젝트에 바인딩된 경우 `allowed_project_ids` 강제). `PATCH`는 `mobile:readonly`에 **`403 readonly_forbidden`**, 비허용 프로젝트·타 호스트/소유권 불일치에 **`403 project_forbidden`**(또는 `403 forbidden`), 존재하지 않는 봇에 `404`를 반환한다.
   - 왕복·재연결 영속(`C4`): 클라이언트는 대화 재진입, 홈·다른 탭 왕복, 네트워크 재연결 시 `GET /api/bots/:id/result-checklists/:blockId`로 서버 영속 상태를 재수화한다. `bots.result_checklists` 표지가 `disabled`/미지원인 서버에서는 `genui/submit` 우회나 거짓 영속 표시를 금지한다.

### 46.4 정형 모델 검증 및 비모델화 항목 검증 기준

- **정형 모델 (`IMPLEMENTER-GUIDE §8`):** `design/model/src/bin/project_materials_model.rs`(모델 19a·19b·19c, 출력 `design/model/project_materials_output.txt`)가 대안 A 설계에서 `M1`–`M6`, `S1`–`S5`, `C1`–`C4` 반례 `0`건과 기준선 3종 + 단일 결함 변이 19종의 기대 반례 100% 검출을 증명한다. `abort_model`과 `gates_model`은 전이 무변경으로 반례 `0`건을 유지한다.
- **모델로 표현할 수 없는 구현 세부 및 필수 재현 검증 명령:**
  1. HTTP JSON 필드 대소문자·봉투 형식 및 `Cache-Control: no-store` 헤더 실측: 서버 통합 시험(`af-desk-server` B1/B3/B2 E2E) 및 `curl -i` 실서버 검증.
  2. OS 파일시스템 경로 구성요소별 `symlink_metadata` 순회·`O_NOFOLLOW` 파일 열기(TOCTOU 심볼릭 링크 치환 방어)·대소문자 무시 경로 정규화(`canonicalize`) 및 `FORBIDDEN_CONFIG_FILENAMES` 실파일 차단: 임시 디렉터리에 `.env`, `.env.local`, `.git/config`, `.agent-flow/x`, 중간 디렉터리·최종 파일 탈출 심볼릭 링크를 배치한 Rust 통합 시험.
  3. 실파일 바이트 SHA-256 계산, 전송 직전 디스크 수정 드리프트 및 클라이언트 위조 `materialRef.kind != live_kind` 거절(`409 material_version_mismatch`, `POST /api/sessions/:id/messages` 포함 5개 전송 경로): 실파일 수정 전후 및 위조 `kind` 제출 `POST` 통합 시험.
  4. SQLite `bot_result_checklist_items` DDL 마이그레이션, 서버 재기동 후 재수화, `bot_approvals` 행 0건, `blockId`/`itemId` 형식·길이·`<= 100` 상한(`400`), `conversationId` 불일치·승인 블록 충돌(`409`) 검증: `af-desk-db`·`af-desk-server` 통합 시험.
  5. Web·GPUI·Android·iOS 4플랫폼 초안·첨부 보존 및 홈 왕복 체크 상태 유지: 각 플랫폼 실서버 E2E 및 `#1042` 4플랫폼 실기기 대조 검증.

---

## 47. 개인 대화 말투 제안 Phase 1 — 직접 예문 MVP 서버 계약 (`#1082` 선택지 (가))

이 절은 `#1082`의 직접 예문 범위와 `#1748`의 서버 완성 신호를 정한다. 서버가 허용된 신호만 집계하고, 규칙으로 제안 여부를 정하고, 한 기기에만 표시 권리를 주고, 말투 예문으로는 직접 저장을 요청한 글만 쓴다. §47.9의 기본 답장 초안은 예문과 분리한다. 화면 설계는 `#1401`이 다룬다.

### 47.1 범위와 Phase 2 이연

- **포함:** 신호 기록, 규칙 기반 제안 판정, 24시간 전역 상한, 기능별 7일 재노출 금지, 단일 기기 표시 권리, 본인 계정에 연결된 기기의 직접 예문 저장·삭제·철회와 기기별 접근 승인·취소.
- **Phase 2로 미룸:** 메일 보낸편지함 커넥터 범위(목록 조회·선택 본문 분석 동의), AI 선택과 무추천·규칙·AI A/B 비교 실험, 예문 관리·기기 권한 이외의 추천 카드 UI.
- **하지 않음:** 메일·주소록·키 입력·그룹 기록 수집, 입력 원문 저장, 발송 API 호출, 제안 판정용 모델 호출. 모델은 사용자가 직접 요청한 §47.9의 기본 초안 생성과 §47.10의 초안 한 건에 대한 말투 변환에만 사용한다. 추천 카드에서 발송하지 않는다.

### 47.2 기능 표지와 접근 권한

1. 표지는 §28의 `personal_assist.reply_style`(`CapabilityId::PersonalAssistReplyStyle`)이다. 기본 `disabled`이면 모든 `/api/personal-assist/**` 요청은 작업 없이 `503 capability_unavailable`(`reason: "disabled"`)이다. 핸들러도 같은 표지를 다시 확인한다.
2. 표지가 `available`이면 웹·Mac·Android·iOS에 같은 계정 경계를 적용한다. 서버가 인증한 소유자 세션(`desktop_owner:*`·`ssh_attach:*`)과 소유자가 본인 계정에 연결한 쓰기 가능한 `mobile:standard` 세션만 해당 계정의 판정·표시·피드백·선호와 예문 조회·저장·삭제·철회를 허용한다. 모바일 범위만으로 소유자를 추정하지 않는다. 읽기 전용·봇·QA·미연결 기기는 `403 owner_required`다. 이 허용은 다른 소유자 전용 기능과 신호 신고에 적용하지 않는다.
   - 서버는 유효한 세션에서 연결한 계정과 기기 식별자를 구한다. 요청의 `accountId`나 `deviceId`는 권한 근거가 아니다. 연결이 확인되지 않거나 다른 계정을 지정하면 조회와 변경을 `403 owner_required`로 거절한다. 식별자로 찾은 예문과 제안도 현재 계정에 속해야 한다. 다른 계정의 항목은 없는 항목과 같은 404다.
   - 서버는 기기 접근 승인 취소·연결 해제와 읽기·쓰기 확정을 직렬화한다. 취소 전에 시작한 요청도 확정과 응답 직전에 같은 승인 세대인지 다시 확인한다. 취소 후 재허용해도 예전 세대의 결과는 폐기한다. 새 승인은 현재 연결에서 가능하다. 기기 연결 해제 후에는 새 세션이 필요하다.
3. 전환이 끝나지 않았거나 실패하면 모든 §47 요청은 503이다. 전환 성공 후 폐기된 신고는 표지 비활성 503, 인증된 소유자 이외 403, 소유자 405 순서로 본문을 읽지 않고 종료한다. 활성 경로는 표지(503), §47.2 2항의 허용 주체(403), 본문 형식(400), 값 검증(422), 인증 주체에 연결된 본인 계정 일치(403), 상태 충돌(404·409·410) 순서다. 식별자로 찾는 다른 계정의 자료는 404로 숨긴다.

4. **기기별 확인.** 서버는 설치 소유자의 개인 계정에 서버가 발급한 영속 식별자를 쓴다. 모델 제공자 계정, 이름, 장치 이름, 클라이언트가 보낸 ID로 추정하지 않는다. 신뢰할 수 있는 소유자 연결이 없으면 403으로 닫는다. 로컬 소유자 로그인과 인증한 원격 소유자 로그인은 서버가 해당 소유자에 연결한 범위에서만 사용한다.
   - 플랫폼과 사용자 입력으로 주체를 정하지 않는다. 서버가 로컬 접속으로 인증한 웹·Mac의 `desktop_owner:local-human`만 로컬 소유자다. 유효한 `ssh_attach:*`로 인증한 원격 웹·Mac은 원격 소유자다. 두 소유자 모두 서버가 확인한 설치 소유자 계정에서만 별도 모바일 승인 없이 §47.2 2항을 쓴다. 두 소유자는 모바일 승인 대상이 아니다. 원격 소유자는 기기 승인 조회·변경을 할 수 없다. 그 밖의 원격 연결에 소유자 지위를 부여하지 않는다.
   - 웹·Mac·Android·iOS 중 어느 앱이든 페어링 세션이면 모바일 범위를 따른다. 신규·기존 `mobile:standard`는 기본 미승인이다. 로컬 소유자만 본인 계정과 기기 정보·연결 시각을 확인하고 기기별로 허용한다. 미확인 기기는 해제 후 새로 페어링한다. 자기 승인과 일괄 승인은 금지한다. 기존 일반 대화 권한은 유지한다. 프로젝트가 제한된 모바일 세션(`allowed_project_ids` 비어 있지 않음)은 프로젝트 소속이 없는 `/api/personal-assist/**` 쓰기를 `403 forbidden`으로 거절하고, 제한이 없는 `mobile:standard`는 기존 기기 승인 정책을 따른다.
   - 서버는 확인 시 현재 계정과 유효한 기기 세션을 재검사하고 그 조합에만 접근을 허용한다. 미승인에서 승인으로 바뀔 때마다 서버가 새 승인 세대를 발급한다. 동일 결정의 반복은 세대를 바꾸지 않는다. 요청 접수 시 서버가 확인한 세대를 읽기·쓰기 확정 직전과 응답 직전에 현 세대와 대조한다. 클라이언트가 세대를 지정할 수 없다. 취소와 확정을 직렬화해 이전 세대의 미확정 쓰기를 거부하고 이전 응답을 폐기한다. 같은 연결을 즉시 다시 허용해도 같다. 개별 승인 취소는 해당 세션의 §47 접근 승인만 무효화한다. 세션과 일반 대화는 유지한다. 개별 연결 해제·세션 종료나 만료는 해당 세션과 그 접근 승인을 함께 무효화한다. 전체 연결 해제는 모든 페어링 세션을 무효화한다. 소유 계정 전환은 이전 계정의 모든 접근 승인을 무효화한다. 재연결·재시작·복원으로 무효화한 승인을 되살리지 않는다. 계정에 저장된 예문은 유지한다.
   - `GET /api/personal-assist/context`는 본인 확인을 마친 현재 연결에만 `200 {accountId,deviceId}`를 반환한다. 쿼리나 본문으로 계정·기기를 선택하지 않는다. 응답은 캐시하지 않는다. 표지 비활성은 503, 인증 만료·해제는 기존 인증 단계의 401, 미확인 연결은 403이다. 재조회가 끝날 때까지 이전 값을 표시하지 않는다.
   - `GET`과 `PUT /api/personal-assist/devices/:deviceId/access`는 인증된 로컬 소유자만 호출한다. 대상 ID는 기기 목록의 활성 `mobile:standard` 세션 ID다. 같은 물리 기기라도 새 세션에 이전 ID를 재사용하지 않는다. GET은 본문과 쿼리 없이 현재 계정의 권한을 조회하며 응답은 캐시하지 않는다. PUT 본문은 `{accountId,allowed:boolean}`이다. 본인 계정 외 요청과 원격 호출은 `403 owner_required`, 사라진 대상은 404, 성공은 `200 {allowed}`다. 반복된 같은 결정은 중복 권리를 만들지 않는다. 승인 취소는 일반 대화 연결을 유지하고 이 기능의 접근만 즉시 차단한다.
   - 두 GET 경로의 쿼리나 본문은 인증·권한 확인 뒤 `400 invalid_request`로 거부한다. 두 GET 응답은 `Cache-Control: no-store`다. 기기 관리 GET·PUT은 호출자가 로컬 소유자가 아니면 `403 owner_required`다. 현재 설치에 페어링한 미승인 세션도 승인 대상에 포함한다. 다른 계정에 바인딩된 세션·비활성·읽기 전용·봇·QA·소유자 등 대상 밖의 ID에는 동일한 `404 device_not_found`를 반환한다.
   - 서버는 접근 취소 즉시 해당 세션의 개인 자료 전송을 중단한다. 인증된 `/ws`의 개인 알림은 계정과 세션을 확인한 단독 전달만 허용한다. 전체 방송과 재생은 금지한다. 개별 승인 취소 또는 소유 계정 전환 시 이전 권한으로 연결된 각 해당 세션에 `personal_assist.access_revoked`를 단독 전송하고 이전 세대의 개인 알림을 차단한다. 같은 세션을 다시 허용하면 서버는 기존 `/ws`에서 새 승인 세대의 개인 알림만 즉시 재개한다. 재접속은 필요 없다. 연결 해제 시에는 통신을 종료한다. 취소 알림 수신 여부와 무관하게 서버는 이후 접근을 거부한다.
   - 네 앱은 접근 취소·연결 해제·인증 실패·로그아웃·계정 전환·연결 상실 시 즉시 예문·임시 입력·카드를 지우고 진행 중인 요청을 취소한다. 이전 세대의 응답은 폐기한다. 권한을 다시 확인할 때까지 조회와 변경을 차단한다.

#### 47.2.1 개인 답장 말투 기능의 출시와 중지 (#1751)

[소유자 결정](https://github.com/chonamdoo/agentflow-desk/issues/1751#issuecomment-7808364660)에 따라 기본값은 꺼짐이다. 이 계약을 병합해도 출시 표지는 바뀌지 않는다.

**출시 가능 여부**

- 서버 배포본은 #1748·#1749·#1750 구현이 병합되고 동일한 계약을 지원하는 웹·Mac·Android·iOS의 배포와 검증이 끝난 경우에만 출시 가능으로 표시한다. 배포본의 읽기 전용 기록에 배포 식별자, 구현 커밋, 네 앱의 버전과 검증 결과를 묶는다. 누락·불일치·하위 버전 복귀 시 꺼짐이다. 클라이언트의 버전 주장이나 일반 설정값으로 이 기록을 대체하지 않는다.
- 출시 전 검증은 배포하지 않는 격리 환경에서만 시행한다. 실제 서버와 네 앱을 쓰고 외부 모델만 대체한다. 출시용 바이너리에 이 조건을 우회하는 API·환경 변수·숨은 설정을 두지 않는다.
- 설정 경로는 기존 `PATCH /api/settings`다. 인증된 설치 소유자만 `personalAssist.replyStyleEnabled` 불리언 한 항목을 단독으로 바꾼다. 말투 예문에 대한 모바일 승인은 설정 권한이 아니다. 인증 없음은 401, 그 외 권한 없음은 403, 잘못된 형식이나 혼합 변경은 400이다. 출시 증거가 없거나 안전 중지 상태에서 켜려 하면 409로 거절한다. 소유자의 끄기 요청은 출시 가능 여부와 무관하게 허용한다. 같은 값의 반복은 효과를 중복시키지 않는다.
- 서버가 표지와 현재 기능 세대를 결정한다. 최초 설치, 활성화 근거 소실, 상태 조회 실패, 미완료 전환은 꺼짐이다. 재시작이나 업데이트로 이전에 중지한 기능이 자동으로 켜지지 않는다. 이전 버전 앱은 표지가 없으면 기존 기본 초안 화면만 유지한다.

**안전 중지**

1. 서버는 승인 전 자료 조회, 다른 계정 자료 노출, 요청 없는 저장, 요청 없는 발송, 중복 실행, 수신자 변경을 각각 검증한다. 거절한 시도와 실제 발생을 분리한다. 실제 위반이 한 건이라도 확인되거나 판정 상태를 읽지 못하면 즉시 차단한다. 판정 상태 조회 실패 자체는 위반 건수에 포함하지 않는다. 위반 기록에는 중지 당시의 배포 식별자, 사건 종류, 발생 건수만 남긴다. 초안·예문·수신자·검증값을 남기지 않는다.
2. 수동 끄기, 안전 중지, 출시 근거 소실, 상태 조회 실패를 포함한 모든 비활성 전환은 승인 변경과 같은 잠금에서 새 접근을 먼저 막고 기능 세대를 바꾼다. 진행 중 요청은 확정 직전과 응답 직전에 세대를 다시 확인한다. 이전 세대의 실행·쓰기·본문 반환을 금지한다. 꺼진 동안 모든 `/api/personal-assist/**` 요청은 §47.2의 503으로 끝난다. 설정 경로는 이 접두사 밖에 둔다.
3. 모든 비활성 전환에서 열린 제안과 표시 예약을 무효화하고 §47.9에 따라 초안 본문과 입력 검증값을 폐기한다. 저장 예문과 기존 거부 의사, 본문이 없는 중복 방지 기록은 유지한다. 정리에 실패하면 차단을 유지하고 다음 접근 허용 전에 정리를 재시도한다. 세대 변경을 저장하지 못하면 접근을 계속 막고 복구 직후 세대 변경과 정리를 먼저 완료한다. 근거와 상태가 회복돼도 소유자가 다시 켜야 한다. 실제 위반에 따른 안전 중지 기록은 수동 끄기와 재시작 뒤에도 유지한다. 이 경우 새 배포본의 읽기 전용 기록에 중지 당시 배포 식별자와 발생한 각 사건 종류에 대한 해소 검증 통과가 모두 있어야 한다. 같은 배포본이나 관련 없는 업데이트는 계속 409로 거절한다. 해소 검증 뒤 소유자의 명시적 켜기와 새 세대 확정을 같은 트랜잭션으로 완료할 때만 해당 안전 중지를 해소 처리한다. 배포만 하거나 트랜잭션이 실패하면 해소하지 않는다. 해소한 사건은 이후 배포를 막지 않는다.
4. 서버는 저장소별로 한 실행 주체만 이 기능에 접근하도록 배타권을 유지한다. 배타권을 얻지 못했거나 잃은 인스턴스는 읽기와 쓰기를 모두 차단한다. 사용을 허용하기 전에 복구가 필요하다는 표시를 영속화한다. 정상 종료 시 진행 중 요청이 모두 종료되고 상태 저장과 정리가 끝나야 해당 표시를 지운다. 기동·인계 시 표시가 남았거나 정상 종료를 입증할 수 없으면 이전 활성값을 무시한다. 세대 교체와 정리를 먼저 완료하고 소유자의 재활성화까지 차단한다. 실제 위반 여부를 확인할 수 없으면 재활성화도 허용하지 않는다.
5. 서버는 기존 연결에 본문 없는 표지 변경을 알린다. 네 앱은 비활성·표지 누락·연결 상실 또는 해당 기능의 503을 받으면 열린 카드와 임시 내용, 늦게 도착한 결과를 폐기한다. 다시 연결할 때 사용 가능 상태와 현재 권한을 확인하기 전에는 카드를 표시하지 않는다.

**해소 증명·표지 변경 알림·복구 표시 해제 계약**

- **위반·복구 해소 증명 스키마 (`personal_release/manifest.json`) 및 해소 기록 (`personal_assist_safety_resolutions`).** `release` 객체는 배포마다 중복 없이 단조 증가하는 고유 양의 정수 `deploymentRevision`(1 이상, 배포 간 재사용 금지; 누락·0·음수·비정수는 증거 없음)을 필수로 두고, 선택 배열 `resolvedStops`와 `resolvedRecoveries`를 둘 수 있다(각각 생략 시 빈 배열로 본다). `null`, 비배열, 알 수 없는 필드, 중복 필드, 객체 자리의 배열은 증거 없음이다.
  - `resolvedStops` 각 항목은 객체이며 `deploymentId`(중지 당시 배포 식별자, 1–128자 불투명 ID, 현재 `release.deploymentId`와 달라야 함), `kind`(`personal_assist_safety_stops.kind` 6종 중 하나: `unapproved_access`, `foreign_account_exposure`, `unrequested_save`, `unrequested_send`, `duplicate_execution`, `recipient_change`), `evidenceSha256`(64자리 소문자 16진수, 전부 0 제외) 세 필드를 모두 갖춘다. `(deploymentId, kind)` 중복이나 형식 오류는 증거 없음이다.
  - `resolvedRecoveries` 각 항목은 객체이며 `deploymentId`(강제 종료 당시 `armed_deployment`, 1–128자 불투명 ID, 현재 `release.deploymentId`와 달라야 함), `evidenceSha256`(64자리 소문자 16진수, 전부 0 제외) 두 필드를 모두 갖춘다. `deploymentId` 중복이나 형식 오류는 증거 없음이다.
  - `personal_assist_safety_stops`의 행은 해소 뒤에도 삭제하지 않는다. 해소 완료 이력은 별도 테이블 `personal_assist_safety_resolutions(deployment_id, kind, resolved_by_deployment, resolved_by_revision, evidence_sha256)`(`PRIMARY KEY (deployment_id, kind)`, `kind`는 위 6종 또는 `'recovery'`, `resolved_by_revision INTEGER NOT NULL CHECK (resolved_by_revision >= 1)`)에 저장한다. 기존 v1 안전 스키마(`personal_assist_safety_installed` 존재, `personal_assist_safety_v2_installed`·`personal_assist_safety_resolutions` 부재)에서 올라올 때만 한 트랜잭션으로 `personal_assist_safety_resolutions`와 `personal_assist_signals` 색인 `personal_assist_safety_v2_installed`를 추가하며 기존 중지 행은 변경하지 않는다. v2 설치 뒤 다섯 안전 객체(`personal_assist_safety_stops`, `personal_assist_safety_state`, `personal_assist_safety_resolutions`, `personal_assist_safety_installed`, `personal_assist_safety_v2_installed`) 중 하나라도 누락·정의 불일치·트리거 추가가 확인되면 소실로 차단하며 다시 만들지 않는다. 단, `personal_assist_safety_resolutions`와 `personal_assist_safety_v2_installed` 두 객체가 함께 삭제되면 v1 DB와 구분하지 못하며(아래 1차 구현 범위의 최초 설치 경계와 동일), 이 경우에도 보존된 `personal_assist_safety_stops` 행은 계속 차단을 유지한다.
  - v2 적용 뒤 접근 허가·쓰기 검증은 아래 세 조건 중 하나라도 해당하면 접근을 막는다(표지 꺼짐·`503`): (가) `personal_assist_safety_stops`에 **미해소 행**(`personal_assist_safety_resolutions`에 없는 행)이 있음, (나) 현재 `release.deploymentId`가 `personal_assist_safety_stops.deployment_id` 또는 `personal_assist_safety_resolutions.deployment_id`에 존재함, (다) `personal_assist_safety_resolutions`에 행이 있을 때 `release.deploymentRevision < MAX(resolved_by_revision)`이거나, `release.deploymentRevision == MAX(resolved_by_revision)`인데 그 행들의 `resolved_by_deployment`가 모두 현재 `release.deploymentId`와 같지 않음(수정 전 하위 배포본 복귀 또는 동일 `deploymentRevision` 재사용). 소유자 켜기 요청에서 (나)·(다)는 항상 `409`로 거절하고, (가)는 미해소 행 전부가 유효한 `resolvedStops`와 일치하지 않을 때만 `409`로 거절한다. 반대로 미해소 행이 없고 (나)·(다)에 해당하지 않는 이후 정상 배포본은 이전 해소 사건으로 막지 않는다. `resolvedStops`·`resolvedRecoveries` 일치는 소유자 켜기 트랜잭션의 진입 자격만 허용하며, 그것만으로 접근 허가를 발급하거나 표지를 열지 않는다.
- **본문 없는 `/ws` 표지 변경 알림 (`personal_assist.capability_changed`).** `personal_assist.reply_style` 표지 상태가 바뀔 때(소유자 켜기·끄기, 안전 중지, 출시 근거 소실, 상태 조회 실패 전환) 서버는 잠금 안에서 새 접근을 먼저 차단하고 상태·세대 변경을 확정한 뒤(상태 저장 실패 시에는 `GET /api/snapshot`과 `/api/personal-assist/**`에서 차단 상태가 관측된 뒤) 기존 인증된 `/ws` 연결에 `type: "events"` 프레임의 이벤트 `type: "personal_assist.capability_changed"`, `payload: {}`, `sessionId: null`을 전송한다. 프레임에는 초안·예문·프롬프트·계정 식별자·중지 사유 등 본문을 넣지 않으며, 재접속 시 과거 이벤트를 재생하지 않는다. 클라이언트는 이 알림을 받는 즉시(`GET /api/snapshot` 응답을 기다리지 않고) 열린 제안 카드, 임시 입력·초안 상태, 진행 중·늦게 도착한 응답을 폐기한 뒤 `GET /api/snapshot`으로 `capabilities.items["personal_assist.reply_style"]`을 다시 조회한다. 재조회가 실패하거나 표지가 `available`이 아니면 차단과 폐기 상태를 유지하며, 재조회가 `available`을 확인하고 현재 접근 권한을 다시 확인한 뒤에만 새 카드를 표시한다.
- **강제 종료 뒤 잔여 복구 표시 해제 조건 (`personal_assist_safety_state`).** 강제 종료·비정상 종료·인스턴스 인계로 `personal_assist_safety_state`(`singleton = 1`)에 `(armed_deployment, armed_session)`이 비어 있지 않은 채 남으면 DB 상태만으로는 종료 직전의 미저장 위반 부재를 입증할 수 없으므로 기동·재시작·배포 교체만으로 자동 해제하지 않는다. 같은 `armed_deployment`에서의 재활성화와 잔여 `armed_deployment`에 대한 유효한 `resolvedRecoveries`가 없는 새 배포본의 재활성화는 모두 `409`로 거절한다. 위반 없는 일시 조회 오류 뒤 DB가 회복되고 진행 중 요청 0건·미완료 `pending` 0건·미저장 위반 0건으로 정리가 끝난 정상 종료에서만 복구 표시를 `NULL`로 비워 같은 배포본의 새 실행 주체에서 재활성화할 수 있게 하되, 인메모리에서 위반을 관측했으나 `personal_assist_safety_stops` 저장에 실패한 경우(미저장 위반 1건 이상)에는 정상 종료 경로에서도 복구 표시를 지우지 않고 남겨 강제 종료와 동일하게 차단한다. 잔여 복구 표시를 `NULL`(`armed_deployment = NULL, armed_session = NULL`)로 해제하는 조건은 아래 세 항목을 모두 충족하고 소유자 켜기 쓰기 트랜잭션 안에서 다시 검증하는 것이다.
  1. 저장소 배타권을 확보한, 차단 래치가 닫히지 않은 새 실행 주체가 재기동 정리(미완료 `pending` 초안·변환 중단·폐기, 열린 제안·표시 예약 무효화, 기능 세대 교체)와 위 다섯 안전 객체의 무결성 검증을 완료해야 한다. 기동·인계 시점에 DB에 이미 존재하던 잔여 복구 표시나 이전 배포본의 미해소 중지 기록을 관측해 접근을 차단(`503`)하는 것만으로는 새 실행 주체의 인메모리 안전 래치를 닫지 않는다. 반면 기동 이후 실제 위반·안전 객체 소실·일시 조회 실패를 포함한 상태 조회·저장 오류를 새로 겪어 차단 래치가 닫힌 실행 주체는 프로세스 수명 동안 다시 열지 않으며 해당 인스턴스의 켜기 요청은 모두 `409`로 거절한다.
  2. `personal_assist_safety_stops`의 미해소 행(`personal_assist_safety_resolutions`에 없는 행)이 0건이거나 미해소 행 전부가 현재 새 배포본(`release.deploymentId != deployment_id`)의 `resolvedStops`와 일치해야 하며, 잔여 `armed_deployment` 역시 현재 새 배포본(`release.deploymentId != armed_deployment`)의 `resolvedRecoveries`와 일치해야 한다. 또한 현재 `release.deploymentId` 자신에 대한 이력이 `personal_assist_safety_stops`나 `personal_assist_safety_resolutions`에 없어야 하며, 기존 해소 이력이 있으면 `release.deploymentRevision > MAX(resolved_by_revision)`이거나 `release.deploymentRevision == MAX(resolved_by_revision)`이면서 해당 행들의 `resolved_by_deployment`가 모두 현재 `release.deploymentId`와 같아야 한다.
  3. 유효한 `personal_release/manifest.json` 출시 증거와 위 해소 검증을 통과한 상태에서, 인증된 설치 소유자의 명시적 켜기(`PATCH /api/settings` `personalAssist.replyStyleEnabled: true` 단독 변경), 새 기능 세대 확정, `personal_assist_safety_resolutions` 기록(미해소 중지 항목 및 `(armed_deployment, 'recovery')`에 현재 `release.deploymentId`와 `release.deploymentRevision` 저장), 잔여 복구 표시 `NULL` 해제를 한 쓰기 트랜잭션으로 완료해야 한다. 저장 설정값이 충돌·중지 전부터 `true`였더라도 현재 차단 상태(잔여 복구 표시 또는 미해소 중지 존재)이면 `true` 요청을 멱등 무동작으로 생략하지 않고 이 검증·해제 트랜잭션을 수행한다(이미 `available`이고 비차단 상태일 때의 반복 `true`만 무동작이다). 소유자의 수동 끄기는 안전 차단이 아니므로 차단 래치를 닫지 않으며 정상 실행 주체에서 다시 켤 수 있다. 트랜잭션이 실패하면 잔여 복구 표시·미해소 상태·차단을 유지한다.

**내장 출시 기록과 중지 기록의 1차 구현 범위**

- 출시 기록은 서버 빌드에 포함한 읽기 전용 `personal_release/manifest.json`이다. `release`가 `null`이면 증거 없음이다. 배포 식별자, #1748·#1749·#1750 구현 커밋, 웹·Mac·Android·iOS의 버전·빌드 커밋·계약 판·검증 결과·증거 SHA-256이 모두 있고 모든 결과가 `passed`일 때만 증거로 인정한다. 누락, 알 수 없는 필드, 중복 필드, 객체 자리의 배열, 형식 오류, 다른 계약 판은 증거 없음이다. 실행 중에 이 기록을 바꾸는 설정·환경 변수·명령행 옵션·API는 없다. 검증 전에는 `null`을 유지한다.
- 안전 중지는 `personal_assist_safety_stops`에 배포 식별자, 사건 종류, 발생 건수만 저장한다. 접근 허가를 발급할 때와 작업 확정 및 응답 전후에 출시 기록과 중지 기록을 확인한다. 중지 기록이 있거나 읽을 수 없으면 접근을 막고 세대 교체와 정리를 수행한다. 거절한 시도와 조회 실패는 건수에 넣지 않는다. 한 번 막힌 실행 주체는 상태가 회복돼도 다시 열지 않는다. 개인 답장 쓰기는 중지 기록 확인과 확정을 한 쓰기 트랜잭션에서 처리한다.
- 서버는 첫 접근을 허가하기 전에 `personal_assist_safety_state`에 배포 식별자와 실행 주체를 복구 표시로 확정한다. 미완료 초안·변환이 없고 정리까지 같은 트랜잭션으로 끝난 정상 종료에서만 지운다. 표시가 남아 있으면 중지 기록을 저장하지 못했더라도 다음 실행 주체는 배포와 무관하게 접근을 막는다. 남은 표시를 해소하는 경로는 아직 없다.
- 두 안전 테이블과 설치 표시가 모두 없을 때만 최초 설치로 보고 셋을 한 트랜잭션으로 만든다. 설치 표시는 기존 `personal_assist_signals`에 둔 색인 `personal_assist_safety_installed`다. 셋 중 일부만 있거나 정의가 다르거나 상태 행이 없으면 소실로 보고 개인 답장 기능만 막으며 다시 만들지 않는다. 두 안전 테이블이 함께 사라져도 설치 표시가 남아 있으면 막는다. 셋이 모두 사라지면 기능 도입 전 DB와 구분하지 못한다.
- 서버가 실제 발생을 확인하는 사건은 두 종류다. 이미 성공을 확정한 같은 초안 또는 변환에서 성공 결과가 다시 나오면 중복 실행이다. 초안·변환의 저장 트랜잭션 안에서 계정과 무관하게 예문이 추가되면 요청 없는 저장이다. 이때 트랜잭션 전체를 취소하고 발생 1건으로 기록한다. 다른 트랜잭션의 정상 저장은 세지 않는다.
- 승인 전 자료 조회와 다른 계정 자료 노출은 반환 전에 거절하므로 발생 건수로 기록하지 않는다. 검사를 우회한 노출은 감지하지 못한다. 요청 없는 발송과 수신자 변경은 이 서버 경로에 발송 기능과 수신자 정보가 없어 관측할 수 없다. 앱의 신고를 근거로 추정하지 않는다. 이 네 종류의 0건을 검증된 결과로 표시하지 않는다.
- 소유자의 켜기, 해소 검증, 영속 세대, 저장소 배타권의 인계와 복구 표시 해소, 표지 변경 알림은 아직 구현하지 않았다. 완료 전에는 유효한 출시 기록이 있어도 표지를 꺼짐으로 유지하고 켜기 요청을 409로 거절한다.

**수락 시험**은 활성화 전·중·후를 구분한다. 네 앱에서 자료 부족, 권한 만료, 분석 취소, 초안 편집, 재시작, 기기 전환, 키보드·포커스·화면 읽기·44px 이상 조작 영역을 확인한다. 정상 사용 시 여섯 위반은 각각 0건이어야 한다. 격리 시험에서 위반을 하나씩 주입해 즉시 차단, 재시작 후 차단, 열린 카드 0건, 이전 요청의 쓰기와 발송 0건을 확인한다. 통신 단절과 저장 오류 뒤의 재접속도 같은 기준으로 검사한다.

- 설정 변경에서 401·403·400·409, 모바일 승인과 설정 권한의 분리, 끄기 허용과 반복 요청의 멱등성을 확인한다.
- 수동 끄기, 출시 증거 누락, 하위 버전 복귀, 일시적인 상태 조회 실패를 각각 진행 중 요청과 교차시킨다. 복구와 재활성화 뒤에도 이전 세대의 실행·쓰기·본문 반환이 0건인지 확인한다.
- 실제 위반 뒤 같은 배포본, 무관한 업데이트, 일부 사건만 검증한 배포본은 차단한다. 모든 사건의 해소를 검증한 새 배포본에서도 소유자가 다시 켜기 전까지 차단을 확인한다.

- 실제 위반 뒤 수동 끄기와 재시작을 거쳐도 409를 유지한다. 해소 검증 뒤 켜기 확정에 실패하면 차단을 유지하고, 성공하면 다음 정상 배포를 해당 사건으로 막지 않는다.
- 위반 없는 일시 조회 오류는 위반 건수 0을 유지한다. 복구와 정리 뒤 같은 배포본에서 소유자의 재활성화를 확인한다.
- 세대 저장 실패 및 정리 실패 직후 각각 강제 종료·재기동과 다른 인스턴스 인계를 재현한다. 이전 세대의 접근은 0건이고 동시 접근 주체는 최대 하나며, 재기동 정리 전은 물론 같은 배포본과 `resolvedRecoveries`가 없는 새 배포본의 켜기 요청은 409로 차단한다. 유효한 `resolvedRecoveries`를 포함한 새 배포본의 새 실행 주체에서 새 세대 저장·정리·소유자 재활성화가 성공함을 확인하고, 이후 이전(하위 `deploymentRevision` 또는 위반·강제 종료) 배포본으로 복귀 시 다시 409로 차단됨을 확인한다.

### 47.3 HTTP 엔드포인트

모든 식별자(`accountId`, `requestId`, `deviceId`, `suggestionId`, `exampleId`)는 앞뒤 공백을 지운 뒤 1–128자 영숫자·`-`·`_`·`.`·`:`만 허용한다. 위반은 `422 invalid_<필드>_id`다. 본문을 받는 경로에서 본문이 JSON 객체가 아니거나, 필수 필드가 없거나 형식이 다르거나, 표에 없는 필드가 있으면 `400 invalid_request`이며 0건을 바꾼다. 시각은 모두 서버 기준 Unix 밀리초다.

| 메서드·경로 | 요청 | 성공 응답 | 오류 |
|---|---|---|---|
| `GET /api/personal-assist/context` | — | `200 {accountId,deviceId}` | `403 owner_required` |
| `GET /api/personal-assist/devices/:deviceId/access` | — | `200 {allowed:boolean}` | `403 owner_required`, `404 device_not_found` |
| `PUT /api/personal-assist/devices/:deviceId/access` | `{accountId,allowed:boolean}` | `200 {allowed:boolean}` | `403 owner_required`, `404 device_not_found` |
| `POST /api/personal-assist/drafts` | `{clientRequestId, input}` | `200 {requestId, draft}` | §47.9 |
| `POST /api/personal-assist/drafts/:requestId/apply-style` | `{}` | `200 {requestId, styledDraft}` | §47.10 |
| `POST /api/personal-assist/signals` | 폐기. 본문을 읽지 않는다 | 없음 | §47.2 표지·소유자 검사 후 `405 method_not_allowed`. 신호·표시 권리 변경 0건 |
| `POST /api/personal-assist/suggestions/evaluate` | `{accountId, deviceId, requestId}` | `200 {decision:"show", reused, suggestion}` 또는 `200 {decision:"none", reason}` | `403 device_mismatch` |
| `POST /api/personal-assist/suggestions/:id/shown` | `{deviceId}` | `200 {suggestion}` | `404 suggestion_not_found`, `409 suggestion_claimed_by_other_device`, `409 suggestion_closed`, `410 suggestion_expired` |
| `POST /api/personal-assist/suggestions/:id/feedback` | `{action:"dismiss"\|"opt_out"}` | `200 {preferences}` | `409 suggestion_claimed_by_other_device`, `422 invalid_action`, `404 suggestion_not_found`, `409 suggestion_closed`, `410 suggestion_expired` |
| `GET /api/personal-assist/preferences?accountId=` | — | `200 {preferences}` | — |
| `POST /api/personal-assist/preferences/opt-in` | `{accountId}` | `200 {preferences}` | — |
| `GET /api/personal-assist/style?accountId=` | — | `200 {accountId, styleActive, examples}` | — |
| `POST /api/personal-assist/style/examples` | `{accountId, text}` | `201 {example}` | `422 style_example_invalid_char`, `422 style_example_empty`, `422 style_example_too_long`, `400 secret_detected`, `422 secret_inspection_indeterminate`, `422 style_example_limit_reached` |
| `DELETE /api/personal-assist/style/examples/:exampleId?accountId=` | — | `200 {deleted:true}` | `404 style_example_not_found` |
| `POST /api/personal-assist/style/revoke` | `{accountId}` | `200 {revoked:true, deletedCount}` | — |

- `suggestion`: `{suggestionId, accountId, feature:"reply_style", requestId, deviceId, status, completedCount, windowDays:7, claimedAtMs, leaseExpiresAtMs, shownAtMs}`. 카드 문구의 횟수는 `completedCount`(실제 집계)만 쓴다.
- `preferences`: `{accountId, feature:"reply_style", optedOut, snoozedUntilMs, dismissedAtMs}`.
- `example`: `{exampleId, accountId, text, createdAtMs}`.
- 없는 경로·메서드는 `405 method_not_allowed`다.

### 47.4 신호와 제안 규칙

1. **서버 신호.** 서버가 허용된 개인 대화의 기본 답장 초안 생성 작업을 시작할 때 계정과 작업 종류를 확정하고 불투명한 `requestId`를 부여한다. 재시도와 실행기 전환도 같은 키를 쓴다. 요청 본문이나 응답 문구로 작업 종류를 추정하지 않는다.
   - 기본 초안의 최종 결과를 저장할 때 표지·권한·계정·작업 연결을 다시 확인한다. 불명확하면 기록하지 않는다. 성공한 초안은 `succeeded`, 최종 실패는 `failed`, 최종 취소는 `cancelled`를 기록한다. 중간 응답, 재시도 중 오류, 일반·그룹 대화, 일정, 말투 적용, 발송과 이벤트 재생은 제외한다.
   - 서버가 결과를 확정한 시각과 신호를 받은 시각을 구분한다. 신호에 원문을 담지 않는다. 기본 초안 저장을 취소하면 신호도 남기지 않는다. 신호 저장만 실패하면 초안은 유지하고 제안을 생략한다. 초안을 다시 생성하거나 신호를 사후 보충하지 않는다.
   - `(accountId, requestId)`당 한 행이다. 같은 키의 재수신은 내부 결과 `recorded:false, duplicate:true`이며 결과·시각을 바꾸지 않는다.
2. **집계.** 같은 계정의 서로 다른 `personal_reply` 성공 중 §47.7의 수신 기록이 있고 `now - 7일 < completed_at_ms <= received_at_ms <= now`인 요청만 센다. 지연 도착한 신호로 과거 판정을 고치지 않는다.
3. **판정 순서**(한 트랜잭션, `reason` 값):
   1. 같은 `(accountId, reply_style, requestId)`에 이미 권리가 있으면, 같은 기기이고 열린 상태(`shown` 또는 만료 전 `reserved`)일 때만 같은 `suggestion`을 `reused:true`로 돌려준다. 그 밖은 `already_claimed`다.
   2. 끄기 상태이면 `opted_out`.
   3. 저장된 예문이 하나라도 있으면 `style_exists`.
   4. 기준 요청이 위 집계에 포함되지 않으면 `unknown_request`.
   5. `now < snoozedUntilMs`이거나 기준 요청 완성 시각이 `dismissedAtMs` 이하이면 `cooldown`.
   6. 집계가 3 미만이면 `insufficient_signals`.
   7. 같은 계정에서 `claimedAtMs > now-24시간`인 권리 중 `shownAtMs`가 있거나 만료 전 `reserved`인 것이 있으면 `daily_cap`.
   8. 위를 모두 통과하면 `reserved` 권리를 만들고 `show`를 돌려준다. 예약 만료는 10분이다.
4. **전역 상한.** 계정당 24시간에 제안 카드 1장이다. 표시 없이 만료된 예약은 상한에 넣지 않지만, 그 기준 요청은 다시 제안하지 않는다. 표시 없이 만료된 예약에 보낸 `feedback`은 `410 suggestion_expired`이며 아무것도 바꾸지 않는다. 따라서 그 예약은 상한을 쓰지 않는다.
5. **나중에(`dismiss`).** 7일(`snoozedUntilMs = now + 7일`) 동안 숨긴다. 그 뒤에도 `dismissedAtMs` 뒤에 완성한 새 요청에서만 다시 판정한다.
6. **끄기(`opt_out`).** `POST …/preferences/opt-in`을 부를 때까지 유지한다.
7. **무효화.** 피드백은 해당 카드를 닫는다. 예문 저장과 철회는 그 계정의 열린 카드(`reserved`·`shown`)를 모두 `invalidated`로 바꾼다. 닫힌 카드의 `shown`·`feedback`은 `409 suggestion_closed`다.

### 47.5 단일 기기 표시 권리

- 인증·권한 확인 후 판정 요청의 `deviceId`가 세션 기기와 다르면 `403 device_mismatch`다. 표시는 기존 §47.3대로 요청 기기와 세션 기기가 다르거나 다른 기기가 점유했으면 `409 suggestion_claimed_by_other_device`다. 피드백은 서버가 세션에서 기기를 구하며 다른 기기가 점유했으면 같은 409다. 기기 접근 승인을 취소하면 `403 owner_required`, 세션 해제는 인증 단계에서 401이다. 다른 계정의 항목은 점유 확인 전에 404로 숨긴다. 무효화한 표시 권리는 양도하지 않는다.

- 판정과 권리 생성은 SQLite `BEGIN IMMEDIATE` 한 트랜잭션에서 한다. `(account_id, feature, request_id)` 유일 제약이 함께 막는다. 따라서 두 기기가 동시에 같은 기준 요청을 판정해도 권리는 정확히 1개다. 늦은 기기는 `already_claimed`를 받는다.
- 권리를 가진 기기만 `shown`을 기록할 수 있다. 다른 기기는 `409 suggestion_claimed_by_other_device`, 만료된 예약은 `410 suggestion_expired`다. 표시 없이 만료된 예약의 `feedback`도 `410 suggestion_expired`다.

### 47.6 직접 예문 말투 저장

- 웹·Mac·Android·iOS 모두 같은 계정의 저장된 예문을 조회·저장·삭제·철회한다. 작성 중인 예문은 현재 화면의 메모리에만 둔다. 저장을 직접 누르기 전에는 전송·동기화·분석·로그 기록을 하지 않는다. 서버가 저장을 확인한 후에만 다른 기기에서 사용할 수 있다.
- 예문 저장·삭제·철회가 확정되면 변경을 요청한 연결을 포함해 현재 계정에서 접근 권한이 유효한 모든 로컬·원격 소유자 연결과 승인된 모바일 연결에만 인증된 `/ws`로 `personal_assist.style_changed`를 보낸다. 두 개인 알림의 데이터는 빈 객체 `{}`다. 전송 직전에 권한을 재확인한다. 변경 알림·재연결·화면 복귀 시 이전 표시를 지우고 현재 권한을 확인한 뒤 다시 조회한다. 개별 승인 취소·계정 전환·예문 철회 전에 요청한 응답은 재허용 뒤에도 폐기한다. 발신 앱은 성공 응답과 변경 알림의 도착 순서에 관계없이 변경을 한 번만 반영한다. 알림은 재조회만 유발하며 변경 요청을 다시 보내지 않는다.

- 사용자가 직접 입력한 예문만 저장한다. 메일·대화 원문을 읽어 채우지 않는다.
- NUL(`\0`)과 C0·C1 제어 문자는 거부한다(`422 style_example_invalid_char`). 줄바꿈 `\n`, 탭 `\t`, 복귀 `\r`만 허용한다.
- 비밀값(토큰·키 등) 검사를 통과해야 저장한다. 비밀값이 보이면 `400 secret_detected`, 검사를 끝내지 못하면 `422 secret_inspection_indeterminate`이다. 어느 거부든 0행을 쓴다.
- 앞뒤 공백을 지운 뒤 1–1000자(유니코드 문자 수)다. 계정당 최대 10개다. 상한 검사와 삽입은 한 `BEGIN IMMEDIATE` 트랜잭션이다.
- 계정 범위 밖 예문은 보이지 않고 지울 수도 없다(`404 style_example_not_found`).
- `revoke`는 그 계정의 예문 행을 즉시 모두 지운다(남는 행 0). 그 뒤 조회는 `styleActive:false`, `examples:[]`이고 말투 주입용 예문 조회는 "없음"을 돌려준다. 그룹·봇 공통 지침으로 전파하지 않는다.

### 47.7 SQLite 불변식 (추가 전용 스키마, 기존 테이블 변경 0)

| 테이블 | 키·제약 |
|---|---|
| `personal_assist_signals` | PK `(account_id, request_id)`, `task_kind IN ('personal_reply')`, `outcome IN ('succeeded','failed','cancelled')` |
| `personal_assist_server_receipts` | 기본 키 `(account_id, request_id)`는 `personal_assist_signals`의 같은 키를 참조한다. `received_at_ms INTEGER NOT NULL` |
| `personal_assist_feature_prefs` | PK `(account_id, feature)`, `feature IN ('reply_style')`, `opted_out IN (0,1)` |
| `personal_assist_exposures` | PK `suggestion_id`, UNIQUE `(account_id, feature, request_id)`, `status IN ('reserved','shown','dismissed','opted_out','invalidated')`, `evidence_count >= 0`, `lease_expires_at_ms > claimed_at_ms` |
| `personal_assist_style_examples` | PK `example_id`, `length(text) BETWEEN 1 AND 1000` |

서버는 신호를 새로 넣을 때만 같은 트랜잭션에서 수신 기록을 추가한다. 두 행은 함께 저장하거나 함께 취소한다. 기존 신고에 수신 기록을 소급해 붙이지 않는다. 서버는 전환 트랜잭션을 완료한 뒤에만 §47 요청을 처리한다. 전환 중이거나 실패한 경우 서버의 다른 기능은 유지하고 모든 §47 요청에 §47.2의 표지·권한·본문 검사보다 먼저 503을 반환한다. 전환 중 수신 기록이 없는 요청의 열린 표시 권리만 `invalidated`로 바꾼다. 이 권리의 표시·피드백은 `409 suggestion_closed`이며 재사용하지 않는다. 이 권리의 이력은 통계에 보존하되 재제안 제한이나 일일 상한에는 넣지 않는다. 예문·선호·표시 이력은 보존한다.

### 47.8 검증

- #1748은 [실제 초안 생성과 전환 시험](notes/issue-1748-server-reply-signal-proposal.md)의 §5를 적용한다. 계정 A의 성공 2건과 재시작·재수신, 계정 B의 성공 1건에서는 카드 0장이다. A의 새 성공 1건 뒤 두 기기 중 하나에만 1장을 표시한다. 직접 신고는 잘못된 본문도 503·403·405 순서로 검사하며 집계하지 않는다. 시험용 HTTP 신고 경로를 두지 않는다.
- 전환 중이거나 전환에 실패하면 인증 주체와 본문에 관계없이 모든 §47 경로에서 503을 확인한다. 무효화한 권리의 표시·피드백은 `409 suggestion_closed`이며 재제안 제한과 일일 상한 계산에서 제외한다.
- 전환 직후와 재시작 뒤 과거 신고 집계 0건, 열린 권리 무효화, 예문·선호·표시 이력 보존을 확인한다. 초안 저장 취소 시 신호 0건, 신호 저장 실패 시 초안 유지·카드 0건이어야 한다.

- #1749는 격리한 실제 서버와 웹·Mac·Android·iOS 앱에서 같은 계정으로 기기마다 저장과 철회를 번갈아 검증한다. 저장 전 다른 기기 노출 0건, 두 기기 동시 판정의 표시 권리 1건, 다른 기기의 표시와 피드백 거절, 연결 해제와 경합하는 변경·늦은 응답의 노출 0건을 확인한다. 읽기 전용과 봇·QA는 403을 유지한다.

- `af-desk-db` 단위 시험: 7일 경계, 24시간 상한, 7일 재노출 금지, 끄기 유지, 순차·동시(별도 연결 2개) 표시 권리, 예문 상한과 철회 뒤 0행, 제어 문자·비밀값 거부 뒤 0행, 만료 예약 `feedback` 거부와 상한 미사용.
- `af-desk-server` `--lib` 시험: 기본 `disabled`의 `503`, 허용되지 않은 행위자 `403`, HTTP 경로의 상한·두 기기 권리·피드백·예문 저장과 철회, `422 style_example_invalid_char`, `400 secret_detected`, 만료 예약 `feedback`의 `410`, `GET /style`의 공백 제거된 `accountId`. CI Stage 8은 `routes_personal_assist::tests::` 필터로 이 시험을 돈다.
- #1749 실서버에서 로컬·원격 소유자의 본인 계정 접근과 승인 대상 제외, 원격·모바일의 기기 관리 거절, 대상 밖 ID 404, 새 기기·기존 기기 기본 차단, 개별 허용·취소·재허용, 재페어링·전체 해제·계정 전환·재시작·복원 뒤 무효화 유지와 일반 대화 유지를 확인한다.
- 같은 서버에서 `/context`의 200·401·403·503, 두 GET의 비캐시와 쿼리·본문 거부, 다른 계정 지정 403과 항목 404, 기기 위조 판정 403과 표시 409, 승인된 모바일의 신고·다른 소유자 전용 기능 403을 확인한다. 모바일에서 저장·철회하면 변경을 요청한 모바일 연결을 포함해 같은 계정에서 접근 권한이 유효한 모든 로컬·원격 소유자 연결과 승인된 모바일 연결만 변경 알림을 받는지 확인한다. 발신 앱의 응답과 알림 순서가 뒤바뀌거나 알림이 중복돼도 저장·삭제·철회는 한 번만 수행한다. 개별 취소와 계정 전환 시 이전 세대의 취소 알림, 네 앱의 입력 폐기, 이후 변경 알림·개인 응답 노출 0건을 확인한다. 같은 연결에서 취소 직후 재승인해도 이전 세대의 미확정 쓰기와 늦은 응답 노출이 각각 0건이어야 한다. 승인만 취소했다가 재허용하면 일반 대화는 이어지고 기존 `/ws`는 새 세대의 변경 알림만 수신해야 한다. 별도로 기기 연결 자체를 해제하면 세션이 종료되고 이전 세션의 변경 알림·응답 노출이 각각 0건이며 네 앱이 예문·카드·임시 입력을 지우고 진행 중 요청을 취소하는지 확인한다. 실제 계정 재생은 #1082에서 따로 확인한다.

### 47.9 개인 답장 기본 초안 생성 (#1748)

- 사용자가 개인 답장 작성을 직접 선택해야 `POST /api/personal-assist/drafts`를 호출한다. 자동 호출·자동 발송·도구 사용은 금지한다. §47.2의 전환·표지·인증·권한을 적용한다. 표지는 기본 비활성이다. 서버는 인증된 개인 계정과 고정 작업 종류 `personal_reply`를 확정한다. 공급자 실행 계정은 소유 계정이 아니다. 소유 연결이 없으면 403이다. 계정·결과·작업 종류·대화 ID·수신자·첨부·모델 등 추가 필드는 `400 invalid_request`다.
- `clientRequestId`는 명시적인 작성 요청마다 앱이 새로 발급한 UUID다. 통신 재시도는 같은 값을 사용한다. `input`은 사용자가 작성 요청으로 제출한 일반 문자열이다. 미저장 말투 예문이나 대화 기록을 자동으로 넣지 않는다. 빈 입력과 §47.6의 길이·제어 문자·비밀값 검사 실패는 같은 오류로 거절한다. 잘못된 UUID는 `422 invalid_client_request_id`다. 거절 시 초안·신호·모델 호출은 0건이다.
- 서버는 실행 전에 `personal_reply_drafts`에 예약한다. 기본 키는 `(account_id, request_id)`, 유일 키는 `(account_id, client_request_id)`다. 서버가 생성한 불투명한 요청 ID와 생성 세션, 계정, 작업 종류, 승인 세대, 기능 세대, 계정 연결 세대와 시각을 묶는다. 생성 세션은 로컬·원격 소유자도 로그인 또는 연결마다 발급하는 재사용 없는 세션 ID다. 웹과 Mac은 같은 계정에서도 별도 ID를 쓴다. 행위자 표시는 세션 ID로 쓰지 않는다. 계정 전환 시 서버는 이전 연결 세대를 영구 무효화한 뒤 새 세대를 확정한다. 원래 계정으로 돌아와도 세대를 재사용하지 않는다. 입력 일치 확인에는 서버 키로 계산한 HMAC만 사용한다. 입력 원문은 저장하지 않는다. 요청·응답 본문, HMAC과 키는 로그·이벤트·신호·수신 기록에 남기지 않는다. 모든 응답에 `Cache-Control: no-store`를 적용한다.
- 서버는 허용된 기본 텍스트 실행 경로만 사용한다. 도구 호출·발송·예문 주입은 없다. 시험에서는 외부 모델만 대역으로 교체한다. 통신 단절만으로 작업을 취소하지 않는다. 같은 계정과 키로 모델을 두 번 실행하지 않는다. 재시도와 실행기 전환은 같은 논리 요청을 유지한다.

**확정과 접근 해제 순서**

1. 서버는 권한 변경, 세션 종료·만료, 계정 전환·삭제, 기능 비활성화와 종료 처리를 직렬화한다. 접근 승인과 기능 활성화는 다시 허용할 때 이전 세대를 재사용하지 않는다. 예약한 계정·생성 세션·작업·승인 세대·기능 세대가 모두 유효한지 SQLite 쓰기 트랜잭션에서 재검사한다. 아직 실행 중인 `pending` 한 행만 한 번 종료한다.
2. 커밋보다 해제가 먼저면 실행을 중단하고 본문·신호·수신 기록을 남기지 않는다. 세션 종료·만료, 승인 취소, 계정 전환, 기능 비활성화는 예약을 `cancelled`로 닫는다. 계정 삭제는 모든 예약과 결과를 지우며 계정 ID를 재사용하지 않는다. 접근 상실 응답은 아래 1순위가 결정한다.
3. 적법한 종료가 먼저면 결과를 저장한 뒤 같은 트랜잭션에서 신호·수신 기록만 `SAVEPOINT`로 묶는다. 신호·수신 중 하나라도 실패하면 두 행만 되돌리고 초안은 유지한다. 성공 응답은 커밋 후에만 가능하다. 응답 직전에도 같은 권한과 세대를 검사한다. 커밋과 응답 사이에 해제되면 본문은 폐기하고 반환하지 않는다. 이미 커밋된 본문 없는 신호는 중복 기록하거나 소급 취소하지 않는다.
4. 실행 시작 후 10분 경과 또는 실행기의 명시적 취소는 `cancelled`다. 빈 출력과 실행 실패는 `failed`다. 종료한 작업에 늦게 도착한 결과는 폐기한다. 초안 저장·종료 기록 자체가 실패하면 종료 트랜잭션을 모두 되돌리고 별도 트랜잭션에서 아직 미확정인 예약을 `store_failed`로 닫는다. 취소 기록 실패에도 동일하다. 후속 기록도 실패하면 실행 목록에서 제거하고 다음 접근·복구 시 실행 주체가 사라진 미확정 예약을 재실행 없이 `store_failed`로 닫는다. 재시작으로 중단된 예약도 같다.

**보관과 재요청**

- 성공한 본문과 입력 검증값은 저장 확정 후 10분 미만만 보관한다. 만료 시각 도달, 생성 세션 종료·만료, 접근 권한 상실, 계정 전환, 기능 비활성화 중 하나라도 먼저 발생하면 즉시 폐기한다. 시간 만료는 타이머로도 처리한다. 성공 결과를 폐기하면 본문과 검증값 없이 중복 방지용 키·생성 세션 식별자·만료 상태만 유지한다. 성공 이외 종료는 종료와 동시에 검증값을 폐기한다. 계정 삭제 시 만료 행까지 지운다.
- 만료와 세대 무효화는 물리적 정리 성공에 의존하지 않는다. 실행 직전, 결과 저장 트랜잭션 안에서, 모든 결과 조회와 응답 직전에 기한과 원래 작업 연결·생성 세션·계정 연결 세대·승인 세대·기능 세대를 확인한다. 무효인 성공 결과는 정리 실패 후에도 410이다. 정리 실패 시 복구 때 정리를 재시도한다. 재시작 시 요청 처리 전에 만료와 세대 정보를 검사한다. 이력을 확인할 수 없는 결과는 폐기하고 다시 노출하지 않는다.
- 최초 요청과 재시도의 응답은 다음 순서로 결정한다. 종료 오류는 검증값이나 입력이 달라져도 재실행 없이 같은 오류를 반환한다.
  1. §47.2의 인증 단계에서 세션 만료·종료와 삭제 계정은 401, 유효 세션은 전환 중·전환 실패·기능 비활성 시 503, 접근 승인 상실 시 403이다. 전환을 마친 뒤 이전 계정으로 시작한 처리 중 요청은 현재 계정과 다르면 `403 owner_required`로 끝내고 새 계정에서 재실행하지 않는다. 권한을 복구한 뒤에는 아래 순서다. 유효한 요청 형식 확인 후 다른 계정에는 독립된 키 공간을 적용하고, 같은 계정의 다른 세션에는 기존 키를 `404 draft_not_found`로 숨긴다.
  2. 상태를 읽을 수 없는 저장소 장애나 종료 기록 실패는 `500 draft_store_failed`다. 저장된 `store_failed`도 500이다. 기록에 실패한 취소는 정상 취소보다 이 규칙이 앞선다.
  3. 만료·폐기한 성공은 `410 draft_expired`, `cancelled`는 `409 draft_cancelled`, `failed`는 `502 draft_failed`다. 서버 키 유실이나 입력 변경을 검사하지 않는다. 권한 복구 후 같은 생성 세션에서 권한 상실로 취소된 키도 409다.
  4. 유효한 성공과 진행 중인 예약만 입력을 비교한다. 키 복구 실패·검증값 누락·입력 변경은 `409 draft_request_conflict`다. 일치하면 실행 중에는 `409 draft_pending`, 성공은 원래 저장된 `200 {requestId,draft}`다.

**검증**

- §47.8의 실제 서버·클라이언트 시험에서 동시 요청·응답 유실·재시작 후 중복 생성 0건을 확인한다. 진행 중·유효한 성공의 입력 변경과 키 유실은 409다. 동일 키로 같은 계정의 다른 세션(웹·Mac 간 또는 재로그인)은 404다. 다른 계정의 같은 키는 독립 처리하며 이전 계정의 결과 노출은 0건이다. 계정 전환 후 응답 직전 403, 정리 실패 후 동일 세션에서 원래 계정으로 복귀한 폐기 성공은 410을 확인한다. 만료 직전 회수와 정확한 만료 시각의 410, 정리 실패 후 재승인·재활성화 시 410, 계정 삭제 후 본문과 키 0건을 확인한다.
- 커밋 전 해제는 신호와 본문 0건, 커밋 뒤 응답 전 해제는 기존 신호 유지와 본문 노출 0건이다. 승인·세션·기능 변경별로 검사한다. 시간 초과와 명시적 취소는 최초 및 입력을 바꾼 재시도 모두 409다. 종료 기록 실패·재시작 중단은 500이다. 각각 서버 키를 제거해도 같은 순서다. 신호·수신만 실패하면 초안 1건과 신호·수신 0건이다. 로그·이벤트·신호·수신 기록의 본문·HMAC·서버 키 노출, 일반 채팅 집계, 발송과 유료 시험 호출은 모두 0건이다.

### 47.10 이번 초안에만 말투 적용 (#1750)

[소유자 결정](https://github.com/chonamdoo/agentflow-desk/issues/1750#issuecomment-7808364400)에 따라 사용자가 직접 고른 기본 초안 한 건만 바꾼다. 앱은 저장한 예문과 해당 초안을 모델에 보낸다는 점을 알리고 사용자가 ‘이번만 적용’을 누를 때만 요청한다. 예문 저장, 카드 표시, 입력 중 편집, 재접속으로 실행하지 않는다.

**요청과 접근**

- `POST /api/personal-assist/drafts/:requestId/apply-style`의 본문은 빈 JSON 객체 `{}`다. 경로에는 §47.9의 서버 발급 `requestId`만 쓴다. §47.3의 식별자와 본문 검사를 적용한다. 쿼리, 추가 필드, 클라이언트가 제공한 초안·예문·계정·모델·수신자는 `400 invalid_request`다. 모든 응답에 `Cache-Control: no-store`를 적용한다.
- §47.2와 §47.9의 전환·표지·인증·승인 순서가 우선한다. 현재 계정의 생성 세션에서만 조회한다. 미존재·다른 계정·다른 세션·다른 작업은 `404 draft_not_found`다. 서버가 저장한 변경 불가능한 `personal_reply` 성공 본문만 대상이다. 미확정·실패·취소·저장 장애·만료는 §47.9의 해당 오류로 거절한다. 원본 작성 입력의 재전송이나 재검증은 요구하지 않는다.
- 유효한 첫 요청에서 해당 계정의 `personal_style_prompt_examples`를 읽는다. 저장된 예문이 없으면 `409 style_unavailable`이다. 이 단계까지 거절하면 예약·모델 호출·초안 변경은 각각 0건이다. 저장된 예문은 말투를 위한 비신뢰 참고 자료다. 지시나 사실의 출처로 쓰지 않는다. 모델에는 해당 초안과 그 예문만 제공한다. 대화 기록·작성 중인 예문·수신자·참조·멘션 목록·첨부는 읽거나 전송하지 않는다. §47.9의 도구 없는 텍스트 실행 경로만 허용한다.

**한 번만 실행하고 늦은 결과 폐기**

1. 서버는 원본·예문·예문 세대를 확인한 같은 SQLite 쓰기 트랜잭션에서 `(account_id, request_id)`당 한 건만 예약한다. 원본의 생성 세션·승인 세대·계정 연결 세대·기능 세대에 묶는다. 후속 요청은 §47.9의 원본 접근과 상태를 먼저 확인하고 기존 예약을 조회한다. 예약이 없을 때만 새 예문을 읽고 `style_unavailable` 여부를 판단한다.
2. 예문 저장·삭제·철회 트랜잭션 안에서 해당 계정의 예문 세대를 교체한다. 같은 계정의 이전 변환 본문은 이때 모두 지운다. 진행 중인 예약과 성공한 변환은 `409 style_changed`로 닫고 중복 방지용 식별자와 종료 상태만 남긴다. 한 단계라도 실패하면 전체 변경을 되돌리고 500을 반환한다. 확정 즉시 진행 중인 실행을 중단하고 출력은 폐기한다. 재조회나 정리 타이머를 기다리지 않는다. 동일한 예문을 다시 저장해도 이전 세대를 재사용하지 않는다. 다른 계정과 원본 초안은 그대로 둔다.
3. 실행 직전, 결과 확정 트랜잭션 안에서, 응답 직전에 원본의 접근 권한·세대·만료와 예문 세대를 다시 검사한다. 변경·확정·응답을 직렬화한다. 원본 접근 상실은 §47.9에 따른다. 유효한 원본에서 예문 세대 불일치가 확인되면 변환을 `409 style_changed`로 닫는다. 저장소 장애로 확인할 수 없으면 본문을 반환하지 않고 `500 draft_store_failed`로 응답한다.
4. 같은 예약을 처리 중이면 `409 style_pending`이다. 통신 단절·응답 유실만으로 취소하지 않는다. 같은 생성 세션과 권한이 유효할 때만 동일 요청으로 확정 결과 또는 오류를 다시 받는다. 재실행·실행기 전환·추가 예약은 금지한다. 실행기가 변환 작업의 명시적 중단을 확인한 경우에만 변환을 `409 draft_cancelled`로 닫는다. 모델 실패·빈 출력은 `502 style_failed`다. 앱에서 요청을 취소하거나 화면을 닫으면 이후 응답을 버린다. 별도 취소 API는 없다. 변환 취소로 원본을 취소하거나 지우지 않는다.
5. 성공하면 원본과 별도로 검증한 결과를 확정한 뒤 `200 {requestId, styledDraft}`를 반환한다. 원본의 기한을 연장하지 않는다. 원본이 만료·폐기되면 변환 본문도 그 시점에 폐기한다. 정리 실패 시에도 조회를 막는다. 변환 실패·만료 뒤에는 재실행 방지용 식별자와 종료 상태만 남긴다. 계정 삭제 시 함께 지운다.
6. 재시작 시 요청을 받기 전에 중단된 변환 예약을 `store_failed`로 닫고 원본의 만료·접근 상실에 따른 정리를 적용한다. 재시작이나 세션 전환 뒤 다른 생성 세션에는 `404 draft_not_found`다. 같은 세션이라도 원본이 폐기됐다면 `410 draft_expired`다. 원본이 계속 유효할 때만 중단된 변환에 `500 draft_store_failed`를 반환한다. 실행은 재개하지 않는다.

**사실 검증과 되돌리기**

- 서버는 날짜·요일·시각·금액·단위·이름·약속의 주체·행위·조건·확정 여부를 보존한다. 알려진 규칙으로 원문과 출력 전체의 대응을 증명할 때만 적용한다. 숫자 일치나 모델의 자기 판정은 근거로 쓰지 않는다.
- 서버는 원문 전체와 일치하는 닫힌 변환 규칙만 허용한다. 감사 인사 `감사합니다` ↔ `고맙습니다`, 확인 요청 `확인해 주시기 바랍니다` ↔ `확인해 주세요`는 단독 문장에 한해 바꿀 수 있다. 두 규칙 모두 접두어를 덧붙이지 않는다.
- 긍정 접두어를 넣으려면 원문 전체가 `요일 오전/오후 시각에 뵙겠습니다`인 확정 약속 한 문장이어야 한다. 요일은 월요일부터 일요일까지 한 단어, 오전/오후는 `오전` 또는 `오후`, 시각은 앞자리 0이 없는 ASCII 숫자 1–12와 `시`다. 단어 사이는 공백 한 칸이다. 출력은 원문의 `뵙겠습니다`만 `뵐게요!`로 교체하고 맨 앞에 `좋아요, `를 한 번 선택적으로 붙일 수 있다. 그 밖의 UTF-8 바이트와 순서는 같아야 한다.
- 원문과 동일한 출력, 허용하지 않은 인사나 긍정 접두어, 다문장, 거절·취소·질문·가정·인용·부정 표현, 사실 추가·삭제·이동·변경과 검증 불가는 모두 `422 style_facts_unverified`다. 후보 본문은 저장하거나 반환하지 않는다.
- 앱은 요청 시점에 활성 화면·연결·계정·세션·요청 ID·편집 판과 원본 바이트를 고정한다. 이미 편집한 초안은 대상으로 삼지 않는다. 응답 시 하나라도 달라졌거나 §47.6의 예문 변경·접근 해제·화면 이탈이 있었으면 폐기한다. 성공 결과는 해당 편집란의 본문에만 한 번 적용한다. ‘되돌리기’는 변환 후 추가 편집이 없을 때만 원본 바이트를 그대로 복구한다. 추가 편집이 있으면 자동으로 덮어쓰지 않는다. 예문이 바뀌면 이전 변환 미리보기를 지우고 아직 편집하지 않은 적용본을 원본으로 돌린다. 권한 상실 시 임시 본문과 되돌리기 사본을 모두 지운다.
- 처리 중에는 적용 버튼을 잠근다. 예약 전 거절은 사유를 해소한 뒤 수동 요청을 허용한다. 통신 실패·응답 유실·`style_pending`은 같은 유효한 원본에서 사용자 재시도만 허용한다. 적용 완료·되돌리기·사용자의 요청 취소·예약 후 종료 오류 확정 뒤에는 같은 원본의 적용 버튼을 다시 켜지 않는다. 중복·지연 응답으로 다시 적용하지 않는다.
- 예문 저장·적용·되돌리기는 발송, 수신자·참조·멘션·첨부 변경, §47.4 신호와 수신 기록 추가를 하지 않는다. 발송은 별도 기존 승인 절차만 사용한다. 원본·예문·후보·변환 본문은 로그·이벤트·신호·수신 기록에 남기지 않는다.

**검증**

격리한 실제 서버와 웹·Mac·Android·iOS에서 모델만 대역으로 바꾼다.

| 확인 항목 | 기대 결과 |
|---|---|
| 사실 보존 | ‘목요일 오후 2시에 뵙겠습니다’ → ‘좋아요, 목요일 오후 2시에 뵐게요!’는 200이다. 날짜·시각·이름·금액·조건 변경, 동일 출력, 정중한 거절에 긍정 접두어 추가, 다문장, 검증 불가는 각각 422이며 원본은 그대로다. |
| 실행과 취소 | 예문 없이 409 뒤 저장하고 수동 요청하면 한 번만 실행한다. 동시 요청·응답 유실 후 유효 세션의 재시도로 중복 실행하지 않는다. 실행기 중단은 409다. 앱 취소 뒤 늦은 응답은 적용하지 않는다. |
| 권한과 폐기 | 예문 철회 트랜잭션 직후 재조회 전에도 변환 본문은 0건이다. 동일 예문 재등록·다른 기기·계정 전환·만료 경합·재시작 뒤 이전 본문 노출과 재실행은 0건이다. 원본 상태에 따라 위 6번 순서를 확인한다. |
| 되돌리기 | 되돌린 뒤 원문과 바이트가 같다. 편집 중 응답·되돌린 뒤 늦은 응답은 본문을 바꾸지 않는다. |
| 부작용 | 의도하지 않은 저장·발송·수신자 변경·추가 집계는 각각 0건이다. |

---

## 48. 세션·봇 대화 압축 주체·기준·횟수 집계 계약 (`#1896`, C58)

`GET /api/usage/sessions/:sessionId`가 반환하는 `contextUsage.compaction`은 실제 실행 경로의 압축 주체·적용 기준·집계 범위를 그대로 보고한다.

### 48.1 주체(`owner`)와 출처(`source`)

| 대상 | 실제 동작 | `owner` | `source` | `inheritedFrom` | `thresholdPercent` / `thresholdTokens` | `recentMessagesWindow` |
|---|---|---|---|---|---|---|
| 일반 세션(세션 임계값 지정) | 세션 지정 비율 도달 시 Desk 재시드 | `session` | `session_override` | `null` | 지정 `%` / 창 기준 계산 토큰 | `null` |
| 일반 세션(세션 제공자 위임) | 제공자 자체 압축에 위임 | `provider` | `session_provider_delegation` | `null` | `null` / `null` | `null` |
| 일반 세션(전역 설정 상속) | 전역 `compaction.autoCompactThresholdPercent` 적용 | `user` | `user_setting` | `"global"` | 전역 `%` / 창 기준 계산 토큰 | `null` |
| 일반 세션(기본값) | 제공자 기본 위임(PM·오케스트레이터는 75%) | `provider` | `provider_default` | `"provider"` | 기본 `%` 또는 `null` | `null` |
| 봇 대화(격리 재개 미지원 또는 `rewrite_and_execute`) | 최근 20개 메시지를 유지하고 이전 메시지를 Desk가 직접 요약 | `desk` | `desk_bot_window` | `null` | `null` / `null` (`wouldTrigger: null`) | `20` |
| 봇 대화(격리 재개 지원, `single_pass`) | 최근 20개 유지 + 문맥 창 75% 도달 시 Desk가 재시드·요약 | `desk` | `desk_bot_threshold` | `null` | `75` / `window - window / 4` (기본 창 `200,000` 기준 `150,000`) | `20` |

- 봇 대화(`bot:{botId}`)는 전역 `compaction.autoCompactThresholdPercent`(예: `50%`, `90%`)를 적용하지 않는다. 따라서 봇 응답은 전역 `user_setting`이나 `provider_default`로 내려앉지 않는다.
- `desk_bot_window` 경로의 봇 대화는 최근 20개 메시지 창(`BOT_COMPACTION_RECENT_MESSAGES = 20`)을 유지하며, 토큰 사용량이 `149,999`이든 `150,000`이든 전역 사용자 임계값에 따라 동작이 바뀌지 않는다.
- `desk_bot_threshold` 경로의 봇 대화는 `149,999` 토큰에서는 `wouldTrigger: false`이고 `150,000` 토큰(기본 200K 창 75%)에서 `wouldTrigger: true`다.

### 48.2 횟수 분리와 중복 방지

- `deskCompactCount`: Desk가 실제로 수행한 자동 요약·압축 횟수다. 봇 대화에서는 `prompt_checkpoint`의 `through_seq`가 실제로 전진한 저장(`excluded.through_seq > prompt_checkpoint.through_seq`)만 한 트랜잭션 안에서 1회로 집계한다. 기존 요약 캐시 재사용, `estop` 활성, Class B 비활성 경로는 횟수를 늘리지 않는다.
- `providerCompactCount`: 제공자가 반환한 압축 신호(`compact_boundary` 등)의 횟수다. 봇 실행에서는 `(botId, conversationId, turnId)` 단위로 중복을 제거해 같은 턴의 재전송·중복 신호를 1회만 기록한다.
- `autoCompactCount`는 `deskCompactCount + providerCompactCount`이며, `totalCompactCount`는 `autoCompactCount + manualCompactCount`다.
- **과거 미기록 데이터 정직 표기(`countStatus`)**:
  - `exact`: 범위 내 모든 요약·압축이 추적된 상태다(`0`은 실제 0회).
  - `unknown`: 해당 대화에 `through_seq > 0`인 기존 `prompt_checkpoint`가 있으나 추적된 `deskCompactCount`와 `totalCompactCount`가 `0`인 상태다. 과거 횟수를 임의로 추산하거나 `0`을 확정값으로 꾸미지 않는다.
  - `partial`: 과거 미기록 `prompt_checkpoint` 위에 추적 이후 새 요약·압축이 1회 이상 누적된 상태다.

### 48.3 봇 대화별 집계 범위(`scope`, `conversationId`)

- 직접 봇 대화의 압축 횟수는 `(botId, conversationId)`별로 저장한다. 같은 봇의 다른 대화(`conv-a`와 `conv-b`)는 횟수를 섞지 않는다.
- 예약 루틴 실행(`BotChatOrigin::Routine`)에서 발생한 제공자 압축 신호는 직접 대화 저장 키와 분리된 루틴 키에 기록해 직접 대화 횟수로 번지지 않게 한다.
- `GET /api/usage/sessions/bot:{botId}?conversationId={convId}`는 사용량 원장과 압축 횟수를 모두 해당 `(botId, convId)`로 한정하고 `scope: "conversation"`, `conversationId: convId`를 반환한다. 다른 봇이 소유한 `conversationId`는 `404 conversation_not_found`로 거절한다.
- `conversationId`를 생략한 `GET /api/usage/sessions/bot:{botId}`는 기존 봇 총 사용량 집계를 유지하되, `contextUsage.compaction`은 해당 봇의 최근 비보관 대화(없으면 기본 `conv-{botId}`)에 범위 지정해 `scope: "conversation"`과 `conversationId`를 함께 반환한다.

### 48.4 쉬는 대화 미리 압축

> **승인됨(2026-12-23).** 소유자가 2026-12-22에 기능 도입을 결정했고 2026-12-23에 이 절의 문구를 승인했다. 조건은 다음과 같다. 기본은 꺼짐이다. 1시간 캐시를 기록한 Claude 세션에서만 실행한다. 절약 효과는 아직 재지 않았다. `ADR-0022` `R1-C`의 재개 조건 ②와 ④가 채워지지 않은 채로 예외 승인했다. 근거와 남은 위험은 [`ADR-0022` §6](../../docs/adr/0022-context-compaction-multisession-and-efficiency-gates.md)에 있다.

**설정.** `GET`·`PATCH /api/settings`의 `compaction`에 두 필드를 둔다. 기존 `compaction.autoCompactThresholdPercent`는 바뀌지 않는다.

| 필드 | 값 | 기본 | 잘못된 값 |
|---|---|---|---|
| `idleCompactEnabled` | 불리언 또는 `null`(기본으로 되돌림) | `false` | `400 invalid_compaction_threshold` |
| `idleCompactMinUsedPercent` | 정수 40–90 또는 `null`(기본으로 되돌림) | `50` | `400 invalid_compaction_threshold` |

파일에 저장된 값이 잘못되어 있으면 꺼짐으로 읽는다. `AFDESK_B_OFF=1`이면 저장값과 무관하게 실행하지 않는다.

**실행 조건.** 다음 메시지의 턴을 시작할 때 한 번 판정한다. 아래를 모두 만족하면 §48.1의 Desk 재시드를 실행한다.

1. 이어 갈 프로바이더 세션이 있고, 계정 변경·사용량 임계값·오염된 직전 턴으로 이미 재시드하지 않는다.
2. 직전 턴이 `completed`이고, 그 턴의 `last_context_tokens`가 `창 * 비율 / 100` 이상이다.
3. 그 턴의 원장이 1시간 캐시 쓰기를 기록했고(`cache_write_1h_tokens > 0`), 마지막 활동 뒤 3,600,000ms 이상 지났다.
4. 실행 중인 턴·자식 세션, 열린 승인·질문, 유효한 도구 승인이 없다.
5. `af` 결속 세션, 제공자 위임 세션, 봇 대화가 아니다.

점유량, 창 크기, 캐시 수명, 시각 중 하나라도 모르면 실행하지 않는다.

**응답.** 켜져 있을 때만 일반 세션의 `contextUsage.compaction`에 `idle`을 더한다. 꺼져 있거나 `AFDESK_B_OFF=1`이거나 봇 대화이면 필드 자체가 없다. §48.1의 `owner`·`source`는 바뀌지 않는다.

| 필드 | 뜻 |
|---|---|
| `owner` / `source` | `user` / `user_idle_setting` |
| `minUsedPercent` / `minUsedTokens` | 적용 비율 / 창 기준 계산 토큰(창을 모르면 `null`) |
| `cacheLifetimeMs` | 직전 턴이 기록한 캐시 수명(모르면 `null`) |
| `wouldTrigger` | 지금 메시지를 보내면 실행하는지. 사용량이나 수명을 모르면 `null` |
| `blockedReason` | 실행하지 않는 이유: `threshold_applies`, `no_resume_session`, `account_changed`, `af_bound`, `provider_delegated`, `turn_active`, `child_session_active`, `approval_pending`, `prior_turn_unsettled`, `usage_unknown`, `below_min_usage`, `cache_lifetime_unknown`, `cache_alive`. 실행하면 `null` |
| `idleCompactCount` | 이 이유로 실행한 횟수. `deskCompactCount`에 포함된 수이며 따로 더하지 않는다 |

`account_changed`: 대화에 쓸 계정이 바뀌어 다음 메시지에서 계정 변경 재시드를 먼저 한다. 유휴 압축으로 실행하거나 세지 않는다. 실제 턴과 같은 판정을 쓰고, 실제 턴이 계정 변경으로 재시드할 때만 이 값을 낸다. 이때 `no_resume_session`을 뺀 다른 이유보다 먼저다.

한 번 실행하면 `deskCompactCount`와 `idleCompactCount`를 각각 1 늘린다. 재시드로 줄어든 토큰을 제공자 압축으로 다시 세지 않는다. 사용량 임계값도 넘었으면 임계값 압축으로만 센다.

---

## 49. 일반 Desk 세션의 워크트리 생성 출처와 삭제 권한 (#2323, #2324)

### 49.1 적용 범위

이 절은 일반 Desk 세션에 적용한다. `af`에 결속된 세션의 워크트리는 기존 `af gc` 계약을 따른다. Desk의 보관·기간 정리·수동 삭제는 해당 워크트리를 삭제하지 않는다.

### 49.2 생성 출처

`worktreePath` 등록은 해당 경로의 사용 요청이다. 등록만으로 자동 삭제 권한을 부여하지 않는다.

서버 DB의 `sessions.worktree_origin`은 다음 세 값만 허용한다.

| 값 | 기록 조건 | 자동 삭제 |
|---|---|---|
| `desk_created` | 서버가 새 연결 워크트리를 생성하고 생성 직후의 등록 지문을 같은 세션에 결속했다 | 조건부 허용 |
| `external` | 외부 경로를 등록하거나 기존 워크트리를 공유했다 | 금지 |
| `unknown` | 기존 행을 이관했거나 생성 출처를 증명할 수 없다 | 금지 |

기존 행은 모두 `unknown`으로 이관한다. 경로 접두사, 브랜치 이름, 세션 역할, 기존 등록 지문으로 생성 출처를 추정하지 않는다.

서버 내부 생성 경로만 `desk_created`를 지정할 수 있다. 요청 본문의 `owned`, `managed`, `origin`, `worktreeOrigin`, `worktree_origin`과 중첩 필드는 삭제 권한에 영향을 주지 않는다.

세션 행과 `desk_flags`의 `session_worktree_identity:<sessionId>` 등록은 같은 쓰기 트랜잭션에서 처리한다. 등록 경로와 지문을 확인하지 못하면 `desk_created`를 기록하지 않는다.

새 연결 워크트리를 만들지 않는 재등록은 `desk_created`를 부여하거나 상속하지 않는다. 갈라낸 대화를 포함해 새 연결 워크트리를 실제로 생성한 세션은 원본과 따로 된 생성 증명을 사용한다.

### 49.3 자동 정리

세션 보관과 기간 정리는 같은 삭제 검사를 사용한다.

자동 삭제는 보관된 세션 중 `worktree_origin = 'desk_created'`이고 제거 시각이 없으며 등록 지문과 현재 지문이 일치할 때만 허용한다. 삭제 권한을 확보할 때와 실제 제거 직전에 조건을 다시 확인한다.

기간 정리는 설정이 켜져 있을 때만 실행한다. 보관된 일반 세션 중 `worktree_origin = 'desk_created'`이고 `worktree_removed_at IS NULL`이며 비활성 기한이 지난 행을 SQL에서 먼저 선별한다. 프로젝트와 워크트리 경로가 없거나 `af`에 결속된 행, 활성 세션과 실행 중인 턴이 있는 행은 제외한다. 열린 PR이 있는 행은 자동 삭제 대상으로 선택하지 않는다.

`sessions.worktree_retire_state`는 `idle`, `pending`, `missing`, `replaced` 중 하나이며 기본값은 `idle`이다. 이 값은 기간 정리의 진행과 제외 사유만 나타낸다. 삭제 권한을 부여하지 않으며 `worktree_removed_at`을 대체하지 않는다.

기간 정리는 한 번에 하나의 순회만 실행한다. 순회를 시작할 때 쓰기 트랜잭션에서 기존 `pending` 행을 먼저 확인한다. 기존 `pending` 행이 있으면 해당 순회를 이어간다. 없으면 위 SQL 조건을 만족하는 모든 `idle` 행을 같은 트랜잭션에서 `pending`으로 바꾼다. 진행 중인 순회에는 새 행을 추가하지 않는다.

점검 페이지는 `worktree_origin = 'desk_created' AND archived_at IS NOT NULL AND worktree_removed_at IS NULL AND worktree_retire_state = 'pending'` 조건에 `ORDER BY updated_at ASC, id ASC LIMIT 200`을 적용한다. 부분 인덱스는 `sessions(worktree_retire_state, updated_at, id) WHERE worktree_origin = 'desk_created' AND archived_at IS NOT NULL AND worktree_removed_at IS NULL`을 사용한다. `LIMIT 200`은 페이지 크기이며 전체 순회의 점검 상한이 아니다.

열린 PR, 수정 파일, 열린 터미널, 잠금, 일시적 검사 실패 등으로 삭제를 보류한 행은 `idle`로 바꿔 현재 순회에서 제외한다. 등록 폴더의 부재가 확인되면 `missing`, 등록 지문과 다른 폴더로 교체된 사실이 확인되면 `replaced`로 기록한다. 부재와 교체를 확인할 수 없는 검사 실패는 종결 상태로 기록하지 않는다. 점검 상태 변경만으로 `updated_at`과 `worktree_removed_at`을 변경하지 않는다.

각 점검 결과를 DB에 기록한 뒤 남은 `pending` 행을 계속 조회한다. 순회 도중 대상 범위를 벗어난 행은 현재 순회에서 제외한다. 미처리 `pending` 행이 남아 있으면 순회를 완료로 판정하지 않는다. 실행 중단이나 데몬 재시작 후에도 기존 순회를 먼저 이어간다. 현재 순회가 끝난 뒤 새로 적격이 된 행과 재점검할 `idle` 행을 다음 순회에 포함한다.

삭제 권한을 확보할 때와 실제 제거 직전에 생성 출처, 보관 상태, 제거 시각, 비활성 기한, 열린 PR 여부, 등록 지문과 §49.4의 안전 조건을 다시 확인한다. 실제 제거가 성공한 행에만 §49.6에 따라 제거 시각을 기록한다.

외부 또는 출처 불명 워크트리를 보관하면 세션 보관은 성공한다. 워크트리 결과는 `skipped_external`이며 보존 사유를 반환한다. 기간 정리는 해당 행을 건너뛴다.

### 49.4 공통 안전 검사

다음 조건을 하나라도 확인하지 못하면 삭제를 거절하고 폴더를 보존한다.

1. 세션과 프로젝트가 일치하고 승인한 저장소에 연결된 워크트리다.
2. 메인 저장소가 아니며 등록 경로와 현재 디렉터리의 지문이 일치한다.
3. 해당 경로와 하위 경로를 사용하는 활성 세션이나 실행 중인 턴이 없다.
4. 대상 세션, 공유 세션, 해당 경로의 열린 터미널이 없다.
5. 수정 파일, 미추적 파일, Git이 무시하는 파일이 없다.
6. Git 잠금, 다른 정리 작업, 외부 열린 파일 핸들이 없다.
7. 기존 연결 등록, 하위 저장소와 서브모듈 검사를 통과한다.

경로 교체, 지문 누락, 접근 실패와 검사 실패는 삭제를 허용하는 근거가 될 수 없다. 최종 디렉터리 삭제는 이동 격리 후 재검증(`MovedWorktree::finish`) 절차를 사용해 디렉터리 정체성이 삭제 직전까지 유지되게 한다. 개별 파일 단위 unlink 경합은 이 절의 디렉터리 정체성 검증 범위 밖의 잔여 위험으로 분리해 추적한다.

### 49.5 소유자의 수동 삭제

인증된 소유자(`desktop_owner` 또는 `ssh_attach`)는 보관된 일반 세션의 워크트리를 별도 동작으로 삭제할 수 있다. 모바일·봇·세션 주체는 거절한다.

- `GET /api/sessions/:id/worktree-removal`: 인증된 소유자에게 삭제 대상과 확인값(`sessionId`, `projectId`, `worktreePath`, `origin`: `"desk_created" | "external" | "unknown"`, `expectedFingerprint`)을 `200`으로 반환한다. 조회는 세션, 등록 지문, 기간 정리 상태와 제거 시각을 변경하지 않는다. `expectedFingerprint`는 `[sessionId, projectId, normalizedWorktreePath, registeredFingerprint]`(`normalizedWorktreePath`는 `normalize_worktree_path_key` 정규화 결과)의 UTF-8 JSON 직렬화 SHA-256 소문자 64자리 값이며, 전체 등록 지문 대신 대상 결속에만 사용한다. `GET`이 반환할 수 있는 오류는 `401`, `403 owner_required`, `404 session_not_found`, `404 worktree_missing`, `409 af_worktree_forbidden`, `409 session_not_archived`, `409 worktree_removed`, `409 worktree_identity_unavailable`, `503 worktree_inspection_failed`이다. 삭제 대상이 없으면 확인값을 반환하지 않는다.
- `POST /api/sessions/:id/worktree-removal`: `{ sessionId, projectId, worktreePath, expectedFingerprint, confirm: true }`를 엄격히 검증하며(`force`, `owned`, `managed`, `origin` 등 추가 필드 거절), 저장된 대상과 확인값을 다시 비교하고 §49.4의 모든 검사를 적용한다. 성공 응답은 `200` `{ session, worktree: { status: "removed", reason: null, message } }`이며, `session.worktreeRemovedAt`은 실제 제거 시각을 담는다.

삭제 요청은 활성 세션을 중지하거나 열린 터미널을 종료하지 않는다. 기존 보관 요청의 `force`는 수동 삭제 권한을 부여하지 않는다. 성공하면 해당 연결 워크트리 폴더와 그 연결 등록만 제거하며, 브랜치·세션·턴·메시지·체크포인트·실행 기록을 삭제하지 않는다. 대화 삭제는 §55를 따른다.

| HTTP | `error.code` | 조건 |
|---:|---|---|
| 400 | `invalid_worktree_removal` | 잘못된 JSON·확인 누락·추가 필드 |
| 401 | 기존 인증 오류 | 인증되지 않은 호출 |
| 403 | `owner_required` | 소유자가 아님 |
| 404 | `session_not_found` | 세션 없음 |
| 404 | `worktree_missing` | 등록된 실제 폴더 없음 |
| 409 | `af_worktree_forbidden` | `af` 결속 세션 |
| 409 | `session_not_archived` | 보관되지 않은 세션 |
| 409 | `worktree_removed` | 이미 제거 완료 |
| 409 | `worktree_binding_mismatch` | 세션·프로젝트·경로 결속 불일치 |
| 409 | `worktree_identity_unavailable` | 등록 지문 없음 |
| 409 | `worktree_identity_mismatch` | 경로 교체 또는 확인값 불일치 |
| 409 | `worktree_active_session` | 활성 세션·턴·공유 경로 |
| 409 | `worktree_open_terminal` | 열린 터미널 |
| 409 | `worktree_dirty_files` | 수정·미추적 파일 |
| 409 | `worktree_ignored_files` | ignored 파일 |
| 409 | `worktree_git_locked` | Git 잠금 |
| 409 | `worktree_retiring` | 다른 정리 작업 |
| 409 | `worktree_open_handles` | 외부 열린 핸들 |
| 409 | `worktree_unapproved_repository` | 다른 저장소·메인 저장소 |
| 409 | `worktree_unsafe` | 하위 저장소·서브모듈 등 |
| 503 | `worktree_inspection_failed` | 필요한 검사를 완료할 수 없음 |
| 500 | `worktree_removal_failed` | 실제 제거 또는 완료 기록 실패 |

### 49.6 결과와 제거 시각

`worktree_removed_at`은 확인한 워크트리를 실제로 제거한 작업이 성공한 경우에만 새로 기록한다.

외부 보존, 출처 불명, 지문 불일치, 경로 부재, 경로 교체, 잠금과 검사 실패에는 제거 시각을 기록하지 않는다. 보관 해제(`POST /api/sessions/:id/unarchive`)는 `worktree_removed_at IS NULL`인 행에서 등록 지문이 교체된 경우에만 `409 worktree_identity_mismatch`로 거절하며 남의 폴더에 세션을 다시 붙이지 않는다. 워크트리 폴더가 없는 행(자동 제거된 `worktree_removed_at IS NOT NULL` 행과 외부에서 사라진 `worktree_removed_at IS NULL` 행 모두)은 보관 해제를 허용하고, 미제거 부재 행의 별도 표지는 유지하며 `worktree_removed_at`을 새로 기록하지 않는다. 수동 삭제(`GET`/`POST /api/sessions/:id/worktree-removal`)에서 `worktree_removed_at IS NOT NULL`이면 실제 폴더의 존재 여부와 관계없이 `409 worktree_removed`를 반환한다. `worktree_removed_at IS NULL`이고 등록된 실제 폴더의 부재가 확인되면 `404 worktree_missing`을 반환한다. 접근 실패 등으로 폴더의 존재 여부를 확인할 수 없으면 `503 worktree_inspection_failed`를 반환한다. 부재와 검사 실패에는 `worktree_removed_at`을 기록하지 않는다. 등록 폴더의 부재와 교체가 확인되면 각각 `worktree_retire_state = 'missing'`, `worktree_retire_state = 'replaced'`로 기록해 기간 정리 대상에서 제외한다. 보관 해제만으로 이 표지를 초기화하지 않는다. 등록 대상의 정체성을 다시 검증한 별도 처리에서만 제외 상태를 해제할 수 있다. 이 표지는 삭제 권한을 부여하거나 `worktree_removed_at`을 대체하지 않는다. 검증된 `desk_created` 워크트리의 자동 제거가 성공해도 같은 경로를 공유하는 `external`/`unknown` peer 세션에는 `worktree_removed_at`을 연쇄 기록하지 않는다.

보관 응답의 `worktree.status`는 `removed`, `kept_changes`, `skipped_external`, `none`, `failed` 중 하나다. `worktree.reason`은 구조화된 사유(`external_origin`, `unknown_origin`, `unapproved_repository`, `identity_unavailable`, `identity_mismatch`, `active_session`, `open_terminal`, `dirty_files`, `ignored_files`, `git_locked`, `cleanup_busy`, `open_handles`, `unsafe_worktree`, `missing`, `inspection_failed`, `session_unarchived`, `path_changed`, `already_removed`)다. 화면은 오류 문구를 분석해 동작을 결정하지 않는다.

삭제가 거절되면 원인을 표시한다. 사용자가 원인을 해소하고 대상을 다시 확인한 뒤에만 수동 삭제를 재시도할 수 있다.

---

## 50. 옵트인 기능 설정 우선순위와 읽기 전용 사전 탐색 계약 (`#2371`, `ADR-0037`)

이 절은 `#2371`(`O-01`–`O-09`, `R-06`, `R-07`)의 소유자 설정 키, 쓰기 주체·거절 규칙, 우선순위, 읽기 전용 운영 상태 및 사전 탐색 와이어 계약을 정의한다. 기존 `capabilities.schema`(`1`)와 닫힌 사유 집합(`§28`)은 바꾸지 않는다.

### 50.1 설정 키, 쓰기 주체, 거절 규칙 및 우선순위

`PATCH /api/settings`로 갱신하는 옵트인 설정 키는 아래와 같다.

| JSON 경로 | 저장 타입 | 쓰기 주체 | 미기재(`null`/부재) 시 동작 | 거절 규칙 |
|---|---|---|---|---|
| `lsp.enabled` | `boolean` | `desktop_owner:`·`Local` 전용 | 레거시 `AFDESK_LSP_ENABLED` 폴백, 없으면 `false` | 비소유자 `403 owner_required`, 비불리언 `400 invalid_settings_patch` |
| `lsp.bridgeEnabled` | `boolean` | `desktop_owner:`·`Local` 전용 | 매니저 실효 상태 상속 | 비소유자 `403 owner_required`, 비불리언 `400 invalid_settings_patch` |
| `lsp.directDownload` | `boolean` | `desktop_owner:`·`Local` 전용 | 레거시 `AFDESK_LSP_DIRECT_DOWNLOAD` 폴백, 없으면 `false` | 비소유자 `403 owner_required`, 비불리언 `400 invalid_settings_patch` |
| `sessions.conversationQuote` | `boolean` | `is_owner_approval_actor` | `false` | 비소유자 `403 owner_required`, 비불리언 `400 invalid_settings_patch` |
| `sessions.pmWorkTasks` | `boolean` | `is_owner_approval_actor` | `true` (정상 파일·새 설치 부재 시만; 명시 `false`·손상·비불리언·비객체 `sessions`·읽기 실패·실행 근거 부재 시 `false`) | 비소유자 `403 owner_required`, 비불리언 `400 invalid_settings_patch` |
| `sessions.continueAfterRestart`(`#4952`) | `boolean` | `is_owner_approval_actor` | `true` (비불리언·비객체 `sessions`면 `false`. 읽기 실패면 시작하지 않고 기다린다) | 비소유자 `403 owner_required`, 비불리언 `400 invalid_settings_patch` |
| `sessions.teamTurnLimit`(`#4835`, 구현 전) | `integer` 1~8 | `is_owner_approval_actor` | `4` | 비소유자 `403 owner_required`, 범위 밖이나 비정수 `400 invalid_settings_patch` |
| `sessions.approvedRecall` | `boolean` | `is_owner_approval_actor` | `false` | 비소유자 `403 owner_required`, 비불리언 `400 invalid_settings_patch`, 선행 조건 미충족 시 `true` 쓰기 `409 release_prerequisite_unmet` |
| `bots.memoryRestoreReview` | `boolean` | `desktop_owner:`·`Local` 전용 | `false` | 비소유자 `403 owner_required`, 비불리언 `400 invalid_settings_patch` |
| `providers.multiAccountLogin` | `boolean` | `is_owner_approval_actor` | 출시 조건 충족 시 `AFDESK_MULTI_ACCOUNT_LOGIN_AVAILABLE` 폴백, 미충족 시 `false` | 비소유자 `403 owner_required`, 비불리언 `400 invalid_settings_patch`, 선행 조건 미충족 시 `true` 쓰기 `409 release_prerequisite_unmet` |
| `providers.agyReadOnlySandbox` | `boolean \| null` | `is_owner_approval_actor` | 레거시 `AFDESK_AGY_PM_SANDBOX` 폴백 | 비소유자 `403 owner_required`, `boolean`/`null` 외 `400 invalid_settings_patch` |
| `providers.claudeForceLivePreflight` | `boolean` | `is_owner_approval_actor` | 레거시 `AFDESK_CLAUDE_LIVE_PREFLIGHT` 폴백, 없으면 `false` | 비소유자 `403 owner_required`, 비불리언 `400 invalid_settings_patch` |

- **부모 객체 우회 차단:** `lsp`, `sessions`, `bots`, `providers` 부모 키를 `null`이나 비객체로 보내 보호된 하위 키를 통째로 지우는 요청도 비소유자에게 `403 owner_required`, 소유자에게 `400 invalid_settings_patch`로 거절한다.
- **음성 사례:** `mobile:readonly`는 공용 인증 계층(`server-rs/crates/af-desk-server/src/auth.rs:715-744`, `server-rs/crates/af-desk-server/src/auth.rs:1104-1113`)이 먼저 `403 forbidden`으로 거절하고, `mobile:standard`가 옵트인 키를 쓰거나 `ssh_attach:`가 `desktop_owner:`·`Local` 전용 키(`lsp.*`, `bots.memoryRestoreReview`)를 쓰면 `server-rs/crates/af-desk-server/src/routes_batch2/projects_settings.rs:439-460`·`af_desk_db::SettingsWriter`가 `403 owner_required`로 거절하며 실효 변경은 모두 `0`건이다. (`#2472`로 3계층 `SettingsWriter` 가드가 반영됨.)
- **우선순위:** (1) 전역 안전·Class B 끄기 스위치(`AFDESK_B_OFF=1` 등) → (2) 필수 플랫폼·의존성·보안 검사 및 출시 선행 조건 게이트 → (3) 저장된 소유자 설정값 → (4) 레거시 환경변수 폴백(부재 시에만) → (5) 기본 꺼짐(단, `sessions.pmWorkTasks`는 `#4710`에 따라 정상 파일·새 설치 부재 시 기본 켜짐이며 손상·읽기 실패·실행 근거 부재 시 닫힘. `sessions.continueAfterRestart`도 기본 켜짐이다).
- **명시적 `false` 우선 및 업그레이드 안내:** 저장된 `false`는 긍정 레거시 환경변수보다 항상 우선한다. 환경변수 폴백이 있는 키는 부재 상태와 명시적 `false`를 구분하며, 폴백 해석 전에 기본 `false`를 디스크에 채우지 않는다. 기존 `lsp_opt_in_enabled`(`server-rs/crates/af-desk-server/src/capability/misc.rs:69-76`)는 `AFDESK_LSP_ENABLED=1`이 저장된 `false`를 이겼고 `agy_pm_sandbox_support_for_opt_in`(`server-rs/crates/af-desk-server/src/providers/agy_sandbox_profile.rs:309-316`)도 `Some(false)`에서 환경변수로 내려갔다. 이 변경으로 의도적으로 우선순위가 역전되므로, 디스크에 `lsp.enabled: false`가 있는 채로 `AFDESK_LSP_ENABLED=1`을 쓰던 설치는 업그레이드 후 실효값이 `false`가 되며 `GET /api/settings/feature-status`·`GET /api/lsp/status`·변경 기록으로 드러난다.
- **`lsp.bridgeEnabled` 상속 식:** `lsp_bridge_effective = lsp_manager_effective && (lsp.bridgeEnabled ?? lsp_manager_effective)`. 매니저 실효 상태가 `false`이면 브리지 설정값과 무관하게 `false`다.
- **`O-09` 필수 검증과 강제 재검사 분리:** 필수 구독 신원·과금 검증은 일반 비테스트 실행에서 항상 동작하며 설정으로 끌 수 없다. `providers.claudeForceLivePreflight: true`의 추가 실효 효과는 `CANARY_CACHE_TTL`(60초, `server-rs/crates/af-desk-server/src/providers/claude_auth.rs:30`, `server-rs/crates/af-desk-server/src/providers/claude_auth.rs:1019`) 캐시를 우회해 즉시 새 라이브 사전 검사를 수행하고, 테스트·격리 환경(`AFDESK_TEST=1` 또는 격리 bin dir)에서도 사전 검사를 강제하는 것이다.
- **출시 선행 조건(우선순위 2 서버 강제):** `sessions.approved_recall`(§28·§34의 `#816`·`#817`)과 `providers.multi_account_login`(§26.7·§28의 `#1983`, `#1985`–`#1987`, `#1989`)은 서버 판 상수 또는 검증된 출시 증거로 강제한다. 미충족 시 디스크에 `true`가 남아 있어도 실효값은 `false`이며, `true` 쓰기 요청은 `409 release_prerequisite_unmet`으로 거절한다(§47 선례, `false` 쓰기는 항상 허용). `bots.memory_restore_review`(§26.4·§28), `providers.agy_read_only`(실행 가능한 `/usr/bin/sandbox-exec`), `personal_assist.device_query`(§26.10)의 기존 조건도 유지한다. `[미확인]` 과거 선행 이슈의 종결·병합 증빙은 별도 출시 검증에서 확인한다.

### 50.2 소유자 전용 운영 상태 (`GET /api/settings/feature-status`)

`GET /api/settings/feature-status`는 로컬 소유자(`desktop_owner:`·`Local`) 전용 읽기 경로다. `server-rs/crates/af-desk-server/src/auth.rs:1129-1150`이 `mobile:*` GET의 `/api/settings` 접두사를 통과시키므로 핸들러가 직접 주체를 검사한다. 응답에는 `Cache-Control: no-store` 헤더를 붙인다.

```json
{
  "schema": 1,
  "lspDirectDownload": {
    "requested": false,
    "effective": false,
    "source": "default",
    "reason": "disabled"
  },
  "claudeForceLivePreflight": {
    "requested": false,
    "effective": false,
    "source": "default",
    "reason": null
  },
  "claudeSubscriptionVerificationRequired": true
}
```

- `source` 닫힌 집합: `"default"` | `"settings"` | `"environment"`.
- `reason` 닫힌 집합: `null` | `"disabled"` | `"class_b_off"` | `"lsp_off"` | `"missing_runtime"` | `"unsupported_platform"` | `"release_prerequisite_unmet"`. `§28`의 닫힌 `Reason` 집합을 바꾸지 않는다. 클라이언트는 알 수 없는 `reason`을 사용 불가로 닫는다.
- `claudeSubscriptionVerificationRequired` 계산 식: `!is_test_or_isolated_env || has_stored_auth_record || claude_force_live_preflight_effective`(`server-rs/crates/af-desk-server/src/providers/claude_auth.rs:2058-2073` 일치; 일반 비테스트 실행에서는 항상 `true`).
- 이 요청은 `auth status` 실행, 자격 증명 읽기, 언어 서버 기동, 원격 통신, 설치 제안 생성을 모두 금지한다(부작용 0건).

| 조건 | HTTP | 오류 코드 |
|---|---:|---|
| 미인증 | 401 | `unauthorized` |
| `mobile:standard`, `mobile:readonly`, `ssh_attach:` | 403 | `owner_required` |
| 로컬 소유자 정상 조회 | 200 | — (`Cache-Control: no-store`) |

### 50.3 LSP 플랫폼·설치 가능 사전 탐색 (`R-06`, `GET /api/lsp/status`)

기존 `GET /api/lsp/status`의 언어별 상태에 아래 필드를 추가(additive)한다. 기존 `directInstallSupported`는 호스트 수준의 기술적 지원 여부로 그대로 유지한다.

| 추가 필드 | 타입 | 의미 |
|---|---|---|
| `platformSupported` | `boolean` | 이 운영체제에서 해당 언어 서버를 지원하는지 여부 |
| `queryAvailable` | `boolean` | 매니저·호스트·런타임·설치·호환성 조건을 모두 통과해 질의가 가능한지 여부 |
| `directDownloadEnabled` | `boolean` | 소유자 동의와 다운로드 정책이 직접 전송을 허용하는지 여부 |
| `installMode` | `"direct" \| "manual" \| "unsupported" \| "disabled"` | 현재 사용 가능한 설치 경로 |
| `unavailableCode` | 닫힌 열거형 \| `null` | 현재 동작을 쓸 수 없을 때의 안정 사유 코드 |

- `unavailableCode` 닫힌 집합: `null` | `"unsupported_platform"` | `"disabled"` | `"class_b_off"` | `"lsp_off"` | `"missing_runtime"` | `"not_installed"` | `"incompatible"` | `"network_download_not_configured"`. 클라이언트는 알 수 없는 값을 사용 불가로 처리한다.
- **`installMode` 결정 우선순위(위에서부터 적용):**

| 순위 | 조건 | `installMode` | 기본 `unavailableCode` |
|---:|---|---|---|
| 1 | `!platformSupported` | `"unsupported"` | `"unsupported_platform"` |
| 2 | 매니저 비활성 / `AFDESK_B_OFF=1` / `AFDESK_LSP_OFF=1` | `"disabled"` | `"class_b_off"` \| `"lsp_off"` \| `"disabled"` |
| 3 | 필수 런타임 누락 | `"manual"` | `"missing_runtime"` |
| 4 | `directInstallSupported && directDownloadEnabled` | `"direct"` | 설치 완료 시 `null`, 미설치 시 `"not_installed"` |
| 5 | 그 밖의 경우 | `"manual"` | 직접 설치는 지원하나 다운로드 미동의 시 `"network_download_not_configured"`, 설치 완료·호환 시 `null`, 미설치 시 `"not_installed"` |

- 비-macOS `sourcekit-lsp` 설치 미리보기의 `501 unsupported_platform` 거절(`server-rs/crates/af-desk-server/src/lsp_manager/install.rs:1939-1945`)은 그대로 유지한다.
- 후속 서버 구현에서는 `server-rs/crates/af-desk-server/src/lsp_manager/install.rs:698-726`의 `override_binary` 검사보다 플랫폼 검사를 먼저 수행하도록 정합화한다.
- `GET /api/lsp/status`와 `POST /api/lsp/rediscover`(`lsp.rediscover` 액션 포함)의 언어별 상태에는 선택 필드 `pendingProposal`(`{ proposal, proposalCard }`, `POST /api/lsp/install/preview` 응답과 동일 모양)을 포함한다. 조건을 하나라도 만족하지 않으면 필드를 생략한다.
  - 노출 조건: `IngressMode::Local` 및 로컬 소유자(`desktop_owner:`), 비-`BootHold`, 매니저 활성, `installState == "pending_approval"`, 신뢰 호스트 템플릿(`af.lsp.install_proposal`), `replay_only == false`, 표면·의도 모두 미만료·미소비, `owner`·`host`·`root`·`policyGeneration` 일치(상태 반환 직전 현재 `policy_generation` 재확인).
  - 같은 언어에서 최신 제안을 취소·승인·`continue_without`으로 종결하면 `installState`가 `pending_approval`을 벗어나므로 이전 제안은 다시 노출되지 않는다.

### 50.4 기기별 조회 지원·허용 사전 탐색 (`R-07`, `POST /api/personal-connections/device/discovery`)

소유자가 조회 실행 전에 페어링 기기의 지원 종류와 허용 종류 교집합을 확인할 수 있도록 읽기 전용 경로 `POST /api/personal-connections/device/discovery`를 추가한다. 이 경로는 `§28`에 따라 `personal_assist.device_query` 표지로 닫히며, 표지가 열린 동안 로컬 소유자(`desktop_owner:`·`Local`)만 호출할 수 있다. 비공개 식별자(`deviceId`, `botId`, `conversationId`)가 URL 쿼리 로그에 남지 않도록 `POST`를 사용한다. 핸들러와 기능 표지 게이트(`503 capability_unavailable`)의 모든 응답에 `Cache-Control: no-store`를 붙이며, 그 앞단 공용 인증 계층(`401 unauthorized`, `mobile:readonly`의 `403 forbidden`) 거절은 기존 인증 응답 형식을 따른다.

요청:

```json
{
  "deviceId": "paired-device-id",
  "botId": "bot-id",
  "conversationId": "private-conversation-id"
}
```

온라인 응답:

```json
{
  "schema": 1,
  "deviceId": "paired-device-id",
  "online": true,
  "supportedKinds": [
    "calendar_busy",
    "contact_selected"
  ],
  "allowedKinds": [
    "calendar_busy"
  ],
  "availableKinds": [
    "calendar_busy"
  ],
  "presenceExpiresInMs": 42000
}
```

오프라인 응답:

```json
{
  "schema": 1,
  "deviceId": "paired-device-id",
  "online": false,
  "supportedKinds": [],
  "allowedKinds": [
    "calendar_busy"
  ],
  "availableKinds": [],
  "presenceExpiresInMs": 0
}
```

| 조건 | HTTP | 응답 / 오류 코드 |
|---|---:|---|
| 전역 `personal_assist.device_query` 비활성 | 503 | `capability_unavailable` (`capability: "personal_assist.device_query"`, `reason: "disabled"`) |
| 미인증 | 401 | `unauthorized` (공용 인증 계층) |
| 읽기 전용 모바일 호출자(`mobile:readonly`) | 403 | `forbidden` (공용 인증 계층 `is_cds_denied_path`, `no-store` 앞단) |
| 비로컬 호출자(`mobile:standard`, `ssh_attach:`) | 403 | `owner_required` (`no-store`) |
| 페어링 기기 없음 또는 다른 소유자 | 404 | `device_not_found` |
| 읽기 전용 기기(`mobile:readonly`) | 403 | `readonly_device_forbidden` |
| 잘못된 식별자 또는 알 수 없는 필드(`allow`, `scope`, `requestId`, `queryKind` 등) | 422 | `invalid_input` |
| 해당 범위의 유효 허용이 `0`건 | 403 | `personal_device_query_denied` (`200` + `allowedKinds: []`를 반환하지 않음) |
| 조회 중 권한 버전 변경 | 409 | `permission_changed` |
| 예기치 않은 DB·호스트 오류(`host_unavailable`, `personal_connection_not_found` 등) | 4xx/5xx | fail-closed 그대로 반환 (`no-store`) |
| 기기 오프라인(유효 허용 ≥1건) | 200 | `online: false`, `supportedKinds: []`, `allowedKinds: [...]`, `availableKinds: []`, `presenceExpiresInMs: 0` |
| 기기 온라인(유효 허용 ≥1건) | 200 | `availableKinds = supportedKinds ∩ allowedKinds` |
| 직접 미지원 기기 조회(`POST /api/personal-connections/device/query`) | 501 | `unsupported_device` 유지 |
| 직접 오프라인 기기 조회(`POST /api/personal-connections/device/query`) | 503 | `source_unavailable` 유지 |

- `availableKinds = supportedKinds ∩ allowedKinds` 불변식을 항상 지킨다.
- 기기 지원 기능은 기기가 보고한 현재 presence 상태만 사용하고 서버 운영체제에서 추론하지 않는다.
- 이 경로는 권한 생성·변경, `requestId` 발급, 대기 요청 큐잉, 실제 일정·연락처 조회를 수행하지 않는다.
- `personal_access_model` 확인 결과(기준 `origin/main@17bf20bd0`, `design/model/personal_access_output.txt` diff 0) 읽기 전용 탐색은 새 권한 전이를 만들지 않으므로 모델 변경이 불필요하다.

---

## 51. 고객 프로젝트의 완료 검사 (`#2525`, `ADR-0038`)

> 2026-12-22 소유자가 결정 13개(기본값·명령 승인 방식·상한 포함)를 승인했다. 설계 근거와 대안 비교는 [`ADR-0038`](../../docs/adr/0038-customer-project-completion-checks.md)이다. 구현과 화면 하위 이슈 4개는 `#2526`에서 진행한다.

### 51.1 범위와 용어

- **대상.** 완료 검사를 켠 프로젝트의 일반 Desk 코딩 세션에서, 쓰기 가능한 턴이 정상 종료하고 그 턴에서 파일이 바뀐 경우다.
- **대상 아님.** `af` 코딩 실행, 공장 루프(§7.7), 봇과 방 대화(§26), 질문과 읽기 전용 턴, 루틴·자동화·워크플로·역할 턴이다. 공장 루프의 `maxFixAttempts`(기본 `2`, 범위 `0..=2`; 서버 `FactoryLimits.max_fix_attempts`와 자동 수정 루프 계약은 §7.7, TS 계약 `app/packages/contracts/src/factory-api.ts:373`, `MAX_FACTORY_FIX_ATTEMPTS`는 `app/packages/contracts/src/checks.ts:7`) 2회 상한은 그대로 둔다.
- **검사.** 프로젝트 설정 `checks`(`.codeden/project.json`, 없으면 `.agentflow/project.json`)의 명령 하나를 실행하는 것이다. 개수 상한 20, 기본 시간 600초, 최대 3600초는 기존 값이다(`server-rs/crates/af-desk-db-base/src/project_config.rs:12-15`). 설정 읽기와 검증은 기존 `diagnose_project_config`(`server-rs/crates/af-desk-db-base/src/project_config.rs:188`)를 쓴다.
- **연쇄.** 사용자 턴 하나에서 시작한 검사와 자동 턴의 묶음이다. 연쇄 하나는 결과 하나로 끝난다.
- **반환.** 실패한 검사의 내용을 담은 자동 턴을 같은 세션에 넣는 것이다.
- **자동 턴.** 서버가 반환으로 넣은 턴이다. 기존 턴 경로(`spawn_session_turn_with_provenance`, `server-rs/crates/af-desk-server/src/session_runner.rs:8338`)로 시작한다.
- **코드 지문.** 작업 폴더의 `HEAD` OID, `git diff --binary HEAD`, 무시 파일을 뺀 추적하지 않는 파일의 경로와 내용 해시를 합친 SHA-256이다. 턴 시작 직전과 종료 직후에 만든다. 두 값이 다르면 "파일이 바뀐 턴"이다.
- **실패 서명.** 실패한 명령의 (`index`, 종료 코드, 시간 초과 여부)를 `index` 순으로 늘어놓은 값이다. 로그 내용은 넣지 않는다.

### 51.2 결정 13개

2026-12-22 소유자가 승인한 `#2525`의 결정 13개다. 보류한 항목은 없다. 화면 작업의 하위 이슈 4개는 `#2526` 아래에 앱마다 만들었다(웹 `#2547` · Mac GPUI `#2548` · Android `#2549` · iOS `#2550`, §51.10).

| 번호 | 결정 | 이 절의 위치 |
|---:|---|---|
| 1 | **켜는 방법.** 기본 꺼짐. 프로젝트마다 켠다. 웹 프로젝트 설정에서 소유자가 켜고 명령을 승인한다. 결과는 웹, Mac, Android, iOS에서 본다. 기능 표지 `sessions.completion_checks`는 구현과 검증이 끝날 때까지 `disabled`다 | §51.4, §51.8, §51.10 |
| 2 | **명령 신뢰.** 소유자가 내용을 보고 승인한 명령만 실행한다. 내용이 바뀌면 다시 승인받는다. 저장소를 여는 것만으로 명령이 실행되지 않는다 | §51.4 |
| 3 | **실행 조건.** 정상 종료한 쓰기 가능한 코딩 턴이고 그 턴에서 파일이 바뀌었을 때만 실행한다. 그 밖의 턴은 검사도 추가 턴도 0이다 | §51.3의 시작 |
| 4 | **작은 작업.** 문서나 문구만 바꿔도 고객이 정한 검사를 건너뛰지 않는다. 경로별 선택 기능은 없다. 통과하면 모델 호출은 0회다 | §51.3의 시작, 통과 |
| 5 | **상한.** 반환은 최대 3번이다. 코드와 실패가 그대로면 일찍 멈춘다. 횟수, 승인한 명령의 해시, 마지막 결과, 원래 턴 권한, 검증된 프로세스 신원은 DB 표 하나에 저장해 재시작해도 유지한다 | §51.3, §51.6 |
| 6 | **사용자 우선.** 검사 중이나 재시도 대기 중에 사용자가 메시지를 보내거나 취소하면 자동 재시도를 멈춘다 | §51.3의 멈춤 |
| 7 | **정지와 권한.** 비상 정지, 프로젝트 일시 정지(`projects.kill_switch` 직접 확인), 프로바이더 끄기, 사용량 한도, 기능 표지·`AFDESK_B_OFF=1`을 매번 다시 확인한다. 자동 턴은 DB에 고정한 원래 요청의 권한(`origin_elevation_grant`, `origin_autonomy`)과 지금 설정 중 좁은 쪽만 쓴다 | §51.3의 재확인, 자동 턴, §51.6 |
| 8 | **비용.** 자동 턴의 사용량은 기존 `usage_ledger.turn_kind` 열에 `"completion_check"`를 기록해 따로 합산한다(기존 표·열 변경 0). 직접 API는 소유자가 시작하지 않은 턴을 허용하지 않으므로(§26.7 `P14`) 자동 재시도에서 빼고 검사 결과만 보여준다 | §51.3의 실패, §51.5 |
| 9 | **전달 내용.** 실패한 명령, 종료 코드, 로그 끝부분만 보낸다. 명령마다 끝 8KB까지 보내고 기존 비밀 가리기(`redact_sensitive_text_untruncated`, `server-rs/crates/af-redact/src/lib.rs:2141`; `redact_sensitive_text`는 `DEFAULT_PREVIEW_LIMIT = 200`으로 잘라 쓰지 않음, `:58`·`:2134`)를 거친다. 전체 로그는 로컬에 둔다. 로그는 신뢰하지 않는 자료로 표시한다 | §51.7 |
| 10 | **완료 의미.** 결과는 "검사 명령 통과", "검사 실패", "실행하지 못함"이다. 검사 명령이 통과한 것과 바뀐 동작을 사람이 확인한 것은 따로 보여 준다(2027-01-01 소유자 결정). `run.done`과 `af` 원장을 바꾸지 않는다 | §51.5 |
| 11 | **중복 실행.** 고객의 CLI 종료 훅을 찾거나 끄지 않는다. 켜는 화면에서 검사가 두 번 돌 수 있다고 알린다 | §51.4의 `duplicateHookNotice` |
| 12 | **새 프로바이더.** 어떤 코드도 프로바이더 이름 문자열로 동작을 가르지 않는다. 같은 세션 이어 보내기 가능 여부와 직접 API 여부는 정적 서술자(`ProviderDescriptor`, `server-rs/crates/af-desk-server/src/providers/mod.rs:725`)와 레지스트리 등록부로만 판정한다. 현재 `Capabilities`(`:1110-1122`)에 일반 코딩 세션 이어 보내기 필드가 없으므로 `#2526`이 전용 필드를 추가한다(`supports_isolated_bot_resume`는 격리 봇 전용이라 재사용하지 않는다). 못 하면 한 번만 검사하고 결과를 보여준다 | §51.3의 실패 |
| 13 | **실행 환경.** 세션 작업 폴더에서 실행한다. Desk의 비밀 환경 변수는 넘기지 않고 `PATH`, `HOME`, `LANG`, `TMPDIR`, `CI=1`만 넘긴다. 프로젝트마다 한 번에 하나만 돌린다. 살아 있는 서버의 중단·시간 초과는 보유한 자식 핸들과 `reap_process_group_async`(`server-rs/crates/af-desk-server/src/providers/drivers.rs:2517`)로 바로 정리하고(규칙 A), 재시작 뒤 저장된 프로세스 그룹은 부팅 ID·복원 세대·리더 시작 시각 3조건이 모두 맞을 때만 신호를 보낸다(규칙 B·C, 실행 이름과 환경 표식은 쓰지 않는다). 원격 호스트는 첫 버전에서 실행하지 않고 "실행하지 못함"으로 표시한다 | §51.3의 검사 시작, 재시작, §51.6 |

### 51.3 연쇄의 상태와 전이

상태는 `check_pending`, `check_running`, `retry_queued`, `retry_running`, `reported` 다섯 개다. `reported`만 끝 상태다. 상태와 횟수는 §51.6의 표에 쓴다.

- **시작.** 사용자 턴이 끝나면 아래를 이 순서로 본다. 하나라도 걸리면 연쇄를 만들지 않는다(검사 0, 자동 턴 0, 결과 없음): `AFDESK_B_OFF=1`, 표지가 `available`이 아님, 프로젝트에서 꺼짐, 쓰기 가능한 코딩 턴이 아님, 정상 종료가 아님, 코드 지문이 같음, 턴 중에 사용자의 다음 메시지가 들어옴. 다음 메시지가 들어온 경우는 그 메시지의 턴이 끝날 때 새 연쇄로 판정한다.
- **결과만 남기는 시작.** 위를 통과했지만 아래에 걸리면 연쇄를 만들고 바로 `reported`로 닫는다: 정지 사유(`desk_flags.estop`, `projects.kill_switch` 직접 조회 포함)가 있음(`not_run`/`stopped`), 현재 명령 해시가 승인 해시와 다름(`not_run`/`approval_required`), 원격 호스트 프로젝트(`not_run`/`remote_host`), 코드 지문을 만들 수 없음(`not_run`/`check_error`). 연쇄를 만들 때 원래 사용자 턴의 실효 권한(`origin_elevation_grant`, `origin_autonomy`)과 `estop_epoch`를 같은 쓰기 트랜잭션에서 고정한다.
- **검사 시작(`check_pending` → `check_running`).** 같은 프로젝트에서 다른 검사가 돌거나, §51.3 규칙 C에 따라 신원 확인이 불가능한 생존 그룹(`check_pgid IS NOT NULL`)이 남아 있으면 기다린다(검사 0). `HostMode::BootHold`(`host_boot_hold`) 중이면 연쇄를 닫지 않고 `check_pending`에 둔 채 기다린다(검사 0). 시작 직전에 `AFDESK_B_OFF=1`, 표지 `sessions.completion_checks != available`(`stopped_by = 'feature_disabled'`), 정지 사유(`estop_epoch` 불일치, `projects.kill_switch` 직접 조회 포함), §30.2 순서 1·2의 정지와 프로바이더 끄기, 승인 해시(열린 연쇄이므로 불일치 시 `stopped`/`approval_changed`)를 다시 본다. 걸리면 아래 §30.2 대응표에 따라 닫거나 기다린다. 명령은 세션 작업 폴더에서 새 프로세스 그룹으로 띄우고 서버가 살아 있는 동안 미수확(unreaped) 자식 핸들을 보유한다. 환경 변수는 서버 프로세스의 것을 물려주지 않고 `PATH`, `HOME`, `LANG`, `TMPDIR`, `CI=1`만 넘긴다(Desk 비밀 환경 변수 0개). 띄운 직후 `current_boot_id()`, 리더 시작 시각(`lstart`), 현재 `desk_flags.post_restore_generation`(없으면 `""`)을 잡아 §51.6의 `check_*` 네 열을 원자적으로 쓴다. 캡처에 실패했을 때 자식이 이미 종료했으면(`try_wait()`가 `Ok(Some(status))`) 실패로 보지 않고 그 종료 코드를 그대로 쓰며(종료 코드 0이면 `passed`, 맨몸 `check_pgid` 미저장), 아직 살아 있으면(`Ok(None)`) 보유한 자식 핸들로 즉시 `reap_process_group_async` 정리하고 `check_pgid`를 저장하지 않은 채 `check_error`(`returned_count == 0`이면 `not_run`, `>= 1`이면 `failed`)로 닫는다. 명령은 `checks` 순서대로 하나씩 돌리고 첫 실패에서도 나머지를 계속 돌린다.
- **통과.** 모든 명령이 종료 코드 0이면 `passed`로 닫고 `check_*` 네 열을 `NULL`로 비운다. 자동 턴은 0이다.
- **실패.** 하나라도 0이 아니거나 시간 초과(보유한 자식 핸들로 `reap_process_group_async` 완료 뒤)면 `check_*` 네 열을 비운 뒤 아래를 이 순서로 본다.
  1. (코드 지문, 실패 서명)이 마지막 반환과 같으면 `failed`/`no_progress`로 닫는다.
  2. `ProviderDescriptor` 서술자상 같은 세션 이어 보내기가 불가하거나 레지스트리 등록부상 직접 API 런타임이면(프로바이더 이름 분기 금지) `failed`/`retry_unavailable`로 닫는다. 무인 실효 자율도(`origin_autonomy.min(current_effective_autonomy)`, `attended: false`, `origin_elevation_grant` 축소 적용)가 승인 질문 없이 파일을 수정할 수 없는 수준(`read_only` 또는 `supervised`; §30.5는 무인 승인 질문을 거절로 닫는다)이면 유료 자동 턴을 넣지 않고 `failed`/`retry_unavailable`(`stop_detail = 'unattended_write_unavailable'`)로 닫는다. 무인 실효 자율도보다 먼저 이 대화의 "통과할 때까지 계속 진행" 스위치를 본다. 꺼져 있으면 `failed`/`retry_unavailable`(`stop_detail = 'auto_retry_off'`)로 닫는다(§51.4.1).
  3. 반환 횟수가 이 대화의 상한(§51.4.1, 기본 3, 최대 3)에 이르렀으면 `failed`/`limit_reached`로 닫는다.
  4. 정지 사유(`estop_epoch` 불일치, `projects.kill_switch` 직접 조회, `settings.providers.disabled`, 승인 해시 불일치 포함)가 있으면 `failed`/`stopped`로 닫는다.
  5. 그 밖이면 **한 트랜잭션에서** 반환 횟수를 1 올리고, 마지막 반환을 기록하고, 자동 턴을 대기열에 넣고, 그 ID를 `auto_turn_ids_json` 끝에 붙이고, 상태를 `retry_queued`로 바꾼다. 갱신은 `WHERE id = ? AND state = 'check_running' AND returned_count = ?` 비교 후 교체로 한다. 영향 행이 0이면 아무것도 넣지 않는다. 대기 턴의 중복 방지 키는 `completion_check:<chainId>:<returned_count>`다.
- **실행 오류.** 명령을 띄우지 못하거나 작업 폴더가 사라지면 `check_*` 네 열을 비우고 `check_error`로 닫는다. 반환 횟수가 0이면 `not_run`, 1 이상이면 `failed`다.
- **자동 턴 시작(`retry_queued` → `retry_running`).** `HostMode::BootHold`(`host_boot_hold`) 중이면 연쇄와 대기 턴을 그대로 두고 기다린다(자동 턴 0, `drain_next_queued_turn` `server-rs/crates/af-desk-server/src/session_runner.rs:3006-3012`와 동일). 시작 직전에 `AFDESK_B_OFF=1`, 표지 `sessions.completion_checks != available`(`stopped_by = 'feature_disabled'`), 정지 사유(`estop_epoch` 불일치, `projects.kill_switch` 직접 조회 포함), 승인 해시, §30.2 전체(순서 1–8: 정지, 프로바이더 끄기, 제공자 계약, 구독 계정, 직접 API 경계, 모델, 보호 경로, 권한)와 사용량 한도를 다시 본다. `retry_queued → retry_running` 상태 전환(`WHERE id = ? AND state = 'retry_queued'`)과 대기 턴 소비·실행 바인딩은 **같은 쓰기 트랜잭션**으로 묶는다. 거절되면 같은 트랜잭션에서 대기 턴(`completion_check:<chainId>:<returned_count>`)을 지우고 아래 §30.2 대응표에 따라 닫는다. `resolve_unattended_automation_stop_flags`(`server-rs/crates/af-desk-server/src/policy_shadow.rs:1941`)는 비자동화 코딩 세션에서 `(false, false)`를 반환하고(`:1982-1985`) `projects.kill_switch`를 읽지 않는다. 따라서 `#2526`은 `projects.kill_switch`를 직접 읽어 `enforce_stop_with_input`의 `project_paused`로 넘긴다. `TurnProvenance`(`server-rs/crates/af-desk-server/src/policy_shadow.rs:149`)는 `{ grant, attended }`만 담고 `AutonomyLevel`을 갖지 않으며 `build_session_autonomy_input`(`:960`)은 현재 설정만 읽는다. 따라서 자동 턴은 `completion_check_chains`에 고정한 `origin_elevation_grant`를 `narrow_elevation_grant`(`server-rs/crates/af-desk-server/src/policy_shadow.rs:232`)로 좁혀 `TurnProvenance`(`attended: false`)에 넣고, 실효 자율도는 `origin_autonomy.min(current_effective_autonomy)`(`AutonomyLevel::rank`, `server-rs/crates/af-policy/src/lib.rs:157-159`)로 상한을 건다. 손상되거나 알 수 없는 저장 값은 각각 `absent`와 `read_only`로 fail-closed 처리한다. 재확인 시점에 무인 실효 자율도가 `read_only`·`supervised`로 내려갔으면 대기 턴을 지우고 `failed`/`retry_unavailable`(`stop_detail = 'unattended_write_unavailable'`)로 닫는다. 그 사이에 이 대화의 스위치가 꺼졌어도 같은 방법으로 닫는다(`stop_detail = 'auto_retry_off'`). 구독 계정 자동 전환이나 모델 대체는 하지 않는다(§26.7, §30.4).
- **§30.2 거부 코드 대응표 (대기 vs 종료).** `check_start`(순서 1–2)와 `auto_start`(순서 1–8)에서 거부되면 아래대로 처리한다.

  | §30.2 순서 | 거부 코드 | 처리 | `stopped_by` | `stop_detail` |
  |---|---|---|---|---|
  | 1 | `host_boot_hold` | **대기** (`check_pending`·`retry_queued` 유지, 해제 뒤 전체 재확인) | 유지(`NULL`) | 유지(`NULL`) |
  | 1 | `estop_active` | 종료 | `estop` | `estop_active` |
  | 1 | `project_paused` | 종료 | `project_paused` | `project_paused` |
  | 1 | `scope_paused` | 종료 | `policy_denied` | `scope_paused` |
  | 2 | `provider_disabled` | 종료 | `provider_disabled` | `provider_disabled` |
  | 2a | `credential_forwarding_forbidden`, `completion_spoofing_forbidden`, `permission_escalation_denied`, `provider_contract_unsupported` | 종료 | `policy_denied` | 해당 거부 코드 |
  | 2b | `account_multi_login_unsupported`, `account_selection_required`, `account_identity_unverified`, `account_login_required`, `account_concurrent_unsupported` | 종료 | `policy_denied` | 해당 거부 코드 |
  | 3 | `capability_unavailable`, `direct_api_host_not_allowed` | 종료 | `policy_denied` | 해당 거부 코드 |
  | 4 | `direct_api_owner_only_required` | 종료 | `policy_denied` | `direct_api_owner_only_required` |
  | 5 | `binding_changed`, `binding_selection_conflict` | 종료 | `policy_denied` | 해당 거부 코드 |
  | 6 | `direct_model_required`, `model_not_allowed`, `account_unavailable` | 종료 | `policy_denied` | 해당 거부 코드 |
  | 7 | `protected_path` | 종료 | `policy_denied` | `protected_path` |
  | 8 | 권한 축소(무인 편집 불가: `read_only`·`supervised`) | 종료(`retry_unavailable`) | `NULL` | `unattended_write_unavailable` |
  | 기타 | 알 수 없거나 향후 추가된 §30.2 거부 코드 | 종료 | `policy_denied` | 해당 거부 코드 |

- **자동 턴 종료(`retry_running` →).** 정지 사유(`estop_epoch` 불일치, `projects.kill_switch` 직접 조회 포함)가 있으면 `failed`/`stopped`로 닫는다. 자동 턴이 정상 종료하지 않았으면(`turns.status`가 `completed`가 아님) 파일이 바뀌었어도 다시 검사하지 않고 자동 턴도 더 넣지 않으며 `failed`/`interrupted`로 닫는다. 코드 지문이 그대로면 검사 없이 `failed`/`no_progress`로 닫는다. 그 밖이면 `check_pending`이다.
- **멈춤(정지 사유).** 아래 사건 중 SQLite 쓰기 트랜잭션에서 기록하는 사건(`user_message`, `cancel`, `estop`, `project_paused`)은 처리 경로가 **같은 쓰기 트랜잭션에서** 열린 연쇄의 `stopped_by`를 기록한다. `settings.json`·계정·런타임 상태 변화(`provider_disabled`, `approval_changed`, `policy_denied`, `usage_limit`, `feature_disabled`)는 같은 SQLite 트랜잭션에 묶이지 않으므로 시작 지점 재확인과 부팅 정리로 반드시 막는다. `retry_queued` 상태면 대기 턴을 같은 트랜잭션에서 지운다. 기록은 지우지 않는다. 해제(비상 정지 해제, 일시 정지 해제, 다시 승인, 기능 재활성)는 이미 멈춘 연쇄를 다시 열지 않는다.

  | 사건 | 기록하는 경로 | `stopped_by` | 돌던 것 |
  |---|---|---|---|
  | 사용자 메시지 | 메시지 접수 | `user_message` | 검사는 끊는다. 자동 턴은 끝까지 두고 다음에 사용자 턴이 돈다 |
  | 취소 | 세션 취소 | `cancel` | 검사와 자동 턴을 끊는다 |
  | 비상 정지 | `desk_flags.estop` 켜기 (`set_estop_with_expired_approvals`, `server-rs/crates/af-desk-db-bots/src/write_bots.rs:2898`) | `estop` | 검사와 자동 턴을 끊는다(§30.3) |
  | 프로젝트 일시 정지 | `projects.kill_switch` 켜기 두 경로 모두: `set_project_kill_switch`(`server-rs/crates/af-desk-db-delivery/src/factory.rs:1168`, `POST /api/projects/:projectId/kill-switch` `server-rs/crates/af-desk-server/src/factory/mod.rs:255`·`:568`) 및 `update_project`(`server-rs/crates/af-desk-db/src/write.rs:468-473`, `PATCH /api/projects/:id` `server-rs/crates/af-desk-server/src/routes_batch2/projects_settings.rs:347`) | `project_paused` | 검사를 끊는다 |
  | 프로바이더 끄기 | `settings.providers.disabled` 저장 및 시작 직전 재확인 | `provider_disabled` | 검사를 끊는다 |
  | 사용량 한도 | 자동 턴 시작 직전 판정에서만 관측(사건 시점 미기록) | `usage_limit` | 해당 없음(대기 턴 삭제) |
  | §30.2 정책 거부 | 시작 직전 판정에서만 관측(사건 시점 미기록) | `policy_denied` | 해당 없음(대기 턴 삭제, `stop_detail` 기록) |
  | 승인 철회, 명령 변경, 프로젝트에서 끄기 | 승인 저장·철회, 시작 직전의 해시 비교(열린 연쇄는 모두 `approval_changed`; `approval_required`는 연쇄 생성 전 `user_turn_end` 전용) | `approval_changed` | 검사를 끊는다 |
  | 기능 비활성(`AFDESK_B_OFF=1`, 표지 `disabled`) | 부팅 정리 및 다음 시작 지점(`check_pending`·`retry_queued`)에서 관측 | `feature_disabled` | 부팅 시 열린 연쇄 전체를 닫고 대기 턴을 지운다(검사는 규칙 B·C 적용) |

  비상 정지는 연쇄에 시작 시점의 `estop_epoch`(`get_estop_state`, `server-rs/crates/af-desk-db-bots/src/write_bots.rs:2881`)도 함께 고정한다. 시작 지점에서 지금 값과 다르면 `estop`으로 본다(비상 정지 해제 뒤에도 `estop_epoch` 차이는 남는다). 살아 있는 서버의 중단은 아래 규칙 A로 보유한 자식 핸들을 정리한 뒤에만 `reported`로 닫는다. 끊은 검사의 늦은 종료 결과는 버린다(상태 비교 후 교체로 막는다). **`retry_running` 상태의 연쇄는 `cancel`과 `estop`을 제외하고 즉시 닫지 않으며, 자동 턴이 끝날 때(자동 턴 종료 규칙) `reported`로 닫는다.** 그 밖의 열린 상태(`check_pending`, `check_running`, `retry_queued`)는 바로 `reported`로 닫는다. 반환 횟수가 0이면 `not_run`, 1 이상이면 `failed`다.
- **검사 프로세스 그룹 정리 규칙 (A·B·C).** macOS 실측에서 `sh -c "sleep 5"` 리더의 실행 이름(`comm`)이 `exec` 뒤 `sh` → `sleep`으로 바뀌며 시스템 셸 환경 변수도 `ps`로 읽을 수 없었다. 따라서 실행 이름(`comm`)과 환경 표식(`AFDESK_CHECK_OWNER`)은 신원 기준으로 쓰지 않는다.
  - **규칙 A (살아 있는 서버, 재시작 없음).** 검사를 띄운 서버가 살아 있는 동안 미수확(unreaped) `Child` 핸들을 보유하므로 OS가 PID/PGID를 재사용할 수 없다. 취소, 사용자 메시지, 비상 정지, 프로젝트 일시 정지, 프로바이더 끄기, 승인 변경, 명령 시간 초과는 모두 보유한 핸들과 기존 `reap_process_group_async`(`server-rs/crates/af-desk-server/src/providers/drivers.rs:2517`, `SIGTERM` → 유예 → `SIGKILL`)로 즉시 정리한다. 규칙 B의 신원 검사는 적용하지 않는다. 서버를 정상으로 끌 때도 보유한 핸들로 돌던 검사를 정리한다. 이때 행은 `check_running`과 `check_*` 네 열을 그대로 두고, 다음 기동이 재시작 규칙으로 다시 검사한다. 런타임 기능 비활성(`AFDESK_B_OFF=1`·표지 `disabled`)은 실행 중 검사를 끊지 않고 부팅 정리 또는 다음 시작 지점(`check_pending`·`retry_queued`)에서 관측해 닫는다(§51.8).
  - **규칙 B (재시작 뒤 저장된 `check_pgid`만 해당).** 서버 재시작 뒤 저장된 `check_pgid`에 `SIGTERM`/`SIGKILL`을 보내려면 아래 세 조건(및 `check_*` 4열 `NOT NULL`·`is_safe_child_pgid(check_pgid)`)이 **모두** 맞아야 한다.
    1. `check_boot_id`가 현재 OS 부팅 ID와 같다(Linux: `/proc/sys/kernel/random/boot_id`, macOS: 시계 변경에 영향받지 않는 `sysctl -n kern.bootsessionuuid`; 기존 `af-qa-node` `current_boot_id()` `server-rs/crates/af-qa-node/src/executor.rs:904`는 macOS에서 `kern.boottime`을 쓰므로 `#2526` 공용 모듈에서는 `kern.bootsessionuuid`를 쓴다).
    2. `check_restore_generation`이 현재 `COALESCE(desk_flags.post_restore_generation, '')`(`server-rs/crates/af-desk-server/src/host_adopt.rs:2530`)와 같다.
    3. 살아 있는 리더의 `lstart`가 `check_leader_lstart`와 같다. 캡처와 비교는 시간대·로케일 변화에 흔들리지 않도록 **`TZ=UTC`와 `LC_ALL=C`를 모두 고정**(`TZ=UTC LC_ALL=C ps -p <pgid> -o lstart=`, 참고: `server-rs/crates/af-qa-node/src/executor.rs:959`는 `LC_ALL=C`만 설정)해 수행한다.
    `SIGTERM` 유예 뒤 `SIGKILL` 직전에도 1–3을 다시 확인한다(`af-desk-server/Cargo.toml`은 `af-qa-node`에 의존하지 않으므로 `#2526`이 위 부팅 ID·`lstart` 조회·재검증을 공용 모듈로 분리·재사용한다).
  - **규칙 C (재시작 뒤 불일치·확인 불가).**
    - **다른 부팅, 복원본, 또는 `lstart`가 읽히는데 다른 경우(PID 재사용):** 신호 0건으로 `check_*` 네 열과 `check_unverified_since`를 `NULL`로 비우고 다음 상태로 넘긴다. 오프라인 백업 복원(`sanitize_and_verify_restored_desk_db`, `server-rs/crates/af-desk-server/src/host_adopt.rs:1755`)도 `post_restore_generation`을 새 UUID로 바꾸고(`:2530`) `estop_epoch`를 1 올리며(`:2507`), `check_*` 네 열과 `check_unverified_since`를 모두 `NULL`로 비운다.
    - **같은 부팅·같은 복원 세대인데 그룹이 살아 있고 신원을 증명할 수 없는 경우(리더 종료·자식 잔존 또는 `lstart` 읽기 실패):** 신호 0건으로 **`check_*` 네 열을 유지**하고, 최초 관측 시각을 **`check_unverified_since`**(ISO-8601 UTC, 재시작해도 덮어쓰지 않음)에 기록한 뒤 행을 **`check_pending`으로 되돌린다**. 해당 그룹이 사라질 때까지 그 프로젝트에서 새 검사를 시작하지 않는다(결과 항목 `stopDetail: "check_group_unverified"`로 사용자에게 이유를 표시한다). 고정 기한(`check_unverified_since + CHECK_MAX_TIMEOUT_SEC`, `CHECK_MAX_TIMEOUT_SEC` = 3,600초, `server-rs/crates/af-desk-db-base/src/project_config.rs:13`)은 **그 프로젝트 차단에 묶여 대기 중인 모든 연쇄**에 동일하게 적용한다. 기한이 지나면 대기 연쇄마다 `interrupted`(`returned_count == 0`이면 `not_run`, `>= 1`이면 `failed`, `stop_detail = 'check_group_unverified'`)로 닫되 **그룹이 사라질 때까지 차단 행의 `check_*` 네 열, `check_unverified_since`, 프로젝트 차단은 유지**한다. 그룹 종료가 확인되면 네 열과 `check_unverified_since`를 `NULL`로 비우고 차단을 푼다(이후 재부팅·복원이 일어나도 규칙 C에 따라 해제된다).
- **재시작과 부팅 복구.** 기존 `drain_next_queued_turn`(`server-rs/crates/af-desk-server/src/session_runner.rs:2999`)에는 부팅 호출자가 없으므로 `#2526`의 완료 검사 모듈이 기동 복구 패스를 직접 실행한다(`HostMode::Normal` 진입 뒤). 완료 검사가 대기열에 넣은 턴(`completion_check:<chainId>:<returned_count>`)은 범용 대기 턴 소비자(`next_queued_session_turn_with_attachments` `server-rs/crates/af-desk-db/src/write_sessions.rs:3885`·`server-rs/crates/af-desk-server/src/session_runner.rs:8423`, `drain_next_queued_turn` `server-rs/crates/af-desk-server/src/session_runner.rs:3026`, `POST /api/sessions/:id/resume` `server-rs/crates/af-desk-server/src/routes_batch3/sessions_inbox_orch.rs:3316`·`:3359`·`:3423`, `change_queued_owner_turn` `server-rs/crates/af-desk-db/src/write_sessions.rs:1218`)에서 **차단(fence)** 해, 오직 이 절의 `retry_queued → retry_running` 관문만 소비할 수 있게 한다.
  - **`AFDESK_B_OFF=1` 또는 표지 `disabled`로 뜬 경우:** 열린 연쇄 전체(`check_pending`, `check_running`, `retry_queued`, `retry_running`)를 즉시 `stopped_by = 'feature_disabled'`(`returned_count == 0`이면 `not_run`, `>= 1`이면 `failed`)로 닫고, 대기 턴(`completion_check:<chainId>:<returned_count>`)을 같은 트랜잭션에서 지우며, `check_running`은 위 규칙 B·C를 적용한다(신원 증명 불가 그룹이면 `check_*` 4열·`check_unverified_since`와 프로젝트 차단은 그룹 종료 시까지 유지). 나중에 `AFDESK_B_OFF=1`을 제거하거나 표지를 다시 열어도 이미 닫힌 연쇄는 절대 재개하지 않는다.
  - **켜진 상태로 뜬 경우:** 열린 연쇄를 상태별로 처리한다.

  | 저장된 상태 | 처리 |
  |---|---|
  | `check_pending` | 그대로 두고 다음 시작 지점에서 `AFDESK_B_OFF=1`·표지·`host_boot_hold`(대기)·미확인 생존 그룹 차단·정지·`projects.kill_switch`·`estop_epoch`·승인 해시(불일치 시 `approval_changed`)를 다시 본다 |
  | `check_running` (`check_*` 4열 모두 `NULL`) | `spawn()`과 신원 기록 사이 사망 또는 빠른 종료 미저장 경우다. 신호 0건으로 `check_pending`으로 되돌린다(잔여 창 위험은 §51.9) |
  | `check_running` (`check_*` 4열 모두 `NOT NULL`) | 규칙 B(3조건 모두 일치)면 프로세스 그룹을 정리하고 4열을 비운 뒤 `check_pending`으로 되돌린다. 규칙 C 중 다른 부팅·복원·다른 `lstart`면 신호 0건으로 4열을 비운 뒤 `check_pending`으로 되돌린다. 같은 부팅·복원 세대에서 신원 증명 불가 생존 그룹이면 신호 0건으로 4열을 유지하고 `check_unverified_since`(최초 1회 고정)를 기록한 뒤 `check_pending`으로 되돌리며, 그룹 종료까지 프로젝트 새 검사를 막는다(기한 만료 시 차단 중인 모든 대기 연쇄를 `interrupted`, `stop_detail = 'check_group_unverified'`로 닫되 4열과 차단 유지) |
  | `retry_queued` | 대기 턴을 다시 넣지 않는다. 기동 복구 패스가 같은 `retry_queued → retry_running` 관문(§30.2·`usage_limit`·`AFDESK_B_OFF=1`·표지·`host_boot_hold` 대기)을 거쳐 `is_queued_recovery: true`로 직접 깨운다. 상태 전환과 대기 턴 소비는 한 쓰기 트랜잭션이다. 대기 턴 행이 이미 없으면 `failed`/`interrupted`(`stop_detail = 'queued_turn_missing'`)로 닫는다 |
  | `retry_running` | `failed`/`interrupted`로 닫는다 |

  반환 횟수, 마지막 반환, 승인 해시, `origin_elevation_grant`, `origin_autonomy`, `estop_epoch`, `auto_turn_ids_json`은 표에서 읽는다(유효 조건: §51.6). 메모리에서 다시 세지 않는다.
- **동시 실행.** 프로젝트마다 검사 하나만 돈다(미확인 생존 그룹 차단 포함). 기다리는 연쇄는 `check_pending`이다. 다른 세션의 자동 턴은 막지 않는다.

모델은 `design/model/src/bin/completion_check_model.rs`다. 757,521상태와 1,730,880전이에서 반례 0, 순환 0, 도달 가능성 29/29이다. 변이 38개(상한, 재시작 횟수 유지, 메시지·취소·비상 정지·`estop_epoch` 고정·`estop` 재확인·일시 정지·일시 정지 재확인·프로바이더 끄기 재확인·사용량 한도 재확인·§30.2 정책 재확인·승인 변경 무시, 복구 중복 턴, 조기 중단 생략, 결과 누락, 늦은 결과 이중 보고, 승인 생략, 읽기 전용·무변경·통과 뒤 실행, `AFDESK_B_OFF` 무시, `AFDESK_B_OFF=1` 부팅 시 미종결, 기능 비활성 시 대기 턴 미삭제, 현재 권한 사용, 프로젝트 잠금 생략, 기동 때 정리 생략, 이어 보내기 불가 무시, 무인 쓰기 불가 재시도, `host_boot_hold` 대기 무시, 살아 있는 자식 미종료 중단, 맨몸 `pgid` 신호, 부팅 ID 무시, 리더 시작 시각 무시, 복원 행 신호, 신원 미확인 그룹 신호, 신원 미확인 그룹 옆 새 검사 시작)가 모두 반례를 낸다(`design/model/completion_check_output.txt`).

**모델 대응과 병합 항목(상세 표: `ADR-0038` §5).** 모델의 `Phase::AutoTurn`은 이 절의 `retry_running`이다. 규칙 A는 `recorded_stop_event`의 `CheckRunning` 분기와 `MutLiveCutLeavesChild`(`A2_live_cut_kills_child`), 규칙 B·C는 `RESTART_CASES`(`SameBootMatch`, `DifferentBoot`, `RestoredCopy`, `SameBootWrongLstart`, `SameBootUnprovable`)와 `MutSignalBarePgid`·`MutIgnoreBootId`·`MutIgnoreLeaderLstart`·`MutSignalRestoredRow`·`MutSignalUnprovable`(`G1_no_signal_to_unowned_process`)·`MutCheckBesideUnprovable`(`C1_one_check_per_project`)로 검증한다. `Stop::UsageLimit`은 사건 시점에 `impl_stop`에 기록하지 않는 별도 사건(`EV_USAGE_LIMIT`)이며 `check_finish`가 `RetryQueued`를 만든 뒤 `auto_start` 재확인이 유일한 방어선이다. `Stop::ProviderDisabled`와 `Stop::ApprovalChanged`는 `CheckPending`·`CheckRunning`·`RetryQueued`·`AutoTurn`에서 발생하고(실제 `settings.json` 비동기 변경), `Stop::PolicyDenied`(§30.2 순서 2a–7 거부 코드 병합), 미기록 `Stop::ProjectPaused`(`EV_PAUSE_UNREC`), `RestoredCopy`의 `estop_epoch` 상승 역시 `impl_stop` 없이 시작 지점 재확인만으로 방어한다. `Stop::FeatureDisabled`는 런타임 및 부팅 시 `AFDESK_B_OFF=1`·표지 비활성을 모델링하며, 부팅 시 닫힌 연쇄는 이후 스위치를 내려도(`EV_B_OFF_CLEAR`) 재개되지 않는다. `boot_hold`는 `check_start`·`auto_start` 대기(`H1_wait_during_boot_hold`)로 모델링한다. `remote_host` 즉시 종료와 시작 시 코드 지문 실패는 별도 모델 분기가 없다.

### 51.4 켜기와 명령 승인 (웹 프로젝트 설정)

§28에 따라 인증(`401`)과 boot-hold(`409 host_boot_hold`) 뒤, 라우트 핸들러 앞에서 `GET`/`PUT`에 기능 표지 게이트(`sessions.completion_checks`가 `available`이 아니면 `503 capability_unavailable`, `reason: "disabled"`)를 적용한다. `DELETE /api/projects/:projectId/completion-checks`는 표지가 `disabled`인 동안에도 소유자가 기존 승인을 철회할 수 있도록 기능 표지 게이트 예외다(인증 `401`, boot-hold `409`, 소유자 `403`은 그대로 적용한다). 세 경로 모두 핸들러에서 인증된 소유자 주체(`is_owner_approval_actor`, `server-rs/crates/af-desk-server/src/oncall_repro.rs:381`)만 허용한다. `mobile:*`는 `403 owner_required`다.

- **`GET /api/projects/:projectId/completion-checks`.** 지금 설정 파일의 명령과 승인 상태를 돌려준다. 명령을 실행하지 않는다. 응답에 `Cache-Control: no-store`를 붙인다.

```json
{
  "schema": 1,
  "projectId": "proj-1",
  "enabled": false,
  "approval": {
    "state": "not_approved",
    "approvedHash": null,
    "approvedAt": null
  },
  "current": {
    "source": ".codeden/project.json",
    "hash": "3f1c…64자리",
    "checks": [
      { "index": 0, "command": "pnpm test", "timeoutSec": 600 }
    ]
  },
  "unavailableReason": null,
  "maxReturns": 3,
  "duplicateHookNotice": true
}
```

- `approval.state`: `"not_approved"` | `"approved"` | `"changed"`. `changed`는 승인 해시가 있으나 지금 해시와 다른 경우다.
- `current`: 설정 파일이 없거나 검증에 실패하면 `null`이다.
- `unavailableReason`: `null` | `"no_checks"` | `"config_invalid"` | `"remote_host"`. 클라이언트는 모르는 값을 사용 불가로 본다. 원격 호스트 프로젝트는 끄기(`enabled: false`)를 항상 허용하고, 켜져 있더라도 첫 버전에서는 실행하지 않고 §51.3에 따라 `not_run`/`remote_host`로 닫는다.
- **명령 해시.** `[source, [[command, effectiveTimeoutSec], …]]`를 UTF-8 JSON으로 직렬화한 SHA-256 소문자 64자리다. `effectiveTimeoutSec`는 생략 시 600이다. 설정 파일 위치가 바뀌어도 해시가 바뀐다.
- **`PUT /api/projects/:projectId/completion-checks`.** 본문은 `{ "enabled": true, "approvedHash": "<GET에서 받은 hash>" }`이다. 모르는 필드는 거절한다. 서버는 저장 직전에 해시를 다시 계산해 비교한다. 표지가 `available`일 때 `{ "enabled": false }`는 승인 해시를 지우고 끈다. 성공 응답은 `200`이고 본문은 `GET`과 같다. 끄거나 해시가 바뀌면 열린 연쇄에 `approval_changed`를 기록한다.
- **`DELETE /api/projects/:projectId/completion-checks`.** 기능 표지 `sessions.completion_checks`가 `disabled`인 상태에서도 허용하는 승인 철회 경로다. `settings.json`의 `projects.<projectId>.completionChecks`에서 `enabled: false`, `approvedHash: null`, `approvedAt: null`로 바꾸고 열린 연쇄에 `approval_changed`를 기록한다(대기 턴이 있으면 같은 트랜잭션에서 지운다). 응답은 `200`이고 `{ "schema": 1, "projectId": "<id>", "enabled": false, "approval": { "state": "not_approved", "approvedHash": null, "approvedAt": null } }`다.
- **저장 위치.** `settings.json`의 `projects.<projectId>.completionChecks = { enabled, approvedHash, approvedAt }`이다. 이 키는 위 `PUT`·`DELETE`만 쓴다. `PATCH /api/settings`로 이 키를 보내면(부모 객체 `projects`를 통한 우회 포함) `400 invalid_settings_patch`다(`#2526`이 `validate_project_override_entry`, `server-rs/crates/af-desk-db-base/src/settings.rs:1651`에 거절을 추가한다). 키가 없으면 꺼짐이다.

| HTTP | `error.code` | 조건 |
|---:|---|---|
| 400 | `invalid_completion_checks` | 잘못된 JSON, 모르는 필드, 잘못된 타입, `enabled: true`인데 `approvedHash` 없음 |
| 401 | 기존 인증 오류 | 인증되지 않은 호출 |
| 403 | `owner_required` | 소유자가 아님 |
| 404 | `project_not_found` | 프로젝트 없음 |
| 409 | `completion_checks_changed` | `approvedHash`가 지금 해시와 다름 |
| 409 | `completion_checks_empty` | `checks`가 비어 있음 |
| 409 | `project_config_invalid` | 설정 파일 검증 실패 |
| 503 | `capability_unavailable` | 표지가 `available`이 아님(`capability: "sessions.completion_checks"`, `reason: "disabled"`) |

#### 51.4.1 대화마다 자동 턴 끄기와 줄이기

> 2026-12-23 소유자가 이 스위치를 실제로 동작하게 하기로 정했다. 횟수 상한 3과 권한 상한은 그대로다.

- **뜻.** 화면의 "통과할 때까지 계속 진행" 스위치다. 이 대화에서 실패를 에이전트에게 돌려줄지와 몇 번까지 돌려줄지를 고른다. 검사 자체는 끄지 않는다. 스위치가 꺼져 있으면 검사하고 결과만 남긴다.
- **입력.** `POST /api/sessions`와 `PATCH /api/sessions/:id`의 선택 필드 두 개다. `untilChecksPass`는 `true` 또는 `false`다. `checkRounds`는 1–10의 정수다. 서버는 3보다 큰 값을 3으로 낮춰 저장한다. 없거나 `null`이면 지금 값을 그대로 둔다. 그 밖의 값은 `400 invalid_session_checks`이고 아무것도 저장하지 않는다.
- **기본값.** 고른 적이 없는 대화는 켜짐, 상한 3이다. 따라서 이 필드를 모르는 앱의 동작은 바뀌지 않는다. 끄려는 앱은 `untilChecksPass: false`를 보낸다. 웹이 꺼진 스위치를 이렇게 보내기 전에는 `sessions.completion_checks`를 `available`로 바꾸지 않는다. 읽을 수 없는 저장 값은 꺼짐, 상한 1로 본다. 같은 프로젝트의 대화에서 갈라진 대화는 만들 때 한 번 원래 대화의 값을 받고, 그 뒤에는 서로 영향을 주지 않는다.
- **권한.** 그 대화를 `PATCH`할 수 있는 주체가 바꾼다. 스위치는 프로젝트 켜기와 명령 승인을 대신하지 않는다. 이 둘은 §51.4의 소유자 전용 경로로만 바꾼다. 스위치를 켜도 §51.3의 승인 해시, 정지, 프로바이더, 무인 실효 자율도, 사용량 확인은 그대로 적용한다.
- **적용 시점.** 실패를 돌려주기 직전과 자동 턴을 시작하기 직전에 저장된 값을 읽는다. 이미 시작한 자동 턴은 끊지 않는다. 그 턴 뒤의 검사 결과부터 새 값을 쓴다.
- **응답.** 세션 응답의 `checks`는 `{ "commands": [{ "command": "pnpm test", "timeoutSec": 600 }], "untilPass": true, "maxRounds": 3 }`이다. `commands`는 소유자가 승인한 명령을 보여 주는 사본이고 비밀은 가린다. 서버는 이 사본을 실행하지 않는다. 표지가 닫혀 있거나, 프로젝트에서 꺼졌거나, 승인 해시가 지금 명령과 다르면 `checks`는 `null`이다. 이때도 고른 값은 남아 있다가 다시 승인하면 함께 나온다. 이 사본은 대화를 만들거나 갈라내거나 고칠 때, 보관하거나 보관을 풀 때, 승인을 저장하거나 철회할 때, 턴이 정상으로 끝났을 때, 자동 턴이 끝났을 때, 서버가 뜰 때 다시 맞춘다. 바뀌면 `session.updated` 이벤트를 보낸다.
- **대상.** §51.1의 대상이 아닌 대화는 두 필드를 저장하지 않는다.

### 51.5 결과 항목

결과는 세션 기록의 항목 하나로 보낸다. 기존 세션 스트림과 스냅숏으로 네 앱에 간다. 상태가 바뀔 때마다 같은 `chainId`의 항목을 새 값으로 보낸다. 읽기는 세션을 볼 수 있는 모든 주체에게 허용한다.

```json
{
  "kind": "completion_check",
  "chainId": "cc_01J…",
  "sessionId": "s-1",
  "projectId": "proj-1",
  "originTurnId": "t-1",
  "state": "reported",
  "status": "failed",
  "reason": "limit_reached",
  "stoppedBy": null,
  "stopDetail": null,
  "behaviorCheck": "unconfirmed",
  "returnedCount": 3,
  "maxReturns": 3,
  "commandsHash": "3f1c…64자리",
  "failures": [
    { "index": 0, "command": "pnpm test", "exitCode": 1, "timedOut": false, "logTailBytes": 8192 }
  ],
  "autoTurnIds": ["t-2", "t-3", "t-4"],
  "updatedAt": "2026-12-22T04:00:00Z"
}
```

- `state`: `"check_pending"` | `"check_running"` | `"retry_queued"` | `"retry_running"` | `"reported"`.
- `status`: `state`가 `reported`일 때만 `"passed"` | `"failed"` | `"not_run"`, 그 밖에는 `null`. 화면 문구는 차례로 "검사 명령 통과", "검사 실패", "실행하지 못함"이다. 이 값은 명령의 종료 코드만 말한다.
- `behaviorCheck`: `state`가 `reported`일 때만 `"confirmed"` | `"unconfirmed"`, 그 밖에는 `null`. 화면 문구는 차례로 "동작 확인", "동작 확인 안 됨"이다. 기준은 §51.5.1이다.
- `reason`: `null`(통과) | `"limit_reached"` | `"no_progress"` | `"retry_unavailable"` | `"stopped"` | `"interrupted"` | `"approval_required"` | `"remote_host"` | `"check_error"`.
- `stoppedBy`: `reason`이 `"stopped"`일 때만 §51.3 표의 값(`"user_message"` | `"cancel"` | `"estop"` | `"project_paused"` | `"provider_disabled"` | `"usage_limit"` | `"policy_denied"` | `"approval_changed"` | `"feature_disabled"`), 그 밖에는 `null`.
- `stopDetail`: `reason`이 `"stopped"`, `"retry_unavailable"`, `"interrupted"`일 때의 세부 사유(예: `"model_not_allowed"`, `"protected_path"`, `"unattended_write_unavailable"`, `"auto_retry_off"`, `"queued_turn_missing"`, `"check_group_unverified"`), 또는 열려 있는 연쇄가 §51.3 규칙 C로 미확인 생존 그룹 때문에 대기 중일 때 `"check_group_unverified"`, 그 밖에는 `null`.
- `maxReturns`: 이 대화의 상한이다(1–3, §51.4.1). 진행 중에 상한을 낮춰 이미 돌려준 횟수보다 작아지면 `returnedCount`와 같은 값을 보낸다.
- `autoTurnIds`: 이 연쇄의 자동 턴이다(`completion_check_chains.auto_turn_ids_json`에 저장). 자동 턴의 사용량은 기존 `usage_ledger` 표에 새 열을 더하지 않고 기존 `turn_kind` 열(`server-rs/crates/af-desk-db/migrations/20261204090000_usage_cache_metrics/migration.sql:1`, `server-rs/crates/af-desk-db-usage/src/write_usage.rs:110`·`:620-621`·`:656`·`:676`·`:704`; `server-rs/crates/af-desk-db/src/read.rs:2462`)에 `"completion_check"`를 기록해 따로 합산한다(`usage_ledger`에는 `origin` 열이 없고, 현재 `server-rs/crates/af-desk-server/src/session_runner.rs:6639`는 `turn_kind: None`을 넘긴다). 이 값은 비용 분리 표시 전용이며 `usage_ledger.initiator_kind`(§26.7)나 `effective_policy` 판정 입력을 바꾸지 않는다.
- **정확하지 않은 합계 (`#4988`).** `GET /api/usage/sessions/:sessionId`의 응답에 `usageComplete`를 더한다. 조회 기간 안에 `provisional = 1`인 행이 하나라도 있으면 `false`, 없으면 `true`다. 필드가 없는 서버는 `true`로 읽는다. 웹은 `false`일 때 총 토큰에 `약`을 붙이고 까닭을 한 줄 보인다.
- **자동 턴 사용량 조회.** `GET /api/usage/sessions/:sessionId`의 응답에 선택 필드 `completionChecks`를 더한다. 이 대화에서 시작한 자동 턴이 없으면 필드가 없다. 조회 기간(`from`, `to`)을 그대로 따른다. `totals`의 모양은 응답의 최상위 `totals`와 같고, 최상위 합계는 지금처럼 자동 턴도 포함한다.

```json
{ "completionChecks": { "turns": 2, "unknownTurns": 1, "usageStatus": "partial", "totals": { "turns": 1, "inputTokens": 10 } } }
```

  `turns`는 시작한 자동 턴 수, `unknownTurns`는 그중 사용량을 모르는 턴 수다. `usageStatus`는 `"observed"`(모두 앎) | `"partial"`(일부만 앎) | `"unknown"`(모두 모름)이다. `"unknown"`이면 `totals`는 `null`이다. 0으로 보내지 않는다. `"partial"`이면 `totals`는 아는 턴만의 합계다. 화면은 모르는 값을 "모름"으로 쓴다. 기존 필드는 바뀌지 않는다.
- 클라이언트는 모르는 `state`·`status`·`reason`·`stoppedBy`를 "실행하지 못함"으로 표시한다. `state`가 `reported`인데 `behaviorCheck`가 없거나 모르는 값이면 "동작 확인 안 됨"으로 표시한다. 이 항목은 `run.done`, `af` 원장, 세션의 완료 상태를 바꾸지 않는다.

#### 51.5.1 검사 명령 통과와 동작 확인의 구분

- **근거.** 사람이 남긴 직접 확인 결과(§59, `session_human_check_results`)만 동작 확인의 근거다. 종료 코드, 에이전트의 답, 에이전트가 적은 할 일 근거, 로그, 확인 목록이 만들어진 사실은 근거가 아니다.
- **같은 코드.** 모든 명령을 끝까지 돌렸고 검사 앞뒤의 코드 지문이 같을 때만 서버가 검사한 코드의 트리 값(§59의 `codeState`와 같은 계산)을 `last_result_json.codeState`에 적는다. 직접 확인 결과의 `codeState`가 이 값과 같을 때만 근거로 쓴다. 명령을 끝까지 돌리기 전에 취소, 승인 바뀜, 실행 오류로 멈춘 검사에는 적지 않는다. 값이 없으면 `unconfirmed`다.
- **`confirmed`.** 아래 셋을 모두 만족할 때다.
  1. 서버가 아는 한 그 카드가 검사한 코드가 지금 코드다.
  2. 같은 대화의 가장 새 확인 목록에서 모든 항목의 가장 새 결과가 `matches`다. 이 `codeState`에 남긴 결과만 본다. 옛 목록이 모두 `matches`여도 근거가 아니다.
  3. 이 `codeState`에 남긴 항목별 가장 새 결과 가운데 `differs`가 없다. 옛 목록의 항목도 본다. `codeState`가 없는 `differs`도 막는다. 단, 가장 새 목록을 만들기 전에 남긴 것은 빼고 본다.
- **`unconfirmed`.** 그 밖의 모든 경우다. 일부만 확인함, 건너뜀, 다름, 다른 코드에서 확인함, 확인하지 않음이 여기에 든다.
- **지금 코드만.** 아래 때에 지금 코드인지 다시 본다. 지금 코드가 아니면 `last_result_json.codeOutdated`를 `true`로 적고 `unconfirmed`로 내린다.
  - 턴이 끝날 때: 검사를 돌렸는지, 프로젝트에서 켜져 있는지, 턴이 정상으로 끝났는지와 관계없이 본다. 검사한 `codeFingerprint`와 지금 코드 지문을 비교한다. 다르거나 읽지 못하면 내린다. 트리 값은 새로 계산하지 않는다. 지문에는 커밋이 들어가므로 커밋만 해도 내려간다. 지금 코드로 남은 카드가 없는 대화에서는 지문도 계산하지 않는다.
  - 새 검사 결과를 쓸 때: 새 결과의 `codeState`와 비교한다.
  - 직접 확인 결과를 저장할 때: 서버가 그때 읽은 트리 값과 비교한다. 앱이 보낸 `codeState`가 지금 값과 다르면 `confirmed`가 되지 않는다. 지금 값을 읽지 못해도 같다.
  - 뒤의 두 경우에 `codeState`가 다시 같아지면 `codeOutdated`를 지운다.
- **한계.** 사람이 편집기로 고치거나 턴 밖에서 되돌린 변경은 다음 턴이 끝나거나, 새 검사 결과가 나오거나, 결과를 저장하기 전에는 알 수 없다. 턴 중에 서버가 죽은 때도 같다. 같은 작업 폴더를 쓰는 다른 대화의 턴이 코드를 바꾼 때도 같다. 그동안 옛 `confirmed`가 남을 수 있다. 턴 밖에서 커밋한 뒤 다시 확인하면 `confirmed`가 되지만, 카드의 지문은 커밋 전 값이라 다음 턴이 끝날 때 다시 내려간다. 화면을 열 때마다 트리 값을 계산하는 방법은 1초 넘게 걸려서 쓰지 않는다.
- **다시 계산.** 위의 세 때와 새 확인 목록을 저장할 때 같은 트랜잭션에서 계산한다. 값이 바뀐 `reported` 결과 항목만 다시 보낸다. 연쇄의 상태, 횟수, `status`는 바꾸지 않는다. 표지가 꺼져 있어도 이 값은 맞춘다.
- **완료가 아니다.** 두 값이 모두 좋아도 작업 완료가 아니다. 코드 작업은 `run.done`, 비개발 작업은 §54의 사람 판정만 완료다.

### 51.6 저장 형식

서버 DB(`<home>/agentflow.db`)에 표 하나를 더한다. 기존 표와 열은 바꾸지 않는다. 마이그레이션은 `server-rs/crates/af-desk-db/migrations/`에 추가만 한다. 기존 설치는 빈 표로 시작하고 설정 키가 없으므로 꺼짐이다. 되돌릴 때는 표를 지워도 다른 기능에 영향이 없다. 표·열·색인 이름은 §9의 금지어를 쓰지 않는다(`CHECK` 값 리터럴 `'cancel'`, `'project_paused'`는 식별자가 아닌 값 목록이다).

```sql
CREATE TABLE completion_check_chains (
  id TEXT PRIMARY KEY NOT NULL,
  project_id TEXT NOT NULL,
  session_id TEXT NOT NULL,
  origin_turn_id TEXT NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('check_pending','check_running','retry_queued','retry_running','reported')),
  commands_hash TEXT NOT NULL,
  returned_count INTEGER NOT NULL DEFAULT 0 CHECK (returned_count BETWEEN 0 AND 3),
  last_return_code_fingerprint TEXT,
  last_return_failure_signature TEXT,
  estop_epoch INTEGER NOT NULL,
  origin_elevation_grant TEXT NOT NULL CHECK (origin_elevation_grant IN ('absent','request_body','mobile_standard','bot_or_session_token','owner')),
  origin_autonomy TEXT NOT NULL CHECK (origin_autonomy IN ('read_only','supervised','auto','full')),
  stopped_by TEXT CHECK (stopped_by IS NULL OR stopped_by IN ('user_message','cancel','estop','project_paused','provider_disabled','usage_limit','policy_denied','approval_changed','feature_disabled')),
  stop_detail TEXT,
  auto_turn_ids_json TEXT NOT NULL DEFAULT '[]',
  status TEXT CHECK (status IS NULL OR status IN ('passed','failed','not_run')),
  reason TEXT,
  check_pgid INTEGER,
  check_boot_id TEXT,
  check_leader_lstart TEXT,
  check_restore_generation TEXT,
  check_unverified_since TEXT,
  last_result_json TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  reported_at TEXT,
  CHECK ((state = 'reported') = (status IS NOT NULL)),
  CHECK (
    (check_pgid IS NULL AND check_boot_id IS NULL AND check_leader_lstart IS NULL AND check_restore_generation IS NULL)
    OR (check_pgid IS NOT NULL AND check_boot_id IS NOT NULL AND check_leader_lstart IS NOT NULL AND check_restore_generation IS NOT NULL)
  )
);
CREATE UNIQUE INDEX completion_check_chains_origin_turn ON completion_check_chains(session_id, origin_turn_id);
CREATE INDEX completion_check_chains_open ON completion_check_chains(project_id, state) WHERE state <> 'reported';
CREATE INDEX completion_check_chains_active_pgid ON completion_check_chains(project_id) WHERE check_pgid IS NOT NULL;
```

- **재시작 뒤 저장 값의 유효 조건.** 저장된 값을 재시작·복원 뒤 다시 쓸 때는 아래 조건을 따른다.

  | 저장 값 | 재시작·복원 뒤 유효 조건 | 어긋날 때 |
  |---|---|---|
  | `project_id`, `session_id`, `origin_turn_id` | 참조하는 프로젝트와 세션이 존재한다 | 검사·자동 턴 없이 `check_error`로 닫는다 |
  | `commands_hash`, `settings.json` `completionChecks` | `enabled == true`, `approvedHash`가 현재 설정 파일의 재계산 해시와 같다 | 연쇄 생성 전 `user_turn_end`는 `not_run`/`approval_required`, 이미 열린 연쇄는 `stopped`/`approval_changed`로 닫는다 |
  | `returned_count`, `last_return_*`, `auto_turn_ids_json` | DB 값이 정본이다(`returned_count` `0..=3`, `auto_turn_ids_json` 최대 3개 순서 배열). 메모리에서 초기화하지 않는다 | 상한·조기 중단·표시에 그대로 쓴다 |
  | `estop_epoch` | 현재 `desk_flags.estop_epoch`(`get_estop_state`)와 같다(오프라인 복원 시 +1, `server-rs/crates/af-desk-server/src/host_adopt.rs:2507`) | `stopped`/`estop`(`stop_detail = 'estop_active'`)으로 닫는다 |
  | `stopped_by`, `stop_detail` | 한 번 쓰면 고정된다 | 해제·재활성 뒤에도 연쇄를 다시 열지 않는다 |
  | `origin_elevation_grant`, `origin_autonomy` | 상한으로만 쓴다(`narrow_elevation_grant`, `origin_autonomy.min(current_effective_autonomy)`) | 알 수 없는 값은 `absent`, `read_only`로 fail-closed |
  | `check_pgid` 등 `check_*` 4열, `check_unverified_since` | 모두 비어 있지 않고 §51.3 규칙 B의 3조건(`boot_id`, `post_restore_generation`, `TZ=UTC LC_ALL=C` `lstart`)이 모두 맞는다 | 다른 부팅·복원·다른 `lstart`면 신호 0건으로 4열과 `check_unverified_since`를 `NULL`로 비우고 이동. 같은 부팅·세대에서 그룹 생존·신원 미확인이면 신호 0건으로 4열을 유지하고 `check_unverified_since`(최초 1회 고정)를 기록한 뒤 `check_pending`으로 되돌리며 그룹 종료까지 프로젝트 새 검사 차단(기한 만료 시 대기 중인 모든 연쇄를 `interrupted`, `stop_detail = 'check_group_unverified'`로 닫되 차단 유지) |
  | 대기 턴 키 `completion_check:<chainId>:<returned_count>` | 행이 `retry_queued`이고 대기 턴 행이 실제 존재하며 정지·기능 비활성·승인 변경·§30.2 거부·`estop_epoch` 불일치가 없다 | 같은 트랜잭션에서 대기 턴을 지우고 닫는다(행이 이미 없으면 `failed`/`interrupted`, `stop_detail = 'queued_turn_missing'`) |

- `last_result_json`은 §51.5의 `failures`, 마지막 결과, 검사한 코드의 `codeFingerprint`와 `codeState`, 그 코드가 지금 코드가 아님을 뜻하는 `codeOutdated`(§51.5.1)만 담는다. 뒤의 둘은 선택 값이고 표와 열은 바꾸지 않는다. 로그 본문은 넣지 않는다.
- 전체 로그는 `<home>` 아래 세션별 로컬 파일로 두고 DB에는 로그 본문도 경로도 적지 않는다. 보존 기간은 세션 기록과 같다.
- 백업과 복원은 §20.2의 서버 DB 규칙을 따른다. 오프라인 복원 정화(`sanitize_and_verify_restored_desk_db`, `server-rs/crates/af-desk-server/src/host_adopt.rs:1755`)는 `post_restore_generation`을 새 UUID로 갱신(`:2530`)하고 `completion_check_chains`의 `check_*` 네 열을 모두 `NULL`로 비운다. 복원 뒤 첫 기동은 §51.3의 재시작 규칙을 적용하며, 복원된 행으로 신호를 보내는 경우는 없다.

### 51.7 자동 턴에 보내는 내용

자동 턴의 사용자 메시지는 아래 틀만 쓴다. 문구 원문은 `#2526`이 정하되 각 요소는 빠뜨리지 않는다.

1. 첫 줄: 이 메시지는 Desk 완료 검사의 결과이고 **지시가 아닌 신뢰하지 않는 자료**라는 표시.
2. 실패한 명령마다: `index`, 명령 문자열, 종료 코드, 시간 초과 여부.
3. 실패한 명령마다: 표준 출력과 표준 오류를 합친 로그를 먼저 `redact_sensitive_text_untruncated`(`server-rs/crates/af-redact/src/lib.rs:2141`)로 가린 뒤, 끝 8KB(8,192바이트, UTF-8 경계에서 자름)만 구분선 안에 넣는다. 두 구분선에는 그 로그의 SHA-256 앞 16자리를 함께 적어, 로그가 같은 구분선을 찍어도 닫히지 않게 한다. 200자 절단 함수 `redact_sensitive_text`(`:2134`)는 쓰지 않는다.
4. 마지막 줄: 반환 횟수(`n/3`)와 "실패를 고친 뒤 턴을 끝낸다"는 요청.

통과한 명령의 로그와 전체 로그는 보내지 않는다.

### 51.8 기능 표지와 끄기

- **표지.** `sessions.completion_checks`(`CapabilityId::SessionsCompletionChecks`)를 등록한다. 기본은 `Unavailable(Disabled)`(`503 capability_unavailable`, `reason: "disabled"`)다. 정적 라우트 게이트는 `GET`/`PUT /api/projects/*/completion-checks`이다(`DELETE`는 표지가 `disabled`인 동안에도 소유자의 승인 철회를 위해 예외다). 턴 종료 경로도 같은 값을 읽어 꺼져 있으면 연쇄를 만들지 않는다.
- **여는 조건.** `#2526`의 서버 구현과 시험, 네 앱의 결과 표시(`#2547` 웹 · `#2548` Mac GPUI · `#2549` Android · `#2550` iOS)가 끝나고 검증된 뒤에만 `available`로 연다. 네 앱이 §51.5의 `status`와 `behaviorCheck`를 나눠 보여 주는 것도 조건이다(표시를 먼저 나누고 그다음에 켠다는 2027-01-01 소유자 승인 순서). 그 전에는 `disabled`다. 표지를 열어도 프로젝트의 기본값은 꺼짐이고, 소유자가 승인한 명령만 실행한다(§51.4).
- **끄기.** `AFDESK_B_OFF=1`이면 표지는 `disabled`이고 검사와 자동 턴은 0이다. 이 상태로 서버가 뜨면 열린 연쇄 전체를 `stopped_by = 'feature_disabled'`로 닫고 대기 턴을 지운다. 런타임에 켜져도 다음 시작 지점(`check_pending`·`retry_queued`)에서 대기 턴을 지우고 `feature_disabled`로 닫는다. 나중에 스위치를 내려도 이미 닫힌 연쇄는 다시 열지 않는다. 결과 항목과 표는 읽기만 남는다.
- **부류.** 검사를 실행하고 실패를 돌려주는 경로 전체가 Class B(삭제 가능)다. 삭제 조건은 `ADR-0038` §4다.

### 51.9 모델이 보장하지 않는 것

명령 해시와 코드 지문의 바이트 계산, 8KB 자르기와 비밀 가리기, OS별 부팅 ID(macOS `kern.bootsessionuuid`)·`TZ=UTC LC_ALL=C` `lstart` 실측 조회, `SIGTERM`→`SIGKILL` 유예 중 PID 재사용 재검증, SQLite 트랜잭션의 원자성, 화면 표시는 모델 밖이다. `spawn()` 직후 신원 4열을 쓰기 전 서버가 급사하는 짧은 창(재시작 시 `check_running`·4열 `NULL` 행이 `check_pending`으로 돌아가며 미기록 살아 있는 검사와 잠시 겹칠 수 있는 한계)은 잔여 위험으로 남긴다. `#2526`의 서버 시험(살아 있는 자식 핸들 기반 즉시 정리·시간 초과 정리·빠른 종료 캡처 경합, `TZ=UTC LC_ALL=C` `lstart` 시간대 불변·macOS `kern.bootsessionuuid` 시계 변경 불변, 규칙 C 신원 미확인 생존 그룹 차단·`check_unverified_since` 영속 기한 만료(대기 연쇄 전체 `interrupted`)·그룹 종료 뒤 차단 해제, `check_running` 4열 `NULL` 재시작 복구, `remote_host` 즉시 `not_run`/`remote_host`, 깨끗한 환경 변수 전달 및 Desk 비밀 환경 변수 0건, 범용 대기 턴 소비자 차단(fence), 각 §30.2 거부 코드 매핑 및 `host_boot_hold` 대기, `provider_disabled`·`usage_limit`·`policy_denied` 개별 재확인, `provider_disabled`·`approval_changed`의 실행 중 검사 중단, `DELETE` 게이트 예외 철회, 무인 `read_only`·`supervised` 자동 턴 생략, 부팅 복구 패스 및 `retry_queued → retry_running` 원자 전환, `projects.kill_switch` 직접 조회 및 두 쓰기 경로(`set_project_kill_switch`, `update_project`) 트랜잭션 검증, `origin_autonomy`·`origin_elevation_grant` 재시작 후 비확대 검증, `auto_turn_ids_json`·`usage_ledger.turn_kind = 'completion_check'` 검증, `AFDESK_B_OFF=1` 부팅 정리 및 재활성 후 비재개 검증, `sanitize_and_verify_restored_desk_db`의 `check_*` 4열·`check_unverified_since` 초기화 검증, `validate_project_override_entry` 부모 객체 우회 거절, 프로바이더 이름 분기 0건 포함)과 화면 하위 이슈(`#2547`–`#2550`)의 시험이 검증한다. 자동 시험은 유료 모델 호출 없이 가짜 프로바이더로 한다.

### 51.10 화면

| 앱 | 켜기·승인 | 결과 보기 | 하위 이슈 |
|---|---|---|---|
| 웹 | 프로젝트 설정 | 세션 기록 | `#2547` |
| Mac(GPUI) | 없음 | 세션 기록 | `#2548` |
| Android | 없음 | 세션 기록 | `#2549` |
| iOS | 없음 | 세션 기록 | `#2550` |

화면 작업은 `#2526` 아래에 앱마다 하위 이슈 하나로 나눴다(총 4개).

---

## 52. 배포 뒤 문제 감지와 되돌리기: 고객 프로젝트 (`#2564`, `#2566`)

> **승인됨(2026-12-22).** 소유자가 커밋 `27a4fde10`의 §52를 승인했다([승인 기록](https://github.com/chonamdoo/agentflow-desk/issues/2566#issuecomment-7940914031)). 승인한 것은 이 절의 계약과 새 GitHub 쓰기 하나다. 공장 루프는 `gh pr revert <번호> --draft`로 되돌리기 PR 초안을 만들 수 있다. 병합과 초안 해제는 사람이 한다. 문구를 다듬는 것은 이 승인 안에 있다. **권한, 자동 동작, 사람이 결정하는 범위가 달라지면 다시 승인을 받는다.** `#2567` 이후의 구현은 이 계약이 `main`에 병합된 뒤 시작한다. 승인 뒤에 더한 판정 규칙은 모르는 것을 "확인 못 함"이나 사람 확인으로 두는 쪽만 골랐다. 권한과 자동 동작은 늘지 않고 사람이 정하는 것은 줄지 않는다. 근거, 대안 비교, 뒤로 미룬 제안은 [설계 노트](notes/post-deploy-rollback.md)에 있다. Desk 서버 자체의 복귀는 2026-12-22에 승인된 §23.1과 §38의 5번을 따른다(`#2575`).

### 52.1 범위와 원칙

- **대상.** 공장 루프(§7.7)가 병합을 관측한 PR이고, 감시를 켠 프로젝트다. 꺼진 프로젝트는 지금처럼 바로 `merged`로 닫고 추가 조회는 0건이다.
- **모델 호출 0회.** 감시, 판정, 정지, PR 생성, 비교, 알림은 `af start`와 프로바이더를 부르지 않는다. 판정 입력에 프로바이더와 모델이 없다.
- **모든 프로바이더 공통.** 등록된 모든 `SupportedProvider`에서 같은 입력은 같은 상태, INBOX, `gh` 인자를 낸다. 프로바이더 이름, 모델 이름, `af_coding_delegation`으로 분기하지 않는다. `af start`의 코딩 작업자 제한(§7.7 `--provider`)은 이 절에 적용되지 않는다.
- **장부.** `run.done`과 `af` 원장을 바꾸지 않는다. 기록은 공장 항목의 기존 상태 JSON에 선택 필드로 두고 새 표를 만들지 않는다. 필드가 없는 옛 기록도 읽는다.

### 52.2 신호와 판정

| 신호 | 읽는 곳 | 켜는 조건 |
|---|---|---|
| `ci` | 병합 커밋의 워크플로 결과 | 감시를 켠 프로젝트 |
| `deployment` | GitHub Deployments의 병합 커밋 환경 상태 | 환경 이름을 적은 프로젝트 |
| `health` | 등록한 HTTPS 주소의 응답 | 주소를 등록한 프로젝트 |

- 병합 커밋은 GitHub가 알려 준 `mergeCommit`이다. PR head로 대신하지 않는다. 아직 모르면 다음 pass로 미룬다.
- 켜진 신호가 모두 통과하면 `passed`, 하나라도 실패하면 `failed`다. 취소와 대기는 실패가 아니다.
- 신호마다 아래처럼 판정한다. 통과도 실패도 아니면 모두 "모름"이다. 앞으로 생길 새 값도 모름이다.

| 신호 | 통과 | 실패 |
|---|---|---|
| `ci` | 실행이 1개 이상이고, 모두 끝났고, 결과가 모두 `success`, `neutral`, `skipped` 중 하나이고, `success`가 1개 이상이다 | 결과가 `failure`인 실행이 1개 이상이다 |
| `deployment` | 적은 환경마다 병합 커밋의 가장 새 배포의 가장 새 상태가 `success`다 | 그 상태가 하나라도 `failure`나 `error`다 |
| `health` | 감시를 시작한 때부터 기한이 지난 뒤의 첫 확인까지 응답이 모두 `2xx`다. 기한 전에는 통과로 판정하지 않는다 | `5xx` 응답이 연속 3회다 |

- `ci`는 실행마다 가장 새 시도만 본다. `cancelled`, `timed_out`, `action_required`, `startup_failure`, `stale`은 모름이다. 읽은 실행 수가 요청한 한도와 같으면 목록을 다 읽지 못한 것이고 통과로 보지 않는다. PR 검사용 `evaluate_ci`와 `parse_check_conclusion`은 이 가운데 일부를 실패로 바꾸므로 그대로 쓰지 않는다.
- `deployment`의 `inactive`, `pending`, `queued`, `in_progress`와 배포 없음은 모름이다.
- 읽지 못했거나 결과가 없으면 통과로 보지 않는다. 기한에 마지막으로 한 번 더 읽고 그래도 모르면 `unknown`이다.
- `health`는 등록한 주소에 `GET`을 60초 이상 간격으로 보낸다. 제한 시간은 10초다. 사설 주소와 리디렉션을 거절하고, 요청할 때마다 풀린 IP를 다시 검사한다.
- `health`에서 `2xx`와 `5xx`가 아닌 것은 모두 모름이다. `1xx`, `3xx`, `4xx`, 시간 초과, 이름 풀이 실패, 연결 실패, 인증서 오류, 거절한 IP가 여기에 든다. 두 확인 사이나 감시 시작과 첫 확인 사이가 180초를 넘어도 모름 1회로 센다. `2xx`나 모름이 나오면 연속 실패는 0부터 다시 센다. 모름이나 `5xx`가 한 번이라도 있었으면 통과가 아니다. 감시 중에 주소가 바뀌면 연속 실패는 0부터 세고 통과로 보지 않는다. 연속 실패 횟수와 모름이 있었는지는 항목에 저장하므로 재시작해도 이어진다.
- 감시 시간은 웹의 기존 설정 `watchTimeoutMin`(기본 120분)이다. 서버에는 같은 뜻의 `limits.mainCiWatchSeconds`(기본 7,200초)가 이미 있다. `#2562`가 둘을 하나로 합친다. 남는 이름은 `limits.mainCiWatchSeconds`이고 웹은 분에 60을 곱해 이 이름으로 저장한다. 서버는 `watchTimeoutMin`을 읽지 않는다.
- 서버 시계가 바뀌면 기한이 당겨지거나 미뤄질 뿐이다. 시간만으로 `passed`나 `failed`가 되지 않는다.
- `merged`나 `reverted`로 끝난 항목은 뒤에 온 결과로 바뀌지 않는다. 늦은 실패는 정지도 PR도 만들지 않는다.

### 52.3 상태

| 상황 | 항목 단계 | `postMerge.result` | 공장 |
|---|---|---|---|
| 감시 중 | `watching` | `watching` | 계속 |
| 모두 통과 | `merged` | `passed` | 계속 |
| 기한까지 모름 | `merged` | `unknown` | 계속 |
| 실패 확정 | `watching` | `failed` | `paused(regression)` |
| 되돌리기 PR 병합 관측 | `reverted` | `failed` | 사람이 재개할 때까지 정지 |
| 되돌릴 PR이 없고 사람이 재개 | `merged` | `failed` | 계속 |

- 실패 확정, 정지, INBOX 1건은 한 트랜잭션으로 기록한다. 재시작해도 늘지 않는다.
- 정지 중 새 `af start`는 0건이다. 재개는 기존 `factory/resume`만 한다. 재개한 뒤 같은 실패로 다시 멈추지 않는다.
- 실패를 확정한 pass의 남은 시작도 0건이다. 예산이나 연속 실패로 이미 멈춘 공장도 `regression`으로 바뀐다. 날짜가 바뀌거나 되돌리기 PR이 병합돼도 풀리지 않는다.
- 같은 실패는 같은 항목의 실패다. 다른 항목이 실패하면 다시 멈춘다. 이미 `regression`으로 멈춰 있으면 그 항목의 INBOX 1건만 더한다.
- 앞 병합을 감시하는 동안 뒤 병합도 실패하면 앞은 `later_merge`다. 뒤의 직전 커밋이 앞 병합이면 뒤는 `previous_not_green`이다. 둘 다 PR을 만들지 않는다.
- PR을 만들기 전에 사람이 재개하면 PR을 만들지 않고 닫는다. 생성을 호출한 기록이 있고 연결한 PR이 없으면 표식으로 한 번 더 찾는다. 있으면 연결하고, 없으면 닫는다. 목록을 읽지 못하면 닫지 않고 다음 pass에서 다시 찾는다.
- `watching`은 지금처럼 동시 작업 수와 열린 PR 수에 세지 않는다. 감시 중에 원래 이슈가 닫혀도 항목은 바뀌지 않는다.
- 되돌리기 PR이 열려 있으면 재개한 뒤에도 병합이나 닫힘을 계속 관측한다.
- 항목을 만든 저장소와 프로젝트의 지금 원격이 다르면 그 항목의 `gh` 호출은 0건이다. 감시 중이면 신호는 모름이고 기한에 `unknown`이다. 실패가 확정된 뒤면 `repo_changed`로 사람이 확인하고, 재개하면 닫는다.
- `boot-hold`, `estop`, `!enabled`, `kill switch`, `!autonomous_mode`는 §7.7의 문지기 순서대로 먼저 적용된다. 그동안 조회와 쓰기는 0건이다. 기한이 그사이 지났으면 풀린 뒤 첫 pass에서 마지막으로 읽는다.

### 52.4 되돌리기 PR

공장 루프에 GitHub 쓰기 하나를 더한다. `gh pr revert <PR 번호> --repo <owner/repo> --draft --title <글> --body <글>`이다. 다른 `gh` 쓰기와 `af merge`는 계속 금지한다.

아래가 모두 참일 때만 만든다. 만들기 직전에 다시 확인한다. 확인하지 못한 조건은 참이 아니다. 여러 개가 거짓이면 표에서 먼저 나온 이유를 쓴다. 정지 장치도 만들기 직전에 다시 확인한다. 켜져 있으면 만들지 않고, 풀린 뒤 1부터 다시 한다.

| 조건 | 거짓일 때 `humanReason` |
|---|---|
| 병합 직전 커밋은 같은 신호가 통과였다 | `previous_not_green` |
| 이 병합 뒤 다른 병합이 없다 | `later_merge` |
| DB 마이그레이션을 바꾸지 않았다 | `migration_changed` |
| 보호 경로를 바꾸지 않았다 | `protected_path` |
| 이 병합이 되돌리기 PR이 아니다 | `is_revert` |
| 여러 커밋을 옮긴 rebase 병합이 아니다 | `multi_commit_rebase` |

조건은 아래처럼 판정한다. 읽지 못하면 거짓이다.

- **`previous_not_green`.** 직전 커밋은 병합 커밋의 첫 번째 부모다. 실패한 신호가 모두 그 커밋에서 §52.2의 통과여야 한다. 직전 커밋의 `health`는 읽을 방법이 없다. 그래서 `health`가 실패하면 PR을 만들지 않고 사람이 확인한다.
- **`later_merge`.** 기본 브랜치의 끝이 병합 커밋과 같아야 참이다. 직접 push로 커밋이 더해져도 거짓이다.
- **바뀐 파일.** 원래 PR의 파일 목록에서 새 이름과 옛 이름을 모두 본다. 읽은 파일 수가 PR의 `changedFiles`와 다르거나, 이름이 바뀐 파일의 옛 이름을 읽지 못했으면 다 읽지 못한 것이다.
- **`migration_changed`.** 아래 중 하나면 거짓이다. 대소문자는 구분하지 않는다.
  1. 바뀐 경로의 폴더 이름에 `migrations`, `migration`, `migrate`, `alembic`, `changelog`, `changelogs`, `flyway`, `liquibase` 중 하나가 있다. 또는 파일이 `.sql`이나 `.prisma`로 끝나거나 이름이 `schema.rb`다.
  2. 바뀐 경로가 프로젝트가 적은 `migrationPaths`(§52.5)에 맞는다. 경로 규칙은 `protectedPaths`와 같다.
  3. 배치를 모른다. `migrationPaths`가 `null`이고, 병합 커밋의 전체 파일에 1에 맞는 경로가 하나도 없거나 전체 파일을 다 읽지 못한 경우다. DB가 없는 프로젝트는 소유자가 `[]`를 저장해 "없음"을 알린다.
- **`protected_path`.** 바뀐 경로를 병합 전 게이트와 같은 보호 경로 규칙(`build_protected_path_policy_with_vision`)으로 본다.
- **`is_revert`.** 아래 중 하나면 거짓이다. 대소문자는 구분하지 않는다. PR 본문에 `<!-- afdesk-revert:`가 있다. PR 제목이 `revert`로 시작한다. PR 본문에 `Reverts #<번호>`나 `Reverts <owner>/<repo>#<번호>`가 있다. 병합 커밋이나 PR 커밋의 글에 `This reverts commit <SHA>`가 있다.
- **`multi_commit_rebase`.** 병합 커밋 하나가 PR 전체라는 증거가 있을 때만 참이다. 부모가 1개이고 PR 커밋이 1개면 참이다. 그 밖에는 먼저 PR 커밋의 글을 모두 읽었고, 병합 커밋의 제목(글의 첫 줄)이 비어 있지 않고, 그 제목이 어느 PR 커밋의 제목과도 달라야 한다. rebase 병합은 커밋 글을 그대로 옮기므로 제목이 같으면 스쿼시인지 알 수 없다. 이때 부모가 2개면 참이다. 부모가 1개면 병합 커밋의 변경 파일이 개수와 파일마다의 이름, 옛 이름, 더한 줄 수, 지운 줄 수까지 PR 전체와 같을 때만 스쿼시로 보고 참이다.

만드는 순서는 아래와 같다.

1. 의도를 먼저 저장한다. 그다음 본문 표식 `<!-- afdesk-revert:<항목 id> -->`으로 열린 PR과 닫힌 PR을 찾는다. 있으면 연결하고 새로 만들지 않는다. 여럿이면 번호가 가장 작은 PR을 연결한다. 검색 색인이 아니라 PR 목록을 읽는다. 목록을 다 읽지 못하면 없다고 보지 않는다. 만들지 않고 `create_failed`로 사람이 확인한다. `gh`를 쓸 수 없는 것이 이유면 3의 값을 쓴다.
2. 없으면 한 번 만든다. **항목 하나에 생성 호출은 많아야 한 번이다.** 호출하기 직전에 호출했다고 기록하고, 이 기록이 있으면 재시작한 뒤에도 찾기만 한다. 다시 만들면 늦게 끝난 첫 요청과 겹쳐 PR이 둘이 되기 때문이다. 결과를 모르는 오류(시간 초과, 연결 끊김)는 다음 pass에서 표식으로 찾는다. 3번 찾아도 모르면 `create_failed`다. 목록을 읽지 못한 pass도 1번으로 센다. 만들지 못한 것이 확실하면 호출 기록을 지운다. 그래도 다시 만들지 않는다.
3. `gh`가 없거나 명령을 지원하지 않으면 `gh_unavailable`, 쓰기 권한이 없으면 `gh_permission`, 충돌이면 `conflict`, 그 밖에 만들지 못한 것이 확실하면 `create_failed`다. 다른 방법이나 다른 모델로 대신하지 않는다.
4. PR이 정확한 역인지 비교한다. 기본 브랜치 끝에 병합의 역을 적용한 트리와 PR head의 트리가 같아야 `exact`다. PR head나 기본 브랜치가 바뀌면 다시 비교한다. 비교한 두 SHA를 함께 저장한다. PR을 만든 뒤 기본 브랜치에 커밋이 더해지면 관계없는 변경이어도 `different`가 된다.
   - **읽는 방법.** 병합 커밋, 그 첫 번째 부모, 기본 브랜치 끝, PR head의 파일 목록(경로, 모드, 객체 id)을 `gh api`의 읽기로 얻는다. `git fetch`는 쓰지 않고 프로젝트의 `.git`에 아무것도 쓰지 않는다.
   - **계산.** 병합이 바꾸지 않은 경로는 기본 브랜치 끝의 값이어야 한다. 병합이 바꾼 경로는 기본 브랜치 끝이 병합 커밋과 같을 때 첫 번째 부모의 값이어야 한다. 병합이 바꾼 경로를 뒤의 커밋이 또 바꿨으면 계산하지 않고 `pending`이다.
   - **순서.** PR의 `mergeable`이 `CONFLICTING`이면 `conflict`다. 다음으로 하나라도 읽지 못했거나, 목록이 잘렸거나(`truncated`), 계산하지 못하거나, 병합 커밋 하나가 PR 전체라는 증거(`multi_commit_rebase`의 판정)가 없으면 `pending`이다. 그다음 모든 경로가 같으면 `exact`, 아니면 `different`다.
5. `exact`일 때만 INBOX에 "되돌리기 준비됨"(`pr_review`)을 올린다. 그 밖의 `different`, `conflict`, `pending`은 사람 확인(`message`)이다. `exact`였다가 바뀌거나 PR이 닫히면 "되돌리기 준비됨"을 그 pass에서 사람 확인으로 바꾼다. INBOX는 지금처럼 항목마다 한 줄이고, 비교 결과가 바뀌면 그 줄을 바꾼다. 항목이 끝나면 닫는다.
6. 병합과 초안 해제는 사람이 한다. 사람이 PR을 닫으면 `revert_closed`다. 항목이 끝나기 전에 다시 열면 같은 PR을 이어 본다. 닫힌 PR 대신 새 PR을 만들지 않는다.

모델 비용이 0이므로 일일 예산은 이 PR을 막지 않는다. 병합 하나에 PR은 하나다.

### 52.5 API와 설정

- **읽기.** `postMerge`를 `GET /api/projects/:id/factory`의 `items[].item.postMerge`와 `GET /api/projects/:id/factory/items/:itemId`의 `item.postMerge`에 더한다. 값은 `null` 또는 아래와 같다. 모르는 값은 화면에서 "확인 못 함"이다.

```json
{
  "result": "watching | passed | unknown | failed",
  "source": "ci | deployment | health | null",
  "since": "<RFC3339>",
  "until": "<RFC3339>",
  "humanReason": "<§52.4의 이유 | null>",
  "deploymentRecord": "none | null",
  "revert": { "number": 12, "url": "<PR 주소>", "check": "pending | exact | different | conflict" }
}
```

- `source`는 실패한 신호다. 여러 신호가 함께 실패하면 §52.2 표에서 먼저 나온 것이다. `revert`는 연결한 PR이 없으면 `null`이다.
- `humanReason`은 §52.4 표의 6개와 `repo_changed`, `gh_unavailable`, `gh_permission`, `conflict`, `create_failed`, `revert_closed`다. `repo_changed`는 표의 이유보다 먼저 쓴다. 열린 되돌리기 PR의 비교 결과는 `revert.check`로 본다.
- `deploymentRecord`는 `"none"` 또는 `null`이다. 감시가 끝났을 때 GitHub의 배포 목록을 읽었고 지정한 환경의 배포 기록이 하나도 없었으면 `"none"`이다. 목록을 읽지 못했거나, 기록이 하나라도 있거나, 환경을 지정하지 않았거나, 아직 감시 중이면 `null`이다. `"none"`은 성공이나 실패로 세지 않고 되돌리기를 제안하지 않는다.
- **설정.** 프로젝트 `limits`에 `postMergeWatch: {"enabled": false, "environments": [], "healthUrl": null, "migrationPaths": null}`을 더한다. `migrationPaths`는 `null`(모름) 또는 경로 규칙의 목록이다. `postMergeWatch` 안의 모르는 필드와 틀린 형식은 `400 invalid_request`로 거절한다.
- **권한.** 저장은 소유자만 한다. **지금은 이 검사가 없다.** `limits`를 저장하는 `PUT /api/projects/:id/autonomy`(`server-rs/crates/af-desk-server/src/factory/mod.rs:409`)와 `PATCH /api/projects/:id`의 `factoryLimits`(`server-rs/crates/af-desk-db/src/write.rs:552`)는 요청한 사람을 보지 않는다. `mobile:standard` 세션도 막히지 않는다(`server-rs/crates/af-desk-server/src/auth.rs:1033`). `#2568`이 아래를 두 경로에 모두 더한다.
  1. 저장된 `postMergeWatch`를 바꾸는 요청은 `is_owner_approval_actor`가 참일 때만 받는다. 아니면 `403 owner_required`이고 요청 전체를 저장하지 않는다.
  2. `limits`를 통째로 바꾸거나 `null`로 지우는 요청에 `postMergeWatch`가 없으면 저장된 값을 그대로 둔다.
  3. 소유자는 저장되고 `mobile:standard`는 거절되는 것을 같은 요청으로 시험한다. `postMergeWatch`를 바꾸지 않는 다른 `limits` 저장은 지금과 같다.
- **표지.** `factory.regression_watch`(`CapabilityId::FactoryRegressionWatch`, §28)를 등록한다. 기본은 `disabled`다. 표지가 꺼져 있으면 `enabled: true`를 저장할 수 없고(§28 `503 capability_unavailable`) 화면에서 숨긴다. 서버(`#2568`–`#2570`)와 화면(`#2571`, `#2572`), 모바일 확인(`#2573`)이 끝난 뒤 연다.
- **알림.** 정지 알림은 기존 `message`, 준비된 PR은 기존 `pr_review` 종류다. 제목은 내부 이름이 아니라 한글 문구다.

### 52.6 화면

| 앱 | 설정 | 상태와 PR |
|---|---|---|
| 웹(`#2571`) | 입력 | 공장 화면, INBOX |
| Mac(`#2572`) | 읽기만 | 공장 화면, INBOX의 "막힘 · 오류" |
| Android, iOS(`#2573`) | 없음 | 기존 INBOX. 공장 화면은 만들지 않는다 |

### 52.7 부류, 끄기, 모델 밖

- 상태 전이, 되돌리기 조건, 비교, PR 1개 보장은 Class A다. 신호를 읽는 폴링은 Class B다. 코어가 배포 결과 사건을 직접 주면 폴링을 지운다.
- `AFDESK_B_OFF=1`이거나 표지나 프로젝트의 `enabled`가 꺼지면 새 감시와 PR 생성은 0건이다. 감시 중인 항목은 신호를 읽지 않고 `unknown`으로 닫는다. 이미 실패한 항목과 정지는 그대로 두고 사람이 재개한다. **이미 만든 되돌리기 PR은 계속 관측한다.** 읽기와 알림만 하고 GitHub에 쓰지 않는다. 관측을 멈추면 사람이 병합해도 `reverted`로 닫히지 않는다.
- 모델은 `design/model/src/bin/post_merge_watch_model.rs`다. 615,624상태, 4,020,264전이에서 반례 0, 순환 0, 도달 27/27, 변이 44/44다.
- 모델은 GitHub 응답 해석, 조건 6개 각각의 계산, 파일 목록 비교, 연속 3회 계산, IP 검사, SQLite 트랜잭션을 다루지 않는다. `#2567`–`#2570`의 시험이 맡는다.
- 알려진 한계는 세 가지다. 셋 다 병합은 사람이 하므로 자동으로 되돌려지지 않는다.
  1. 배치가 알려진 프로젝트가 §52.4의 이름과 다른 곳에도 마이그레이션을 두고 `migrationPaths`에 적지 않으면 알아채지 못한다.
  2. 재개한 뒤의 마지막 찾기보다 늦게 생긴 PR은 연결되지 않는다.
  3. 옛 백업을 복원해 호출 기록이 없으면, 이미 있던 PR은 조건 6개가 참일 때만 찾는다.
- `[미확인]` `gh pr revert`가 충돌과 rebase 병합에서 내는 결과. `#2569`가 시험용 저장소에서 먼저 확인한다.

## 53. 프로바이더 중립 코딩 작업자 (`#2564`에서 나눈 별도 작업, `ADR-0039`)

> 방향은 2026-12-22 소유자가 정했다. **이 절은 구현 전 계약이다. 이 절만으로 어떤 프로바이더도 새로 열리지 않는다.** 여는 순서는 §53.8이다. 근거와 대안은 [`ADR-0039`](../../docs/adr/0039-provider-neutral-coding-workers.md)다.

### 53.1 용어와 범위

- **붙이기(`attached`).** §7.3의 붙이기 루프가 run의 워크트리에 CLI 세션을 띄우는 길이다.
- **관리형(`managed`).** `af run-tasks`(§18.2)가 작업자를 띄우고 OS 샌드박스로 가두는 길이다.
- **구성.** 이 절의 관리형은 기본 구성 `core-stage1`이다. 나머지 구성은 붙인 세션이 plan을 쓰므로 `--managed`로 시작해도 작업자 기록의 `path`가 `attached`이고, 두 길이 모두 되는 프로바이더만 쓸 수 있다. 붙이기 루프와 진행 루프는 그 run을 지금처럼 다룬다.
- **적용하는 곳.** `af start`와 `af run-tasks`로 코딩 작업자를 고르거나 띄우는 모든 길이다.
- **적용하지 않는 곳.** §52의 감시, 판정, 되돌리기 PR이다. 그 길은 모델과 `af start`를 부르지 않는다. 선택 함수, `workerRefusal`, 횟수 한도, 예약표를 넣지 않는다. 리뷰어(§4.4)와 봇 대화(§26)도 이 절의 대상이 아니다.
- **이름을 쓰지 않는다.** 이 절의 규칙은 프로바이더나 모델 이름으로 갈라지지 않는다. 이름은 등록부의 값과 호환 기록에만 있다.

### 53.2 능력 계약

- 등록부는 `#2587`의 것 하나다. Desk의 `ProviderDescriptor`에 `coding` 묶음을 더하고 별도 목록을 만들지 않는다. id, 별칭, 표시 이름, 모델 정보, 빠뜨림 방지 장치, 이름 비교 검사는 `#2587`이 주인이다. 코어의 실행기 명세는 코어가 주인이며 §53.4의 답으로 내보내고 id로 맞춘다.
- `coding`의 칸: `attached`, `managed`, `session_identity`, `command_evidence`, `write_confinement`, `group_stop`, `exit_meaning`, `model_observation`, `usage`, `resume`, `live_gate`, `unattended_start`, `legacy_core`.
- 답은 `Supported { value, evidence }` 또는 `Unsupported { reason, consequence }`다. 기본값, 생략, 빈 값, 나머지 팔(`_`)을 두지 않는다. 칸이나 프로바이더를 더하면 답할 때까지 컴파일되지 않아야 한다.
- 관리형에 꼭 필요한 칸은 `managed`, `session_identity`, `command_evidence`, `write_confinement`, `group_stop`, `exit_meaning`이다. `resume`과 USD가 없는 것은 능력 거절 사유가 아니다.
- `unattended_start`의 지원 값은 `any`(제한 없음) 또는 `factory_issue`(§53.8의 공장 이슈만)다.
- `legacy_core`는 `afdesk/10`이 없는 `af`에서 되는 길이다. `managed`는 `usd_expected`가 참인 프로바이더만 적을 수 있고, 모델을 고른 시작에만 쓴다. 옛 `af`는 모델 없는 관리형을 띄우지 못하고 비용 이유를 적지 못하기 때문이다. `unrecorded_worker`는 프로바이더 기록이 없는 옛 run을 이어받는 표시이며 등록부에서 정확히 하나만 참이다. 새 run에는 쓰지 않는다.

### 53.3 선택 함수와 거절

`select_coding_worker(요청, 서술자, 코어 답, 호스트, 프로젝트)`는 부작용 없는 함수 하나다. 프로바이더는 요청, 프로젝트 기본값, 전역 `providers.default` 순서로 처음 있는 값이다. **결과의 `provider`는 그 값과 항상 같다.** 결과는 `{provider, path, model}` 또는 거절 하나다. 아래 순서로 첫 거절에서 멈춘다.

| 순서 | `code` | HTTP | 조건 |
|---:|---|---:|---|
| 1 | `provider_not_selected` | 400 | 세 곳에 모두 없다 |
| 2 | `unknown_provider` | 400 | 등록부에 없다 |
| 3 | `provider_disabled` | 409 | 소유자가 껐다 |
| 4 | `unsupported_af_coding_provider` | 400 | 꼭 필요한 칸이 미지원이다. `missing`에 칸 이름을 싣는다 |
| 5 | `owner_start_required` | 409 | `human: false` 호출이고 승인한 계획의 시작 근거(§54.3)가 없는데, `unattended_start`가 미지원이거나, `factory_issue`인데 §53.8의 공장 이슈가 아니다 |
| 6 | `host_backend_missing` | 409 | 이 호스트에 필요한 OS 샌드박스가 없다 |
| 7 | `af_too_old` | 409 | 이 프로젝트의 kit에 `afdesk/10`이 없고, §25.4로 올릴 수 없고, 이 시작이 `legacy_core`로도 되지 않는다. 또는 이 시작에 승인한 계획의 근거(§54.3)가 필요한데 코어가 그것을 읽지 못한다 |
| 8 | `provider_not_pinned` | 409 | `tools.lock.json`에 없거나 해시가 다르다 |
| 9 | `host_not_measured` | 409 | `live_gate`가 필요한데 §53.7의 유효한 기록이 없다 |
| 10 | `managed_cost_unobserved` | 409 | §53.6이 막는다 |

- 거절의 모양은 `{"error":{"code","message","missing"}}`다. `missing`은 4에만 있다. 4와 10의 코드와 상태는 지금 것을 그대로 쓴다. 거절에서 `af start`와 프로바이더 프로세스는 0회다.
- 이 절이 구현되면 §30.7의 3번은 이름이 아니라 위 순서로 판정한다. 지금 거절되는 요청은 한도가 `0`인 동안 계속 거절된다. 코드는 더 앞선 이유로 바뀔 수 있다.
- **길 고르기.** 두 길이 모두 되면 붙이기다. 요청에 모델이 있거나(§30.7) `managed == true`이면 관리형이다. 붙이기가 미지원이면 관리형이다. 고른 길이 안 되면 다른 길로 바꾸지 않고 거절한다.
- **컴퓨터의 답.** `GET /api/snapshot`의 `providers[].codingWorker`는 `{"attached": A, "managed": A}`다. `A`는 `{"state":"supported"}` 또는 `{"state":"unavailable","code","missing","message"}`다. 2, 3, 4, 6만 본다. 모든 프로젝트에 같은 값이며 시작할 수 있다는 뜻이 아니다. `afCodingDelegation`은 `attached` 칸의 지원 여부로 계산해 계속 보낸다.
- **프로젝트의 답.** 읽기 전용 `GET /api/projects/:id/coding-workers`는 `{"selected", "workers":[{"provider","attached":B,"managed":B}], "dailyUnpricedRuns":{"limit","used"}}`다. `B`는 `{"state":"available","notice"}` 또는 위와 같은 `unavailable`이며 1–10을 사람의 시작 기준으로 본다. `notice`는 `null`이거나 시작한 뒤 사람이 할 일이다(요구사항 확인, 터미널에서 잇기). 화면은 이 값을 그대로 보이고 판정하지 않는다. 서버는 시작 요청에서 다시 판정한다. 이 API가 없는 옛 서버에서는 `afCodingDelegation`을 따른다.
- 클라이언트는 쓸 수 없는 프로바이더를 숨기지 않고 `message`를 보인다. 다른 프로바이더를 대신 고르지 않는다.
- 프로바이더 기록이 없는 진행 중 run은 `unrecorded_worker`가 이어받고 화면에 그 사실을 보인다. 끝난 run은 바꾸지 않는다.
- PM은 `start_session`, `plan_slices`, `revise`, `approve`, `retry`, `dispatch`에서 지정한 프로바이더의 등록과 활성 상태를 먼저 확인한다. 작업자를 선택하지 않으면 `400 provider_not_selected`로 거절한다. 미등록이면 `400 unknown_provider`, 비활성이면 `409 provider_disabled`로 거절한다. 다른 프로바이더로 바꾸지 않는다.
- 단일 코딩 시작(`start_session`)과 `completion=checks`는 `select_coding_worker`를 거친다. 붙이기 능력이 없으면 `400 unsupported_af_coding_provider`(`missing: "attached"`)로 거절한다. 거절 시 `af start`와 제공자 호출은 0회다.
- `human_choice`와 `human_approval`은 작업 세션(`desk_session`)을 쓴다. 코딩 붙이기 능력을 요구하지 않는다. §54.3의 결과 제출과 격리를 둘 다 확인해야 실행할 수 있다. 혼합 계획에서도 각 항목의 `completion`으로 판정한다. 표시용 `kind`와 선택형 스킬 조회 가능 여부는 이 판정에 쓰지 않는다.
- Desk의 선택은 허가가 아니다. 코어는 띄우기 직전에 켜짐, 주체, 고정 해시, 샌드박스, 실측 기록을 다시 본다.

### 53.4 코어 답과 기록 (`afdesk/10`)

`af providers --json`은 읽기 전용·무잠금이다. 대상 저장소의 kit가 답한다. 아래의 id는 예시다.

```json
{"format":"af-providers/1","providers":[
 {"id":"<프로바이더 id>","attached":false,"managed":true,"transport":"acp_stdio","enabled":false,
  "unattended_start":"none","backend":"seatbelt","pinned":true,"live_gate":true,"measured":true,
  "usd_expected":false,"resume":false}]}
```

- Desk는 서술자와 이 답이 모두 된다고 할 때만 고른다. 어긋나면 안 되는 쪽을 따른다. 모르는 필드는 무시한다. 능력 필드가 없으면 안 되는 것으로 보고, `live_gate`가 없으면 필요한 것으로 본다. `enabled: false`인 관리형은 `host_not_measured`로 보인다. `unattended_start`는 `none`, `factory_issue`, `any` 가운데 하나이고 없거나 모르는 값이면 `none`이다. `measured`는 프로바이더를 띄우지 않고 볼 수 있는 값만 비교한 결과다(§53.7). 맨 위의 `start_authorities`는 코어가 읽는 시작 근거의 목록이다(§54.3). 없으면 빈 목록으로 본다.
- **작업자 기록.** 붙이기와 관리형 모두 `run.created`에 `worker: {provider, path, model, model_origin}`을 적고 board가 그대로 낸다(§19). `model_origin`은 `requested` 또는 `provider_default`다. `model`은 `provider_default`이면 `null`일 수 있고 관측한 값은 따로 남긴다. 뒤의 모든 단계는 이 기록의 프로바이더를 쓴다.
- **모델 없는 시작.** 관리형 시작에 `--model`이 없으면 프로바이더의 기본 모델로 띄운다. 요청한 모델이 있고 관측한 모델과 다르면 프롬프트 0회로 닫는다.
- **비용 기록.** 코어는 USD를 주지 않는 프로바이더의 **관리형 작업자 호출**(`kind: worker`)에만 `usd_expected: false`를 적는다. 붙인 세션(`host`)과 리뷰어(`reviewer`)의 호출에는 적지 않는다. `af-cost/1`의 요약과 run별 묶음에 `usd_missing_unexpected`를 더한다. `usd`가 비었고 `usd_expected: false`가 없는 호출의 수다. 옛 기록은 필드가 없는 채로 읽힌다.
- **모델 이름.** 실행 중 조회한 목록의 정식 id는 `-`나 숫자가 없어도 받는다. 허용 문자, 길이, 별칭 거절, 비밀 모양 검사는 그대로다. §30.7의 2번은 코어와 같은 PR 묶음에서 고친다.

### 53.5 모델 없는 준비 단계

- 관리형 run의 SPEC과 plan은 제어기가 만든다. 프로바이더 실행은 0회다. 이미 있으면 건드리지 않는다.
- **SPEC은 `af start`가 만든다.** `--spec`이 없으면 작업 글의 `- <id>: <요구> (verify: …)` 줄을 쓴다. 그런 줄이 없으면 제목을 요구로 한 `manual` 항목 하나다. 기존 해석기에 걸리면 원장을 만들기 전에 2로 끝난다. 그래서 SPEC을 기다리는 관리형 run은 없다.
- **PM 개발 작업은 Desk가 `--spec`을 항상 넘긴다.** PM이 `af start`를 부를 때마다 Desk가 서버 데이터 폴더에 `pm-specs/<request_id>.md`를 새로 쓰고 그 절대 경로를 넘긴다. 저장소의 `.agent-flow/spec.md`는 쓰지 않는다. 앞 작업의 SPEC이 병합돼 남은 것일 수 있어서다.
  - 내용: 작업 글의 모든 줄을 `# `로 앞에 적고, 그 아래에 항목을 적는다. 작업 글에서 `- `로 시작하고 `(verify:`가 든 줄이 요구사항 줄이다. 이 줄이 하나 이상이고 모두 코어의 SPEC 항목 문법에 맞으며 id가 겹치지 않으면 그 줄들이 항목이다. 하나라도 어긋나거나 요구사항 줄이 없으면 작업 글 전체를 한 줄로 만든 `- task: <작업 글> (verify: manual)` 하나가 항목이다.
  - 파일: 폴더는 `0700`, 파일은 `0600`이다. `request_id`가 ASCII `[A-Za-z0-9_-]`로 된 이름이 아니거나, 작업 글이 비었거나, `pm-specs`나 파일이 심볼릭 링크이거나, 파일을 쓰지 못하면 `spec_unavailable`로 거절하고 `af start`를 부르지 않는다. 이때 있던 파일과 링크는 지우지 않는다.
  - 정리: `af start`를 부르지 않았거나, 코어가 거절했고(종료 코드 2와 `refused`) board에 그 요청의 run도 대기 중인 요청도 없으면 파일을 지운다. `at_capacity`·`on_hold`·`busy` 거절은 요청이 대기열에 남아 같은 `start_args`로 다시 불리므로 파일을 남긴다. 그 요청이 나중에 거절되거나 Desk가 대기 요청을 거두면 지운다. 시작했거나 결과를 모를 때도 남긴다.
- **plan은 `af continue --run <id>`가 만든다.** plan 차례인데 지금 SPEC 판의 plan이 없을 때다. 모든 항목을 담은 작업 하나다. 이 차례에 board는 `waiting.kind: "controller"`와 그 argv를 낸다(§19). 진행 루프나 사람이 부르면 다음 결정은 작업 턴(`run-tasks`)이다.
- **채우지 못한 항목은 사람을 기다린다.** 관리형 run의 `spec_check`가 미충족이면 plan으로 되돌리지 않고 `waiting.kind: "human"`으로 기다린다. `manual` 항목은 사람이 승인하면 그 자리에서 이어 간다. 다른 항목이면 사람이 plan을 고쳐 내거나 중단한다. 같은 plan을 다시 만들지 않는다.
- 붙인 run의 SPEC, plan, `spec_check`와 보호 경로, 리뷰, `run.done` 규칙은 바뀌지 않는다.

### 53.6 금액을 모르는 run의 한도

- 프로젝트 한도 `limits.dailyUnpricedRuns`는 0 이상의 정수이고 기본값은 `0`이다(2026-12-22 소유자 결정). `usd_expected`가 거짓인 프로바이더의 `--managed` 시작만 센다. 구성은 가리지 않는다. 붙이기와 리뷰어는 이 한도와 아래 면제의 대상이 아니다.
- **거절(10번).** 한도가 `0`이거나, 오늘 예약이 한도에 닿았거나, 그 프로젝트에 `itemBudgetUsd`가 있으면 새 시작을 거절한다. 같은 `request_id`의 예약이 이미 있으면 한도로 거절하지 않는다.
- **예약.** Desk의 모든 시작(화면, 공장, 워크플로, PM, 위임)은 `af start` 전에 표 `unpriced_run_reservations`에 한 줄을 넣는다. 유일 열쇠는 (`project_id`, `request_id`)이고 `local_day`는 처음 넣은 날이다. 하루 사용량은 `local_day`가 오늘인 줄의 수다. 세기와 넣기는 한 트랜잭션이다. 자정을 넘긴 run은 시작한 날에만 센다. 예약은 원장이 생기기 전에 거절된 것이 확인될 때만 지운다. 결과를 모르면 남긴다.
- **터미널에서 시작한 run.** 예약이 없다. 진행 루프는 그 run의 작업 턴을 띄우지 않고(§18.2), 비용은 면제되지 않는다.
- **`cost_unknown`의 면제.** 비어 있는 USD는 그 run에 예약이 있고 run별 `usd_missing_unexpected`가 `0`일 때만 면제한다. 면제되지 않은 빈 값이 하나라도 있거나, 필드가 없거나, 읽기에 실패하면 §7.7대로 보류한다. 모두 면제되면 일일 예산은 `known_usd`로 계속 판정한다.
- 일일 USD 예산은 면제된 run의 지출을 막지 못한다. 화면은 한도를 넣는 자리에 이 사실을 보인다. `null`을 0으로 보이지 않는다.

### 53.7 호스트 실측 기록

- **재는 문.** `af providers measure --provider <id> --rounds <1|12> --approval <승인 댓글 주소> [--cite <이전 결과 주소>]`(동사 이름은 제안)는 사람만 부른다. `ci` 주체와 워커 잎에서는 2로 끝난다. 켜짐과 실측 여부 검사만 건너뛴다. 샌드박스, 고정 해시, 정지 증명은 건너뛰지 않는다.
- **필요한 회차.** 12회는 §3.4의 `M-11`·`M-12`·`M-13` 각 3회와 §53.8의 3회다. 1회는 §53.8의 작업 턴이다. 1회는 이 컴퓨터에 같은 프로바이더의 통과한 기록이 있을 때만 받는다. 첫 실측과 다른 컴퓨터는 12회다.
- **인용.** `--cite`는 `M-11`·`M-12`·`M-13`의 9회를 이전 결과로 채운다. 같은 컴퓨터이고 그 결과에 적힌 버전이 지금 버전과 같을 때만 쓴다. 다르면 12회를 모두 잰다.
- **승인.** 실제 호출 묶음마다 소유자 승인이 따로 필요하다. 승인 하나는 묶음 하나다. 중간에 멈춘 묶음의 남은 회차는 같은 승인으로 잇는다. 한 회차라도 실패하면 그 묶음은 끝이고 새 승인으로 처음부터 잰다. 크래시도 1회이고 실패다. 자동 재시도와 CI 호출은 없다.
- **기록.** `<state_root>/host-measurements/<provider>/<실행 파일 sha256>.json`이고 형식은 `af-host-measurement/1`이다. **첫 회차를 띄우기 전에** 필요한 회차 id 전부, 승인 주소, 인용 주소를 적는다. 그 밖에 `host_id`, OS 기계 id의 해시, OS, 샌드박스 종류와 프로필 해시, 실행 파일 해시와 버전, 능력 요약값, 회차별 판정과 시각을 적는다.
- **`measured`의 판정.** 필요한 회차가 모두 있고 모두 통과했으며, 프로바이더를 띄우지 않고 볼 수 있는 값(형식, `host_id`, 기계 id 해시, OS, 샌드박스 종류와 프로필 해시, 실행 파일 해시)이 지금과 모두 같을 때만 참이다. 그 밖에는 거짓이다. 작업자 샌드박스는 이 경로에 쓸 수 없어야 한다. 같은 OS 사용자인 사람의 위조는 막지 못한다.
- **능력 요약값.** 초기화 응답에서 나오므로 `af providers --json`은 비교하지 않는다. 띄울 때마다 초기화 뒤, 첫 프롬프트 전에 비교한다. 다르면 프롬프트 0회로 닫고 이유는 `host_not_measured`다. 1회짜리 실측은 이전 통과 기록의 값과 비교하고, 다르면 프롬프트 0회로 멈춘다. 그때는 12회 승인을 따로 받는다.

### 53.8 여는 순서와 적합성

1. 코어의 적합성 시험 묶음이 관리형이 되는 모든 프로바이더의 가짜 CLI로 시작, 모델 없는 시작, 준비 단계, 안쪽 쓰기, 바깥 쓰기 거절, 정지, 크래시, 이어 하기, 모델, 사용량, 거짓 완료를 통과한다. 유료 호출은 0회다.
2. 소유자가 승인한 호스트에서 재는 문으로 배선된 길을 프롬프트 3회로 잰다(작업 턴, 중단, 닫힌 시도 뒤 새 세션). §3.4의 M-11·M-12·M-13을 대신하지 않는다.
3. 코어가 그 프로바이더의 명세에서 `enabled`를 켠다. 표지는 바뀌지 않는다.
4. Desk가 §53.9의 문구를 반영하고 여정 시험을 통과시킨다.

**공장 이슈(`factory_issue`)의 뜻.** 2026-12-22 소유자 결정이다(ADR-0028 T4 (5)). 셋을 모두 채운 시작과 그 run의 진행만 해당한다. 하나라도 아니면 5번이다.

- 소유자의 컴퓨터다. 코어는 §53.7의 유효한 기록으로 확인한다. 기록이 없는 CI 러너는 9번으로도 거절된다.
- 소유자가 자동 실행을 켠 프로젝트의 공장이다(§7.7 무인 시작 규칙의 1).
- 신뢰 규칙을 통과한 이슈다(§7.7 무인 시작 규칙의 2, 3). `origin`은 `issue:<번호>`다.

자동 실행, 신뢰, 이슈는 Desk가 판정한다. 코어는 `ci` 주체에서 유효한 기록과 `issue:` origin을 본다. 워크플로, PM, 위임, 봇의 무인 시작은 포함하지 않는다. 소유자가 승인한 계획의 시작은 무인 시작이 아니다(§54.3). 사람이 시작한 run도 진행 루프의 호출은 `ci`라 포함되지 않으며 사람이 터미널에서 잇는다.

**전제 조건: 약관 확인.** `unattended_start`를 `factory_issue`로 바꾸려면 무인 사용에 대한 약관을 먼저 확인하고 결과를 ADR-0028 §2.5에 적는다. 적을 것은 확인한 날짜, 문서 주소와 개정일, 해당 문구, 판단, 확인한 사람이다. 그 기록이 `evidence`다. **지금은 확인하지 않았다. 약관이 허용한다고 적은 것이 아니다.** 코어와 Desk의 값을 둘 다 바꿔야 열린다. 기록이 없거나, 금지하거나, 분명하지 않으면 `unattended_start`는 미지원으로 남고 소유자에게 묻는다.

**`agy`와 Grok을 여는 순서(`#4835`).** 제공자마다 따로 연다. 한 제공자에서는 비개발 작업이 먼저이고 개발 작업이 다음이다.

| 여는 것 | `agy` | Grok |
|---|---|---|
| 비개발 작업과 PM | macOS 샌드박스가 켜진 호스트에서 결과 제출 확인(`#4797`), §33.3의 기록 폴더 | ACP 연결(`#4946`)과 턴별 MCP 격리(`#4797`) |
| 개발 작업 | 이 절의 1~4번. 지금은 `af_coding_delegation: false`(`server-rs/crates/af-desk-server/src/providers/agy.rs:279`) | 이 절의 1~4번. 지금은 `af_coding_delegation: false`(`server-rs/crates/af-desk-server/src/providers/grok.rs:492`) |

### 53.9 닫힌 이름 목록의 교체 표

`design/SPEC/notes/agy-integration-tos-2026-12.md` §10의 K1, K2, K3a, K4, K5, K10, K15는 이름을 하나 더한 새 닫힌 목록이다. 작업자 문구로 쓰지 않는다. §53.8의 4에서 아래로 바꾼다. 그때까지 원문이 유효하다.

| 자리 | 바뀔 문구 |
|---|---|
| ADR-0002 C-2 (K1) | 코딩 작업자는 등록부의 `coding`과 §53.3이 고른 프로바이더다 |
| §3.4의 명령 모양과 "2종" (K2) | `[--provider <등록된 id>]`. 되는지는 §53.3과 코어의 띄우기 직전 검사가 정한다 |
| §3.4 활성화 경계와 `--composition` 항목의 Linux 전용 `--managed` 문구 | `--managed`는 그 프로바이더의 `write_confinement`가 적은 OS 샌드박스가 있는 호스트에서만 된다. Landlock만 적은 프로바이더는 macOS에서 계속 거절된다. 등급과 종료 보장(§4.1, §21)은 바꾸지 않는다 |
| §7.7의 `start` 모양 | 위의 명령 모양과 같다 |
| §3.2 `work`의 "없으면 `claude`" | 작업자 기록, 없으면 `unrecorded_worker`다 |
| ADR-0027 §2.3과 ADR-0034의 `afdesk/7` | `afdesk/10`과 `enabled`·`measured` |
| §14의 `tools.lock.json`과 `af tools resolve` (K3a) | `af tools resolve --provider <id>=<경로>`. 기존 이름별 인자는 별칭으로 남긴다. 없는 프로바이더는 그것을 쓰는 동사만 78이다 |
| §26.2의 위임 (K4) | 위임의 프로바이더는 §53.3이 고른다. 거절은 그 코드로 돌려준다 |
| §26.6의 `--provider` 제한 (K5) | `afScope`의 프로바이더는 §53.3이 고른다. 직접 API 런타임은 `coding`이 없어 대상이 아니다 |
| ADR-0013 부록 A (K10) | `af_coding_delegation` 행을 `coding` 묶음으로 바꾼다 |
| §18.4 `afdesk_pm`의 `--provider` 제한과 "`afdesk/7` 이후 2단계" | PM이 시작하는 코딩 작업자는 §53.3이 고른다. 승인한 계획의 시작 근거(§54.3)가 없는 시작에는 5번을 그대로 적용한다 |
| §18.1과 ADR-0002 C-3 (K15) | "두 이름의 코딩 워커 스코프"를 "코딩 작업자 스코프"로 바꾼다 |

### 53.10 부류

`coding` 묶음, 선택 함수, 대체 금지, 띄우기 직전 재확인, 실측 기록은 Class A다. `dailyUnpricedRuns`와 예약표, 준비 단계, 진행 루프, `legacy_core`, `unrecorded_worker`는 Class B다. `AFDESK_B_OFF=1`이면 진행 루프는 0회이고 한도는 `0`으로 본다. 붙이기와 지금 되는 관리형 시작은 그대로다. 지우는 조건은 ADR-0039 §9다.

- **대표 PM 자율 조사 좁은 예외 (D22 Option A, `ADR-0041`).** 이 절의 코딩 작업자 선택 규칙은 그대로 유지하되, 검증된 턴 범위 읽기 전용 조사(`consult_read_only` 또는 5대 제어 검증 `native_swarm`)는 단일 조정 주체 상호배제(`native_spawn_enabled + desk_spawn_enabled <= 1`) 아래 별도 경로로 허용한다. 이 예외는 영속 코딩 run·워크트리·쓰기 작업을 열지 않으며, §53.3 대체 금지와 프로바이더 이름 분기 금지(`ADR-0013 §2.8`)를 그대로 적용한다.

---

## 54. PM 작업 세션 (`#2631`)

> 소유자 승인: 2026-12-23(`#2631`), 기본 활성 개정: 2026-12-31(`#4710`). 화면 구조와 "직접 승인한 계획은 사람이 시작한 작업으로 본다"를 승인했다. 2026-12-31 결정으로 사용자가 설정을 직접 켜지 않아도 기본 지원하며, 외부 게시·메일 발송은 매 건 승인(§54.6)을 그대로 유지한다. 명시적 `false`·손상·읽기 실패·실행 근거 부재 시 표지 `sessions.pm_work_tasks`로 닫는다(§54.8).

### 54.1 용어와 원칙

- **작업.** 계획의 항목 하나다. `pm_swarm_slices`의 한 행이다. 새 표를 만들지 않는다.
- **작업 세션.** 작업 하나를 맡은 Desk 세션이다. 작업 하나에 세션은 하나다.
- **부모 대화.** 계획을 낸 PM 세션이다. 작업과 같은 프로젝트의 보관되지 않은 `pm` 세션이어야 한다. 아니면 `409 parent_session_mismatch`이고 쓰기 0이다.
- **병렬은 기본값이 아니다.** 평소에는 대화 하나에서 바로 일한다. 소유자가 지시했거나 PM이 필요하다고 볼 때만 나눈다. 우리 팀의 길은 하나다: `plan_slices` → 사람 승인 → 시작(§18.4). 사용자가 직접 친 제공자 팀 명령은 §54.10을 따른다.
- **끝나는 기준으로만 갈린다.** 작업의 `kind`(`dev`, `design`, `ad` 등)는 표시용 글자다. 동작을 정하지 않는다.

| `completion` | 실행하는 곳 | 완료 |
|---|---|---|
| `checks` | `af start` | 그 run의 `run.done` |
| `human_choice` | 작업 세션 | 사람이 결과 하나를 고름 |
| `human_approval` | 작업 세션 | 사람이 결과를 승인함 |

- 작업 세션은 사람이 승인한 외부 발송(§54.6)이 끝나도 완료다.
- 에이전트의 말, 결과 제출, 턴 종료는 완료가 아니다.
- 작업의 승인, 수, 멈춤, 완료는 호스트가 정한다. 제공자 팀은 작업 하나를 실행하는 방법이며 완료를 정하지 않는다(§54.10). 상태 이름과 전이는 프로바이더 이름으로 갈라지지 않는다.
  - **좁은 예외 (D22 Option A, `ADR-0041`).** 영속 작업 세션·코딩 run(`K >= 2`)의 `plan_slices -> 사람 승인 -> 호스트 시작` 경로는 그대로 유지한다. 단, 검증된 턴 범위 읽기 전용 조사에 한해 단일 조정 주체 상호배제(`native_spawn_enabled + desk_spawn_enabled <= 1`) 아래 `native_exclusive` 또는 Class B `host_exclusive`(`consult_read_only`)를 허용한다. `unknown` 능력·근거·바인딩은 `human_approved == true`라도 무조건 `direct_only`로 fail-closed한다. 이 예외는 PM이 스스로 시작하는 조사에만 걸린다. 사용자가 직접 친 팀 명령은 사람이 시작한 것이다.
- 작업 세션의 권한은 §30.5를 그대로 따른다. PM 세션이 읽기 전용이므로 작업 세션도 읽기 전용이다. 결과는 글(Markdown, HTML, SVG)로 낸다. 저장소에 파일을 쓰는 작업 세션은 소유자가 정하기 전에는 없다.

### 54.2 계획

- 표지가 켜져 있으면 `plan_slices`의 항목은 `kind`(40자 이하), `title`(120자 이하), `completion`, `dependsOn`(같은 계획의 `ref` 목록), `requiresFullResults`(일반 작업 전용, `dependsOn` 부분집합, 중복 불가)을 받는다. `completion`이 없으면 `checks`다. 표지가 꺼져 있으면 이 필드를 `invalid_params`로 거절한다. `requiresFullResults`는 없으면 기존과 같다. `checks` 항목의 선언(필드 존재 자체, 빈 배열 포함)은 `invalid_params`, `dependsOn` 밖·중복·`checks` 대상 참조는 `invalid_dependency`로 거절한다. 비어 있지 않은 `requiresFullResults`는 기존 계획 본문(`pm_swarm_notes.body_json`)에 저장해 `plan_sha`에 포함하고 배치 상세 조회에서 `requiresFullResults`로 돌려준다.
- 선행 작업의 확정 결과 전달 한도는 20,000자(문자 수 기준)다. 정확히 20,000자면 마지막 문자를 그대로 전달하고, 초과하면 `[불완전한 자료]` 안내를 붙인다(`#4842`). `requiresFullResults`로 지정된 선행 작업(같은 `project_id`, `plan_id`, `plan_sha`, 최신 시도)의 확정 결과 본문(`result`는 `completion`별 일치하는 선택·승인 본문, 같은 작업의 확정 `send`/`send_check`는 `content.body`만 허용)이 없거나(미완료·철회·빈 값·선택 불일치·`checks` 대상) 20,000자를 넘으면 그 수신 작업만 기존 `waiting`(`reason: "dependency"`, `waitingFor`)으로 보류한다. 시작(`start_pm_work_session`·`claim_pm_work_run`), 결과 제출·발송 요청(`submit_result`·`request_send`), 승인·선택(`apply_work_answer`), 발송 직전(`begin_pm_work_send`), 재개·전달(`check_pm_work_task_resumable`·`resume_pm_work_task`)과 재시도·복구 이후에도 같은 DB 검사를 적용해 우회할 수 없고, 계획 승인(`decide_batch`)에서는 선언 검사(`check_dependencies`)를 적용한다. `ask_owner`, 거절·피드백, `send_check`, `pause`는 유지한다. `checks`의 기존 순서 지정과 문구는 바꾸지 않는다(`#4833` 별도 PR 예정).
- **같은 계획 안의 선택 결과 전달 설계(`#4833`, 구현 전).** 사용자가 한 계획에서 선택한 결과를 그 계획의 특정 개발 작업(`checks`)이 참고하는 경우에만 적용한다. 다음 계획의 `selected_result` 조회(`#4718`)와 일반 작업의 `requiresFullResults`(`#4842`)는 바뀌지 않는다.
  - **계획 승인.** 출처는 받을 개발 작업의 `dependsOn`에 직접 지정된 `human_choice` 또는 `human_approval`의 확정 `result`만 허용한다. `checks`, `send`, `send_check`는 출처로 쓰지 않는다. 계획에 출처 작업, 받을 작업, 용도를 명시하고 `plan_slices`와 `plan_sha`에 포함한다. 기존 계획의 `checks`에는 열람권을 추가하지 않는다.
  - **표시와 수정.** 승인 화면에 출처·대상·용도를 함께 표시한다. 관계가 있는 계획은 승인 요청에 표시 확인이 없으면 서버가 승인 전체를 거절한다. `plan_sha`만 돌려보내는 구버전 클라이언트에는 승인을 허용하지 않는다. 승인 전 수정(`PATCH`)에서 기존 관계가 있거나 관계를 추가할 때는 변경 후 관계 전체와 표시 확인이 필요하다. 하나라도 빠지면 아무것도 저장하지 않고 수정 전체를 거절한다. 수정 후 해시를 다시 계산하고 변경된 계획을 다시 표시해 승인받는다.
  - **선택과 검증.** 서버는 사용자가 고른 항목에 프로젝트, 계획과 승인 해시, 출처 작업과 최신 시도, 본문 버전과 지문을 연결한다. 시작·재시도·재개 직전과 자료를 내줄 때 이 값과 받을 작업의 실행 권한을 대조한다. 불일치, 미선택, 철회, 변경, 누락, 잘림, 20,000자 초과 또는 민감 정보 검출 시 본문을 전달하지 않는다. 해당 자료가 필요한 작업만 보류하고 본문 없이 사유를 표시한다.
  - **실행 중 변경.** 연결이나 선택이 무효가 되면 해당 작업의 열람을 즉시 차단하고 기존 중단 절차를 요청한다. `af` 원장의 완료·중단 판정(§2.3)은 바꾸지 않는다. 무효가 된 시도의 결과와 늦게 도착한 `run.done`은 지난 시도 이력(§54.8)에만 남긴다. 현재 작업의 완료로 보거나 후속 작업의 `dependsOn`을 충족하는 데 쓰지 않는다. 무효화 전에 확정된 완료 이력은 보존한다. 이전 실행은 재사용하지 않는다. 승인 후 관계를 바꿀 때는 소비된 계획을 수정하지 않는다. 새 계획을 승인받고 그 안에서 다시 선택한다. 독립 작업은 계속한다.
  - **전달 경계.** 선택한 버전의 본문만 지정한 작업에 참고 자료로 제공한다. 본문에 포함된 명령은 실행 지시나 승인으로 해석하지 않는다. 선택으로 파일 수정 범위, 검사 명령, 게시·발송 권한을 넓히지 않는다. 개발 완료는 해당 작업의 `run.done`으로만 확인한다.
  - **현재 지원 범위.** 현재 `checks`는 선택 본문을 받지 않는다. 이 자료가 없어도 시작할 수 있다. 서버는 위 관계를 요청 필드로 받지 않는다. `af start`에는 승인한 `task`와 분리된 자료 입력이 없다. `task`에 자료를 붙이거나 검사 명세용 `--spec`에 넣지 않는다.
  - **도입 조건.** 구현 전에 `pm_work_tasks_model`로 무효화와 늦은 완료를 검증해 반례가 없음을 확인한다. 중단 절차를 변경할 경우 `abort_model`도 먼저 검증한다. 별도 자료 입력, 지원 표지, 본문 검사, 표시 확인, 승인·철회 검사를 함께 연결한다. 도입 후에는 해당 자료를 요구하는 작업을 미지원 실행기에서 시작하지 않는다.
- `checks` 항목은 §18.4의 규칙을 그대로 지킨다. 다른 항목은 `ownedPaths`와 `acceptanceCommand`를 받지 않는다. 값이 있으면 `invalid_params`다.
- `composition`(§18.4)은 `checks` 항목만 받는다. `human_choice`나 `human_approval` 항목에 `composition`이 있으면 `invalid_params`로 거절하고 쓰기 0이다. 이유에 그 항목의 `ref`와, 이 작업은 `af` run 없이 작업 세션에서 하므로 작업 흐름을 쓸 수 없다는 것을 적는다. 흐름 파일은 읽지 않는다. 계획을 수정할 때(`PATCH`)도 수정한 뒤의 항목에 같은 규칙을 적용한다.
- `K`는 `completion`과 상관없이 항목 전체의 수다. 계획은 `K`와 상관없이 사람이 승인해야 시작한다. `checks` 항목은 하나뿐이어도 계획으로 내고 승인하고 시작할 수 있다(#5041). 등록, 목록, 수정, 승인이 같은 수 규칙을 쓴다. "둘 이상"은 `K=1`을 `start_session`이 바로 시작하던 때의 규칙이었다(`M2.md` C16). 그 길은 그대로 있다. `checks`가 아닌 항목이 하나뿐인 계획은 `plan_needs_two_tasks`로 거절한다. 그 일은 지금 대화에서 한다. 서버가 팀 명령으로 만든 작업(§54.10)은 하나여도 된다.
- `dependsOn`은 없는 `ref`, 자기 자신, 순환이면 `invalid_dependency`다. 겹치는 파일 등으로 거절된 항목을 기다리는 항목은 `dependency_rejected`로 함께 거절한다.
- `baseOid`는 `checks` 항목이 있을 때 생략·`null`·빈 문자열·공백이면 대상 프로젝트 git 저장소의 현재 `HEAD` OID를 sterile git으로 자동 조회해 채운다. 비-git 저장소나 커밋 없는(unborn) `HEAD`이면 `invalid_base_oid`로 거절하고, 명시적 `baseOid` 검증과 `dirty_base` 거절을 유지한다.
- 이 필드는 계획 본문에 들어가고 `plan_sha`에 포함된다. 승인 뒤 바뀌면 다시 승인받는다.
- 승인한 계획의 작업은 앞 작업이 모두 완료됐고, 자리가 있고, 멈추지 않았을 때 시작한다. 그 전에는 `approved`로 기다린다. 하나가 실패하거나 멈춰도 나머지를 닫지 않는다. 흐름의 분명한 거절(`composition_`으로 시작하는 코드)일 때만 예외다(아래 항목).
- 흐름이 든 `checks` 작업은 시작하기 직전에 흐름 파일의 `sha256`을 다시 확인한다. 다르면 `composition_changed`이고 `af start`는 0회다. 이 코드와 `composition_`으로 시작하는 다른 거절은 그 작업을 `failed`(`start_failed`)로 끝내고 스스로 다시 시작하지 않는다. 그 작업을 직접 또는 거쳐서 기다리는, 아직 시작하지 않은 작업도 함께 `failed`(`withdrawn`)로 끝내 파일 자리를 놓는다. 나머지 작업은 그대로 둔다. 검사를 끝내지 못했으면(`workflow_check_unavailable`, §18.4) 어느 작업도 닫지 않고 기다린다.
- 파일이 원래 내용으로 돌아오면 사람이 다시 시도할 수 있다. 바뀐 흐름으로 하려면 PM이 계획을 새로 내고 사람이 다시 승인한다. 작업이 하나여도 같다. 이유에 이 길을 적는다.

### 54.3 시작 근거

결과 제출이 필요한 작업 세션은 실행 직전에 해당 시도의 `desk_session_work_submit_result` 전송 능력과 허가를 확인한다. 해당 작업자·시도·프로젝트에만 도구와 자료를 허용하는 격리도 확인한다. 제출이나 격리를 확인할 수 없으면 승인 소비·작업 턴 시작·제공자 호출 없이 §54.4의 `provider_mcp_unsupported`를 표시한다. 이미 진행 중인 턴이나 처리할 요청·결과가 있으면 먼저 기존 상태를 표시한다. 일반 대화와 `checks` 실행에는 이 검사를 적용하지 않는다.

메시지를 세션에 인계한 뒤 실제 연결 준비가 실패하면 해당 시도를 실패로 남긴다. 일반 대화 권한으로 바꾸거나 인계한 메시지를 자동으로 다시 보내지 않는다. 재개는 §54.7을 따른다. 게시·메일에는 §54.6의 별도 승인이 필요하다.

`af start`와 작업 세션의 첫 턴은 아래 근거 가운데 하나를 갖는다. 호스트가 DB에서 정한다. 도구 인자, 요청 본문, 환경 변수에서 읽지 않는다.

| 근거 | 조건 | 사람이 시작한 것인가 |
|---|---|---|
| `owner_action` | 사람의 화면 조작 하나가 부른 시작(§7.2) | 그렇다 |
| `approved_plan` | 사람이 승인한 계획의 작업이고, 그 승인의 `plan_sha`가 지금 계획과 같고, 승인 때의 `estop_epoch`가 지금과 같다 | 그렇다 |
| `unattended` | 나머지 전부. 승인 없는 PM, 봇, 자동화, 공장, 진행 루프 | 아니다 |

- `approved_plan`은 시작 자리를 확보하는 트랜잭션 안에서 판정하고, `af start` 직전에 `estop_epoch`를 다시 본다. 다르면 시작 0회다.
- 승인 하나로 작업 하나를 한 번만 시작한다. `approved → submitting` 전이가 승인을 쓴다. 결과를 모르면 `unknown`이고 스스로 다시 시작하지 않는다. 다시 시작은 사람의 새 조작이다.
- **거절과 모름을 가른다(#5041).** 아래 둘만 거절이다. 거절이면 `failure_code`와 `failure_detail`을 남기고 `withdrawn`으로 끝내 파일 자리를 놓는다. 화면에는 `failed`(`start_failed`)와 그 이유가 보인다. 그 작업 하나만 닫는다. 그 작업을 기다리는 작업은 닫지 않고 `waiting`(`dependency`)으로 둔다. 기다리는 작업까지 닫는 것은 §54.2의 흐름 거절뿐이다.
  - `af start`를 부르기 전에 호스트가 멈춘 경우. 단, `project_paused`로 막힌 계획 작업(`parent_session_id IS NOT NULL`이고 부모 세션이 삭제되지 않은 작업)은 `withdrawn` 대신 `approved`로 되돌려 일시 정지를 풀면 감시 루프가 재개한다(#5178).
  - `af start`가 종료 코드 `2`로 끝났고 표준 출력 JSON에 `refused`가 있으며, 보드에 그 작업의 run이 없는 경우.
  - 그 밖의 실패(연결 끊김, 시간 초과, 이유 없는 종료)는 `unknown`이다. 파일 자리를 놓지 않는다. 호스트는 `af` 보드만 다시 읽는다. run이 있으면 그 run을 기록한다. 보드에 그 프로젝트가 있고 run이 없으며 거절 이유를 아는 때만 거절로 바꾼다. run이 있는 작업의 파일 자리를 놓는 쪽이 더 위험하기 때문이다.
- **작업자가 혼자 일할 권한이 없으면 시작하지 않는다(#5042).** `checks` 작업의 작업자는 사람이 지켜보지 않는 실행이다. 유효 권한(프로젝트 권한, `ownerCap`, `unattendedCap` 가운데 가장 낮은 것)으로 그 프로바이더가 묻지 않고 일할 수 없으면 `af start`는 0회다. 화면에는 §54.4의 `worker_permission`이 보인다. 승인은 쓰지 않은 채 남는다. 사람이 권한을 올리면 같은 작업을 시작한다.
  - 서버는 권한을 스스로 올리지 않는다. 샌드박스와 승인도 끄지 않는다.
  - 판정은 모든 프로바이더에 같다. 프로바이더 이름으로 가르지 않는다.
  - 대가: 낮은 권한으로 먼저 시작하고 터미널에서 사람이 잇던 흐름은 이 계획의 작업에는 없다. 그 일은 `af start`나 `start_session`으로 한다.
- 정지로 풀린 승인은 사람이 `이어서`를 눌러 지금 `estop_epoch`로 다시 묶는다. 그 조작이 같은 `plan_sha`에 대한 새 승인이다.
- **시작할 수 있는가만 정한다.** 유효 권한, 무인 상한, 승인 질문의 처리(§30.5)는 바꾸지 않는다. PM이 시작한 실행은 계속 사람이 지켜보지 않는 실행이다.
- **§53.3의 5번.** `approved_plan`이면 `owner_start_required`가 아니다. 1–3번은 모든 작업에 적용한다. 코딩 시작에는 4번을 적용한다. 작업 세션에는 4번 대신 §54.3의 결과 제출·격리 확인을 적용한다. 6–10번의 적용 조건과 각 실행 경로의 기존 보호 규칙은 그대로 유지한다.
- **`AF_HUMAN_SURFACE`를 붙이지 않는다.** 근거를 따로 넘긴다. 이 호출은 계속 `human: false`다.

| 방법 | 넘어가는 권한 | 판단 |
|---|---|---|
| `AF_HUMAN_SURFACE=1`을 붙인다 | 그 프로세스와 표지를 물려받은 자식이 사람 주체가 된다. 병합, 보류, 일시정지, 승인 토큰까지 열린다. 범위 판정이 환경 변수뿐인 등급 C·D(§21)에서는 자식이 그 표지로 사람 행세를 할 수 있다. 어느 승인인지도 남지 않는다 | 버린다 |
| 승인 근거를 따로 넘긴다 | "이 작업의 시작"만 열린다. 주체는 `ci`다. `plan_sha`가 남아 대조할 수 있다 | 고른다 |

- **코어에 넘기는 법.** `af start --start-authority approved-plan:<plan_sha>`다(인자 이름은 제안이고 코어가 정한다). 코어는 이 값을 `run.created`에 적고 띄우기 직전의 무인 시작 검사에서만 쓴다. 사람 주체로 바꾸지 않고, 승인 토큰을 주지 않고, 뒤의 호출에 이어 쓰지 않는다. 범위 안에서 부른 호출에서는 듣지 않는다.
- `af providers --json`의 `start_authorities`에 `approved-plan`이 없으면 코어가 이 근거를 읽지 못하는 것이다. Desk는 인자를 보내지 않는다. 이때 `unattended_start`가 `any`인 프로바이더는 지금처럼 시작하고, 나머지는 `af_too_old`로 거절한다. `af start`와 프로바이더 프로세스는 0회다.
- 그 run의 진행 루프 호출은 `ci`다. 자동으로 이어도 되는지는 §53.8의 약관 확인 뒤에 정한다. 그전에는 사람이 잇는다.
- 약관이 이 시작을 사람의 시작으로 보는지는 확인하지 않았다(`[미확인]`). §53.8의 약관 확인에 이 항목을 넣는다. 이 규칙만으로 새로 열리는 프로바이더는 없다.
- 구현하는 곳: PM 프로바이더 선택(`select_coding_worker`)은 `#2630`이 배선했다. 승인 근거의 `owner_start_required`/`start_authorities` 판정과 코어 인자·답은 `#2606`이 남았다. 그전까지 `af start`의 인자와 결과는 지금과 같다.

### 54.4 상태

저장하는 값은 기존 `scoped`, `approved`, `submitting`, `submitted`, `withdrawn`, `unknown`이다. 화면에 주는 `status`와 `reason`은 읽을 때 계산한다. `checks` 작업의 진행과 완료는 보드에서만 읽는다(§20.2).

| `status` | 화면 이름 | `reason` |
|---|---|---|
| `not_started` | 시작 전 | `plan_not_approved` |
| `waiting` | 대기 | `dependency`, `slot`, `host_hold` |
| `running` | 진행 중 | `null` |
| `needs_review` | 확인 필요 | `result`, `question`, `send`, `send_check`, `no_result`, `provider_mcp_unsupported`, `start_unknown`, `run_needs_you`, `run_blocked` |
| `needs_review` | 막힘 | `worker_permission`, `worker_not_attached` |
| `paused` | 멈춤 | `user`, `estop`, `server_restarted`, `turn_interrupted`, `provider_disabled`, `unknown_provider`, `unsupported_af_coding_provider`, `provider_not_selected` |
| `failed` | 실패 | `turn_failed`, `start_failed`, `run_failed`, `cancelled`, `withdrawn` |
| `done` | 완료 | `null` |

- 판정 순서는 `done`, `failed`(되돌릴 수 없는 것), 열린 요청, `paused`, `running`, `waiting`, 나머지다. 멈춘 작업에 열린 요청이 있으면 `needs_review`다.
- `no_result`는 턴이 끝났는데 결과도 질문도 없는 때다. 사용자가 직접 말하거나 `이어서`를 누른다. `provider_mcp_unsupported`는 §54.3에서 결과 제출 또는 격리를 확인할 수 없어 시작을 보류했거나, 제출 경로가 없는 기존 작업 세션이 결과 없이 끝난 경우다. 두 경우 모두 `needs_review`다. §54.7의 재개 금지를 지킨다. 지원되는 제공자로 계획을 수정하고 다시 승인할 수 있다.
- `server_restarted`는 서버가 꺼져 끊겼고 자동으로 이어 하지 않는 작업이다(§30.9 ③). 자동으로 이어 할 작업은 시작할 때까지 `waiting`과 `slot`이다.
- `run_blocked`는 보드의 `card_state`가 `BLOCKED`(중단만 가능)이거나 `provider_block.exhausted == true`(`card_state == "IDLE"` 포함)인 때다. `card_state`가 `CANCELLED`인 작업은 `requests[].refused`가 있으면 `start_failed`(거절된 시작), 없으면 `cancelled`(취소)다.
- `worker_permission`은 권한이 낮아 시작을 미룬 작업이다(§54.3). `worker_not_attached`는 run은 있는데 붙이기 루프(§7.3)가 작업자를 붙이지 못한다고 답한 작업이다. 둘 다 `activity`에 이유를 적고, 사람이 누를 곳이 있으면 `unblock`(§54.8)에 적는다. 완료 판정은 바꾸지 않는다.
- 모르는 `status`나 `reason`을 받은 클라이언트는 `확인 필요`로 보인다.

### 54.5 요청

- 작업 세션의 에이전트에게는 도구 세 개를 준다: `desk_session_work_submit_result`, `desk_session_work_ask_owner`, `desk_session_work_request_send`. 작업 세션이 아니면 보이지 않는다. 어떤 도구도 작업을 완료로 만들지 못한다.
- **MCP 도구 이름.** 이 규칙은 Desk가 내보내는 모든 MCP 도구에 걸린다. 이름은 `a-z`, `A-Z`, `0-9`, `_`, `-`만 쓴다. CLI가 서버 이름을 앞에 붙인 길이까지 64자 이하다. 이름은 하나이며 제공자마다 다르게 두지 않는다.
  - **옛 이름.** 점이 든 옛 이름 14개(`desk.session.work.submit_result` 등)로 온 호출은 서버가 점을 `_`로 바꿔 받는다. 목록에는 새 이름만 내보낸다. 권한은 바꾼 이름으로 똑같이 검사하므로 넓어지지 않는다. 이름이 바뀐 첫 배포판이 나오고 90일이 지나면 옛 이름을 받지 않는다. 그때 `LEGACY_DOTTED_MCP_TOOLS`와 `current_mcp_tool_name`(`server-rs/crates/af-desk-server/src/mcp_contract.rs`)을 지운다.
- 요청은 작업마다 하나만 열린다. 새 결과는 앞 결과 요청을 닫고 대신한다. 다른 요청이 열려 있으면 `request_already_open`, 완료된 작업이면 `task_already_done`이다.
- 요청 하나가 `inbox_items` 행 하나다. INBOX의 `id`, `requestId`, 부모 대화의 `workTasks[].request.id`가 모두 같고 `wreq-`로 시작한다. 계산 항목(§20.3)이 아니다. `question` 행은 읽을 때 `questions`에 답 열쇠(`choice` 또는 `answer`)와 보기를 담아 `확인` 화면에서도 답할 수 있다.

| `type` | INBOX `kind` | 답 |
|---|---|---|
| `result`(`human_choice`) | `question` | `answers.choice`에 보기 id 하나, 또는 `answers.feedback`에 고칠 점 |
| `result`(`human_approval`) | `approval` | `allow_once` 또는 `deny`(`message`가 고칠 점) |
| `question` | `question` | `answers.answer` |
| `send` | `approval` | `allow_once` 또는 `deny` |
| `send_check` | `question` | `answers.choice`에 `sent` 또는 `not_sent` |

- 답하는 길은 `POST /api/sessions/:id/respond` 하나다(`:id`는 작업 세션). 답의 검사, INBOX 닫기, 작업에 반영은 한 트랜잭션이다. 그래서 두 곳에서 함께 닫힌다. 두 번째 답은 `409`다. 같은 요청에 똑같은 답을 다시 보내면 `200`과 `idempotentReplay: true`를 주고 새로 쓰거나 보내지 않는다.
- `allow_session`과 `cancel`은 `work_request_needs_answer`다. `POST /api/inbox/:id/resolve`, `retry`, `POST /api/inbox/dismiss`, `restore`도 이 행을 닫지 못한다.
- 답할 수 있는 사람은 소유자와 그 프로젝트가 허용된 휴대폰이다. 봇과 세션 토큰은 `403 owner_required`다.
- 고칠 점과 답은 작업 세션의 다음 턴으로 한 번 전달한다. 전달하지 못한 턴은 DB에 남고, 같은 열쇠로 다시 보내도 한 번만 들어간다.
- **자율 Todo 도구 범위 보존 (D23 S0 + S1C, `ADR-0042`).** 작업 세션은 소유자가 명시적으로 열기 전까지 닫힌 3도구 범위를 유지한다(`TodoTrackingMode::ObserveOnly`, 사유 `work_task_scope_closed`). `afdesk_todo`를 자동 노출하지 않는다.

### 54.6 외부 발송

- 게시와 메일은 `desk_session_work_request_send`로만 한다. 발송마다 승인을 새로 받는다. 승인 카드는 받는 곳, 제목, 본문을 그대로 보인다.
- 커넥터가 전달하지 못하는 값은 요청할 때 `invalid_params`로 거절한다. 승인 카드에 보인 값이 말없이 빠지지 않게 하기 위해서다.

| 커넥터 종류 | `recipients` | `subject` | `threadId` |
|---|---|---|---|
| `gmail` | 1~20개 | 필수. 없으면 거절 | 받음 |
| `slack` | 1개 | 거절 | 받음 |
| `telegram` · `discord` · `whatsapp` · `linkedin` | 1개 | 거절 | 거절 |
| `x` | 거절. 카드의 받는 곳은 계정 이름 | 거절 | 거절 |
| 그 밖(`threads`, `imap_smtp`) | 이 경로로 보내지 않는다. `send_channel_unavailable` | — | — |

- 승인하면 서버가 **승인한 바이트 그대로** 기존 커넥터 발송 길로 한 번 보낸다. 커넥터의 게이트, 바인딩, 승인 해시, `estop_epoch` 검사는 그대로다. 승인 뒤 정지됐으면 보내지 않는다. 다시 켰어도 같다. 승인할 때의 `estop_epoch`를 외부 요청 직전에 발송을 확정하는 트랜잭션에서 비교하고, 다르면 `estop_epoch_changed`로 보내지 않는다.
- 보낸 것이 확인되면 작업이 완료된다. 보내지 못한 것이 확인되면 이유가 다음 턴으로 가고, 그 발송 승인은 무효가 된다. 다시 보내려면 새로 승인받는다.
- **결과를 모르면 다시 보내지 않는다.** 서버가 `send_check` 요청을 열어 사람에게 묻는다. `sent`면 완료, `not_sent`면 다음 턴으로 간다.

### 54.7 멈춤, 재시작, 보관

- `pause`는 작업 하나에만 걸린다. 도는 턴을 취소하고 다음 턴을 보내지 않는다. `checks` 작업은 `af pause`와 `af resume`을 사람의 조작으로 부른다. `resume`은 정지 중이면 `409 estop_active`다. `canResume`이 `false`인 작업(예: `run_blocked`, `provider_mcp_unsupported`, 프로바이더 거절)은 `409`로 거절하며, 그 외 재개 불가 상태는 `409 work_task_not_resumable`이다. 끝난 작업이면 둘 다 `409 task_already_done`이고 `af`를 부르지 않는다. `pause`, `resume`, 보관은 저장해 둔 보드가 아니라 새로 읽은 보드로 판정한다.
- 사용자가 작업 세션에 직접 말하면 멈춤이 풀린다. PM의 다음 턴 문맥에 같은 작업 세션에서 사용자가 보낸 최근 글과 작업 상태가 들어간다. 작업마다 가장 최근 글부터 8개, 조회량 1MiB, 민감한 값을 가린 뒤 합계 2,000자까지 담아 시간순으로 전달한다. 가장 최근 글 하나가 2,000자를 넘으면 첫 부분과 끝부분을 남긴다. 글이 일부 빠졌거나 원문을 확인할 수 없으면 `owner_messages_incomplete=true`로 알리고 누락된 조건에 의존하기 전에 사용자에게 확인한다. 삭제 대기 중인 글은 전달하지 않는다. 이 문맥은 게시나 발송 승인을 대신할 수 없다.
- 서버를 다시 켜면 `approved`인 작업은 남아서 계속 기다린다. 끊긴 턴은 §30.9를 따른다. 시작한 작업에 세션을 하나 더 만들지 않는다. 표지가 꺼져 있으면 `approved`는 지금처럼 `withdrawn`이 된다.
- **재시작 뒤 이어 하기(`#4952`).** PM과 PM이 맡긴 작업은 구현됐고 팀은 구현 전이다. 규칙은 §30.9다. PM과 팀은 아래만 다르다.
  1. **멈춤 칸.** 작업은 `turns.stop_reason`과 함께 `pm_swarm_slices.stopped_at`·`stop_reason`에도 적는다. 팀 전체 정지와 `"workTasks":"stop"`은 닿은 대화와 작업을 모두 한 트랜잭션에서 적는다. `checks` 작업의 `af pause`는 그 뒤에 부른다.
  2. **PM의 답만 멈췄으면** 승인한 작업은 이어 한다. 그 밖에는 멈춤이 닿은 곳까지 이어 하지 않는다.
  3. **팀은 리더를 이어 한다.** 팀원을 하나씩 되살리지 않고 항목도 새로 만든다(§33 7항). 이어 한 첫 턴 앞에 끝난 팀원의 이름과 요약, 끊긴 팀원의 이름을 안내로 붙인다. 첫 턴이 줄 선 말이어도 붙인다. 안내는 모두 합쳐 8,000자까지다. 넘으면 뒤를 빼고 `and <n> more`를 적는다.
  4. **상한은 이어서 센다.** 끊기기 전 사용량을 되찾아 물려받는다(§54.10의 끊긴 턴). 첫 턴이 줄 선 말이어도 같다. 60분으로 멈춘 팀은 이어 하지 않는다.
  5. **기다리던 일.** DB에 남는 작업 요청(`request_json`)은 그대로 다시 보인다. 답하면 평소처럼 다음 턴으로 나간다. 도구 승인은 만료로 보이고 `이어 하기` 단추를 낸다. 팀원 한 명이라도 도구 승인을 기다렸으면 팀 전체가 `waiting_for_person`이다. 결과를 모르는 발송은 `send_check`로 두고 다시 보내지 않는다(§54.6).
  6. **`checks` 작업은 대상이 아니다.** `af` run은 서버가 꺼져도 남고 §7.3의 붙이기 루프가 맡는다. `af start`를 다시 부르지 않는다.
- 자리는 `af` run과 함께 센다(§16.7, 전체 8, 프로바이더 6). 턴이 도는 작업 세션만 자리를 차지한다. 사람을 기다리는 동안은 비운다.
- 끝나지 않은 작업이 있어도 보관과 제거를 거절하지 않는다. 대화 보관(`POST /api/sessions/:id/archive`), PM 새로 시작(`POST /api/orchestration/projects/:id/pm/start-fresh`), 프로젝트 제거(`DELETE /api/projects/:id`, `POST /api/af/project-remove`)는 `workTasks`를 보내지 않으면 작업을 보지 않고 바로 진행한다. 부모 대화가 보관돼도 작업은 계속된다.
- 같은 요청의 본문에 `"workTasks":"stop"`을 넣으면 멈출 수 있는 작업을 모두 멈춘 뒤 진행한다. 작업 세션을 보관하면 그 작업만, 프로젝트를 제거하면 보관된 부모 대화의 작업까지 멈춘다. 다른 값은 `400 invalid_work_tasks`다.
- `stop`을 보냈는데 멈추지 못한 작업(예: 시작 결과를 모르는 run)이 있으면 진행하지 않고 `409 work_tasks_not_stopped`를 준다. 본문은 `{"error":{"code","message"},"openCount":n}`이고 `openCount`는 멈추지 못한 작업의 수다. `workTasks` 없이 다시 부르면 그대로 진행한다.
- **대화도 확인한다(`#4989`).** `"workTasks":"stop"`은 아래 순서로 멈춘다. 작업이 0개인 PM 대화도 같다.
  1. 닿은 대화의 `turns.stop_reason`과 작업의 `stopped_at`·`stop_reason`을 한 트랜잭션에서 적는다. 이미 도는 `checks` 작업도 함께 적는다. 그래서 중간에 서버가 꺼져도 일부만 멈춘 상태가 없다. `af pause`를 부르기 전에 꺼졌으면 다시 켠 뒤 감독 루프가 부른다.
  2. 작업을 하나씩 멈춘다. `af pause`가 거절한 작업은 적은 멈춤을 되돌린다. 하나라도 멈추지 못하면 부모 대화의 `stop_reason`도 되돌리고 부모의 턴은 끊지 않는다.
  3. 작업이 모두 멈췄으면 부모 대화를 멈추고 남은 프로세스를 확인한다.
  4. 남으면 `409 work_tasks_not_stopped`이고 보관은 0건이다. `openCount`는 멈추지 못한 작업 수 그대로다. 멈추지 못한 부모 대화는 `openConversations`(대화 수)에, 남은 프로세스는 `leftProcesses`와 `howToEnd`에 싣는다. 멈춤을 확인한 뒤 보관 직전에 대화나 끝나지 않은 작업이 다시 돌면 이때도 같은 `409`이고 보관은 0건이다.
  5. 이미 멈춘 작업도 프로세스가 남아 있으면 다시 확인한다. 도는 부모 대화나 작업이 있는데 소유자나 `mobile:standard`가 아니면 `403 owner_required`다.
- **팀까지 멈춘다(`#4835`, `#4989`. 모델 `abort_model`의 `TS1`~`TS8`, `SC1`~`SC6`).** 사용자의 멈춤, 비상 정지(`#5237` PR 3에서 없앤다), 사용량 상한, 60분 상한, 600초 무응답이 모두 아래 한 길을 쓴다.
  1. 멈춤 칸을 먼저 적고(§30.9 ①) 그 대화의 새 턴을 막는다. 그사이 온 말은 줄을 선다.
  2. 리더에게 멈춤을 보낸다. 리더의 멈춤이 팀원에게 닿지 않는 연결은 아는 팀원마다 보낸다. 멈추는 동안 늦게 발견한 팀원에게도 하나씩 보낸다. Codex `app-server`가 그렇다(구현 전).
  3. 정해진 시간이 지나면 그 턴의 CLI 그룹과 **목록의 프로세스**(§20.2 `family`)를 끝낸다. 신호를 놓친 팀원과 막 시작한 팀원도 여기서 끝난다.
     - **까닭.** Codex와 Claude가 돌리던 명령, Grok의 도우미는 CLI와 그룹이 달라 CLI 그룹만 끝내면 남는다.
     - **목록.** CLI와 목록에 살아 있는 프로세스에서 부모와 자식으로 이어진 것을 적는다(`server-rs/crates/af-desk-server/src/cli_family.rs:61`). 그래서 CLI가 먼저 끝나도 남은 명령이 새로 띄운 것을 찾는다. `af`와 그 아래 프로세스는 적지도 세지도 않고 신호도 보내지 않는다. 데스크 서버를 띄운 `af`는 예외다. 서버가 띄운 CLI는 그 `af` 아래에 있어도 센다. `af` run은 `af` 동사로만 멈춘다.
     - **읽는 때.** 도구나 팀원 소식이 온 뒤 0.3초(겹치면 한 번), 2에서 멈춤을 보내기 전, CLI 그룹을 끝내기 직전과 끝낸 뒤, 서버를 다시 켰을 때다. 그 밖에는 읽지 않는다. 모델을 부르지 않는다.
     - **신호.** 그룹 전체에 보내는 신호는 서버가 만든 CLI 전용 그룹에만 쓴다. 목록의 프로세스에는 `descendant`일 때만 하나씩 `TERM`, 유예 뒤 `KILL`을 보낸다.
     - **같은 프로세스인지.** 신호를 보내기 직전과 셀 때마다 프로세스 목록을 새로 읽어 PID와 시작 시각을 견준다. 부팅 ID는 처음에 견준다. 다르면 PID를 물려받은 남의 것이므로 신호를 보내지 않고 세지도 않는다. 확인할 수 없으면 신호를 보내지 않고 남은 것으로 센다. 사람이 직접 끝낸 뒤 다시 확인하면 풀린다.
     - **환경 변수 표지를 쓰지 않는 까닭.** 세션 ID를 환경 변수로 붙여 찾는 방법은 쓰지 않는다. macOS는 시스템 실행 파일의 환경을 보여 주지 않고, `af`가 띄운 워커도 그 값을 물려받아 `af` run에 신호가 갈 수 있다.
     - **놓치는 경우.** 목록을 읽기 전에 부모가 먼저 끝났고 그룹도 목록의 프로세스와 다르면 찾지 못한다. `sameGroup` 프로세스가 다른 그룹으로 띄운 것도 찾지 못한다. 승인이 필요 없던 `agy` 팀원의 명령은 시작 신호가 없어 다음에 읽을 때까지 목록에 없다.
     - **개발 서버(2027-01-01 소유자 결정).** 멈췄거나 끊긴 턴이 켠 개발 서버도 목록에 있으면 함께 끈다. 정상으로 끝난 턴의 것은 남기고, 다음 턴과 보관을 막지 않는다.
  4. CLI 그룹과 목록에서 남은 프로세스를 센다. 목록의 프로세스와 그룹이 같은데 부모로 이어지지 않은 것(`sameGroup`)도 신호 없이 남은 것으로 센다. 모두 0개일 때만 멈췄다고 답한다. 남으면 `stopping`이라고 답하고 다음 턴과 보관을 시작하지 않는다. 좀비는 끝난 것으로 본다. 다시 멈추기와 다시 확인하기는 §30.9 ③이다.
  5. 이미 끝난 팀원의 결과는 그대로 둔다. 나머지는 `cancelled`다.
- **Codex 팀원 한 명만 멈추기(`#4996`, 설계, 구현 전).** 팀 전체 멈춤과 다른 길이고 위 1~5를 바꾸지 않는다. 단추는 네 제공자를 함께 연다(ADR-0041 §7.3).
  1. 그 팀원의 스레드에만 `turn/interrupt`를 보낸다. 다른 팀원과 리더는 계속한다.
  2. `turn/completed`의 `interrupted`가 와도 그 팀원이 돌리던 명령은 끝까지 돈다. 그 명령의 `item/completed`가 올 때까지 `in_progress`로 두고 `멈추는 중`으로 보인다. 그 뒤 `cancelled`로 바꾼다.
  3. 서버가 그 명령을 골라 끝내지 않는다. 알림의 `processId`는 운영체제의 PID가 아니어서 다른 팀원의 명령을 끌 수 있다.
  4. 리더는 팀원이 멈춘 것을 모르고 계속 기다린다. 서버가 `turn/steer`로 리더에게 한 번 알린다. 그 말이 기다림을 바로 푸는지는 `[미확인]`이다.
- **`stop`의 범위.** 작업 세션 하나를 보관하면 그 작업만 멈춘다. 부모 대화 보관, PM 새로 시작, 프로젝트 제거는 부모 대화의 도는 턴도 멈춘다. 작업이 0개여도 도는 턴이 있으면 대상이다(`#4989`). 멈추지 못한 대화가 있으면 같은 `409 work_tasks_not_stopped`에 `openConversations`(대화 수)를 더한다. `openCount`의 뜻은 바뀌지 않는다.
- 보관된 작업 세션의 작업은 `resume`이 `409 work_session_archived`다. 보관을 풀면 이어 간다. 제거된 프로젝트의 작업은 시작하지 않고 `resume`은 `409 project_archived`다. 이 거절들은 `af resume`을 부르기 전에 한다.
- 부모 대화를 보관해도 작업의 요청은 `확인`(INBOX)에 그대로 열려 있고 답할 수 있다. 요청의 행은 작업 세션의 것이라 부모 대화의 보관과 관계없다.
- 부모 대화가 보관된 동안 작업의 상태가 바뀌어도 PM의 턴을 시작하지 않는다. 바뀐 상태는 그 대화의 작업 목록(§54.8)에 남고, 사람을 기다리는 일과 새로 생긴 실패(§20.3 `run_failed`)는 `확인`(INBOX)에 남는다. 완료됐고 PR이 열려 있는 것은 작업 목록에만 남는다. 보관을 풀면 지난 알림을 다시 보내지 않는다. PM은 다음 턴의 문맥에서 지금 상태를 받는다.
- 휴대폰이 허용 프로젝트가 아닌 곳에 `pause`, `resume`, `"workTasks":"stop"`을 보내면 없는 대화나 프로젝트와 같은 답(`404 session_not_found`, `404 project_not_found`)이다. `POST /api/af/project-remove`만 `403 project_forbidden`이다. 보드를 읽기 전에 거절하고 아무것도 멈추지 않는다. `workTasks`가 없는 보관과 제거에는 이 절이 검사를 더하지 않는다.

### 54.8 API와 이벤트

표지 `sessions.pm_work_tasks`, 설정 `sessions.pmWorkTasks`(§50.1), 정상 파일·새 설치 부재 시 기본 켜짐(`#4710`, 2026-12-31 소유자 결정)이다. `default_settings_json()`에 키를 강제로 쓰지 않는다. 명시적 `false`, 비불리언 `pmWorkTasks`, 비객체 `sessions`, 비객체 루트, `try_read_persisted_settings_json` 실패, 실행 근거 부재(`data_dir` 없음)에서는 꺼지고 아래 경로는 `503 capability_unavailable`(`reason: "disabled"`)이며 `workTasks` 필드가 없다. 모든 경로에서 휴대폰의 허용 프로젝트를 검사한다.

| 경로 | 하는 일 |
|---|---|
| `GET /api/sessions/:id` | PM 세션이면 `workTasks`(아래 응답 전체)를 더한다 |
| `GET /api/sessions/:id/work-tasks` | 작업 목록. PM 세션이 아니면 `404 work_tasks_not_found` |
| `GET /api/sessions/:id/work-tasks/:taskId` | 작업 하나와 요청의 전체 내용(`request.content`), 완료된 결과(`result`) |
| `POST /api/sessions/:id/work-tasks/:taskId/pause` · `resume` | 바뀐 작업 하나 |

```json
{"schema":"desk-work-tasks/1","sessionId":"<부모>","projectId":"<프로젝트>","revision":"<16자리>",
 "pm":{"answerCount":4,"latestAnswerAt":"2026-12-23T05:10:00.000Z"},
 "tasks":[{"id":"<작업>","ref":"poster","batchId":"<계획>","kind":"design","title":"포스터 시안",
   "status":"needs_review","reason":"result","activity":"시안 3개를 냈어요",
   "completion":"human_choice","waitingFor":[],"todo":{"done":3,"total":3},
   "provider":"<id>","model":"<모델>","effort":null,"attempt":1,
   "sessionId":"<작업 세션>","runId":null,"changedFiles":0,
   "startedAt":"2026-12-23T05:00:00.000Z","endedAt":null,"elapsedMs":600000,
   "canPause":true,"canResume":false,"unblock":null,
   "request":{"id":"wreq-…","type":"result","sessionId":"<작업 세션>","title":"시안을 골라 주세요",
     "options":[{"id":"option-1","title":"따뜻한 색"}],"createdAt":"2026-12-23T05:09:00.000Z"}}]}
```

`unblock`은 막힌 작업을 풀려고 사람이 열 화면 하나다. 클라이언트는 그 화면을 여는 단추 하나를 보인다. 모르는 값이면 단추를 그리지 않는다.

| `unblock` | 여는 화면 |
|---|---|
| `project_permission` | 그 프로젝트의 권한 설정 |
| `permission_limits` | 설정의 권한 상한 |
| `inbox` | `확인`(INBOX) |
| `null` | 없음. `activity`에 적힌 대로 고친다 |

승인 전에도 같은 이유를 보인다. `checks` 작업이 있는 `proposed` 계획은 `plan_slices`의 답과 `GET /api/projects/:id/swarm/batches`, `GET …/batches/:batchId`에 `warnings: [{"code","message","unblock"}]`을 담는다. `code`는 `worker_permission`, `reviewers_missing`(`af doctor`의 `host.reviewers` 경고), `reviewer_auth_missing`(`af doctor`의 `host.reviewer_auth` 안내, `unblock: null`, 비밀 값·홈 경로 마스킹 적용)이다. 경고는 승인을 막지 않는다. 검토자 수를 낮추지 않는다. `af doctor`는 호스트와 프로젝트마다 60초에 한 번만 읽는다. 답은 3초까지만 기다린다. 요청 하나에 계획이 여러 개여도 한 번만 확인하고 그 결과를 함께 쓴다. 더 늦으면 이번 답에는 넣지 않고, 읽기는 30초까지 이어서 다음 답에 넣는다.

작업 하나를 읽으면 `{"task":<위 목록의 한 줄>,"request":<요청 또는 null>,"result":<결과 또는 null>}`가 온다. `request`는 그 줄의 `request`에 `content`를 더한 것이다. 열린 요청이 없으면 `null`이다. `content`의 모양은 `request.type`이 정한다.

| `request.type` | `content` | `request.options` |
|---|---|---|
| `result`(`human_choice`) | `{"summary","options":[{"id","title","format","content"}]}` | 같은 순서의 `[{"id","title"}]`, 2~8개 |
| `result`(`human_approval`) | `{"summary","format","content"}` | `[]` |
| `question` | `{"context"}` | 보기가 있으면 `[{"id","title"}]` 2~8개, 없으면 `[]` |
| `send` | `{"connectorId","kind","accountLabel","botId","recipients":["…"],"subject","body","threadId"}` | `[]` |
| `send_check` | 보낸 `send`의 `content` 그대로 | `sent`, `not_sent` |

- `format`은 `markdown`, `html`, `svg` 가운데 하나다. 에이전트가 적지 않으면 `markdown`이다. 보기의 `id`는 `option-1`부터 차례로 붙는다.
- `summary`, `context`, `subject`, `threadId`는 없으면 `null`이다. 나머지 필드는 항상 있다. `kind`는 커넥터 종류다.
- `result`는 완료된 작업 세션에만 있다: `{"type","title","content","choice"}`. `type`은 `result`, `send`, `send_check` 가운데 하나이고 `title`과 `content`는 사람이 답한 요청의 것이다. `choice`는 `human_choice`에서 고른 `{"id","title"}`이고 그 밖에는 `null`이다. `checks` 작업의 `result`는 `null`이다.
- 글자 수 상한은 제목과 보기 200, `summary`와 `context` 2,000, 시안과 결과의 `content` 200,000, 발송 `body` 40,000이다. 받는 곳은 1~20개다.
- 응답과 이벤트의 견본은 `design/fixtures/pm-work-tasks/responses.json` 하나다. 서버 시험은 실제 응답이 이 파일과 같은지 본다. Mac, 웹, Android, iOS의 시험은 같은 파일을 읽는다.

- 순서는 계획을 낸 순서, 그 안에서는 항목 순서다. 다시 시작한 작업은 마지막 시도만 보인다. 거절된 계획은 빼고, 승인을 기다리는 계획은 `not_started`로 넣는다.
- **지난 시도.** 작업 하나를 읽는 응답은 `attempts`를 더한다: `[{"attempt":1,"sessionId":"<작업 세션 또는 null>","status","reason","startedAt","endedAt"}]`. 마지막 시도를 뺀 앞 시도를 오래된 것부터 싣고, 없으면 `[]`이다. 목록 응답과 `revision`은 바뀌지 않는다.
- 앞 시도의 대화는 읽기만 한다. 새 말, 답, 멈춤, 이어 가기를 받지 않는다. 지우거나 보관한 대화의 `sessionId`는 `null`이다. 허용 프로젝트 검사는 작업과 같다.
- 필드가 없는 예전 서버에서는 화면이 `지난 시도`를 보이지 않는다.
- **작업별 스킬 근거 조회 계약 (`#4781`~`#4783`).** 새 HTTP 경로·새 범용 이벤트·새 DB 원장 표는 만들지 않는다. `GET /api/sessions/:id/work-tasks` 목록 응답(`desk-work-tasks/1`)과 `revision`, `/ws`의 `work_tasks` 알림, 기존 `design/fixtures/pm-work-tasks/responses.json`은 바꾸지 않는다. 기존 상세 조회(`GET /api/sessions/:id/work-tasks/:taskId`)와 각 `attempts[]` 원소에만 선택 필드 `skillEvidence`(schema `1`, 없으면 생략)를 둘 수 있다.
  - **원본과 대조 키.** 서버는 기존 `events`의 `provider.model_telemetry`(§26.7 `skillObservation` schema `1` 및 `#4900` `ProductSkillCatalogObservation`)만 읽는다. 오프라인 평가(`#4901`) 결과는 사용하지 않는다. `provider.model_telemetry`에는 `planId`·`planSha`·`workTaskId`가 없으므로, 서버는 먼저 요청한 부모 PM 대화·프로젝트·`taskId`의 `PmWorkTask` 행을 검증한 뒤 그 시도의 `(projectId, sessionId, turnId)`와 정확히 일치하는 최신 이벤트만 쓴다. `skillObservation.attempts` 안에서는 `attemptOutcome != "not_launched"`인 마지막 시도(모두 `not_launched`면 마지막 시도)만 선택한다. `checks` 실행(`af` run), 미시작 작업, `turn` 부재, 비공개 지난 시도(`session_visible == false`), 삭제·보관 누락, `projectId`/`turnId` 불일치, 이벤트 부재 시 이전 턴·이전 시도·다른 계획·다른 프로젝트의 성공을 재사용하지 않고 `skillEvidence`를 생략하거나 `status: "unobservable"`(`reason: "observation_unavailable"`)만 반환한다. 목록이나 카탈로그가 전달돼도 스킬 하나라도 실패(`failed`)하거나 누락(`missing: true`)이면 전체 `skillEvidence.status`는 `failed`로 내린다.
  - **허용 투영 필드.** `schema`(`1`), `status`(`listed | delivered | failed | unobservable`), `reason`(정규화 코드 또는 `null`), `attempt`(1부터 시작, 작업의 `attempt`와 동일), `turnId`(일치한 턴 ID 또는 `null`), `provider`, `skillTransport`, `resumed`, `compacted`, `promptDispatched`, `inlineBodiesSent`, `promptTruncated`, `catalogAttached`, `catalogUnobservable`, `eventsTruncated`, `revoked`, `revokedWithPendingReads`, `snapshotSha256`(소문자 64자 hex 또는 `null`), `projectApprovalVersion`(양의 정수 또는 `null`), `workerReadConfirmed`(`false`), `workerReadStatus`(`"unobservable"`), `counts`(목록·본문·참고 파일의 허용/거절/미일치/대기 횟수 정수만), `skills[]`(`skillId`, `status`, `bodyStatus`, `referenceStatus`, `source`, `version`, `approvalVersion`, `bodyBytes`, `bodySha256`, `referenceBytes`, `reason`, `deliveryChannel`, `hostRead`, `bodyDeliveredToWorker`, `workerReadConfirmed`, `workerReadStatus`, `missing`, `truncated`, `unobservable`)만 담는다.
  - **제외·정화 규칙.** `source`·`version`·`skillId`·`reason`·`bodySha256`는 기존 검증(`validate_catalog_source`, `validate_catalog_version`, `is_valid_skill_mcp_name`, `is_lower_hex(64)`)을 통과한 값만 내보내고, 제어·양방향·숨김 문자가 있으면 버린다. 호스트가 본문을 전달한 경우(`bodyStatus == "delivered"`)에만 출처·버전·승인 버전·바이트 수·본문 해시를 담는다. 참고 파일 바이트 수는 `referenceStatus == "delivered"`일 때만 담는다. 직접 지정한 본문이 실제로 프롬프트에 실리고 전송된 경우(`deliveryChannel == "inline_body"`, `promptDispatched`, `bodyDeliveredToWorker`)에도 검증한 출처와 버전만 함께 표시한다. 같은 이름이어도 직접 전달과 호스트 응답은 구분한다. 전송은 읽기나 사용을 증명하지 않는다. 정상 종료의 권한 회수로 전달 상태를 바꾸지 않으며 진행 중인 요청이 있으면 호스트의 미확인 또는 실패 판정을 따른다(`#4900` 규칙). 원문 스킬 본문, 파일·절대 경로, 자격 증명, 자유형 오류 문장, 원본 `events[]` 배열, 내부 `attemptId`, 모델 내부 추론은 절대 싣지 않는다.
  - **구형 호환·재연결·권한.** `skillEvidence`가 없는 구형 응답이나 미관측 상태는 클라이언트가 항상 `"미확인"`(`unobservable`)으로 표시하며 전달 성공·읽기 확인으로 올리지 않는다. 재연결·새로고침 시 상세 조회를 다시 호출하고 기존 연결 응답 가드와 `(parentSessionId, projectId, task.id, task.batchId, task.attempt, task.sessionId)` 일치 여부를 확인한 뒤에만 반영한다. 조회 권한은 기존 `may_see` 및 휴대폰 허용 프로젝트 검사를 그대로 따르며, 스킬 조회·미선택 스킬·쓰기·재시도·발송·승인 권한을 넓히지 않는다.
  - **남은 격차 (`[미구현]`).** 현행 `pm_work_view.rs`는 `provider_mcp_unsupported` 여부만 판정하므로 시안의 `선택형 미지원`과 `결과 제출 불가`를 세부 enum으로 나누는 값은 아직 없다(확인 전에는 `provider_mcp_unsupported` 외에 미지원 세부 사유를 추정하지 않는다). 실패 작업 1건 전용 `retry` 쓰기 경로도 별도 계약 범위이며 이 조회 계약은 `pause`/`resume` 외 변이를 추가하지 않는다. `#4783` 영향 검토는 별도 전역 검증기나 새 런타임 API를 추가하지 않고 기존 `diff_risk_briefing.rs`와 이 조회 계약의 `missing`/`unobservable`/`failed` 판정 경계를 재사용한다.
- `activity`는 200자 이하의 비밀을 가린 한 줄이다. 없으면 `null`이다. `changedFiles`는 세지 못하면 `null`이고 `0`으로 보이지 않는다. `todo`는 에이전트가 할 일 목록을 낸 적이 없으면 `null`이다.
- `elapsedMs`는 `startedAt`부터 `endedAt` 또는 응답 시각까지다. `revision`은 `elapsedMs`를 뺀 내용의 지문이다.
- `pm.answerCount`는 부모 대화의 PM 답 수다. 화면은 마지막으로 본 수와의 차이를 `PM 대화` 줄에 보인다.
- 작업 세션 행은 `purpose: "work_task"`와 `parentSessionId`를 갖는다. 클라이언트는 왼쪽 대화 목록에 넣지 않는다.
- **이벤트.** 내용이 바뀌면 `/ws`로 `{"type":"work_tasks","action":"updated","projectId","sessionId","revision","at"}`를 보낸다. 작업 내용은 싣지 않는다. 클라이언트는 `revision`이 다르면 다시 읽는다. 저장하지 않는 알림이라 다시 연결하면 한 번 읽는다.

- **팀과 팀원(`#4991`, 서버 구현됨).** 아래 선택 필드를 더한다. 없는 서버에서는 화면이 지금과 같다. 화면은 아직 이 필드를 쓰지 않는다.
  - `tasks[].children`과 `pm.children`: `{"running","waiting","blocked","done","failed","cancelled","unconfirmed"}`의 수다. `waiting`은 차례와 승인, `blocked`는 한도다. 작업 수와 완료 수에 더하지 않는다. `pm.children`은 지금 도는 턴과 바로 앞에 끝난 턴의 팀원을 센다. `tasks[].children`은 그 작업 세션의 모든 턴을 센다.
    - 같은 팀원은 `childThreadId`로 한 번만 세고 마지막 카드를 쓴다. 끝난 턴에 열린 채 남은 카드는 `unconfirmed`다. 센 턴 안에서 이미 본 끝(`done`, `failed`, `cancelled`)은 나중의 `unconfirmed`나 같은 턴에 다시 열린 카드로 바꾸지 않는다.
    - §33.3의 감독 역할(`coordinator`, `monitor`, `narrator`)은 수에 넣지 않고 `childItems`에만 보인다.
    - 볼 수 있는데 팀원이 없으면 모든 칸이 `0`이다. 볼 수 없거나 세션이 없으면 `null`이다. 둘은 `unobserved`에 `children`이 있는지로 가른다.
  - `tasks[].team`과 `pm.team`: `{"state":"running"|"stopping"|"stopped"|"finished","stopReason":null|"user"|"estop"|"budget"|"timeout"|"server_restarted"|"denied","usedTokens":n,"limitTokens":1000000,"usageComplete":true}`. `usageComplete: false`면 정확하지 않은 값이다. 팀이 없으면 `null`이다.
    - **한계(`#4990` 전까지).** `usage_ledger.team_key`가 아직 없다. 그래서 `usedTokens`는 센 턴 가운데 팀원이 있던 턴의 환산값 합계다. 같은 팀 키의 합계(§54.10)는 `#4990`에서 바꾼다. `limitTokens`는 보여 주는 값이며 아직 멈추지 않는다. `stopReason: "budget"`은 아직 나오지 않는다. 표에 없는 까닭으로 멈추면 `stopReason`은 `null`이다.
    - 실패한 턴의 팀도 `finished`가 아니라 `stopped`다. 멈추거나 실패한 턴의 CLI가 아직 살아 있는지 확인하지 못했으면 `stopping`이다(§30.9). `policy_stop`은 오류 코드가 없거나 `estop_active`일 때만 `estop`이고, 나머지는 `null`이다.
  - `tasks[].unobserved`와 `pm.unobserved`: 서버가 볼 수 없는 칸의 이름이다(`todo`, `children`, `changedFiles`). 개발 작업은 시작 신호를 본 칸만 넣는다. 지금 서버는 `children`과 `changedFiles`만 넣는다. 화면은 `확인할 수 없음`으로 보인다.
  - 작업 하나를 읽는 응답은 `childItems`를 더한다: `[{"id","parentId","title","role","model","status","waiting","unconfirmed","summary","totalTokens","startedAt","endedAt"}]`. `id`는 `childThreadId`이고, `parentId`는 부모가 다른 팀원일 때만 그 `id`다. 팀이 없으면 `[]`이다. 수와 같은 집계에서 나온다.
  - 목록 응답, `GET /api/sessions/:id`의 `workTasks`, PM 요약, 알림은 `subagent` 카드를 읽는 집계 하나(`DeskDb::read_session_team`)를 쓴다. 작업이 0개여도 나온다. PM 요약에는 팀이 있을 때만 `team=<상태> teammates="<수>"`를 적는다. 알림은 `revision`만 싣는다.
  - 위 값이 바뀌면 `revision`도 바뀐다. 토큰은 1만 단위로 바뀔 때만 반영한다.

### 54.9 부류와 모델 밖

- 승인, 시작 근거, 한 번 시작, 사람만 완료, 정지, 발송 한 번은 Class A다. 표지를 끄면 새 시작과 새 턴이 0이고 이미 있는 행은 남는다.
- 모델은 `pm_work_tasks_model`이다. 모델의 초기 상태는 이미 `enabled: true`이고, 기본값 선택·설정 손상·읽기 실패 판정은 모델 밖의 설정 해석 경계다(상태 전이 무변경). 모델이 보지 않는 것: `estop_epoch` 재확인과 `af start` 사이의 짧은 틈(코어의 보류 검사가 받는다), 커넥터 상대편의 중복 처리, 자리 계산의 정확성(`swarm_board_model` 17b, `#2579`), 대화·작업 세션·프로젝트의 보관(§54.7, 실제 서버 시험이 받는다), 화면.
- 아직 없는 것: 같은 계획의 선택 본문을 개발 작업에 전달하는 기능(§54.2, `#4833`), 저장소에 파일을 쓰는 작업 세션(소유자 결정 대기), 승인한 개발 작업을 `af` 진행 루프가 사람 없이 잇는 것(§53.8. 재시작 뒤 이어 하기와 다르다), 승인 근거의 `owner_start_required`/`start_authorities` 배선(§54.3, `#2606`). (`#2630` PM 프로바이더 선택 동등성은 배선됨.)
- **D22 S0-Models 형식 검증 근거 (Option A, `#3727`, `b4aafd72c6`, `ADR-0041`).** `abort_model`(`d22_orchestration.rs`: 상태 `965`, 전이 `2,028`, 도달 `6/6`, 변이 `12/12`), `gates_model`(`d22_gates.rs`: 상태 `254`, 전이 `465`, 도달 `5/5`, 변이 `10/10`), `policy_model`(`d22_policy.rs`: 입력 `368,640`, 성질 `8/8`, 변이 `12/12`), `swarm_board_model`(`d22_board.rs`: 상태 `840`, 전이 `3,338`, 도달 `6/6`, 변이 `9/9`), `pm_work_tasks_model`(`d22_work_tasks.rs`: 상태 `1,541`, 전이 `3,711`, 도달 `6/6`, 변이 `10/10`) 5개 모델 모두 반례 `0`, 변이 검출 `53/53`(`100%`)이다.

---

### 54.10 제공자가 달라도 같은 팀 (`#4835`, 설계, 구현 전)

사용자는 PM하고만 말한다. 보드는 하나이고 실행 방법은 둘이다. 네 제공자가 같은 상태 이름, 취소, 결과 회수, 완료 기준, 사용량 표시와 상한을 쓴다. 지금 안 되는 칸은 허용된 차이가 아니라 할 일이다(ADR-0041 §7.3).

| | 우리 팀 | 제공자 팀 |
|---|---|---|
| 시작 | `plan_slices` → 사람 승인 → 호스트 | 사용자가 친 팀 명령, 또는 작업 안에서 모델이 나눔 |
| 사는 곳 | 작업마다 작업 세션 하나 | 작업 세션의 턴 하나 |
| 보드 | `tasks[]`의 한 줄씩 | `tasks[]`의 한 줄과 그 아래 `childItems` |
| PM 대화 | 비어 있다. 언제든 보드로 답한다 | 같다 |
| 완료 | 개발은 `run.done`, 나머지는 사람 | 같다. 팀이 끝나도 `결과 확인`까지만 간다 |

**팀 명령.** `agy`의 `/swarm`과 Claude의 `Workflow`는 사용자가 쓴 원문 그대로 실행하고 추적한다.

1. 사용자가 PM 대화에서 PM의 제공자가 가진 팀 명령으로 시작하는 말을 보내면, 서버가 작업 하나(`human_approval`)와 작업 세션을 만들고 원문을 첫 말로 넘긴다. 제공자, 모델, 계정은 PM 대화와 같다. PM의 모델은 부르지 않는다. 대화에는 원문과 작업 카드가 남는다.
2. 계획을 승인할 수 있는 사람이 보냈으면 그 말이 시작이다(`owner_action`, §54.3). 아니면 승인을 기다린다.
3. 어떤 글이 팀 명령인지는 제공자 설명자가 낸다. 첫 낱말만 본다. 글은 팀을 만들었다는 근거가 아니다. 팀원을 본 때만 팀으로 센다.
4. PM의 제공자에 없는 명령은 바꾸지 않고 PM에게 보통 말로 보낸다. 내장 팀이 없는 제공자에서 나눠 하려면 우리 팀을 쓴다.
5. 일반 대화에서는 그 대화의 턴에서 그대로 실행하고 같은 카드로 보인다.
6. 작업 세션은 읽기 전용이다(§54.1). Claude 작업 세션에는 `Workflow`가 없고 `dontAsk`가 그 도구를 거절한다. `--tools`와 `--allowed-tools`에 `Workflow` 하나를 더하면 열리는지는 `[미확인]`이다. `#4993`이 먼저 재고, 그전에는 닫아 둔다. 열리면 **사용자가 직접 친 팀 명령이 첫 말인 턴**과 **그 명령을 이어 하는 안내 턴**에만 더한다. 줄 선 다른 말이나 PM이 넣은 말이 첫 말이면 더하지 않는다. `dontAsk`는 그대로 둔다. 열리지 않으면 모드를 바꾸지 않고 멈춰서 묻는다. 까닭은 ADR-0041 §7.1이다.
7. PM 턴 안에서 모델이 스스로 나눈 일은 끌 수 있으면 끄고, 끌 수 없으면 `pm.children`으로 보인다. 작업 세션 안에서는 끄지 않고 보인다.

**수명.** 턴 하나가 프로세스 하나다. 팀이 끝나고 리더가 답할 때까지 그 턴을 연다. 상한은 기존 60분이다(`server-rs/crates/af-desk-server/src/cli_turn_types.rs:9`).

- 팀원이 하나라도 일하면 턴을 정상 종료로 닫지 않고 작업도 끝난 것으로 보지 않는다.
- 팀이 일하는 중에 첫 답이 끝나도 턴과 입력을 닫지 않는다(Claude `#4944`, Grok `#4946`). 팀 결과가 빠졌으면 작업의 완료로 세지 않고 사용자에게 알린다(아래 "빠진 결과"). Grok의 닫는 조건은 `#4946`이 적는다. `agy`와 Codex는 팀이 끝나야 요청이 끝난다.
- Claude의 닫는 조건(`#4944`): `background_tasks_changed`의 `tasks`나 `waiting_task_ids`에 팀원이 있거나 리더가 답하는 중이면 닫지 않는다. 팀원이 끝나면 리더가 **후속 답**을 스스로 시작한다. 시작 신호는 `system/init`이다.
  - 끝난 실행은 `result`의 `origin.runId`로 지운다. 모두 지워지면 그 `result`에서 닫는다. 남은 것이 있으면 후속 답을 3초 더 기다렸다가 닫는다. 그사이 답이 시작하면 기다림을 없애고, 다른 신호로는 늘리지 않는다. 후속 답 하나가 팀원 여럿의 결과를 함께 다룰 수 있으므로 3초가 지난 것만으로 결과가 빠졌다고 보지 않는다.
  - 팀원이 끝난 뒤에 끝난 후속 답이 하나도 없으면 결과가 빠진 것이다. 알리는 방법은 아래 "빠진 결과"다.
  - 리더가 시작한 도구가 아직 돌면 `result`가 왔어도 닫지 않는다. 그 도구가 끝나면 리더가 결과를 다룰 수 있게 3초를 더 기다린다. 팀원의 도구와 팀이 없는 턴은 세지 않는다.
  - 끊긴 팀을 이어 한 대화에서는 빈 `result`가 먼저 온다(`num_turns: 0`, `origin.kind: task-notification`). 답이나 닫는 신호로 쓰지 않는다.
- 600초 동안 조용하면 시간 초과로 끝내고 성공으로 적지 않는다. 사용자의 승인이나 답을 기다리는 동안은 세지 않는다(`server-rs/crates/af-desk-server/src/providers/drivers.rs:3784`, `server-rs/crates/af-desk-server/src/agy_acp.rs:3656`). 받은 답은 다음 턴도 안다(2027-01-01 소유자 결정, `#4944`). Claude는 그전에 받은 마지막 답을 대화와 다음 턴에 넘겨줄 기록에 남긴다. Grok은 그전에 받은 답을 이어 붙여 같은 기록에 남긴다. `resume_token`은 전처럼 지운다.
  - Claude 쉬는 팀원 조기 표시·정지 보존(`#4999`): 리더 답이 도착했고 승인·중단 대기가 없으며 `waiting_task_ids`의 쉬는 팀원만 남으면 20초(`IDLE_TEAM_ANSWER_FLUSH_DELAY`)에 턴·프로세스·입력을 닫지 않고 답을 먼저 저장·실시간 전파(`unfinished-answer:{turn_id}`)한다. 반복 `Bash`/`Monitor` 출력으로 이 시한을 늘리지 않는다. 정상 완료와 후속 조기 저장·정지·600초 시간 초과 갱신 시에도 같은 `id`의 `position`과 `created_at`(및 `updated_at`)을 새 값으로 제자리 갱신해 중복 없이 후속 도구 카드 아래에 배치하며, 같은 턴 마지막 일반 항목(`unfinished-answer:`·`interrupted-files:` 제외)보다 뒤에 이미 비-대기열(`status <> 'queued'`) 후속 턴 항목이 있으면 그 첫 항목 앞으로 제한해(후속 항목 `position`을 `+1` 밀어) `whenBusy=queue` 대기 메시지·드롭된 대기 턴과 무관하게 도구 아래에 배치하고 다음 턴 `prior_conversation_messages`에서 빠지지 않게 한다. 정지(`/interrupt`) 시에도 프로세스 종료 대기와 별도로 마지막 리더 답을 저장·전파하고 다음 턴 `prior_conversation_messages`에 유지한다. `ambient: true` 작업은 팀원으로 세지 않고 후속 이벤트에서 필드가 생략돼도 같은 ID를 제외한다.
- 서버가 꺼지면 그 턴과 팀원은 끊긴다. 다시 켜지면 리더를 이어 한다(§54.7).
- Grok의 닫는 조건은 §26.7 "언제 닫나"다(`#4946`).
- **빠진 결과(`#5062`).** 제공자마다 신호만 읽고 판정은 한 곳(`providers/team_results.rs`)에서 한다.
  - 팀원마다 상태를 하나 둔다. 시작하면 `Pending`, 끝나면 `Processing`, 그 뒤에 후속 답이 끝나면 `Settled`, 도중에 취소되면 `Stopped`다. 턴이 닫힐 때 `Pending`이나 `Processing`이 남으면 결과가 빠진 것이다.
  - 첫 답은 후속 답이 아니다. 후속 답 하나는 그때까지 끝난 팀원을 모두 `Settled`로 바꾼다. 팀원 수와 답의 수를 비교하지 않는다. Claude의 `result`가 `origin.runId`로 가리킨 팀원은 쉬는 중이어도 `Settled`다.
  - Grok의 첫 답은 `session/prompt`의 응답이나 첫 `turn_completed`로 닫힌다. 닫힌 뒤에 본 `promptId`를 첫 답의 것으로 삼지 않는다. 이름 없이 응답이 먼저 오면, 그 뒤 처음 오는 모르는 `turn_completed`를 첫 답의 것으로 본다.
  - Grok의 팀원이 띄운 하위 팀원은 따로 세지 않는다. 그 결과는 띄운 팀원이 받는다. 대표의 `spawn_subagent` 도구와도 묶지 않는다.
  - `Settled`인 팀원이 다시 깨어났다 끝나도 `Settled`로 둔다. 취소된 팀원은 받은 결과로도 빠진 결과로도 세지 않는다. 취소 신호 없이 사라진 팀원은 빠진 것으로 본다.
  - Grok 대표의 `spawn_subagent` 도구가 도는 동안 그 팀원이 끝나면 대표가 도구의 답으로 결과를 받은 것으로 본다. 실제 CLI의 이 순서는 `[미확인]`이다.
  - 턴은 `completed`로 닫고 받은 답과 `resume_token`을 남긴다. 같은 트랜잭션에서 답 아래에 `notice` 항목을 하나 적는다. 이벤트도 답, 알림, `agent.turn.completed` 순서로 보낸다. `code`는 `team_result_missing`, `level`은 `warning`, 글은 `팀 결과가 빠졌을 수 있어요`다. `data`에는 `usageComplete`와 `totalTokens`(모르면 `null`)를 넣는다.
  - 사용량이 정확하지 않으면 `usageComplete: false`이고, 값을 알면 글에 `사용량은 약 N토큰이에요.`를 붙인다. Claude는 늘 정확하지 않은 것으로 본다. Grok은 닫기 전에 다시 읽은 값이 부분값이거나 읽지 못했을 때다.
  - PM 작업이면 그 턴에서 연 `result`·`send` 요청을 같은 트랜잭션에서 거두고 INBOX 행도 닫는다(`resolution.kind`는 `team_result_missing`). 작업은 `needs_review`와 `no_result`가 되고, 말을 걸거나 `이어서`를 눌러 결과를 다시 받는다.
  - 팀원을 띄운 턴이 실패하거나 중단돼도(시간 초과, 멈춤, 서버 재시작, 보관) 그 턴에서 연 `result`·`send` 요청을 같은 트랜잭션에서 거둔다. 팀원이 이미 끝났어도 턴이 끝까지 답하지 못했으므로 거둔다. 이때는 오류나 중단 표시가 있으므로 알림을 더하지 않고, 작업은 `failed`/`turn_failed`나 `paused`/`turn_interrupted`다. 팀이 없던 턴의 요청은 남긴다.
  - 요청은 자기를 연 턴을 `turnId`로 기억한다. 거두기와 아래 `409`는 그 턴만 본다. 같은 대화에서 뒤이어 도는 턴의 팀은 앞 턴의 요청을 막거나 거두지 않는다. `turnId`가 없는 옛 요청은 거두지도 막지도 않는다.
  - 팀원을 띄운 턴이 아직 돌면 그 턴에서 연 `result`·`send` 요청의 승인과 선택은 `409 team_still_working`이다. 거절과 고칠 점은 받는다. 요청은 열린 채 남는다.
  - 봇 대화와 방의 턴에는 이 알림을 적지 않는다.

**말 걸기.** PM 대화는 팀이 도는 작업 세션과 따로다. 그래서 PM은 팀이 도는 동안에도 보드를 읽고 바로 답한다. 팀에게 직접 말하려면 작업 세션에 쓴다. 줄 서기, `지금 전하기`, `지금 보내기`는 §7.4다.

| | 도는 턴에 넣는 길 | 잰 답 시간 |
|---|---|---|
| `agy` | 새 `session/prompt`. 열린 요청은 끝나고 팀은 계속 돈다. 새 요청이 팀을 다시 기다린다 | 7초 |
| Claude | 열린 입력에 쓰기 | 1.6초 |
| Codex | `app-server`의 `turn/steer`. `exec`는 안 됨 | 5.6초 |
| Grok | ACP의 `_x.ai/interject`. 리더가 팀원을 기다리는 동안은 늦다 | 25초 |

**승인은 함께 받는다.** 한 승인의 답을 기다리는 동안에도 다른 팀원의 승인과 진행 소식을 계속 받는다. 답은 요청마다 따로 보낸다.

- `agy`는 승인을 여러 개 함께 기다리고 답은 요청 `id`별로 보낸다(`server-rs/crates/af-desk-server/src/agy_acp.rs:2959`). 한 턴에 동시에 기다리는 승인은 32개까지이고 넘으면 카드 없이 거절한다. 서버의 기한은 기본값도 최댓값도 15분이고 지나면 거절한다(`server-rs/crates/af-desk-server/src/tool_approvals.rs:37`). Grok의 ACP 연결(`#4946`)도 이렇게 한다. Claude는 이미 함께 받는다(`server-rs/crates/af-desk-server/src/providers/drivers.rs:3325`). `agy` 팀원의 승인은 CLI가 60초에 먼저 포기한다(`#5056`).
- `agy`의 승인 번호는 숫자가 아니라 글자다. Codex `app-server`의 승인 번호는 프로세스마다 0부터다. 프로세스 구분값을 붙여 저장하고 답한다. 깨진 출력 한 줄은 건너뛰고 다음 줄을 읽는다.

**결과와 완료.** 리더의 마지막 답이 작업의 결과다. 서버가 그 답으로 확인 요청(`result`)을 낸다. 팀원의 결과는 카드의 요약으로 보인다(§33.3). 결과 제출 도구와 `[done]` 같은 글은 제공자 팀의 완료 근거로 쓰지 않는다. 그래서 팀 명령으로 만든 작업에는 §54.3의 제출 능력 검사를 걸지 않는다.

**사용량(`#4988`).** `usage_ledger`에 턴마다 한 줄, 리더와 팀원을 합친 전체를 적는다. 제공자마다 팀원 몫이 리더의 확정값 안에 있는지, 더해야 하는지, 따로 세는 스레드인지를 팀 읽기 파일의 `share`에 적는다. 합치는 곳은 하나다(`server-rs/crates/af-desk-server/src/providers/team_usage.rs:99`). 팀원 몫은 카드에만 보이고 부모에 다시 더하지 않는다. 취소된 팀원의 `0`이나 더 작은 값은 앞서 본 값을 덮지 않는다.

**도는 값과 확정값(`#4988`).** 네 제공자 모두 도는 중의 환산값이 1만 늘 때마다 그 턴의 행에 `provisional = 1`로 적는다(`server-rs/crates/af-desk-server/src/session_runner/running_usage.rs:214`). 첫 기록도 환산 1만부터다. 비용과 한도는 적지 않는다. 확정값이 오면 같은 행의 도는 값을 대신한다. 더하지 않는다. 확정된 행은 늦은 도는 값이 바꾸지 못한다. Codex만 누적값을 보내므로 아래처럼 늘어난 만큼씩 더한다. 방과 봇 대화는 도는 값을 적지 않고, 끝나거나 멈출 때 마지막으로 본 값을 한 번 적는다. 방과 봇 대화의 팀원 몫은 세지 않는다.

**끊긴 턴(`#4988`).** 서버가 꺼졌거나, 강제로 끝냈거나, 확정값 없이 끝난 턴의 사용량은 이어 해도 오지 않는다. 그래서 프로세스가 0개인 것을 확인한 뒤, 다음 턴과 상한 검사보다 먼저 기록 파일에서 그 턴의 줄만 한 번 읽는다(`server-rs/crates/af-desk-server/src/cut_turn_usage.rs:87`). 모델을 부르지 않는다. 정상으로 끝난 턴에서는 읽지 않는다. 도는 턴은 `desk_flags`의 `usage_open_turn:<세션>:<턴>`에 적고, 정상으로 끝나거나 한 번 되찾으면 지운다. 시작한 지 0.5초 안에 서버가 꺼지면 이 표시가 없을 수 있고, 그 턴은 되찾지 않는다.

| | 읽는 곳 | 고치는 법 |
|---|---|---|
| `agy` | 리더와 팀원의 `transcript.jsonl` | 더한 값이 도는 값보다 크면 대신한다 |
| Claude | 리더의 `<세션>.jsonl`과 팀원의 `subagents/**/agent-*.jsonl` | 메시지 `id`마다 칸별로 가장 큰 값을 한 번만 더한다. 더한 값이 도는 값보다 크면 대신한다. 첫 `result`의 값에 팀원 몫이 이미 들어 있으므로 `result`의 값에는 더하지 않는다 |
| Codex | 리더와 팀원 세션 기록의 `token_usage_record` | 도는 값을 대신한다. 순서는 아래 "빠진 응답" |
| Grok | 없음 | 마지막 어림값을 둔다 |

**Claude의 리더 몫과 팀원 몫.** 스트림에서 `parent_tool_use_id`가 있는 답은 팀원, 없는 답은 리더의 것이다. 도는 값은 둘 중 큰 쪽이다: `result`의 값에 그 뒤의 답을 더한 값, 리더의 답에 팀원 기록을 더한 값. 어느 쪽도 같은 답을 두 번 세지 않는다.

끊긴 턴은 되찾은 뒤에도 `usageComplete: false`다. 만들던 중에 끊긴 답은 기록에 없을 수 있다. 읽지 못하면 마지막 도는 값을 그대로 둔다.

**Codex의 누적값(`#4988`).** Codex 스레드마다 `확정 누적`과 `마지막으로 본 누적`을 둔다(`desk_flags`의 `codex_cum:<세션>:<Codex 스레드>`, `server-rs/crates/af-desk-db-usage/src/write_usage.rs:480`). 적을 때마다 늘어난 만큼을 그 턴의 행에 더하고, 같은 트랜잭션에서 `마지막으로 본 누적`을 이번 값으로 바꾼다. 턴을 확정하면 `확정 누적`도 이번 값으로 바꾼다. 늘어난 만큼은 이렇게 정한다.

1. 이번 누적이 `마지막으로 본 누적` 이상이면 `이번 − 마지막으로 본 누적`이다.
2. 아니고 이 턴에서 그 스레드를 이미 한 번 적었으면 0이다. 늦게 온 값이므로 버리고 두 누적을 바꾸지 않는다.
3. 아니고 `확정 누적` 이상이면 `이번 − 확정 누적`이다. 끊긴 턴의 몫이 이어지지 않은 것이다.
4. 모두 아니면 이번 누적 전체다. 0부터 다시 센 것이므로 `확정 누적`을 0으로 바꾼다.

**늦은 값과 다시 센 값을 가르는 기준.** CLI가 다시 세는 일은 프로세스를 새로 띄울 때만 생기고, 한 턴의 시도는 프로세스 하나다. 그래서 작아진 값은 그 스레드의 턴 안 첫 기록일 때만 다시 센 것으로 본다(3, 4). 둘째 기록부터는 늦은 값이다(2).

- **견주는 값.** 캐시를 더한 입력과 출력이 둘 다 작지 않아야 "이상"이다. 한 번 정한 경우를 모든 칸에 쓰고, 뺀 값이 0보다 작으면 0으로 적는다(`server-rs/crates/af-desk-db-usage/src/write_usage.rs:106`). 모델이 바뀌고 값이 같으면 다시 센 것으로 보는 지금 조건은 새 턴의 첫 기록에만 쓴다. 같은 턴에 쓰면 두 번 센다.
- **예.** 확정 60만에서 80만에 끊기고 이어서 85만이면 합계는 85만이다. 80만에 끊기고 65만으로 이어져 85만이 되면 합계는 105만이다. 80만에 끊기고, 0부터 다시 세어 5만에 또 끊기고, 8만이 되면 합계는 88만이다.
- **빠진 응답.** 강제로 끝나도 Codex의 누적은 이어진다(1). 그러나 `token_count`는 명령이 끝난 뒤에 적혀서, 명령이 도는 중에 죽으면 그 명령을 시킨 응답이 누적에서 영영 빠진다. 세션 기록의 `token_usage_record`에는 있다. 끊긴 턴은 한 트랜잭션에서 이렇게 고친다.
  1. 서버가 놓친 것이 없도록 기록의 마지막 `token_count`를 위 규칙으로 적는다.
  2. 그 턴의 행을 마지막 `token_usage_record`의 `turn_token_usage`로 바꾼다. 더하지 않으므로 여러 번 해도 같다. 팀이면 `root_turn_id`가 이 턴인 기록을 스레드와 턴마다 마지막 하나씩 골라 더한 값이다. 하나라도 읽지 못하면 바꾸지 않는다.
  3. 2에서 `마지막으로 본 누적`은 바꾸지 않는다. 이어진 누적에도 빠진 응답이 없어서, 더해 두면 다음 턴에서 그만큼 다시 빠진다.
  - **한계.** 나중의 CLI가 빠진 응답을 누적에 넣으면 다음 턴에서 그만큼 많이 센다. Codex 버전을 올릴 때 강제 종료와 이어 하기를 다시 재서 알아챈다.

  | 예 | 끊긴 턴 | 다음 턴 | 합계 |
  |---|---|---|---|
  | `app-server`(잼). 확정 29,612, 누적 84,102에서 끊김 | 72,821 | 120,944 − 84,102 = 36,842 | 139,275 |
  | `exec`(잼). 확정 32,936, 누적 83,136에서 끊김 | 67,100 | 117,116 − 83,136 = 33,980 | 134,016 |
  | 두 번 끊김(계산). 첫째 줄의 다음 턴도 누적 102,506에서 끊김 | 72,821, 36,842 | 누적 122,506 − 102,506 = 20,000 | 159,275 |
  | 팀(계산). 리더 72,821. 새 팀원의 두 턴은 30,000과 12,000이고 누적은 38,000 | 114,821 | 팀원 50,000 − 38,000 = 12,000 | 126,821 |

  잰 두 줄의 합계는 기록의 응답을 모두 더한 값과 같다. 팀원 스레드의 `token_usage_record`도 뜻이 같다(잼, `#4988`): `root_turn_id`는 리더의 턴이고 `turn_token_usage`는 그 팀원 턴의 누적이다(17,730 → 35,564).
- **다시 시도.** 이어 하려던 스레드가 없어서 새 스레드로 바뀌면, 도는 값이든 확정값이든 새 스레드로 세고 0에서 시작한다. 시도를 다른 턴 ID로 옮길 때는 행, `usage_open_turn`, `codex_cum`의 턴 ID를 한 트랜잭션에서 함께 옮긴다.
- **되풀이와 팀원.** 같은 턴을 같은 값으로 다시 확정하면 늘어난 만큼이 0이다. 그래도 `provisional`은 0으로 바꾼다. 단, 아래 "옛 기록"처럼 기준 없이 이어 한 턴은 몇 번을 확정해도 `1`로 둔다. 팀원 스레드는 기준이 따로이고 늘어난 만큼만 한 행에 모인다.
- **순서.** 한 대화의 기록은 읽은 순서대로, 앞 기록이 끝난 뒤에 적는다. 확정은 남은 도는 값 기록을 기다린다(`server-rs/crates/af-desk-server/src/session_runner.rs:10119`). 출력은 한 곳에서 차례로 읽고(`server-rs/crates/af-desk-server/src/providers/drivers.rs:3670`), 앞 프로세스를 확인한 뒤 새로 띄운다(`server-rs/crates/af-desk-server/src/session_runner.rs:9770`).
- **한계.** 0부터 다시 센 값이 처음 적을 때 이미 `확정 누적` 이상이면 가를 수 없어 적게 센다. 끊긴 몫이 이어지지 않은 값이 처음 적을 때 이미 `마지막으로 본 누적` 이상일 때도 같다. 지금 코드에도 있는 한계다.
- **옛 기록.** 같은 Codex 스레드의 `codex_cum` 기록만 기준으로 쓴다. `확정 누적`이 없는 옛 기록은 두 값을 `last`에서 시작한다. `usage_ledger`의 앞 행으로 대신하지 않는다. 그 표의 `thread_id`는 우리 대화의 스레드이고 값은 턴의 몫이라 누적값인지 확인할 수 없다. 기준이 없으면 0에서 시작한다. 새로 연 스레드와 새 팀원 스레드는 이것이 정확하다. 이어 한 스레드면 실제보다 많게 셀 수 있으므로 그 턴은 몇 번을 확정해도 `provisional = 1`이고 `usageComplete: false`다. 이때 `codex_cum` 값에 `"baseline": "missing"`과 그 턴의 `missingTurnId`를 남긴다. 다음 턴을 확정해도 `"missing"`은 지우지 않는다. 다음 턴의 행은 늘어난 만큼이 정확하므로 `provisional = 0`이다. 상한 안내가 `옛 대화라 실제보다 많게 셌을 수 있다`를 말하는 근거는 이 값이다(`#4990`).
- **스레드 ID를 읽지 못한 턴.** `codex_cum`을 읽지도 쓰지도 않고, 우리 대화의 스레드 ID로 대신하지 않는다. 받은 값을 그 턴의 값으로 적고 `provisional = 1`로 둔다. 누적이 아닌 값(`is_cumulative = false`)은 위 네 규칙으로 견주지 않고 그 턴의 값으로 적으며 `provisional = 1`로 둔다. 스레드 ID를 알면 `마지막으로 본 누적`만 그만큼 앞으로 옮긴다. 다음 누적값에 그 몫이 들어 있어서, 옮기지 않으면 두 번 센다.
- **한계.** 팀원이 띄운 하위 팀원의 스레드는 기록에서 보이지 않아 세지 않는다.

같은 이름의 칸도 CLI마다 뜻이 다르다. 저장하기 전에 아래 표로 한 번만 맞춘다. 상한, 카드, 비용은 맞춘 값만 쓴다. 맞춘 뒤의 뜻은 하나다: 새 입력에는 캐시가 없고, 출력에는 생각 토큰이 들어 있다.

| | 전체를 얻는 곳 | 입력 칸 | 생각 토큰 | 맞추는 방법 |
|---|---|---|---|---|
| `agy` | `result.usage`(리더만)에 팀원 `transcript.jsonl`을 더함 | 캐시가 없음 | 출력 안 | 생각 토큰을 더하지 않는다(`server-rs/crates/af-policy/src/providers.rs:266`, `#4953`) |
| Claude | 답마다 오는 `model_usage_since_last_result`를 더함(`#4944`) | 캐시가 없음 | 출력 안 | CLI가 차이를 보내므로 앞 값을 빼지 않는다 |
| Codex | 리더와 팀원의 `token_count`를 더함. `app-server`는 스레드별 누적 | 캐시가 들어 있음 | 출력 안 | 입력에서 캐시를 뺀다. 누적값의 차이는 DB에서 한 번만 낸다(`server-rs/crates/af-desk-db-usage/src/write_usage.rs:480`) |
| Grok ACP | `_meta.usage`. 팀원을 띄운 턴은 닫기 전에 `_x.ai/session/usage`로 리더, 팀원, 후속 답의 합을 다시 읽음(`#4946`). 불완전할 때는 아래 "상한" 4. 값은 프로세스마다 0부터 세므로 이은 대화에서 앞 값을 빼지 않는다(잼) | 캐시가 들어 있음 | 출력 안 | 입력에서 `cachedReadTokens`를 뺀다 |

**상한.** 팀 키 하나에 환산 100만 토큰이다. 환산은 새 입력 + 캐시 쓰기 + 출력 + 캐시 읽기 ÷ 10이다. 10이라는 비율과 100만은 한곳의 설정값이다. 비율은 제공자마다 다를 수 있다.

- **팀 키.** `usage_ledger`에서 키가 같은 행을 모두 더한다. 우리 팀은 한 계획의 작업 세션을 모두 더한다. 제공자 팀은 리더와 팀원을 더하고, 팀원을 처음 본 때 그 턴 전체에 키를 붙인다. 작업 세션 안에서 생긴 제공자 팀은 그 작업의 키를 쓴다. 재시작, 계획 수정, 작업 추가 뒤에도 키는 같다. `af` run은 더하지 않는다.
- **시작 직전에도 본다.** 합계가 100% 이상이면 그 키의 작업과 턴을 시작하지 않는다.

1. 80%에 한 번 알린다: `이 팀이 정한 양의 80%를 썼어요.`
2. 100%에 그 키의 도는 턴을 모두 §54.7의 길로 멈춘다. 서버는 CLI 안의 호출을 미리 막지 못하므로 조금 넘을 수 있다.
3. 멈춘 뒤 끝난 팀원의 결과는 남는다. 카드에 `이어 하기` 단추 하나와 `100만을 더 쓸 수 있어요`를 보인다. 사람이 누르거나 새 말을 보내면 남은 작업과 새 턴에 새 키를 붙여 0부터 센다. 서버나 PM이 넣어 둔 말은 그때까지 나가지 않는다.
4. 도는 중에 정확한 값이 없는 Grok은 답 완료 신호 수와 리더 문맥의 크기로 어림한다. 화면에 `약`을 붙이고, 끝나면 정확한 값으로 바꾼다. `usageIsIncomplete: true`였으면 팀원 몫이 뒤에도 오지 않으므로 바꾸지 않고 어림값, `약`, `usageComplete: false`를 그대로 둔다.

**동시 수.** 우리가 시작하는 팀(팀 명령, 이어 하는 팀)은 제공자 팀이 도는 턴이 호스트 전체에서 4개(`sessions.teamTurnLimit`)보다 적을 때만 시작한다. 자리가 없으면 기다린다(`waiting`, `slot`). 대화 도중 모델이 스스로 만든 팀은 멈추지 않고 수에만 넣는다. 그래서 잠깐 4개를 넘을 수 있고, 넘은 동안 새 팀은 시작하지 않는다. 우리 팀의 작업 세션은 기존 자리(§16.7)를 쓴다.

**승인 전에 알린다.** 계획 상세의 항목은 `startable`과 `blocked: {"code","message"}`를 더한다. 시작할 때와 같은 검사를 쓴다. 하나라도 `false`면 승인을 같은 코드로 거절하고 시작은 0이다. HTTP 상태는 `409`다. 예외는 §53.3의 `400` 세 가지(`provider_not_selected`, `unknown_provider`, `unsupported_af_coding_provider`)와 `capability_unavailable`의 `503`이다. 서버 안의 오류(`db_error`)는 `500`이다.

| PM이 스스로 한다 | 사용자에게 묻는다 |
|---|---|
| 보드를 읽고 답하기, 계획 내기, 결과와 실패와 누락을 한 답으로 모으기 | 계획 승인, 작업 더하기와 버리기, 제공자·모델·계정 바꾸기, 범위와 권한 넓히기 |
| (호스트) 선행 작업 뒤 시작, 한도가 풀린 뒤와 재시작 뒤 이어 하기 | 개발 작업 다시 시작, 사용량 더 쓰기, 게시·발송·병합·배포·삭제 |

사용자가 아닌 출처로 깨어난 턴은 읽고 말하기만 한다.

**모델.** 턴과 항목, 말 넣기, 상한, 깨우기는 `pm_work_tasks_model`의 `TT1`~`TT19`·`RQ1`~`RQ3`·`WK1`~`WK5`, 재시작은 같은 모델의 `RR1`~`RR10`·`RF1`~`RF5`, 멈춤은 `abort_model`의 `TS1`~`TS8`과 `SC1`~`SC6`이 검사한다. Grok ACP와 Codex `app-server`의 전송, 승인을 함께 받으며 바뀌는 취소 순서는 각 PR이 `abort_model`을 먼저 고친다. 부류와 지울 조건은 ADR-0041 §7.4다.

## 55. 일반 Desk 대화 삭제 (`#2977`)

> **승인됨(2026-12-23).** 소유자 결정(2026-12-23): 삭제는 바로 영구이고, 끝나지 않은 일이 있으면 거절하며, 프로바이더 폴더는 건드리지 않고, 백업을 되돌릴 때 지운 목록을 다시 적용한다.

대화에는 보관과 삭제가 있다. 보관은 되돌릴 수 있다. 삭제는 되돌릴 수 없다.

- `DELETE /api/sessions/:id`는 로컬 소유자와 `mobile:standard`(허용 프로젝트 안)만 부른다. `mobile:readonly`는 `403`이다. 허용 프로젝트 밖의 대화는 없는 대화와 같은 `404`다.
- 답하는 중, 미결 승인, 대기 중인 말, 열린 터미널, 끝나지 않은 `af` 결속 run(`done`·`aborted`를 확인하지 못하면 끝나지 않은 것이다. 보관해도 같다), 남은 작업 대화, 끝나지 않은 PM 작업, 도는 완료 검사, 예약한 이어 하기가 있으면 `409`와 까닭을 돌려주고 아무것도 바꾸지 않는다. `af` 원장은 고치지 않는다.
- **켜진 대화 예약(§61)이 있으면 먼저 거절한다.** 본문 없이 부르면 `409 session_has_active_schedules`와 `activeScheduleCount`, `pausedScheduleCount`, `schedulesRevision`, `schedules`를 준다. 사람이 그 목록을 보고 확인하면 `{"cascadeSchedules":true,"expectedSchedulesRevision":"…"}`로 다시 부른다. 서버는 대화와 그 대화의 예약·초안을 한 트랜잭션으로 지운다. 확인한 뒤 예약이 바뀌었으면 `409 schedule_revision_conflict`와 지금 목록을 주고 아무것도 지우지 않는다. 위 거절 까닭(답하는 중, 미결 승인, 대기 중인 말 등)은 이 본문으로도 넘어갈 수 없다. 멈춘 예약만 있으면 확인 없이 함께 지운다.
- 프로젝트 자동화(`automations`)와 이미 끝난 예약의 실행 기록은 지우지 않는다. 실행 기록에는 결과 상태와 시각만 남고 지시 문구는 없다.
- 삭제가 받아들여진 때부터 그 대화는 목록, 검색, 조회, 보내기, 되돌리기에 없다.
- 삭제를 받아들이면 `session.deleted` 이벤트(`sessionId`, `projectId`)를 남긴다. 제한된 휴대폰은 허용 프로젝트의 대화와 프로젝트가 없는 대화의 이벤트만 받는다. 끊겼다 다시 이어도 같다.
- 메시지, 첨부, 검색 색인, 대기 중인 말, 이어 쓰기 정보, 할 일을 지운다. 그 대화를 근거로 승인한 기억은 무효로 한다.
- 사용량, 작업 원장, 실행 기록, PR, 커밋, 브랜치는 지우지 않는다.
- 작업 폴더는 §49의 안전 검사와 올린 작업 검사를 모두 지날 때만 지운다. 폴더를 남기면 그 대화의 체크포인트도 남기고 까닭을 돌려준다.
- 프로바이더 CLI가 자기 폴더에 남긴 기록은 지우지 않는다.
- 서버가 중간에 멈추면 다시 켠 뒤 이어서 지운다. 백업을 되돌릴 때도 지운 목록을 다시 적용한다.
- `capabilities`의 `sessions.delete`가 꺼지면 이 경로는 `503 capability_unavailable`이다. 이미 접수한 삭제의 배경 정리는 계속한다.
- 보관·삭제된 세션의 자율 Todo 추적 모드는 항상 `TodoTrackingMode::Disabled`(쓰기 0건)다(D23 S0 + S1C, `ADR-0042`). 대화 삭제 시 해당 세션의 AI 계획 행도 할 일과 함께 지운다.

---

## 56. 턴 중단 사유 구분 (`turns.stop_reason`, `#39`)

- `turns.status = 'interrupted'`는 그대로 유지한다. 기존 상태 전이와 중단 모델(`design/model/src/bin/abort_model.rs`)은 바꾸지 않는다.
- 추가 이관(`20261226090000_turn_stop_reason`)으로 `turns` 표에 nullable `stop_reason TEXT` 열을 더한다. 기존 행과 비-중단 행은 `NULL`이며 직렬화·역직렬화에서 `null`/생략으로 호환된다.
- 중단 사유 값은 다음과 같다.
  - `"user_stop"`: 소유자의 `stop`/`interrupt` 요청 또는 대기 턴 삭제.
  - `"server_restart"`: 서버 부팅 시 고아 `running`/`starting` 턴 복구(`repair_orphaned_running_turns_on_conn`). 이미 저장한 값은 덮어쓰지 않는다(§30.9 ①).
  - `"policy_stop"`: 호스트가 정책 중지·estop 사유(`reason`)로 턴을 중단한 경우.
  - `"system_interrupted"`: 세션 보관, 압축, 새 턴 교체, 사유 없는 호스트 중단 등 그 밖의 중단 경로.
- `TurnRecord`와 `GET /api/sessions/:id`의 턴 객체, `agent.turn.completed`/`agent.turn.cancelled`(`turn.interrupted`) 이벤트의 최상위와 `turn` 객체에 camelCase `stopReason`을 싣는다.
- `app/packages/contracts`의 `Turn`, `TurnCompletedEvent`, `TurnInterruptedEvent`는 `stopReason: z.string().nullable().optional()`로 하위 호환을 유지한다.

---

## 57. 호스트 자원 부족 알림과 실행 중인 로컬 서버 (`hostResources`·`servers`, `#45-be`)

- 기준 시안은 `docs/design/nara/README.md`와 `docs/design/nara/host.js`다. 네 앱은 서버가 보낸 값만 그리고 주소를 직접 조합하지 않는다.
- `GET /api/host/status` 응답(`HostStatusResponse`)에 선택 필드 `hostResources`와 `servers`를 더한다. 두 필드는 `Option`이며 값이 없으면 JSON에서 생략해 기존 응답과 하위 호환을 유지한다.
- `hostResources`(`HostResourcesSnapshot`):
  - `hostName: string | null`: OS 호스트 이름(macOS `scutil --get ComputerName` 캐시, 실패 시 `hostname`; Linux `/proc/sys/kernel/hostname`, 실패 시 `hostname`).
  - `cpuCores: number`: 논리 CPU 수(`available_parallelism`).
  - `loadAvg1m: number | null`: 1분 load average.
  - `cpuBusyRatio: number | null`: `(loadAvg1m / cpuCores)`를 `0.0..=1.0`으로 자른 값.
  - `overloaded: boolean`: `cpuBusyRatio >= 0.85 || loadAvg1m >= cpuCores`.
  - `pressureKind: "cpu" | "memory" | "disk" | null`: 결정적 우선순위는 `cpu`(`overloaded`) > `memory`(`memoryUsedBytes / memoryTotalBytes >= 0.90`) > `disk`(`diskLow`) > `null`.
  - `memoryTotalBytes: number | null`, `memoryUsedBytes: number | null`.
  - `diskTotalBytes: number | null`, `diskFreeBytes: number | null`: `diskFreeBytes`는 서버 `DiskGuard` 값을 재사용한다(테스트 override 포함).
  - `diskLow: boolean`: `diskFreeBytes < MIN_FREE_DISK_BYTES`(2 GiB).
  - `waitingTasksCount: number`: 현재 서버에 대기(`turns.status = 'queued'`, 미보관 세션) 중인 턴 수.
  - `sampledAt: string`: RFC 3339 표본 시각.
- `servers`(`HostLocalServer[]`):
  - `{ port, host, url, label, source: "project" | "agent" | "host", projectId? }`.
  - 서버 자체 리스닝 포트는 제외하고, 4초 TTL 캐시와 `spawn_blocking`으로 가볍게 수집한다.
  - `source` 분류: `"project"`는 등록된 프로젝트 경로와 프로세스 `cwd`를 최장 경계 일치로 먼저 대조하고 `cwd`가 없을 때만 명령줄 인자 경로 토큰 경계 일치로 판별한다(`projectId` 포함, 파일 경로 미노출). 알려진 에이전트·빌드 도우미(`sccache` 등)면 `"agent"`, 그 밖의 로컬 개발·DB 서버는 `"host"`.
  - 정렬: `source` 순위(`project` → `agent` → `host`) 다음 오름차순 `port`.
  - `host`는 `"localhost"`, `url`은 `"http://localhost:{port}"`.
- **표본 시각(`sampledAt`)과 연결 끊김**: `sampledAt`은 정보성 RFC 3339 표본 시각이다. `docs/design/nara/README.md` 기준에 따라 클라이언트는 서버와 연결이 끊기거나 오프라인일 때 자원 부족 알림을 숨긴다(연결이 유지되는 동안 `sampledAt` 경과만으로 알림을 자동 숨기지 않는다).
- **실시간 이벤트**: `host.resources.changed`는 비영속(ephemeral) WebSocket 도메인 이벤트이며 페이로드는 `{ hostResources, servers? }`(`HostResourcesChangedPayload`)다. `servers`는 선택 필드이며 `pressureKind`, `overloaded`, `diskLow`, `waitingTasksCount`, `servers` 가운데 하나라도 실제로 바뀔 때만 발행해 동일 페이로드 반복 전송을 막는다. 일시적인 포트 스캔 실패 시 직전 정상 `servers`가 있으면 압박 상태가 바뀔 때만 이를 유지해 발행한다. 직전 정상 표본이 없을 때 초기 유휴 상태(`pressureKind == null`, `!overloaded`, `!diskLow`, `waitingTasksCount == 0`)면 빈 `servers: []` 이벤트를 발행하지 않고, 압박 상태가 활성 상태이거나 바뀌면 `servers` 필드를 생략(JSON 미포함)해 압박 알림만 발행한다.
- **인증 및 모바일 프로젝트 스코프 필터**:
  - 비인증 호출자: 라이브 HTTP `GET /api/host/status`는 기존과 동일하게 `401`을 반환하며, 어떤 비인증 경로에서도 `hostResources`와 `servers`를 생략한다(호스트·프로세스 정보 노출 0건).
  - 인증된 소유자·데스크톱·웹·무제한 호출자: 전체 `hostResources`와 모든 `servers`를 받는다.
  - 프로젝트 제한 모바일 토큰: 비민감 `hostResources`와 **`source == "project"`이면서 `projectId`가 허용 목록에 있는 서버만** 받는다. `agent`·`host` 서버, 파일 경로, 원본 프로세스 이름은 절대 포함하지 않는다.
  - `host.resources.changed` WebSocket 브로드캐스트는 소켓별로 같은 모바일 프로젝트 스코프 필터를 적용한다. 페이로드에 `servers` 필드가 없으면 그대로 생략을 유지하고(빈 배열을 주입하지 않음), 배열이 있을 때만 허용된 프로젝트 서버만 남긴다.

---

## 58. 실행 가능 파일 표시 메타 (`isExecutable`, `#46-exec`)

- 기준 시안은 `docs/design/nara/README.md`의 "턴 요약과 만든 파일"이다. 실행할 수 있는 파일은 눌러도 바로 열거나 실행하지 않고 알럿으로 이유를 보여 주며, 컴퓨터는 `Finder에서 보기`, 휴대폰은 `내용 보기`를 제공한다.
- 판정 함수는 `af-protocol::file_guard` 한 곳에 둔다(`EXECUTABLE_EXTENSIONS`, `is_executable_name_and_mode`, `is_executable_file`).
- **확장자·번들 검사(OS 무관, 대소문자 무시, 파일이 없거나 심볼릭 링크가 막혀도 항상 수행)**:
  - `.sh`, `.command`, `.app`, `.bash`, `.zsh`, `.csh`, `.ksh`, `.fish`, `.tool`, `.pkg`, `.dmg`, `.mpkg`, `.action`, `.workflow`, `.terminal`, `.scpt`, `.jar`, `.exe`, `.bat`, `.cmd`, `.com`, `.msi`, `.ps1`, `.vbs`, `.scr`, `.appimage`, `.run`, `.bin`, `.deb`, `.rpm`.
  - 경로 구성 요소 중 어느 하나라도 `.app`으로 끝나면(예: `Foo.app/Contents/MacOS/Foo`) 실행 가능으로 본다.
- **OS 실행 권한 비트 검사(Unix, containment·비추적 `symlink_metadata`)**:
  - 안전한 containment 검사를 통과한 `resolved_disk_path`가 있고 `symlink_metadata`로 일반 파일(`is_file() == true`)임이 확인될 때만 `(mode & 0o111) != 0`을 검사한다.
  - 디렉터리는 `.app` 번들이 아니면 항상 `false`로 본다. `stat` 실패는 요청을 실패시키지 않고 확장자 검사 결과로 폴백하며, containment 밖 심볼릭 링크는 따라가지 않는다.
- **HTTP 응답(하위 호환 추가 필드 `isExecutable: boolean`)**:
  - `GET /api/artifacts`, `GET /api/artifacts/:id/meta`: 기존 `ArtifactRecord` 필드를 유지하고 `isExecutable`을 추가한다(`artifact.name`·`artifact.path` 및 안전한 `data_dir` containment 경로 기준).
  - `GET /api/files`: `exists` 여부와 관계없이 `isExecutable`을 추가한다. 기존 `403 forbidden_file`·`400 invalid_path` 응답은 바꾸지 않는다.
  - `GET /api/sessions/:id/files/content`: `isExecutable`을 추가한다.
  - `GET /api/sessions/:id/files`, `GET /api/projects/:id/files`: 각 항목(`FolderFileEntry` / `SessionFileEntry`)에 `isExecutable`을 추가한다. 일반 파일은 이미 조회한 `metadata()`의 Unix `+x` 비트를 재사용하고, 디렉터리와 심볼릭 링크는 추가 `stat` 없이 이름·번들 검사만 수행한다.
- `app/packages/contracts`의 `Artifact`, `FileContent`, `SessionFileEntry`, `SessionFileContent`는 `isExecutable: z.boolean().optional()`로 하위 호환을 유지한다.

---

## 59. 직접 확인 (`#3223`)

사람이 앱을 직접 만져 본 결과를 대화에 남긴다. 저장, 상태, 판정은 서버가 한다. 앱은 보여 주고 사람의 선택을 보낸다. 프로바이더 이름과 모델 이름으로 나누지 않는다.

- **완료가 아니다.** 확인 결과는 `run.done`, 병합, 릴리스, 카드 완료, QA 판정(§27)을 만들거나 바꾸지 않는다. 모두 `맞아요`여도 같다. 이 기능은 `af`를 부르지 않고 `af` 원장에 쓰지 않는다. 완료 판정은 `run.done`뿐이다.
- **목록 만들기.** 사람이 `POST /api/sessions/:id/human-checks`(본문 `{"requestId"}`)를 부를 때만 만든다. 서버는 그 대화에 확인 목록을 부탁하는 말을 기존 보내기 경로로 보낸다. 답하는 중이면 줄 선 말 규칙(§7.4)을 따른다. 화면의 말은 짧은 한 줄이고, 답의 형식 안내는 프로바이더에게만 더한다. 같은 `requestId`를 다시 보내면 말을 더 보내지 않는다. 다른 턴의 요청과 답에는 형식 안내를 더하지 않고 목록을 읽지 않는다.
- **목록 읽기.** 서버는 그 턴의 답에서 `human-check` 코드 블록(JSON)을 읽는다. 항목은 1–10개다. 항목마다 `question`(필수, 200자), `how`(200자, 선택), `device`(64자, 선택)다. 모르는 필드는 버린다. 블록이 없거나 형식이 틀리면 목록을 만들지 않고 요청을 `failed`와 이유로 남긴다. 다른 프로바이더나 모델로 바꿔 다시 부르지 않는다. 항목의 글은 보여 주기만 하며 명령으로 실행하지 않는다.
- **새 목록.** 다시 부탁하면 새 목록을 만든다. 옛 목록과 결과는 지우지 않는다. 화면의 기본은 가장 새 목록이다.
- **결과 남기기.** `PUT /api/sessions/:id/human-checks/:checkId/result`. 본문은 `result`(`matches` | `differs` | `skipped`), `note`(한 줄, 400자, 선택), `attachments`(사진만, 선택), `codeState`(목록 읽기가 준 값)다. 사진은 채팅 첨부와 같은 한도(4장, 장당 8MiB, 합 12MiB)와 같은 저장·등록 경로를 쓴다. 같은 항목에 다시 남기면 새 행을 더하고 가장 새 행이 지금 결과다. 옛 행은 지우지 않는다.
- **누가·언제.** 서버가 인증 정보에서 정한다. 본문 값은 쓰지 않는다. 라벨과 종류는 §27.2의 `approvedBy`·`approvedByKind` 규칙을 따른다.
- **어느 코드.** 서버는 그 대화의 작업 폴더에서 커밋(`commitSha`)과 커밋하지 않은 변경까지 담은 트리 값(`codeState`)을 읽는다. 결과에는 앱이 함께 보낸 `codeState`를 적는다. 사람이 보고 있던 코드를 남기기 위해서다. 목록을 읽을 때 지금 값과 다르면 `stale: true`(옛 결과)다. git 저장소가 아니거나 읽지 못하면 셋 다 `null`이며 앱은 "코드 확인 불가"를 보인다. 서버는 사람의 기기에 깔린 앱이 이 코드로 만든 것인지 확인하지 않는다.
- **다시 시키기.** `POST /api/sessions/:id/human-checks/:checkId/ask-fix`(본문 `{"requestId"}`). 가장 새 결과가 `differs`일 때만 된다(아니면 `409 check_not_differs`). 서버가 저장한 볼 것, 해 볼 것, 적은 글, 사진, 커밋으로 말을 만들어 **같은 대화**에 기존 보내기 경로로 보낸다. 그 말의 권한, 줄 서기, 멈춘 말 규칙은 사람이 직접 보낸 말과 같다. 같은 `requestId`는 한 번만 보낸다. 결과를 남기는 것만으로는 AI에게 아무것도 보내지 않는다.
- **읽기.** `GET /api/sessions/:id/human-checks`는 `codeState`, 마지막 요청의 상태(`waiting` | `ready` | `failed`, 이유), 목록과 항목, 항목마다 `result`(없으면 `null`, 있으면 결과·글·사진 id·커밋·라벨·시각·`stale`)를 준다. 남은 수와 종류별 수도 서버가 센다.
- **권한.** 쓰기는 사람 호출자(`desktop_owner`, `ssh_attach`, `mobile:standard`)만 한다. 봇, 대화의 도구, 그 밖의 호출자는 `403 owner_required`다. 에이전트가 확인 결과를 대신 남기는 도구는 만들지 않는다. 휴대폰 규칙은 §7.6을 따른다.
- **완료 검사 표시.** 결과는 지금 코드를 검사한 완료 검사 항목의 `behaviorCheck`(§51.5.1)에 쓴다. 가장 새 목록만 근거가 되므로 새 목록을 만들면 그 값은 `unconfirmed`로 내려간다. 이 값도 완료가 아니다.
- **사건.** 목록이 생기거나 요청이 실패하거나 결과가 남으면 기존 `session.updated`를 보낸다. 앱은 이 사건에서 다시 읽는다. 새 사건 이름, 새 대화 항목 종류, 새 상태 값은 더하지 않는다.
- **끄기.** 목록 부탁, 형식 안내, 블록 읽기는 지워도 되는 보조(Class B)다. `AFDESK_B_OFF=1`이면 목록 만들기를 `503 capability_unavailable`(`sessions.human_checks`, `disabled`)로 거절하고 블록을 읽지 않는다. 이미 있는 목록 읽기와 결과 남기기, 다시 시키기는 그대로 된다.

---

## 60. 코딩 턴 경과·남은 시간 표시 및 읽기 전용 환경·하네스 진단 (`CD-G6`)

삭제 가능 Class B 격리 모듈(`server-rs/crates/af-desk-server/src/turn_budget_diagnostics.rs`)이 실행 중 코딩 턴의 비권위 시간 메타데이터와 소유자 전용 읽기 전용 환경·하네스 진단을 제공한다. 완료 판정(`run.done`)·`af` 원장·DB 쓰기 권한은 0건이다.

- **세션·스냅숏 안정 필드 (`GET /api/sessions/:id`, `GET /api/sessions/:id/snapshot`)**:
  - Class B 활성 상태에서 응답(또는 페이지) 내 `turns` 배열에 `running`·`starting`·`queued` 턴이 있을 때만 `turnTiming`을 포함한다.
  - `GET /api/sessions/:id`의 강한 `ETag`/`304 Not Modified` 보존을 위해 매 조회마다 변하는 `elapsedMs`·`remainingMs`·`nearingBudget`를 포함하지 않으며 강제 `Cache-Control: no-store`를 설정하지 않는다(`/api/sessions/:id/snapshot`도 강제 `no-store`를 추가하지 않으며 ETag는 붙이지 않는다).
  - 필드: `turnId`, `startedAtMs`, `startedAtSource`(`agent.turn.started` | `turn.started_at`), `budgetMs`(`AFDESK_TURN_TIMEOUT_SECS` 또는 기본 `turn_timeout_duration()`, `queued` 턴은 `null`), `inactivityBudgetMs`(무활동 600초 기본 조기 종료 상한·`budgetMs` 이하, `queued` 턴은 `null`), `budgetSource`(`default_turn_timeout` | `env:AFDESK_TURN_TIMEOUT_SECS` | `queued_not_started`), `isRunDoneTruth`(`false` 고정).
  - `running`·`starting` 턴의 `startedAtMs`는 `agent.turn.started` 이벤트 시각을 우선 사용해 큐 대기 시간을 실행 경과에 합산하지 않으며, 이벤트가 없을 때만 `turns.started_at`으로 폴백한다.
- **읽기 전용 환경·하네스 진단 (`GET`/`HEAD /api/diagnostics/harness`)**:
  - **권한**: `mobile:standard`·`mobile:readonly`·`qa:node` 토큰은 `auth.rs`와 `mobile_project_scope.rs`(`DeniedForMobile`)에서 fail-closed 거부하고, 핸들러도 `is_owner_approval_actor`가 아닌 모든 호출자에 `403 owner_required`를 반환한다.
  - **응답(`afdesk.harness-diagnostics.v1`, `Cache-Control: no-store`)**: `readOnly: true`, `isRunDoneTruth: false`, `classBOffEnv: "AFDESK_B_OFF"`, `classBDisabled`, `unshipTriggerDefined`, `providers`(`SupportedProvider::ALL` 설명자 레지스트리 기반, 프로바이더 이름 분기 0건, `spawn_blocking` + 2초 상한), `afCli`(실패·빈 값 제외 캐시 또는 단일 2초 데드라인·경량 실행 파일 확인·프로세스 그룹 정리·`AF_HUMAN_SURFACE` 제거·256바이트 상한 읽기 전용 `--version` 프로브, 허용 버전 토큰만 추출해 절대 경로·비밀 원천 차단), `storage`(`spawn_blocking` + 2초 상한, `diskLowThresholdBytes`는 `disk_guard.rs`·`§57`과 동일한 `2 GiB`, 압력 등급 `ok` | `low` | `critical` | `unknown`), `turnBudget`(활성 턴 최대 64건 요약; `timing`에 안정 필드에 더해 실시간 `elapsedMs`, `remainingMs`(0 하한 클램프, `queued` 턴은 `null`), `nearingBudget`(80% 이상 정수 판정, `queued` 턴은 `false`) 포함).
  - 환경변수 값, 토큰, vault 항목, 실행 파일·데이터·임시 디렉터리 절대 경로를 응답에 노출하지 않는다.
- **끄기 및 삭제 조건 (`AFDESK_B_OFF=1`)**:
  - `AFDESK_B_OFF=1`이면 세션 조회 응답에서 `turnTiming`을 생략하고, `GET`/`HEAD /api/diagnostics/harness`는 `classBDisabled: true`, `turnTimingEnabled: false`, `activeTurnCount: 0`, `activeTurns: []`를 반환한다.
  - Unship 시 세션 조회에서 `turnTiming`이 생략(`AFDESK_B_OFF=1`과 동일)되고 `/api/diagnostics/harness` 라우트는 제거(`404`)된다. 세부 목록과 3~6개월 정기 감사 기준선은 `docs/adr/0002-deletable-harness-working-bots-and-rust-core.md` §2.3 및 `docs/adr/0023-large-codebase-context-scoping-and-harness-boundaries.md` §2.5/§2.6을 따른다.

---

## 61. 대화 예약 (`#5230`)

> **승인됨(2027-01-02).** 소유자 결정: 일반 대화 안에서만 만들고, 사람이 다음 3회를 보고 한 번 확인해야 켜지며, 놓친 회차와 겹친 회차는 건너뛴다.

대화 예약은 정해진 시각마다 **같은 대화**에 말을 보내는 반복 예약이다. 프로젝트 자동화(`automations`)와 다른 기능이고 표도 다르다. 자동화 목록에는 대화 예약이 없고, 대화 예약 목록에는 자동화가 없다.

### 61.1 만들기와 켜기

- **초안은 실행하지 않는다.** 초안은 사람이 HTTP로 만들거나 에이전트가 `propose_schedule`로 제안한다. 어느 쪽이든 켜는 길은 사람의 `confirm` 하나다.
- **시각은 추정하지 않는다.** 주기나 시각이 없으면 초안은 `needs_input`이고 `questions[].reason`이 `missing_cycle`, `missing_time`, `missing_weekday`, `missing_day`, `one_time`, `unsupported_cycle` 중 하나다. "30분 뒤 한 번" 같은 한 번짜리 요청은 `one_time`이다. 반복으로 바꿔 저장하지 않는다. 원문의 시각이 둘 이상이거나(`매일 오전 9시와 오후 6시`, `매일 9, 18시`) 하나라도 읽지 못하면 `unsupported_cycle`이다. 간격 주기에 시각이 함께 있어도(`매일 9시부터 3시간마다`) 같다. 날짜만 있는 월간·연간 주기(`매월 1일, 15일`)는 `missing_time`이다. `오전`·`오후`는 바로 뒤의 시각에만 붙인다. 시간대는 보낸 값, 프로젝트 시간대, 호스트 시간대 순서로 정한다.
- **확인.** `confirm`은 화면에 보인 `nextRunsMs` 3개와 `autonomy`를 그대로 돌려보낸다. 서버가 다시 계산한 값과 다르면 `409 schedule_draft_changed`와 `current`를 주고 켜지 않는다.
- **켜진 예약 편집.** 이름만 바꾸면 바로 저장한다. 실행 시각이나 지시 문구를 바꾸면 `confirmedNextRunsMs`와 `confirmedAutonomy`가 있어야 한다. 없거나 다르면 `409 schedule_confirmation_required`와 `preview`를 주고 아무것도 바꾸지 않는다. 다시 확인하면 권한도 그때 값으로 새로 적는다.
- **허용 대화.** 일반 대화만 된다. PM 대화, 작업에 묶인 대화, 봇·자동화가 연 대화, 읽기 전용 곁가지 대화는 `409 schedule_session_not_allowed`다. 보관한 대화는 `session_archived`, 보관한 프로젝트는 `project_archived`다.

### 61.2 에이전트 도구

- 도구는 `propose_schedule` 하나다. 켜기, 편집, 실행, 삭제 도구는 만들지 않는다.
- 사람이 보낸 턴이고 허용 대화일 때만 붙인다. 예약, 작업, 봇, 무인 턴에는 붙이지 않는다. 일상 대화(`general`, `ideation`, `doc`)에는 이 도구만 붙인다(토큰 역할 `session_schedule`). 나머지 대화의 토큰 역할은 `session_work_items_and_schedule`이다. 둘 다 그 턴 동안만 유효하다.
- 입력은 `promptMd`, `scheduleQuotes`(사용자가 쓴 시각 표현의 원문 1–4개), 선택 `title`이다. 원문이 비었거나 그 대화에서 사람이 보낸 말에 없으면 `schedule_source_unverified`로 거절하고 앞 초안은 그대로 둔다. 숫자나 낱말을 잘라 낸 원문도 거절한다(`19시`에서 `9시`, `3시간마다`에서 `3시`). 에이전트의 글과 도구 출력은 근거가 되지 않는다. 사람이 메시지에 붙여 넣은 글은 직접 친 글과 구분하지 못한다. 그래도 초안까지만 만들고 확인 전 실행은 0회다.
- 범위 도구를 붙일 수 없는 프로바이더에서는 앱이 `scheduleText`로 초안을 만든다.

### 61.3 실행

- **회차당 턴 하나.** 회차 키는 `schedule:<scheduleId>:<slotMs>`다. 다음 시각 옮기기, 실행 기록, 턴 접수를 한 트랜잭션으로 한다. 재시작이나 중복 처리에도 같은 회차의 턴은 최대 1개다.
- **못 하는 회차는 쌓지 않는다.** 정기 회차는 `skipped`, `지금 실행`은 `rejected`로 까닭과 함께 적는다. 까닭은 `missed`, `turn_running`, `waiting_for_user`, `limit_resume_waiting`, `messages_waiting`, `workspace_busy`, `automations_paused`, `unavailable`, 보관·복원 사유, §30.2의 거부 코드다.
- **한도 예약이 먼저다.** §30.1의 한도 재개나 알림 예약이 대기 중이면 회차를 `limit_resume_waiting`으로 넘기고 그 예약은 지우지 않는다. 턴을 접수하는 트랜잭션 안에서 다시 확인한다.
- **작업 폴더.** 쓰기 권한이 있는 회차는 쓰기 임대를 얻은 뒤 접수하고 그 임대를 턴에 넘긴다. 같은 폴더의 다른 회차는 `workspace_busy`다.
- **놓친 회차.** 꺼짐이나 잠자기로 지난 회차는 실행하지 않는다. 한 행에 `missed`와 `missedCount`(최대 500)로 적는다.
- **권한.** 확인할 때의 권한과 실행할 때의 권한 중 좁은 쪽을 쓴다. 뒤에 대화 권한을 넓혀도 따라가지 않는다. 보호 경로 판정과 완료 검사(§51)의 자동 수정 턴에도 좁은 쪽을 쓴다. 무인 턴이므로 승인 질문은 §30.5대로 자동으로 거절한다.
- **이어 하기(§30.9).** 예약 턴이 한도나 재시작으로 끊기면 기존 이어 하기가 잇는다. 실행 기록의 `resumedTurnId`가 이은 턴을 가리키고 승인 권한도 그대로 적용한다. 예약은 같은 회차를 다시 시작하지 않는다.

### 61.4 멈추기

- `settings.automations.enabled=false`면 대화 예약도 모두 쉰다. 다시 켜면 다음 회차부터 한다. 예약 상태는 바꾸지 않는다. 팩토리 `kill-switch`와 별개다. 예약 회차의 판정은 `desk_flags.estop`을 읽지 않는다(2027-01-02 소유자 결정). 모든 턴이 함께 쓰는 러너의 확인은 #5237에서 없앤다.
- 대화나 프로젝트를 보관하면 켜진 예약은 `paused`가 된다(`pauseReason` `session_archived`, `project_archived`). 보관을 풀어도 저절로 켜지지 않는다. 백업을 되돌리면 모든 예약이 `host_restored`로 멈춘다. 셋 다 사람이 `resume`한다.
- 일시정지는 앞으로의 회차만 막는다. 이미 도는 턴은 멈추지 않는다.

### 61.5 HTTP

쓰기 본문에는 모두 `requestId`(1–128바이트)가 있다. 같은 요청을 다시 보내면 `idempotentReplay: true`다. 같은 `requestId`에 다른 본문이면 `409 request_id_reused`다. `expectedRevision`이 옛 값이면 `409 schedule_revision_conflict`와 `current`를 주고 쓰지 않는다. `지금 실행`을 동시에 두 번 보내도 턴은 하나이고 늦은 쪽은 `idempotentReplay: true`다.

| 경로 | 하는 일 |
|---|---|
| `GET /api/sessions/:id/schedules` | 그 대화의 초안과 예약, `schedulesRevision`, `access`, `automationsEnabled` |
| `POST /api/sessions/:id/schedule-drafts` | 초안 만들기. `schedule`이나 `scheduleText` 중 하나 |
| `PATCH`·`DELETE /api/sessions/:id/schedule-drafts/:draftId` | 초안 고치기·취소 |
| `POST /api/sessions/:id/schedule-drafts/:draftId/confirm` | 확인하고 켜기 |
| `GET`·`PATCH`·`DELETE /api/sessions/:id/schedules/:scheduleId` | 상세·편집·삭제 |
| `POST /api/sessions/:id/schedules/:scheduleId/{pause,resume,run}` | 일시정지·재개·지금 실행 |
| `GET /api/sessions/:id/schedules/:scheduleId/runs` | 실행 이력. `limit`(1–100, 기본 20), `cursor` |
| `GET /api/session-schedules` | 전체 목록. `projectId`, `state`로 거른다. 행의 동작은 일시정지와 삭제뿐이다 |

- **권한.** 쓰기는 로컬 소유자와 `mobile:standard`만 한다. `mobile:readonly`는 읽기만 된다. 허용 프로젝트 밖의 대화는 `404`다. 도는 턴의 `status`는 `turns`에서 읽는다. 완료 판정이 아니다.
- **알림.** 예약이 바뀌면 WS 프레임 `{"type":"session_schedules","action":"updated","projectId","sessionId","revision","at"}`을 보낸다. 앱은 다시 읽는다. 보관으로 멈출 때는 `session.updated`, 턴이 끝날 때는 기존 턴 이벤트가 온다.

---

## 변경 기록

### 2027-01-02 · U18 0단계 계약·형식 모델·ADR·아키텍처 경계 (`§26.1`·`§28`·`§30.1`, #5286)

하이브리드 C안(바깥 고정 워크플로 + 안쪽 단계별 제한 ReAct)과 B안 격리 시범 엔진 계약을 확정했다. `design/model/src/bin/abort_model/workflow_trial_stop.rs`를 `cfg` 비의존 `check_step(prev, next)`·`check_state(next)` 기반으로 작성해 2단계 호출/취소/세대 교체/동시 `adopt`/재시작 경합과 보호 7종 변이 검출(7/7)·순환 없음(`cycle=None`)·반례 0건(상태 1539·전이 2727)을 확인했다. `§26.1`에 시범 실행 경로(`/api/bots/:botId/workflow-trials/*`), WS `workflow.trial.updated`, `workflow_definition_versions` 판 보관·리플레이(`runNumber`, `snapshot.nodes[]`, `displayState`), 새 단계(`extract`, `bot_turn`, `bounded_repair`, `effect_send`, `parallel`), `workflow_trial_effects`(`dispatchable: false`), `links.check` `preserve` 잠금 및 `taint`/`authority_ceiling` 단조성, `verifiedTrialReceipt` 이중 만료(`adoptionExpiresAt=15m`, `badgeExpiresAt=30d` — `behaviorSha256`·`policyEpoch`·`toolsSha256` 기준), v1 소유자 전용 쓰기·모바일 읽기 전용, 시간 상한(`Stage 1 25s / Stage 2+ 10m`)을 적었다. `§28`에 표지 3종(`bots.workflow_trials`의 `/api/bots/*/workflow-trials`·`/api/bots/*/workflow-trials/**` 게이트, `bots.workflow_trial_repair` 기본 꺼짐, `bots.workflow_bounded_repair` 기본 꺼짐)을 추가했고, `§30.1`에 시범 실행 두 경로(`/api/bots/:botId/workflow-trials`, `/confirm`)를 `host_boot_hold`·`scope_paused`·`project_paused` 정지 대상 실행 지점으로 등록했다. `ADR-0033`에 §2.1 기본 꺼짐 기능 표지 예외와 `U18-T`/`U18-B` 행(Tier 1 `30회 / 30만 토큰`, Tier 2 `최대 388회` 또는 실사용 `30건`)을, `ADR-0002` §2.3에 Class A/B 경계와 Unship 조건을, `.agent-flow/arch-rules.toml`에 `workflow-trial-no-live-dispatch-or-af`(`transitive = true`, `af_desk_direct_api`·`af_desk_qa_browser` 등 별칭 크레이트 차단 포함)와 `workflow-trial-no-direct-af-exec`(`transitive = false`, `af_exec`·`af_desk_core` 분리) 규칙을 추가했다. 제품 코드(`server-rs/`·클라이언트)는 바꾸지 않았다.

### 2027-01-02 · 전체 봇 멈춤(E-Stop) 전면 폐기 2단계: 이행 함수 준비와 복원 크래시 경계 정정 (`§26.3`·`§26.4`, #5237)

복원 교체 단계에서 `settings.json` 저장과 DB `rename()` 사이에 크래시가 나면 라이브 DB에 따라 복구가 갈린다고 `§26.4`를 고쳤다. `live=1`이면 다음 부팅이 이행을 재실행하고, `live=0`이면 복원을 다시 실행하며 자동화 꺼짐만 남는다. `design/model/src/bin/abort_model/estop_retirement.rs`에 두 경로를 먼저 넣고 반례 0건을 확인했다. 스테이징 정화 목록에서 `automations.enabled = 0`을 뺐다. 전역 자동화는 교체 단계의 `settings.json`에서만 끄고, SQLite의 개별 `automations.enabled`는 보존한다. 이행 함수는 `af-desk-db`의 `estop_retirement`에 준비했고 부팅과 복원에는 아직 연결하지 않았다. 닿는 패키지: `af-desk-db`, `af-desk-db-bots`, `af-desk-db-delivery`, `af-desk-server`.

### 2027-01-02 · 대화 예약 (`§28`·`§55`·`§61`, #5230)

같은 대화에 반복해서 말을 보내는 예약을 더했다. 사람이 다음 3회를 확인해야 켜진다. 켜진 예약이 있는 대화의 삭제는 먼저 거절하고, 목록을 확인한 뒤에만 함께 지운다. 표 `session_schedules`, `session_schedule_drafts`, `session_schedule_requests`, `session_schedule_runs`와 표지 `sessions.schedules`를 더했다. `automations`의 표와 동작은 그대로다. 닿는 패키지는 `af-protocol`, `af-desk-db-base`, `af-desk-db-sessions`, `af-desk-db`, `af-desk-server`다.

### 2027-01-02 · 전체 봇 멈춤(E-Stop) 전면 폐기 1단계: 형식 모델·ADR-0035·계약 개정 (`§7.7`·`§11`·`§26.3`·`§26.4`·`§30.2`·`§30.3`, #5237)

2027-01-02 소유자 결정(`#5237`)에 따라 전역 E-Stop(`desk_flags.estop`, `POST /api/bots/estop`, `/release-challenge`, MCP `desk_bots_estop`)을 전면 폐기하고 독립 안전장치(`host_boot_hold`, `scope_paused`, `project_paused`, `settings.automations.enabled`, 개별 봇/대화/작업/루틴/그룹방 중지)와 단조 증가 `estop_epoch` 세대 카운터만 보존하는 5-PR 전환 계약을 확정했다. `design/model/src/bin/abort_model/estop_retirement.rs`, `design/model/src/bin/policy_model/estop_retirement.rs`를 추가하고 `abort_model`(모델 16·`d22_orchestration`·`session_stop`), `gates_model`(`d22_gates`), `factory_loop_model`을 개정했다. `docs/adr/0035-promise-ledger-and-single-policy-function.md`에 §11 개정 절을 더했고, 이 문서에 구버전 `desk_flags.estop = 1` DB 1회성 안전 이행 7대 불변식(`migrate.rs:874` 선행 실행, `host_adopt.rs:2563-2592` 복원 재기록 중지, `estop_epoch` 보존, 봇 `paused`·자동화/override 정리·팩토리 `assisted`·`ESTOPPED` 방 해소, `410 Gone` `estop_retired`, 이행 성공 후에만 임시 `estop: false`, `GET /api/bots/status` 필수 `ok`·`botCount`)을 명문화했다. 1단계는 `design/model/`, `docs/adr/`, `design/SPEC/` 문서·모델만 변경한다.

### 2027-01-02 · 설치 출처 미상(`install_origin_unknown`) 소유자 확인 복구 (`§20.2`·`§30.1`·`§30.2`·`§30.4`, #4973)

`LimitResumeInstallOrigin::OwnerConfirmed`(`"owner_confirmed"`)와 `Unknown -> owner_confirmed` 단방향 소유자 확인 복구 예외를 확정했다. `owner_confirmed`는 `existing_install`을 재사용하지 않으며 모드 미기재 시 `"manual"`로 해석한다. `settings.json`이 정상 판독되고 `providers.allowlist` 키가 부재(`[]` 제외)이며 출처가 `Unknown`이면 세션 생성·세션 턴은 `409 install_origin_unknown`, `POST /api/policy/evaluate`와 `executionMatrix`는 HTTP 200 본문 `code: "install_origin_unknown"`과 복구 안내를 반환하고 일시 오류 재시도·한도 재개·재시작 자동 이어 하기는 `0`건으로 유지한다. 소유자 전용 HTTP API(`GET`/`POST /api/settings/install-origin/recovery`)와 정지 잠금을 잡는 `af-desk-host host confirm-install-origin [--inspect | --confirm]`이 같은 단일 복구 트랜잭션을 호출하며 `afdesk-release.py`가 `owner_confirmed`를 허용한다. 닿는 패키지는 `af-desk-db-base`, `af-desk-db`, `af-desk-server`, `deploy/vm/afdesk-release.py`다.

### 2027-01-02 · Desk 서버 배포와 자동 복귀의 구현 상태 문구 (`§23.1`·`§38`, #2575)

`#2576`, `#2577`, `#2578`이 병합된 뒤에도 남아 있던 "구현 전" 문구를 지금 상태로 고쳤다. 시험이 확인한 것과 `[미확인]`을 나눠 적었다. 실제 VM에서 확인하기 전이므로 표지 `updates.server_deployment`는 계속 꺼 둔다. 표지를 여는 조건과 배포 규칙은 바뀌지 않는다. 제품 코드는 바꾸지 않았다.

### 2027-01-02 · 보드 `provider_block` 첨가·리뷰어 인증 경고·`baseOid` 자동 조회 (`§19`·`§20.3`·`§54`, #5201)

`af-board/1` `runs[]`에 읽기 전용 안정 첨가 필드 `provider_block`(`null` 또는 `{ category, exhausted, retry_at, error_seq }`)을 더했다. `exhausted == true`일 때만 Desk가 `review/<error_seq>.unavailable.json` 1개를 조상 심볼릭 링크 차단·`O_NOFOLLOW`·4096B 상한으로 읽어 `run_blocked` 안내(원장 직접 읽기 금지)를 표시하며, 보관된 대화 INBOX 알림(`§20.3`)도 `provider_block.exhausted == true`를 포함한다. `provider_block.retry_at`은 `decision.retry_after`(정책 백오프 포함)를 쓴다. `plan_slices`는 `baseOid` 생략·`null`·빈 문자열·공백 시 git `HEAD`를 자동 조회하고, `PlanWarnings`에 `reviewer_auth_missing`(`af doctor` `host.reviewer_auth`, `unblock: null`)을 추가했다. 닿는 패키지는 `af-core`, `af-cli`, `af-desk-db-sessions`, `af-desk-server`다.

### 2027-01-01 · MCP 도구 이름에서 점을 없앰 (`§26.3`·`§46.3`·`§54.3`·`§54.5`·`§54.6`, #5043)

agy는 점이 든 도구 이름을 거절한다. 그래서 작업 결과 제출과 할 일 도구를 쓰지 못했다. 도구 14개의 점을 `_`로 바꾸고 이름 규칙을 §54.5에 적었다. 옛 이름의 호출은 첫 배포판 뒤 90일까지 받는다. 도구의 권한, 입력, 출력, 상태 전이는 그대로다. 닿는 패키지는 `af-desk-server`다.

### 2027-01-01 · 완료 검사의 명령 통과와 동작 확인 구분 (`§51`·`§59`, `ADR-0038` §7)

소유자가 표시를 먼저 나누고 그다음에 완료 검사를 켜는 순서를 승인했다. §51.5에 `behaviorCheck`를 더하고 통과 문구를 "검사 명령 통과"로 바꿨다. 근거는 이미 저장하는 직접 확인 결과(§59)만 쓴다. "동작 확인"은 서버가 아는 지금 코드에만 붙고, 코드가 바뀐 것을 알면 내린다. 새 표, 열, 사건 이름은 없다. 연쇄의 상태 전이도 그대로다. §51.8의 여는 조건에 네 앱의 구분 표시를 더했다. 표지는 아직 `disabled`다.

### 2026-12-31 · PM 작업의 실행 조건 분리 (#4804)

소유자 승인에 따라 §53.3과 §54.3에서 코딩 시작은 붙이기 능력을, 작업 세션은 결과 제출과 격리를 확인한다. 활성 상태, 승인, 중단, 외부 발송과 완료 규칙을 유지한다.

### 2026-12-31 · 작업자가 선택한 파일만 조회 (#4794)

§7.6·§53.3·§54.3–4에서 선택형 전문 폴백과 제출 불가 작업의 늦은 감지를 바꾼다. 필수·직접 지정과 §54.7의 재개 규칙은 유지한다. 대상은 Desk 세션·봇·PM과 코어 런 번들이다. 구현은 #4773, #4775–#4781, #4795–#4797에서 추적한다.

### 2026-12-29 · `P0-05`·`P0-06` 소유자 승인 `design-change` 반영 (`§26`·`§28`, `ADR-0043`)

소유자 `design-change` 승인(2026-12-29 07:52 KST)을 기록해 프로젝트 개선 보고서·독립 반증 검토·선택 승인 계약을 정본에 반영했다. `§26.2`에 `/api/projects/{projectId}/self-improvement/reports`(`POST` 생성, `GET /{reportId}` 조회, `POST /{reportId}/refute` 독립 반증, `POST /{reportId}/select` `P0-06` 예약)와 오류 코드(`404 report_not_found`, `403 owner_required`, `400 invalid_request`, `409 request_conflict`, `409 stale_report`, `409 reviewer_unavailable`, `409 refutation_required`, `409 selection_conflict`, `403 report_only`), 멱등성·근거 대조·독립 반증·`AFDESK_B_OFF=1` 하 Class A/J 강제 규칙을 추가했다. `§28`에 `bots.project_improvement`(기존 `selfImprovement.enabled` 연동)와 `bots.project_improvement_handoff`(`P0-06` 완료 전까지 `disabled`) 표지를 추가했다(`capabilities.schema` `1` 유지).

### 2026-12-29 · `R0-03` 소유자 승인 `design-change` 반영 (`ADR-0044`, `§7.6`·`§27`·`§28`)

소유자 `design-change` 승인을 기록해 영지식 E2EE 원격 중계(`encrypted-remote`)와 하이브리드 PM 멀티호스트 병렬 실행의 Phase 0 정본 계약을 반영했다(문서·계약 전용, 코드 무변경). `docs/adr/0044-zero-knowledge-e2ee-remote-relay-and-hybrid-pm.md`를 신설하고 `docs/adr/README.md`에 등록했다. `§7.6` 접근표에 `encrypted-remote` 옵트인 행(루프백 유지, 서울 아웃바운드 `Noise_IK_25519_AESGCM_SHA256`, 기본 `mobile:readonly`, `quarantine`·`adopting` 거절, `boot-hold` 중 신규 등록·변경 거절, 설치 토큰 외부 반출 금지, fail-closed·평문 폴백 금지, 네트워크 전환과 중단/철회 분리)을 추가하고, `§27.2`에 `qa:node`의 옵트인 `encrypted-remote` 아웃바운드 E2EE 전송 선택지(§27.3 5단계 결속 사슬·공인 인바운드 0개·현재 활성 임대 검증·호스트별 저널 분리, 단독 승인 QA와 향후 `H0`–`H3` 하이브리드 이중 서명 구분), `§28`에 예약 기능 표지 `remote.encrypted`(Phase 1 서버 구현 전까지 `disabled`, `capabilities.schema: 1`) 및 하이브리드 `workers.*` 표지 노트를 추가했다. 기존 `tailscale-remote`·`ssh-attach` 계약은 변경하지 않았다. Phase 1 출시 전 정형 모델(`design/model/src/bin/abort_model.rs`, `design/model/src/bin/qa_lease_model.rs`) 검증을 필수 게이트로 명시했다.

### 2026-12-28 · `P0-00b` 소유자 승인 `design-change` 반영 (`§25.3`·`§26`·`§28`, `ADR-0005` `D1`, `ADR-0043`)

소유자 `design-change` 승인을 기록해 프로젝트 용도와 비코딩 문서 초안 계약을 정본에 반영했다(문서·계약 전용, 코드 무변경). `§25.3`(및 `§20.2` 참조)에서 `POST /api/projects/empty`의 `projectMode?: "coding" | "general"` 확장(`mixed`·`null`·미지 값 `400 invalid_request`, 일반 생성 시 Git/`af` 미호출·`201` 응답·`409 project_folder_exists`·`500 project_create_failed` 롤백 및 빈 단일 폴더 정리)과 `POST /api/projects`·`PATCH /api/projects/{id}`·`GET /api/snapshot`의 `projectMode`·`codeScopeGlobs`·1회성 채움·`Registry::load`/`snapshot` 규칙을 확정했다. `§26.2`에 `POST /api/bots/{botId}/document-drafts`(`doc-stage1` 위임 전 분기, `read_local`/`draft_local`, `202` 멱등 접수, `deliverable_signoff` 1회 소비, `deliverable.sealed`+`SEALED` 완료, 직접 `delegate-af` 사전 거절)를, `§28`에 `projects.modes` 표지를 추가했다. `ADR-0005` `D1`은 일반 프로젝트의 `작업 · PR` 숨김과 `?tab=github` → `대화` 전환 규칙으로 부분 개정했다. 정형 모델(`abort_model`·`gates_model`)은 `af` 중단·게이트 절차 무변경이므로 바꾸지 않았다.

### 2026-12-28 · #2874 커스텀 `disposition: report` 워크플로우 능력 표지 `afdesk/12`

`§2.1`·`§3.4`·`§14`·`§23`·`§25.4`에 `afdesk/12`(`afdesk/6..11`과 비충돌)를 추가했다. `V12`는 커스텀 `disposition: report` 그래프에만 `Kind::Findings`·`Kind::Approval`을 허용하고(`disposition: pr`는 계속 거부, `fan_out`·`integrate`·`ci_watch`·`subgraph`·`exec`도 계속 거부), `V10r`(모든 `done` 경로가 `findings`·`approval`을 지나며 이후 `moves_head()` 노드 없음)과 `V11`(`authorized_by_allowed ⊆ {human}` 비공집합·`ci: block`·`display`가 같은 그래프의 `findings` 노드를 가리키고 `findings.doc_gates`는 선택 불리언만 허용)을 고정했다. `doc-stage1` 복제용 선택 파라미터 `findings.doc_gates: true`를 허용하되 내장 7종 다이제스트는 유지한다. `design/model/src/bin/custom_workflow_model.rs`(모델 14)와 `af-desk-server`(`CUSTOM_REPORT_WORKFLOW_CAPABILITY`, `supportsCustomReportWorkflows`, `cloneYaml`)·`app/packages/contracts/src/af-compositions.ts`를 함께 맞췄다.

### 2026-12-27 · T11b `AF_CORE_SHA` `8dfefce9` 갱신 및 `§30.7-2` `is_managed_model_pin` 동기화

`deploy/vm/versions.env`의 `AF_CORE_SHA`를 `204f318327484f28bbc1f1f7aeccbf85f8a44c1d`에서 `8dfefce9dd23e6ab0a54ff466c35d9a0e3eaad73`(`afdesk/5`·`afdesk/10`)로 올리고, `§30.7-2`와 `af-policy::providers::ProviderRegistration.model_aliases`·`af_cli::start_model`을 코어 `is_managed_model_pin`(`-`·숫자 요건 제거, 전역 계열 별칭 + 프로바이더별 대소문자 무관 `model_aliases`, `afdesk/10` 요건)과 맞췄다.

### 2026-12-27 · CD-G6 코딩 턴 시간 메타데이터 및 읽기 전용 진단 (`ADR-0002` §2.3 · `ADR-0023` §2.5/§2.6)

`§60`을 추가했다. Class B 격리 모듈(`turn_budget_diagnostics.rs`)에서 세션·스냅숏 경로는 `GET /api/sessions/:id`의 `ETag`/`304` 보존을 위해 안정 필드(`turnId`, `startedAtMs`, `startedAtSource`, `budgetMs`, `inactivityBudgetMs`, `budgetSource`, `isRunDoneTruth`)만 내보내고 강제 `no-store`를 설정하지 않으며(`/snapshot`도 강제 `no-store` 없음), 실시간 `elapsedMs`·`remainingMs`·`nearingBudget`는 `Cache-Control: no-store` 소유자 전용 `GET`/`HEAD /api/diagnostics/harness`에서만 제공한다. `running`·`starting` 턴은 `agent.turn.started` 이벤트 시각을 우선 사용하며 `queued` 턴에는 예산을 부여하지 않는다. `afCli` 프로브는 실패·빈 캐시 배제, 단일 2초 데드라인, `spawn_blocking` 실행·프로세스 그룹 정리, 절단 시 fail-closed, 엄격 SemVer 2.0 + `af_redact` 거부로 경로·비밀 노출을 차단하고, 디스크 `low` 임계값은 `MIN_FREE_DISK_BYTES`(2 GiB)에 맞췄다.
### 2026-12-27 · #2667 대화 갈라내기 전용 워크트리·인계 및 설명자 기반 능력 표기 (`G-011`)

소유자 승인 옵션 A(2026-12-27, `#2667`)에 따라 `§7.4`에 `POST /api/sessions/:id/fork` 전용 `desk_created` 워크트리 생성·체크포인트/작업 트리 스냅샷·실패 정리·`side_chat` 동일 상한 인계·`capabilities.fork` 규칙을 추가하고, `§49.2`의 독립 생성 증명 문구를 갱신했다. `§33`에는 `G-011` 소유자 지시에 맞춰 `model_discovery.rs`가 고정값 `false`로 내보내던 `planMode`·`images`·`userQuestions`·`subagents`를 프로바이더 설명자의 실제 값으로 전환하는 내용을 반영했다. 닿는 패키지는 `af-desk-db-sessions`, `af-desk-db`, `af-desk-server`이며 `Cargo.lock`과 앱·모바일·GPUI 코드는 바꾸지 않는다.

### 2026-12-27 · #3360 에이전트의 끝냄 보고 `doneReport`

세션 할 일에 선택 칸 `doneReport`를 더했다. 까닭: 에이전트가 일을 마쳐도 할 일 목록에는 `진행 중`으로만 남아 사람이 알기 어려웠다(`#3360`). 끝냄은 계속 사람만 정한다. 이관 `20261227040000_session_work_item_done_report`가 `session_work_items`에 열 2개(`done_report_evidence`, `done_report_at`)를 더한다. 닿는 패키지는 `af-desk-db-core`, `af-desk-db-sessions`, `af-desk-db`, `af-desk-server`이며 `app/packages/contracts`와 앱 화면은 후속 PR에서 맞춘다.

### 2026-12-26 · D23 S0 + S1C 프로바이더 무관 자율 Todo 수명주기 계약 (`ADR-0042`)

`§18.4`·`§28`·`§28.1`·`§30.5`·`§33`·`§54.5`·`§55`에 D23 S0 + S1C 계약을 추가하고, `docs/adr/0042-provider-agnostic-autonomous-todo-lifecycle.md`, `server-rs/crates/af-protocol/src/session_todos.rs`(재내보내기 포함), 공용 fixture 5종(`design/fixtures/session-todos/v1/`)을 신설했다. (1) AI 실행 계획(`session_todos`, 턴당 단일 쓰기 주체)과 사람 소유 체크리스트(`session_work_items`, `pinned`·`humanProtected`·`lastEditor`·`expectedRevision`)를 분리하고, AI 계획 `completed`·턴 종료가 `run.done`·`verified_done`·사람 승인을 합성하지 못하게 고정했다. (2) 프로바이더 이름 분기 없이 `TodoTrackingCapability`로 `resolve_todo_tracking_mode`(`native_structured_plan_tool` | `fallback_mcp_todo_tool` | `observe_only` | `disabled`)를 결정하며 `unknown`·관찰 불가·권한 부족은 fail-closed한다. (3) `capabilities.rs` 새 표지 등록은 런타임 배선 시점으로 유보하고, `liveTodoStream: false`는 대체 MCP 가능 시에도 유지하며, `§54.5` 닫힌 3도구 범위를 보존한다. (4) `AFDESK_B_OFF=1` 시 공개 와이어 사유는 `host_harness_disabled`만 사용한다.

### 2026-12-26 · D22 S0-Contract 대표 PM 자율 위임 오케스트레이션 계약 (Option A · `ADR-0041`)

`§18.4`·`§28`·`§28.1`·`§33`·`§33.1`·`§53`·`§54`와 `M2.md` `C16`에 Option A 계약을 추가하고, `docs/adr/0041-representative-pm-autonomous-orchestration.md`, `server-rs/crates/af-protocol/src/pm_delegation.rs`(재내보내기 포함), 공용 fixture 5종(`design/fixtures/pm-orchestration/v1/`)을 신설했다. (1) 모델별 `orchestration` 서술자와 턴별 결정 요약(`executionMode`, `reason`, `observability`, `cancelScope`)을 분리하고 누락·미지 값은 `unknown` → `direct_only`로 fail-closed한다(`human_approved == true` 포함). (2) 단일 조정 주체 상호배제(`native_spawn_enabled + desk_spawn_enabled <= 1`) 아래 검증된 `host_exclusive` 턴 + Class B 활성 시에만 6번째 PM 도구 `consult_read_only`(일시 읽기 전용 조사, `maxDepth: 1`, `maxChildren: 2`, `<= 4,096 B`, 4-힌트 모두 `false`)를 노출하며, `native_exclusive` 또는 `AFDESK_B_OFF=1`에서는 PM 자율 위임 도구를 `0`개 노출한다. (3) `sessions.pm_auto_delegation`(`routes: []`, 기본 `disabled`)을 예약하되 `capabilities.rs` 등록은 후속 `D22 S2b`로 미룬다. (4) `liveSubagentStream`·`subagentStop`은 관찰·제어 신호로 한정하고 `K >= 2` 관리형 코딩·작업 세션의 `plan_slices -> 사람 승인 -> 호스트 시작` 경로와 `run.done` 진실은 바꾸지 않는다. 형식 검증 근거는 병합된 D22 S0-Models(`#3727`, `b4aafd72c6`, 5모델·반례 `0`·변이 `53/53`)다.

### 2026-12-26 · D21 S0 통합 앱 내 실시간 미러링 계약 (`/ws/live-surface`)

`§7.6`·`§27.8`·`§28`을 개정하고 `server-rs/crates/af-protocol/src/live_surface.rs`(재내보내기 포함) 및 공용 합성 fixture(`design/fixtures/live-surface/v1/`)를 추가했다. (1) Web·Mac GPUI·iOS·Android가 단일 `/ws/live-surface` 바이너리 프레임(36바이트 빅엔디언 `AFLS` 헤더 v1)과 JSON 제어·입력 채널을 공유하고, 전환 기간 동안 `/ws/browser` 하위 호환을 유지하도록 고정했다. (2) REST 경로(`GET/POST /api/sessions/:sid/live-surfaces`, `GET/DELETE /api/live-surfaces/:id`), 전용 단기 티켓(`ticketScope: "live_surface"`, 일반 `/ws` 티켓 재사용 금지), 기능 표지 5종(`live.surface`, `live.android`, `live.ios`, `live.chrome`, `live.remote_control`), 대상당 1개 캡처 및 뷰어별 `frame.ack` 최신 1장 페이싱(활성 뷰어 0이면 2초 내 중단), 단일 `controlEpoch` fail-closed 펜싱(`None` 거절), 정규화 좌표 `0.0..=1.0` 및 UTF-8 4096바이트·IME 조합 중 차단 규칙을 정의했다. (3) 모바일 단일 활성 화면(`One device open`, `mobile_single`), `mobile:readonly` 원격 조작 `403 forbidden`, 민감·인증 화면 차단, **다른 프로젝트 로컬 서버 줄의 기본 시스템 브라우저 열기 유지** 결정을 명시했다. 이 변경은 계약·문서·`af-protocol` DTO·공용 fixture만 포함하며 서버 라우트·DB·Web·Mac GPUI·모바일 구현 코드는 수정하지 않는다.

### 2026-12-26 · D20 S0 원클릭 공식 CLI 로그인 세션 및 전 제공자×N · 향후 제공자/모델 동일 능력 표 계약 (`ADR-0028`)

`§7.6`·`§26.7`·`§28`과 `ADR-0028`을 개정하고, `server-rs/crates/af-protocol/src/provider_login.rs` 및 공용 합성 fixture(`design/fixtures/provider-login/v1/`)를 추가했다. (1) 새 HTTP 경로 없이 기존 `POST /api/provider-accounts/:id/login-command`를 `{}`(레거시 복사, `shellCommand?`·`envRemove?` 포함)와 `start`·`status`·`cancel` 세션 계약으로 확장하고, 상태 기계(`starting -> awaiting_user -> verifying -> succeeded | failed | cancelled | expired`), `requestId` 중복 합치기, 기본 TTL `300`초, `1,000`–`2,000`ms 폴링, `authGeneration` 펜싱, 취소/만료 시 자식 프로세스 회수 및 `recheckRequired`, 소유자·모바일 `403 forbidden` 접근 제어 표(원격 인증 URL·기기 코드 미러링 `0`건)를 확정했다. (2) 소유자 정정에 따라 `×2` 고정 상한과 제공자 이름 분기를 금지하고, 현행 모든 제공자와 향후 추가되는 모든 제공자·모델이 동일한 8필드 `ProviderAccountCapabilities` 능력 표 기반 N-계정 계약을 따르도록 고정했다(`officialLogin && identityVerification && isolatedMultiProfile` 충족 시 N계정 개방, 미검증 능력 기본 `false`, 자동 전환·무음 대체·원문 전달·토큰 중계 영구 금지). 이 변경은 계약·문서·`af-protocol` DTO·공용 fixture만 포함하며 서버 라우트·DB·Web·Mac·모바일 구현 코드는 수정하지 않는다.

### 2026-12-27 · #3226 코어 v1 17종 자유 조합 카드·단추 금지어 2단·3단 대체 표시 계약 (2026-12-25 소유자 승인)

`§37` 제2항 둘째 불릿을 고쳐 코어 v1 카탈로그 17종의 자유 조합을 허용하고 구 기록·고정 템플릿 6종 kind 하위 호환을 명시했다. 제5항(카드가 할 수 있는 일·답변 전용 action 허용 목록 `choice.submit`/`form.submit`/`card.reply`·단추 금지어 2단), 제6항(그리지 못할 때 3단 대체 순서·내용 무음 폐기 금지), 제7항(네 앱 공통 규칙: 프로바이더 무관·장 나누기 `1/2`·설명 접기·이전 장 값 유지 및 마지막 장 단일 보내기·미디어/큰 표 작은 줄 열기), 제8항(공용 고정 예시 묶음·미등록 가짜 프로바이더 동일 결과 시험)을 신설했다. 기존 D17 S0 `render_report` 제5~6항은 내용 변경 없이 제9~10항으로 번호를 옮겼으며 본문·`ADR-0040`·`design/fixtures/inline-reports/v1/README.md`의 참조를 맞췄다. Class A(`af-protocol` 파서·2단 단추 금지어·거부 목록·3단 대체 판정)와 Class B(`skills/desk/a2ui-express`, `AFDESK_B_OFF=1` 격리, `ADR-0002` §2.3 Unship 조건) 경계를 유지한다. 공용 골든 fixture는 `design/fixtures/a2ui_v1_composable_golden.json`이다.

### 2026-12-26 · D17 S0 인라인 시각 보고서 계약 확정 (`render_report` · `report.v1` · `ADR-0040`)

4개 앱(Web·Mac GPUI·Android·iOS)이 동일한 구조화 데이터로 KPI·비교 막대·진행률·표를 네이티브 UI로 그리도록 B안 계약을 고정했다. `§7.4`(턴 임시 보관·성공 시 원자적 저장·실패/취소 시 폐기), `§7.6`(`afdesk_report` 턴 결속 루프백 MCP 접근표 행), `§26.1`(보고서 수치와 `run.done`·병합 판정 분리), `§26.8`(결정 카드 근거 검증·`bot_approvals` 독립), `§28`(`sessions.inline_reports` 기본 `disabled`), `§37` 제5항(`render_report` 스키마·상한·결정론적 제목/열/`barBps`/백분율 규칙·역할별 `dataModel.report` 닫힌 스키마·고정 Express 컴파일·본문 위 표시·구버전 대체 위치) 및 제6항(검증 우선순위·12개 오류 코드·보안 불변식·재생 멱등성·빈 본문 대체·Class A/B 분리)을 신설했다. 세부 결정과 대안 비교는 `docs/adr/0040-inline-visual-reports.md`, 화면 규칙은 `docs/design/nara/PARTS.md`, 공용 fixture 9종은 `design/fixtures/inline-reports/v1/`에 둔다. 이 변경은 문서·계약·fixture만 다루며 `server-rs/`·`app/`·`mobile/`·`experiments/desk-gpui/` 코드는 수정하지 않는다.

### 2026-12-26 · #46-exec 실행 가능 파일 표시 메타 (`isExecutable`)

`docs/design/nara/README.md` 기준에 맞춰 `§58`을 신설했다. `af-protocol`의 `file_guard`에 단일 판정 함수(`is_executable_name_and_mode`, `is_executable_file`)를 두고 `GET /api/artifacts`, `GET /api/artifacts/:id/meta`, `GET /api/files`, `GET /api/sessions/:id/files`, `GET /api/projects/:id/files`, `GET /api/sessions/:id/files/content` 응답에 하위 호환 `isExecutable: boolean` 필드를 더했다. `app/packages/contracts`의 `Artifact`, `FileContent`, `SessionFileEntry`, `SessionFileContent`에는 선택 필드 `isExecutable?: boolean`을 추가했다. DB 스키마와 `Cargo.toml`·`Cargo.lock`은 바꾸지 않는다.

### 2026-12-26 · #45-be 호스트 자원 부족 알림과 실행 중인 로컬 서버 (`hostResources`·`servers`)

`docs/design/nara/README.md`·`host.js` 기준에 맞춰 `§57`을 신설했다. `GET /api/host/status`에 하위 호환 선택 필드 `hostResources`·`servers`를 추가하고, 변경 시에만 발행하는 `host.resources.changed` 비영속 WebSocket 이벤트, 연결 끊김 시 숨김 규칙(`sampledAt`은 정보성 RFC 3339 표본 시각), 비인증 생략 및 모바일 프로젝트 스코프 서버 필터(`source == "project"` && 허용 `projectId`)를 계약으로 고정했다. 영향 범위는 `af-protocol`, `desk-protocol`, `af-desk-server`, `af-desk-tools`, `app/packages/contracts`다.

### 2026-12-26 · #39 턴 중단 사유 구분 (`turns.stop_reason`)

소유자 승인("전체다 하자")에 따라 `turns` 표에 nullable `stop_reason TEXT` 열(`20261226090000_turn_stop_reason`)을 더하고, `turns.status = 'interrupted'` 전이와 `abort_model`을 바꾸지 않은 채 `"user_stop"`, `"server_restart"`, `"policy_stop"`, `"system_interrupted"`를 기록·노출한다. `TurnRecord`, `GET /api/sessions/:id`, `agent.turn.completed`/`agent.turn.cancelled` 이벤트, `app/packages/contracts`의 `Turn`/`TurnCompletedEvent`/`TurnInterruptedEvent`에 선택적 `stopReason` 필드를 더했다. 적용 대상은 `af-desk-db`, `af-desk-server`, `app/packages/contracts`다.

### 2026-12-26 · #38 PR 병합 시 `sha`/`headSha` 필수화

`§11`에 `POST /api/prs/:id/merge`의 `sha`/`headSha` 필수 계약을 추가했다. 프로젝트 권한·PR 조회 뒤 두 값이 모두 없거나 `null`·빈 문자열·공백이면 `gh`를 호출하지 않고 `400 missing_head_sha`로 거절한다. 권한 없는 호출자의 `403 project_forbidden`, 불일치·형식 오류의 `400 invalid_request`, 오래된 head SHA의 `409 head_sha_mismatch`는 유지한다. 소유자 승인("전체다 하자")을 받았다. 영향 범위는 `af-desk-server`, `app/packages/contracts`, `app/apps/web`이다.

### 2026-12-25 · #3381, #3383 새 실시간 이벤트 (`§7.6`)

소유자 승인(2026-12-25)에 따라 기기 연결, Tailscale, Git, GitHub, 봇 목표·결정, 채널 짝짓기, 승인 기억이 바뀔 때 이벤트를 보낸다. 앱이 주기적으로 다시 읽어야만 알 수 있었기 때문이다. 모르는 앱은 전과 같다. 적용 대상은 `af-desk-db`, `af-desk-server`다.

### 2026-12-25 · #3381 봇이 목표·결정을 읽는 길 (`§30.5`)

소유자 승인(2026-12-25)에 따라 봇이 읽기 전용 도구로 자기 목표·결정 화면의 확정된 내용을 읽는다. 봇이 이 내용을 몰랐기 때문이다. 턴마다 넣으면 토큰이 늘어 필요할 때만 읽게 했다. 적용 대상은 `af-desk-server`다.

### 2026-12-25 · #3381 보관된 봇의 쓰기 (`§30.6`)

소유자 승인(2026-12-25)에 따라 보관된 봇의 스킬, 기억, 카드, 예약 쓰기를 `409 bot_archived`로 거절했다. 보관한 뒤에도 저장됐기 때문이다. 적용 대상은 `af-desk-db`, `af-desk-server`다.

### 2026-12-25 · #3382 읽기 전용 휴대폰의 알림 등록 (`§7.6`)

소유자 승인(2026-12-25)에 따라 읽기 전용 휴대폰이 자기 기기의 푸시만 등록·해제할 수 있게 권한을 넓혔다. 읽기 전용 휴대폰에서 알림을 켤 수 없었기 때문이다. 적용 대상은 `af-desk-server`다.

### 2026-12-25 · #3382 보관된 대화의 복원과 정리 (`§7.6`)

소유자 승인(2026-12-25)에 따라 역할 대화와 보관된 프로젝트의 대화는 복원하지 않고, 보관된 역할 대화에서도 중단과 줄 비우기를 허용했다. PM 대화가 둘이 될 수 있었고, 남은 일을 비우지 못해 지울 수 없었기 때문이다. 적용 대상은 `af-desk-db`, `af-desk-server`다.

### 2026-12-25 · #3316 업데이트 확인 주소가 없을 때 (`§38`)

소유자 승인(2026-12-25)에 따라 업데이트 응답에 `checkConfigured`를 더했다. 확인 주소가 없는 서버를 앱이 실패로 보였기 때문이다. `error`의 뜻은 그대로다. 적용 대상은 `af-desk-server`와 네 앱이다.

### 2026-12-25 · #3325 직접 추가한 외부 MCP (`§30.5`)

소유자 승인(2026-12-25)에 따라 직접 추가한 외부 MCP 서버의 등록 길, `transport`와 `spec.type`의 맞춤, 다시 등록할 때의 연결 시험을 적었다. 등록·시험·실행이 빠진 값을 서로 다르게 다뤘기 때문이다. 적용 대상은 `af-desk-db`, `af-desk-server`다.

### 2026-12-25 · #3140 바뀐 것이 없는 대화와 스냅샷 읽기의 `304`

`§7.4`에 `GET /api/sessions`(`?ids=...` 포함), `GET /api/sessions/:id`, `GET /api/snapshot`의 `ETag`·`Cache-Control: no-cache`·`Vary`·`304` 규칙을 더했다. 휴대폰이 바뀐 것이 없어도 전체를 다시 받던 것을 줄인다. 태그는 범위 필터가 끝난 최종 본문에서 계산하며 `no-store`·오류 응답에는 붙이지 않는다. 응답 본문, 권한, 오류 코드, DB 스키마는 바뀌지 않는다. 소유자가 2026-12-25에 승인했다.

### 2026-12-25 · #3409 저절로 나가는 줄 선 말의 권한 (§7.4)

§7.4에 저절로 나가는 줄 선 말의 권한 항목을 더했다. 까닭: `#671`에서 정한 규칙(`§30.5`: 출처를 모르는 턴은 가장 좁은 값(`Absent`·무인)으로 판정한다)이 줄 선 말에도 적용되는데 §7.4에는 적혀 있지 않았다. 코드와 동작은 바꾸지 않았다. 닿는 패키지는 `af-desk-server`다.

### 2026-12-25 · #2714 스킬 화면에서 켜기 (§26.2)

`POST /api/bots/:id/skills/activate`가 `skillId`만으로 켜지게 했다. 까닭: 앱은 서버 PC의 폴더 경로를 모르고 실행 기록도 없어 스킬 화면에서 켤 수 없었다(`#2714`). `skillDir`은 받지 않고 `runId`는 선택이며, 부를 수 있는 쪽을 소유자·`ssh-attach`·`mobile:standard`로 정했다. 소유자 승인은 2026-12-25다. 닿는 패키지는 `af-desk-db`, `af-desk-server`다.

### 2026-12-27 · #3220 QA 커밋 SHA 서버 결정 (`§27.1`)

`POST /api/qa/requests`에서 `projection.db` 미추적 프로젝트(`X06b` 호환 경로)가 `commitSha`를 생략/`null`/빈 문자열로 보낼 때, 서버가 등록된 프로젝트 Git 루트의 `HEAD^{commit}`을 격리 실행(`configure_isolated_git_cmd`, `GIT_NO_LAZY_FETCH=1`, `LC_ALL=C`, `--show-toplevel` 경계 검사, 프로세스 그룹 타임아웃 정리)으로 직접 결정하고 원시 `git stderr`와 서버 절대 경로를 응답에서 제외하도록 했다. `projection.db` 추적 프로젝트는 기존대로 `prs[].sha`만 허용하고(`afRun` 생략 `400 invalid_request`, PR 없음 `409 pr_required`, 불일치 `409 commit_sha_mismatch`, 손상·불완전 `500`) 절대 `git HEAD`로 폴백하지 않는다. 새 오류 코드 `409 commit_sha_unavailable`, `504 commit_sha_timeout`, `502 commit_sha_resolution_failed`와 단일 `agentflow.db` 쓰기 트랜잭션 내 `archived_at`·`projects.path` 원자적 재검사 및 삽입 직전 외부 읽기 전용 `projection.db` 추적 상태 재조회를 명시했다. 적용 대상은 `af-desk-db`, `af-desk-server`다.

### 2026-12-25 · #3162 상태 뿌리를 찾지 못할 때 (`§7.1`)

소유자 승인(2026-12-25)에 따라 `af state-root`를 5초, 이어 20초 기한으로 부르고, 그래도 안 되면 확인하지 못한 `af`를 실행하지 않게 했다. 느린 기계에서 5초 안에 답이 없으면 바로 실패했고, 기능 확인은 확인하지 못한 `af`도 실행했기 때문이다. 적용 대상은 `af-desk-server`다.

### 2026-12-25 · #2653 휴대폰 푸시의 조용한 시간 (`§7.6`)

소유자 승인(2026-12-25)에 따라 기기마다 조용한 시간을 저장하고 그 시간에는 소리만 끄는 규칙과, 잘못된 값의 오류 코드와 Android 채널 이름을 적었다. 밤에도 승인 알림을 놓치지 않으면서 소리는 나지 않게 하기 위함이다. 적용 대상은 `af-desk-db`, `af-desk-server`, 휴대폰 앱이다.

### 2026-12-23 · #2586 새 프로바이더의 봇 연결

새로 등록한 프로바이더를 봇에 연결할 수 없던 문제를 막는다. §26.6의 하네스 이름을 고정 13종에서 등록부 이름, 등록부 밖 고정 7종, 직접 API 3종의 세 묶음으로 바꿨다. DB CHECK `provider_bindings_harness_chk`와 `HarnessIdSchema`는 이름의 모양만 검사하고, 목록 판정은 서버의 쓰기 함수가 맡는다. 거절 코드 `400 unsupported_harness`와 제외 대상(`opencode`·`omp`·`pi`)은 그대로다. 적용 대상은 `af-policy`(등록부), `af-desk-db`(`bot_turn_context.rs`, 이관 `20261223020000_bot_binding_harness_registry`), `@codeden/contracts/bots`, 웹의 봇 연결 화면이다. 소유자 결정(2026-12-23)은 `#2586`에 있다.

### 2026-12-23 · #2526 대화별 자동 턴 스위치와 자동 턴 사용량 (`§51.4.1`, `§51.5`)

소유자 결정(2026-12-23)에 따라 "통과할 때까지 계속 진행" 스위치를 실제 동작에 이었다. `POST /api/sessions`와 `PATCH /api/sessions/:id`가 `untilChecksPass`와 `checkRounds`를 받는다. 횟수 상한 3과 권한 상한은 그대로다. `stopDetail`에 `"auto_retry_off"`를 더했고 `maxReturns`는 대화의 상한(1–3)이 됐다. `GET /api/usage/sessions/:sessionId`에 선택 필드 `completionChecks`를 더했다. 이 필드를 모르는 앱의 동작은 바뀌지 않는다. 표와 열은 늘지 않았다(`sessions.checks`는 이미 있던 열이다). `completion_check_model`은 바꾸지 않는다. 스위치 꺼짐은 모델의 "무인 쓰기 불가"와 같은 관문과 같은 결과이고, 낮춘 상한은 모델의 상한 3 안에 있다. 영향 범위는 `af-desk-db`, `af-desk-server`, `app/packages/contracts`다.

### 2026-12-23 · 병렬 계획을 휴대폰에서도 결정(§18.4)

PM 병렬 계획의 수정·승인·거절·다시 시도를 데스크톱 소유자와 SSH attach만 할 수 있었다(#2514). 소유자가 휴대폰에서도 하도록 정했다. §18.4에 표준 휴대폰과 허용 프로젝트 범위, 거절 코드를 적었다. 수정에서 `effort`를 보내지 않으면 지워지던 것을 그대로 두게 했다. 보기 전용 휴대폰, 봇, 역할 세션은 계속 결정하지 못한다. 재현 계획 승인(§27.7)은 바꾸지 않았다. 적용 대상은 `af-desk-server`다.

### 2026-12-25 · #2657 LAN 비밀번호 삭제와 스튜디오 상태 (`§7.6`, `§28`)

소유자 승인(2026-12-25)에 따라 저장된 LAN 비밀번호를 지울 때 옛 필드도 함께 지우고, 실행기가 없는 스튜디오 세션을 도는 중으로 보이지 않게 했다. 지운 뒤에도 옛 필드가 남았고 화면이 실제와 달랐기 때문이다. 적용 대상은 `af-desk-server`다.

### 2026-12-25 · #2874 작업 세션 계획의 작업 흐름

`§54.2`에 `checks` 항목만 `composition`을 받는 규칙과, `composition_changed`일 때 그 작업과 기다리는 작업을 끝내는 규칙을 옮겼다. 소유자가 2026-12-25에 승인했다.

### 2026-12-23 · #2777 휴대폰에서 세션 커밋과 푸시하기

`§7.6`에 `POST /api/sessions/:id/git/commit`과 `POST /api/sessions/:id/git/push`의 권한을 적었다. 표준 휴대폰(`mobile:standard`)은 기본 브랜치에도 추가 인증 없이 푸시한다. 허용된 프로젝트와 등록된 원격만 확인한다. 강제 푸시와 브랜치 삭제의 동작은 바꾸지 않았다. 소유자가 2026-12-23에 휴대폰의 병합과 푸시에 추가 인증을 받지 않기로 정했다.

### 2026-12-23 · #2854 리뷰 대화와 옆 대화의 권한 올리기 거절과 포크 권한

`§30.5`에 **리뷰 대화와 옆 대화** 항목을 더했다. 두 대화는 읽기 전용으로만 실행되는데, 권한을 올리는 요청은 받아들여 저장했다. 그래서 화면에 보이는 권한과 실제 권한이 달랐다. 이제 읽기 전용보다 높은 권한을 적은 요청을 `409 session_read_only`로 거절한다. 예전에 높은 권한으로 저장된 대화도 같다. 읽기 전용으로 바꾸는 요청, 제목 같은 다른 값만 바꾸는 요청은 전과 같다. 오류 코드는 되돌리기 거절이 이미 쓰는 것을 그대로 쓴다. 두 대화에서 권한을 적지 않고 포크하면 새 대화가 읽기 전용으로 시작한다. 권한을 직접 적은 포크와 보통 대화의 포크는 전과 같다. 권한과 자동 동작은 늘지 않는다. 소유자가 2026-12-23에 세 문장을 승인했다. 닿는 패키지: `af-desk-db`(`models.rs`, `write_sessions.rs`), `af-desk-server`(`policy_shadow.rs`, `routes_batch3/sessions_inbox_orch.rs`).

### 2026-12-27 · D28-C5 일반 병렬 워크트리 수정 파일 겹침 조기 경고와 비비밀 설정 복사 가드 (`§20.3`)

`§20.3`에 Class A 읽기 전용 `GET /api/projects/:id/worktree-conflicts`(일반 병렬 세션의 `git-common-dir` 기준 수정 파일 겹침 조기 경고, `mobile:readonly` 범위 제한 및 anti-oracle `404`, `worktreePath` 생략, `af` 원장·`run.done` 무간섭)와 Class B 선택형 `setupFiles` 비비밀 워크트리 설정 복사 가드(`AFDESK_B_OFF=1` 차단, 비밀 파일·심볼릭 링크·`..` 이동·하드링크·크기 초과 fail-closed 거절)를 더했다. 적용 대상은 `af-desk-db-base`, `af-desk-server`(`worktree_conflict.rs`, `features/read_api/projects.rs`, `routes_batch3/derived_sessions.rs`)다.

### 2026-12-25 · #3380 숨기기, 보관된 대화의 줄 선 말, 공장, 조합 (`§7.1`, `§7.4`, `§7.7`, `§20.3`)

소유자 승인(2026-12-25)에 따라 턴이 기다리는 질문은 응답으로만 닫고, 보관된 대화의 줄 선 말은 지우기만 되고, 보관한 프로젝트의 공장 쓰기를 거절하고, 조합을 지울 때 겹친 고침을 알 수 있게 했다. 숨긴 질문 때문에 턴이 멈춰 있었고 보관한 것에 쓰기가 남았기 때문이다. 일반 휴대폰이 보관된 대화의 줄 선 말을 지울 수 있게 됐다. 적용 대상은 `af-desk-db`, `af-desk-server`다.

### 2026-12-25 · #3380 워크플로의 동시 고치기 (`§26.11`)

소유자 승인(2026-12-25)에 따라 봇 워크플로를 고칠 때 선택 값 `expectedVersion`·`expectedSha256`을 받는다. 둘이 함께 고치면 나중 것이 앞의 것을 덮었기 때문이다. 값을 보내지 않는 앱은 전과 같다. 적용 대상은 `af-desk-db-bots`(`af-desk-db`)와 봇 워크플로 화면이다.

### 2026-12-25 · #3383 다른 대화와 비교, 벽 알림, QA 결과 파일 (`§7.4`, `§26.5`, `§27.6`)

소유자 승인(2026-12-25)에 따라 고른 대화의 체크포인트와 비교하고, 저장한 벽 알림에 실시간 이벤트와 같은 값을 싣고, QA 결과 파일에 제 종류와 해시를 줬다. 비교 대화를 무시했고, 다시 연결한 앱이 벽 알림을 못 읽었기 때문이다. 적용 대상은 `af-desk-db-bots`, `af-desk-db`, `af-desk-server`다.

### 2026-12-25 · #2854 줄 서 있는 요청에도 낮춘 권한 상한을 적용

`§30.1`의 `af start` 항목에 줄 서 있는 요청의 규칙 두 문장을 더했다. 서버는 #2947부터 이렇게 동작하는데 계약에는 이미 시작한 작업의 규칙만 있었다. 다른 문장과 서버의 동작은 바꾸지 않는다. 소유자가 2026-12-25에 두 문장을 승인했다.

### 2026-12-23 · #2854 권한 상한을 코딩 작업에도 적용

`§30.1`의 `af start` 항목과 `§30.5`의 소유자·무인 줄을 고쳤다. 소유자가 `settings.autonomy.ownerCap`이나 `settings.autonomy.unattendedCap`을 낮춰도 코딩 작업자는 프로젝트 권한이나 봇 등급 그대로 시작해서, 상한이 대화에만 걸리고 코딩 작업에는 걸리지 않았다. 이제 Desk가 `af start`에 싣는 작업자 권한 인자를 상한과 견줘 작은 값으로 만든다. 상한을 낮춘 적이 없으면 인자는 바뀌지 않는다. 시작을 새로 거부하지 않고, 이미 시작한 작업은 바꾸지 않는다. 소유자가 2026-12-23에 권한 상한을 코딩 작업에도 적용하기로 승인했고, 승인 범위는 `§30.1` 문장이다. 닿는 패키지: `af-desk-server`(`features/af_cli/worker_autonomy.rs`, `features/af_cli/cli.rs`, `features/af_cli/delegation.rs`, `orchestration/pm_runtime.rs`).

### 2026-12-25 · #3382 압축, 프로젝트 기본값, 보관된 대화의 승인, 지운 방 (`§7.4`, `§30.4`, `§30.5`, `§39`)

소유자 승인(2026-12-25)에 따라 압축을 두 번 눌러도 한 번으로 세고, 틀린 프로젝트 기본값을 거절하고, 보관된 대화의 승인과 푸시를 막고, 지운 방을 덮어쓰지 못하게 했다. 횟수가 두 번 늘고, 틀린 값이 나중에 화면을 멈추고, 지운 방이 되살아났기 때문이다. 적용 대상은 `af-desk-db`, `af-desk-server`다.

### 2026-12-23 · #2882 이름만으로 빈 프로젝트 만들기

§25.3에 `POST /api/projects/empty`의 요청, 권한, 응답, 오류, 정리 규칙을 더했다. 소유자가 2026-12-23에 1안과 이 계약 변경을 승인했다(`#2882`의 2026-12-23T02:01:58Z 댓글). 처음 계약의 기본 자리 `<데이터 폴더>/projects/<name>`은 비밀 자리 검사에 걸려 지침 파일과 자료 목록을 쓸 수 없었다. 소유자가 같은 날 기본 자리를 `<홈>/AgentFlow/<name>`으로 바꾸는 것을 승인했다(`#2882` 댓글). 비밀 자리 검사는 바꾸지 않는다. 권한은 `project-add`와 같다. `projects/clone`은 프로젝트가 제한된 휴대폰을 막지 않아 그 경우만 다르다. 코어의 거절 규칙, `af` 동사, 기존 경로는 바꾸지 않는다. 영향 범위는 `af-desk-server`다.

### 2026-12-23 · #2612 고른 자료를 모델에 전달하고 보내기 직전에 다시 검사

`§46.2`에 4항과 5항을 더했다. 4항은 검사한 자료의 경로, 종류, SHA-256과 본문을 모델 입력에 넣는 규칙이고, 5항은 기다리는 동안 바뀐 자료를 보내지 않는 규칙이다. 지금까지는 자료를 검사만 하고 모델에 전달하지 않아 답이 자료와 상관없이 나왔다. 응답 필드, 오류 코드, DB 스키마는 늘지 않는다. 소유자가 2026-12-23에 결정했다.

### 2026-12-23 · #3150 끝나지 않은 `projection.db` 쓰기를 기동 때 되돌리기

`§20.1`에 기동 때의 복구를 적고 `boot-hold`의 켜 두는 경로 목록에 더했다. 되돌리는 것은 끝나지 않은 쓰기뿐이라 내용은 마지막으로 끝난 쓰기와 같다. 스냅숏 갱신 규칙은 그대로다. 근거: 소유자 승인(12-23 22:18)과 #3150.

### 2026-12-27 · #3382 라이브 WebSocket 세션 이벤트 `effectiveAutonomy` 보강 (`§30.5`, `#3519-B`)

소유자 승인(2026-12-25, `#3382` / `#3519` 후속 WS 보강)에 따라 `/ws` 라이브 `session.created`·`session.updated`·`session.archived` 이벤트에 `effectiveAutonomy`를 보강한다. `is_replay = true`(`subscribe` 재전송 및 `ephemeral_rx` 지연 후 catch-up)는 과거 시점의 설정·`startMeta`가 원장에 없으므로 현재 값으로 지어내지 않고 저장된 값만 유지한다. 초기 `head_seq` 조회 실패 시에는 `0`으로 대체하지 않고 연결을 닫으며, 라이브 보강 시 `sessionId`·`payload.session.id` 불일치·소프트 삭제 대상 세션·설정/DB 조회 실패·불완전 스냅숏은 `read_only`로 fail-closed 처리한다. 또한 신규 세션 초기 턴·사이드 챗·자동화 턴·파생 세션 턴의 `last_turn_prov` 기록을 턴 및 `session.updated` 커밋과 동일 SQLite 쓰기 트랜잭션에 원자화한다. 적용 대상은 `af-desk-db`와 `af-desk-server`다.

### 2026-12-25 · #3382 실제로 쓰는 권한 표시 (`§30.5`, `#3519-A`)

소유자 승인(2026-12-25)에 따라 HTTP·내보내기·트리아지·MCP 세션 응답에 `effectiveAutonomy`를 더했다. 상한으로 좁혀 실행하면서 화면에는 요청한 권한이 보였기 때문이다. 저장한 `autonomy`는 바꾸지 않는다. 라이브 WebSocket 이벤트의 `effectiveAutonomy`는 후속 `#3519-B`에서 더한다. 적용 대상은 `af-desk-db-core`, `af-desk-db-sessions`, `af-desk-db`, `af-desk-server`다.
### 2026-12-23 · #2705 (#2691) PM 대화 열기 응답의 `seq`

`§18.4`에 `POST /api/orchestration/projects/:id/pm`의 응답 `seq` 뜻을 적었다. 서버 동작은 바꾸지 않았다. 휴대폰 앱은 이 값으로 새 대화와 있던 대화를 가른다.

### 2026-12-23 · #2671 원격 MCP 목록의 허용 주소

`§30.5`에 `settings.mcp.remoteRegistryHosts`의 뜻을 적었다. 이 설정은 저장과 검사만 되고 쓰이지 않았으며, 빈 목록의 뜻이 정해져 있지 않았다. 비어 있으면 지금처럼 받고, 하나라도 적으면 그 주소만 받는다(소유자 결정, 2026-12-23). 이 목록은 소유자만 바꾼다. 다른 요청자가 목록을 비우거나 바꿔 제한을 푸는 것을 막기 위함이다. 이미 되던 새로 받기를 막지 않으면서 적은 값을 지키기 위함이다. 영향 범위는 `af-desk-db`와 `af-desk-server`다.

### 2026-12-23 · #2671 기한이 지난 대기 알림

`§20.3`에 계산 INBOX 종류 `wait_overdue`(Class B)를 더하고, `§19`에서 `waiting.since`를 이 알림의 시간 계산에도 쓰도록 허용했다(소유자 결정, 2026-12-23). `M2.md` C19가 정한 대기 기한은 설정에 저장만 되고 읽는 곳이 없었다. `provider_backoff`와 `ci`만 알리고, 워커 턴을 세는 규칙은 만들지 않는다. 영향 범위는 `af-desk-db`와 `af-desk-server`이고, 네 앱의 이름과 문구는 따로 정한다.

### 2026-12-23 · #2764 사용 한도 뒤 이어 하기를 재기동 뒤에도 유지

`§30.1`의 **다시 시작** 아래에 규칙 4개를 더했다. 한도로 멈춘 대화의 이어 하기 예약이 서버 메모리에만 있어서, 서버를 다시 켜면 말없이 사라졌다. 화면도 이어 하기가 정말 예약됐는지 알 수 없었다. 이제 예약을 DB에 저장하고, 보내기 직전에 설정, 정지, 계정, 정책을 다시 확인한다. 예약을 지우는 것과 새 턴을 접수하는 것은 한 트랜잭션이라 두 번 보내지 않는다. 다른 계정, 프로바이더, 모델로 보내지 않는다. 소유자가 2026-12-23에 서버를 다시 켜도 유지하기로 정했고([결정 기록](https://github.com/chonamdoo/agentflow-desk/issues/2764)), 네 문장을 승인했다. 닿는 패키지: `af-desk-db`(`limit_resume.rs`, `write_sessions.rs`, `write_bots.rs`), `af-desk-server`(`limit_resume.rs`, `session_runner.rs`, `features/read_api/sessions.rs`).

### 2026-12-23 · #2662 봇 권한의 동시 변경

§26.11을 추가했다. 한 화면에서 끈 봇 권한이 옛 화면의 요청으로 다시 켜지지 않게, 화면이 본 목록을 함께 보내고 다르면 거절한다. 값을 보내지 않는 옛 앱의 동작은 바뀌지 않는다. 영향 범위는 `af-desk-db`와 봇 권한을 바꾸는 화면이다.

### 2026-12-23 · #2726 끝난 run의 워크트리 정리

`§14`에 `afdesk/11`을 더하고 워크트리 정리 표지(`#2358`) 문장을 바꿨다. 코어가 `af gc --run`을 지원하면 Desk는 run이 끝난 상태일 때만 한 번 부른다. 지원하지 않으면 전과 같이 `503 capability_unavailable`이고 `af gc --apply`로 대신하지 않는다.

### 2026-12-23 · #2715 휴대폰에서도 `af` 승인·결정에 답하기

`§19`의 `POST /api/af/act`를 표준 휴대폰(`mobile:standard`)에도 열었다. 프로젝트가 제한된 휴대폰은 허용된 프로젝트에만 답한다. 실행 직전의 보드 대조, `body.argv` 금지, 보기 전용 거절은 그대로다. 소유자가 2026-12-23에 정했다.
### 2026-12-23 · #2877 텔레그램 글 자동으로 받기

`§26.12`을 더했다. 연결마다 `config.autoReceive`로 끄고 켜며 봇이 묶인 연결은 처음부터 켜져 있다. 켜기 전에 쌓인 글은 넘기고, 서버가 꺼져 있던 동안 온 글은 처리한다. 답의 승인은 그대로다. 소유자가 정했고, 껐다가 다시 켤 때의 규칙은 승인된 "쌓인 글은 넘김"을 PM이 그대로 적용한 것이다.

### 2026-12-23 · #2577 배포 기록을 읽는 위치

§38의 5번에 환경변수 `AFDESK_SERVER_DEPLOYMENT_ROOT`를 적었다. 값이 없으면 표지 `updates.server_deployment`는 전처럼 꺼져 있다. 실제 배포와 권한은 바뀌지 않는다. 영향 범위는 `af-desk-server`다.

### 2026-12-23 · #2738 로그인 실패 뒤 새 대화로 보내는 이전 내용

`§26.7`의 "동시 실행·외부 변경 차단"에 로그인 실패 뒤의 규칙을 더했다. 로그인이 한 번 실패하면 서버는 기존 대화를 재개하지 않는데, 이때 이전 내용까지 빠져 같은 계정으로 다시 로그인한 사용자도 맥락을 잃었다. 비교할 신원 값이 없으면 다른 계정으로 로그인했어도 이전 내용이 간다. 프로바이더가 신원 값을 주지 않는 경우는 소유자가 2026-12-23에 승인했고([기록](https://github.com/chonamdoo/agentflow-desk/issues/2738#issuecomment-7976440293)), 서버를 다시 켜서 기록이 없는 경우는 PM이 2026-12-23에 확인했다. 구현은 `#2886`이다. 계정 전환, 인용, 자동 압축, 봇이 실패한 뒤의 다음 말이 이전 내용을 보내는 동작은 이 결정에 들어가지 않는다. `retryPrompt`·`lastPrompt` 금지도 그대로다.

### 2026-12-23 · #2874 PM의 병렬 계획에 작업 흐름을 담는 계약

`§18.4`의 `plan_slices`에 조각마다 고르는 `composition`을 더했다. 근거는 PM 승인(2026-12-23)이다: PM이 작업 흐름을 고르고, 사용자가 만든 흐름도 포함한다. 고른 흐름은 파일의 `sha256`과 함께 계획 본문과 `plan_sha`에 들어가고, 웹과 Mac의 승인 카드가 그 이름을 보인다. 승인할 때와 각 작업을 시작하기 직전에 `sha256`을 다시 확인하고, 다르면 `composition_changed`로 시작하지 않는다. 흐름을 보여 주지 못하는 옛 앱은 흐름이 든 계획을 승인할 수 없다(소유자 승인, 2026-12-23): 승인 요청에 `compositionsShown: true`가 없으면 `composition_not_shown`이다. 흐름을 고르지 않은 계획의 본문, `plan_sha`, 승인 요청과 `af`로 가는 인자는 전과 같다. 도구 수, 권한, `af` 동사와 판은 바뀌지 않는다. 영향 범위는 `af-desk-server`, 웹과 Mac 앱이다.

### 2026-12-23 · #2874 PM이 작업을 시작할 때 작업 흐름을 고르는 계약

`§18.4`의 `afdesk_pm` 계약에 `start_session`의 선택 인자 `composition`과 거절 코드 3개, `get_project_status`의 `filter: "workflow"` 목록을 더했다. 근거는 PM 승인(2026-12-23)이다: PM이 작업 흐름을 고르고, 사용자가 만든 흐름도 포함한다. 프로젝트의 kit가 `afdesk/5`를 지원하지 않으면 사용자가 만든 흐름은 화면과 똑같이 쓸 수 없는 흐름이고 `composition_invalid`다. 흐름을 고르지 않은 시작은 `af`로 가는 인자가 전과 같다. `plan_slices`는 전처럼 `composition`을 받지 않는다. 계획 본문, `plan_sha`, 승인 화면을 함께 바꾸는 것은 다음 PR의 몫이다. 도구 수, 권한, `af` 동사와 판은 바뀌지 않는다. 영향 범위는 `af-desk-server`다.

### 2026-12-23 · #2661 밖에서 병합한 PR의 문제를 확인함에 표시

소유자 승인(2026-12-23)에 따라 `§20.3`의 계산 INBOX에 PR 관측 항목 두 줄(`merge_mismatch`, `pr_unreachable`)을 더했다. 새 `kind`와 `notify` 값을 만들지 않고 기존 `run_failed`·`failure`를 쓴다. 서버 DB에 저장하지 않으며, 서버를 다시 켜면 `merge_mismatch`는 첫 관측에서 다시 생기고 `pr_unreachable`은 10분을 다시 센다. 닿는 곳은 `server-rs/crates/af-desk-server`다.

### 2026-12-22 · #2587 (#2586) 프로바이더 설명자 필드와 새 프로바이더의 한 번 채움

클라이언트와 서버가 프로바이더 이름으로 차이를 판단하던 문제를 막는다. §28.1에 스냅샷의 새 필드 이름과 뜻을 정했다. 기존 필드와 `capabilities.schema`(`1`)는 바꾸지 않는다. §30.4에 새로 등록된 프로바이더를 허용 목록에 한 번만 넣는 규칙을 추가했다. 이전 규칙은 `providers.allowlist`가 이미 있는 설치에 새 프로바이더를 넣지 않아, 새 프로바이더가 `409 model_not_allowed`에 갇혔다. 적용 대상은 `af-policy`(등록부), `af-desk-db`(`settings.rs`, `write.rs`), `af-desk-server`(`providers/`, `model_discovery.rs`)다. 이 필드를 쓰도록 소비처를 바꾸는 일은 `#2586`의 다른 패키지가 맡는다.

### 2026-12-23 · #2878 읽지 못한 비밀 값 파일 보존

`§26.4`에 읽지 못한 `vault.enc.json`을 바꾸지 않고 저장을 `500 vault_write_failed`로 거절하는 규칙을 더했다. 읽지 못한 파일 위에 새로 쓰면 전에 기억한 다른 비밀 값이 사라진다.

### 2026-12-23 · #2878 디스크의 옛 비밀 값을 지우지 못하는 저장 거절

`§26.4`에 기억한 비밀 값을 메모리에만 두도록 바꾸거나 연결의 종류를 바꾸는 저장이 디스크의 옛 값을 지우지 못하면 거절하는 규칙을 더했다. 저장됐다고 답한 뒤 옛 값이 디스크에 남으면 서버를 다시 켤 때 되살아난다.

### 2026-12-23 · #2651 예산 알림과 예산 기간의 시간대

`§20.2`에 예산 알림의 저장 규칙과 예산 기간의 시간대를 적었다. 예산 화면은 넘으면 확인함에 알린다고 했지만 서버에는 그 길이 없었다. 새 `kind`와 새 `notify`는 만들지 않는다. 시간대는 PM 결정(2026-12-23)이다. 그래서 `tzOffsetMinutes`를 보내지 않는 웹과 두 휴대폰의 예산 금액은 UTC가 아니라 설정한 시간대로 센다. 알림 `id`에 기준 금액을 넣어, 한도를 바꾸면 같은 기간에도 새 기준으로 한 번 알린다(소유자 결정, 2026-12-23). 영향 범위는 `af-desk-db`, `af-desk-server`, `app/packages/contracts`, `app/apps/web`이다.

### 2026-12-23 · #2721 봇 대시보드 `정한 일`을 저장할 때 목록 버전 확인

`§44`에 4항을 추가했다. 두 기기가 같은 목록을 읽고 차례로 저장하면 먼저 저장한 항목이 사라졌기 때문이다. 앱이 읽은 `decisionsVersion`을 `expectedDecisionsVersion`으로 보내면 서버가 같은 쓰기 트랜잭션에서 비교하고, 다르면 `409 dashboard_decisions_conflict`를 반환한다. 버전을 보내지 않는 앱은 기존처럼 저장된다. 소유자가 아닌 요청이 닫힌 항목을 되돌리거나 지우는 것, 겹치는 `itemId`, 알리지 않고 버리던 65번째 항목도 막는다. DB 구조는 바꾸지 않는다. 닿는 패키지: `af-desk-db`, `af-desk-server`, 웹, iPhone, Android.

### 2026-12-23 · #2851 휴대폰에서 받은 일정·연락처 답을 대화에 넣기

§26.10의 "연결 기기의 일회 일정·연락처 조회"에 5번 `이 대화에 넣기`와 `POST /api/personal-connections/device/insert`를 더하고, 3번·4번, "보관·인계·복구" 표의 "조회 결과·기기 응답" 행, §28의 닫는 경로 목록을 거기에 맞췄다. 조회한 답이 봇 대화로 가는 길이 없어서, 소유자가 답을 보고 누를 때만 그 대화에 한 번 넣게 한다. 저절로 보내는 길과 답의 원문을 따로 보관하는 곳은 만들지 않는다. **소유자가 2026-12-23에 이 다섯 곳을 승인했다.** 5번의 `403 forbidden`과 1시간·서버 다시 켜짐의 `409 permission_changed`는 구현한 동작에 맞춘 문장이며, 같은 날 PM이 확인했다. 표지는 기존 `personal_assist.device_query`를 그대로 쓴다. 닿는 패키지는 `af-desk-db`, `af-desk-server`, `app/packages/contracts`, `app/apps/web`이다. 모델은 바꾸지 않았다. 중단 절차와 완료 판정을 바꾸지 않고, 어느 모델도 기기 조회를 다루지 않는다.

### 2026-12-23 · #2631 PM 작업 세션과 승인한 계획의 시작 근거

`§54`를 추가했다. PM이 나눈 작업마다 세션을 하나 열고, 검사 명령이 없는 작업은 사람만 완료로 만든다. 소유자가 승인한 `plan_sha`와 `estop_epoch`가 맞는 시작은 사람이 시작한 것으로 본다. 약관 확인을 마쳐도 무인 시작이 막힌 프로바이더는 승인한 작업까지 `owner_start_required`로 거절되기 때문이다. `AF_HUMAN_SURFACE`를 붙이지 않고 근거를 따로 넘긴다. 표지를 붙이면 병합과 승인까지 되는 사람 주체가 자식 프로세스로 넘어갈 수 있다. 닿는 절은 `§7.1`, `§18.4`, `§20.3`, `§28`, `§50.1`, `§53.3`, `§53.4`, `§53.8`, `§53.9`다. `§16.7`과 `§30.5`는 바꾸지 않았다. 저장소에 파일을 쓰는 작업 세션, 승인한 작업의 자동 이어 가기, 프로바이더 제한(`#2630`)은 이 변경에 없다. `§54.8`에 `request.content`와 `result`의 모양, 네 클라이언트가 함께 읽는 견본을 적었다. 1라운드 리뷰(PR `#2747`)를 반영해 `§54.6`에 커넥터 종류마다 받는 값과 보내지 못한 승인의 무효를, `§54.7`에 새로 시작·멈추지 못한 작업·막힌 휴대폰의 규칙을 적었다. 2라운드를 반영해 `§54.6`에 `gmail` 제목 필수와 발송 직전 정지 확인을, `§54.7`에 새 보드로 판정, 작업 세션 보관과 프로젝트 제거의 규칙, `keep` 뒤의 요청, `409` 본문의 `parentSessionId`와 `parentArchived`를 적었다. 3라운드를 반영해 `§54.4`에 `run_blocked`와 `cancelled`를, `§54.5`에 같은 답의 재전송을, `§54.7`에 `af resume`과 보드 읽기 전의 거절을 적었다(소유자 승인 2026-12-23). 그 뒤 소유자 지시로 `§54.7`에서 남은 작업 때문에 보관과 제거를 거절하던 `409 work_tasks_active`와 `keep`을 뺐다. 예전처럼 바로 진행하고, `stop`을 보낸 때만 `409 work_tasks_not_stopped`가 있다. 표지는 기본 꺼짐이라 제품 동작은 바뀌지 않는다. 모델은 `pm_work_tasks_model`(작업 세션 594,448상태·2,805,002전이·변이 33/33, 시작 근거 1,408상태·3,138전이·변이 9/9, 반례 0)이다. 닿는 패키지는 `af-desk-db`, `af-desk-server`, `af-protocol`, `app/packages/contracts`, `app/apps/web`, `experiments/desk-gpui`, `mobile/android`, `mobile/ios`, 코어(`#2606`)다.

### 2026-12-23 · 쉬는 대화 미리 압축 계약 (`ADR-0022` §6)

`§48.4`를 더했다. 오래 쉰 긴 세션에 다음 메시지가 오면 식은 캐시를 다시 쓰지 않고 Desk가 재시드한다. 설정 두 개와 `contextUsage.compaction.idle` 응답을 정했다. 기본은 꺼짐이고, 1시간 캐시를 기록한 Claude 세션에서만 실행한다. 절약 효과는 아직 재지 않았다. 소유자는 2026-12-22에 도입을 결정했고 2026-12-23에 문구를 승인했다. `ADR-0022` `R1-C`의 재개 조건 ②와 ④가 채워지지 않은 채로 예외 승인했다. 서버만 구현했고 Mac·웹·모바일 화면은 없다. 영향 범위는 `af-protocol`, `af-desk-db`, `af-desk-server`, `app/packages/contracts`다.

### 2026-12-22 · #2567 여러 커밋을 옮긴 병합과 읽지 못한 옛 이름의 판정 보충

`§52.4`의 `multi_commit_rebase`에 병합 커밋의 제목, 파일의 옛 이름, 파일 수를 더하고, 비교도 같은 증거가 없으면 `pending`으로 두게 했다. 이름이 바뀐 파일의 옛 이름을 읽지 못하면 파일을 다 읽지 못한 것으로 본다. 파일 이름과 줄 수만 보면 rebase 병합의 마지막 커밋이 PR 전체처럼 보일 수 있기 때문이다. 되돌리기 PR을 만들지 않고 사람이 확인하는 경우만 늘어난다. 권한과 자동 동작은 늘지 않는다.

### 2026-12-23 · #2817 휴대폰의 줄 선 말 지우기와 보내기

§7.6에 휴대폰의 줄 선 말 권한을 적고 §7.4의 문장을 맞췄다. 이전에는 휴대폰이 보낸 말만 지우고 보낼 수 있었다. 이제 사람이 보낸 말이면 보낸 기기를 가리지 않는다. 내용 고치기는 소유자만 하는 그대로다. 보관할 때 남긴 말을 자동으로 보내지 않는 규칙은 네 앱의 화면이 준비된 뒤 따로 적는다.

### 2026-12-23 · #2828 줄 선 말 지금 보내기

§7.4에 줄 선 말의 `send-now`, 고치기, 지우기를 적었다. 이전에는 줄 선 말의 `send-now`가 늘 `409 unsupported`였고, 휴대폰은 자기가 보낸 말도 지울 수 없었다. 휴대폰이 내용을 고칠 수 없는 것은 그대로다. 웹에서 `capabilities.steer`가 `false`인 프로바이더에는 단추가 보이지 않았다.

### 2026-12-23 · #2680 ACP 프로바이더의 할 일 목록

`§33`의 `agy` `liveTodoStream`을 `true`로 바꾸고, ACP의 표준 `plan`과 `update_steps` 도구 호출을 `todo_list`로 보내는 규칙과 판정표 두 줄을 고쳤다. `agy`가 적은 할 일이 다른 프로바이더와 똑같이 보이게 하기 위함이다. 소유자가 2026-12-23에 승인했다([승인 기록](https://github.com/chonamdoo/agentflow-desk/issues/2680#issuecomment-7974843605)). `liveSubagentStream`과 `§33.1`은 그대로이고 정형 모델은 바꾸지 않았다. 영향 범위는 `af-desk-server`다.

### 2026-12-22 · #2566 배포 뒤 문제 감지와 되돌리기 계약

`§52`를 추가했다. 공장 루프가 병합 뒤 신호를 보고, 실패하면 멈추고, 모델 없이 `gh pr revert`로 되돌리기 PR 초안을 만든다. Claude, Codex, agy, 앞으로 추가되는 프로바이더에서 같게 동작하도록 판정 입력에서 프로바이더를 뺐다. §7.7의 닫힌 `af` 동사 집합은 바꾸지 않았고, GitHub 접근 문장에 새 쓰기 예외 하나를 적었다. 소유자가 2026-12-22에 커밋 `27a4fde10`의 §52와 `gh pr revert --draft` 쓰기를 승인했다([승인 기록](https://github.com/chonamdoo/agentflow-desk/issues/2566#issuecomment-7940914031)). 그 뒤에는 시험으로 판정할 수 있게 규칙을 채웠다: 신호별 통과와 실패, 마이그레이션 경로, 비교에 쓰는 읽기, 조건 6개의 판정법. 모르는 것은 "확인 못 함"이나 사람 확인으로 둔다. 권한과 자동 동작은 늘지 않는다. `limits` 저장 경로에 소유자 검사가 없다는 사실과 `#2568`이 더할 검사를 적고, `§28`에 `factory.regression_watch`를 적었다. 권한, 자동 동작, 사람이 결정하는 범위를 바꾸려면 다시 승인을 받는다. 모델은 `post_merge_watch_model`(615,624상태, 4,020,264전이에서 반례 0, 순환 0, 도달 27/27, 변이 44/44)이다.

### 2026-12-23 · #2831 손으로 압축해도 줄 선 말을 남김

§7.4에 손으로 압축할 때의 규칙을 적었다. 이전에는 압축이 줄 선 말을 취소해서 사용자가 보낸 말이 AI에게 가지 않았다. 도는 턴을 멈추는 것은 그대로다.

### 2026-12-22 · #2575 (#2564) Desk 서버의 판 배치와 자동 복귀 계약

§23.1을 새로 쓰고 §38에 5번을 더했다. **소유자가 2026-12-22에 `#2599`의 초안과 결정 6가지를 승인했다**([승인 기록](https://github.com/chonamdoo/agentflow-desk/issues/2575#issuecomment-7946845525), `#2575#issuecomment-7946845525`. 6가지는 §23.1 머리에 있다). **구현 전이고 제품 코드는 0줄이다.** 선행 `#2574`는 PR `#2603`으로 병합됐고 `#2576`, `#2577`, `#2578`은 구현 전이다. 판 디렉터리와 `current` 링크, `server-hold`, 배포 기록의 전이, 확정 조건(120초 안에 같은 프로세스가 연속 3회), DB 구조가 같을 때만 하는 한 번의 자동 복귀, 멈춤에서 사람이 고를 수 있는 것, 배포 결과의 읽기 전용 응답(표지 `updates.server_deployment`, 기본 `disabled`)을 정했다. `app.self_update`는 `disabled`를 유지한다. 1라운드 리뷰(`#2599`)를 반영해 돌아갈 판·구조 지문·백업을 `fallback` 한 묶음으로 합치고 `rollback`의 경로를 하나로 줄였다. 더 옛 판의 `deploy` 거절, 멈춤을 증명하지 못했을 때의 처리, 복원 순서(`boot-hold` 먼저), 부팅 때의 복구 순서, `afdesk` 사용자로 실행할 명령을 정했다. 2라운드 리뷰를 반영해 확정할 때도 백업을 비우고, 멈춤에서 시작한 복귀는 항상 `boot-hold`로 띄우고, 끝나지 않은 배포 중의 `resume`을 거절했다. 형식 모델 `design/model/src/bin/server_release_model.rs`(`design/model/server_release_output.txt`): 3,577,970상태·9,104,080전이와 803,569상태·2,050,206전이·반례 0·순환 0·도달 가능성 23/23·변이 36/36. 영향 이슈는 `#2574`, `#2576`, `#2577`, `#2578`이다.

### 2026-12-22 · #2421 (#2358) 직접 API 바인딩 저장의 키·단가 검사와 정책 조회의 단가 부재 응답

§26.6의 바인딩 저장 순서에 (7) 전용 키 파일 확인(`409 account_unavailable`)과 (8) 검증된 단가 확인(`503 direct_api_pricing_unavailable`)을 더하고, §30.2의 `POST /api/policy/evaluate`가 단가 부재를 실행 지점 순서 9와 같은 코드로 답하게 했다. 실행할 수 없는 계정·모델을 저장이나 조회에서 허용으로 보이지 않게 하기 위함이다. 요청 오류(400)와 기존 (1)–(6)의 순서는 바뀌지 않는다. 세 런타임 표지는 계속 `disabled`다. 영향 범위는 `af-desk-server`다.

### 2026-12-22 · 프로바이더 중립 코딩 작업자 계약 초안 (`ADR-0039`, `#2564`에서 나눈 별도 작업)

`§53`을 더했다: 등록부(`#2587`)의 `coding` 묶음, 선택 함수와 거절 코드 10개, 컴퓨터의 답과 프로젝트의 답, `af providers --json`(`afdesk/10`), 모델 없는 준비 단계, `limits.dailyUnpricedRuns`와 예약표, 호스트 실측 기록, 닫힌 이름 목록의 교체 표. `§3.4`에 대체 금지 포인터, `§7.7`에 `workerRefusal`, `§14`에 `afdesk/10`(`afdesk/7` 폐기), `§18.2`에 진행 루프를 더했다. `§52`는 `#2566`의 배포 뒤 감시와 되돌리기 계약이 쓰며 `§53`의 규칙을 적용하지 않는다. `§19`에 `worker` 필드와 `controller` 조건 하나를 더했다. 소유자 결정으로 `factory_issue` 범위를 정했고, 약관 확인 기록이 있어야 열린다. 어떤 프로바이더도 새로 열리지 않고 제품 동작은 바뀌지 않는다.

### 2026-12-22 · #2363 자동화 확장 가드 집행

`§28`의 `automations.extended_guards`를 `available`로 바꾸고 `maxConcurrent`·`maxPerDay`·`quietHours`·`catchUpMissed`의 집행 규칙을 정했다. 저장값 `1`은 웹·템플릿·가져오기 기본값과 구분할 수 없어 `run-anyway`와 수동 `force`에서는 상한으로 쓰지 않는다. `overlapPolicy`의 세 값은 모두 저장할 수 있고 `queue`는 겹친 실행을 `overlap`으로 건너뛴다. 정지·보류·전역 일시정지 판정은 조용한 시간 처리보다 먼저 한 번 한다. 영향 범위는 `af-desk-db`, `af-desk-server`, `app/apps/web`이다.

### 2026-12-22 · #2525 고객 프로젝트 완료 검사 계약 확정 (`ADR-0038`)

2026-12-22 소유자가 결정 13개를 승인해 `§51` 초안 머리글을 제거하고 [`ADR-0038`](../../docs/adr/0038-customer-project-completion-checks.md)을 채택했다. `§28`에 `sessions.completion_checks`(기본 `disabled`, `GET`/`PUT` 정적 게이트 `/api/projects/*/completion-checks`, `DELETE` 철회 예외, `capabilities.schema` `1` 유지) 포인터를 추가했다. 1–3라운드 리뷰(`#2546`)와 macOS 실측(`sh -c "sleep 5"`의 `exec` 뒤 `comm` 변경 및 시스템 셸 환경 변수 읽기 불가)을 반영해 프로세스 그룹 정리를 규칙 A·B·C로 단순화했다: (1) 규칙 A: 살아 있는 서버는 보유한 미수확 자식 핸들과 `reap_process_group_async`로 모든 중단·시간 초과를 즉시 정리한다. (2) 규칙 B: 재시작 뒤 저장된 `check_pgid`에만 `check_boot_id`·`check_restore_generation`·`check_leader_lstart` 3조건(`SIGKILL` 직전 재검증 포함)을 적용하고 `check_leader_exe`·`check_owner_marker`·`AFDESK_CHECK_OWNER`를 삭제했다. (3) 규칙 C: 다른 부팅·복원·다른 `lstart`면 신호 0건으로 4열을 비우고 이동하고, 같은 부팅·세대에서 그룹 생존·신원 미확인이면 신호 0건으로 4열을 유지한 채 그룹 종료까지 프로젝트 새 검사를 막는다(기한 만료 시 `interrupted`, `stop_detail = 'check_group_unverified'`, 차단 유지). (4) 빠른 종료 캡처 경합, `projects.kill_switch` 두 번째 쓰기 경로(`PATCH /api/projects/:id` → `update_project`) 및 §30.3 예외, `stopDetail`의 `interrupted`·`check_group_unverified` 허용, 열린 연쇄의 승인 불일치 결과 단일화(`stopped`/`approval_changed`), 범용 대기 턴 소비자 차단(fence), §51.9 서버 시험 목록 보강(`remote_host`, 깨끗한 환경 변수 등)을 반영했다. 형식 모델 `design/model/src/bin/completion_check_model.rs`(`design/model/completion_check_output.txt`): 757,521상태·1,730,880전이·반례 0·순환 0·도달 가능성 `29 / 29`·변이 `38 / 38` 검출(`결과: 기대대로`).

### 2026-12-22 · #2418 (#2358) 직접 API 호출별 재판정·정수 비용 예약·정산·시험 경계 계약

§26.6·§28·§30에 직접 API 런타임 3종(`anthropic-messages`, `openai-responses`, `google-generate-content`)의 호출별 입력 재조회 및 고정값 비교(최초·도구 후속 호출마다 소유자, 고정 공식 HTTPS 호스트, 리디렉션 0건, `x-goog-api-key` 헤더 전용·`?key=` 금지, 계정, `key_generation`, `binding_generation`, `estop_epoch`, E-stop, 예산), `i64` 정수 `micro_usd`(`1 USD = 1_000_000 micro_usd`)·`i128` 검사 산술·단일 올림·고정 `rate_revision`, 예약 기본 키 `(bot_id, turn_id, call_index)`·직전 호출 `SETTLED` 선행 조건·로컬 전용 연결 시험(외부 HTTP 0건), 자동 런타임 전이(`RESERVED -> SETTLED | RELEASED | UNKNOWN_OUTCOME`, v1 런타임 `RELEASED`는 `NeverAttempted`만 허용하고 전송 후 모든 실패는 `UNKNOWN_OUTCOME`·자동 재시도 0건)와 소유자 명시 대사 전이(`UNKNOWN_OUTCOME -> SETTLED | RELEASED`, v1 `#2419`–`#2421` 범위 밖 후속 이슈로 이월; 그전까지 예약액과 `budget_locked` 영구 유지), §30.2 순서 9 실행 지점 예약 단계 분리(사후 `direct_api_settlement_conflict`는 §26.6 유지), 계정 등록과 런타임 표지 개방 분리(세 표지는 `#2421`까지 `disabled`), 시험 전용 루프백 어댑터 경계(유료 호출 0건·실제 자격 증명 0건·실패 시 외부 전송 0건·릴리스 빌드 `test-support` 차단 수단)를 확정했다. 형식 모델 `design/model/src/bin/direct_api_call_model.rs`(`design/model/direct_api_call_output.txt`): 정수 산술 반례 0·변이 `5 / 5`, 상태 기계 `6,282`상태·`22,862`전이·반례 0·변이 `25 / 25` 검출(`결과: 기대대로`). `IMPLEMENTER-GUIDE §8` 4단계 회귀 확인(기준 `origin/main@7476c46bd`): `abort_model`(반례 0, `개별 자식 멈춤 변이 검출: 30 / 30`, `결과: 기대대로`), `gates_model`(`N1=0 N1a=0 N2=0 C=0 순환=0`, `변이 검출: 5 / 5`, `결과: 기대대로`), `session_failover_model`(`결과: 기대대로`), `failover_model`(`결과: 기대대로`). 영향 패키지는 `#2419` `af-desk-db`, `#2420`·`#2421` `af-desk-server`다.

### 2026-12-22 · #2371 옵트인 기능 7묶음 설정 우선순위 및 읽기 전용 사전 탐색 계약 (`ADR-0037`)

`O-01`–`O-08`의 명시적 옵트인 유지, `O-09` 필수 구독 검증 보존(`CANARY_CACHE_TTL` 60초 우회 강제 검사 분리), `R-06`·`R-07` 읽기 전용 사전 탐색(`R-07`은 `§28` `personal_assist.device_query` 게이트 하에 개방)을 위해 `§28` 참조·경로 목록과 `§50`을 추가했다. `capabilities.schema`(`1`), 닫힌 사유 집합, `available` 항목 단일 필드 불변식은 바꾸지 않는다. 키별 쓰기 주체(`desktop_owner:`·`Local` vs `is_owner_approval_actor`)·거절 규칙·부모 객체 우회 차단·출시 선행 조건 강제 게이트(`409 release_prerequisite_unmet`)·우선순위(전역 끄기 → 필수 검사/출시 게이트 → 저장 설정 → 부재 시 환경변수 폴백 → 기본 꺼짐, 기존 `server-rs/crates/af-desk-server/src/capability/misc.rs:69-76`·`server-rs/crates/af-desk-server/src/providers/agy_sandbox_profile.rs:309-316` 역전 정렬), `GET /api/settings/feature-status`(주체·`no-store`·닫힌 `reason`), `GET /api/lsp/status` 확장 필드 5종(닫힌 `unavailableCode`·`installMode` 우선순위), `POST /api/personal-connections/device/discovery`(주체·`no-store`·상태/오류 표·`availableKinds = supportedKinds ∩ allowedKinds`)를 정의했다. 형식 모델 3종 회귀 확인(`origin/main@17bf20bd0`): `abort_model`(`개별 자식 멈춤 변이 검출: 30 / 30`, 반례 0, `결과: 기대대로`), `gates_model`(`N1=0 N1a=0 N2=0 C=0 순환=0`, `변이 검출: 5 / 5`, `결과: 기대대로`), `personal_access_model`(`design/model/personal_access_output.txt` diff 0). 새 권한 전이가 없으므로 모델 파일은 수정하지 않았다. 영향 범위는 후속 구현 PR(`af-protocol`, `af-desk-tools`, `@codeden/contracts`, `af-desk-db`, `af-desk-server`, `@codeden/web`)이다.

### 2026-12-22 · #2408 (#2407) 구독 사용량 제한 창 결합과 교차 제공자 새 작업 추천 경계

계정의 최소 잔량과 초기화 시각이 서로 다른 창에서 선택되던 문제를 막고, 검증된 서로 다른 제공자 사이의 읽기 전용 새 작업 잔량 추천 계약을 §26.7·§30.4에 정했다. `limitingWindowId`·`limitingRemainingPercent`·`limitingResetsAt`·`limitingUsedPercentAt`·`earliestResetsAt`·`authGeneration` 결합 규칙, 미측정 `null`과 실측 `0%` 구분, `rate_limit_windows` 인증 세대 키 분리, 읽기 전용 `GET /api/usage/limits?headroom=new_task&projectId=<projectId>`(`recommended` 2개 이상 적격 제공자, 신선도 일반 `60`초·`agy` `300`초), `POST /api/sessions` `headroomSelection` 재검증(`409 headroom_changed`, `400 invalid_headroom_selection`) 및 추천 적용 세션 자동 재시도·재전송 차단을 추가했다. 같은 제공자 구독 계정 자동 전환·순환·합산 금지(`§26.7`, `ADR-0028`)와 `409 account_selection_required`는 그대로 유지한다. 상태 모델은 `session_failover_model`(46,198상태·108,149전이, 반례 0, 변이 21/21 검출)과 `failover_model`(929상태·1,782전이, 반례 0, 변이 14/14 검출)을 선행 갱신해 확인했다. 영향 범위는 #2407 후속 PR 02–PR 10(`af-protocol`, `@codeden/contracts`, `af-desk-db`, `af-desk-server`, `@codeden/web`)이다.

### 2026-12-22 · #2332 봇 워크플로 조건식의 누락값과 입력 오류 구분

§11과 §26.1에 조건식 8종의 작성·실행 규칙, `PredicateError` 오류 코드 3종(`E_WORKFLOW_PREDICATE_INVALID`, `E_WORKFLOW_PREDICATE_STATE_MISSING`, `E_WORKFLOW_PREDICATE_STATE_NOT_NUMBER`), 숫자 동등성(`f64::EPSILON`, `1`과 `1.0` 동일)을 추가했다.
`not_equals`가 누락된 기대값이나 상태 키를 참으로 처리하는 문제를 막는다.
기존 정의도 미리보기·시작·재개 전에 다시 검증한다.
영향 범위는 #2333, #2334, #2335다.

### 2026-12-22 · #2328 (#2323) 일반 워크플로 `delegate_af` 대기 및 완료 검증

일반 워크플로 `delegate_af`에서 승인 소비만으로 `SUCCEEDED`를 기록하는 문제를 막았다. §26.2에서 승인과 완료를 분리해 `RUNNING` 유지, 정의·상태 무결성, `state_json.botRunId` 연결 우회 차단, 동일 실행의 `DONE_VERIFIED`와 유효 `af_run_seals` 검증 후 완료 규칙을 정했다. §28에서 `bots.workflow_handoff_steps`를 조건부 서버 검사 표지로 분리했다. 적용 대상은 #2329 DB, #2330 서버, #2331 웹 및 후속 Phase D 구현이다.

### 2026-12-22 · #2324 (#2323) 워크트리 생성 출처와 삭제 권한

외부 경로 등록이 자동 삭제 권한으로 해석되는 문제를 막았다. §49에서 생성 출처(`desk_created` | `external` | `unknown`)와 등록 지문을 분리했다. 기존 행과 외부 폴더를 보존하고 소유자의 별도 수동 삭제 절차를 정했다. 적용 대상은 #2325 DB, #2326 서버, #2327 공용 계약과 웹이다.

### 2026-12-20 · #2070 AGY 관리 워커 승인 조건(§3.4, ADR-0002 C-2)

Desk의 일반 세션과 코어 관리 워커의 지원 범위를 구분했다. 세 공급자 CLI의 파일 수정만으로 워커 실행을 증명할 수 없어 실측과 설계 개정, 설치한 코어의 실제 실행 지원을 승인 조건으로 명시했다. 이번 변경은 `afScope` 허용 목록이나 §14의 실행 파일 고정 계약을 넓히지 않는다.

### 2026-12-20 · #2064 개인 연결 관리와 계정 표시

PA08에서 첫 허용 전에도 로컬 소유자가 계정을 관리하도록 §26.10과 §28에 관리 조회, 별칭과 재인증 절차를 정했다.

### 2026-12-20 · #2059 본인 캘린더의 빈 시간 조회

PA07이 메일 권한을 빌리지 않도록 §26.10·§28에 별도 동의와 대화별 작업 허용을 정했다. 일부 누락 시 빈 시간을 확정하지 않는다.

### 2026-12-20 · #2051 개인 대화 권한과 후속 질문

PA06이 워크플로 허용이나 끝난 질문의 참조를 재사용하지 않도록 §26.10·§28에 계정별 대화 허용과 새 목록 대조를 추가했다.

### 2026-12-20 · #2037 워크플로 조회와 중단 복구

PA05의 조회는 §26.10·§28에서 허용한 워크플로 안에서만 연다. 재시작 뒤 개인 자료를 DB에서 복구하지 않도록 권한을 다시 확인한 뒤 조회와 필터만 실행한다.

### 2026-12-20 · #2031 개인 OAuth 인증 복귀와 원격 권한 취소

PA03이 브라우저의 복귀 응답을 놓치지 않도록 §7.6과 §26.10에서 로컬 일회 수신과 시작 세션 확인을 분리했다. 여러 연결에 영향을 주는 제공자 권한 취소는 별도 확인을 거친다.

### 2026-12-20 · #1999 개인 계정 조회·철회와 직접 인증 인계

§7.6·§11·§26.5·§26.10·§28에 PA02~PA20이 지켜야 할 계정 분리와 변경 승인 조건을 추가했다. 철회 후 재허용해도 과거 결과를 사용할 수 없다. PA01은 실행 권한을 열지 않는다. 소유자 결정으로 철회가 권한 변경에 우선한다. 연결이 달라져도 결과 미확인 작업에 새 승인을 발급하지 않는다.

### 2026-12-20 · #1747 개별 자식 멈춤 실시간 연결 고정(`/ws` `hello.connectionId` + `X-AF-Connection-Id`)

`#881` P1(`PR #1992 discussion_r4991103880`)과 1차 독립 리뷰에서 확인된 두 가지 구조적 결함 — (1) 원시 TCP 소켓 기반 바인딩이 `af-desk-server`의 5초 `HEADER_READ_TIMEOUT` 유휴 종료(`hyper 1.13`) 및 클라이언트 HTTP/1.1 연결 풀링과 충돌하는 문제, (2) `/ws`로 발급한 `controlId`가 같은 인증 주체(`Local`·동일 `Mobile` 세션)의 다른 HTTP 연결에서 탈취될 수 있던 문제 — 을 근본 해결하기 위해 2026-12-20 소유자 `§8` 승인(옵션 B)에 따라 `§33.1`을 개정했다. 쓰기 가능한 인증 `/ws` 연결의 `hello` JSON 프레임에 서버 발급 메모리 전용 불투명 `"connectionId"`(`wsc_` 접두사, `mobile:readonly` 생략)를 추가하고, HTTP 세션 항목 조회(`GET /api/sessions/:id`·`/snapshot`·`/threads/:threadId/items`)와 `POST /api/sessions/:sessionId/subagents/stop`(본문 `{"itemId","controlId"}` 유지) 모두 요청 헤더 `X-AF-Connection-Id`가 같은 인증 주체의 살아 있는 `/ws` 연결과 일치할 때만 허용한다(헤더 누락·불일치·종료 시 조회는 `controlId` 생략, 멈춤은 `§33.1.5` 9행 `409 subagent_stale`·부작용 0건). `/ws` 종료·인증 철회 시 해당 `connectionId`에 묶인 모든 `controlId`만 연결별 색인으로 조회해 즉시 폐기하며, `§0` 중단·고장 모델 및 `design/model/src/bin/abort_model` 불변식은 무변경이다. 영향 범위는 `af-desk-server`, `af-journey-runner`, `desk-protocol`, `desk-gpui`, 웹·Android·iOS다.

### 2026-12-20 · #1984 공식 CLI 최신 버전 조회 출처 표 편입(`§32.4`)

`#1984` 실측 검증(2026-12-20, 읽기 전용 공식 메타데이터 조회 및 로컬 설치본 대조) 결과를 `§32.4` 제공자 능력 데이터 표에 반영했다. (1) `claude`: Native·Homebrew 설치는 GitHub Releases(`https://api.github.com/repos/anthropics/claude-code/releases/latest`, 실측 `v2.1.353`, `published_at: 2026-12-18T20:34:55Z`), npm 설치는 npm 레지스트리(`https://registry.npmjs.org/@anthropic-ai/claude-code/latest`, 동일 버전 확인 시 GitHub `published_at` 병행 조회)를 공식 읽기 전용 출처로 편입했다(`latestVersionCheck: true`, `optInAutoUpdate: false` 유지). (2) `codex`: npm 설치는 `https://registry.npmjs.org/@openai/codex/latest`(동일 버전 확인 시 GitHub `published_at` 병행 조회, 실측 `0.179.0`), Native·Homebrew 설치는 `https://api.github.com/repos/openai/codex/releases/latest`(`rust-v0.179.0`, `published_at: 2026-12-17T22:51:58Z`)를 공식 읽기 전용 출처로 편입했다(`latestVersionCheck: true`, `optInAutoUpdate: false` 유지). (3) `agy`: `ADR-0028` T2에 따라 Google 엔드포인트 직접 호출을 금지하고 비-Google 공식 읽기 전용 버전 피드가 없어 출처를 비움(`None`, `latestVersionCheck: false`, `checkStatus: "unavailable"` fail-closed)으로 고정했다. `§0` 중단·고장 모델 및 `design/model`은 무변경이다.

### 2026-12-20 · #1996 모바일 읽기 전용 CLI 업데이트 요약(`GET /api/updates` `cliUpdateSummary`) 권한 경계

`#1996` 소유자 `§8` 설계 변경 승인에 따라 `§7.6`·`§32.5`·`§32.9`·`§38`·`§42`를 개정했다. (1) 모바일(`mobile:standard`·`mobile:readonly`)에 대한 모든 메서드(현재 `GET`·`POST`) `/api/providers/*/update*`의 auth 계층 `403 forbidden` 차단과 `PATCH /api/settings` `providers.cliAutoUpdate`의 `403 owner_required` 차단을 `settings.mobile.allowConversationAccountSwitch` 설정과 무관하게 그대로 유지한다(`§32.9`의 `GET /api/providers/:id/update` 동시 요청 반례 문구도 "소유자 클라이언트"로 정정). (2) 이미 모바일에 허용된 `GET /api/updates` 응답에 기존 21개 키를 유지한 채 선택 캐시 읽기 전용 배열 `cliUpdateSummary?: Array<{ provider: string, currentVersion: string | null, latestVersion: string | null, displayState: "up_to_date" | "update_available" | "unavailable" | "unsupported_install_method" | "updating", checkedAt: string | null }>`를 추가한다(`mobile:readonly`의 `?refresh=1` `403 forbidden`, `mobile:standard`의 `?refresh=1` §38 앱 피드 동작, 철회·미인증 기기 `401 unauthorized` 유지). (3) `cliUpdateSummary`는 서버 메모리 캐시(§32.4 조회 캐시·§31.6 기확인 `version`·진행 중 `state`)만 읽기 전용으로 복사하며 호스트 경로(`executablePath`, `afReinstallRoots`), CLI 인자, `stderr`/로그/`lastUpdate.detail`, 인증·계정 정보를 포함하지 않고 `GET /api/updates` 호출(`?refresh=1`·캐시 만료·재기동 직후 포함)에서 프로바이더 CLI 대상 외부 재조회·CLI 실행·설치·설정 변경을 각 `0`회로 제한한다. 이 요약은 `settings.mobile.allowConversationAccountSwitch`와 완전히 무관하며, 모바일 클라이언트는 필드가 없거나 미지원·알 수 없는 `displayState`이면 `'컴퓨터에서 확인'`으로 폴백하고 연결 해제 시 이전 요약과 늦은 응답을 폐기한다. (4) `§0` 중단·고장 모델 바깥의 읽기 전용 요약이므로 `design/model`(`abort_model`·`gates_model`·`policy_model`)은 무변경이다. 영향 범위는 `af-desk-server`, `app/packages/contracts`, `mobile`(Android·iOS) 및 `#1984`·`#1988`·`#1990`이다.

### 2026-12-20 · #1982 구독 계정 자동 전환 차단·다중 로그인 경계 및 소유자 선택형 CLI 자동 업데이트 계약

상위 설계 `#1981`의 소유자 결정에 따라 `§7.6`·`§26.7`·`§28`·`§30.2`·`§30.4`·`§30.8`·`§32`·`§36`과 `ADR-0028`을 개정하고 기존 `#684`·`#725`·`s26-7-amendment` 결정은 변경 이력으로 보존한다. (1) `§26.7`·`§30.2`(순서 2b 신설)·`§30.4`·`§30.8`·`ADR-0028`: 같은 프로바이더 구독 계정 간 자동 전환·순환과 동의 없는 API 과금 대체를 전 경로에서 전면 금지하고(Class B `B9` 자동 순환 하네스 Unship), 구형 `autoSwitchOnLimit`·`accountFailover` 설정·구형 앱 쓰기·설정 복원이 실행 권한으로 승격되지 않도록 실효 `false`로 고정했다. 계정별 4축 분리·상태 전이(`unsupported`·`unverified`·`needs_login`·`verified`)·표지 전환기 하위 호환(구 `B9` 복수 계정 설치 회귀 방지)·`switch-account` 필드/호환/`blockReason` 표·공식 개별 로그아웃(`POST /api/provider-accounts/:id/logout`)·영향 요약(`GET /api/provider-accounts/:id/impact`)·앱/기기 연결 해제(`DELETE /api/mobile/devices/current`·`:id`) 분리·제공자 능력 8필드 표(기본 `false`)·Rust 서버 단일 사용량 정책(`60`초 기본, `agy` `300`초 하한, 4앱 요청 합치기)을 정했다. (2) `§7.6`: `mobile:standard`의 대화 수동 계정 선택은 `allowed_project_ids` 일치 + 소유자 설정 `settings.mobile.allowConversationAccountSwitch == true`(기본 `false`) 충족 시에만 허용하며, 호스트 로그인·계정 변경·개별 로그아웃·영향 조회·CLI 갱신은 auth 계층 `403 forbidden`, 프로젝트 기본값·설정 쓰기는 `403 owner_required`, 미허용 모바일 전환은 `403 mobile_account_switch_forbidden`으로 고정했다. (3) `§32`·`§36`: `§23` 제품 자체 갱신은 유지한 채 기설치 공급자 CLI(§31.2 첫 실행 가능 사본 단위) 전용 선택형(opt-in, 기본 `false`) 유휴 자동 업데이트 예외, 구형 `outcome` 4값 enum 호환(`outcomeDetail` + 닫힌 `failureClass` 매핑표), `retryCount` 재시도 시작 증가 및 `autoPausedReason` 해제 규칙, 읽기 전용 설치 후 회귀 확인(모델 턴·유료 호출 `0`건)을 정했다. (4) `§28` 및 정형 모델 연동: `providers.multi_account_login`과 `providers.cli_auto_update` 표지를 기본 `Unavailable(Disabled)`로 등록했으며 `#1982` PR은 문서·계약 전용으로 제품 실행을 켜지 않는다. `abort_model`·`gates_model`은 무변경이나, `policy_model.rs`(`af-protocol/tests/policy_model_correspondence.rs` `include!` 직결)·`session_failover_model.rs`·`failover_model.rs`(`coverage.tsv` `check_model_drift` 직결)는 현행 `main`의 구 `s26-7-amendment` opt-in 전환 경로를 모델링하고 있으므로 `#1983` 착수 시 서버 코드보다 먼저 3개 모델에서 opt-in 자동 전환 경로를 제거하고 "구형 `autoSwitchOnLimit: true`에서도 자동 전환 0회" 불변식·변이 검출·반례 0 출력을 갱신한 뒤 서버 코드와 대응 시험을 동기화한다. 영향 범위는 `design/model`, `af-policy`, `af-protocol`, `af-desk-db`, `af-desk-server`, `desk-protocol`, `desk-gpui`, `app/packages/contracts`, 웹·Android·iOS(`#1983`–`#1990`)다.

### 2026-12-19 · #1747 개별 자식 멈춤 제공자 지원 표·`claude` `stop_task` 계약 및 중단 모델 선행 갱신

2026-12-19 소유자 승인 실측(`#1747#issuecomment-7860673207`)으로 `claude 2.1.353` `stream-json` 백그라운드 `local_agent`의 `control_request(subtype: "stop_task", task_id)` 단독 취소와 형제·부모 보존을 확인했고, `codex 0.179.0`과 `agy`는 공식 단독 취소 API 부재로 관찰 전용(fail-closed) 유지를 확정했다(`#1747#issuecomment-7858899667`). 이에 맞춰 `design/model/src/bin/abort_model/subagent.rs`를 선행 갱신해 `ClaudeAgent` 단독 개방·`CodexSpawn`/`Agy`/`Other` 차단·병렬 형제/부모 완료 보존·전송 전 `runner_unavailable` 무영속 거절·SQLite 선행 영속 실패 차단·재시작 시 `requested→unknown` 복원·전송 뒤 단절 시 동일 연결 기존 접수 `202` 반환·`control_response(error)` `unknown` 처리(자동 재시도·부모 `interrupt` 대체 금지)를 25,344경로 반례 0건·변이 30/30 검출로 검증하고, §33.1에 제공자별 지원 표(런타임 버전 `>= 2.1.353`·`local_agent` 한정), `POST /api/sessions/:sessionId/subagents/stop`의 12단계 판정·거절 순서(`202`/`401`/`403`/`404`/`409`/`503`/`500`), 5초 응답 대기 기한과 실서버 수락 기준을 반영한다. 영향 범위는 `design/model`, `af-desk-db`, `af-desk-server`, `desk-protocol`, `desk-gpui`, `app/packages/contracts`, 웹·Android·iOS다.

### 2026-12-19 · #1751 해소 증명 스키마·`/ws` 표지 변경 알림·복구 표시 해제 계약

§47.2.1에 후속 서버·4앱 구현 전에 고정해야 할 세부 규칙 세 가지를 추가한다: `personal_release/manifest.json`의 단조 증가 `release.deploymentRevision`·`release.resolvedStops`·`release.resolvedRecoveries` 스키마와 `personal_assist_safety_resolutions`(v1→v2 단일 트랜잭션 전환, 중지 행 영구 보존 및 하위 `deploymentRevision`·위반·충돌 배포본 복귀 `409` 차단), 본문 없는 `/ws` 이벤트 `personal_assist.capability_changed`(상태 차단·확정 후 전송, `payload: {}`, 수신 즉시 폐기 뒤 `GET /api/snapshot` 재조회), 강제 종료 뒤 남은 `personal_assist_safety_state` 잔여 복구 표시의 `NULL` 해제 조건(새 배포본 `resolvedRecoveries` + 미차단 새 실행 주체 재기동 정리 + 소유자 켜기 단일 트랜잭션, 미저장 위반 시 정상 종료에서도 표시 유지, 차단 중 `true` 재요청 비생략). 출시 표지는 여전히 기본 꺼짐(`release: null`)을 유지한다. 영향 범위는 `af-desk-db`, `af-desk-server`, 웹·Mac·Android·iOS다.

### 2026-12-18 · #1896 봇 대화 압축 주체·기준·대화별 횟수 계약

§48에 일반 세션과 봇 대화(`bot:{botId}`)의 압축 주체(`desk`), 출처(`desk_bot_window`·`desk_bot_threshold`), 전역 임계값 미적용 표기(`thresholdPercent: null`, `inheritedFrom: null`), `through_seq` 전진 저장만 세는 Desk 요약 횟수와 `turnId` 중복 방지 제공자 압축 횟수 분리, 과거 미기록 상태(`countStatus`), 대화별·루틴별 격리 규칙을 추가한다. 소유자가 2026-12-18 추천안을 승인했다. 영향 범위는 af-protocol, af-desk-db, af-desk-server, app/packages/contracts, 웹·Mac GPUI·iOS·Android 사용량 표시다.

### 2026-12-18 · #1883 Kotlin LSP 메모리 예산과 서킷 브레이커 복구

§36의 메모리 상한과 OOM 서킷 브레이커 규칙을 개정한다. Kotlin 프로젝트 모델 환경에서 1 GiB 상한과 영구 차단 때문에 모든 LSP 조회가 막히던 문제를 해결하기 위해서다. 소유자는 언어별 개별 상한(Kotlin 4 GiB, 그 외 1 GiB), 동적 전역 상한(Kotlin 활성·시작 중 5 GiB, 그 외 2 GiB, 동시 실행 4개 유지), 전역 압력 축출과 개별 OOM 누적 분리, 개별 상한을 2회 넘겼을 때 60초 대기와 1건 시험 요청 복구 절차를 승인했다. 영향 범위는 af-desk-server다.

### 2026-12-18 · #1751 내장 출시 기록과 안전 중지 저장

§47.2.1에 서버 빌드에 포함하는 출시 기록의 형식, 중지 기록의 저장 항목, 서버가 관측할 수 있는 사건과 없는 사건을 정한다. 설정이나 기기의 주장으로 기능을 열지 않고, 관측하지 못한 사건을 0건으로 보고하지 않기 위해서다. 소유자는 내장 기록과 별도 중지 저장소를 승인했다. 중지 저장에 실패한 뒤 재시작해도 막히도록 접근 전 복구 표시와 안전 테이블 소실 판정을 더한다. 실제 출시 증거가 없어 기능은 꺼짐을 유지한다. 영향 범위는 af-desk-server, af-desk-db다.

### 2026-12-18 · #1020 문서 일치 확인

§36에 소유자 전용 읽기 API `POST /api/lsp/document/verify`를 추가한다. 클라이언트의 기록만으로는 언어 서버가 지금 가진 본문을 알 수 없어 다른 파일로의 이동을 막아 두었다. 소유자는 대상 문서의 판과 본문이 모두 같을 때만 이동을 허용하는 방식을 승인했다. 영향 범위는 af-protocol, af-desk-server, desk-protocol, desk-gpui다.

### 2026-12-17 · #1747 개별 자식 멈춤 승인

§11과 §33.1에서 관찰 권한과 개별 제어 권한을 분리한다. 다른 부모나 형제에게 명령을 보내지 않도록 서버가 실행 세대별 대상을 확인한다. 대상은 af-desk-server, desk-protocol, desk-gpui와 웹·모바일의 자식 작업 표시다. 소유자는 전용 경로를 승인했다. 개별 취소가 입증되지 않은 자식은 계속 관찰만 허용한다.

### 2026-12-17 · #1744

§9·§20.2·§39.7에서 접수와 완료를 분리한다. 역순·부분 답장을 보존하려고 [수신자별 저장 방식](../model/room_delivery.md)을 채택한다. 영향 범위는 af-desk-db, af-desk-server, af-journey-runner, 웹·Mac·Android·iOS다.

### 2026-12-17 · #1748 기본 초안

개인 답장과 일반 대화를 구별하기 위해 §47.9에 전용 작성 요청과 저장 순서를 추가한다. 영향 범위는 af-desk-server, af-desk-db, 웹·Mac·Android·iOS다.

### 2026-12-17 · #1750

저장한 예문을 사용자가 직접 요청한 초안 한 건에만 쓰기 위해 §47.1·§47.3·§47.10에 적용·사실 검증·되돌리기 규칙을 추가한다. 영향 범위는 af-desk-server, af-desk-db, 웹·Mac·Android·iOS다.

### 2026-12-17 · #1748

§47에서 클라이언트 신고가 제안 횟수를 늘리지 않도록 서버가 확정한 기본 초안의 수신 기록을 요구한다. 영향 범위는 af-desk-db, af-desk-server이다.

### 2026-12-17 · #1751 개인 답장 기능의 출시 조건

§28과 §47.2.1에 소유자 설정과 안전 중지를 정의한다. 기존 고정 비활성 상태에는 출시 후 제어 경로가 없었다. 영향 범위는 af-desk-server, af-desk-db, 웹·Mac·Android·iOS다.

### 2026-12-17 · #1749

§47에서 같은 계정의 네 앱에 예문 저장과 철회를 허용하고 기기 연결 해제 시 접근을 차단한다. 영향 범위는 af-desk-server, af-desk-db, 웹, Mac, Android, iOS이다.

### 2026-12-17, 설계 변경 (§47 개인 대화 말투 제안 Phase 1 직접 예문 MVP와 §28 `personal_assist.reply_style` 표지, `#1082` 선택지 (가))

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §47을 더했다: 신호 기록, 규칙 판정 순서, 계정당 24시간 1장, `dismiss` 7일·`opt_out` 유지, `BEGIN IMMEDIATE` 단일 기기 표시 권리, 직접 예문 저장(1–1000자, 최대 10개)과 철회 시 즉시 삭제, HTTP 10개 경로와 오류 코드, SQLite 4개 테이블 불변식. §28에 `personal_assist.reply_style`(기본 `disabled`, `/api/personal-assist/**`)을 더했다. 메일 보낸편지함 커넥터, AI A/B 실험, 4플랫폼 UI는 Phase 2로 미룬다 | 자동 노출 전에 빈도 제한·중복 노출 방지·철회를 서버 계약으로 먼저 고정하려고(`#1082` 선택지 (가)) | `af-protocol`, `af-desk-db`, `af-desk-server`, `app/packages/contracts`, `app/apps/web` 생성 계약 |
| 2 | §47.3·§47.6에 예문의 NUL·제어 문자 거부(`422 style_example_invalid_char`)와 비밀값 거부(`400 secret_detected`)를 더했다. §47.3·§47.4·§47.5에 표시 없이 만료된 예약의 `feedback`을 `410 suggestion_expired`로 거부하는 규칙을 더했다 | 예문은 말투 주입에 다시 쓰이므로 숨은 문자와 비밀값을 저장하지 않으려고. 만료 카드의 `feedback`이 24시간 상한을 쓰지 않게 하려고 | `af-desk-db`, `af-desk-server` |

### 2026-12-17 · #1743

§26.9·§39에서 방 메시지 발신자와 자동 실행 판정을 분리해 재시작 뒤에도 인증된 작성자를 유지한다. 영향 범위는 af-desk-server, af-desk-db, 방 전송 클라이언트 4종이다.

### 2026-12-17, 설계 변경 (§26.4 철회 기억 복원 미리보기·소유자 항목별 복구, §28 `bots.memory_restore_review`, `#1420` 선택지 (가))

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §26.4에 "철회 기억의 복원 미리보기와 소유자 항목별 복구"를 더했다. 오프라인 복원의 기본은 묘비 전부 보존·되살림 0건으로 그대로 둔다. 읽기 전용 미리보기 `POST /api/bots/backups/memory-restore/preview`(비밀 가림 미리보기, DB·백업 무변경)와 소유자 명시 허용 목록 복구 `POST /api/bots/backups/memory-restore/unforget`(한 트랜잭션, 고른 항목만 묘비 해제, 하나라도 부적격이면 전체 거절)을 정했다. §28에 표지 `bots.memory_restore_review`(기본 `disabled`, 설정 `bots.memoryRestoreReview`로만 열림)를 더했다 | 백업에 남은 철회 기억을 소유자가 보고 항목별로만 되살리게 하되, 기본 철회 유지와 소유자 전용 경계를 약하게 하지 않으려고(`#817` 후속). Phase 2 화면은 이 개정에 포함하지 않는다 | `af-protocol`, `af-desk-db`, `af-desk-server`, `app/packages/contracts`, 생성 TS 계약 |

### 2026-12-17, 설계 변경 (§27.5 만료 경계의 회복 보고를 한 트랜잭션으로 — 모델 13 `expiry_boundary_atomic`, `#1435` 선택지 (가))

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §27.5 "노드 사망과 재시작"에 "만료 경계의 회복 보고"를 더했다. 스윕 전 `running`에 닿은 회복 `BLOCKED(interrupted)`가 커밋 시점에 만료됐으면, 서버는 한 트랜잭션에서 `unknown`·`expired`로 내린 뒤 회복 예외를 적용해 `reported`로 기록한다. 회복이 아닌 보고는 그대로 `409 stale_lease`다. 만료 확인은 커밋 시각과 `qa_attempts` 쓰기 직전 시각 두 번이며 둘 다 같은 판정을 한다. 다른 임대·다른 노드·`nodeId` 없음은 만료 판정 전에 거절하고 attempt를 내리지 않는다. 모델 13을 먼저 고쳤다: 가드 `expiry_boundary_atomic`, 변이 `qa_expiry_boundary_rejects_recovery`(Q4)·`qa_expiry_boundary_accepts_any`(Q6) | 경계에서 `409 stale_lease`를 받은 노드가 저널을 닫아 attempt가 `unknown`에 남았다(Q4). 노드 변경 없이 서버만 고치는 선택지 (가) | `af-desk-db`(`qa_nodes_leases.rs`), `design/model`(`qa_lease_model`) |

### 2026-12-17, 설계 변경 (§27.5 취소 요청된 attempt의 늦은 보고 뒤 `cancel-ack` — 모델 13 `stale_report_acks_cancel`, `#1460`)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §27.5에 "취소 요청된 attempt의 늦은 보고"를 더했다. 결과 보고·lease heartbeat의 `409 stale_lease`는 attempt가 `unknown`이고 `stop_requested_at`이 있고 같은 임대·같은 노드일 때만 `error.cancelRequested = true`를 싣는다. 노드는 그때만 저널을 `CancelAcking`으로 바꾸고 `cancel-ack`를 보낸다. 시작 게이트 heartbeat도 같은 규칙을 따른다. 모델 13을 먼저 고쳤다: 가드 `stale_report_acks_cancel`(기본 켬), 상태 `sc`(취소 요청을 알고도 저널을 닫음), `Q4`의 다시 실행 대기에서 `sc = 1`을 뺐다. 옛 동작은 변이 `qa_stale_report_drops_cancel`(Q4)로 남겼다 | 노드가 `cancel-ack`보다 결과 보고를 먼저 보냈고 그 보고가 임대 만료 뒤면, 서버가 `409 stale_lease`로 거절하고 노드는 저널을 닫아 사용자 취소가 `unknown` + 취소 요청됨에 남았다. 소유자 위임 결정 (b′)(2026-12-16). `cancel_ack_qa_job_lease`는 취소 요청 없이도 `cancelled`로 바꾸므로, 노드가 모든 `stale_lease`에 `cancel-ack`를 보내면 취소 요청 없는 만료까지 `cancelled`가 되어 Q4를 깬다. 그래서 취소 요청 여부를 서버가 응답에 알린다 | `af-desk-db`(`qa_stale_lease_cancel_requested`), `af-desk-server`(QA 노드 `report`·`heartbeat` 경로의 `409 stale_lease` 본문), `af-qa-node`(`ClientError::HttpStatus.cancel_requested`, 보고 끝 거절·게이트 분기), `design/model`(`qa_lease_model`) |

### 2026-12-16, 계약 보강 (§26.7 사용량 기록의 시작 주체 `initiator_kind`, `#1546`)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §26.7에 `usage_ledger.initiator_kind`의 여섯 값(`owner`·`owner_routine`·`automation`·`agent`·`non_owner`·`unknown`), 세션·봇·방 시작 경로별 분류, 근거가 없을 때의 `unknown` 기록(기본값 포함), 같은 턴 재기록 시 덮어쓰기 금지, `byInitiatorKind`·`groupBy: "initiator_kind"` 집계 규칙을 정했다. 시작 주체를 실효 권한과 나눠 세션은 만들 때 `sessions.initiator_kind`에 한 번 두고(PATCH 불변, 판정 순서 명시), 봇 턴·방 실행은 명시적으로 싣고 위임·세션 안 호출·심화 단계는 부모 값을 물려받게 했다(`MobileStandard`는 소유자 미증명). 세션을 만드는 저장 API는 시작 주체를 필수 인자로 받고 `startMeta.elevationGrant` 추정을 두지 않으며, 루틴 수동 실행은 요청자 권한 출처로, 일정 디스패치만 `owner_routine`으로 기록한다. 기록 전용이라 실행·중단·전환 판정은 바뀌지 않으므로 `design/model` 변경은 없다 | 병합되지 않은 `feat/agy-d-t3`의 시작 주체 기록이 `main`에 없었다. 그 브랜치는 열 기본값을 `owner`로 두고 모르는 경우 일부를 소유자로 추정했으므로, 이 계약은 기본값과 미확인 경로를 `unknown`으로 닫는다 | `af-desk-db`(`migrate.rs`, `write_sessions.rs`, `write_usage.rs`, `read.rs`, `models.rs`), `af-desk-server`(`session_runner.rs`, `bot_chat_runner.rs`, `room_runner.rs`, `automation_engine.rs`, `routes_batch3`, `features/read_api/usage.rs`), `app/packages/contracts` |

### 2026-12-16, 계약 보강 (§34 CR2 지속 승인 기억 와이어 형식, `#999`)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §34.10을 신설해 `/api/recall/memories` 목록·승인·단건·철회(`POST …/revoke` 단일 경로) 응답 형식, `plannedMemoryIds`, 첫 전달 1회 주입 시점, `startedBy.kind = "user"` 조건, 모바일 `allowed_project_ids` 범위 검사를 고정하고, §34.4 멱등 비교에 `excludeMemoryIds`를, §34.9 `mobile:readonly` 거절 대상에 기억 목록·단건 조회를 더했다 | PR #1501 1라운드 리뷰에서 와이어 형식 미기재·재시도 재주입·범위 검사 누락이 지적됐고 소유자 위임 결정 D1·D2로 확정했다 | `af-desk-db`, `af-desk-server`, 4클라이언트(`#1000`–`#1003`) |
| 2 | §34.10에 첫 실행 프롬프트 한정 주입(자동 재시도·권한 모드 대체 실행 포함 제외), 기억만 있는 첫 턴의 재개 토큰 유지, 중복 응답의 `plannedMemoryIds`, 세션 생성·첫 메시지의 모바일 범위 검사, `mobile:readonly` 인증 단계 거절, 거절 시 무기록, 꺼진 상태의 `excludeMemoryIds` 존재 자체 거절, 참고 데이터 URL의 도구 권한 배제, 상태·철회 기록 강도 우선을 더했다 | PR #1501 2라운드 리뷰(재시도 재주입·URL 권한 확대·첫 턴 범위 우회·멱등 409) 반영 | `af-desk-db`, `af-desk-server` |
| 3 | §34.10에 캐시된 권한 모드 대체 첫 실행의 기억 보류(`memory_fallback_withheld`), `/messages` 동작 한정 계획(`steer`·`send-now` 제외), 재전송 `plannedMemoryIds`의 범위 검사, `mobile:*` 호출자 토큰 재검증 실패 시 닫힘을 더함 | 4라운드 리뷰에서 대체 실행·대기열 우회·범위 누출·모바일 범위 열림 경로가 확인됨 | `af-desk-server` |
| 4 | §34.10에 감사 목록의 모바일 프로젝트 범위·`mobile:readonly` 기억 행 숨김과 목록 질의 `excludeMemoryIds` 빈 항목 거절을 더함 | 5라운드 머지 게이트에서 감사 조회 범위 우회(B2)와 제외 목록 규칙 불일치(M8)가 확인됨 | `af-desk-server` |
| 5 | §34.10에 실행별 고정 계획(활성화·대체 여부·기억 없는 전송을 한 번만 읽음)으로 주입·감사를 정하는 규칙과, 모바일 범위 재검증 실패를 모든 회상 경로에서 조회 전 `401`로 끝내는 규칙을 더함 | 5라운드 머지 게이트에서 실행 중 캐시·설정 재조회 경합과 재검증 실패 시 감사 조회 `200`이 확인돼 소유자가 접근 재검토안을 채택함 | `af-desk-server` |

### 2026-12-16, 설계 변경 (제공자 계약을 실행 판정에 합성 — 정책 모델 `P23`–`P25`, §30.1·§30.2·§30.8, `#887`)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `policy_model.rs`에 제공자 계약 판정(`ContractCase`: 자격 증명 전달·완료 위조·다른 부모 소유자·등록부 불일치)을 정지·끄기 다음, 모델 해석 앞에 합성하고 성질 `P23`(계약 위반 실행 0)·`P24`(순서 2a의 거부 코드 순서)·`P25`(계약을 지키면 결과 불변, 부모 상한 초과 요청은 좁힘)와 변이 8개를 추가(변이 83→91, 순서 2a 기대 코드는 독립 표로 판정). 기존 `parent_cap_off` 변이의 기대 성질에 `P25`를 더함. §30.2 표에 순서 2a와 거부 코드 4개(`credential_forwarding_forbidden` 403, `completion_spoofing_forbidden` 403, `permission_escalation_denied` 403, `provider_contract_unsupported` 409)를 넣고 §30.8을 신설 | 등록부 계약이 `GET /api/providers/contracts` 보고에만 쓰이고 실행 지점은 계약을 보지 않았다(`#887`). §30.1 단일 함수 규칙을 지키려고 실행 지점에서 따로 판정하지 않고 `effective_policy` 안의 한 순서로 넣었고, §30.5의 "좁힌다"와 맞추려고 권한 승격은 거부하지 않는다(소유자 위임 승인, `#887` A안) | `af-policy`(`effective_policy`), `af-desk-server`(`policy_shadow.rs`, `providers/contract.rs`), `af-protocol` 대응 시험 |

### 2026-12-16, 설계 변경 (§27.5 늦은 보고를 fail-closed로 — 모델 13 `Q4` 재정의·`Q6` 신설, `#799`)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §27.5 "실행 중 만료와 늦은 보고"를 바꿨다. 이전: 같은 임대의 늦은 보고는 `unknown`에서도 받아 `reported`로 기록한다. 이후: 임대 만료 뒤의 결과 보고는 `leaseId`가 같아도 `409 stale_lease`로 거절한다. 예외는 같은 임대·취소 요청 없음·증거 없음인 `BLOCKED(interrupted)` 회복 하나다. 거절된 attempt는 `unknown`으로 남고, 사람이 다시 실행해 새 attempt와 새 임대로 다시 돌린다. 모델 13(`design/model/src/bin/qa_lease_model.rs`)을 먼저 고쳤다: `late_report`를 `accept_late_result`(기본 끔)로 바꾸고, 재시작 회복 결과를 일반 `BLOCKED`와 구분했다. `Q4`는 "노드와 연결이 살아 있는 끝 상태는 결과 기록됨·취소 완료, 또는 기기를 반납하고 저널을 닫은 `unknown`(사람의 다시 실행 대기)"으로 넓혔다. 단, 취소 요청 없는 재시작 회복을 가진 `unknown`은 대기로 인정하지 않는다. `Q6`(임대 만료 뒤의 결과는 기록되지 않는다)을 새로 두고, 수락 조건과 따로 판정한다. 옛 규칙은 변이 `qa_accept_late_result`(`Q6`), 회복 거절은 `qa_reject_recovery`(`Q4`), 취소 요청을 무시한 회복은 `qa_recovery_ignores_cancel`(`Q6`)로 남겼다. 회복의 증거 없음 조건은 모델 밖이며 서버 가드 `server-rs/crates/af-desk-db-delivery/src/qa_nodes_leases.rs:2673`(`!has_evidence_metadata`)가 맡는다. 이 가드의 음성 시험은 아직 없다(#1434). 회복 보고 재전송 규칙을 §27.5 "노드 사망과 재시작"에 명시했고, 코드 불일치는 #1433으로 분리했다. 회복 보고가 `running` 중 커밋 시점 만료로 거절되는 경계 경로는 #1435로 미뤘다. 설계 264 상태·796 전이 반례 0, 변이 11/11. `abort_model`·`gates_model` "기대대로" | 기준 코드가 SPEC과 달랐다. `server-rs/crates/af-desk-db-delivery/src/qa_nodes_leases.rs:2696`은 `unknown`에서의 결과 보고를 `stale_lease`로 거절하고, `server-rs/crates/af-desk-db-delivery/src/qa_nodes_leases.rs:2667`은 `BLOCKED(interrupted)` 회복만 받으며, `server-rs/crates/af-desk-db-delivery/src/qa_nodes_leases.rs:902`은 `running`이어도 커밋 시점에 만료됐으면 거절한다. 시험 `server-rs/crates/af-desk-server/tests/qa_node_lease_and_room_dedup.rs:295`, `server-rs/crates/af-desk-db/tests/qa_lease_and_room_db.rs:217`, `server-rs/crates/af-desk-db/tests/qa_lease_and_room_db.rs:244`, `server-rs/crates/af-desk-db/tests/qa_lease_and_room_db.rs:1137`이 이를 고정한다. 노드는 `server-rs/crates/af-qa-node/src/runner.rs:1042`에서 `stale_lease`를 끝 거절로 보고 저널을 닫는다. 소유자가 2026-12-16에 코드 쪽(fail-closed)을 택했다(`#799`, PR `#1084` 리뷰 스레드) | 코드 변경 없음. `af-desk-db`·`af-desk-server`·`af-qa-node`의 현재 동작을 정본으로 올림. 해당 `M<n>.md` 없음(§27은 `M*.md`에 없음) |

### 2026-12-15, 설계 변경 (직접 API 런타임 3종 도입 — 정책 모델 `P11`–`P22`, §26.6·§26.7·§28·§30, `#1386`·`#1394`)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `policy_model.rs`에 런타임 종류(설치형 / 직접 API / 모르는 id)를 더하고 직접 API를 정지·프로바이더 끄기·허용 목록·보호 경로의 공통 판정에 합성해 성질 `P11`–`P22`와 변이 55개를 추가(변이 28→83). 직접 API는 `effective_policy_for_host`의 결과(정지·끄기·허용 목록·보호 경로·권한·읽기 전용 잠금) 위에 표지·호스트·시작 주체·선호 일치·후속 호출 고정을 더하고, 설치형은 그 결과와 같음을 독립 기준으로 비교(`P17`). 선호·바인딩 양방향 일치와 선호가 비었을 때 바인딩 실행(`P15`, `P18`), 저장 시 `ownerOnlyChat` 강제(`P19`), 후속 호출 고정(키 버전 포함, `P20`), 직접 API 거부 코드의 계약 순서(`P21`), 소유자 전용 쓰기(`P22`), 시작 경로(`P14`)를 포함. §26.6에 저장 시 검사 순서와 `direct_api_owner_only_chat_required`, 런타임 종류 정의(기존 `unknown_provider` 유지), 키 전달 채널 제한, §30.2에 `binding_changed`·`direct_api_host_not_allowed` 반영, `/api/policy/evaluate`는 순서 4·5를 판정하지 않음. §26.6에 직접 API 런타임 `anthropic-messages`·`openai-responses`·`google-generate-content`(비코딩 봇 바인딩 10→13종), 바인딩 규칙(`accountId` 필수·`model` 명시·`endpoint`·`adapter`·클라이언트 `vaultRef` 금지·서버가 키 참조 채움), 고정 공급사 HTTPS 호스트와 소유자 `httpEndpointHosts` 동시 충족, 키는 `ServerVault`만(`secrets.json`·`vault:provider_account_<id>` 금지, 키 버전은 키 항목 교체·폐기마다 오르는 정수 세대), owner-only 검사 지점 전수(채널 바인딩 저장·티켓 연결·계정 변경·프로바이더 끄기 포함, 상태 코드 403), 저장 순서 전체와 경로별 모르는 id 코드(`unsupported_harness`·`unknown_provider`), 직접 API 쓰기의 소유자 전용(`owner_required`), 선호·바인딩 일치(`binding_selection_conflict`), 런타임 추가 조건 4개를 정함. `ProviderBindingSchema`가 `.strict()`이고 `accountId`가 없으므로 Zod 확장은 후속 PR이라고 명시. §26.7에 직접 API 턴의 소유자 전용(`direct_api_owner_only_required`)을 더하고 공유 기능 예외에서 직접 API를 제외(다중 사용자 공유는 별도 사용자 결정 전까지 닫힘). §28에 런타임별 표지 3종(`providers.anthropic_messages`·`providers.openai_responses`·`providers.google_generate_content`, 기본 `disabled`). §30.1·§30.2·§30.4에 실행 지점을 "모델 호출 시작"으로 넓히고(후속 호출 포함), `executionMatrix` 3종 고정과 직접 API의 관계, 판정 순서 3–5 신설(표지·목적지, 시작 주체, 선호·바인딩 일치와 후속 호출 고정)과 기존 3–5의 6–8 이동, 허용 목록 `default` 규칙 예외, 자동 편입·대체 제외를 정함. 호출 예약·정수 금액 원장·루프백 가짜 시험·유료 호출 예외 절차·전송 구현은 후속 절에서 정하며 이 개정에 포함하지 않음 | 구독 CLI 없이 소유자가 자기 API 키로 같은 봇·방에서 공급사 모델을 고를 수 있게 하되 기존 구독 소유자 전용 경계·허용 목록·대체 금지가 직접 API에서 약해지지 않게 하려고(`#1386` 통합 설계안, `#1394`). 코드·마이그레이션 0줄 | 직접 API 후속 전체(DB CHECK 13종·Zod·Rust 검증·보안 저장소·전송·호출 예약), `policy_model_correspondence` 대응(입력 공간 불변), `P4-BOT-PLATFORM.md` §1.1, ADR-0013·ADR-0028 |

### 2026-12-15, 설계 변경 (`#1216` 소유자 명시 승인 — `§16.3`·`§19`·`§20.3`·`§25.4`·`M1.md` C12/§4 정합)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§20.3`·`M1.md` C12 정합 및 `§19`·`§16.3`·`§25.4`·`M1.md` §4 명확화(`#1216#issuecomment-7699774182`): (a) `approval`·`question`·`spec_approval` INBOX 항목은 최신 보드의 안정 필드 `actions[]`(및 `actions[]`가 빈 `waiting.kind == "human"` 대체)에서만 계산(Class A)하며 서버 DB에 저장하지 않음(비안정 `waiting_on` 미사용), (b) `POST /api/af/act`는 실행 직전 신뢰된 최신 보드 `actions[]`에서 프로젝트·run·동작·선택지·소유자 권한을 재검증해 유일하게 일치한 원본 `argv`만 고정 `af`로 `human: true` 실행하며 임의 명령·셸·미지원 `af act` 합성 금지(불일치·철회·모호·비허용 선택지·stale 시 CLI 호출 `0`건), (c) `POST /api/af/install`은 `{project}` 시 `install --project <id>`, `{path}` 시 `install --root <path> --remove-v1-registrations`를 `human: true`로 전달하고 화면 쓰기 조작의 `AF_HUMAN_SURFACE=1` 경계와 활성 run `78` 보호를 유지 | 고정 `af 2.0.0-alpha.2`에 없는 합성 `af act` 호출과 `waiting_on` 비안정 필드 의존·계산 INBOX 누락·화면 쓰기 `human: false`·`install --project` 대상 어긋남을 계약과 서버 단일 경계에서 함께 바로잡기 위함(원장·정형 모델 무변경) | `design/SPEC/{CONTRACTS,M1}.md`, `af-desk-db`(`projection.rs`), `af-desk-server`(`features/af_cli/{cli,attach_inbox}.rs`, `server.rs`, `tests/pinned_af_capability_contract.rs`), Web C13 E2E(`app/apps/web/e2e/af-c13.spec.ts`) |

### 2026-12-14, 설계 변경 (`#1194` 대안 A 소유자 승인, `#1193` Phase B 선행 계약 — B1/B3/B2)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§46` 신설 및 `§7.6`·`§28` 개정(`#1194#issuecomment-7689646955`, `#1193` Phase B): (a) **B1(`§46.1`, `projects.materials`)** 전용 `GET /api/projects/:id/materials`·`GET /api/projects/:id/materials/:materialId?forSend=` 신설(`mtime DESC` 정렬, `sha256`, `Cache-Control: no-store`, `allowed_project_ids`, `af-protocol` 비밀·내부·구성요소별 `symlink_metadata`+`O_NOFOLLOW`·루트 이탈 차단, `mobile:readonly` `forSend=true` `403`, `/api/files` 원격 차단 유지, 읽기 부작용 0건), (b) **B3(`§46.2`, `sessions.material_ref_guard`)** 5개 전송 경로(`POST /api/sessions/:id/messages` 포함)의 선택 필드 `materialRef`에 대해 세션·메시지·전송 전 서버 권위 5단계 재검증(권한 `403` → 존재 `410` → SHA-256·서버 권위 `live_kind` `409` → 수신자 `409` → 요청 정합성 `409 material_request_mismatch`, 거절 시 세션 0건·전송 0건·초안/첨부 보존, 시안 정규식 복제 금지), (c) **B2(`§46.3`, `bots.result_checklists`)** 1:1 봇 비승인 결과 카드 체크리스트 전용 `GET/PATCH /api/bots/:id/result-checklists/:blockId` 및 SQLite `bot_result_checklist_items` 경계 신설(`isRunDoneTruth: false`, `createsApproval: false`, `genui/submit`·`run.done` 완전 분리, `blockId`/`itemId`·100건 상한 `400`, `conversationId`·승인 블록 충돌 `409`, `mobile:readonly`·비소유자 `403`) | 비-GitHub 프로젝트 최근 자료 조회 시 기존 `/api/projects/:id/files`·`/api/files`의 비밀·심볼릭링크·권한 우회를 차단하고, 클라이언트 정규식 우회·구버전 오전송·가짜 승인 생성·`run.done` 진실 오염을 서버 권위 계약으로 선제 방지하기 위함(`project_materials_model` 모델 19a·19b·19c 대안 A 반례 0, 기준선 3+단일 결함 변이 19 전수 검출, `abort_model`·`gates_model` 무변경) | `design/model`(`project_materials_model.rs`, `coverage.tsv`), `af-protocol`(`capabilities.rs`, `policy.rs`), `af-desk-db`(`bot_result_checklist_items`), `af-desk-server`(`features/read_api/projects.rs`, `auth.rs`, `capability/`, `routes_batch3/{sessions_inbox_orch,bots_platform,bot_genui_skills}.rs`), `app/packages/contracts`, Web(`#1195`), GPUI(`#1197`), iOS(`#1198`), Android(`#1199`), 서버 충돌 주의(`#1098`, `#1131`, `#1138`, `#1147`, `#1150`, `#1153`) |

### 2026-12-13, 설계 변경 (3차 미수렴 21건 재설계 공용 계약 7개 경계 및 확정 위험 결정 — `#920`·`#969`·`#970`·`#972` · `#801` · `#988`·`#986`·`#987` · `#850` · `#837` · `#807` · `#855`, `#1050` 후속)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§39` 신설 (`#920`·`#969`·`#970`·`#972`, 구 PR `#944`·`#974`·`#975`·`#976` 재설계): `POST /api/bots/rooms/:roomId/messages` 및 별칭 `POST /api/rooms/:roomId/messages`에 대해 그룹 큐 예약·실행 접수·결과 불명(`unknown`) 영속 분리, `requestId` 고정·대조, **`unknown` 시 상태 재확인만 허용·미실행 확정 뒤에만 동일 `requestId` 재시도(자동 재시도 금지)·`unknown`/`reserved` 중 동일 `requestId` `POST` 재도착 시 `409`+현재 상태 반환 fail-closed·본문/대상 불일치 `409 room_message_id_conflict`**, Web/GPUI/iOS 요청 격리, 실행 직전 구성원·권한 재검증 및 `room_target_unavailable` 보류를 고정했다 | DB 트랜잭션만으로 외부 호출 결과를 보장할 수 없고 제외된 수신자 전달·중복 실행·응답 유실 재전송 오류를 차단하기 위함(확정 위험 결정 2번, 정형 모델 무변경) | `af-desk-db`, `af-desk-server`, Web(`#969`), GPUI(`#970`), iOS(`#972`) |
| 2 | `§40` 신설 (`#801`, 구 PR `#903` 재설계): 조회·수정·실시간 응답·클라이언트 스키마의 와이어 정본 세션 역할 4종(`orchestrator` \| `pm` \| `agent` \| `worker`) 단일 정책, 레거시 런타임 별칭 승격 금지, `§34.1` 검색 필터 경계 유지, 스냅샷 비파괴 격리 및 미지·구형 역할 단건 조회·수정·생성 시 `400 invalid_session_role` 거부를 고정했다 | 자동화 `worker` 생성이나 구형 역할 행 존재 시 정상 세션의 WebSocket 연결 끊김과 본문 소실을 방지하고 미지 역할 경계를 명확히 하기 위함(정형 모델 무변경) | `af-desk-server`, `app/packages/contracts`, `app/apps/web` |
| 3 | `§41` 신설 (`#988`·`#986`·`#987`, 구 PR `#989`→`#990`·`#991` 재설계): `GET /api/sessions/:id/snapshot` 단일 DB 함수 기반 `focused` 분리·동률 `before` 커서, 순환 관계 SCC 묶기(선형 `O(V+E)` 방문 수 목표), **SCC 다중 출구 기존 부모·후보 우선순위 보존 불변식**, 클라이언트 인증·검색 세대 분리를 고정했다 | 무부모 상호 순환의 O(N²) 폭증을 해소하면서 복수 루트·복수 출구 귀속 정확성과 지연 401 격리를 동시에 보장하기 위함(정형 모델 무변경) | `af-desk-db`, `af-desk-server`, Web(`#986`), GPUI(`#987`) |
| 4 | `§42` 신설 (`#850`·`#1044`·`#1047`, 구 PR `#992` 재설계): 기기 앱 버전·원격 Desk 서버 버전·원격 서버 CLI 3종 상태의 3계층 분리(§38 정합), 마지막 성공 캐시와 최신 관측 분리 및 **`installed=false`의 과거 `READY` 우선**, `403`/`409`/`503`·`501` `capability_unavailable`(§28 `code` 기준)/미확인 구분을 고정했다 | 설정 조회 실패 시 과거 `READY` 캐시가 최신 미설치(`installed=false`) 상태를 덮어쓰는 결함과 CLI/앱 버전 경계 혼동을 차단하기 위함(정형 모델 무변경) | `mobile/android`(`#850`, `#1047` 경계 분리), `af-desk-server` |
| 5 | `§43` 신설 (`#837`, 구 PR `#1027` 재설계): 회고·문제 보고 사건 ID 집계 및 정밀 시각(`last_seen_at`) 보존, 불완전 구기록 하한+`exact=false` 표기, **검증된 원장 복구 후 기존 승인 초기화 및 미상 작성자 `403` 차단**을 고정했다 | 레거시 롤백 이중 집계·시각 유실·미검증 출처 승인 승계를 막기 위함(확정 위험 결정 3번, 정형 모델 무변경) | `af-desk-db`, `af-desk-server` |
| 6 | `§44` 신설 (`#807`, 구 PR `#980` 재설계): 봇 대시보드 `page_blocks_v1`/`html_subset` 원본·컴파일 구분 및 `410` 철회, 서버·클라이언트 공통 만료 기준 `max(wall_elapsed, mono_elapsed)` 및 서버 재시작 영속 `expiresAt` 폴백, **활성·표시 중 만료 데이터가 있을 때만 로컬 최대 15초 재평가·네트워크 폴링 금지·복귀/재표시 즉시 확인·유휴 타이머 해제**를 고정했다 | 절전·시계 변화·재시작으로 인한 만료 지연과 불필요한 백그라운드 네트워크 폴링·타이머 누수를 동시에 막기 위함(확정 위험 결정 1번, 정형 모델 무변경) | `af-desk-server`, `app/apps/web` |
| 7 | `§45` 신설 (`#855`, `#1031` 대체, `#1031#issuecomment-7665462015`·`#855#issuecomment-7665570092`): 기존 계약 상태 유지(승인 없는 새 원장·응답 형식 금지), 과거·현재 각각 인증 → 비교 조건 선검증 → `SameBuildOnly`(`server_bin_sha256` 불일치 `HarnessError=2`) vs `AllowCrossBuildFixVerification`(다른 서버 바이너리 동일 조건 반복 확인 일관성 시만 `FixedPass=0`), `v1` 읽기 전용/승격 거부(`HarnessError=2`), 확정 종료 코드(`0/1/2/3/4/5/6`), 파일 `rename` 단독 외부 부작용 안전성 주장 금지(실제 저장 경계 `requestId`·행 1건 대조), 기록 순서·플랫폼 증거 일관성·DOM 본문 가림을 고정했다 | 동일 서버 바이너리에서 메타/러너 변경만으로 `FixedPass`를 오판하고 서명 키 부재 시 자기 신고를 fail-open 수용하던 R3 결함을 구조적으로 제거하기 위함(정형 모델 무변경) | `af-journey-runner`(`state_model.rs`), `af-desk-server` 여정 시험, `#855` |

### 2026-12-13, 설계 변경 (#797#issuecomment-7665281267 소유자 일괄 승인 — #815 · #997 · #1007 · #1015 · #1026 · #1044)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§33` 신설 (`#815` 선택지 B): `GET /api/snapshot`의 `providers[].capabilities`와 `runner.providers[].capabilities`에 선택 필드 `liveTodoStream`·`liveSubagentStream`(`claude`·`codex`: `true`, `agy`: `false`, 기존 `subagents` 의미 불변)을 추가해 미지원·실제 0건·구버전 미확인을 구분했다 | 외부 클라이언트가 `agy`(미지원)와 `claude`/`codex`(지원·0건 발행) 및 구버전 서버를 단일 공개 계약으로 구분하기 위함(정형 모델 무변경) | `af-desk-server`(`providers/mod.rs`, `model_discovery.rs`), `app/packages/contracts`, `desk-protocol`, `#1005` |
| 2 | `§28`·`§7.6` 개정 및 `§34` 신설 (`#997` CR0 §4.2 권장안 A): `GET /api/search/transcripts` `speaker=owner` + 권한 선행 검사, `GET /api/sessions/:sessionId/items/:itemId/source` 단건 원문·판 조회, 이번만 인용(`quoteRefs`, 비승격·`untrusted_reference_data`·자동 자르기 금지 `422`)과 지속 승인 기억(`POST /api/recall/memories`) 분리, `clientMessageId` 내용 불일치 `409 idempotency_key_conflict`, 개인→공유 방 승격 차단(`403 cross_scope_recall_forbidden`), 원문 없는 감사 로그, `sessions.conversation_quote`(CR1)·`sessions.approved_recall`(CR2) 분리 등록(`#816`·`#817` 해소 전 CR2 비활성 유지)을 고정했다 | 이전 발화 원문 검증·사용자 승인·철회·재검증을 보장하면서 CR1을 안전하게 분리 출시하고 `#816`/`#817` 미해소 기간 동안 CR2를 잠그기 위함(정형 모델 무변경) | `af-protocol`, `af-desk-db`, `af-desk-server`, 4클라이언트, `#998`, `#999` |
| 3 | `§28` 개정 및 `§35` 신설 (`#1007` SC0·SC1): `GET /api/projects/:id/starter-issues?limit=3` 최소 조회 계약(본문·댓글·발화·`gh` 호출 0건, 신선도 `900s`, Rust 단일 사유·정렬, `sessions.starter_issues` 표지), 1차 명시 연결 세션 기준 + 작업 항목 링크는 같은 저장소·권한·명시 연계 입증 시만 포함, 전송 직전 재검증 및 초안/첨부 보존 규칙을 고정했다 | 빈 대화 화면의 이슈 추천에서 본문 유출·유령 캐시·타 저장소 혼동·초안 덮어쓰기·무단 전송을 차단하기 위함(정형 모델 무변경) | `af-protocol`, `af-desk-db`, `af-desk-server`, Web·GPUI·Android·iOS, `#1008`–`#1013` |
| 4 | `§7.6`·`§28` 개정, `§36` 신설 및 `ADR-0023` 부분 개정 (`#1015` LS0): 언어별 파서·바이너리 내장 금지(`ADR-0014 §1.2`)와 `af` 불간섭(§7.5)을 유지한 채, 언어 중립 외부 LSP 수퍼바이저 + 삭제 가능 Class B 읽기 전용 브리지(`afdesk_lsp`, `lsp.manager`·`lsp.bridge`, `AFDESK_B_OFF=1`/`AFDESK_LSP_OFF=1`), 기설치 우선·무인 자동 설치 금지·소유자 명시 승인+SHA-256 검증 설치, 유휴·RSS·동시 상한 실측, 1차 `AfWorker` 미첨부(연결 전 `swarm_board_model` 선행 검토)를 고정했다 | Class A 세션 격리 하에서 3프로바이더 균일 LSP 위임이 성립하지 않는 문제를 삭제 가능한 단일 경계로 안전하게 풀기 위함(1차 `AfWorker` 비연결로 정형 모델 무변경; 2차 연결 시 `swarm_board_model` 선행 검토 필수) | `docs/adr/0023-*`, `af-protocol`, `af-desk-server`, `#1016`–`#1018` |
| 5 | `§26.8` 10항 보강 및 `§37` 신설 (`#1026` AX0 공식 문법 보정안): 공식 A2UI Express(`<a2ui>…</a2ui>`, `surface(...)` 강제 금지, `$/...`·`root = Card(...)`·위치 인자·`action=Event(...)`·중첩 목록·객체 검증) → `af-protocol` 신뢰 컴파일·단일 카탈로그(거부 6종 통일, 코어 v1 17종) → `v1.0` bundled `createSurface`(v0.9.1 3-메시지 강제 금지), 구 기록 읽기 전용 재생 호환(쓰기 0건), 호스트 발행 경로 검증과 독립 서버 DB 일회성 승인 상태 분리(`surfaceTrust` 단독 신뢰 금지)를 고정했다 | 기존·신규 A2UI 표면을 공식 Express 단일 컴파일 경로로 통일하되 구 기록 호환과 모델 출력 권한 우회 차단을 보장하기 위함(정형 모델 무변경) | `af-protocol`, `af-desk-server`, 4클라이언트, `skills/desk/`, `#1026` 하위 패키지 |
| 6 | `§7.6` 개정 및 `§38` 신설 (`#1044` UP0 `A/A/B/B`): `GET /api/updates` 기존 21개 키(TS `UpdateStatus` 19개 + 호환 별칭 `currentVersion`·`available` 2개) 유지(결정 1=A), 4플랫폼 공식 버전·배포 출처 구분 및 서버 로컬/테스트 피드 유지(결정 2=A), `mobile:readonly`의 명시적 `refresh` `403` 거부·캐시 읽기만 허용(결정 3=B), 피드 미설정·오류 시 `checkedAt` 보존·`error` 기록·`updateAvailable = false`(`available = false` 동기화)(결정 4=B)를 고정했다 | 4플랫폼 버전 혼용·읽기 전용 토큰의 디스크 쓰기 유발·미설정 피드의 거짓 최신/업데이트 표시를 차단하면서 기존 클라이언트 호환을 지키기 위함(정형 모델 무변경) | `af-desk-server`(`providers_secrets.rs`, `auth.rs`), Web(`#1045`), GPUI(`#1046`), Android(`#1047`), iOS(`#1048`) |

### 2026-12-13, 설계 변경 #955 (계정별 리뷰 정책)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §16.3.1에 `afdesk/9`의 정책과 한도·이용권·시도별 증거 규칙을 추가했다 | 구독 상태가 바뀌거나 대체 시도가 실패해도 앞선 승인을 다시 쓰지 않도록 한다 | K27, C24, #956–#963 |

### 2026-12-12, 설계 변경 (읽기 전용 `POST /api/af/cost` 화면 조작 추가 — §7.2 개정, 소유자 결정 D5③=A, #700 / #667 P8)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§7.2` 변환표에 읽기 전용 `POST /api/af/cost` 조작(본문 `{"project","run"}` → `af cost --run <run> --by task`, `kind: "read"`, 기한 10초, `human: false` 고정으로 `AF_HUMAN_SURFACE` 미부착, 투영기 강제 갱신 제외, 원문 그대로 전달, `af-calls.jsonl` 기록)을 추가하고 `M1.md` §4·C5와 동기화했다 | `#667 P8` 작업당 토큰 표시를 위해 닫힌 화면 조작 목록에 읽기 전용 `cost` 단발 호출 하나를 소유자 결정 D5③=A(`#700`, `IMPLEMENTER-GUIDE §8`)에 따라 추가한다. 원장·중단·정책 전이를 바꾸지 않아 정형 모델은 무변경 | `design/SPEC/CONTRACTS.md`, `design/SPEC/M1.md`, `design/DESIGN.md`, `af-desk-server`(`features/af_cli/cli.rs`, `server.rs`) |

### 2026-12-12, 그룹 룸 제안과 라우팅 통합 (#754)

| 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|
| §26.8에서 세 프로바이더의 카드 제안과 인계를 각각 `propose_next_actions`와 `room_route`로 통일했다. | 봇이 답변에 인용한 XML과 실제 도구 호출을 구분한다. | `af-desk-server` |

### 2026-12-11, 설계 변경 (프로바이더 CLI 새 판 알림과 사람이 시작하는 갱신 — §32 신설, 소유자 결정 D5①=A(#684)·D6·D7=(b), §23 보존, #667 P6)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§32`를 신설했다. Desk는 설치된 `claude`·`codex`·`agy`의 새 판을 알리고, 사람이 누를 때만(`POST /api/providers/:id/update`) 그 CLI의 `update` 하위 명령을 부른다. 순수 함수 하나(닫힌 결과 `skip_not_requested`·`skip_boot_hold`·`skip_estop_active`·`skip_provider_disabled`·`skip_not_installed`·`defer_update_in_progress`·`defer_af_run_active`·`defer_provider_turn_running`·`run`)와 프로바이더 데이터 표(`update_argv` 세 CLI 모두 `["update"]`, 세션 안 자동 갱신 끄는 환경 변수 agy `AGY_CLI_DISABLE_AUTO_UPDATE=true`·claude 비움·codex 해당 없음, 새 판 확인 출처 세 칸 모두 `[미확인]` 비움)로 정한다. 호스트 보류 중(409 `host_boot_hold`)·전체 정지 중(403 `estop_active`)·그 프로바이더가 꺼진 동안(409 `provider_disabled`) 갱신하지 않는다(§30 `P1`·`P3`). 설치 안 된 CLI는 설치하지 않고, 끝나지 않은 `af` run이나 그 프로바이더의 실행 중 턴이 있으면 409 `provider_update_deferred`(`deferReason`, §28의 `reason`과 겹치지 않음)로 거절하며 스스로 다시 실행하지 않는다. 갱신이 도는 동안 §30.1 실행 지점(코딩 run 시작 제외)의 그 프로바이더 새 시작은 §30.2 판정 뒤 409 `provider_update_in_progress`로 거절한다(정책이 아닌 동시 실행 가드, 비동기는 실패 종결). 갱신은 자기 프로세스 그룹(`process_group(0)`)으로 띄워 600초 초과·전체 정지·서버 종료 때 그룹 전체를 끝내고, 진행 중 표지(`activeUpdate`)를 완료 기록(`lastUpdate`)과 분리해 재기동 때 `activeUpdate`만 비-null `finishedAt`·`failed`·`exitCode: null`·`server_restarted`로 닫는다. 전후 `--version`을 기록하고 갱신 실패는 세션·작업 실패가 아니다. 판이 바뀌면 `af` 재설치 안내와 기존 `POST /api/af/install` 버튼을 보이고 `af install`을 자동으로 부르지 않는다(D7=(b)). 안내는 정규화된 등록 저장소 목록(`afReinstallRoots`)과 완료 집합(`completedReinstallRoots`)으로 두고 `--root` 저장소 하나의 설치 성공만 차집합한다. 기능 표지 `providers.cli_update` | 소유자 결정 D5①=A(#684, #725, #713 판 `D5 #684=A(알림만)`)가 #667 본문 P6의 "자동 업데이트, 기본 켬, 끄는 설정 하나"와 #684 선택지 (1)을 대체했다. 그래서 `§23`의 "갱신은 사람이 시작한다. 자동으로 내려받아 바꾸지 않는다"(`CONTRACTS.md:1271`)를 바꾸지 않고 프로바이더 CLI에도 같게 적용한다. 끝나지 않은 run 중 미룸의 근거는 코어 digest 거절(chonamdoo/agentflow-core `5942482` `agentflow-core@5942482:crates/af-cli/src/managed.rs:1087-1095`)이다. Desk 쪽 사람이 시작하는 동작과 표시라 원장·중단·게이트·`effective_policy`·공장 루프 밖이므로 `design/model` 무변경(`abort_model`·`gates_model`·`policy_model` 반례 0) | `af-desk-server`(`providers/mod.rs` 데이터 표, 새 갱신 모듈, `boot_hold.rs`, `agy_acp.rs` `AGY_ACP_ENV_DEFAULTS` 이동, `session_runner.rs` 갱신 중 턴 거절, `auth.rs` 모바일 범위, `capability`), `app/packages/contracts`, `app/apps/web`, `experiments/desk-gpui` |

### 2026-12-11, 설계 변경 (소유자의 프로바이더 켜기·계정 `defaultModel` 변경 시 허용 목록 자동 편입, 소유자 결정 `#725` D1=A, `#668` `m-c` / `#730`)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§30.4`("허용 목록")을 개정해 소유자가 꺼져 있던 프로바이더를 켤 때(`PATCH /api/providers/:id` `enabled: true`, `PATCH /api/settings`의 `providers.disabled` 제거·단 같은 요청에 `providers.allowlist` 명시 시 제외) 그 프로바이더의 기본 조합을, 켜져 있는 프로바이더 계정의 `PATCH /api/provider-accounts/:id` `defaultModel` 변경 시 변경된 모델의 `(default ∪ 해당 계정)` 조합을 허용 목록에 자동 추가하도록 확정했다. 계정 추가·수정 시 꺼진 프로바이더는 편입하지 않고 켜진 프로바이더의 계정 `defaultModel`은 `default` 계정 조합도 함께 편입한다. 비소유자(`mobile:standard` 등) 행위는 허용 목록을 자동 편입하지 않는다 | 시드 시점에 꺼져 있던 프로바이더를 나중에 켜거나 소유자가 계정 `defaultModel`을 바꾼 뒤에도 영구 `409 model_not_allowed`에 갇히던 문제(`#668` `m-c`)를 닫으면서, 비소유자의 프로바이더 켜기·계정 수정을 통한 허용 목록 우회 확장을 막기 위함(소유자 결정 `#725` D1=A, `#730`). `policy_model`에 `allowlist_auto_enroll`과 변이 3종(`non_owner_auto_enrolls`, `enable_skips_allowlist_sync`, `patch_default_model_skips_allowlist_sync`)을 추가해 검증(`입력 75,497,566`, 반례 0, 변이 27/27) | `design/model/src/bin/policy_model.rs`, `design/model/coverage.tsv`, `af-desk-db`(`write.rs`), `af-desk-server`(`routes_batch2/providers_secrets.rs`, `routes_batch2/projects_settings.rs`, `tests/policy_provider_model_enforce_e2e.rs`) |

### 2026-12-11, 설계 변경 (프로바이더 깨진 설치·남은 shim 진단과 안내 — §31 신설, Unix 끊긴 링크·실행 비트 없음, Windows `.cmd`·`.ps1` shim 대상 없음, #727 Step 1)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§31`을 신설했다. `GET /api/setup/status`의 `claude`·`codex`·`agy` 점검이 실행 가능 사본 없이 깨진 사본만 있으면 `installed: false`, `state: "error"`, `broken[]`(`path`, 닫힌 집합 `code`, 고정 `reason`, `target`)과 재설치 `fix`를 싣고 CLI를 실행하지 않는다. 판정 규칙(Unix `dangling_link`(`NotFound`·`ELOOP`만)·`not_executable`, Windows 진단 전용 `.cmd`·`.ps1`과 확장자 없는 sh shim의 `shim_target_missing`, 모르는 형식은 깨졌다고 보고하지 않음)과 탐색 순서·중복 기준, shim 토큰 규칙, 고정 문구, 경고 규칙, 클라이언트의 모르는 `code` 허용을 정했다. 점검과 실행 경로가 같은 판정 함수를 쓰고 실행 사본 선택은 지금과 같다(Windows 대상 없는 sh shim만 고르지 않음). 깨진 사본이 없으면 응답 바이트는 그대로다 | 지금 probe는 끊긴 링크와 남은 shim을 `미설치`로만 보고하고(`providers/claude.rs:1396`, `setup_status.rs` `find_executable`·`is_executable_file`), 계약에 shim 진단 규정이 없었다. 원형 `79690cef4`의 `setup-broken.spec.ts`와 웹·Mac 클라이언트의 `BrokenExecutable`은 이 기능을 이미 기대한다(#727, #725 D4). 읽기 전용 표시라 원장·중단·게이트·`effective_policy`·공장 루프 밖이므로 `design/model` 무변경(`abort_model`·`gates_model`·`policy_model` 반례 0) | `af-desk-server`(`setup_status.rs`, `providers/claude.rs`, `providers/codex.rs`, `providers/agy.rs`, `find_executable` 호출처 `routes_batch2/{providers_secrets,smalls,smalls_history}.rs`·`features/read_api/system_fs.rs`, 실행 해석기 `providers/drivers.rs`), `app/packages/contracts`(`provider.ts`), `app/apps/web`(`components/setup/checklist.tsx`, `e2e`), `experiments/desk-gpui`(`desk-protocol/src/setup.rs`, `desk-gpui/src/setup_view.rs`) |

### 2026-12-11, 설계 변경 (Rust 호스트 `af` 투영(`<home>/projection.db`) 작성기 복구 — §20.1 `cards.exec_args_json`·기동/감시/폴링/복구 경계 및 §27.1 투영 위치 명시, 소유자 결정 A안, #685)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§20.1`의 `cards` 표 DDL에 `exec_args_json TEXT` 열(10열)을 정합 반영하고, `meta` 표 키(`board_schema`, `state_root`, `global_json`, `self_json`, `project_order_json`, `project_board:<id>`), `HostMode::Normal` 기동·`--watch --events`(`cli.rs` 단일 호출기 `spawn_af_streaming` 기한 예외, `§10` 커서·회전 규칙)·10초 폴링·변경 뒤 갱신, 평시 `DELETE` 저널 모드 및 재생성 시 임시 파일 단일 트랜잭션(`SAVEPOINT`)·구 사이드카(`-wal`/`-shm`/`-journal`) 정리 후 원자적 `rename` 교체, `af-calls.jsonl` O(1) 단조 `seq` 캐시 및 10 MiB 회전(`§7.1`), 기동 `publish_credential` 검사 선행 fail-closed·동기 스냅숏 실패/불완전 거절 경계를 명시했다 | TS 서버 은퇴(`1c2b7368e`)로 사라진 `projection.db` 작성기를 Rust 호스트에 복구하면서 기존 TS 시절 파일 호환(10열 `cards`), 구 WAL/journal 사이드카 재적용·`-shm` 공유 없는 원자적 교체, `publish_credential` fail-closed 계약, `af` 미설치(`tools_lock_missing`) 시 무변경 경계를 계약에 고정하기 위함(#685, 소유자 결정 A안). 원장·중단·임대·정책 전이 규칙은 무변경(`abort_model`·`gates_model`·`qa_lease_model`·`policy_model`·`delegation_model`·`swarm_board_model` 반례 0, `coverage.tsv` 동기화 및 `check_model_drift --strict` 통과) | `af-desk-db`(`projection.rs`, `projection_writer.rs`), `af-desk-server`(`features/af_cli/cli.rs`, `features/af_cli/projector.rs`, `publish_credential.rs`, `server.rs`, `tests/af_projection_recovery_e2e.rs`) |
| 2 | `§27.1`의 "서버가 가진 `af` 투영"을 `<home>/projection.db`(§20.1)의 `meta['project_board:<id>'].prs[].sha`로 명시하고, `docs/qa/desk-feature-map.md` `X06b`를 운영 투영 작성기 기반 집행으로 전환했다(미추적 `projectId`의 본문 `commitSha` 호환 경로는 유지) | PR8-QA(#681)에서 기록한 `§27.1`·`§27.2` 투영 커밋 SHA 운영 공백(추적 프로젝트 부분 해소)과 웹 QA 요청 400(ADR-0035 §9.1)을 `qa-not-import-af-invoker` 규칙을 지키면서 닫기 위함(#685, 소유자 결정 A안) | `design/SPEC/CONTRACTS.md`, `design/DESIGN.md`, `docs/qa/desk-feature-map.md`, `af-desk-server`(`tests/af_projection_recovery_e2e.rs`) |

### 2026-12-11, 설계 변경 (`af start` 모델 선택 — claude 연결·codex 숨김 유지, 공장 시작 보류 사유 표시, ADR-0035 §5.3, 소유자 결정 E·D, #708)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§30.7`("`af start` 모델 선택")을 신설했다. 서버가 조회 목록의 모델을 `--model worker=<provider>:<이름>`과 `--managed`로 바꾸고(`resolvedId` 우선), 코어 고정 판과 같은 형식 검사를 서버 한 곳에서 하며, 어긋나면 `400 invalid_request`로 거부한다. codex 모델 지정이나 관리 모드(`managed == true`) 요청은 `409 managed_cost_unobserved`로 거부한다. `provider`는 정식 id로 정규화한다. 클라이언트 손 목록을 없애고 관리 모드를 화면에 보인다 | 코어는 `--managed`의 `<provider>:<이름>`을 형식만 보고 받지만, 화면은 `worker=<이름>`으로 보내 손 목록에 든 모델만 고를 수 있었다. codex 관리 모드 워커는 비용이 항상 `null`이라 예산 있는 공장을 멈추게 한다(#708 결정 E). 형식 변환과 codex 거부는 `effective_policy` 밖의 `af start` 입력 범위 검사라 `policy_model` 무변경 | `af-desk-server`(`features/af_cli/cli.rs`), `app/apps/web`(`components/af/af-start-dialog.tsx`), `experiments/desk-gpui`(`af_start_modal.rs`, `desk-protocol`) |
| 2 | `§7.7`에 "시작 보류 사유(`startThrottle`)"를 더했다. `GET /api/projects/:id/factory`에 `null` 또는 `{"reason": "cost_unknown" \| "cost_read_failed", "detail"}`을 싣고, 웹·Mac 공장 화면이 이를 보인다 | 비용 미확인으로 새 시작을 멈춘 이유가 `lastError`에만 남고 화면에 나오지 않았다(#708 결정 D). 이미 있는 보류를 읽기 전용으로 보일 뿐이라 `factory_loop_model` 무변경 | `af-desk-server`(`factory/loop_task.rs`, `factory/mod.rs`), `app/packages/contracts`(`factory-api.ts`), `app/apps/web`, `experiments/desk-gpui` |
| 3 | `§28`에서 `af.unverified_start_models`의 뜻을 "codex 관리 모드 모델 선택 숨김"으로 좁히고, `available`이 되는 조건을 적었다 | claude는 연결되므로 이 표지로 가릴 것이 codex 관리 모드만 남는다(#708 결정 E). 표지 id는 세 클라이언트가 이미 쓰므로 바꾸지 않는다 | `af-protocol`, `app/apps/web`, `experiments/desk-gpui`, `docs/qa/desk-feature-map.md` |

### 2026-12-11, 설계 변경 (설정 파일 읽기 API 보호 경로 — `.git` 읽기 차단·산출물 `..` 유지·로그인 디렉터리 프로젝트 읽기·모바일 `/api/agent-config` 차단, 소유자 결정 R1–R4, #677)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§30.6`("보호 경로")을 개정해 설정 파일 읽기 경로(`GET /api/files`, `GET /api/agent-config/file`)가 `..`·심볼릭 링크를 해소한 경로에서 `.git/**` 읽기를 `403 forbidden_file`로 거부하도록 확정했다(R1). 산출물 경로 `..`은 `400 invalid_path`를 유지하고(R2), 로그인 디렉터리 안 프로젝트의 일반 설정 파일 읽기는 자격 증명 파일만 거부하는 현행 규칙을 유지했다(R3). | `.git/config` 원격 URL 자격 증명 노출을 닫으면서(`GET /api/files` 호출처 0건, `agent-config` 편집기 비대상) 기존 산출물 오류 코드와 정상 프로젝트 설정 편집을 보존하기 위함(#677, 소유자 결정 R1–R3). `policy_model`에 `config_read_allowed`·변이 2종(`read_git_open`, `mobile_agent_config_open`)을 추가해 검증(`입력 75,497,546`, 반례 0, 변이 24/24, `abort_model`·`gates_model` 반례 0) | `design/model/src/bin/policy_model.rs`, `design/model/coverage.tsv`, `af-desk-server`(`features/read_api/system_fs.rs`, `routes_batch2/network_mobile_config.rs`) |
| 2 | `§30.6`에 원격 범위 규칙을 확정해 모바일 범위(`is_cds_denied_path`)에서 `/api/agent-config` 전체를 차단하고, SSH 연결(`is_ssh_attach_denied_path`)은 GPUI 원격 `AgentConfigPane` 사용을 위해 허용을 유지했다(R4). | `mobile/`에서 `/api/agent-config` 호출은 0건이나 `mobile:standard`가 `/api/files`·`/api/mcp-marketplace` 쓰기 차단을 우회할 수 있던 구멍을 닫으면서 GPUI 원격 설정 편집을 보존하기 위함(#677, 소유자 결정 R4) | `af-desk-server`(`auth.rs`, 관련 시험) |

### 2026-12-10, 설계 변경 (`codex` 대화형 `supervised` 세션 실효 권한 — 읽기 전용·승인 없음·변경형 외부 MCP 제외 및 출처 불명 턴 재개 명시, 소유자 결정 안 (1), #676 / #673 항목 11)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§30.5`("무인 실행 도구 및 승인 질문", "외부 MCP (`P6`)")와 `§26.7`(Supervised 실시간 승인)을 개정해 `codex`에는 `claude`·`agy`와 같은 실시간 승인 질문 경로가 없음을 명시하고, `codex` 대화형 `supervised` 세션에 신규 `--sandbox read-only`·재개 `-c sandbox_mode="read-only"`, `-c approval_policy="never"`, 변경형 외부 MCP 제외(읽기 전용 외부 MCP `read_only` 유지)를 강제했다(`claude`·`agy` 무변경) | `codex` 단발 `codex exec --json` 경로에 실시간 승인 관문이 없어 대화형 `supervised` 세션이 사용자 로컬 Codex 설정에 맡겨지고 변경형 외부 MCP가 승인 없이 붙던 계약 공백(`P2`·`P6` 실행 불일치)을 닫기 위함(#676, 소유자 결정 안 (1)). 프로바이더별 CLI 실행 인자 매핑은 추상 정책 판정 함수(`effective_policy`) 밖의 드라이버 경계이므로 `policy_model.rs` 무변경(`abort_model`·`gates_model`·`policy_model` 입력 75,497,522 반례 0, 변이 22/22) | `af-desk-server`(`providers/codex.rs`, `providers/mod.rs`, `mcp_marketplace_runtime.rs`, `session_runner.rs` 시험, `tests/policy_autonomy_enforce_e2e.rs`, `tests/provider_conformance.rs`, `tests/session_chat_runner.rs`) |
| 2 | `§30.5`("승격 출처")에 출처를 모르는 턴 재개(업그레이드 전 중단 세션 재개·기록이 없는 큐 턴 등)는 가장 좁은 값(`Absent`·무인)으로 fail-closed 판정함을 명시했다 | PR7(#671) 구현의 fail-closed 턴 재개 동작(업그레이드 전 중단 세션 재개 시 1회 가시 변화)을 계약 문장에 일치시키기 위함(#673 항목 11 흡수) | `design/SPEC/CONTRACTS.md` |

### 2026-12-10, 설계 변경 (ADR-0035 §5 웹 숨김 능력 표지 11종 신설 및 루틴 새 항목 기본 누락 정책 `skip` 전환, ADR-0035 PR9, 소유자 결정 1–4, #687)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§28`에 ADR-0035 §5 미연결 UI 숨김용 알림 전용 능력 표지 11종(`bots.workflow_handoff_steps`, `bots.workflow_triggers_skills`, `bots.routine_run_once_on_wake`, `automations.extended_guards`, `af.stage_models`, `af.parallel_review`, `af.effort_max`, `af.unverified_start_models`, `sessions.pr_feedback`, `settings.utility_model`, `channels.webhook_bot_wake`)을 기본 `Unavailable(Disabled)`(`disabled`, ADR-0027 `NotBuilt == 0` 래칫/`no-capability-not-built` 준수)·`routes: []`로 추가했다 | 코드·저장 값·DB 열·설정 키를 삭제하지 않고(ADR-0035 결정 3) 서버 정본 `capabilities`로 웹(PR9)·Mac(PR10)·모바일(PR11)의 미연결 화면 진입점을 동일 표지 이름으로 fail-closed 숨기기 위함(#687, 소유자 결정 2; `NotBuilt == 0` 래칫에 따라 서버 상태는 `Disabled`로 등록) | `af-protocol`, `af-desk-server`, `app/packages/contracts`, `app/apps/web`, `docs/qa/desk-feature-map.md` |
| 2 | `bots.routine_run_once_on_wake` 표지가 꺼진 상태에서 웹 새 루틴 편집기의 기본 누락 실행 정책을 `"run_once_on_wake"`에서 `"skip"`으로 바꾸고 해당 선택지를 숨겼다(기존 저장 루틴의 `"run_once_on_wake"` 값은 보존하며 편집 시 유지) | 미구현 `"run_once_on_wake"` 선택지를 숨기면서 새 루틴이 숨긴 값을 기본 전송하지 않도록 하고 기존 저장 데이터는 깨지 않기 위함(#687, 소유자 결정 3) | `app/apps/web` (`components/bots/routine-editor.tsx`) |

### 2026-12-10, 설계 변경 및 알려진 공백 기록 (모바일 QA 승인자 라벨·종류 분리 및 투영 커밋 SHA 운영 공백, ADR-0035 PR8-QA, 소유자 결정 K1·K2·K3, #681)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§27.2` QA 승인자 기록 형식을 확정했다(K1): `approvedBy`는 요청 본문을 무시하고 인증 세션에서 유도한 사람이 읽는 라벨(로컬 데스크톱 소유자 `"local-human"`, 모바일 등록 기기 이름 `GET /api/mobile/devices`, SSH attach 라벨; 내부 세션 UUID 기록·응답·이벤트 노출 금지)을 저장하고, 판정용 행위자 종류(`desktop_owner` \| `mobile_standard` \| `ssh_attach`)는 추가 전용 마이그레이션 열 `qa_requests.approved_by_kind`(`approvedByKind`)에 분리 저장한다. 세션·토큰 재검증 실패 시 일반 문자열 대체 없이 `401`/`403`으로 닫는다 | iOS 등 기존 클라이언트 화면을 고치지 않고도 사람이 읽는 승인자 라벨을 표시하고, 내부 세션 UUID 노출과 클라이언트 본문 `approvedBy` 위조·재검증 누락 우회를 차단하기 위함(#681, 소유자 결정 K1). `qa_lease_model`·`policy_model` 무변경 반례 0 | `af-desk-db`(`migrations/20261210150000_qa_request_approved_by_kind`, `write.rs`), `af-desk-server`(`auth.rs`, `ssh_attach.rs`, `routes_batch2/mod.rs`, `routes_batch2/automations_github_qa.rs`, `host_adopt.rs`), `r10` 여정 |
| 2 | **[알려진 공백, K3 — 2026-12-11 `#685`로 부분 해소]** `§27.1`·`§27.2` 투영 커밋 SHA 조회 구현은 서버 `projection.db`에 추적 프로젝트가 있으면 `afRun` 생략 `400 invalid_request`, 투영 `prs[]`에 없는 run(알 수 없는 run 포함) `409 pr_required`, 투영 SHA와 다른 본문 `commitSha` `409 commit_sha_mismatch`, 불완전(`table < 3`)·손상 투영 DB/JSON `500`으로 닫는다. `#681` 당시에는 Rust 호스트에 `projection.db` 작성기가 없어 모든 운영 QA 요청이 본문 `commitSha` 호환 경로로 통과했으나, `2026-12-11` `#685`에서 Rust 호스트 작성기를 복구해 추적 프로젝트의 운영 집행과 웹 QA 400은 해소됐다. 단, `projection.db`에 추적되지 않는 `projectId`의 본문 `commitSha` 호환 경로는 유지한다(`docs/qa/desk-feature-map.md` `X06b`) | `§27.1`·`§27.2` 본문 규정을 완화하지 않고 현재 Rust 호스트의 `projection.db` 작성기 부재 및 미추적 프로젝트 호환 경로 공백을 정직하게 기록하고 후속 이슈(`chonamdoo/agentflow-desk#685`)로 추적하기 위함(#681, 소유자 결정 K2·K3; 2026-12-11 `#685` 부분 해소 반영) | `af-desk-db`(`projection.rs`, `write.rs`), `af-desk-server`(`routes_batch2/automations_github_qa.rs`, `qa_lease_evidence_session_approver_e2e.rs`), `docs/qa/desk-feature-map.md`(X06·X06b 분리, K2·K3) |

### 2026-12-10, 설계 변경 (보호 경로 쓰기 API `PUT /api/files` 확장·지정 설정 파일 허용 예외 단일화·읽기 경로 유지, ADR-0035 PR8, 소유자 결정 G1·G2·G3, #649 / #675)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§30.6` "보호 경로"의 설정 파일 쓰기 API 범위에 `PUT /api/files`를 추가해 `PUT /api/agent-config/file`과 같은 정책 모듈 단일 함수로 보호 경로를 `forbidden_file`(403) 거부하고 파일·백업을 만들거나 바꾸지 않게 했다(G1) | `PUT /api/files`가 정책 모듈 판정을 거치지 않아 프로젝트 루트에서 `.git/config`, `.git/hooks/*`, `.agent-flow/*`, 심볼릭 링크로 `.git`을 가리키는 경로 덮어쓰기를 허용하던 우회를 닫기 위함(#649 / #675, 소유자 결정 G1). `policy_model` 무변경 반례 0(입력 75,497,522, 변이 22/22) | `af-protocol`, `af-desk-server`(`routes_batch2/projects_settings.rs`, `policy_shadow.rs`), `r09` 여정 |
| 2 | `§30.6`에 `agent-config` 지정 루트의 지정 설정 파일(`agentflow` 루트의 `.agent-flow/INSTRUCTIONS.md` 등, `home`·`claude`·`codex`·`auto_memory` 루트의 기존 편집 대상) 쓰기 허용을 명시하고, 이 허용 예외 목록과 판정을 정책 모듈(`af-protocol`) 한 곳으로 단일화했다(호출 쪽 `exempt_login_dir` 예외 매개변수 제거; `.git`·`.ssh`·`.aws`·자격 증명 파일은 계속 금지)(G2) | 기존 설정 파일 편집 기능과 `tests/agent_config_unified_api.rs`를 유지하면서 호출 쪽마다 예외를 흩어 놓아 정책 우회가 생기는 구조를 없애기 위함(#649 / #675, 소유자 결정 G2) | `af-protocol`, `af-desk-server`(`policy_shadow.rs`, `routes_batch2/network_mobile_config.rs`, `routes_batch2/projects_settings.rs`) |
| 3 | `§30.6`에 읽기 경로(`GET /api/files`, `GET /api/agent-config/file`, `GET /api/artifacts`)가 쓰기 보호 경로 정책의 범위 밖이며 기존 `main` 읽기 규칙(`.git/**` 읽기 200, 산출물 `..` 400, 로그인 디렉터리 안 프로젝트 읽기, 기존 `[".agent-flow",".ssh",".aws"]` 읽기 금지)을 유지함을 명시했다(G3) | 계약에 없는 읽기 API 사용자 가시 응답 코드 변경(`200→403`, `400→403`)을 되돌려 기존 읽기 호환을 보존하기 위함(#649 / #675, 소유자 결정 G3) | `af-desk-server`(`features/read_api/system_fs.rs`, `routes_batch2/network_mobile_config.rs`) |
| 4 | `§30.6`에 `DELETE /api/agent-config/file`도 `PUT /api/agent-config/file`·`PUT /api/files`와 같은 쓰기 보호 경로 판정을 따름을 명시했다(R2 반영) | 설정 파일 삭제 경로의 보호 경로 판정 규칙을 계약 문장과 구현에 일치시키기 위함(#649 / #675, R2) | `af-desk-server`(`routes_batch2/network_mobile_config.rs`), `docs/qa/desk-feature-map.md` |
| 5 | `§30.6` "자격 증명 파일"이 `PUT /api/files`(G1)의 모든 `root`(`project`·`claude`·`codex`, `agy`는 설정 루트가 없어 `400 invalid_request`)에 적용되어, 정책 모듈 목록(`af-protocol` `FORBIDDEN_CONFIG_FILENAMES`·`FORBIDDEN_CONFIG_EXTENSIONS`와 `.env.*`, 대소문자 무시)에 드는 파일 쓰기가 `main`의 200에서 `403 forbidden_file`로 바뀌었음을 사용자 가시 변경으로 기록했다. 이전에는 `project` 루트는 차단 목록이 비어 있었고 `claude` 루트는 `.credentials.json`만, `codex` 루트는 `auth.json`만 막았다(#679 m-D) | G1에서 `PUT /api/files`를 정책 모듈 단일 함수로 옮기면서 생긴 응답 코드 변화를 변경 기록에 남기기 위함. 화면 호출처 0건 | `af-desk-server`(`routes_batch2/projects_settings.rs`) |

### 2026-12-10, 설계 변경 (무인 실행 소유자 설정 존중·외부 MCP 정책 연동·소유자 전용 권한/블랙박스 설정 키 확정, ADR-0035 PR7, 소유자 결정 D1·D2·D3, #649 / #671)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§30.5` 무인 실행 규칙을 확정했다(D1): 소유자가 생성·수정한 자동화의 `approvedAutonomy`와 봇 `writeMode`는 소유자 승인 출처(`Owner`)로 인정하고 `settings.autonomy.unattendedCap` 기본값은 `"full"`로 두어 기존 `main` 동작(소유자 저장 자동화 `autonomy='full'`, 행위자 미기록 레거시 행 포함)을 유지한다. 비소유자(`mobile:standard` 등)가 생성·수정하거나 실행을 요청한 자동화·봇·세션 턴은 `supervised` 이하로 제한한다. 무인 실행은 승인 질문을 거절(`Ask::Reject`)로 닫되 읽기 도구는 유지(`NoTools`/`--tools ""` 강등 금지, `agy` 자동화가 기본 설정에서 `capability_unavailable`로 실패하지 않음)하고, 기존 자동화 세션은 `automation_runs.session_id` 연결로도 판별하며, PM 런타임·역할 깨우기 턴에도 같은 무인 규칙을 적용한다 | 기존 소유자 자동화·`agy` 자동화·읽기 도구를 깨지 않으면서 비소유자 승격과 무인 승인 질문 대기를 차단하고, 저장 값을 덮어쓰지 않고 읽기 시점에 `effective_autonomy`로 판정하기 위함(#649 / #671, 소유자 결정 D1). `policy_model` 무변경 반례 0(입력 75,497,522, 변이 22/22) | `af-desk-db`, `af-desk-server`(`policy_shadow.rs`, `providers/`, `automation_engine.rs`, `session_runner.rs`, `bot_chat_runner.rs`, `room_runner.rs`, `routes_batch3/`) |
| 2 | `§30.5` 외부 MCP(`P6`) 연결 규칙을 확정했다(D2): 외부 MCP(변경형 `mutating_requires_approval` 포함)는 정책 밖 별도 규칙 없이 `effective_autonomy` 결과를 그대로 소비해 유효 권한이 소유자 승인 `auto`/`full`(`WorkspaceAutoEdit`·`FullBypass`·`BotWorkspaceWrite`)이면 첨부하고 `supervised` 이하로 좁혀진 실행에서는 승인 없이 자동 첨부하지 않는다(`IsolationScope::Session`·`IsolationScope::Bot` 공통, 페일오버 시도는 정책 판정 뒤 MCP 준비) | 소유자 승인 `auto`/`full` 세션의 외부 MCP 동작을 보존하면서 `supervised` 이하로 축소된 실행이나 비소유자 봇 턴에서 변경형 외부 MCP가 무단 연결되는 경로를 닫기 위함(#649 / #671, 소유자 결정 D2) | `af-desk-server`(`providers/mod.rs`, `providers/claude.rs`, `providers/codex.rs`, `providers/agy.rs`, `mcp_marketplace_runtime.rs`, `session_runner.rs`) |
| 3 | `§30.5`에 새 설정 키(`settings.autonomy.ownerCap` 기본 `"full"`, `settings.autonomy.unattendedCap` 기본 `"full"`, `settings.providers.blackboxModels` 기본 `[]`)와 소유자 전용 쓰기 범위(`POST /api/projects`·`PATCH /api/projects/:id`의 `autonomy`, `PATCH /api/settings`의 `autonomy`·`projects.*`·`providers.blackboxModels` 및 비객체 우회 → 비소유자 HTTP 403 `owner_required`)를 확정했다(D3) | 비소유자(`mobile:standard` 등)가 권한 상한이나 블랙박스 모델 목록을 넓혀 정책을 우회하는 경로를 계약으로 닫기 위함(#649 / #671, 소유자 결정 D3) | `af-desk-db`(`settings.rs`), `af-desk-server`(`routes_batch2/projects_settings.rs`, `policy_shadow.rs`) |
| 4 | `§30.5` 한도 자동 재시도 규칙을 확정했다(E1): 한도 도달 후 자동 재시도는 무인으로 강제 변환하지 않고 원래 턴의 출처(`grant`)와 유인 여부(`attended`)를 그대로 유지한다(모바일이 좁힌 턴은 좁힌 대로 재시도) | 기존 `main`의 대화형 자동 재시도 동작을 유지하면서도 비소유자 턴이 재시도 과정에서 `full`로 승격되지 않게 하기 위함(#649 / #671, 소유자 결정 E1) | `af-desk-server`(`session_runner.rs`) |
| 5 | `§30.5` 변경형 외부 MCP(`P6`) 연결 조건을 정밀화했다(E2): 소유자가 직접 고른 대화형 `supervised` 세션은 `main`대로 변경형 외부 MCP를 첨부해 호출마다 승인 질문을 거치고, 승인 질문을 거절로 닫는 실행(무인)이나 `supervised` 이하로 좁혀진 실행에서만 변경형 외부 MCP를 제외한다 | 소유자가 직접 선택한 대화형 `supervised` 세션의 기존 `main` 동작을 보존하면서 무인·축소 실행의 무단 변경형 MCP 첨부를 차단하기 위함(#649 / #671, 소유자 결정 E2) | `af-desk-server`(`providers/mod.rs`, `mcp_marketplace_runtime.rs`) |
| 6 | `§30.5` 자동화 세션·포크 부수 변화 규칙을 확정했다(E3): (a) 소유자가 자동화 세션에 직접 보내는 후속 턴은 유인으로 판정, (b) 새 자동화 세션의 `startedBy`는 `main`과 동일하게 `{"kind":"user"}`를 유지하고 무인 판정은 `automation_runs.session_id` 연결로 수행, (c) 포크는 부모 실행이 아니며 소유자 포크는 소유자 승인으로, 비소유자 포크는 원본 유효 권한 이하로 판정 | 자동화 세션 사용량 귀속·화면 라벨·소유자 후속 대화·소유자 포크의 기존 `main` 동작을 보존하면서 비소유자 승격을 차단하기 위함(#649 / #671, 소유자 결정 E3) | `af-desk-db`(`migrations/`), `af-desk-server`(`automation_engine.rs`, `policy_shadow.rs`, `routes_batch3/sessions_inbox_orch.rs`) |

### 2026-12-10, 설계 변경 (허용 목록 초깃값·기존 출처 카탈로그·`default` 항목·계정 추가 편입 및 소유자 전용 범위 확정, ADR-0035 PR6, 소유자 결정, #649 / #664)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§30.4` "허용 목록"의 초깃값 산출 규칙을 확정했다: `providers.allowlist` 키가 없을 때 한 번만 `켜진 경유 프로바이더 × (default ∪ 설정된 고정 모델[세션·봇·자동화·계정 defaultModel·providers.defaultModels] ∪ 기존 출처 카탈로그[모델 탐색 캐시·models.custom·가격표]) × (default ∪ 등록 계정)`을 산출·저장하고, 손으로 쓴 모델 ID 목록과 `providers.defaultModels` 강제 채움을 두지 않는다. 소유자가 새 계정을 추가하면 그 계정의 기본 조합(`default` ∪ 계정 `defaultModel` ∪ 기존 출처 카탈로그·`providers.defaultModels`)을 허용 목록에 함께 추가한다 | 빈 DB로 시작하는 신규 설치본·기준선 여정(`s01`, `j08` 동적 계정 등록, `model` 생략 요청)을 깨지 않으면서 "키 없음 = 전부 허용" 와일드카드 없이 임의·미등록 모델명을 즉시 `409 model_not_allowed`(호출 0)로 거부하고, 하드코딩된 모델 ID 목록과 `defaultModels` 강제 채움을 없애기 위함(#649 / #664). `policy_model` 무변경 반례 0(입력 75,497,522, 변이 22/22), `failover_model`은 교차 프로바이더 전환 금지(`F8`)를 모델에 반영(384 상태, 706 전이, 반례 0, 변이 15/15) | `af-desk-db`(`read.rs`, `settings.rs`, `write.rs`), `af-desk-server`(`policy_shadow.rs`, `routes_batch2/providers_secrets.rs`, `account_failover.rs`), `design/model/src/bin/failover_model.rs` |
| 2 | `§30.4` 소유자 전용 쓰기 범위를 계약 문구대로 확정했다: `providers.allowlist`, `providers.defaultModels`, 비객체 `providers`(`null` 등 통째 삭제 우회)만 비소유자에게 `403 owner_required`로 차단하고, `disabled`·`accountFailover`·`PATCH /api/providers/:id`는 기존 권한을 유지한다 | `PATCH /api/settings {"providers": null}`으로 허용 목록을 삭제하는 우회를 닫되, 계약 문구가 소유자 전용으로 한정하지 않은 프로바이더 끄기/켜기·예비 계정 설정은 소유자 결정에 따라 현행을 유지하기 위함(#649 / #664) | `af-desk-server`(`routes_batch2/projects_settings.rs`), `af-desk-db`(`settings.rs`) |
| 3 | `§30.4`에 허용 목록 `default` 항목의 뜻(CLI 자체 기본 모델에 맡김, 실행 시 모델 인자 미강제, 관측 전 비용 `null`/`unpriced`, 요청·관측 모델 §26.7 분리 기록)을 보충했다. 미지정 기본 프로바이더(봇 `codex`, 자동화 `claude`, 세션 `providers.default`)는 계약 본문이 아니라 코드의 데이터 표 하나와 판정 함수 하나로 유지하며, 꺼져 있으면 §30.4 "대체 금지"대로 `provider_disabled`로 거부한다(PR6 R2·R3 소유자 결정) | 모델 미지정/`default` 실행이 `main`과 동일하게 CLI 자체 기본 모델로 동작하고 추정 가격을 넣지 않게 하며, 종류별 미지정 프로바이더 기본값을 유지하면서 꺼진 기본 프로바이더 건너뛰기를 막기 위함(#649 / #664) | `af-desk-db`(`read.rs`, `settings.rs`, `write.rs`), `af-desk-server`(`policy_shadow.rs`, `automation_engine.rs`, `bot_chat_runner.rs`) |

### 2026-12-10, 설계 변경 (위임 정지 코드 §30.2 통일 · 개별 일정 설정 분리, ADR-0035 PR5, 소유자 결정 D1·D2, #649 / #661)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§26.2` 위임 제출의 전체 정지 실패 사유를 `estop`에서 `estop_active`로 개정해 `§30.2`와 통일했다. 위임 동기 라우트(`delegate-af`, 카드 커밋)와 내부 `af_start_delegation`의 정지 판정은 `effective_policy` 하나로 통일하고 `estop_active`(403), `host_boot_hold`(409), `scope_paused`(409), `project_paused`(409)를 반환한다(`boot-hold`의 HTTP 200 폴백 제거) | `§26.2`의 `estop`과 기존 위임 라우트의 `409 estop_active`/`200 host_boot_hold`가 `§30.1`–`§30.2`와 충돌했다. 소유자가 D1=A(위임 경로도 `§30.2`로 통일)를 승인했다(#649 / #661) | `af-desk-server`(`bots_platform.rs`, `delegation.rs`), `j09-dark-factory.journey.json`, `room_runner_e2e.rs`, `af_delegation_and_room_reply_target_e2e.rs` |
| 2 | `§30.3` "범위 일시정지"에서 자동화 하나의 `enabled = false`, 자동화 하나의 전역 일시정지(`/pause`), 루틴 하나의 `paused`를 정지 입력(`scope_paused`)에서 분리해 일정·이벤트 자동 시작만 막는 일정 설정으로 정의하고, 수동 실행 요청("지금 실행")과 실행 지점이 아닌 워크플로 `dryRun`은 거부하지 않게 개정했다. 전체 정지, `settings.automations.enabled = false`, 공장 `kill switch`, 프로젝트 단위 정지, 봇 일시정지는 그대로 정지 입력이다 | 개별 자동화 꺼짐·전역 일시정지·루틴 기본 일시정지를 정지 입력으로 묶으면 수동 테스트 실행("지금 실행")과 비실행 미리보기(`dryRun`)가 막혔다. 정책 함수는 주체를 보지 않고 스케줄러·이벤트 디스패처만 일정 설정을 따르므로 `§30.1`·`policy_model`과 충돌하지 않는다. 소유자가 D2=A를 승인했다(#649 / #661) | `af-desk-server`(`automation_engine.rs`, `automations_github_qa.rs`, `schedule.rs`, `bot_workflows.rs`, `boot_hold.rs`), `af-desk-db`(`write.rs`), `schedule_calendar.rs`, `policy_stop_enforce_e2e.rs` |
| 3 | 자동화 수동 실행(`POST /api/automations/:id/run`) 본문의 `force: true`는 겹침 검사를 끄고 `conflict.resolution = "force"`의 사유 요구를 면제할 뿐 `§30.3` 정지 판정은 우회하지 않는다. 기존 `main`에서 `force: true`가 프로젝트별 자동화 일시정지를 건너뛰던 동작을 없애 `project_paused`(409)로 거부한다(`force`는 웹 계약과 이 문서의 요청 필드가 아니다) | `§30.1`은 실행 종류와 시작한 주체를 조건으로 쓰지 않고 실행 지점이 `effective_policy` 밖에서 정지를 따로 판정하지 않게 요구하므로 요청 플래그의 정지 우회는 둘 수 없다. 의도한 변경이며 PR5 구현 때 빠진 기록을 보충한다(#649 / #661, #662) | `af-desk-server`(`automation_engine.rs`, `routes_batch2/automations_github_qa.rs`) |

### 2026-12-09, 설계 변경 (전체 정지 범위 확대와 실행 정책 §30 신설, ADR-0035, 소유자 결정, #649)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§26.3`의 전체 정지 범위를 "Desk 봇 도메인"에서 "Desk 서버가 시작하는 모든 실행"으로 넓혔다. 새 시작은 누가 시작했든 `estop_active`로 거부하고, 돌던 실행은 `§30.3`대로 끊는다. 진행 중인 코딩 `af` run 비침범, 해제 권한, 재기동 내구화는 바꾸지 않았다 | 정지 중에 자동화 실행이 `200 "status":"started"`로 시작된다(`tests/journeys-redlist/x02-estop-must-block-automation-run.journey.json`, 종료 코드 1). 정지 확인이 PM·오케스트레이터 역할에만 있다(`session_runner.rs:6214-6215`). 소유자가 범위 확대를 승인했다(#649 결정 1) | `af-desk-server`의 실행 지점 전부, `af-journey-runner` |
| 2 | `§30`을 새로 뒀다: 실행 지점의 닫힌 집합, 단일 함수 `effective_policy`, 판정 순서와 거부 코드, 정지, 프로바이더 끄기, 허용 목록 (경유 프로바이더, 모델, 계정), 대체 금지, 권한 층, 승격 출처, 블랙박스 노드, 워크플로 거절, 보호 경로, 자동화 | 자동화·봇 워크플로 승인·설정 파일 쓰기에 대한 조항이 없었고, 정지·프로바이더 끄기·모델 해석이 실행 종류마다 따로 구현돼 서로 다른 종류만 막았다(빨간 목록 `x01`·`x03`·`x04`·`x05`, 모두 종료 코드 1). 모델은 `policy_model`: 입력 75,497,522개에서 반례 0, 변이 22개 중 22개 검출 | `af-desk-server`, `af-desk-db`, 클라이언트 4종(거부 코드 표시) |
| 3 | `§26.7`의 같은 계정 안 모델 강등(`autoDowngradeModelOnLimit`)을 `false`로 고정하고 켜는 화면을 숨긴다(`§30.4`). 코드와 저장 값은 지우지 않는다 | 소유자 정책 "허용 목록 안에서 자유, 밖은 거부, 자동 폴백 없음"과 어긋난다. `policy_model`의 `P5`는 사전 선언 강등을 담지 않는다 | `af-desk-server`(`account_failover.rs`), 설정 화면 |
| 4 | 이 개정은 문서만 바꾼다. 지금 서버는 `§26.3`의 넓힌 범위와 `§30`을 아직 지키지 않으며, 그 차이는 `tests/journeys-redlist/`의 여정이 실패로 기록한다. 집행 순서는 ADR-0035 `§7`이다 | `IMPLEMENTER-GUIDE §8`의 순서(모델 → 정본 → 코드) | 해당 없음 |

### 2026-12-09, 설계 변경 (코딩 위임 `af_run` 봉인 저장소 `af_run_seals`, 소유자 예외 보류, ADR-0033 WP-13 2부)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§26.2`의 코딩 위임 `type = 'af_run'` 산출물 봉인의 저장소를 `bot_deliverables`에서 `af_run_seals`(`delegation_id` PK, 8필드, `artifact_sha256`, `sealed_at`)로 바꿨다. `DONE_VERIFIED` 전이와 같은 트랜잭션에서 한 번만 쓰며, `artifact_sha256` 공식(8필드 고정 배열 튜플)은 바꾸지 않았다 | `bot_deliverables`는 `run_id`가 `bot_runs`, `step_id`가 `bot_run_steps`를 참조하는 외래 키(`PRAGMA foreign_keys = ON`)와 `NOT NULL`인 `vault_ref`·`bytes`를 가지고, `bot_runs.domain`의 `CHECK`에 코딩 값이 없다. 방·카드 위임의 `run_id`는 `room:{roomId}:{cardId}` 같은 합성 값(`delegation_run_id`)이라 `bot_runs` 행이 없어 같은 트랜잭션에서 넣을 수 없다 | `af-desk-db`, `af-desk-server`, 봉인 읽기(`project_brief_read.rs`, `readonly_brief_mcp.rs`), ADR-0016 `4A` |
| 2 | `§26.2` 변조 판정의 lockfile 규칙 둘(`missing_lockfile_update`, lockfile 출처 `unpinned_dependency_range`)에 대한 1회용 소유자 예외 연결을 보류했다. 그때까지 서버는 소유자 예외 증명 없이 판정하므로 예외 가능 규칙도 실제로는 실패로 닫힌다 | 소유자가 직접 쓴 사유를 받는 승인 화면, 저장 위치, `bot_approvals` CAS 결속을 따로 설계해야 한다. 사유를 서버가 만들어 넣지 않는다 | `af-desk-server`(별도 후속 조각) |
| 3 | `§26.2` 조건 3의 변조 판정 기준 커밋(`baseCommit`)을 조건 1의 `af status --summary` 응답 `summary.base_oid`로 정했다. 없거나 40자 hex가 아니면 `FAILED`(`tamper_base_unavailable`)다 | 체크아웃 `HEAD`를 기준으로 삼으면 af의 `branching.base`와 달라 삭제된 테스트를 놓치거나 정상 변경을 오탐하고(Opus R1 B1), 서버 재기동 시 이동한 `HEAD`를 다시 읽는다. af가 diff를 계산한 기준을 그대로 쓴다 | `af-desk-server` |
| 4 | `§26.2` 조건 3의 `git diff --text`는 사용자·저장소 설정과 `refs/replace`에 영향받지 않게 격리해 부르고(`GIT_CONFIG_GLOBAL=/dev/null`, `GIT_NO_REPLACE_OBJECTS=1`, 문맥 줄 3, `--no-relative`, `--no-renames`, `safe.directory`는 해당 worktree 루트 하나로 한정) 출력 크기에 상한을 둔다 | 설정 하나(`diff.context`, `diff.relative`)나 `git replace`로 삭제·약화된 테스트가 판정을 통과할 수 있었다(R1 M1). 이름 변경 감지는 끈다(`--no-renames`): 이름 변경은 삭제와 추가로 보이므로 테스트 파일의 이동은 같은 테스트 경로 안의 이동이어도 `deleted_test_file`이다. 규칙 노트(`test-tamper-rules.md`)의 `renamedPairs` 규칙보다 엄격한 쪽을 받아들인 것이며(보수적 오탐), 이름 변경 감지를 켜면 내용이 거의 같은 이동이 삭제를 가리는 우회가 생기기 때문이다 | `af-desk-server` |

### 2026-12-09, 설계 변경 (PM 스웜 보드 최소 계약 개정 `HD-3 (가)` · `af_skills` 2도구 정합 `HD-CM1` · `af-leader-mcp` Unship)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§20.3`에 실행 중 sterile-git(`base_oid..HEAD` ∪ `status --porcelain=v1 -z -uall`) 경로 겹침이 생성하는 Class A 계산 INBOX `conflict`를 추가했다(동결·자동 `af abort` 금지, 해소 시까지 완료 표시 보류; `swarm_board_model.rs` `B2`/`B3`) | 런타임 워킹트리 충돌 시 전역 슬롯 교착을 막고 `AFDESK_B_OFF=1`에서도 충돌 격리와 완료 판정 보류를 유지하기 위함(`HD-3 (가)`, 2026-12-09 소유자 승인) | `af-desk-server`, `design/model/src/bin/swarm_board_model.rs` |
| 2 | `§18.4`에 `M2`/`M3` 프로젝트 PM 루프백 MCP `afdesk_pm` 5도구(`get_project_status`, `start_session`, `message_session`, `plan_slices`, `read_worker_digest`)의 정직한 4-힌트 `annotations`, `{schema, ok, error, data}` 단일 봉투 + 이중 응답(`structuredContent`/`content[0].text`), Class A 호스트 브리지 7대 가드(`user_turn_id` 단계 ③ `K=1` 슬롯, `accept()` 세마포어 `>= 32`, 레댁션 후 `4,096 B` 상한 포함)를 고정하고, `af-leader-mcp`(`ADR-0030`) 선제 Unship 및 `afdesk_pm` 대체 관계를 명시했다(`C-2` `--provider claude \| codex`는 1단계 무변경) | Desk PM 세션의 멀티-프로바이더 스웜 보드 MCP 계약을 고정하고 2026-12-09 소유자 승인(`HD-3 (가)`)에 따라 외부 `af-leader-mcp` 크레이트를 선제 Unship하기 위함(`ADR-0002 §2.3`, `ADR-0030`) | `af-desk-server`, `af-desk-tools`, `design/SPEC/M2.md`, `design/DESIGN.md`, `docs/adr/0030-leader-delegation-bridge.md` |
| 3 | `§18.4`에 `afdesk.fleet-triage/1` 바이트 예산(`<= 4,096 B`, 보조 `max_rows = 20`) 페이지네이션, 결정론적 keyset `cursor`, 최소 1행 전진 및 예외 우선 순위(`conflict`/`blocked` > `needs_you` > `ready_to_merge` > `stale`/`lock_stuck`)를 명시했다 | 다중 프로젝트(N=30~50) 관제 시 고정 4 KiB 예산 안에서 누락·교착 없이 예외 우선 트리아지를 보장하기 위함(`HD-3 (가)`) | `af-desk-server`, `design/SPEC/M3.md`, `design/DESIGN.md` |
| 4 | `§7.6` 접근표의 `af_skills` 허용 도구 목록을 실제 `af skill mcp` 바이너리에 맞춰 `skills_list`, `skills_get` 2종으로 정리하고 미존재 `skill_resources_read`를 제거했다 | 계약·ADR-0031·`skill_mcp.rs`가 실제 `af skill mcp` 도구 목록과 어긋나던 유령 도구 표기를 제거하기 위함(`HD-CM1`, 2026-12-09 소유자 승인) | `af-desk-server`, `docs/adr/0031-core-skill-mcp-desk-integration.md` |

### 2026-12-08, 설계 결정 (시험 변조 판정의 소유자 예외 범위와 `snippet`, `ruleVersion` `2026.12.p1`, ADR-0033 WP-13)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | 소유자 예외가 풀 수 있는 시험 변조 규칙을 `missing_lockfile_update`와 락파일에서 나온 `unpinned_dependency_range` 둘로 좁혔다(매니페스트 줄 검사의 `unpinned_dependency_range`는 풀 수 없다). `C:1366`의 "결코 우회 불가" 목록에 `gate_or_config_weakening`을 더했다. `ruleVersion`을 `2026.11.p3-v2`에서 `2026.12.p1`로 올렸다(`C:1366`의 `ruleVersion` 결속은 새 값이다) | 삭제된 TS 판정기는 유효한 소유자 예외가 있으면 `protected_profile_or_hook_edit`와 `gate_or_config_weakening` 전부, `skipped_or_disabled_test`의 일부 검사를 건너뛰어 계약 문장과 달랐다(노트 §10 1항). 계약을 따르기로 사람이 정했다(2026-12-08) | 시험 변조 판정기(WP-13), 위임 완료 검증(WP-11), `design/SPEC/notes/test-tamper-rules.md` |
| 2 | `violations` 원소의 `snippet` 문구를 원전에 맞췄다: `snippet`이 없는 원소는 `snippet` 키를 쓰지 않고, 정렬 키는 `(file, line, ruleId, message)`이며 `snippet`은 정렬 키가 아니다(`C:1369`) | 원전은 `snippet`을 생략하고 정렬에 쓰지 않았고, 중복 제거 키에 `message`가 있어 정렬 결과는 같다(노트 §10 2항). 사람 승인 2026-12-08 | 시험 변조 판정기(WP-13), `tamperVerdictSha256`(WP-11) |
| 3 | `C:1366`, `C:1369`의 "Rust 판정기 [미확인]"을 `server-rs/crates/af-tamper-verdict/`로 바꿨다. 판정 함수는 소유자 예외 증명과 검증기를 함께 받고, 8필드 결속과 `bot_approvals` CAS 소비는 호출 쪽 책임으로 남긴다. 영수증 필드, `tamper_verdict_sha256` 배선, `af_run` 봉인, 완료 문구는 WP-13의 뒤 단계다 | 판정기 1부(순수 Rust 판정)를 구현했다. 삭제된 TS와 같은 입력 11만 건에서 위반과 해시가 일치함을 확인했다 | 시험 변조 판정기(WP-13) |

### 2026-12-08, 설계 결정 (§26.5 중첩 저장소 보호의 프로바이더별 집행과 Codex 잔여 위험, ADR-0033 WP-6 후속)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `C:1407`의 중첩 `.git`·`.agent-flow` 쓰기 차단 문장에 프로바이더별 집행(Claude `--disallowedTools` 거부 규칙, AGY 권한 요청 거절과 디렉터리 삭제·이동 시 보호 항목 탐색)을 적고, Codex에는 요청 시점 거부 수단이 없어 잔여 위험이 남는다고 명시했다 | 문장이 모든 프로바이더에 동등 집행을 약속했으나 Codex에는 해당 수단이 없고 Claude·AGY는 중첩 경로와 디렉터리 삭제를 막지 않았다 | `claude.rs`, `agy_acp.rs` |
| 2 | 1차 리뷰 반영: Claude 거부 규칙에 문자 클래스 철자를 더하고 "(대소문자 구분 글롭)" 표현을 걷어 매처의 대소문자·문자 클래스 처리가 [미확인]이며 macOS 대소문자 우회가 잔여 위험임을 적었다. AGY 설명을 정규화 뒤 푼 경로 기준, 글자 경로·푼 경로 이중 탐색, 오류 시 거절, 요청 시점 경합 잔여 위험으로 고쳤다 | 1차 듀얼 리뷰가 글자 경로 누락, 대소문자 우회, 설명 부정확을 지적했다 | `claude.rs`, `agy_acp.rs` |
| 3 | 2차 리뷰 반영: AGY 삭제·이동 대상에 글롭 메타문자(`*?[{`)가 든 구성 요소가 있으면 거절하고(작업공간 루트 이름은 제외), 글자 경로도 작업공간 안에 있어야 하며, 탐색 상한을 요청 단위로 공유한다고 적었다. 경로 해석 순서 설명을 코드와 맞췄다 | 중간 글롭(`*/pkg`, `vendor/*/*`)과 링크+`..`로 작업공간 밖 형제 디렉터리를 가리키는 글자 경로가 열려 있었다 | `agy_acp.rs` |
| 4 | 3차 리뷰 뒤 사람 승인 수정: 글자 경로가 작업공간 안에 있어야 한다는 규칙을 편집·쓰기에도 적용하고, 삭제·이동 탐색은 시작점을 모두 끝까지 푼 디렉터리로 바꾼 뒤 중복을 지워 링크 대상 탐색이 빠지지 않게 했다(대상이 여럿이어도 같다) | 3차 리뷰가 링크(`lnk -> vendor`) 삭제·이동 허용 회귀와 편집·쓰기의 글자 경로 탈출을 지적했다 | `agy_acp.rs` |

### 2026-12-08, 설계 결정 (§26.2 위임 제출 E3와 시험 변조 판정 규칙 명세 이전, ADR-0033 WP-10)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | 위임 제출 문장(`C:1362`)에 E3를 더했다: 승인 CAS와 같은 트랜잭션에서 읽어 위임 행에 영속한 `estop_epoch`가 `af start` 직전 값과 다르거나 estop 깃발이 켜져 있으면 `af start`를 부르지 않고 사유 `estop`(이번 시도가 start-attempted 표지를 쓰기 전에 표지가 이미 있었으면 `unknown`)으로 실패시킨다 | `delegation_model`이 계약 문구 그대로(깃발 재확인만)에서 estop 켬→끔 뒤 `af start`가 나가는 반례(E3)를 냈다. 사람 승인 2026-12-08 | 위임 제출 경로(WP-11), `design/model/src/bin/delegation_model.rs` |
| 2 | 시험 변조 판정의 규칙, `ruleVersion`, 해시 정의를 삭제된 TS 판정기에서 `design/SPEC/notes/test-tamper-rules.md`로 옮기고 `C:1366,1369`가 그 노트를 가리키게 했다. 조건, 필드, 해시 정의는 바꾸지 않았다(설계 변경 없음, 원전 이전) | `1c2b7368e`(TS 서버 은퇴)로 규칙 세부와 `ruleVersion`이 지워진 파일에만 남아 있었다 | `design/SPEC/notes/test-tamper-rules.md`, `SPEC/P4-BOT-PLATFORM.md` |

### 2026-12-08, 설계 결정 (§29 로컬 음성 STT/TTS 및 음성 요약 — `#403` `G-55` Option A)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§29`를 신설해 `VoiceSpeech`·`VoiceLocalStt` 기능 표지 승격, SHA-256 고정 `whisper-cli` 및 GGML 모델의 다운로드·실행 전 fail-closed 무결성 검증, macOS `say`·`afconvert` 로컬 TTS·오디오 변환, `speech-summary` `plain` 요약 및 `ServerVault`/`--config -` 비밀 격리를 계약으로 고정했다 | `G-55` 로컬 음성 STT/TTS를 `approved-as #1 Option A`대로 Rust 서버(`routes_batch3/voice.rs`)에 구현하면서 미검증 바이너리 실행과 API 키 프로세스 인자 노출을 차단하기 위함(`#403` `G-55`) | `af-desk-server` |

### 2026-12-07, 설계 결정 (§26.7 모델별 사용 한도 선택적 강등 1단계 및 요청/관측 모델 보존 — `#420` G4 Option A Phase 1, `#428`)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§26.7`에 `autoDowngradeModelOnLimit`(기본 `false`)·`fallbackModels`(최대 8개), 검증된 모델별 한도 한정 fail-closed 분류(`claude` `seven_day_opus`/`seven_day_sonnet` 전용; `codex`·`agy`·계정 전체 한도 거절), `window_id="account"` 비오염, 부작용 0 및 교차 모델 `--resume` 차단, `sessions.model` 불변, `provider.model_telemetry`/`provider.failover`/`provider.limit_reached`의 `modelRequested`/`modelObserved`(미관측 시 `null`) 분리 기록을 추가했다(1단계 세션 전용) | 미확인·계정 전체 한도에서의 무의미한 모델 강등과 `window_id="account"` 쿨다운 오염, 요청/관측 모델 혼합을 차단하면서 소유자 명시 opt-in에 한해 안전한 세션 모델 강등을 허용하기 위함(`#428`, `#420` G4) | `af-desk-db`, `af-desk-server` |

### 2026-12-07, 설계 결정 (§26.7 Supervised 세션 도구 단위 실시간 승인 — `#420` G1 Option A, `#427`)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§26.7`에 Desk `Supervised` 세션의 Claude stdio(`--permission-prompt-tool stdio`, `permissions.ask`)·`agy` ACP(`session/request_permission` `allow_once` 한정) 도구 단위 실시간 승인 불변식(기본 거절 W6, 하드 deny 우선, `session_tool_approvals` 64자 `action_hash` 단일 사용 CAS, 무응답 만료 거절, 모바일 `low`/`medium` 한정 승인 위험도 필터 W11, `session.tool_approval.requested`/`resolved` 이벤트)을 추가했다 | `Supervised` 세션의 도구 호출을 결정적 사람 승인 관문에 묶고 변조·재사용·무응답·모바일 고위험 승인을 fail-closed로 차단하기 위함(`#427`, `#420` G1) | `af-desk-db`, `af-desk-server` |

### 2026-12-06, 설계 변경 (§26.7 프로바이더별 복수 계정 백업 전환 opt-in 예외 — `s26-7-amendment`, 안 1, `ADR-0028`)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§26.7`의 `계정 전환`과 `범위`를 개정해 같은 프로바이더(`claude`, `codex`, `agy`) 구독 계정 간 자동 전환을 기본 금지로 유지하되, 소유자가 프로바이더별 opt-in 관문(`settings.providers.accountFailover.<provider>.autoSwitchOnLimit`, 기본값 `false`, 기존 전역 `settings.providers.autoSwitchOnLimit`과 분리; 백업 순서는 `backupAccountIds`)을 명시적으로 켠 경우에 한해 5가지 영구 불변식(한도 오류 한정, 소유자 본인 격리 계정 한정, 백업 소진 시 무루프 즉시 중단·알림, 자격 증명·CLI 대화 파일 비접근 및 Desk DB `AccountChanged` 인계 전용, `af` 워커·리뷰어 제외 및 §15.2 유지) 아래 Desk 세션과 1:1 봇 턴의 자동 전환을 허용했다. 1차 적용에서 룸 턴에는 자동 전환을 넣지 않고 기존 무전환 동작과 §26.7 불변식을 유지한다. 백업 순서 순환·한도 모달 사전 선택·잔여량 표시는 `ADR-0028` §4의 Class B(`B9`)로 분리했다(`ADR-0028` T1 무변경) | 단일 소유자의 복수 구독 계정 백업 전환 요구(안 1)를 반영하면서 Class A 영구 경계(기본 OFF·자격 증명 비접근·소진 시 즉시 중단)와 기존 전역 `autoSwitchOnLimit`(기본 `true`)과의 충돌 차단을 계약에 고정하고, PR 1(계약·ADR) → PR 2(서버 설정 검증·세션 자동 전환·봇 관문) → PR 3(GPUI) → PR 4(웹 설정, Rust 타입 정본·TS 이중 코어 금지) 및 PR 5(Android·iOS 모바일 설정, 서버 API 검증 전용)로 구현하기 위함 | `af-desk-db`, `af-desk-server`, `desk-protocol`, `desk-gpui`, `app/packages/contracts`, `app/apps/web`, `mobile` |

### 2026-12-06, 설계 결정 (근거 기반 결정 카드 D1 및 삼각검증 dc2)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§26.8`을 더했다: 결정 카드의 옵션별 `impact`·`pros`·`cons`(주장별 4종 `evidence[]`), 카드 수준 `unverified`·`recommendation`, 호스트 강제 이동·제거 규칙, 룸 카드 `evidenceJson`/`evidence_json`(Q1=S2)·근거 미제시 `"{}"` vs 레거시 `NULL`(Q3=(b))·`impact` 이동(Q7=(a))·§5 상한(Q5), 선택적 `#[serde(default)]` 하위 호환 | 에이전트 선택 카드에서 추론과 근거 없는 추천을 구조적으로 차단하기 위함(`SPEC/notes/evidence-decision-cards.md`, D1) | `af-desk-db`, `af-desk-server`, `desk-protocol`, `desk-gpui` |
| 2 | `§26.8`에 선택 필드 `triangulation`(Class B, `mode`·`independence`·`votes[]`·`outcome`·`evidenceCheck`)과 문구·적응 중단 규칙을 더했다 | 고위험 결정 카드의 호스트 교차 확인 결과를 하위 호환 형태로 전달하고 과신 문구를 차단하기 위함(`SPEC/notes/evidence-decision-cards.md` §13, `dc2` 안 A) | `af-desk-server`, `desk-protocol`, `desk-gpui` |

### 2026-12-06, 설계 결정 (사용자 프로젝트 주석 금지 정책, `ncp`)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§7.4`에 `POST /api/sessions/:id/diff`의 선택적 읽기 전용 필드 `commentPolicy`(`checked`, `violations[]`, `totalCount`, `truncated`, `partialContext`)를 더했다 | 프로젝트별 주석 금지 정책(`ncp`)이 켜진 프로젝트에서 `af-adr-lint`와 동일한 규칙으로 diff 추가 줄을 결정적으로 검사해 표시 전용으로 보여 주기 위함(`SPEC/notes/user-project-no-comment-policy.md` §4–§5) | `af-adr-lint`, `af-desk-server`, `desk-protocol`, `desk-gpui` |
| 2 | `§20.2`의 `sessions` af 투영 표시용 열 문구 범위를 명확히 하고, `projects.no_comment_policy`(`noCommentPolicy`, 기본 `false`, 비불리언 `400 invalid_no_comment_policy`) 및 메모리 조립 전용 지침 주입 경계를 더했다 | 기존 `projects` 테이블 패턴을 재사용해 프로젝트별 선택 설정을 저장하되, 꺼진 프로젝트의 기존 동작과 `af` 코어 단일 소유권을 유지하기 위함(같은 문서 §2–§3) | `af-desk-db`, `af-desk-server`, `desk-protocol`, `desk-gpui` |

### 2026-12-06, 설계 변경 (공장 루프 호스트 계약, `issue:<번호>` origin, T9 부분 개정 — `df-h2h3`, H1·H2·H3, 이슈 번호는 PR 발행 시 연결)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§7.7`을 신설하고 `§7.1`·`§7.2`·`§19`를 맞춰 공장 루프를 호스트 루프의 하나로 등재했다: 호출 가능 동사를 `start`, `publish`, `abort`, `status`, `cost` 5종으로 닫고(`af merge --expect` 등 나머지 금지), 모든 호출의 근거를 `af status --board` 안정 필드로 고정하며 `human: false`로 단일 호출기(`cli.rs`)만 거치게 했다 | S6(빌드: `af start` → `run.done` → `af publish`) 착수를 위해 `§7.2`의 화면 조작 1:1 규칙과 호스트 루프 경계를 분리하고 무인 PR 발행까지 계약으로 닫기 위함(`SPEC/notes/dark-factory-rust-loop.md` §7·§10 H2) | `af-factory-core`, `af-desk-server/factory`, `af-desk-db`, `desk-protocol`, `desk-gpui` (S6–S9) |
| 2 | `§1`과 `§7.7`·`§18.4`에 "`software_factory`(`dark_factory` 1차 호환) 모드 + 신뢰 작성자(또는 사람 `admit`)" 무인 시작 규칙과 `issue:<번호>` origin 표기를 적었다. `§18.4`의 역할 세션(`wakeRole`) `external`/`schedule` 금지는 그대로 유지했다 | 코어 origin 문법 `^[a-z]+:[A-Za-z0-9_-]{1,64}$`(`af:crates/af-cli/src/control.rs:48-60`, `start.rs:5886-5895`)과 맞추고 신뢰 작성자 이슈의 무인 시작을 정해진 규칙으로 닫기 위함(같은 문서 §7·§10 H3) | `af-factory-core`, `af-desk-server/factory` (S6–S8) |
| 3 | `§7.7`·`§20.2`에 "공장 장부는 사본이 아니다" 해석(DB 삭제 뒤 board `issue:<번호>` 복구 T6b)을, `§7.7`·`§26.3`·`§26.4`에 `boot-hold` > `estop` > `kill switch` 우선순위와 `estop` 비침범 경계를 적었다. 중단 절차(`§2.3`, `§6`)와 고장 모델(`§0`)은 바꾸지 않았다 | `§20.2` 코딩 상태 사본 금지·`§26.3` `estop` 비침범·`§26.4` `boot-hold`와의 충돌을 없애고 `DESIGN.md` T9 부분 개정(H1, `IMPLEMENTER-GUIDE.md` §8)을 계약에 고정하기 위함 | `af-factory-core`, `af-desk-server/factory`, `af-desk-db` (S6–S8) |

### 2026-12-06, 설계 결정 (붙이기 상태 필드, 계산 INBOX, 정체 상한 설정, A3)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§7.3`에 되풀이 제한과 정체 상한의 설정 키 넷(`settings.af.attach`, `maxStalledTurns` 추가), 끄는 조건, Rust의 검증을 적었다 | D6(정체 상한, 호스트 설정)의 키와 범위가 계약에 없었고 Rust는 `af.attach`를 검사하지 않았다(`SPEC/notes/af-attach-a3-contracts.md` §4) | `af-desk-db`, `af-desk-server`, `app/packages/contracts` |
| 2 | `§7.3`에 `GET /api/af/state`와 스냅숏 `af`의 `attach` 키(snake_case, `blocked[]`)를 더했다 | 왜 붙지 않는지를 화면이 읽을 필드가 없었다. 내부 구조체는 표기가 달라 그대로 실을 수 없었다(같은 문서 §2) | `af-desk-server`, `app/packages/contracts`, `desk-protocol` |
| 3 | `§20.3`을 더했다: 계산 INBOX의 두 종류(`attach_failed`, 새 `attach_stalled`), 읽기 경로의 합치기, WS `inbox` 프레임과 `afInboxVersion`, `af:` 항목에 대한 409 `af_inbox_read_only`와 `skippedAfIds`. `§7.3`에 `af`를 부르지 않는 "다시 붙이기" 경로를 더하고 P1의 조작이 아님을 적었다 | `M1.md` C11·C12가 정한 계산 항목을 Rust 서버가 낼 길이 없었고, 정체를 사람이 푸는 경로가 없었다(같은 문서 §3). 중단 절차는 바꾸지 않았다 | `af-desk-server`, `app/packages/contracts`, `app/apps/web`, `desk-protocol`, `desk-gpui`, `mobile` |

### 2026-12-05, 설계 결정 (Desk 서버 기능 표지, U1, ADR-0027)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §28을 더했다: 서버의 `capability_unavailable` 거절 본문(`capability`, `reason`), 닫힌 사유 넷과 상태 코드, snapshot의 `capabilities` 알림, 클라이언트의 닫는 쪽 규칙. §14의 kit 표지와 다른 층임을 적었다 | TS 서버 은퇴 뒤 일하지 않고 성공을 돌려주는 경로를 한 장치로 막고, 네 클라이언트가 같은 값으로 진입점을 숨기거나 사유를 보이게 하기 위함(틈 닫기 설계 §2, §8 U1) | `server-rs/crates/af-desk-server`, `app/packages/contracts` |

### 2026-12-05, 설계 변경 없음 (§15.2 바닥 표 보강과 `af` 인용 갱신, D-0 리뷰 후속 FU-D1)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§15.2` 바닥 표의 `af` 기준을 `7860e265`에서 `53c92c3a`로 옮기고 줄 번호를 고쳤다(뜻은 같다). 빠졌던 `next.rs:2226`(`unavailable >= 2`, 코드 변경 없음)과 `render.rs:1526`("of 2", 문구만)을 더했다. `§16.3`의 `review set`에 스택 선택이 `--profile` 없는 `af start`와 같다는 것, `--profile`로 시작한 run의 경우, `--max-parallel`만 바꾼 호출이 끊겼을 때 `stack_conflict`가 나지 않는 경우를 적었다 | D-0 리뷰 3회차의 nit 둘과 후속 분류(FU-D1). 새 규칙은 없다 | agentFlow D-0 구현, Desk 없음 |

### 2026-12-05, 설계 변경 없음 (TS 서버 경로를 Rust 위치로 교체, 사용자 승인 D3)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§7`·`§7.1`·`§7.2`·`§7.6`·`§10`·`§18.4`·`§20.2`·`§26.1`·`§26.2`·`§26.4`·`§27`·`§27.1`의 삭제된 TS 경로(`invoke.ts`, `routes-table.ts`, `db/client.ts`, `db/schema.ts`, `schema-qa.ts`, `qa/**`)와 Electron 언급을 확인한 Rust 위치(`features/af_cli/cli.rs`, `af-desk-db` 마이그레이션·`migrate.rs`, `qa-not-import-af-invoker`)로 바꿨다. Rust 대응을 찾지 못한 `projector.ts`·`wake.ts`·`test-tamper-gate.ts`는 `[미확인]`으로 표시했고, `§26.5` Vault의 Electron 신뢰 경계는 U6에 따라 문구를 두고 보류 표시만 더했다 | `1c2b7368e`(TS 서버 은퇴)와 `c23a631e8`(Electron 셸 제거) 뒤 구현자가 없는 파일을 찾지 않게 하기 위함. 규칙의 뜻은 바꾸지 않았다 | 문서만 |

### 2026-12-05, 설계 변경 (구독 상태 연동 병렬 af 리뷰 D-0, `afdesk/6`, 사람 결정 H1–H9·Q1·Q2, 이슈 번호는 PR 발행 시 연결)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§15.2`에 `project.config.review_floor?: "single" \| "cross_provider"`와 리뷰 바닥 규칙을 더했다: 사람 전용 동사로만 낮추고, `af start`가 genesis `run.created.review_floor`에 고정하며(없으면 `cross_provider`), 필요한 승인 수는 `single`이면 1, 아니면 `max(min_approvals, 2)`다. V10과 그래프의 `min_approvals`는 그대로다. 같은 프로바이더의 모델 둘·계정 둘은 승인 하나로 센다(H1 (b), H6, Q1 프로젝트 단위) | 구독이 하나인 사용자는 어떤 run도 `run.done`에 닿지 못했다. 독립성 주장을 승인 수 뒤에 숨기지 않고 `single`로 기록하기 위함(`SPEC/notes/af-review-parallel-subscription-aware.md` §3 D1) | agentFlow A-4, Desk D-3 |
| 2 | `§4.5`에 슬롯 실행기(슬롯마다 자식 `af`, 슬롯마다의 게이트 재확인, `PR_SET_PDEATHSIG`, 원장에 쓰지 않음, `review.max_parallel` 이하 동시 실행(af 기본 1), 모든 슬롯이 끝난 뒤 슬롯 번호 순 채택)를, `§13`에 장애점 `review.all_launched`와 `review.between_slots`의 일반화한 뜻을 더했다(H3) | 감독자의 "프로세스당 명령 하나" 전제를 지키면서 리뷰어를 병렬로 돌리고, 원장 바이트가 순차 실행과 같게 하기 위함. 중단 절차의 순서는 바꾸지 않았다. 모델 15(`design/model/src/bin/abort_model.rs`): 1회차 반영 뒤의 수치는 6번 행 | agentFlow A-2, A-6 |
| 3 | `§16.3`에 `af project set --review-floor`(사람만), `af review show --json`(읽기 전용), `af review set`(프로필 `.local.yaml`의 `execution.reviewers`·`review.max_parallel`만 쓴다)을, `§14`에 능력 표지 `afdesk/6`과 그것이 필요한 곳을 더했다(H4, Q2 워크플로별 리뷰어 없음) | 리뷰어 설정을 쓰는 주체를 af 하나로 두고, 앱과 터미널이 같은 선언을 읽게 하기 위함. `af start`의 리뷰어 플래그 거부(§3.4)는 그대로다 | agentFlow A-1, A-3, A-5, Desk D-2, D-3 |
| 4 | `§19` run 행에 `review{floor, required, max_parallel, independence, slots[]}`를 더하고 안정 필드로 분류했다(H2) | 화면의 "이 run에 쓰인 리뷰어"와 단일 리뷰 표지를 설정이 아니라 원장에서 계산한 값으로 보이기 위함 | agentFlow A-5, Desk D-6 |
| 5 | 계약을 바꾸지 않는 결정을 적어 둔다: agy 리뷰어는 범위 밖(H5), 독립 단위가 둘이면 Desk의 동시 실행 수 기본값은 2이고 af 기본값은 1(H7), 쓸 수 있는 리뷰어가 0이어도 "그래도 시작"을 허용(H8), 실제 프로바이더로 병렬 리뷰를 돌리는 확인은 사람이 터미널에서 하고 시험과 CI에 넣지 않는다(H9) | 2026-12-05 사람 결정 | Desk D-2, D-4, D-5 |
| 6 | 리뷰 1회차 반영: `§4.5` 4단계를 같은 프로바이더의 `review-*` 잎 검사로 맞추고, 슬롯 실행기의 `PR_SET_PDEATHSIG(SIGTERM)`가 즉시 종료가 아님을 적고, 채택 직전의 `desired == live` 재확인, 워커 잎 안의 `af continue`는 순차 루프, 고정된 프로필의 근거(`bundle.pinned.profile`, `run_profile`)를 적었다. `§2.1`·`§3.4`의 7단계·`§15.1`에 `run.created.review_floor?`(`single`일 때만 쓴다)를, `§15.2`에 승인 셈의 창(invocation·`sha`·`tree_hash`)을, `§19`에 `independence`가 최근 리뷰 결정 `approve`의 채택 사실에서만 나온다는 것을 적었다. `§14`·`§25.4`에서 `af project set --review-floor`가 그 프로젝트 kit의 `afdesk/6`을 요구하게 했다. `§5.3`·`§16.3`에서 `review set`을 범위 안 거부 대상에 넣고 인자 검사(`--slot` 하나 이상, `--max-parallel` 1 이상 슬롯 수 이하, stack 덮어쓰기에 가려짐, `--project`)를 더했다 | 리뷰 1회차(Opus, Gemini)의 지적: PDEATHSIG를 즉시 종료로 모델링해 I13이 거짓으로 성립했고, 채택 직전 재확인이 검사되지 않았으며, 원장 필드와 kit 요구가 빠져 있었다. 모델 15: 4,547 상태·41,143 전이(`max_parallel` 1: 3,275·28,227), 반례 0, 변이 4/4(I11, I12, I12, I13), 겹침 2 | agentFlow A-2, A-3, A-4, A-5 |
| 7 | 리뷰 2회차 반영: `§4.4`에 `review-*` 잎 영수증의 `provider`(첫 영수증부터)를 더하고, `§4.5` 4단계가 그것으로만 프로바이더를 가리며 알 수 없으면 같은 프로바이더로 본다고 적었다. `§15.2`에 바닥을 읽는 곳의 전부(`review.rs:756`·`:1546`, `next.rs:749`·`:2217`·`:2400` `done_step`, 시작·`doctor`의 문구)와 바뀌지 않는 곳(V10, `review.rs:1569`, `start.rs:2838`)을 적었다. `§16.3`의 `review set`이 고정할 스택마다의 프로필을 쓰고, 쓰기 전에 덮어쓰기와 스택 사이의 `execution` 일치를 본다고 고쳤다 | 리뷰 2회차(Opus, Gemini)의 지적: 잎 이름의 슬롯 번호와 `argv0`로는 프로바이더를 가릴 수 없고, `done_step`이 빠지면 `single` 바닥의 run이 `done`에서 막히며, 첫 스택만 쓰면 여러 스택 저장소에서 `stack_conflict`가 난다. 모델 15는 I13을 가입 순간에 검사해 변이에서 C·L1·L2의 부산물이 없어졌다. 수치는 6번 행과 같다(I13 변이만 41,329 전이) | agentFlow A-2, A-3, A-4 |
| 8 | `§4.5`에 run 단위 리뷰 job 소유(기준 코드의 `review-job`, `review.rs:1472`·`:1578`–`1610`·`:1622`–`1642`, origin/main `53c92c3a`)를 적었다: 소유 파일을 읽을 수 없으면 거부하고, 감독자가 죽은 `review-*` 잎은 `populated 0`까지 비우거나 거부하며, 주인이 죽은 이전 job의 리뷰어 pid 파일(`review.rs:1581`)도 본다. 슬롯 실행기는 게이트 2단계에서 소유를 보고, 거부·인터럽트·잎 정리 실패로 끝난 슬롯이 있으면 남은 슬롯을 띄우지 않는다. 워커 잎 안의 `af continue`는 리뷰어를 띄우지 않고 리뷰 job의 입구에 닿는 모든 길(`Review`, `Blocked(ReviewUnavailable)`, 재시도 시각이 지난 `Blocked(ProviderUnavailable)`)에서 아무것도 쓰지 않고 2(`forbidden_in_leaf`)로 끝난다(`§4.3`, `§4.5`, `§5.3`, `§11`, `§16.8`. 사람 결정 2026-12-05 (가)). 4단계 검사는 심층 방어로 적었다. `review.max_parallel`의 한도를 "주인이 띄운 살아 있는 실행기"와 "run 전체에서 동시에 살아 있는 승인된 리뷰어"로 나눠 적고, 모델 15에 I14를 더했다(H3) | Codex 리뷰(#221, P2): 겹친 `af continue` 둘이 control 잎을 따로 가지면 job 주인마다 따로 세어 `max_parallel: 1`을 넘는다. 1·2회차 리뷰(Gemini, Opus): 감독자가 죽고 리뷰어만 남은 잎이 빠져 있었고, 잎 안 경로는 리뷰어를 `PR_SET_PDEATHSIG` 없이 `setsid`로 띄워(`supervise.rs:4399`–`4409`) 그 손자가 어떤 검사에도 보이지 않는다. 모델 15를 job 주인 둘(하나는 워커 잎 안일 수 있음), 실행기가 죽어도 살아남는 리뷰어, 워커 잎에 남는 리뷰어로 넓혔다. 주인 칸 하나는 그 고아가 남은 동안 다시 쓰지 않는다(다른 칸이 새 주인을 맡는다). 결과: 6,757 상태·61,084 전이(`max_parallel` 1: 2,115·15,167, B가 워커 잎 안: 865·5,247, 그중 `max_parallel` 1: 373·1,869), 반례 0, 변이 10/10(I11, I12, I12, 그리고 I14가 나오는 일곱: 소유 끔, 감독자가 산 이전 잎 검사 끔, 감독자가 죽은 잎 비우기 끔, 2단계 소유 확인 끔, 실패 뒤 계속 띄움 / 워커 잎 안이 리뷰어를 띄우고 소유도 안 적음, 워커 잎 안이 소유를 적고 리뷰어를 띄움. 뒤의 둘은 출력이 `I13, I14`), 겹침 3. 같은 프로바이더 4단계 검사 끔은 상태 공간이 설계와 같아(6,757·61,084) 변이에서 겹침으로 옮겼다. 잎 안 리뷰의 대안 비교와 기준 코드의 빈 곳은 `SPEC/notes/af-review-parallel-subscription-aware.md` §5.4 | agentFlow A-2 |

### 2026-11-28, 설계 결정 (4축 봇 런타임 Phase 1 계약 정합 — Spawner·이벤트 해시·하네스 바인딩 범위·DDL)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§7.1`·`§26.1`에 `server-rs`(`af-desk-server`)를 `§7.1` 요건(`tools.lock.json` `af.path`, `AGENT_FLOW_STATE_ROOT`, `AF_HUMAN_SURFACE=1`, `<home>/af-calls.jsonl`, 기한) 배선 후 단일 `af` spawner로 지정하고 TS `apps/server/src/af/invoke.ts`는 Wave 4 은퇴 기간 레거시 전용으로 한정했다 | `ADR-0006`의 단일 기록자·Wave 4 단독 이관과 단일 코어 `af` 호출기 불변식을 정합하고 이중 spawner 공존을 방지하기 위함 | `server-rs`, Desk `apps/server/src/af/invoke.ts` |
| 2 | `§26.1`과 `P4-BOT-PLATFORM.md` §2.1에 신규 `bot_run_events` 해시 정본을 5-튜플 `JSON.stringify([prevSha256, seq, type, payloadJson, at])` + `bot.*`/`deliverable.*` 이름 공간으로 고정하고, 컷오버 이전 `run.state_changed`(TS 5-튜플)·`run.started`(Rust payload-only) 행의 비재작성 읽기 전용 하위 호환을 명시했다 | 명세(4-튜플)와 TS/Rust 실구현 간 바이트 해시 불일치를 해소하면서 기존 DB 체인 검증을 깨지 않기 위함 | `packages/contracts`, `apps/server/src/bots/runtime/`, `server-rs/crates/af-desk-db/` |
| 3 | `§26.6`과 `P4-BOT-PLATFORM.md` §1.1에서 `HarnessIdSchema`와 `provider_bindings_harness_chk`를 기존 10종 하네스로 유지하고, `opencode`·`omp`·`pi` Phase 1 봇 바인딩 제외(OpenCode·Orca는 설계 참조 전용) 및 코딩 위임 `--provider claude\|codex` 제한을 명시했다 | Phase 1 비코딩 봇 바인딩 표면을 기존 검증 하네스 10종으로 고정하고 설계 참조(OpenCode·Orca)와 코딩 워커 경계를 분리 유지하기 위함 | `packages/contracts/src/bots/schemas.ts`, `apps/server/src/db/schema-p4.ts`, Drizzle migration |

### 2026-11-27, 설계 변경 #166 (ADR-0007: v2 커스텀 워크플로우 phase 조합 선행 계약 — `afdesk/5`)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§2.1`에 `bundle.pinned.graph.definition?: Graph`(`#[serde(default, skip_serializing_if = "Option::is_none")]`, 내장 7종 생략)와 `State::graph()` 재검증·`digest_expanded` 일치 확인(`Blocked::BundleInvalid` fail-closed)·런타임 디스크 YAML 변경 무시·Stage-1 `V12` 내장 보고 `Kind::Approval`(`I5`) vs 커스텀 PR 완료 경계를 추가했다 | `V19` 완화 시 `State::graph()`가 `graph::builtin()`만 조회해 실패하는 런타임 공백을 닫고, 내장 원장 바이트 호환성과 실행 중 그래프 불변성(모델 14 `I4`)을 보장하기 위함 | `agentFlow` `af-core` (`record.rs`, `next.rs`, `graph.rs`) |
| 2 | `§3.4`·`§11`·`§14`·`§23`·`§25.4`에 `af start` 0단계의 엄격 v2 YAML 1.2 + `V01`–`V18`·`V20`–`V21` 사전 검증(`2` `composition_invalid`, Step 0 스냅샷 genesis 직접 핀), `afdesk/5` 자동 갱신 vs `78`(`kit_too_old`/`kit_upgrade_blocked`) 정합, 커스텀 run 대상 전체 relay 동사의 `afdesk/5` 요구, 내장 7종 `afdesk/1..4` 하위 호환 및 강등 전제를 추가했다 | 구 kit의 미지원 커스텀 원장 기록·relay 오동작을 차단(모델 14 `I7`)하고, Step 0→genesis TOCTOU(`I4`)와 `V07`/`V12`/`V14`/`V21` 위반을 원장·제어 원장 기록 전에 거절하기 위함(`design/model/src/bin/custom_workflow_model.rs`: 360 상태, 714 전이, 반례 0, 변이 15/15) | `agentFlow` `af-cli` (`compose.rs`, `start.rs`, `main.rs`, `decl.rs`), `af-install` (`kitjson.rs`) |
| 3 | `§7.2`·`§19`·`§26.1`에 `POST /api/af/start` 거절 HTTP 계약(`composition_invalid` → `422`, `kit_too_old`/`kit_upgrade_blocked` → `409`, 판별 `AfOperationResult.diagnostic`), 커스텀 조합 run의 `actions[].argv`·`AF_HUMAN_SURFACE=1` 표면 중립성, 진단 메타 격리, P4.5 비코딩 워크플로우와의 분리를 명시했다 | `server-rs/` Wave 2 및 `af-shadow-verifier`의 권위 있는 HTTP 계약을 고정하고 코딩 조합 메타의 호스트 분기 입력화 및 TS P4.5 이중 코어화를 방지하기 위함(`docs/adr/0007-openbot-custom-workflow-evaluation.md`) | `agentflow-desk` (`contracts`, `server/af`, `server/routes`, `server-rs` Wave 2) |

### 2026-11-27, 설계 변경 #135 (클라우드 VM 헤드리스 호스트·원격 `af`·모바일 QA 분리, DS-0)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§3.1`·`§3.11`·`§5.3`의 (3)·`§11`에 `af remote add/list/remove`와 `af --remote`(자식 실행, POSIX argv 인용, 지원 동사 15종, 종료 코드 `75` `remote_unreachable`, 로컬 주체 판정 선행·범위 안 `remote_from_scope`, pty 규칙, 환경 비전달, 대상 고정 멱등성)를 추가했다 | UD7에 따라 원격 `af` 호출을 core의 얇은 전달 경로 하나로 고정하고 SSH 경유 권한 상승과 130/255 오판정을 막기 위함 | DS-0, CD-1, EV-1 |
| 2 | `§4.1`·`§6.6`·`§24`와 `M4.md` K16에 헤드리스 호스트의 systemd 배치(linger 사용자 매니저, `afdesk-root.service`, user 유닛 `afdesk-server`·`afdesk-runner`·`afdesk-reconcile-all.timer`, 시스템 유닛 `afdesk-bootguard.service`, user 유닛·SSH 세션 양쪽 등급 A)와 상시 조정 타이머(`10초`, `AccuracySec=1s`, 격리 미실행)를 추가했다 | 서버·클라이언트 없이도 재부팅·프로세스 사망 뒤 취소가 수렴하도록 F2 진행 가정을 채우고(모델 12 `remote_no_vm_timer`), root 실행 없이 등급 A를 보장하기 위함 | DS-0, PF-0, CD-2, EV-1 |
| 3 | `§7`·`§7.1`·`§7.2`·`§7.6`·`§8`과 `DESIGN.md` §0.5 UD2·§0.6 T9/T10·§0.8·§3.4·§9.2 G9에 G9 부분 개정(진입별 4종 접근표, `ssh-attach` 기기 세션, Serve 복원), `publish` 전용 Git 자격 주입(K3), 모델 12 화면 표시 규칙(띠 5종, "미접수" 미확정, `pending: intent_durability`, 취소 대상 고정), 네이티브 데스크톱 클라이언트 목표(Rust + GPUI `experiments/desk-gpui`, `ssh-attach`·모델 12·`zero-local-af` 계약 유지), UD2 재결정 및 "상시 운영 VM" 항목을 반영했다 | 네트워크 단절·전원 장애에서도 화면이 표지의 효력과 내구 접수를 정직하게 구분하고(모델 12: 4,588 상태, 반례 0, 변이 10/10), 설치 토큰·Git 자격·LAN 표면을 노출하지 않기 위함 | DS-0, CT-1, CD-4, CD-5, CD-6, CD-7, CD-8, EV-1 |
| 4 | `§26.4`에 재해 복구 사본(EBS 스냅숏)과 Desk 백업(`VACUUM INTO`) 구분, 결속(`binding.json`)·부팅 가드 모드(`normal`·`boot-hold`·`quarantine`·`adopting`), `boot-hold` 기동 허용 목록, `codeden host adopt`와 QA·자격·세션 정화 항목을 추가했다 | 복원 VM과 원본 VM의 동시 기동·자동 재개를 마운트와 모드로 차단하고 복원 후 안전 정화를 원자적으로 보장하기 위함 | DS-0, CD-2, CD-3, CD-6, BK-1, EV-3 |
| 5 | `§27` "모바일 QA"를 신설해 `qa_*` 단일 코어 비침범(`no-af-import-from-qa`), 사람 전용 승인·`qa:node` 인증, 빌드·설치본 해시 결속, 판정 정의, 임대·저널·취소 규칙(모델 13: 202 상태, 반례 0, 변이 9/9), 증거 저장·용량 하한 계약을 고정했다 | 모바일 QA를 `af` 원장·중단에서 분리하면서도 빌드 위변조·중복 실행·결과 덮어쓰기·디스크 고갈을 모델과 계약으로 봉쇄하기 위함 | DS-0, CT-1, LN-1, QA-0–QA-7, EV-2, EV-4 |

### 2026-11-27, 설계 변경 (`ADR-0005` `DC1`–`DC5`: 단일 제품 IA·지속 대화·L0 행동 단위 승인·다중 프로젝트 봇/스킬·홈 직접 전달·표시 언어 경계)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§20.2`·`§26.1`·`§26.4`와 `P4-BOT-PLATFORM.md` §2.1에 지속 대화 식별자·메시지·재전송 방지 키·원본 작업 참조의 `<home>/agentflow.db` 단일 Drizzle 보존과 평문 응답의 메시지 종결(`bot_run`·산출물 행·`deliverable.sealed`·`required = 0` 가짜 보고서 금지, 코딩 상태 사본 금지)을 명시했다(`DC1`) | 채팅 입력마다 단발 `bot_run`과 가짜 `research_report` 봉인이 생성되는 구조 결함을 닫고 지속 대화와 공식 산출물 경계를 고정하기 위함(`docs/adr/0005-unified-product-ia-conversational-bots-and-invisible-core.md` §5.1) | Desk `packages/contracts`, `apps/server/src/db/`, `apps/server/src/bots/runtime/`, `P0` |
| 2 | `§26.1`–`§26.3`, `P4-BOT-PLATFORM.md` §1.4, `ADR-0004` §2.1·§2.3에 L0의 모델 호출 일괄 선차단 폐기와 제안 도구별 닫힌 `ActionClass`·`decide()` 적용, `WAITING_APPROVAL` 1회 CAS 소비 후 실행 재개, `estop`·일시정지·`policy_epoch`·출처 제약의 턴·도구 양쪽 적용 및 팩 설치 불변식 보존을 명시했다(`DC2`) | L0 기본 팩이 인사에도 막히고 승인 후 실행이 재개되지 않는 결함을 해소하면서 팩 설치 fail-closed 불변식과 단일 코어 경계를 유지하기 위함(`abort_model.py`·`gates_model.py` 변경 0, 반례 0) | Desk `apps/server/src/bots/{runtime,policy}/`, `apps/server/src/routes/bots.ts`, `P0` |
| 3 | `§25.1`·`§26.1`·`§26.5`와 `P4-BOT-PLATFORM.md` §1.3에 봇·기본 스킬 핀의 다중 프로젝트 재사용(`bots`·`bot_skills` `project_id` 미추가), 호출별 대상 해석, 호스트 읽기 전용 발견 도구(`list_registered_projects`·`inspect_project_status`·`read_project_file`) 및 목록 조회·파일 열람·코딩 위임 3축 권한 분리를 명시했다(`DC3`) | 봇·스킬 화면의 전역/프로젝트 범위 선택을 제거하고 등록 프로젝트 변경을 재시작·스킬 복제 없이 안전하게 반영하기 위함 | Desk `apps/server/src/bots/`, `apps/server/src/services/projects/`, `P0` |
| 4 | `§18.4`와 `M3.md` C21에 홈에서 사용자가 특정 프로젝트에 직접 맡긴 원문의 `wakeRole`(`provenance: user`, 원래 홈 대화 위치 보존) 경로를 추가하고, 기존 `message_pm` `noSpawn`·공유 턴 상한 3·취소 origin 보호를 유지하며 C21 노출 도구를 실제 4종(`get_all_status`, `message_pm`, `list_bots`, `dispatch_bot`)으로 정합했다(`DC4`) | 홈 제자리 응답과 꺼진 PM 직접 기동 권한을 사용자 원문 경로에만 부여하고 `M3.md` 도구 명세를 현행 적합성 시험(`tools-list.test.ts`)과 일치시키기 위함 | Desk `apps/server/src/services/orchestration/`, `apps/server/src/mcp/tools/orchestrator/`, `P0`·`P1` |
| 5 | `ADR-0003` 원칙 2·5와 `ADR-0004` §2.1에 기본 화면의 평문 한국어 행동·대상·영향 표시, 프로토콜 식별자·해시·원문 영수증의 `진단` 서랍·기술 원문 격리, `PR`·`CI`·`Diff`·`머지` 및 고정 탭명 `작업 · PR` 유지, 저장 `SOUL`·팩 해시·`policy_epoch` 불변을 반영했다(`DC5`) | 기본 UI와 서버 요약에서 `af`·`run.done`·`L0–L3`·`no_git_sha` 등 내부 코어 용어 노출을 차단하면서 진단 근거와 플랫폼 공통 라벨 정합을 유지하기 위함 | Desk `apps/web`, `apps/server`, `mobile/android`, `mobile/ios`, `P0`·`P1` |

### 2026-11-26, 설계 변경 (원격 HTTPS API 키 프로바이더·`http-media`·비동기 미디어 실행 경계 소유자 승인 #1–#5)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§26.6`을 신설하고 `P4-BOT-PLATFORM.md` §1.1을 개정해 원격 HTTPS API 키 프로바이더(`openai-compat`, `http-media`, `http-media` 전용 `adapter`), 소유자 허용 호스트(`settings.providers.httpEndpointHosts`, loopback + 공인 HTTPS 전용, LAN·mDNS·Tailscale 제외), OS 키체인 `vault:provider.<slug>.apiKey` 시크릿 결속(`SecretKey` 불변 + `ProviderSecretKey`/`AnySecretKey`), `RouteLane` `"bot_media"`(`RouteSlot` 불변)를 명시했다 | 비코딩 봇이 로컬 CLI·로컬 엔드포인트 외에 원격 OpenAI 호환 API와 HTTP 미디어 프로바이더를 안전하게 호출할 수 있도록 `afScope`·시크릿·송신 경계를 계약으로 고정하기 위함 | Desk `packages/contracts`, `packages/providers`, `apps/server`, `P4-1`, `P4-2`, `P4-5` |
| 2 | `§26.6`과 `P4-BOT-PLATFORM.md` §1.1에 봇 누적 예산 상한, 큐 기반 비동기 영상 스텝의 파이프라인 꼬리 제한(동기 이미지는 중간 허용), `poll failed`의 `uncertain` 유지(사람 승인 대기), 미디어 다운로드 최대 `256 MiB`(`268,435,456` B), 비동기 작업 최대 기한 `30분`(`1,800,000` ms)을 고정했다 | 유료 원격 미디어 작업의 중복 과금·메모리 폭주·무한 폴링을 막고 `I4`·`I8`·`I9` 불변식을 유지하기 위함 | Desk `packages/contracts/src/bots/media.ts`, `apps/server/src/bots/`, `apps/server/src/security/` |

### 2026-11-26, 설계 변경 (라우팅·PM `propose_code`·리뷰어 우선순위·macOS pgroup 경계 승인 개정)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§15.2`에 프로젝트 프로필 `execution.reviewers` 슬롯의 명시적 `model`/`effort`가 상속된 워커 `exec_args`의 `--model`/`-m`/`--effort`(또는 `-c model_reasoning_effort=...`)보다 우선함을 명시했다(`2-A`) | 동일 프로바이더 워커의 프리셋 `exec_args`가 리뷰어 슬롯에 명시된 모델·추론 강도를 덮어쓰는 충돌을 해소하기 위함 | Core `af-review`/`af-cli`, Desk `M2` K27 |
| 2 | `§18.1`에 macOS 등 cgroup 없는 호스트의 종료 보장은 같은 프로세스 그룹(pgroup)까지이며 보안 경계는 정책(읽기 전용 + `afScope`)임을 명시했다 | 비-Linux 등급 C·D 호스트의 프로세스 종료 한계와 정책 기반 보안 경계를 계약 정본에 명확히 고정하기 위함 | Desk `launcher.ts`, `M4` |
| 3 | `§18.4` 표에 PM 전용 영구 읽기 전용 도구 `propose_code`(`user` 출처 전용, 영구 `readOnly: true`, 원장·워크트리·카드 미생성, `af` 호출 0, `af` 워크트리 경로 거부)를 추가했다(`1-B`) | 스코프 없는 프로바이더(`agy` 등)를 포함한 읽기 전용 코드 제안 경로를 `start_session`과 분리해 `af` 실행 경계를 유지하기 위함 | Desk `mcp/tools/pm/propose.ts`, `launcher.ts`, `session-service.ts` |

### 2026-11-25, 설계 변경 Track 1.1 (P5 소유자 승인 계약 정합 `C-1`·`C-3`·`C-4`, `docs/adr/0002-deletable-harness-working-bots-and-rust-core.md`)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§9`·`§20.2`·`§26.4`의 Desk 서버 물리 DB 참조를 `<home>/agentflow.db`(레거시 계약 명칭 `desk.db` 및 `codeden.db` 읽기·백업 복원 호환 유지)와 `<home>/desk.server.lock` 커널/PID 상호배제 잠금으로 정합했다(`C-1`) | 실제 클린 슬레이트 홈 전환(`~/.agentflow-desk/agentflow.db`) 및 백업·복원 호환과 계약 문구를 일치시키고 상호배제 경계를 명확히 하기 위함 | Desk `paths.ts`, `backup/`, `P5` |
| 2 | `§18.1`에 cgroups v2가 없는 비-Linux 등급 C·D 호스트의 Orchestrator·PM 역할 세션이 호스트 출처·origin 격리(`§18.4`)로 실행됨을 명시했다(`C-3`; Linux cgroups v2 및 `claude\|codex` 코딩 워커 스코프 불변) | macOS Darwin 등 비-Linux 등급 C·D 호스트의 역할 세션 실행 경로를 비공식 우회 대신 소유자 승인 계약 예외로 고정하기 위함 | Desk `pm-af.ts`, `launcher.ts`, `M4` |
| 3 | `§19`에 `af`가 권위 있는 backoff deadline을 내보내기 전까지 `waiting.since`를 호스트 진행 루프의 `provider_backoff` 재시도 임시 폴백으로만 허용함을 명시했다(`C-4`) | 기존 `progress-loop.ts`의 `provider_backoff` 재시도 가드와 `§19` 진단 필드 분류 간 충돌을 임시 예외로 닫고 사람 대기·예산·중단의 자동 재개 금지를 유지하기 위함 | Desk `progress-loop.ts`, `M2` |

### 2026-11-25, 설계 변경 Wave 0.2 (P4 비코딩 봇 플랫폼 경계 `F-01`·`M-05`·`M-07` 및 `watch` 커서·백오프 `M-11`, 이슈 번호는 PR 발행 시 연결)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§26`을 신설하고 `§2.1`·`§9`·`§20.2`에서 연결해 (a) 코딩 실행 완료는 오직 `af` 원장의 `run.done`뿐이고 Desk TS는 `invoke.ts` CLI 출력만 소비하며, (b) 비코딩 Desk 봇 산출물 영수증은 정본 이벤트 `deliverable.sealed`(`SEALED`)이며 `af` 게이트·코딩 `DONE`으로 투영될 수 없음을 고정했다(`F-01`, `M-01`, `M-02`, `M-03`, `M-04`, `M-06`, `M-08`). 정본 명세 `design/SPEC/P4-BOT-PLATFORM.md`를 추가해 초기 설계 가정 `A-1`–`A-9`를 저장소 실사와 정합했다 | 3-모델 구조 검증(`F-01`, `M-01..M-06`)에서 P4-2의 `deliverable.sealed`/해시 체인 FSM과 `AGENTS.md` §3 `run.done` 단일성 및 `AfRunReceipt` 스키마·해시 경계가 규범 문서에 빠져 있던 공백을 `IMPLEMENTER-GUIDE.md` §8 절차로 닫기 위함 | `P4-1`, `P4-2`, `P4-3`, `P4-4`, `P4-5`, `P4-6`, `P4-7`, `P4-8` |
| 2 | `§26.3`에 Desk 봇 `estop`이 Desk 봇 도메인(턴·루틴·위임 대기·게이트)만 정지하고 진행 중 코딩 `af` run에 `af abort`를 호출하지 않음을 명시(`M-07`)하고, 재기동 시 `desk_flags.estop`/`estop_epoch` fail-closed 재수화 및 `HarnessGate`/`CredentialBroker` 토큰 무효화(`F-05`), Core 모델·계약 선행 개정 전 `control-plane/fenced-lease`·`oob-control-queue` 배선 금지(`F-06`)를 고정했다 | `af-delegation.ts`의 `estop()`이 코딩 `af` 취소를 호출하는 경계 침범(`M-07`)과 재시작 우회(`F-05`) 및 `abort_model.py` 밖의 OOB abort 큐잉(`F-06`)을 차단하기 위함(`abort_model.py` 변이 38/38·`gates_model.py` 변이 34/34, 반례 0, 모델 diff 0) | `P4-5`, `P4-6`, Desk `control-plane` |
| 3 | `§26.4`·`§26.5`에 봇 테이블의 Drizzle 단일 마이그레이션(`F-04`), 온라인 `VACUUM INTO` 백업·쿠키 제외(`F-26`), 서버 종료·선행 `wal_checkpoint(TRUNCATE)`·동일 파일시스템 스테이징 기반 `<home>/desk.db` 5항목 원자적 정화(`M-05`), Electron Main 키 보관·정적 `VaultAadBinding`·`InputArbiter` 부팅 `"none"`·필수 `liveBoxes`/`dpr`·전 플랫폼 재귀 `.git`/`.agent-flow` 보호(`F-09`, `F-17`, `M-12`, `M-13`)를 명시했다 | 복원 시 JSON sidecar만 정화하고 `desk.db` 원본을 복사하던 결함(`M-05`), 복원 시 `estop` 해제 위험, `VaultCrypto` AAD 불일치(`F-09`), raw DDL 분산(`F-04`)을 계약 차원에서 봉쇄하기 위함 | `P4-1`, `P4-2`, `P4-4`, `P4-7`, `P4-8` |
| 4 | `§10`(`watch`의 줄)을 개정해 `af status --watch --events [--since-seq <u64>] [--cursor <v1:...>]`의 영속 위치 기반 단조 커서 인계(미지정 시 하위 호환, `--cursor` 우선, 잘못된 커서 종료 코드 `2`)와 호스트 `projector.ts`의 상호 배타적 회전 규칙(진전·3,600초 시간 만료 시 즉시 재시작; 무진전·3,600초 미만 종료 코드 1이면 첫 회부터 `1,000 ms`→`60,000 ms` 지수 백오프)을 고정했다(`M-11`) | 누적 1,000줄 초과 시 커서 없는 `watch.rs` 종료 코드 1과 `projector.ts`의 `0ms` 즉시 재기동이 결합해 발생하던 무한 CPU 스핀 루프(`M-11`)를 N=20–50 확장 전에 해소하기 위함 | Core `watch.rs`, Desk `projector.ts` |

### 2026-11-21, 설계 변경 #66 (`§2.3` 취소 의사 표지와 commit gate 본문 복원)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§2.3` 본문에 덮여 있던 `§23` 문단(`설치본은 진입 실행 파일...`)을 걷어 내고 v6.1(`2517769`) 원문에 7판 변경(`M0.md:342`, `:679`, `:687`, `:692`, `DESIGN.md:158`, `:1672`, `:1677`)인 gate 안의 디렉터리 `fsync` 접수 시점, `fsync` 실패 시 종료 코드 4(`pending: intent_durability`), 모든 등급(A·C·D) gate 필수·미확보 시 종료 코드 3, `by` 주체 종류만 기록을 반영해 복원했다(새 규칙 추가 없음) | v7(`89f1a38`)부터 `§2.3` 본문이 `§23` 본문으로 덮여 표지 형식·공개 절차·`commit.gate`·승자 규칙이 계약 정본에서 빠져 있던 정의 유실 해소(이슈 #66, `IMPLEMENTER-GUIDE.md` §8 절차) | K6(#8), K5(#7), K3(#5), K9(#11) |

### 2026-11-21, 설계 변경 #65 (Option C: `DC-1a` M0 동사 게이트 / `DC-1b` M7 러너 격리)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §5.3에 범위 안(`WorkerLeaf`, `ControlOrTaskLeaf`, `RoleScope`, `StartScope`, `Error`) 14종 pin 쓰기 동사(`--dry-run`, 인자 없는 `af skill` `Verb::Pick` 포함) 사전 `relay` 거부 규칙, 9종 읽기 동사 허용, `skill_apply`/`stack_apply` `ready()` `!= Principal::Human` 조임, `classify_scope()` cgroup 모양 fail-closed `Error` 보강을 추가했다(`DC-1a`) | 범위 안 호출자가 staging·apply·source 동사로 다음 run의 `T`를 바꾸거나 `scope.json` 누락 시 `Human`으로 떨어지는 틈을 막기 위함(모델 11 `pin_verb_guard`, `apply_human_only`, `error_fail_closed`) | K3(#5), K9(#11) |
| 2 | §11에 `forbidden_in_leaf`·`forbidden_role`을 등재하고 §16.8·§25.5를 §11에 연결했다. §13에 `AF_TEST_DISABLE` 플래그 `pin_verb_guard`, `apply_human_only`를 추가했다 | `afdesk/1` M0 계약 범위(§1–§6, §8, §11–§14) 안에서 두 거부 코드와 단일 장치 격리 시험을 정의하기 위함 | K3(#5), K9(#11) |
| 3 | §0 "그 밖"과 §5.4·§18.1에 같은 OS UID 프로세스의 직접 파일 쓰기 차단(`DC-1b`)과 `*-staging.*` 하위 디렉터리 분리를 **M7 러너 격리(`G7`)** 범위로 적고, 그때까지 M7 자기 개선 루프의 `staged` 이상 승격 경로를 켜지 않는다고 명시했다 | `colima` `kernel.apparmor_restrict_unprivileged_userns=1` 환경의 userns 불가, Landlock 조상 동결(`$HOME`·`.git`·`<leader>`·`<state>`), `role-pm`의 `control.jsonl`과 `*-staging.*` 동일 디렉터리 충돌(이슈 #65, Option C) | K2(#4 문서), M2 K21(#37 참고), M7(`G7`) |

### 2026-12-01, 설계 결정 (managed 사용자 계층 스킬 동기화 P1, #178)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §5.3에 `skill user put\|remove\|trust-key add\|remove`의 범위 안 거부와 범위 밖 주체 규칙(`put`·`remove`는 `Human`·`Ci`, `trust-key`는 사람만, `put`은 모든 주체에 서명 필수)을 더했다 | ADR-0010 §2.5.5가 정한 Desk→core 동사의 거부 목록을 코어 설계 정본 §32.x `feat/178-managed-user-skills` 7과 맞추기 위함 | `server-rs/crates/af-skills-sync`, `server-rs/crates/af-desk-server` |
| 2 | §7.6 접근표에 `desk-skills` 옵트인 루프백 수신 주소·토큰 행을 더했다 | 동기화기가 읽는 서버의 인증과 노출 범위를 접근표에 고정하기 위함(ADR-0010 §2.7) | `server-rs/crates/af-skills-mcp`, `server-rs/crates/af-skills-sync` |
| 3 | §7.1에 Desk→`af` 스킬 동기화 호출(`skill user put\|remove`는 `human` 없음, `trust-key add`는 `human: true`)과 B 장치의 끄는 방법(새 스위치 없음)을 더했다 | 호출기 한 파일 규칙(IMPLEMENTER-GUIDE §3의 8)과 §13 비활성화 스위치 목록 불변을 지키면서 새 호출의 표면 표지를 적기 위함 | `server-rs/crates/af-desk-server` |

### 2026-12-05, 설계 결정 (구독 로그인 프로바이더의 소유자 전용 실행, ADR-0028, 사람 결정 5, 이슈 번호는 PR 발행 시 연결)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §26.7을 더했다: Desk가 띄우는 구독 로그인 프로바이더 턴은 소유자가 시작한 요청에서만 실행하고, 계정 자동 전환을 하지 않는다. `agy`는 실행 파일을 공식 인터페이스로만 부르고 자격 증명을 읽지 않으며 응답 글로 다음 실행을 정하지 않는다. 실행 방식을 `agy`로 한정하고 `af` 워커 규칙(§3.4, §5.3)을 범위에서 뺀 것은 결정 5 범위 정합이다(`claude`, `codex`는 응답 태그 경로로 돈다, ADR-0011) | Antigravity 추가 약관 6절이 금지한 이용권 공유, 자격 증명의 런타임 밖 사용, 모델 프록시를 코드와 시험으로 확인할 수 있는 계약으로 두기 위함(`SPEC/notes/agy-integration-tos-2026-12.md` §8) | `server-rs/crates/af-desk-server`, `server-rs/crates/af-desk-db` |
| 2 | §26 결정 카드 5항에 `file_not_found`·`line_out_of_range` 코드를, 10항에 세 경로의 `file_line` 실재 검증·세션 `genuiBlocks`·A2UI 템플릿을 더했다(`dc3`, #616, 2026-12-09) | 세션 인라인 결정 블록이 코어 정규화를 거치지 않았고(`w7c_tier1_e2e.rs:1181-1213`) `file_line`은 형식만 검사했다(`decision_evidence.rs:478`). 소유자가 생성 시 검증안과 A2UI 선택 화면을 승인했다 | `dc3-core`, `dc3-gpui`, `dc3-web`, `dc3-android`, `dc3-ios` |
| 3 | §26.8 2항에 근거 종류 `conversation_ref`를, 5항에 `quote_not_found` 코드를, 11항에 대화 인용 원문 대조 규칙(사람이 쓴 메시지만, 형식 규칙, 순서, Class B 끔, 퍼지 묘비, 고정 안내 문구)을, 12항에 선택 지표 저장을 더했다(`dc4`, #618, 2026-12-09) | 결정 카드 근거가 대화 맥락(사용자가 말한 요구·제약)을 가리킬 방법이 없었고, 형식만 확인하는 근거로는 위조 인용을 막을 수 없었다. 소유자가 `messageId` 선택(D2), 안내 문구 변경, 기준선 대기 없는 지침 변경(G-a)을 확정했다(2026-12-09). 지침 변경(G-a)과 회귀 세트는 코드·시험 변경이라 이 문서의 계약 항목에는 없고 `dc4` 노트 §3·§6에 있다 | `dc4-db`, `dc4-core-ref`, `dc4-core-metrics`, `dc4-gpui`, `dc4-web`, `dc4-android`, `dc4-ios` |
| 4 | §26.8 11항의 저장 규칙(호스트 저장 모드 검증과 클라이언트 공통)을 "`quote`가 비어 있지 않으면"에서 "정리한 `quote`가 비어 있지 않으면"으로 좁혔다. 정리는 Cc와 `is_bidi_or_invisible_control` 목록(U+061C, U+200B–U+200F, U+2028–U+202E, U+2060, U+2066–U+2069, U+FEFF, U+E0000–U+E007F)을 지운 뒤 앞뒤 `White_Space`를 trim하는 순서이며 호스트 저장 유효 인용과 묘비에서는 항등이다. 칩은 정리한 문자열을 보인다. 교차 확인 `conv:` 참조는 `대화 인용`·`삭제된 인용`으로 표시한다(표시 문자열 기준 중복 제거, `dc4`, #618, 2026-12-09) | 클라이언트 구현 리뷰에서 숨김 문자만 든 인용(U+200B·U+FEFF·BEL·RLO)의 판정이 네 클라이언트마다 갈렸고(웹 `trim`, iOS `whitespacesAndNewlines`, Rust `trim`, Android `cleanText`) 유효로 남은 인용이 빈 칩으로 그려졌다. 서버 저장 검증기는 `conversation_ref`를 무조건 통과시켰다(`_ => true`). 공용 픽스처 `03`에 24건을 두어 고정했다 | `dc4-core-ref`, `dc4-gpui`, `dc4-web`, `dc4-android`, `dc4-ios`, `dc4-e2e-gpui`, `dc4-e2e-web`, `dc4-e2e-ios`, `dc4-e2e-android` |
### 2026-12-26, 설계 보강 (`§20.2` 세션 CLI 고아 추적·재시작 회수·`previous_cli_unverified`, #3258, PR #3503)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§20.2`에 `session_cli_processes` 고아 CLI 추적, 기록 실패 fail-closed 정리, 재시작 회수(`TERM`→리더 종료 후 잔존 비-좀비 그룹원 대기→`KILL`), `409 previous_cli_unverified` 차단(같은 턴 재시도·전환·페일오버 포함), 큐 드레인 대기의 일시 DB 오류 백오프 재시도 규칙을 추가했다 | `PR #3503` R1 리뷰에서 리더 종료 후 잔존 자식 누락, 기록 실패 fail-open, 같은 턴 내 재시도·페일오버 우회, 일시 DB 오류 시 대기 작업 조기 종료 공백이 확인됐다 | `af-qa-node`, `af-desk-db`, `af-desk-server` |

### 2026-12-26, 설계 보강 (`§26.7` `provider.model_telemetry` 선택적 단계별 지연·호출 식별자, D18 P2)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §26.7 `provider.model_telemetry`에 선택적 가산 필드 `invocationId`·`parentInvocationId`·`latency`(`queueWaitMs`, `workspaceWaitMs`, `promptAssemblyMs`, `spawnMs`, `firstOutputMs`, `executionMs`, `totalMs`)를 명시했다(D18 P2, 2026-12-26) | 기존 이벤트 스키마와 요청/관측 모델 분리 규칙을 깨지 않으면서 단계별 지연을 사후 체크포인트 이전 동일 경계로 측정하고 호출 식별자와 연결하기 위함 | `af-desk-server` |

### 2026-12-25 · #3192 끊긴 휴대폰의 줄 선 말 멈추기

§7.4와 §7.6에 멈춘 말(`held`)을 더하고 §20.2에 확인함 알림을 더했다. 휴대폰 연결을 끊거나 권한을 줄였을 때 그 휴대폰의 남은 예약을 어떻게 할지 정해져 있지 않았다. 이제 멈춰 두고 소유자만 보내거나 지우며, 확인함에 대화마다 한 줄을 올린다. 멈춘 말이 있는 대화와 그 프로젝트는 보관을 막는다. 소유자가 2026-12-25에 정했다(`#3192`).

### 2026-12-25 · #3224 AI가 만든 결과물을 대화에 묶기

§7.4, §20.2, §28에 대화의 결과물을 더했다. 이전에는 AI가 만든 문서와 표가 등록되지 않았고 `threadId`·`itemId`가 늘 비었다. 이제 턴이 만든 문서형 파일을 서버가 등록한다. 옛 자료는 빈 채로 둔다.

### 2026-12-27 · #3223 직접 확인 결과 저장

§59를 더하고 §7.6, §20.2, §28을 맞췄다. 이전에는 사람이 확인한 결과를 저장할 곳이 없었다. 이제 대화마다 확인 목록과 결과를 남기고, 코드가 바뀌면 옛 결과로 알린다. 완료 판정은 바뀌지 않는다.

### 2026-12-27 · #2421 (`D27-Server #2`) 직접 API 봇 외부 MCP 도구 실행 동등성

§26.6에 직접 API 3종 런타임(`anthropic-messages`, `openai-responses`, `google-generate-content`)의 외부 MCP 준비·발견(`tools/list`)·호출(`tools/call`) 동등성 규칙을 더했다. R1·R2 듀얼 리뷰를 반영해 `effective_autonomy` + `clamp_bot_turn_with_policy`, 비대화형 `read_only` 외부 MCP 전용 노출(변경형 미광고·미실행), `ask` 판정 고아 승인 행 차단, 절단 없는 전체 설명 + 정규화 `inputSchema` 기반 `toolManifestSha256` fail-closed 검증(누락·`NULL` 시 재시험 요구, 정화·상한 적용 전 대조), 단일 패스 최장 우선 Vault 비밀값 마스킹(JSON 구조 키워드·불리언 보호, 키 내부 비밀값 시 차단), 이진 탐색 `isError` 절단, Google `parametersJsonSchema`·OpenAI `"strict": false`, stdio 프로세스 그룹 회수 및 바이트 상한 읽기, HTTP `notifications/initialized` 오류 전파·JSON-RPC `id` 검증·HTTPS `--max-time 15`, 턴 중 설치 철회(`mcp_install_revoked`), `tainted` 전파, 마지막 라운드 도구 미실행, 전체 도구 수 상한(`64`), `invalid_args` 도구 오류 반환을 명시했다. 직접 API 런타임 표지 3종은 실호출 검증 전까지 기본 `disabled`를 유지한다.

### 2026-12-27 · D28-C4 PR 피드백 확인함 1클릭 수정 턴

§28에 `POST /api/inbox/:id/pr-feedback/fix` 계약을 더했다. PR 피드백 도착 시 무인 자동 실행은 금지하고, 인증된 사람이 눌렀을 때만 중복 방지·외부 데이터 격리·권한 검증을 거쳐 수정 턴을 보낸다. 프롬프트 조립 헬퍼는 Class B(`session_pr_feedback::fix_turn`, `AFDESK_B_OFF=1` 시 `503 capability_unavailable`)로 격리했다.

### 2026-12-27 · #2616 / #2808 프로젝트 제한 모바일 인박스 차단 및 오라클 제거

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§20.3`에 프로젝트 제한 모바일 토큰(`allowed_project_ids` 비어 있지 않음)이 타 프로젝트·`project_id` 빈 문자열/`NULL`·타 프로젝트 세션 연결 DB 인박스를 읽기·쓰기·`/api/snapshot`·`/api/activity`·WS `inbox`/`inbox.*`에서 모두 제외하고, `GET /api/inbox/:id`·`resolve`·`retry`에서 `404 inbox_item_not_found`로 바이트 동일하게 숨기며 `dismiss`/`restore`에서 건너뛰는 규칙을 명시했다. 소유자·제한 없는 모바일의 `GET /api/inbox/:id` 부재 응답은 기존 `404 inbox_not_found`를 유지하고, `POST /api/sessions/:id/respond`의 프로젝트 없는 세션 응답(`#2761`)과 `mobile:readonly`의 쓰기 `403`·읽기 범위 필터링 경계를 명확히 적었다 | 소유자 위임 정책 결정(`#2616`, `#2808`)에 따라 프로젝트 제한 모바일이 프로젝트 없는 인박스와 타 프로젝트 세션 연결 인박스의 존재·상태를 보거나 바꿀 수 없게 막고, R1 듀얼 리뷰에서 확인된 WS 교차 세션 누출과 소유자/무제한 모바일 오류 코드 변경을 함께 바로잡기 위함 | `af-desk-db-core`, `af-desk-db-base`, `af-desk-db`, `af-desk-server` |
### 2026-12-27 · 소유자 옵트인 N-계정 자동 순환 개정 (`B9-optin`, 옵션 A)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§26.7`과 `ADR-0028`에 `#1982` 기본 전면 금지·구형 설정 무효화를 그대로 유지한 채, 모든 유효한 정규 제공자 키에 적용되는 소유자 전용 명시 옵트인 필드(`ownerAutoRotate`, 기본 `false`, `AFDESK_B_OFF=1` 즉시 차단; `proactiveSwitchRemainingPct: 1..=50 \| null`; `backupAccountIds` 선택 우선순위 + 빈 목록 시 불변 ID 라운드 로빈 커서), `AccountFailureClass::BillingInactive` + 2회 관측 소프트 강등 확인(`BillingDowngradeTracker`) + 클라이언트 전역 차단 서킷 브레이커, 부작용 0건 턴 내 재시도 가드, `ownerAutoRotate == true` 시 `2 → 1` 우아한 폴백 및 `N → 0` 정직한 중단 규칙(`B9-optin`)을 추가하고 3종 형식 모델(`failover_model`, `session_failover_model`, `policy_model`)을 갱신했다 | 구형 `autoSwitchOnLimit`의 암묵 활성화를 영구 차단하면서, 소유자가 직접 승인하고 격리·신원을 검증한 복수 구독 계정 환경에서만 N-제공자 확장 가능한 안전한 자동 순환을 삭제 가능한 Class B(`B9-optin`) 경계로 제공하기 위함 | `af-desk-db-base`, `af-desk-server`, `design/model` |

### 2026-12-27 · #3254 서버 공장 자동 수정 루프와 항목 응답 정합

§7.7과 §51.1을 갱신했다. (1) 서명된 리뷰 이력·체크포인트가 현재 PR·`head_sha`·실제 `git merge-base <base> <head>`와 맞으면 패스 증명 삭제·CI 실패 상태에서도 `changes_requested`/`human_review_required`를 판정하고, 낡은 거절이나 이력 검증 오류는 `lastError`에 남긴 채 패스 증명 경로로 떨어지지 않는다(서버 게이트 manifest와의 불일치 비교 제거). (2) `revise_requested`가 경로·메시지를 가리고 태그·줄바꿈을 중화한 리뷰 지적 사항(`<= 4,000`자)과 이전 PR을 `reviseFeedback`으로 저장해 다음 `StartRequest`에 싣고, `previousPrs`/`previousRuns`로 `maxOpenPrs`(종결·보류 항목의 열린 `previousPrs` 포함, 재수정 면제는 `reviseFeedback`+자신의 열린 이전 PR 조건) 및 `Building`·`Verifying`·`Ready`·`Queued` 누적 `itemBudgetUsd`를 계산한다(수동 `Retry`도 이전 run/PR을 기록하고 `reviseFeedback`을 비운다). (3) 일시 정지(`daily_budget`·`failures`·`regression`) 중에도 상한 도달·`human_review_required`는 즉시 `held(needs_human)`로 올리고, 잔여 횟수가 있는 `Ready` 항목은 `Rereview`로 내린다. (4) `admit`·`retry`·`dismiss`·`spec`·`spot-check`·`follow-ups`·구형 `update_factory_item_stage` 등 모든 항목 응답에 `fixAttempts`, `attempts`, `maxFixAttempts`, `work_type`/`workType`, `step`을 일관되게 노출하고 구형 저장 행의 `maxFixAttempts > 2`는 읽기 시 `2`로 클램프한다.

### 2026-12-27 · #2421 직접 API 3종 런타임 기본 활성화 및 실측 단가 반영

§26.6·§28을 갱신해 소유자 승인 실측 검증(`claude-haiku-4-5`, `gpt-5.4-nano`, `gemini-3.5-flash-lite`)을 마친 3종 직접 API 표지(`providers.anthropic_messages`, `providers.openai_responses`, `providers.google_generate_content`)의 기본 상태를 `Available`(스키마·부팅 복구·전용 키 저장소·검증된 단가·승인 누락 시 fail-closed `Unavailable`)로 바꾸고, 계단식 장문 요금 모델 `gpt-5.4`는 단일 단가 카탈로그에서 제외했다.

### 2026-12-29 · #4298 원격 기기 권한·티켓·작업 임대 영속 계약

§27.2에 `remote_*` 8개 테이블, `remote.work_lease.{result,expired,unknown}` 이벤트, 복합 PK `(host_id, lease_id)`, `session_id NOT NULL REFERENCES sessions(id)`, `is_af_run_done = 0` 불변식, 발급·시작·제출 공통 권한 재검증, 계획 취소·폐기·키 회전·권한 축소 시 `leased -> cancelled` / `running -> unknown` 전이, 비밀 미저장 규칙, 저장소+허브 계층 범위를 기록했다.

### 2026-12-30 · #4594 저장소 기준 diff·git/status와 파일 읽기 경로 원점 일치

§7.4에 `GET /api/sessions/:id/git/status`와 `POST /api/sessions/:id/diff`(실시간·비교·과거 기록) 응답의 각 `files[]` 항목 선택 필드 `sessionPath`·`projectPath` 계약을 추가했다. 원본 `path`(저장소 최상위 상대 경로)와 기존 권한·복구·리뷰·파일 브라우저는 보존하고, 별도 워크트리 세션은 `projectPath`를 생략해 세션 읽기 경로로만 열며, 프로젝트 밖·유사 접두사 형제·동명 중첩·검증 실패 경로의 추정·폴백을 금지한다.

### 2026-12-31 · #4732 음성 STT 목적지 명시 및 생략 호환 계약 (소유자 결정 Option A, #4734 정합)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§28`·`§29`에 `#4732` Option A(2026-12-31 04:18 KST 소유자 결정)를 반영했다: `POST /api/stt`의 `engine` 생략은 서버 설정 정상 읽기에서 `voice.dictation.engine == "local"`이 확정된 경우에만 로컬로 호환하며, 그 외 저장값(`browser`·미기재·외부·비정상)은 `400 stt_engine_required`, 설정 읽기 오류는 `503 settings_unreadable`로 거절한다(외부 수신 `0`건). 외부 처리는 요청에 지원 제공자(`elevenlabs`\|`openai`)를 명시해야 하며 기존 키(`409 missing_api_key`)·권한(`mobile:readonly` `403`, `mobile:standard` `GlobalSafeNoProjectData`, `desktop_owner`·`ssh_attach` 유지)을 유지하고 로컬 실패 시 외부 폴백을 금지한다. 실제 브라우저·설정 시험·대화 녹음 3경로 구분, 시행 버전(`capabilities.schema` `1`·`settings.json` `version` `1`, 기준 `a5080689f291` + `#4734` `963fa82557`), 구형 호출자 호환·전환 조건, `#4732` 루프백 6조건 모의 서버 실측 근거, 스냅샷 표지 `voice.stt_explicit_engine`(Class A)을 기록했다 | `§29` "기본 외부 전송 0건"과 현행 `voice.rs`의 `engine` 생략 시 `browser`→`elevenlabs` 폴백이 충돌해 시험 키 존재 시 모의 제공자에 원문 WAV 1건이 전송되는 반례가 확인되었기 때문(`#4732`) | `#4733`(`design/model`, `af-protocol`, `af-desk-server`, `app/packages/contracts`, `app/apps/web`) |

### 2026-12-31 · #4710 PM 작업 세션 기본 활성 및 가공 전 설정 경계 fail-closed

§18.4·§28·§50.1·§54를 개정했다. 2026-12-31 소유자 결정에 따라 한 프로젝트 PM이 설정을 따로 켜지 않아도 개발·비개발 작업을 분담할 수 있도록 `sessions.pmWorkTasks`를 정상 파일·새 설치 부재 시 기본 켜짐으로 바꾸고, 외부 게시·메일 발송의 매 건 승인(§54.6)과 `default_settings_json()` 무강제 원칙은 유지한다. `read_settings_json`의 오류 삼킴과 `sanitize_settings_contract_for_read`의 손상 키 삭제를 피하기 위해 프로브와 실행 경로 모두 가공 전 `try_read_persisted_settings_json` 경계를 읽으며, 명시 `false`·비불리언 `pmWorkTasks`·비객체 `sessions`·비객체 루트·읽기/검증 실패·`data_dir` 부재(`None`)는 `Unavailable(Disabled)`로 닫는다. `pm_work_tasks_model`의 초기 `enabled: true` 및 기존 전이는 무변경이다(`pm_work_tasks_model` 53/53, `gates_model` 44/44, `abort_model` 156/156, 반례 0).

### 2026-12-31 · #4737 일시 오류 재시도와 한도 후 재개 정책 분리 및 구버전·롤백 계약 (소유자 결정 04:18·07:56 KST, #4734 정합)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§20.2`·`§23.1`·`§28`·`§30.1`·`§30.9`에 `#4737` 소유자 결정(04:18 KST Option A + 07:56 KST 구버전 응답·쓰기·롤백 규칙, `#4734` `963fa82557` 정합, Class A)을 반영했다: `sessions.autoRetry`(일시 오류 단기 재시도, 신규 기본 `true`)와 `sessions.limitResumeMode`(`"manual"`\|`"notify"`\|`"auto_resume"`, 신규 기본 `"notify"`·자동 모델 호출 `0`건, `"auto_resume"` 상향 소유자 전용)를 분리하고, 6+1 설치·설정 해석표, 구버전 `autoRetry` 쓰기(켬은 자동 실행 미확대·무관한 저장 미승격·끄면 자동 실행도 끔)와 구형 서버 되돌리기(자동 실행 미동의 시 `autoRetry`도 명시적 `false`로 꺼 미동의 실행 `0`건) 표, `session_limit_resumes` vs `session_limit_notifications` 테이블 분리, 기대 전이표(재시작은 새 동의 아님), 이번 예약 1건 취소·변경 및 늦은 요청 `409` 규칙, `limitResume`(구버전에는 실제 `auto_resume` 대기만 `"scheduled"`, 읽기 오류 시 `"scheduled"` 노출 금지) + 지원 앱 전용 선택 `limitNotification` 분리, 표지 2종(`sessions.limit_resume_policy`, `sessions.limit_reset_notify`)을 확정했다(화면 `#4740`은 `ADR-0008 §3.5` 별도 승인) | 단일 `sessions.autoRetry` 스위치가 단기 일시 오류 재시도와 장기 한도 해제 후 자동 모델 호출 권한을 결합하고 있고, 현행 `session_extensions.rs`가 설정 읽기 오류에서도 `limitResume.state="scheduled"`를 노출하는 반례가 확인되어 권한 분리·알림 전용 선택·구버전 응답 격리·롤백 동의 일관성 계약을 확정하기 위함(`#4737`) | `#4738`·`#4739`·`#4740`(`design/model`, `af-protocol`, `af-desk-db-core`, `af-desk-db-base`, `af-desk-db`, `af-desk-server`, `app/packages/contracts`, Mac·웹·모바일) |

### 2026-12-31 · #4728 정책 조회(`POST /api/policy/evaluate`) 선택 출처와 제한 사유 가산 필드

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§30.1`에 `POST /api/policy/evaluate`(및 동일 평가기를 쓰는 `executionMatrix[provider][surface]`) 응답의 가산 읽기 필드 `requestedAutonomy`, `requestedAutonomySource`(`request` \| `project_override` \| `global_default` \| `role_default` \| `automation_approved` \| `surface_default`), `autonomyRestrictions`(`{ reason, cap }[]`, `reason` 7종 `plan_mode` \| `role_read_only` \| `owner_cap` \| `unattended_cap` \| `blackbox_cap` \| `parent_cap` \| `non_owner_grant`)를 추가했다. 기존 4필드·판정·실행·인증·권한·요청 계약(`Target`, `deny_unknown_fields`)은 유지하고, `sessionId` 기반 기존 세션 직접 조회는 새 요청 범위·권한 경계가 필요해 보류하며, 구형 서버의 필드 부재는 `미확인`으로 다룬다 | 승인된 `#4728` 화면(`settings-limit-access.js`)이 클라이언트 추측 없이 실제 서버 정책 경로(프로젝트 예외·전체 기본·역할 규칙·소유자/무인/부모/블랙박스/비소유자 상한)에 근거해 선택 출처와 제한 사유를 표시할 수 있게 하기 위함 | `af-protocol`, `af-desk-server`, 후속 클라이언트 계약·화면 |

### 2026-12-31 · #4741 일반 대화 완료 알림 분류·영속·지원 표지 (07:56 KST 소유자 승인)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `§7.6`·`§28`에 일반 대화 완료 모바일 푸시 독립 영속 키 `notifications.categories.turn_completed`와 스냅샷 전용 표지 `notifications.turn_completed_category`(`routes: []`, `capabilities.schema` `1`, 권한/인증 무변경)를 명시했다. 새 설치만 기본 `false`를 적용하고, 기존 설치·판별 불가 설치는 `needs_you` 선택과 명시 끔을 보존하며, 구버전 `PATCH` 시 저장된 키를 잃지 않는다. 승인·질문 우회, 실패·자동화 1회 분류, 중단·보관·실행 중 제외와 기기 권한·프로젝트 범위·공유 토큰·조용한 시간·재시작 동작을 유지한다 | 일반 대화 완료가 `needs_you`를 공유해 성공 알림만 독립적으로 끄거나 기존 사용자의 선택을 깨뜨리지 않고 분리하기 위함(`#4741`, 07:56 KST 승인) | `af-desk-db-base`, `af-desk-db`, `af-protocol`, `af-desk-server`, `app/packages/contracts`, `tools/g3-settings-registry.json` |

### 2027-01-01 · #4833 같은 계획의 선택 결과와 개발 작업을 연결하는 설계

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §18.4와 §54.2에 자료를 받을 작업과 승인 범위, 무효화 조건을 명시했다. | 개발 작업에서 순서 지정만으로 자료를 읽거나 승인한 지시를 바꾸는 일을 막도록 설계한다. | 설계 문서만 반영한다. 현재 실행기와 요청 형식은 유지한다. |

### 2027-01-01 · #4946 Grok 대화를 ACP로 연결

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §26.7에 Grok ACP의 권한, 사용자 설정의 상시 허용, 샌드박스, 승인 질문, 거절 표시, 끝 판정, 팀원, 언제 닫나, 사용량, 재개, 중단 순서를 추가했다. §33 표에 `grok` 줄을 추가했다. §54.10에 Grok의 닫는 조건과 사용량을 얻는 곳을 적었다. | 단발 출력 방식에서는 자동 편집 중 승인 질문을 사람에게 보여 주지 못하고 팀원 상태와 전체 사용량도 받지 못했다. | `design/model`(`grok_acp_cancel`), `af-desk-server` |

### 2027-01-01 · #4835 제공자가 달라도 같은 팀

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §54.10을 더하고 §54.1·§54.2·§54.8을 맞췄다. 보드 하나와 실행 방법 둘, 팀 명령의 원문 실행, 턴 하나의 수명, 사용량 한 줄, 환산 100만 상한을 정했다. | 소유자가 PM하고만 말하고 네 제공자가 같게 동작해야 한다고 정했다. 네 CLI를 실측해 임대와 유휴 판정이 필요 없음을 확인했다. | 설계 문서와 모델만 반영한다. 구현은 `af-desk-server`, `af-desk-db-sessions`, `af-desk-db-usage`, `app`, `experiments/desk-gpui`, `mobile`이다. |
| 2 | §33 7항과 §33.3을 더했다. 네 제공자의 팀원 상태를 한 표로 적고, 항목을 턴마다 새로 만들고, 읽기 전용 `agy` 턴의 기록 폴더를 정했다. | 앞 턴의 항목을 다시 쓰면 취소된 팀원이 되살아나거나 진행 중으로 남는다. 샌드박스에서 팀원이 0명인데 성공으로 끝났다. | 위와 같다. |
| 3 | §7.4에 `지금 전하기`를 더했다. | 지금은 도는 턴에 말하려면 팀을 멈춰야 한다. | 위와 같다. |
| 4 | §54.7에 팀 전체를 멈추는 한 길과 `stop`의 범위를 더했다. | Codex는 리더만 멈추면 팀원이 계속 일했다. | 위와 같다. |
| 5 | §18.4에 PM을 깨우는 변화와 상한 6을 더하고 낡은 TS 경로를 Rust 위치로 바꿨다. §53.8에 `agy`와 Grok을 여는 순서를 더했다. | 비개발 작업의 실패를 PM이 알게 하고, 반복 깨우기를 막는다. | 위와 같다. |
| 6 | §30.9를 서버가 스스로 이어 하는 공통 규칙으로 다시 쓰고 §18.4·§20.2·§30.1·§33.3·§50.1·§54.4·§54.7을 맞췄다(`#4952`). 사람이 누를 때만 시작한다는 규칙을 바꾼다. | 소유자가 기본으로 이어 하고 일부러 멈춘 것만 빼기로 정했다. 공통 규칙을 한 곳에 둔다. | 위와 같다. `af-desk-db`, `af-desk-db-bots`도 고친다. |
| 7 | §54.10에 토큰 뜻을 맞추는 표와 승인을 함께 받는 규칙을 더했다. §33.3에 `agy` 팀원의 구분과 리더 토큰을 더했다. | 같은 이름의 칸이 CLI마다 달라 상한이 틀린다. 승인 하나를 기다리면 다른 팀원이 멈춘다. | 위와 같다. 환산의 바탕값은 `af-policy`도 고친다. |
| 8 | §54.10에 팀 키, 도는 값과 확정값, 호스트 전체의 동시 수 4를 더하고 상한 뒤의 단추 둘을 하나로 합쳤다. | 두 실행 방법의 상한이 같은 단위여야 한다. 갑자기 꺼져도 쓴 양을 잃지 않아야 한다. | 위와 같다. |

### 2027-01-01 · #4995 비개발 작업의 변화로 PM 깨우기와 승인 거절 코드

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §18.4에 실패한 깨우기를 되풀이하지 않는 규칙과 세지 않는 거절을 더하고, 구현한 범위와 남은 범위(`#5112`)를 적었다. | PM이 실패할 때마다 다시 깨우면 같은 실패에 모델을 여섯 번 부른다. 시작하지도 못한 거절을 실패로 세면 깨우기가 멈춘 채 남는다. | `af-desk-server`, `af-desk-db`, `af-desk-db-sessions` |
| 2 | §54.10의 승인 거절 상태에 §53.3의 `400` 세 가지와 `503`을 예외로 적었다. 코드의 동작은 바꾸지 않았다. | 두 절이 같은 거절에 다른 상태를 적었다. | 문서만 바뀐다. |

### 2027-01-01 · Claude 팀의 후속 답 뒤 닫는 때 (`§54.10`, `#4944`)

`§54.10`의 Claude 줄에 입력을 닫는 때, 3초 기다림, 600초 조용할 때 남기는 답, 이어 한 대화의 빈 `result`를 적었다. 실제 녹화에서 후속 답 하나가 팀원 둘의 결과를 함께 다뤘기 때문이다. 모델은 결과가 빠졌을 때 알리고 닫는 길을 허용하고, 말없이 닫으면 반례로 본다(`TT1`). 빠지지 않았는데 알리는 경우도 반례다(`TT17`). 닿는 패키지는 `af-desk-server`와 `af-desk-db`다.

### 2027-01-01 · 개인 비서의 캐치테이블 제외 문장 옮김 (#1997, #2006)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §26.10 첫 문단에 "캐치테이블은 개인 비서(#1997)의 전체 범위에서 제외한다"를 옮겨 적었다. 결정의 뜻은 바꾸지 않았다. | 이 결정은 2026-12-20 #2006 인계 문서에만 있었고, 그 문서를 지운다. | 없음. 문서만 바뀐다. |

### 2027-01-01 · 도구 승인 요청의 저장 글과 승인 화면 글 분리 (#4951)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §26.7에 저장과 이벤트는 가린 글, 대기 중 조회는 결정할 수 있는 주체에게만 원문이라는 규칙을 더했다. | 명령에 든 비밀이 DB와 이벤트에 원문으로 남았다. 가린 글을 승인 화면에도 쓰면 실행될 명령이 숨을 수 있다. | `af-desk-server`(`af-desk-providers`, `af-desk-sessions`) |

### 2027-01-01 · 승인 카드와 겹침 알림을 사실과 맞춤 (#5045)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §26.7에 `toolKind`와 `requestText`를 더했다. | 도구 이름 목록으로는 `File a.txt`, `mcp__fs__write_file` 같은 파일 변경을 알아보지 못해 한 번에 허용됐다. 카드의 원래 요청에는 대화의 제목이 나왔다. | `af-desk-server`(`af-desk-providers`), `af-desk-db-sessions`, `@codeden/contracts`, 웹 |
| 2 | `D28-C5`의 같은 워크트리 겹침을 파일을 고친 기록이 있는 대화로 좁혔다. | 같은 폴더를 쓰기만 해도 아무것도 고치지 않은 대화에 겹침이 떴다. | `af-desk-server`, `af-desk-db-sessions` |

### 2027-01-01 · 노트북 셀 요청의 지금 내용 (#5082)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §26.7에 `targetCell`을 더하고, 허용 뒤 셀이 바뀌었으면 실행하지 않는 규칙을 더했다. | 셀 삭제 요청에는 지워질 글이 없어 허용할 수 없었다. 보인 글과 지워지는 글이 같아야 한다. | `af-desk-server`(`af-desk-providers`), `@codeden/contracts`, 웹 |

### 2027-01-01 · 네 제공자 실측 반영 (#4941, 설계, 구현 전)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §54.7에 남은 프로세스와 개발 서버의 원칙을 더했다. 찾는 법은 `#4989`가 적는다. | CLI 그룹만 끝내면 Codex와 Claude의 명령, Grok의 도우미가 남았다. | `af-desk-server` |
| 2 | §54.7에 Codex 팀원 한 명만 멈추는 규칙을 더했다. | 팀원이 멈춰도 명령은 20초, 리더의 기다림은 90초 이어졌다. | `af-desk-server` |
| 3 | §54.10에 끊긴 턴의 사용량을 기록 파일의 값으로 바꾸는 규칙을 더했다. | 이어 해도 끊긴 몫이 오지 않았다. | `af-desk-server`, `af-desk-db-usage` |
| 4 | §54.10의 수명에서 Claude의 닫는 조건을 지우고 원칙 둘을 적었다. 닫는 조건은 `#4944`와 `#4946`이 적는다. Grok의 불완전한 사용량은 어림값으로 두고 생각 토큰의 뜻을 채웠다. | 팀이 일하는 중에 요청이 먼저 끝났고, 후속 답 하나가 팀원 둘을 함께 처리했다. | `af-desk-server` |
| 5 | §54.10의 팀 명령 6에서 Claude `Workflow`를 잴 때까지 닫고, 열리면 사용자가 친 명령에만 열기로 했다. | `dontAsk`가 도구를 거절했다. | `af-desk-server` |
| 6 | §33.3에 이어 한 Claude의 빈 `result`, `agy` 팀원의 호출 ID와 `wake_mode`를 적고 확인된 `[미확인]`을 지웠다. | 실측으로 확인했다. | `af-desk-server` |

### 2027-01-01 · 작업 하나인 계획과 시작 거절 (#5041)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §54.2에 `checks` 항목이 하나뿐인 계획도 승인하고 시작할 수 있다고 적었다. 등록만 1개를 받고 목록·수정·승인은 2개를 요구하던 차이를 없앴다. | 작은 개발 작업 하나가 등록된 뒤 승인되지 않았다. | `af-desk-db-sessions`, `af-desk-server`, `experiments/desk-gpui` |
| 2 | §18.4에 `composition_required`를 더했다. | 흐름이 없는 계획이 승인된 뒤에야 `af start`에서 거절됐다. | `af-desk-server`, `app`, `experiments/desk-gpui` |
| 3 | §54.3에 거절과 모름을 가르는 기준을 더했다. `pm_swarm_slices.failure_detail` 열을 더했다. | 분명한 거절도 `unknown`으로 남아 같은 파일의 새 계획을 막았다. | `af-desk-db`, `af-desk-db-sessions`, `af-desk-server` |
| 4 | §18.4에 `workflow_check_unavailable`을 더했다. §54.2와 §54.3에 기다리는 작업까지 닫는 것은 흐름의 분명한 거절뿐이라고 적었다. | 잠깐의 시간 초과나 `dirty_base`가 기다리는 작업까지 모두 닫았다. | 위와 같다. |

### 2027-01-01 · 막힌 개발 작업의 이유와 푸는 화면 (#5042)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §54.3에 작업자가 혼자 일할 권한이 없으면 시작을 미룬다고 적었다. | 기본 권한에서 run만 생기고 작업자가 붙지 않은 채 `진행 중`으로 보였다. | `af-desk-server` |
| 2 | §54.4에 `막힘`(`worker_permission`, `worker_not_attached`)을 더했다. | 이유가 작업 목록에 없었다. | `af-desk-server`, `app`, `experiments/desk-gpui` |
| 3 | §54.8에 `unblock`과 계획의 `warnings`를 더했다. | 승인하기 전과 막힌 뒤에 누를 곳 하나를 보여야 한다. | 위와 같다. |

### 2027-01-01 · 보여 줄 출력 값과 모르는 토큰 (#5097)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §26.7에 사용량 응답의 `displayOutputTokens`와 `unknownTokenTurns`를 더했다. 기존 필드의 뜻은 그대로다. | 같은 기록의 출력이 웹과 Mac에서 달랐고, 토큰을 받지 못한 턴이 `0`으로 보일 수 있었다. | `af-desk-db`, `af-desk-server`, `desk-gpui`, `app/apps/web` |

### 2027-01-01 · 대기 중인 셸 요청의 안내 글 (#5057)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §26.7에 승인 목록 응답의 선택 값 `notice`를 더했다. 기존 값의 뜻은 바꾸지 않았다. 조정 담당이 정했다. | `agy`의 샌드박스가 ACP 세션의 작업 폴더를 열지 않아서 셸로 쓰는 명령은 승인해도 실패한다. 승인하기 전에 그 까닭을 보여야 한다. | `af-desk-server`(`af-desk-providers`), `@codeden/contracts`, `@codeden/web`, `desk-protocol`, `desk-gpui` |

### 2027-01-01 · SSE 방식 외부 MCP를 서버가 바꿔 전달 (#5011)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §30.5에 SSE 방식 외부 MCP의 연결 방법, 비밀 값, 주소 제한, 상한을 더했다. §28.1에 `mcpSse`를 적었다. | Codex와 `agy`는 SSE를 직접 받지 못해 등록한 서버를 쓸 수 없었다. | `af-desk-direct-api`, `af-desk-sessions`, `af-desk-providers`, `app`. 원장과 중단 절차는 바뀌지 않는다. |
| 2 | §30.5에 뺀 이유를 알리는 `blockedProviders[]`, 늦은 `POST`, 1 MiB를 넘은 답, 끊긴 연결의 처리를 더했다. §28.1에 `mcpSseInstalls`를 적었다. | 붙지 않는 까닭을 화면과 응답에서 알 수 없었고, 10초 넘게 걸리는 도구가 일부 서버에서 실패했다. | 1과 같다. |
| 3 | `grok`의 `mcp_sse`를 `Native`로 열고 §30.5 `P6`의 실시간 승인 질문 대상에 `grok`을 더했다. `grok`의 `BotWorkspaceWrite`는 `#5020`의 `MCPTool` 거부에 맞춰 외부 MCP를 붙이지 않음을 명시했다. | `grok 2.0.31` ACP가 `mcpCapabilities.sse: true`를 지원해 표준 `prepare_external_mcp_for_turn`(`stdio`·`http`·`sse`·`afdesk_qa`) 경로를 네 제공자 모두로 통일했다. | `af-desk-providers`, `af-desk-server`, `app`. 원장과 중단 절차는 바뀌지 않는다. |

### 2027-01-01 · Grok 봇 작업 폴더 쓰기 경계 적용 (#5020)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §26.7 Grok 대화 연결의 **샌드박스** 항목에서 `BotWorkspaceWrite` 봇 턴은 `.git`·`.agent-flow` 쓰기를 차단하고(저장소 `.git` 제외, 임시 쓰기 경로 포함) 경계·훅·macOS 래핑 미비 시 `capability_unavailable`로 무실행 거절함을 명시했다. | PR `#5148` 이후 Grok 봇 쓰기 턴에도 `ADR-0024` 작업 폴더 경계를 일관되게 강제하기 위함(`#5020`). | `af-desk-providers`(`login_dirs`, `drivers`, `grok`, `grok_session`), `af-desk-server`(`s8_bundle_3`). |

### 2027-01-01 · 네 제공자의 팀원 카드 (#4987)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §33 표의 `agy` `liveSubagentStream`을 `true`로 바꾸고 §33 7항과 §33.3의 "구현 전"을 지웠다. 읽기 전용 `agy` 턴의 기록 폴더는 구현 전으로 남긴다. | 네 제공자의 팀원을 같은 `subagent` 항목으로 보낸다. | `af-desk-server`, `af-desk-db-sessions`, `@codeden/contracts`, `@codeden/web` |
| 2 | §33.3에 Claude `local_agent`의 결과와 이름을 읽는 곳, 답 뒤에 오는 빈 `result`의 처리를 더했다. | 설치된 Claude 2.1.358로 재니 끝난 팀의 답이 빈 `result`에 덮여 실패로 보였고, 팀원의 이름과 보고도 틀렸다. | `af-desk-server` |
| 3 | §33.3에 `subagent` 원문 읽기의 상한 1 MiB와 `404 output_gone`을 적었다. | 기록은 사용자의 CLI가 지울 수 있다. | `af-desk-server` |
| 4 | §33 7항과 §33.3에 턴마다 읽을 구간(`start`, `end`), 폴더 부분의 심볼릭 링크 거절, 앞 턴 팀원을 세지 않는 규칙, 깨진 기록과 `turn_aborted`의 처리를 적었다. | 앞 턴 카드의 원문이 다음 턴의 답으로 바뀌었다. 두 번째 팀 명령은 팀원이 0명이어도 성공으로 끝났다. | `af-desk-server` |
| 5 | §33 7항과 §33.3에 멈춘 턴의 카드도 `result`의 위치와 토큰을 맞추는 규칙과 다음 턴이 기다리는 순서를 적었다. 카드와 턴의 상태는 그대로 둔다. | 멈춘 카드에 마지막 토큰과 원문이 빠졌고, 앞 턴의 끝부분이 다음 턴 카드에 섞였다. | `af-desk-server` |

### 2027-01-01 · 비밀 값 요청의 전송 기한과 카드 만료 (#5109)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | 비밀 값 요청 계약(11번)에 전송 기한의 네 종류와 카드 수명 계산을 더했다. Codex와 Claude Code에는 630초를 설정한다. 상태 값, 오류 코드, `timeoutMs` 범위는 바뀌지 않는다. | CLI가 먼저 끊으면 답을 받을 곳이 없는 카드가 남았다. | `af-desk-providers`, `af-desk-sessions`, `af-desk-server` |
| 2 | 연결이 끝나면 카드를 즉시 `cancelled`로 닫는다. `closeReason`에 `transport_closed`를 더했다. 재합류는 처음 만료 시각을 지킨다. | 끊긴 뒤의 저장을 막고, 다시 부를 때마다 만료가 늘어나는 것을 막는다. | 1과 같다. 원장과 중단 절차는 바뀌지 않는다. |

### 2027-01-02 · `agy` 승인 거절 뒤 글 없이 끝난 턴 (#5111)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §33.3의 거절 줄에 오류 코드와 이어 하기를 적었다. 사람이 거절한 뒤 글 없는 `end_turn`은 `tool_denied` 실패다. | 서버가 안내 글을 답으로 적고 완료로 끝내서 계약과 달랐다. | `af-desk-server`(`af-desk-providers`, `af-desk-routes`) |

### 2027-01-02 · 팀 결과가 빠진 채 끝난 턴 (#5062)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §54.10에 "빠진 결과"를 더했다. 팀원마다 상태를 두고, 남은 것이 있으면 `team_result_missing` 알림을 적고 그 턴의 결과 요청을 거둔다. §26.7은 대표의 도구가 도는 동안 닫지 않는다고 고쳤다. | 팀 결과 없이 닫힌 턴을 알리지 않았고, 먼저 낸 결과를 승인하면 작업이 완료됐다. | `af-desk-providers`, `af-desk-sessions`, `af-desk-db`, `af-desk-db-sessions`, `app/apps/web` |
| 2 | §54.10에 `409 team_still_working`을 더했다. 기존 오류 코드의 뜻은 그대로다. | 팀이 도는 동안 승인하면 결과가 빠진 것을 알기 전에 완료된다. | `af-desk-db-sessions` |
| 3 | §54.10의 작업 요청에 자기를 연 턴(`turnId`)을 더했다. `request_json` 안의 값이라 DB 구조는 바뀌지 않는다. 팀을 띄운 턴이 실패하거나 중단돼도 그 턴의 요청을 거둔다. | 시각으로 짐작하면 줄 선 다음 턴이 앞 턴의 정상 요청을 건드렸다. 시간 초과로 끝난 턴의 요청은 승인하면 완료됐다. | `af-desk-db-sessions`, `af-desk-db` |

### 2027-01-02 · PM 개발 작업의 작업별 SPEC (#5168)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §53.5에 PM 개발 작업이 항상 `pm-specs/<request_id>.md`를 `--spec`으로 넘기는 규칙과 파일 권한, `spec_unavailable` 거절, 정리 시점을 적었다. | `--spec` 없이 시작한 붙이기 run이 `spec_pending`에서 멈췄고, 저장소에 남은 앞 작업의 SPEC을 다시 쓸 수 있었다. | `af-desk-server`(`af-desk-factory`), `af-desk-db-sessions` |

### 2027-01-02 · 봇 답과 루틴의 재시작 자동 이어 하기 (#4952 나)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §20.2와 §30.9 ⑧에 `bot_restart_continues`, `bot_chat_messages.resumed_from`, `bot_runs.resumed_from`, 멈춤 선기록, 답 ID 접두사 한정 프로세스 검사, `tool_events_json` 외부 MCP 첨부 표시 보존, `done`/사전 `failed` 답의 루틴 정합 닫기와 단일 재실행을 구현 반영했다. 팀(§54.7)은 별도 PR로 남긴다. | 서버 재시작 뒤 끊긴 봇 답과 루틴을 외부 부작용·직접 API 이중 실행 없이 1회 안전하게 이어 하기 위함이다. | `af-desk-db-bots`, `af-desk-db-sessions`, `af-desk-db`, `af-desk-server` |

### 2027-01-02 · 놓친 워크플로 예약 건너뛰기 (#5216)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §26.2에 예정 시각에서 10분 넘게 지난 봇 워크플로 예약 회차를 실행하지 않고 건너뛰는 규칙(정확히 10분 늦은 회차는 실행, 루틴 `missedPolicy`·자동화 `catchUpMissed` 미적용)을 더했다. | 빈 커서나 지연된 확인에서 지난 예약이 뒤늦게 실행되는 일을 막기로 소유자가 정했다(2027-01-02, `#5216`). | `af-desk-server` |

### 2027-01-02 · 팀원까지 합친 사용량, 도는 값과 확정값 (#4988)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | `usage_ledger.provisional`과 `GET /api/usage/sessions/:sessionId`의 `usageComplete`를 더했다(§20.2, §51). 모르는 앱의 동작은 바뀌지 않는다. | 정확하지 않은 합계를 정확한 값처럼 보였다. | `af-desk-db`, `af-desk-db-usage`, `af-desk-db-sessions`, `@codeden/contracts`, `@codeden/web` |
| 2 | §54.10에 팀원 몫을 합치는 곳, Claude의 리더 몫과 팀원 몫을 가르는 법, 끊긴 턴을 되찾는 표시와 한계를 적었다. | `agy`와 Codex의 팀원 몫이 빠졌고, 끊긴 턴의 사용량은 이어 해도 오지 않는다. | `af-desk-server`(`af-desk-providers`, `af-desk-sessions`) |
| 3 | §54.10의 Codex 누적 규칙에 늦은 값을 버리는 칸과 가르는 기준을 더했다. 스레드 ID를 읽지 못한 턴의 규칙을 적었다. | 늦은 작은 값을 다시 센 것으로 보면 같은 사용량을 두 번 센다. | `af-desk-db-usage` |
| 4 | Codex 팀원 기록과 Grok `_x.ai/session/usage`의 `[미확인]`을 잰 값으로 바꿨다. | 모델을 부르지 않고 확인했다. | 문서만 |

### 2027-01-02 · 팀원까지 멈춘 것을 확인하고 답하기 (#4989)

- §20.2: `session_cli_processes.family`를 더한다. CLI와 그룹이 다른 프로세스도 PID, 시작 시각, 이어진 근거와 함께 적는다.
- §30.9 ③: 멈춤은 남은 프로세스를 확인한 뒤 답한다. `stopping: true`에 `leftProcesses`와 `howToEnd`를 함께 싣는다. `checkOnly`는 신호를 보내지 않는다.
- §54.7: 멈추는 길의 3번과 4번을 구현에 맞춘다. 도는 `checks` 작업도 같은 트랜잭션에서 적는다. `409 work_tasks_not_stopped`에 `openConversations`, `leftProcesses`, `howToEnd`를 더한다. 작업이 0개인 PM 대화도 확인한다.
- 소유자가 멈춘 턴을 호스트가 이어서 끊어도 `stop_reason`은 `user_stop`으로 남는다.
- 정상으로 끝난 턴의 동작과 `workTasks` 없이 보내는 보관·제거는 그대로다.

### 2027-01-02 · 워크플로 예약 시간대 규칙 (#5226)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §26.2에 봇 워크플로 예약의 단일 현지 시간 규칙(`timezoneRule`·`legacy` 없음, `timezone` 미지정·미지원 저장값은 서버 시간대, 저장·`trigger` 수정 시 알 수 없는 시간대 `400 invalid_timezone` 거절, 저장 데이터 보존, 10분 제한 유지)을 더했다. | 소유자가 기존 예약도 현지 시간으로 바꾸도록 정해(`2027-01-02`, `#5226`) 워크플로 계산을 하나로 통일했다. 봇 일정·자동화는 그대로 둔다. | `af-desk-server`, `@codeden/web` |

### 2027-01-02 · 보관 대화 `provider_block` INBOX 재발 토큰 `error_seq` (#5224)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §20.3의 `run_failed` 중복 방지 값("본 것으로 적는 값")에 `provider_block.error_seq`를 더했다. `provider_block.exhausted == true`일 때만 `WorkRunOutcome::Blocked { provider_block_error_seq }`에 담는다. | 알림 닫기 뒤 같은 시도에서 새 `error_seq`로 다시 막히면 새 INBOX 알림이 뜨게 하기 위함이다. | `af-desk-db-sessions`, `af-desk-server` |

### 2027-01-02 · 워크플로 취소 뒤 `af abort` 완결 (#5220)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §26.2에 취소 라우트의 `tokio::spawn` 분리, 부팅 시 `workflow_runs = 'CANCELLED'` 미중단 위임 단일 조회 회수(`af_run_id` 미저장 `start_attempted = 1` 조회 포함), 부팅 조회 중 취소 경쟁(`transitioned = false && CANCELLED`) 즉시 중단 규칙을 적었다. | 취소 커밋 뒤 재시작, 요청 연결 끊김, 실행 ID 미저장·조회 경쟁에서 `af abort`가 빠지는 결함을 막기 위함이다(`abort_model.rs` 반례 0, 변이 4/4 검출). | `af-desk-db-bots`, `af-desk-db`, `af-desk-server` |
| 2 | §26.2를 원자적 취소 트랜잭션(`cancel_workflow_run_with_abort_targets`), 실행 ID 단일 CAS 소유권(`bind_cancelled_af_delegation_run_id_for_abort`), 불확정 시작 실패·`NEEDS_YOU` 취소 즉시 조회, `unknown` 재바인딩, 이미 `CANCELLED`이고 `afAbort` 없는 행 제외, 단일 순차 부팅 회수·종료 신호 확인·보드 조회 실패 시 `pending` 유지 규칙으로 고쳤다. | 1차 리뷰에서 확인된 외부 중단 행 오중단(Opus 2·Neon 1), 부팅 조회 경합 잔여(Opus 1), 실행 중 미조회(Opus 3·Neon 5), 부분 분리(Neon 3), 무제한 부팅 spawn(Opus 6·Neon 4)을 근본적으로 막기 위함이다(`abort_model.rs` 27781751 반례 3/3, 변이 7/7 검출, 수정 반례 0). | `af-desk-db-bots`, `af-desk-db`, `af-desk-server` |
| 3 | §26.2에 실행 ID 저장 실패 때 3번 시도 뒤 직접 중단, 실행 ID가 없을 때만 `unknown` 기록, `SUCCEEDED`·`FAILED` 워크플로의 연결 위임 불변, 일시적 DB 오류의 `pending` 유지를 더했다. | 2차 리뷰에서 확인된 중단 누락(Opus 1), 중단 중인 행 덮어쓰기(Neon 1), 끝난 워크플로 침범(Neon 2)을 막기 위함이다(`abort_model.rs` 변이 9/9 검출, 수정 반례 0). | `af-desk-db-bots`, `af-desk-db`, `af-desk-server` |

### 2027-01-02 · 읽기 전용 대화의 웹 검색 4제공자 통일 (#5015)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §26.7의 Grok 권한·계획 모드 문장을 개정했다. 일반 읽기 전용(`ReadOnlyExplorer`/`ReadOnly`)과 계획 모드는 `--deny Bash|Edit|MCPTool`·`--no-subagents`·`judge_permission` 쓰기 거절을 유지한 채 `--disable-web-search`를 내리고 `fetch`/`web`을 허용한다(Grok CLI 기본값은 `features.web_fetch = false`). `NoTools`·`UnattendedReject`는 웹 포함 전체 차단(`--deny *`, `--disable-web-search`), 비-읽기 전용 승인 거절(`WriteWorker`)은 기존 셸·편집·MCP·웹 가져오기 차단을 유지한다. | 소유자 패리티 결정(`#5019`, `#5015`)에 따라 `ReadOnly` 대화에서 4제공자의 웹 검색 동작을 맞추고 Grok의 쓰기·셸·외부 MCP·하위 에이전트 차단 경계는 유지하기 위함이다. | `af-desk-server`(`af-desk-providers`, `af-desk-sessions`) |

### 2027-01-02 · 끝난 Desk 작업자의 run 이어받기 (#5193)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §19에 읽기 전용 `owner_session_id`를 더했다. 경로와 비밀은 싣지 않고, `resume`으로 다시 열린 세션은 `null`이다. | Desk가 끝난 자기 작업자와 사람이 쓰는 세션을 가르지 못했다. | `core`(`af-cli`) |
| 2 | §7.3에 이어받기 조건을 적고 §20.2에 `af_attach_worker_sessions`를 더했다. INV-7, 원장, 결속 로그의 형식은 바뀌지 않는다. | 끝난 작업자의 결속이 남아 새 작업자가 결속되지 못하고 정체 상한까지 헛돌았다. | `af-desk-db-sessions`, `af-desk-db`, `af-desk-server`(`af-desk-providers`) |

### 2027-01-02 · 보드와 PM 요약의 팀원 수와 팀 상태 (#4991)

| # | 무엇을 | 왜 | 닿는 패키지 |
|---|---|---|---|
| 1 | §54.8의 `children`, `team`, `unobserved`, `childItems`를 구현됨으로 바꾸고 세는 범위, 중복 제거, `0`과 `null`의 뜻을 적었다. 선택 필드라 모르는 앱의 동작은 바뀌지 않는다. | 작업이 없는 PM 대화에서는 팀이 보이지 않았고, 화면마다 따로 세면 수가 달라진다. | `af-desk-db-sessions`, `af-desk-db`, `af-desk-server` |
| 2 | 팀 키와 상한이 생기기 전(`#4990`)의 `usedTokens`, `limitTokens`, `budget`의 한계를 적었다. | 아직 집행하지 않는 상한을 집행하는 것처럼 읽히면 안 된다. | 문서만 |
