# 계약 (CONTRACTS) — 6.1판

이 파일이 인터페이스의 유일한 정의다. `M<n>.md`와 `DESIGN.md`는 여기의 이름을 쓰기만 한다. 서로 다르면 이 파일이 맞다.

- 줄 번호의 기준: agentFlow `4543c89fe4902c541be3e45b2d6d5f356f7e63f6`, CodeDen `911551159b30ae44367c1cea5f2ba3fa9f755346`. **구현 브랜치는 agentFlow `main`(`42d85f39` 이상)에서 가른다.** 줄 번호가 어긋나면 함수 이름으로 찾는다.
- 표기: `af:` = agentFlow의 `crates/` 아래 경로, `cd:` = CodeDen 저장소 경로.
- 단위 표시: (M1) …은 그 항목이 들어오는 단위다. 표시가 없으면 M0다.
- **구조 한 줄.** 상태를 바꾸는 것은 `af` 동사뿐이다. CLI는 `af`다(`afx`는 같은 실행 파일의 별칭). 데스크톱(M1)은 `af`를 부르고 `af status`를 읽는다.

---

## 0. 고장 모델 — 무엇을 견디고, 무엇에 기대고, 그 밖에서는 무엇을 약속하는가

"중단은 막히지 않는다"는 이 절의 뜻으로만 쓴다. 뒤의 모든 절차와 시험은 이 절에서 나온다. 모델(`../model/abort_model.py`)의 공정성 가정 F1–F5와 같은 내용이다.

**견디는 고장**(이 안에서 일어난 결함은 설계의 결함이다)

| 고장 | 견디는 범위 |
|---|---|
| 프로세스의 죽음(SIGKILL, OOM, 전원) | af의 어떤 프로세스든(중단 명령, 감시자, 감독자, 진행 동사, starter), 워커와 그 후손이든. **몇 개든, 동시에든, 어느 단계에서든.** 안전(§M0의 I1–I10)은 무조건 성립한다. 수렴은 아래 진행 가정 아래에서 성립한다 |
| 멈춤(SIGSTOP, 응답 없음) | lock이나 commit gate를 쥔 af가 멈춘 경우. 커널 증거로 확인해 끝낸다(§6.5). 등급 A는 그 증거(`/proc/locks`)를 읽을 수 있어야 한다(§4.1) |
| 저장 장치 | 표지를 공개하지 못하면 취소는 **접수되지 않은 것**이다(종료 코드 1 또는 3, 바뀐 것 없음). 표지 뒤의 원장 쓰기 실패는 프로세스 0을 막지 못하고, 기록은 공간이 생긴 뒤 다음 조정이 한다. 손상된 원장은 끝 표지로 끝낸다. 읽을 수 없는 원장은 `pending`으로 남고 보인다 |
| 시계 | 안전은 시각을 쓰지 않는다. 기한은 단조 시계다. lock 보유 나이는 `CLOCK_BOOTTIME`으로 잰다. 벽시계가 뛰어도 결과가 같다 |
| 재부팅 | 범위가 사라진 것은 "비었다"다. 영수증과 요청 파일은 `boot_id`로 낡은 것을 가린다 |

**환경의 가정**(등급 A). cgroup v2의 `cgroup.kill`·`cgroup.freeze`·`cgroup.events`, Landlock, 읽을 수 있는 `/proc/locks`, `rename`과 `link`가 원자적이고 `flock`이 되는 로컬 파일시스템, 그 run을 다루는 프로세스가 모두 같은 uid.

**진행 가정**(수렴과 활성은 이것에 기댄다). 고장은 언젠가 멈춘다. 그 뒤, 정리가 남은 저장소에서 **af 호출이 한 번 온다**: lock을 잡는 아무 동사, OS 타이머, 데스크톱의 주기 호출 가운데 무엇이든. 그 한 번이면 충분하다(스스로 끝내지 못하면 감시자에게 넘긴다, §6.6).

**그 밖**(견디지 않는 것). 이어받을 주체가 모두 죽었고 진행 가정도 성립하지 않는 경우. 다른 uid의 프로세스가 lock을 쥔 경우. 파일시스템이나 커널의 결함, 네트워크 파일시스템. 일부러 범위를 벗어나려는 워커(§5.4의 한계). 등급 C·D에서의 "프로세스 0"(§21).

**그 밖에서의 약속.** 수렴하지 않은 상태는 **반드시 보인다**: `af status --board`의 `cleanup.pending`·`cleanup.recovery`와 `requests[].cleanup`, `af doctor`의 "정리 대기" 목록. 그리고 가정이 회복된 뒤 사람이 **`af reconcile --all` 한 번**을 부르면 끝난다. 이 둘이 수락 기준이고 시험이 있다(`M0.md` X28 (c), M0-9).

---

## 1. 경로와 이름

| 이름 | 뜻 |
|---|---|
| `<common>` | 대상 저장소의 git common 디렉터리 |
| `<state>` | af의 상태 뿌리(`af:af-install/src/state_root.rs:63-82`의 순서) |
| run 디렉터리 | `<common>/agent-flow/runs/<run>/`. 안에 `ledger.jsonl`, run lock 파일(지금 코드의 것), `ledger.lock.owner`(§6.5), `commit.gate`(§2.3), `abort.intent`(§2.3), `aborted.json`(기존의 끝 표지), **`scope.json`(§4.2. 그 run의 범위 위치)**, `scope/<잎>.json`(영수증, §4.4), `guard.pid`, `timer.unit`(§6.6) |
| 저장소 제어 원장 | `<common>/agent-flow/control.jsonl`. lock은 `control.lock`, 보유자 기록은 `control.lock.owner` |
| 전체 제어 원장 (M1) | `<state>/control.jsonl` |
| 워크트리 | 원장의 `ws.allocated`에 등록된 통합 워크트리(보통 `int-<run>`. 기존 것을 다시 쓸 수 있다, `af:af-cli/src/start.rs:3416`). 그 git 디렉터리는 `git -C <워크트리> rev-parse --absolute-git-dir`로 얻는다 |
| 범위 설정 | 틀은 `<state>/scope.json`(`af scope init`이 만든다). **권위 있는 것은 run마다의 `<run 디렉터리>/scope.json`**이다(§4.2) |
| 범위 | cgroup `<뿌리>/run-<run>/` |
| 잎 | 범위 아래의 cgroup. `worker-<attempt>`, `verify-<seq>`, `provision-<seq>`, `review-<seq>-<n>` |
| 영수증 | `<run 디렉터리>/scope/<잎>.json`(§4.4). 상태 뿌리가 아니라 run 디렉터리에 둔다 |
| `afx` | `af`를 가리키는 심볼릭 링크. `argv[0]`으로 동작이 달라지지 않는다 |
| origin | run과 시작 요청의 꼬리표. `^[a-z]+:[A-Za-z0-9_-]{1,64}$`. 카드는 `card:<id>` |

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
| `run.created` | `origin?`, `request_id?` | `af start --origin --request-id` |
| `run.aborted` | `cause?: "user" \| "hold"`, `via?: "command" \| "promotion"`, `hold_gen?` | `af abort`, 승격(§6.5) |
| `run.paused` (M1) | 새 레코드. `cause`, `hold_gen?` | `af pause` |
| `run.resumed` (M1) | 새 레코드. 같은 덧붙이기에서 `attempt.reserved{cause: "resume", nonce, supersedes_attempt}`를 함께 쓴다(`AttemptCause`에 `Resume`을 더한다, `record.rs:597`) | `af resume` |

- **세션 task.** genesis가 `attempt.reserved{attempt: 1, cause: "initial"}`을 쓰는 task다. 보통 `t1`, fan-out 그래프에서는 `_run`(`af:af-cli/src/start.rs:3731-3745`).
- `run.aborted`와 `run.done`은 끝 레코드다. 그 뒤에 어떤 레코드도 쓰지 않는다.

### 2.2 제어 원장 (저장소와 전체)

새 파일이고 새 해석기(`af:af-cli/src/control.rs`)가 읽는다. run 원장의 해석기와 섞이지 않는다. 첫 레코드는 `control.created{schema: 1, scope: "repo" | "global"}`.

| 레코드 | 필드 | 쓰는 것 |
|---|---|---|
| `start.requested` | `request_id`, `origin`, `run`(이 요청이 만들 run의 id. **요청 때 미리 만든다**), `title?`, `provider?`, `by` | `af start --request-id` |
| `start.cancelled` | `request_id`, `cause` | `af abort --request`·`--origin`(run이 아직 없을 때). "묘비" |
| `pr.opened` | `run`, `sha`, `url`, `number` | `af publish` |
| `pr.merged` (M2), `hold.set`·`hold.cleared` (M1), `project.added`·`project.removed` (M1) | 해당 단위의 파일 | |

### 2.3 취소 의사 표지와 commit gate

- **표지.** 파일 `<run 디렉터리>/abort.intent`. 내용은 한 줄 JSON `{"schema":1,"run":"<run>","cause":"user","by":"<호출자 요약>"}`.
- **공개.** 같은 디렉터리에 임시 파일(`abort.intent.<pid>.<시작 시각>.tmp`)을 쓰고 `fsync`한 뒤 `link()`로 `abort.intent`라는 이름을 붙인다. `EEXIST`는 성공이다. 임시 파일은 지운다. 디렉터리를 `fsync`한다. **빈 표지나 반쯤 쓴 표지는 생기지 않는다.** `link()`와 임시 파일 삭제 사이에 죽으면 임시 파일이 남는다. 이름의 pid와 시작 시각의 프로세스가 살아 있지 않은 임시 파일은 조정이 지운다(§6.2의 8).
- **commit gate.** 파일 `<run 디렉터리>/commit.gate`의 flock이다. 두 곳만 잡는다.
  - 원장에 덧붙이는 쪽: `[표지가 있는지 확인 → rename]` 동안만. 표지가 있고 쓰려는 것이 `run.aborted`가 아니면 rename하지 않는다(§6.5).
  - 표지를 공개하는 쪽: `link()` 동안만. 1초 안에 못 잡으면 §6.5의 방법으로 보유자를 끝내고 다시 1초.
- **gate를 끝내 못 잡았을 때.**
  - **등급 A: 표지를 공개하지 않는다.** 종료 코드 3이고 바뀐 것은 없다(취소는 접수되지 않았다. 다시 부른다). 등급 A에서는 보유자를 커널 증거로 끝낼 수 있으므로(§4.1) 이 경우는 고장 모델의 밖(다른 uid의 보유자)에서만 생긴다.
  - 등급 C·D: gate 없이 `link()`한다. 이때만 "표지 뒤의 `run.done`"이 생길 수 있고, 원장이 이긴다(완료).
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
- `work`: run lock 아래에서 세션 task와 최신 attempt를 읽고, **그 lock을 쥔 채** 같은 게이트를 지난다. `<argv>`를 생략하면 `tools.lock.json`(§14)에서 그 run의 프로바이더(`start.requested.provider`, 없으면 `claude`)의 경로를 인자 없이 띄운다. 작업 디렉터리는 그 run의 워크트리다. `--stdio inherit`다. 거부는 표준 오류에 `af: <코드>: …`로 내고 종료 코드 2(3)다.

### 3.3 `af tools resolve`

§14.

### 3.4 `af start` (넓힌다)

```
af start … [--request-id <uuid>] [--origin <origin>] [--title <글>] [--provider claude|codex]
```

`--request-id`가 있으면 아래 순서다. 없으면 지금 동작 그대로다.

| 단계 | 하는 일 |
|---|---|
| 1 | 제어 원장 lock(60초) |
| 2 | 보류가 있으면 2(`on_hold`). 그 요청의 묘비가 있으면 2(`start_cancelled`) |
| 3 | 그 요청의 `start.requested`가 있으면 거기 적힌 `run`을 쓴다. 그 run의 genesis가 있으면 lock을 놓고 그 run을 돌려준다(0) |
| 4 | 같은 origin의 가장 최근 `start.requested`가 다른 요청이고 run도 묘비도 없으면 2(`conflict_state`) |
| 5 | `start.requested`가 없으면 run id를 만들어 적는다. lock을 놓는다. 표준 출력에 `{"requested":"<request_id>","origin":"<origin>","run":"<run>"}` 한 줄을 내고 flush한다 |
| 6 | 생성 lock(`worktree-create.lock`, `start.rs:4105`. **기한 60초**, 보유자 기록 `<파일>.owner`)을 잡는다. **잡자마자, 워크트리에 손대기 전에** 제어 원장을 읽어 2번(묘비, 보류)과 3번(그 run의 genesis)을 다시 본다: 묘비나 보류면 2, genesis가 있으면 그 run을 돌려준다(0). 그 run의 시작 journal이 이미 있으면: 보유자 기록의 starter가 살아 있으면 3(`busy`), 죽었으면 journal을 되돌리고(`af:af-cli/src/journal.rs:702`의 함수. 생성 lock을 쥔 채 부른다. 기존 호출자는 `lifecycle.rs:2689`) 계속한다. 그 뒤 지금 코드대로 워크트리와 journal을 만든다 |
| 7 | genesis 직전에 제어 원장 lock을 다시 잡고 **2번과 3번을 다시** 본다. 묘비나 보류면 journal을 되돌리고 2. 그 run의 genesis가 이미 있으면 그것을 돌려준다. 아니면 그 lock을 쥔 채 `run.created{origin, request_id}`를 포함한 genesis를 쓰고 놓는다 |
| 8 | 지금의 결과 줄을 낸다 |

### 3.5 `af abort` (다시 쓴다)

```
af abort [--run <run>] [--request <uuid> | --origin <origin>] [--cause user|hold] [--budget <초>]
```

- `--run`: §6.4. 완료된 run(`desired == done`)이면 표지를 공개하고 범위를 끝낸 뒤(남은 워커가 끝난다) 원장에 쓰지 않고 0으로 끝난다(표준 출력 `{"already":"done"}`).
- `--request <uuid>`: 제어 원장 lock 아래에서, 그 요청의 run에 genesis가 있으면 lock을 놓고 `--run`과 같이 한다. 없으면 묘비를 적고 놓는다. 그 뒤 `start.requested.run`의 시작 journal이 남아 있고 그 starter(생성 lock의 보유자 기록)가 죽었으면 journal을 되돌린다(지금 코드의 "journal만 있는 run의 abort", `af:af-cli/src/journal.rs:696`). starter가 살아 있으면 그대로 둔다(starter가 7단계에서 묘비를 보고 스스로 되돌린다. 그 뒤에 죽으면 sweep이 되돌린다).
- `--origin <origin>`: 같은 lock 아래에서 그 origin의 **가장 최근 `start.requested`**를 찾아 `--request`와 같이 한다. 없으면 2.
- **워커 잎 안에서 부르면**(§5.3으로 안다): 표지만 공개하고 종료 코드 4로 끝난다. cgroup 파일에 쓰지 않는다. 그 run의 감독자가 이어받는다(§4.5).
- `--budget`: 이 명령이 쓸 총 시간(기본 20초). §12.
- 종료 코드: 0 수렴. 4 접수됐고 남은 것이 있다. 1 표지조차 공개하지 못했다.
- **relay하지 않는다**(§14).

### 3.6 `af reconcile`

```
af reconcile [--run <run> | --all] [--timeout <초>] [--end-workers]
```

§6. `--all`은 이 저장소의 모든 run. 출력은 §6.3. 종료 코드: 0 남은 것 없음, 4 남음. relay하지 않는다.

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
- 완료 sha는 기존의 `af status --run <run> --summary`가 낸다: `jq -r .summary.sha`(`af:af-cli/src/summary.rs:127`).

### 3.8 `af publish`

```
af publish --run <run> [--base <브랜치>] [--draft]
```

`run.done`이 있을 때만 한다(아니면 2). 완료 sha(§3.7의 `.summary.sha`)를 브랜치 `af/<run의 앞 12자>`로 push하고 `gh pr create`를 부른다. 성공하면 제어 원장에 `pr.opened`. 이미 있으면 그것을 내고 0. `gh`가 없거나 인증이 없으면 1이고 아무것도 적지 않는다.

### 3.9 (M1 이후) `af pause`, `af resume`, `af hold`, `af project`, `af merge`

해당 단위의 파일.

### 3.10 `af doctor` (넓힌다)

출력에 더한다: **`pending_cleanup: [{run 또는 request_id, pending, recovery}]`**(이 저장소에서 정리가 남은 것 전부. §0의 "보인다"), `scope: {grade, root, can_freeze, can_kill, lock_evidence, containment: "landlock" | "none"}`, `recovery: {timer: true|false}`(§6.6), `self: {exe, sha256, version}`, 그리고 보증 밖인 것의 목록(`limits`: managed task, 브로커 실행, 후속 호출 없음).

---

## 4. 실행 범위

### 4.1 등급 (이 표가 유일한 정의다)

| 등급 | 조건 | 끝내기 | "프로세스 0"의 근거 | lock 보유자 확인 | 단위 |
|---|---|---|---|---|---|
| A | 범위의 뿌리가 쓸 수 있는 cgroup v2이고 `cgroup.kill`·`cgroup.freeze`·`cgroup.events`가 있다. **`/proc/locks`를 읽을 수 있다.** Landlock을 쓸 수 있다. 호출자가 root든 위임받은 사용자든 같다 | `cgroup.kill` | 커널(`cgroup.events`의 `populated 0`) | `/proc/locks` | M0 |
| C | 위 가운데 하나라도 없다(Linux) | 프로세스 그룹 신호, cwd 검색 | 보장하지 않는다 | `/proc/locks`(있으면) | M4 |
| D | macOS | 프로세스 그룹 신호, cwd 검색 | 보장하지 않는다 | 없다(보유자 기록만) | M4 |

"B"라는 등급은 없다. M0는 등급 A에서만 돈다. 아니면 `af scope init`이 무엇이 없는지 말하고 78로 끝나고, `af scope exec`도 78이다.

### 4.2 범위의 위치 — run에 고정한다

- **틀.** `<state>/scope.json`: `{"schema":1,"root":"<절대 경로>","grade":"A"}`. `root`는 `afdesk` 디렉터리 자체다. 만드는 것은 `af scope init`뿐이다. `--root`를 주면 그 디렉터리를(없으면 만든다), 안 주면 `/proc/self/mountinfo`의 cgroup2 마운트 아래에서 호출자 자신의 cgroup의 부모에 `afdesk`를 만든다. §4.1의 조건을 전부 검사한다.
- **run의 것.** `af start`는 genesis를 쓰는 lock 구간에서 `<run 디렉터리>/scope.json`을 쓴다: 틀의 내용에 `"state_root":"<그때 해석한 상태 뿌리>"`를 더한 것. 틀이 없으면 쓰지 않는다. **한 번 쓰면 바꾸지 않는다.**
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

- **잎 안의 프로세스는 cgroup 파일에 쓰지 않는다.** af가 워커 잎 안에서 불렸으면(§5.3) 이 표의 연산을 하나도 하지 않는다. 그 잎 안의 `af continue`가 띄우는 verify 게이트·provision·리뷰어는 새 잎을 만들지 않고 그 워커 잎의 구성원으로 남는다.
- **신호의 대상.** 등급 A에서 af가 프로세스를 끝내는 방법은 셋뿐이다. (1) `cgroup.kill`. (2) §6.5의 lock 보유자. (3) **워커 잎 안의 af가 자기가 직접 띄운 자식의 프로세스 그룹**(게이트의 시간 초과, 인터럽트). 그 그룹의 구성원은 그 af의 후손이고, 워커의 후손은 잎을 벗어날 수 없으므로(§5.4) 같은 잎의 구성원이다. 감독자의 "입양된 자식 정리"(`af:af-sandbox/src/supervise.rs:114`, `:1023`)와 감독자가 보내는 프로세스 그룹 신호(`:979`)는 등급 A에서 쓰지 않는다.

### 4.4 영수증

`<run 디렉터리>/scope/<잎>.json`. 두 번 쓴다(원자적 rename).

```json
{"schema":1,"state":"preparing","run":"…","leaf":"worker-1","role":"worker","task":"t1","attempt":1,
 "supervisor":{"pid":1234,"start_time":567890},"boot_id":"…","created":1700000000}
{"schema":1,"state":"admitted", … 위와 같고 …, "child":{"pid":1240,"start_time":567901},"argv0":"claude"}
```

`supervisor_alive` = `boot_id`가 지금과 같고, 기존의 `still_running(pid, start_time)`(`af:af-sandbox/src/supervise.rs:173`)이 참이다. 그 함수는 좀비를 죽은 것으로 본다. 직접 `/proc`을 읽어 다시 구현하지 않는다. 영수증이 없는 잎은 감독자가 죽은 것으로 본다. 판정의 근거는 커널이고 영수증은 "누가 띄웠나"의 기록이다.

### 4.5 감독자

`af scope exec`(그리고 범위 밖에서 verify·리뷰어를 띄우는 af)는 다음을 지킨다.

- **fork는 주 스레드에서.** 지금의 `spawn_admitted`(`supervise.rs:812`)는 `command.spawn()`을 범위 스레드에서 부른다(`:825`). 뒤집는다: spawn은 부르는 쪽 스레드, 승인 콜백은 범위 스레드. 그대로 두고 `PR_SET_PDEATHSIG`를 넣으면 자식이 `exec` 직후 죽는다(실측).
- 자식의 `pre_exec` 순서: `prctl(PR_SET_PDEATHSIG, SIGKILL)` → `getppid() == 1`이면 `_exit(127)` → 잎에 가입 → (워커 역할이면) §5.4의 쓰기 차단 → 승인 바이트를 기다린다.
- **표지를 본다.** 감독 루프에서 0.5초마다 그 run의 `abort.intent`를 `stat`한다. 생겼으면: 자기 잎을 끝낸다 → 그 run에 §6의 조정을 수렴할 때까지 돈다(남은 것이 lock 보유자뿐이면 60초 뒤 그만둔다) → 끝난다. 표지가 있는 동안에는 자식이 끝났어도, 부모가 죽었어도 조정을 마치기 전에는 끝나지 않는다.
- 자식이 끝나면(표지 없음): 자기 잎을 끝내고 지우고 영수증을 지우고 자식의 종료 코드로 끝난다.
- 자기 부모가 죽으면(`PR_SET_PDEATHSIG(SIGTERM)`을 자신에게 걸고 1초마다 `getppid()`도 본다): 자기 잎을 끝내고 위와 같이 한다.
- SIGINT·SIGTERM·SIGHUP: `--stdio inherit`에서는 터미널이 자식에게도 보낸다. 감독자는 자식을 2초 기다린 뒤 자기 잎을 끝낸다.

---

## 5. 게이트

### 5.1 실행 게이트와 승인 순서

`af scope exec`와 `af work`가 쓴다.

| 단계 | 하는 일 | 실패하면 |
|---|---|---|
| 1 | run lock을 **5초**까지 기다려 잡는다 | `busy`(3) |
| 2 | `intent_pending`이면 §6.5의 승격을 하고 거부. `desired(run) == live`인지 본다 | `run_not_live`, `on_hold` |
| 3 | 요청한 `(task, attempt)`가 그 task의 가장 최근 `attempt.reserved`와 같다 | `stale_attempt` |
| 4 | 구성원이 있는 `worker-*` 잎이 없다. 있으면: `supervisor_alive`가 거짓인 잎은 끝내고 지운 뒤 다시 본다 | `already_running` |
| 5 | 잎을 만든다. 영수증(`preparing`)을 쓴다. 주 스레드에서 fork한다. **`<잎>/cgroup.procs`에 자식 pid가 보일 때까지 5초** 기다린다(자식의 통지가 아니라 커널을 본다. 자식이 가입 직후 동결돼도 된다) | 잎을 끝내고 지운다. 1 |
| 6 | lock을 쥔 채 2번을 **다시** 본다(표지 포함). 통과하면 영수증(`admitted`)을 쓰고 상태 줄을 쓴다 | 잎을 끝내고 지운다. `run_not_live`. 표지를 본 것이면 이 프로세스가 조정을 이어받는다(§4.5) |
| 7 | 승인 바이트를 보낸다(자식이 `exec`한다). lock을 놓는다 | |

- 5와 7 사이에서 감독자가 죽으면 자식은 `PR_SET_PDEATHSIG`로 죽고, 남은 잎은 "감독자가 죽은 잎"이다(4번과 조정이 끝낸다).
- 표지는 lock 없이 공개되므로 6번 직후에 생길 수 있다. 그 경우는 취소 절차의 끝내기(§6.4의 3단계)와 기록 뒤의 조정이 끝낸다.

### 5.2 범위 밖의 af가 run을 위해 일할 때 — control 잎

워커 잎 **밖**에서 도는 af가 그 run의 verify·provision·리뷰를 하려 할 때(사람이 터미널에서 부른 `af continue`, M2의 진행 루프):

1. **디렉터리를 만들거나 프로세스를 띄우기 전에** 5.1의 1·2단계를 지나 자기 자신을 잎 `control-<pid>`에 넣는다(`join_self`). 영수증을 쓴다. 쓰기 차단은 걸지 않는다(자기가 verify 잎을 만들어야 한다. 그 af는 워커가 아니다). 거부면 종료 코드 2이고 아무것도 만들지 않는다.
2. 프로세스를 띄울 때마다 5.1의 1·2·5·6·7을 한다(잎은 `verify-<seq>` 등, `--stdio pipe`).
3. 끝날 때 자기 잎을 지운다.

- 그래서 취소의 끝내기가 그 af도 끝내고, "범위가 비었다"는 그 af가 없다는 뜻이 된다. 취소가 끝난 뒤에 깨어나 verify 디렉터리나 캐시를 다시 만드는 프로세스가 남지 않는다. 범위 밖에 남는 것은 중단 명령, 감시자, 감독자뿐이다.
- `--approve`처럼 원장에 한 줄 쓰고 끝나는 호출은 들어가지 않는다. 그런 호출은 commit gate(§2.3)가 막는다.
- 워커 잎 **안**의 af는 §4.3대로 잎을 만들지 않는다(이미 구성원이다).

### 5.3 호출자 유도

지금의 규칙(`af:af-cli/src/principal.rs`)에 한 줄을 더한다: **자기 cgroup(`/proc/self/cgroup`)의 경로가 `…/run-<run>/worker-*`로 끝나고, 그 앞부분이 그 run의 `scope.json`의 `root`와 같으면 "워커 잎 안"이고, 사람 주체가 아니다.** 환경 변수의 표지보다 먼저 본다. 그 밖은 그대로다.

- 기준 코드에서 승인(`af continue --approve <token>`)은 사람 주체를 요구한다(`af:af-cli/src/lifecycle.rs:1258`, `:1322`). 그래서 **승인은 잎 밖에서 사람이 부른다.** 워커가 건네받은 토큰으로 대신 승인하는 길은 M0에 없다(4·5판의 그 문장을 지웠다).
- 워커 잎 안에서 되는 것: `continue`(진행), `status`, 사용자의 말을 적는 `decision answer`(기준 코드가 허용하는 범위에서), 자기 run의 `abort`.

### 5.4 워커의 환경과 차단

| 항목 | 값 |
|---|---|
| `AGENT_FLOW_STATE_ROOT` | 그 run의 `scope.json`의 `state_root` |
| `PATH` | 감독자 실행 파일의 디렉터리 + `:` + 원래 값 |
| `AF_RUN`, `AF_SCOPE_LEAF` | run id, 잎 이름 |
| `DBUS_SESSION_BUS_ADDRESS` | 지운다(보증은 아니다) |
| `AF_TEST_*` | 시험 빌드에서만 그대로 넘긴다 |
| **cgroup 쓰기 차단** | `pre_exec`에서 Landlock 규칙을 건다: 쓰기 계열 권한(`WRITE_FILE`, `MAKE_*`, `REMOVE_*`, `TRUNCATE`)을 다루되, **`/proc/self/mountinfo`에 보이는 모든 cgroup2 마운트 지점**(파일시스템 종류가 `cgroup2`인 줄 전부. 하위 디렉터리를 다른 곳에 bind한 것도 그 줄로 나온다)을 **뺀** 곳에 허용한다. 뺄 지점마다 `/`에서 그 지점까지의 경로를 따라 내려가며 형제 디렉터리들에 허용 규칙을 준다. `af:af-sandbox/src/landlock.rs`의 도우미를 쓴다 |

- **보증의 범위.** 범위가 담는 것은 워커의 후손이다. 이미 떠 있는 다른 서비스에 부탁해 만든 프로세스는 담기지 않는다(§0의 "그 밖").
- Landlock을 쓸 수 없으면 등급 A가 아니다(§4.1).

### 5.5 시작 게이트

§3.4의 2번과 7번.

---

## 6. 조정

### 6.1 `desired`마다 하는 일

| `desired` | 동작 |
|---|---|
| `aborted` | §6.2. **lock 없이 한다**(끝 상태라 되돌아가지 않는다. 승격과 claim만 lock 아래) |
| `paused`, `held` (M1) | 아래 규칙으로: 모든 잎을 끝낸다 → verify 디렉터리와 index.lock을 지운다(claim은 둔다) → 빈 잎을 지운다 → 동결을 푼다 |
| `done` | 아래 규칙으로: 기록 없는 동결을 푼다. `verify-*`·`provision-*`·`review-*`·`control-*` 잎을 끝내고 지운다. 워커 잎은 `supervisor_alive`면 둔다. **표지가 있거나 `--end-workers`면 워커 잎도 끝내고, §6.2의 3·5·6·7·8을 한다**(원장에는 쓰지 않는다) |
| `live` | 아래 규칙으로: (a) 범위가 동결돼 있으면 푼다 (b) `supervisor_alive`가 거짓인 워커 잎을 끝내고 지운다 (c) 주인 af가 죽은 `verify-*`·`provision-*`·`review-*` 잎을 **끝낸 뒤** 그 디렉터리를 지운다 |

**끝 상태가 아닌 run의 규칙.** `desired`가 `aborted`가 아니면, 잎을 끝내거나 지우거나 동결을 푸는 동작은 **run lock을 쥔 채, 그 lock 아래에서 `desired`와 대상(잎의 `supervisor_alive`)을 다시 읽은 뒤에** 한다. 처음 읽은 것과 다르면 그만둔다. 재개(`af resume`)와 게이트도 같은 lock을 잡으므로, 낡은 조정이 재개된 run의 새 워커나 새로 붙은 워커를 끝내지 못한다. lock은 5초 기다리고(§6.5의 보유자 종료 규칙 포함), 못 잡으면 `pending`에 `lock_holder`로 남긴다.

### 6.2 `aborted`의 순서

| 순서 | 동작 | 이름(§6.3) | 장애점(§13) |
|---|---|---|---|
| 1 | 범위에 `cgroup.kill`. `populated 0`까지 기다린다 | `leaf:<잎>` | `reconcile.killed` |
| 2 | `intent_pending`이면 §6.5의 승격. **원장이 손상돼 승격할 수 없으면** 지금 코드의 끝 표지(`aborted.json`)를 쓴다(취소 명령만이 아니라 조정도 한다). 읽을 수 없으면(입출력 오류) `ledger_unreadable`로 남긴다 | `promote` | `reconcile.promoted` |
| 3 | verify 디렉터리와 run별 캐시(`<state_root>/verify/<repo_id>/<run>/`와 그 run의 캐시 디렉터리), 영수증을 지운다 | `verify_dir`, `receipt` | |
| 4 | claim을 놓는다(run lock 아래) | `claim` | `reconcile.claim` |
| 5 | 시작 journal이 남았으면 되돌린다 | `start_journal` | |
| 6 | index.lock을 지운다(아래) | `index_lock` | `reconcile.residue` |
| 7 | 빈 잎과 범위를 지운다 | `rmdir` | `reconcile.rmdir` |
| 8 | **주인이 죽은 부속 파일**을 지운다: `abort.intent.*.tmp`(이름의 pid·시작 시각이 `still_running`이 아니다), `*.owner`(그 pid가 `/proc/locks`의 보유자가 아니다), `guard.pid`와 `timer.unit`(가리키는 것이 없다) | `stale_files` | |

- 3–7은 1이 `populated 0`을 확인한 뒤에만 한다. `intent_pending`인 동안에는 동결을 풀지 않고 잎을 지우지 않는다.
- **index.lock.** 위치는 그 run에 등록된 워크트리의 git 디렉터리 아래 `index.lock`이다. **지우는 조건은 셋 모두**다: (a) 범위가 `populated 0`이다 (b) 그 git 디렉터리와 관련된 `git` 프로세스가 범위 밖에 **없다**: `comm`이 `git`으로 시작하는 프로세스 가운데 cwd가 그 워크트리 아래이거나, 명령줄이나 환경(`GIT_DIR`, `GIT_WORK_TREE`, `-C`, `--git-dir`, `--work-tree`)에 그 워크트리나 git 디렉터리의 경로가 있는 것 (c) 지우기 직전의 inode와 mtime이 처음 본 것과 같다. **(b)가 거짓이면 lock이 아무리 오래됐어도 지우지 않는다**(`pending`, `why: git_running_outside_scope`). 살아 있는 남의 git을 깨뜨리지 않는다. 나이 조건(`policy.stale_lock_min_age_s`)은 등급 C·D에서만 (a) 대신 쓴다.

### 6.3 출력

```json
{"run":"…","desired":"aborted","done":["leaf:worker-1","promote","claim"],
 "pending":[{"what":"index_lock","why":"git_running_in_worktree"}],"converged":false}
```

`what`: `leaf:<잎>`, `promote`, `thaw`, `verify_dir`, `receipt`, `claim`, `start_journal`, `index_lock`, `rmdir`, `lock_holder`, `ledger_unreadable`.

### 6.4 `af abort --run`의 절차

명령은 시작할 때 절대 마감(`--budget`, 기본 20초)을 정하고 모든 단계에 남은 시간을 넘긴다(§12).

| 단계 | 동작 | 장애점 |
|---|---|---|
| 0 | SIGPIPE·SIGHUP 무시. 워커 잎 안이면: 2단계만 하고 종료 코드 4 | `abort.start` |
| 1 | 감시자를 뗀다(§6.6). OS 타이머를 건다(§6.6. 있을 때만) | `abort.guard` |
| 2 | 표지를 공개한다(§2.3). 쓰지 못하면 종료 코드 1. 등급 A에서 commit gate를 끝내 못 잡으면 종료 코드 3. 둘 다 **취소는 접수되지 않았고 바뀐 것이 없다** | `abort.intent_linked`, `abort.intent_written` |
| 3 | 범위 동결을 쓰고(기다리지 않는다) 범위를 끝낸다. `scope.json`이 없으면 건너뛴다 | `abort.frozen`, `abort.killed` |
| 4 | run lock(5초). 못 잡으면 §6.5의 보유자 종료 뒤 다시(5초). 그래도 못 잡으면 `pending: lock_holder`와 종료 코드 4 | `abort.locked` |
| 5 | lock 아래: 원장을 읽는다. 읽을 수 없으면(입출력 오류) `pending: ledger_unreadable`과 종료 코드 4. 손상이면 지금의 끝 표지(`aborted.json`) 경로. `run.aborted`나 `run.done`이 있으면 놓는다. 없으면 동결을 다시 쓰고 `frozen 1`을 기다린 뒤(5초. 안 되면 끝내기를 한 번 더, 그래도 안 되면 놓고 4) `run.aborted{cause, via:"command"}`를 적고 놓는다 | `abort.recorded` |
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
- **끝내도 되는 경우.** (a) 중단 명령이 5초를 기다렸다 (b) 승격을 하려는 쪽이 5초를 기다렸다 (c) 보유자 기록의 `since`가 60초(실시간)를 넘었다 (d) 보유자가 동결된 범위의 구성원이다 (e) commit gate를 1초 기다렸다.
- **승격.** `intent_pending`을 본 **잎 밖의** af가 한다: run lock 아래에서 범위 동결을 쓰고 `frozen 1`을 기다린 뒤(5초) `run.aborted{cause: 표지의 cause, via: "promotion"}`를 적는다. 그 뒤 자기 일은 하지 않고 종료 코드 2(`run_not_live`)다(조정, 중단 명령, 감독자는 계속한다).
- **언제 표지를 보는가.** run lock을 잡은 직후, 그리고 **원장에 덧붙일 때마다**(commit gate 아래에서, §2.3). 덧붙이기에서 표지를 봤으면 그 레코드를 쓰지 않는다. 잎 밖이면 승격하고, **워커 잎 안이면 승격하지 않고**(동결을 쓸 수 없다) 종료 코드 2로 끝난다.
- **정지 기록의 규칙.** `run.aborted`와 `run.paused`는 누가 쓰든 run lock 아래에서 `frozen 1`을 확인한 뒤에만 쓴다(범위가 없으면 확인할 것이 없다).

### 6.6 조정을 이어받는 주체

표지가 공개된 뒤(= 취소가 접수된 뒤) 조정을 끝까지 가져가는 주체다. **하나라도 살아 있으면 수렴한다.** 진행 가정(§0)은 "마지막 줄 가운데 하나가 한 번은 온다"다.

| 주체 | 규칙 | 있는 조건 |
|---|---|---|
| 중단 명령 | §6.4의 6단계 | 죽지 않았다 |
| 감시자 | `setsid`한 손자 프로세스, 표준 입출력은 `/dev/null`. 2초마다 그 run의 조정을 **완전하게** 한다(§6.5의 5초 대기와 보유자 종료 포함). **끝나는 조건은 셋 모두다**: 자기를 뗀 명령이 끝났다, 표지가 없거나 조정이 수렴했다, 범위에 기록 없는 동결이 없다. 120초가 지나도 수렴하지 못했으면 OS 타이머를 건 뒤(되면) 끝난다. `guard.pid`에 자기를 적고, 살아 있는 감시자가 있으면 새로 띄우지 않는다 | 죽지 않았다 |
| 그 run의 감독자 | §4.5의 "표지를 본다" | 그 run에 살아 있는 감독자가 있다 |
| 다음 af 호출(sweep) | run lock이나 제어 원장 lock을 잡는 모든 동사는 자기 일을 하기 전에, 같은 저장소에서 정리가 남은 run과 **요청**(묘비가 있는데 시작 journal이 남은 것, §3.5)을 2초 동안 조정한다. **2초 안에 수렴하지 못한 것마다 감시자를 뗀다**(살아 있는 감시자가 없으면). 그래서 후속 호출 **한 번**이면 된다: 멈춘 lock 보유자를 5초 기다려 끝내는 일은 감시자가 한다 | 누군가 그 저장소에서 af를 부른다 |
| OS 타이머 | 표지를 공개한 명령과, 미수렴으로 끝나는 감시자가 건다: `systemd-run --user --quiet --collect --on-active=15 --unit afdesk-reconcile-<run 앞 8자> --working-directory=<저장소의 절대 경로> --setenv=AGENT_FLOW_STATE_ROOT=<그 run 의 state_root> <af 절대 경로> reconcile --run <run> --rearm`. `--rearm`은 그 조정이 미수렴으로 끝나면 같은 타이머를 다시 건다(스무 번까지). 건 것을 `<run 디렉터리>/timer.unit`에 적는다. 실패하면(사용자 systemd 없음) 조용히 넘어간다 | 사용자 systemd가 있다 |
| 데스크톱 (M1) | 10초마다 `af reconcile --all --timeout 5` | 떠 있다 |

- `cleanup.recovery`는 **지금 실제로 있는 것**만 낸다: `guard`(그 pid가 `still_running`), `supervisor`(살아 있는 감독자가 있다), `timer`(`timer.unit`에 적힌 단위가 `systemctl --user is-active`로 살아 있다). 비어 있으면 "다음 af 호출이 정리한다"는 뜻이다.
- **고장 모델의 밖**(§0): 위가 전부 없고 그 뒤로 아무도 af를 부르지 않으면 수렴하지 않는다. 그때도 표지가 있으므로 새 실행은 거부되고, 상태는 보이고, `af reconcile --all` 한 번이 끝낸다.

---

## 7. 데스크톱과 af (M1)

착수 전 설계 게이트는 6판에서 모두 닫았다. M1 이후의 레코드, 동사, 스키마는 §15–§23에 있다. **§1–§6, §8, §11–§14는 M0의 계약이고 6판에서 바꾸지 않았다.**

### 7.1 호출기

포크에서 `af`를 실행하는 코드는 한 파일(`apps/server/src/af/invoke.ts`)이다.

```ts
export interface AfCall { argv: string[]; cwd: string; kind: "read" | "write"; timeoutMs?: number }
export interface AfResult { code: number; stdout: string; stderr: string; timedOut: boolean }
export function af(call: AfCall): Promise<AfResult>
export function scopeExecArgv(run: string, task: string, attempt: number, statusFile: string, argv: string[]): string[]
```

- 실행 파일은 `tools.lock.json`의 `af.path`다. `PATH`를 찾지 않는다. `AGENT_FLOW_STATE_ROOT`를 명시한다. 사람의 화면 조작에서 온 호출에만 `AF_HOST_SESSION`을 붙인다.
- 기한: 쓰기 60초(`start`는 600초), 읽기 10초. 넘으면 SIGTERM, 2초 뒤 SIGKILL.
- 호출마다 `<home>/af-calls.jsonl`에 `{"seq","kind","argv","exe","code"}` 한 줄.

### 7.2 변환표

`apps/server/src/af/routes-table.ts`. 화면 조작 하나에 af 호출 하나다. 조작 목록은 `M1.md` §4. 응답은 af의 종료 코드와 표준 출력을 그대로 담는다. 데스크톱이 결과를 해석해 다른 af 호출을 잇지 않는다.

### 7.3 붙이기 루프

`card_state == "IDLE"`이고 `host`가 이 데스크톱의 호스트 id(§15.3)인 카드에 러너가 `af scope exec`로 워커를 붙인다. 거부는 건너뛴다. 대상의 원본은 제어 원장이다(`start.requested.host`, `host.claimed`). 서버 DB에 두지 않는다.

### 7.4 세션 입출력

메시지, steer, interrupt, 도구 승인 질문의 응답, 메시지 큐는 CodeDen 그대로다. af를 부르지 않는다.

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
 10. 복구 사유가 "중단만 가능"(af:af-cli/src/recovery.rs:45-65) → BLOCKED
 11. 구성원이 있는 잎이 하나라도 있다                           → WORKING
 12. 그 밖                                                  → IDLE
```

---

## 9. 데이터베이스 (M1)

- 투영 DB(`<home>/projection.db`)는 `af status --board`의 스냅숏으로만 채운다. 지워도 된다.
- 서버 DB의 표와 열 이름에 `abort`, `cancel`, `pause`, `hold`, `card_state`, `approval_answer`, `desired`가 들어가면 스키마 검사가 실패한다(기존 열은 허용 목록에 이유와 함께).
- 스키마는 §20.

## 10. watch의 줄

`af status --watch --events`의 줄 형식은 지금 그대로다(`af:af-cli/src/watch.rs:129-155`). 호스트는 줄의 내용을 쓰지 않고, 줄이 오면 `af status --board`를 다시 읽는다. watch가 종료 코드 1(3,600초 또는 1,000줄, `watch.rs:23-27`)이면 바로 다시 띄운다.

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

**어느 것도 실패가 아니다.** 호스트는 이 코드들로 세션을 실패로 만들거나 실패 항목을 만들지 않는다.

---

## 12. 기한

**명령의 총 예산.** `af abort`는 시작할 때 절대 마감을 하나 정한다(기본 20초). 각 단계의 기한은 `min(아래 값, 남은 시간)`이다. 남은 시간이 0이면 그 자리에서 종료 코드 4로 끝내고 나머지는 §6.6의 주체에게 넘긴다. 행렬의 관측 기한 30초는 이 예산과 감시자의 한 바퀴(2초 간격, 조정 10초)를 합친 것보다 크게 잡은 값이다.

| 기다리는 것 | 기한 | 넘으면 |
|---|---|---|
| commit gate | 1초 + 보유자 종료 뒤 1초 | 등급 A: 표지를 공개하지 않고 종료 코드 3. 등급 C·D: 잡지 않고 진행 |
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
| `AF_TEST_IDENTITY=path` | `ws.allocated.identity`의 inode와 생성 시각(`af:af-cli/src/start.rs:4682`, `af:af-boundary/src/repo.rs:76`)을 그 경로의 sha256에서 만든 값으로 대신한다(쓸 때와 비교할 때 모두). 같은 절대 경로에 다시 만든 저장소의 원장이 바이트로 같아지게 한다 |
| `AF_TEST_ID_SEED=<파일>` | 원장에 들어가는 모든 무작위 값을 `sha256(씨앗 ‖ 카운터)`에서 만든다: run id **전체**(UUIDv7의 시각 부분 포함, `start.rs:2125`), `nonce`, `call_id`, run 비밀 |
| `AF_TEST_LOCK_DEADLINE_S=<초>` | 60초짜리 lock 기한과 보유 나이 기준을 줄인다(실시간) |
| `AF_TEST_DISABLE=<장치>[,…]` | **주체마다 따로 끈다**: `sweep`(다음 af 호출의 조정과 인계), `guard`(감시자를 떼지 않는다), `timer`(OS 타이머를 걸지 않는다), `sup_watch`(감독자의 표지 감시). 장치: `spawn_gate`, `cgroup_kill`(끝내기를 프로세스 그룹 신호로), `intent`(표지 없이 lock → 동결 → 기록), `lock_evidence`, `frozen_wait`, `pre_record_kill`(§6.4의 3단계 끝내기와 §6.2의 1번을 건너뛴다. 구성원이 살아 있는 채로 기록·승격에 닿게 한다), `gate_recheck`, `commit_gate`, `relock_recheck`, `landlock`, `control_leaf`(§5.2의 자기 가입), `sweep_handover`(sweep이 감시자를 떼지 않는다), `sweep_requests`(sweep이 요청을 보지 않는다), `run_scope_pin`(run의 `scope.json` 대신 호출자의 틀을 쓴다) |

**장애점 이름.** `seams.selftest`(시험 빌드의 `af doctor --seam-selftest`가 닿는다. 하네스 자신의 시험용), `abort.start`, `abort.guard`, `abort.intent_linked`(`link()` 직후, 임시 파일을 지우기 전), `abort.intent_written`, `freeze.confirmed`(`frozen 1`을 확인한 직후. 기록·승격의 앞에 찍힌다), `holder.pidfd_opened`(§6.5의 3단계 뒤), `abort.frozen`, `abort.killed`, `abort.locked`, `abort.recorded`, `reconcile.killed`, `reconcile.promoted`, `reconcile.claim`, `reconcile.residue`, `reconcile.rmdir`, `reconcile.read`(끝 상태가 아닌 run의 `desired`를 처음 읽은 직후), `scope.locked`, `scope.joined`(5단계 뒤), `scope.admitted`(6단계 뒤, 승인 바이트 전), `start.requested`, `start.worktree`, `start.genesis`, `continue.locked`(진행 동사가 run lock을 잡은 직후), `append.checked`(덧붙이기가 표지를 확인한 직후, rename 전), `verify.joined`(control 잎에 가입한 직후), `verify.unlocked`(run lock을 놓은 직후, 디렉터리를 만들기 전), `verify.provisioned`, `verify.leaf_admitted`, `start.before_create_lock`, `abort.tombstoned`(묘비를 적은 직후), `ledger.corrupt_on_read`(`fail`만: 원장을 읽을 때 손상된 것처럼 한다). 각 지점은 그 코드를 넣는 패키지가 함께 넣고, 그 패키지의 시험이 한 번 이상 닿는다.

---

## 14. 실행 파일 고정과 relay

`<state>/tools.lock.json`:

```json
{"schema":1,"af":{"path":"/abs/af","sha256":"…","version":"…"},
 "providers":{"claude":{"path":"/abs/claude","sha256":"…"},"codex":{"path":"/abs/codex","sha256":"…"}}}
```

- 만드는 것은 `af tools resolve [--af <경로>] [--claude <경로>] [--codex <경로>]`다(사람이 부른다. **M0에 들어간다**). 찾는 순서: 인자 → 지금 `PATH` → `getpwuid`의 로그인 셸로 `-lc 'command -v <이름>'`. 못 찾은 항목은 비우고 종료 코드 2.
- 읽는 쪽(`af work`, M1의 호출기와 러너)은 `PATH`를 찾지 않는다. 파일이 없거나 항목이 비었으면 "`af tools resolve`를 부르라"로 끝난다(78).
- **relay.** 기준 코드의 af는 작업 디렉터리의 저장소에 설치된 판으로 자신을 바꿔 실행할 수 있다(`af_install::relay`, `af:af-cli/src/main.rs:752`). 규칙:
  - `abort`, `reconcile`, `scope`, `work`, `tools`는 **relay하지 않는다.** 불린 실행 파일이 직접 처리한다. 중단의 길은 저장소의 설치 상태에 기대지 않는다.
  - 그 밖의 동사는 지금대로 relay한다. 다만 relay 대상이 **기능 표지 `afdesk/1`을 갖지 않으면** relay하지 않고 78(`kit_too_old`)로 끝난다. 판 번호로는 가릴 수 없다(기준 커밋과 `main`의 판이 둘 다 `2.0.0-alpha.0`이다). 기능 표지는 설치본의 kit 선언(`af:af-install/src/lib.rs`가 읽는 것)에 `capabilities: ["afdesk/1"]`로 넣는다. 그 항목이 없는 설치본은 표지가 없는 것이다.
  - `af status --board`와 `af doctor`의 `self`는 relay가 끝난 뒤 실제로 처리한 실행 파일이다. 시험은 경로가 아니라 이 값(해시)을 본다.
  - M0의 준비 절차는 대상 저장소의 설치본을 같은 판으로 올린다(`M0.md` C10).

---

# M1 이후의 계약

여기서부터는 M1–M6이 더하는 것이다. M0의 구현은 이 절들을 몰라도 된다. 각 항목 끝의 (M<n>)이 들어오는 단위다.

## 15. 레코드와 파일 (M1 이후)

### 15.1 run 원장

| 레코드 | 필드 | 쓰는 것 | 단위 |
|---|---|---|---|
| `run.paused` | `cause: "user" \| "hold" \| "request"`, `hold_gen?` | `af pause` | M1 |
| `run.resumed` | — (같은 덧붙이기에서 `attempt.reserved{cause: "resume", nonce, supersedes_attempt}`) | `af resume` | M1 |

`af:af-core/src/record.rs`에 두 구조체와 `AttemptCause::Resume`을 더하고, `af:af-core/src/next.rs`에서 `run.paused` 뒤에 `run.resumed`가 없으면 진행 결정을 내지 않게 한다. 옛 판의 af는 이 레코드가 있는 원장을 읽지 못한다(§2의 방침 3).

### 15.2 제어 원장

| 레코드 | 필드 | 쓰는 것 | 범위 | 단위 |
|---|---|---|---|---|
| `start.requested`(선택 필드 추가) | `host?: string`(이 카드의 워커를 붙일 호스트 id), `start_args?: string[]`(다시 부를 때 필요한 `af start`의 인자 전부. 합쳐 64 KiB까지. 넘으면 2) | `af start --request-id --host <id>` | repo | M1 |
| `host.claimed` | `origin`, `host` | `af host claim` | repo | M1 |
| `hold.set` | `gen`(그 원장에서 1부터 증가), `mode: "pause" \| "cancel"`, `by` | `af hold` | repo(M1), global(M3) |
| `hold.cleared` | `gen` | `af hold --clear` | repo, global | M1, M3 |
| `project.added` / `project.removed` | `id`(저장소 common 디렉터리 절대 경로의 sha256 앞 12자), `path` | `af project` | global | M1 |
| `pr.merged` | `run`, `sha`, `observed: bool` | `af merge` | repo | M2 |

카드의 호스트 = 그 origin의 가장 최근 `host.claimed.host`, 없으면 가장 최근 `start.requested.host`, 없으면 없음(아무 데스크톱도 붙이지 않는다. 사람이 `afx work`로 붙인다).

### 15.3 파일

| 파일 | 내용 | 단위 |
|---|---|---|
| `<run 디렉터리>/pause.request` | `{"schema":1,"run","leaf","supervisor":{"pid","start_time"},"boot_id"}`. 표지와 같은 방식으로 공개한다(임시 파일 → `link`). 워커 잎 안의 `af pause`가 쓴다 | M1 |
| `<state>/host-id` | 이 설치의 호스트 id(uuid). 처음 필요할 때 만든다 | M1 |
| `<state>/install/<version>/`, `<state>/install/current` | 설치본이 둔 `af`와 그 판. `current`는 심볼릭 링크(§23) | M5 |

### 15.4 `desired`의 4·5번

§2.4의 4번(`paused`)과 5번(`held`)이 M1에서 켜진다. 5번의 "제어 원장"은 그 저장소의 제어 원장과 전체 제어 원장 둘 다다(M3). 어느 하나라도 풀리지 않은 `hold.set`이 있으면 `held`다. 둘의 `mode`가 다르면 `cancel`이 이긴다.

## 16. 동사 (M1 이후)

종료 코드는 §3.1 그대로다. 아래의 모든 동사는 §6.5의 lock 규칙과 §6.6의 sweep을 따른다. `pause`, `resume`, `hold`, `cancel --task`는 중단의 길이므로 `abort`와 같이 relay하지 않는다(§14).

### 16.1 `af pause`, `af resume` (M1)

```
af pause  [--run <run>] [--cause user|hold|request]
af resume [--run <run>]
```

**`af pause`(잎 밖).** 감시자를 뗀다(§6.6) → run lock(5초. 못 잡으면 §6.5의 보유자 종료 뒤 5초. 그래도 못 잡으면 3이고 바뀐 것은 없다) → `desired == live`가 아니면 2 → 범위 동결을 쓰고 `frozen 1`을 기다린다(5초. 안 되면 동결을 풀고 3) → `run.paused`를 적는다. `pause.request`가 있으면 지운다 → lock을 놓는다 → §6.1 `paused`의 조정.

**`af pause`(워커 잎 안).** `pause.request`를 공개하고 종료 코드 4로 끝난다. cgroup 파일에 쓰지 않는다. **그 잎의 감독자**가 0.5초 주기의 감시(§4.5)에서 요청을 보고, 요청의 `supervisor`가 자기와 같으면 잎 밖에서 위 절차를 `--cause request`로 한다. 살아 있는 run이 아니면 요청을 지운다.

**낡은 요청.** 요청의 `supervisor`가 살아 있지 않으면(§4.4의 `supervisor_alive`) 그 요청은 무효다. 조정이 지운다. 다른 감독자는 처리하지 않는다.

**`af resume`.** run lock(60초) → `desired == paused`가 아니면 2(`conflict_state`). `held`면 2(`on_hold`) → 범위에 구성원이 없고 동결이 없는지 본다. 아니면 lock을 놓고 조정을 한 번 돌린 뒤 다시 본다. 그래도 남으면 4 → `pause.request`가 있으면 지운다 → `run.resumed`와 `attempt.reserved{cause: "resume"}`을 한 번의 덧붙이기로 적는다 → 놓는다. 워커를 띄우지 않는다.

일시정지에는 세대 번호가 없다. 낡은 조정은 §6.1의 규칙(lock 아래에서 `desired`와 **그 동작의 전제**를 다시 읽는다)으로 막는다. 전제란: 범위를 끝내는 동작은 "`desired`가 여전히 `paused`", 동결을 풀고 잎을 지우는 동작은 "`desired`가 여전히 `paused`이고 **범위가 비었다**"다. `desired`만 다시 읽으면 두 번째 일시정지가 기록한 직후의 살아 있는 구성원을 풀어 준다(모델 5의 I1b).

### 16.2 `af hold` (M1: 저장소, M3: `--global`)

```
af hold [--global] --pause | --cancel | --clear
```

| 단계 | 하는 일 |
|---|---|
| 1 | 그 범위의 제어 원장 lock 아래에서 `hold.set{gen, mode}`를 적고 놓는다. 이미 풀리지 않은 보류가 있으면: 같은 `mode`면 0, `pause` 위에 `--cancel`이면 새 `hold.set`을 적는다(올리기), `cancel` 위에 `--pause`면 2 |
| 2 | **drain.** 보류가 미치는 저장소마다(저장소 보류면 그 저장소, 전체 보류면 등록된 모든 저장소) 저장소 제어 원장 lock을 한 번 잡았다 놓는다(60초). 진행 중이던 `af start`의 최종 확인(§3.4의 7단계)이 끝나기를 기다리는 것이다 |
| 3 | 조정(§17) |

- `--clear`: 제어 원장 lock 아래에서, 풀리지 않은 보류가 `cancel`이고 그 범위에 **표지 없는 살아 있는 run**이 있으면 2(`hold_unfulfilled`). 아니면 `hold.cleared{gen}`.
- 사람 주체만 부를 수 있다(§5.3, §18).

### 16.3 `af project`, `af host`, `af gc` (M1)

```
af project add <경로> | remove <id> | list
af host claim --origin <origin> [--host <id>]        # --host 를 생략하면 <state>/host-id
af host id
af gc --run <run>                                    # 끝난 run 의 워크트리를 지운다
```

- `project list`의 출력은 JSON 객체 하나다: `{"projects":[{"id","path"}]}`.
- `gc`: `desired`가 `aborted`나 `done`이고 조정이 수렴한(`cleanup.pending`이 빈) run만. 아니면 2. 지금 코드의 워크트리 정리 경로를 부른다.

### 16.4 `af status --all` (M1)

```
af status --all --board
af status --all --watch --events
```

`--board`: `{"schema":"af-board/1","projects":[{"id","path","board":{…§3.7과 §19의 객체…}}],"global":{"hold":null|{"gen","mode"}},"self":{…}}`. `--watch --events`: 등록된 모든 저장소의 줄을 한 줄기로 내고 줄마다 `project` 필드를 더한다. 끝나는 조건은 지금의 watch와 같다. `af reconcile --all`도 등록된 모든 저장소를 돈다.

### 16.5 `af scope exec`의 역할 (M2)

```
af scope exec --role pm|orchestrator --project <id> -- <argv…>
af scope exec --run <run> --role task --task <task> --attempt <n> -- <argv…>     # af 내부(run-tasks)
```

§18.

### 16.6 `af cancel --task` (넓힌다, M2), `af merge` (M2)

```
af cancel --task <task> [--run <run>]
af merge --run <run> --expect <sha>          # 사람만
af merge --run <run> --observed
```

- `cancel --task`: run lock 아래에서 지금처럼 `attempt.cancelled`를 적고 놓는다 → 그 task의 잎(§18.2)을 끝내고 빈 것을 확인한다 → 출력의 `stopped`는 **잎이 빈 것을 확인했을 때만** `true`다. 못 비웠으면 `false`이고 종료 코드 4.
- `merge --expect`: 실행 직전에 PR의 head를 GitHub에서 다시 읽는다. `--expect`와 같고 그 값이 `run.done`의 sha와 같을 때만 병합하고 `pr.merged{observed:false}`를 적는다. 다르면 2(`sha_mismatch`).
- `merge --observed`: 병합하지 않는다. PR이 병합됐고 병합된 head가 `run.done`의 sha일 때만 `pr.merged{observed:true}`를 적는다.

### 16.7 동시 실행 상한 (M2)

저장소 설정의 `max_live_runs`(없으면 상한 없음). `af start`는 §3.4의 7단계에서 그 저장소의 살아 있는 run 가운데 `waiting.kind`(§19)가 `human`·`provider_backoff`·`ci`가 **아닌** 것을 세어, 상한 이상이면 journal을 되돌리고 2(`at_capacity`)로 끝난다. `start.requested`는 남는다(카드는 `QUEUED`).

### 16.8 더하는 거부 코드

| 코드 | 어디서 | 종료 코드 | 호스트의 처리 |
|---|---|---|---|
| `hold_unfulfilled` | `hold --clear` | 2 | "취소가 끝나지 않은 run이 있다"를 보인다 |
| `forbidden_role` | 역할 잎 안의 호출(§18.1) | 2 | 도구 오류로 돌려준다 |
| `needs_human` | PM 잎에서 취소된 origin의 `start` | 2 | INBOX에 올린다 |
| `at_capacity` | `start` | 2 | 건너뜀. 대기열 루프가 다시 본다 |
| `attempt_cancelled` | task 게이트 | 2 | 건너뜀 |
| `sha_mismatch` | `merge` | 2 | 화면에 알림 |

## 17. 보류의 조정 (M1, M3)

- `desired == held`이고 `mode == "pause"`: §6.1 `paused`와 같은 동작(끝 상태가 아닌 run의 규칙 아래에서). 원장에는 쓰지 않는다. 보류가 풀리면 그 run은 다시 `live`다.
- `mode == "cancel"`: **이행 의무.** 조정은 그 범위의 살아 있는 run마다 표지를 공개한다(`cause: "hold"`). 그 뒤는 보통의 취소다(§6.2). 이 의무는 보류 명령이 죽어도, 누가 조정을 하든 같다. `--clear`는 의무가 남아 있으면 거절된다(§16.2). 그래서 취소 보류는 일시정지처럼 풀려 되살아나지 않는다(모델 6의 H4).
- 역할 범위(§18.1): 보류가 미치는 프로젝트의 역할 범위를 끝낸다. 전체 보류면 Orchestrator의 범위도 끝낸다.
- **게이트.** 실행 게이트(§5.1의 2단계), 역할 게이트(§18.1), `af start`의 2·7단계는 저장소 제어 원장과 전체 제어 원장을 모두 읽는다. 전체 제어 원장은 lock 없이 읽는다(rename으로 바뀌므로 읽기는 언제나 완전한 파일을 본다).
- **직렬화의 보증**(모델 6의 H1): 보류 명령이 drain을 마친 뒤에는 새 run이 생기지 않는다. drain 전에 최종 확인을 지난 `af start`는 run을 만들 수 있다. 그 run은 조정이 `held`(또는 취소 의무)로 다룬다.

## 18. 역할 범위, task 잎, control 잎 (M2)

### 18.1 역할 범위

- cgroup `<뿌리>/role-<pm|orchestrator>-<project id|global>/`. 잎은 `session-<n>` 하나다. 영수증은 `<state>/scopes/role-…/session-<n>.json`.
- **역할 게이트.** 프로젝트 제어 원장 lock(5초) 아래에서: 그 프로젝트(와 전체)에 보류가 없다(아니면 `on_hold`). 구성원이 있는 잎이 없다(감독자가 죽은 잎은 끝내고 계속. 아니면 `already_running`). 그 뒤는 §5.1의 5–7단계와 같다(쓰기 차단 포함).
- **수명.** 역할 세션에는 원장이 없다. 중단은 "범위를 끝낸다" 하나다(`af scope end --role pm --project <id>`, 사람만). 일시정지와 재개는 없다. 다시 띄우는 것은 호스트다. 감독자가 죽은 역할 범위는 조정이 끝낸다.
- **호출자 유도**(§5.3에 더한다). 자기 cgroup이 `role-pm-*` 아래면 부를 수 있는 동사는 `status`, `start`뿐이다. `role-orchestrator-*` 아래면 `status`뿐이다. 그 밖은 2(`forbidden_role`). `role-pm-*` 아래의 `af start --origin X`는 X의 가장 최근 요청이 취소된 것이면(묘비, 또는 그 run이 `aborted`) 2(`needs_human`). 환경 변수로는 이 제한이 풀리지 않는다.

### 18.2 task 잎

- managed task의 워커(`af:af-cli/src/managed.rs:850`의 launch)는 그 run의 범위 아래 잎 `task-<task>-<attempt>`에서 뜬다. 승인 순서는 §5.1의 5–7단계다.
- **task 게이트.** run lock 아래에서: `desired == live`, 그 `(task, attempt)`가 최신 예약이고 **`attempt.cancelled`가 없다**(아니면 `attempt_cancelled`), 그 task의 잎에 구성원이 없다.
- 취소된 attempt의 잎에 구성원이 남아 있으면 조정이 끝낸다(§6.1 `live`의 (b)에 더한다). `af cancel --task`가 기록 뒤에 죽는 경우를 위한 것이다(모델 7의 T2).

### 18.3 control 잎

**6.1판에서 M0로 옮겼다. 정의는 §5.2다.** 아래는 그 요약이다.

- 워커 잎 **밖**에서 run을 위해 일하는 af(`af continue`가 provision·verify·리뷰를 하는 동안)는 그 일을 시작하기 전에 §5.1의 1·2단계를 지나 자기 자신을 잎 `control-<pid>`에 넣는다(`join_self`). 쓰기 차단은 걸지 않는다(자기가 verify 잎을 만들어야 한다. 그 af는 워커가 아니다).
- 그래서 취소의 끝내기가 그 af도 끝내고, 조정의 "범위가 비었다"는 그 af가 없다는 뜻이 된다. 범위 밖에 남는 것은 중단 명령, 감시자, 감독자뿐이다(모델 8의 O1).
- `--approve`처럼 원장에 한 줄 쓰고 끝나는 호출은 들어가지 않는다. 프로세스를 띄우거나 verify 디렉터리를 만드는 경로만이다.

## 19. `af-board/1`에 더하는 필드 (M1, M2)

```jsonc
// run 행
{ "host": "…",                                  // (M1) §15.2 의 카드 호스트. 없으면 null
  "pause_request": false,                       // (M1)
  "waiting": { "kind": "none", "since": 0, "retry_at": null } }   // (M2) kind: none | controller | human | provider_backoff | ci
// requests[] 의 항목
{ "host": "…", "start_args": ["…"] }            // (M1)
// 맨 위 수준
{ "control": { "hold": null },                  // (M1) { "gen": 2, "mode": "pause", "scope": "repo" | "global" }
  "cards": [ { "origin": "card:x", "title": "…", "provider": "claude", "host": "…",
               "request_id": "…", "run": null, "card_state": "QUEUED" } ],   // (M1) origin 마다 가장 최근 요청으로 §8 을 계산
  "roles": [ { "role": "pm", "members": 2, "supervisor_alive": true } ],     // (M2)
  "capacity": { "max_live_runs": 2, "counted": 1 } }                         // (M2)
```

`waiting.kind == "controller"`는 "다음이 verify나 리뷰인데 그것을 돌릴 프로세스(워커 잎의 구성원, control 잎의 구성원)가 없다"다.

## 20. 데스크톱의 저장 (M1)

### 20.1 투영 DB (`<home>/projection.db`)

```sql
CREATE TABLE projects (id TEXT PRIMARY KEY, path TEXT);
CREATE TABLE runs  (project TEXT, run TEXT, origin TEXT, card_state TEXT, desired TEXT, row_json TEXT, PRIMARY KEY (project, run));
CREATE TABLE cards (project TEXT, origin TEXT, title TEXT, provider TEXT, host TEXT, request_id TEXT, run TEXT, card_state TEXT, PRIMARY KEY (project, origin));
CREATE TABLE meta  (k TEXT PRIMARY KEY, v TEXT);
```

채우는 법은 하나다: `af status --all --board`의 스냅숏을 읽어 프로젝트 단위로 통째로 바꾼다(프로젝트마다 한 트랜잭션). 열 수 없거나 스키마가 다르면 지우고 다시 만든다.

### 20.2 서버 DB

- 더하는 것은 `sessions`의 표시용 열 셋뿐이다: `af_run TEXT`, `af_task TEXT`, `af_attempt INTEGER`.
- **이 DB를 지워도 af 카드의 동작은 같다.** 붙이기 루프의 대상(§7.3), 대기열의 입력(§15.2의 `start_args`)은 제어 원장에 있다. 사라지는 것은 대화 기록과 화면 설정이다.
- 금지 이름은 §9.

## 21. 등급 C·D의 계약 (M4)

| | 등급 A | 등급 C(cgroup 없는 Linux) | 등급 D(macOS) |
|---|---|---|---|
| 취소의 접수(표지), 새 실행의 거부, commit gate | 보증 | 보증 | 보증(commit gate의 보유자를 끝낼 수 없으면 원장이 이긴다) |
| 프로세스 0 | 보증(워커의 후손) | **보증하지 않는다.** 하는 일: 영수증에 적힌 프로세스 그룹과 세션에 SIGTERM, 2초 뒤 SIGKILL. 그 뒤 워크트리에 cwd를 둔 프로세스 가운데 영수증의 세션 id의 후손인 것 | 같다 |
| 동결 | 보증 | 없다. "정지 기록 전 `frozen 1`"은 "알려진 프로세스 그룹에 SIGSTOP을 보냈다"로 바뀐다 | 같다 |
| lock 보유자 종료 | `/proc/locks` | `/proc/locks` | 보유자 기록의 pid와 시작 시각이 살아 있는 프로세스와 맞을 때만 |
| 워커 잎 안의 판정 | cgroup | 환경 변수 `AF_SCOPE_LEAF`(속일 수 있다. 관례다) | 같다 |
| cgroup 쓰기 차단 | Landlock | 해당 없음 | 해당 없음 |

- `af-board/1`의 `scope.grade`와 `af doctor`가 등급을 낸다. 등급 C·D에서 `af abort`의 출력에는 `"guarantee":"best_effort"`가 붙는다.
- **약속의 문구**(제품과 화면이 그대로 쓴다): "이 환경에서는 취소 뒤에 남는 프로세스가 없다는 것을 보증하지 않습니다. 취소는 접수되고, 새 실행은 막히고, 알려진 프로세스는 끝냅니다."
- 등급 C·D의 설치는 M0–M3의 행렬을 "통과"와 "한계"로만 닫는다. "한계"로 적을 수 있는 칸은 `M4.md` §5의 목록뿐이다.

## 22. 게이트의 관찰 모드 (M6)

프로필의 게이트에 선택 필드 `mode`를 더한다.

```yaml
gates:
  - id: e2e
    command: [npx, playwright, test]
    mode: observe          # observe | enforce. 생략하면 enforce (지금의 동작)
    timeout: 900
```

- `observe`: 게이트를 돌리고 영수증과 `evidence.verify`에 결과를 적지만, **스택의 결과 계산에서 완전히 뺀다.** `fail`, `unavailable`, 시간 초과, 영수증 없음 어느 것도 스택을 `fail`이나 `error`로 만들지 않는다(지금의 `required: false`는 시간 초과와 영수증 없음에서 `error`가 된다, `af:af-evidence/src/gate.rs:16-19`). `rerun_on_fail`도 하지 않는다.
- 영수증의 그 게이트 항목에 `"mode":"observe"`가 남는다. `af status --run <run> --summary`의 출력에 `observed: [{gate, outcome, flaky}]`를 더한다.
- `observe`에서 `enforce`로 올리는 것은 프로필 파일의 변경이고 사람이 한다. af가 스스로 올리지 않는다.
- `mode`가 있는 프로필을 옛 판의 af가 읽으면 거절한다(모르는 필드). 그 프로필을 쓰는 저장소는 설치본을 올린 뒤에 쓴다.

## 23. 설치본의 배치와 갱신 (M5)

- 설치본은 `af`를 판마다 다른 디렉터리에 둔다: `<state>/install/<version>/af`(와 `afx` 링크). `<state>/install/current`가 지금 판을 가리킨다. `tools.lock.json`의 `af.path`는 **판 디렉터리의 실제 경로**다(`current`를 거치지 않는다).
- **갱신.** 새 판을 새 디렉터리에 푼다 → `af tools resolve --af <새 경로>` → `current`를 바꾼다. 옛 판의 디렉터리는 **그 판을 쓰는 살아 있는 감독자가 없을 때까지** 지우지 않는다(영수증의 `supervisor`가 살아 있고 그 실행 파일이 그 디렉터리의 것이면 남긴다). 도는 run의 워커는 감독자가 넣어 준 PATH로 옛 판을 계속 쓴다. 한 run을 다루는 af가 같은 판이어야 한다는 방침(§2의 3)을 지키는 방법이다.
- 갱신은 사람이 시작한다. 자동으로 내려받아 바꾸지 않는다. 데스크톱은 새 판이 있다는 것만 알린다.
- 저장소의 설치본(relay 대상, §14)은 갱신 뒤 그 저장소에서 처음 `af start`를 부를 때 "설치본이 옛 판이다. `af install`을 부르라"(78 `kit_too_old`)로 드러난다. 살아 있는 run이 있는 저장소의 `af install`은 2로 거절한다(run이 끝난 뒤에 올린다).

## 24. 소소한 동사와 시험 훅 (M1 이후에 더하는 것)

| 동사 | 뜻 | 단위 |
|---|---|---|
| `af scope end --role <pm\|orchestrator> --project <id\|global>` | 그 역할 범위를 끝낸다(사람만) | M2 |
| `af scope init --delegate` | 사용자 서비스 `afdesk-root.service`를 두고 그 cgroup 아래를 뿌리로 고정한다(`M4.md` K16) | M4 |
| `af scope keeper` | 위 서비스의 주 프로세스. 사람이 부르지 않는다 | M4 |
| `af scope init --grade C` | 등급 C를 강제한다(시험과, cgroup을 쓸 수 없는 환경) | M4 |

`AF_TEST_DISABLE`에 더하는 장치(§13의 목록에 이어서. 전부 `test-seams` 빌드에만): `req_owner_check`(일시정지 요청의 주인 확인), `recheck_empty`(동결 해제 전에 "비었음"을 다시 확인), `hold_drain`(보류의 2단계), `hold_obligation`(취소 보류의 이행과 `--clear`의 확인), `control_leaf`(§18.3의 자기 가입), `task_gate`(§18.2의 `attempt.cancelled` 확인), `role_gate_hold`(역할 게이트의 보류 확인).

장애점에 더하는 것: `pause.locked`, `pause.frozen`, `pause.recorded`, `hold.recorded`, `hold.drained`, `resume.recorded`, `cancel_task.recorded`.

그 밖: `AF_TEST_BOOT_ID=<문자열>`(boot id를 이 값으로 본다). 포크의 시험 모드 `AFDESK_TEST=1`(조작 본문의 `request_id`를 쓴다. 러너와 서버가 띄우는 자식을 `<home>/spawn-log.jsonl`에 적는다). 운영 빌드의 포크는 `AFDESK_TEST`를 읽지 않는다(빌드 시점의 상수로 지운다).

