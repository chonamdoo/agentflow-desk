<!-- model: claude-fable-5-2 (high) · 2026-11-26 · 입력: 이슈 #135 본문과 댓글 3개, 이슈 #67(UD7), AGENTS.md, design/SPEC/IMPLEMENTER-GUIDE.md, design/SPEC/CONTRACTS.md(§0 §3 §5 §6 §7 §15.3 §16 §26), design/DESIGN.md(§0.5 §0.6 §0.8 §9.2 §9.3), docs/adr/0001·0002, app/docs/remote-access.md, app/docs/remote-runners.md, app/apps/server/src/{afdesk-flags.ts,server-network.ts,security.ts,server.ts,paths.ts,network/*,runner/*,qa-evidence/store.ts,routes/harness-progress.ts,routes/network.ts,af/control-bridge.ts}, app/packages/contracts/src/{harness-progress.ts,network.ts}, app/apps/desktop/src/main/{server-plan.ts,connection.ts,args.ts}, app/apps/cli/src/{args.ts,commands.ts}, design/model/{abort_model.py,README.md}, design/SPEC/notes/{e2e-qa-skills-reference.md,native-cli-mobile-final.md}, P4-BOT-PLATFORM.md, P5-DELETABLE-HARNESS-RUST.md, core 저장소(agentflow-core, 로컬 4f9bf4e5)의 principal.rs, app-qa 저장소(86d5685). 외부 1차 자료는 부록 C. 계산: 모델 시안 둘을 저장소 밖(/tmp)에서 돌림(부록 A·B), AWS 공개 요금표로 월 비용 산수. 하지 않은 것: 제품 코드 구현, 빌드·테스트·lint, 유료 모델 호출, AWS·Tailscale 계정 조작, VM·Lima 기동, 기기·에뮬레이터 실행, app-qa 실행, GitHub CI, 비밀 파일 열람, 이 파일 밖의 수정(CONTRACTS.md·DESIGN.md·abort_model.py 포함), git 상태 변경. -->

# 클라우드 VM에서 Desk 돌리기와 모바일 QA 분리 — 설계 (#135)

이 문서는 이슈 #135를 닫는 데 필요한 설계 하나를 정해요. 선택지를 늘어놓지 않고 D1–D5를 결정했어요. 이 문서대로 하위 이슈(§11)를 끝내고 §11.4의 증거가 모이면 #135를 닫아요.

근거 표시는 세 가지예요.

- `경로:줄` — 이 저장소(또는 표기한 저장소)에서 직접 읽은 곳이에요.
- `[추정]` — 읽거나 돌려서 확인하지 못한 것이에요. 대부분 §11의 리허설 수락 항목으로 걸었어요.
- "확인 안 함" — 외부 사실인데 1차 자료를 가져오지 않은 것이에요.

## 1. 결론

**구조 A로 가요.** Linux VM 한 대에 core `af`, 원장, 저장소, Desk 서버, 러너, 프로바이더 CLI를 모두 두고, Mac은 (가) 화면을 붙이는 클라이언트, (나) 모바일 QA만 하는 노드로 남겨요. T9·G9는 뒤집지 않아요. Desk 서버는 VM 안에서도 `127.0.0.1`에만 묶이고, `remoteAccess` 플래그는 계속 꺼 둬요. 바깥에서 닿는 길은 tailnet 안의 SSH 포워드(데스크톱·터미널)와 이미 있는 `tailscaleMobile` 진입(폰·QA 노드) 둘뿐이에요.

| # | 결정 필요 항목 | 결정 | 이유 |
|---|---|---|---|
| D1 | 구조 | **A: VM 한 대에 전부.** B(원장은 Mac, 실행만 VM)와 C(원장을 둘로)는 하지 않아요 | "저장소마다 상태 뿌리 하나"(P5, `design/SPEC/CONTRACTS.md` §7.5)와 "코어는 af 하나"를 그대로 지켜요. 원장과 워커가 같은 기계에 있으므로 중단 절차(§6.4)에 네트워크 분리라는 고장이 들어오지 않아요. 네트워크가 끊겨도 깨지는 것은 **화면**뿐이에요(§6) |
| D2 | 인증(UD2 재결정) | **기본은 API 키**(Claude는 `ANTHROPIC_API_KEY`, Codex는 API 키 로그인). 구독 토큰(`claude setup-token`)은 사람이 약관을 확인한 뒤에만 켜는 선택지로 남겨요. `~/.codex/auth.json`·`~/.claude` 복사는 금지예요 | UD2 원문이 "무인·원격·공유 실행이 필요해지면 API 키(종량제)나 Codex 프로바이더로 바꾼다"예요(`design/DESIGN.md:201`). 구독의 무인 사용이 "ordinary, individual usage"에 드는지는 도구로 판정할 수 없어요(§5.1) |
| D3 | 원격 접근(T9·G9) | **뒤집지 않아요.** `remoteAccess=false` 유지. 데스크톱·터미널은 tailnet 안 SSH, 폰·QA 노드는 `tailscaleMobile`(Tailscale Serve → loopback 전용 리스너). Funnel과 공인 포트는 없어요 | `remoteAccess`를 켜면 서버 `0.0.0.0` 바인딩(`app/apps/server/src/network/access.ts:52-59`)뿐 아니라 채널 게이트웨이의 `0.0.0.0`(`app/apps/server/src/channels/gateway.ts:191`)과 control bridge(`app/apps/server/src/af/control-bridge.ts:433-441`)까지 열려요. SSH 포워드는 서버가 보기에 loopback 피어라서 `security.ts`와 리스너를 한 줄도 안 바꿔요 |
| D4 | 어디서 | **리허설은 로컬 Lima(vz), 본 운영은 AWS 서울 EC2 Ubuntu 24.04 VM 한 대.** 컨테이너는 쓰지 않아요 | `design/DESIGN.md:266`이 "로컬 Lima든 클라우드든 같은 방식", "컨테이너보다 VM을 먼저"라고 정해 뒀어요. Apple Silicon의 Lima 게스트와 Graviton(t4g) 인스턴스는 둘 다 arm64라서 리허설과 본 운영의 아키텍처가 같아요 |
| D5 | 일정(M7을 당길지) | **M7 중 "원격 러너 = VM 검증 환경" 줄만 독립 트랙으로 당겨요.** M0 계약은 그대로예요. 새 러너 전송 방식은 만들지 않아요 | 구조 A에서는 서버와 러너가 같은 VM에 있어서 지금 있는 `loopback` 전송(`app/apps/server/src/runner/transport-loopback.ts:82-94`)을 그대로 써요. 그 줄의 착수 조건인 "UD2의 재결정"은 이 문서 §5가 내려요. 비용 천장(`design/DESIGN.md:265`)은 당기지 않고, 대신 실모델 무인 실행을 그 뒤로 묶어요(§5.3) |

이 문서가 새로 만드는 것은 다섯 개뿐이에요.

1. core의 `af --remote <별칭> <argv…>` (얇은 SSH 전달. §4)
2. VM의 상시 조정 타이머와 부팅 가드(§6.3, §7.3)
3. 데스크톱의 "원격 서버에 붙기" 모드와 화면의 요청 상태 표시(§4.4, §6.2)
4. Desk DB의 `qa_*` 표와 QA 요청·임대·결과 서비스(§8)
5. 모델 둘: 모델 12(원격 표면), 모델 13(QA 임대). 시안을 돌려 반례 0, 변이 13개 모두 검출을 확인했어요(§6.2, §8.6)

`af`의 중단 절차(§5, §6)와 `abort_model.py`의 모델 1–4는 **바꾸지 않아요.**

## 2. 목표 구조

```mermaid
flowchart LR
  subgraph TN["tailnet (사설. 공인 인바운드 0)"]
    subgraph MAC["Mac — 클라이언트 + 모바일 QA 노드"]
      APP["데스크톱 앱<br/>원격 서버에 붙기"]
      TERM["터미널<br/>af --remote vm …"]
      NODE["codeden qa-node<br/>(당겨 가는 쪽)"]
      APPQA["app-qa CLI"]
      DEV["Android AVD · iOS Simulator"]
      NODE --> APPQA --> DEV
    end
    PHONE["폰 (LTE)<br/>mobile:standard / readonly"]
    subgraph VM["Linux VM (EC2 또는 Lima) — core가 도는 곳"]
      SSHD["sshd (tailscale0 만)"]
      TSS["tailscale serve :443<br/>→ 127.0.0.1:임시포트"]
      subgraph LO["127.0.0.1 만"]
        SRV["Desk 서버 :4327<br/>/mcp 포함"]
        TSL["tailscale-remote 리스너<br/>(모바일 게이트 + qa:node 게이트)"]
        RUN["러너 (loopback WS)"]
      end
      AF["af (유일한 core)"]
      TMR["afdesk-reconcile.timer<br/>af reconcile --all --timeout 5"]
      subgraph DATA["데이터 볼륨 /data (암호화 EBS, 스냅숏 대상)"]
        LED["저장소 + 원장(.agent-flow)<br/>af 상태 뿌리"]
        DB["Desk home<br/>agentflow.db · qa-evidence"]
      end
      SEC["루트 볼륨: /etc/afdesk/credentials<br/>(스냅숏에 안 들어감)"]
      SRV -->|"단일 호출기 af/invoke.ts"| AF
      SRV --- RUN
      RUN -->|워커| CLI["claude / codex CLI"]
      AF --> LED
      TMR --> AF
      SRV --> DB
      TSS --> TSL --> SRV
    end
    APP -->|"ssh -L 4327:127.0.0.1:4327"| SSHD
    TERM -->|"ssh exec (argv 그대로)"| SSHD
    SSHD --> SRV
    SSHD --> AF
    PHONE -->|HTTPS| TSS
    NODE -->|"HTTPS, 나가는 연결만"| TSS
  end
  CLI -->|아웃바운드| API["모델 API"]
  LED -->|아웃바운드| GH["GitHub"]
  NODE -->|"git fetch (읽기 전용)"| GH
```

| 기계 | 가진 것 | 없는 것 |
|---|---|---|
| VM | af, 원장, 저장소·worktree, af 상태 뿌리, Desk 서버·DB, 러너, 프로바이더 CLI, 모델 API 키, GitHub 쓰기 자격 | 모바일 기기, 서명 키, 스토어 자격 |
| Mac | 화면(Electron), `af --remote` 클라이언트, QA 노드, app-qa, AVD·Simulator, 후보 커밋의 **읽기 전용** 체크아웃 | 원장, af 상태(원격 모드에서는 로컬 af 상태를 건드리지 않아요), 모델 API 키, VM으로 들어오는 연결을 받는 포트 |
| 폰 | 페어링 세션(`mobile:standard` 또는 `mobile:readonly`) | 프로젝트 추가·제거·설치(`app/apps/server/src/security.ts:22-26`이 이미 막아요) |

Mac이 꺼져도 VM의 워커는 계속 돌고, 폰으로 조회·접수가 돼요. 모바일 QA만 "대기"로 쌓여요(§8).

**기존 Mac의 원장은 옮기지 않아요.** 프로젝트 id는 저장소 경로에서 나오므로 [추정] 경로가 바뀌면 원장의 정체가 흔들려요. Mac에서 도는 run은 Mac에서 끝내거나 취소하고, VM에는 원격에서 새로 clone해서 `af project add`로 등록해요. 옛 원장은 Mac에 기록으로 남아요.

## 3. 원격 접근 — T9·G9를 어떻게 지키나

### 3.1 바뀌지 않는 것

| 규칙 | 지금 코드 | VM에서 |
|---|---|---|
| 서버는 loopback에만 | `BindHost`는 `"127.0.0.1" \| "0.0.0.0"`이고(`app/apps/server/src/network/listener.ts:7`), `remoteAccess`가 꺼져 있으면 `assertHostAllowed`가 `Refusing non-loopback bind to …: remoteAccess is disabled`로 던져요(`listener.ts:30-34`) | 그대로. VM의 `remoteAccess`는 `false` |
| 플래그 기본값은 전부 끔 | `app/apps/server/src/afdesk-flags.ts:28-36` | `tailscaleMobile`만 켜요(`AFDESK_TAILSCALE_MOBILE=1` 또는 `--tailscale-mobile`. `afdesk-flags.ts:26,58-65`, `app/apps/cli/src/args.ts:23`) |
| `/mcp`는 loopback 전용 | `app/apps/server/src/server-network.ts:81-82` | 그대로. tailnet 진입에서도 안 보여요 |
| 러너는 loopback | `ws://127.0.0.1:${lock.port}/runner`(`app/apps/server/src/runner/transport-loopback.ts:94`) | 그대로 |
| 프록시 헤더로 loopback 흉내 금지 | 피어 주소는 소켓에서만 읽어요(`security.ts:100-107`). 금지 헤더 목록은 `security.ts:13-20` | 그대로 |

### 3.2 VM에서 듣는 소켓 전부

| 소켓 | 바인딩 | 누가 닿나 | 인증 |
|---|---|---|---|
| Desk 서버 `:4327` | `127.0.0.1` | VM 안의 프로세스, SSH 포워드로 들어온 데스크톱 | 설치 토큰(`<home>/install-token`, `app/apps/server/src/paths.ts:32`) |
| tailscale-remote 리스너 | `127.0.0.1:임시포트`. `new HttpListener(…, false, "tailscale-remote")`(`app/apps/server/src/network/tailscale-mobile.ts:237`) | `tailscale serve --bg --https=443 http://127.0.0.1:<포트>`(`app/apps/server/src/network/tailscale.ts`의 `configureAndProbeServe`)를 거친 tailnet 기기 | 페어링 세션 + 범위(`security.ts:293-404`의 `tailscaleGate`) |
| 러너 WS | `127.0.0.1` | Desk 서버 | 러너 lock의 토큰 |
| sshd `:22` | 기본 바인딩. 호스트 방화벽이 `tailscale0` 인터페이스만 허용 | tailnet의 소유자 기기 | 공개키만. `AllowUsers afdesk`, 비밀번호 로그인 끔 |
| tailscaled | Tailscale이 관리 | — | — |

그 밖에는 듣는 소켓이 없어야 해요. EC2 보안 그룹의 인바운드 규칙은 **0개**예요. 수락 검사는 §11의 CD-2에 있어요(`ss -ltnH`로 loopback·`tailscale0` 밖 소켓 0, 바깥에서 공인 IP로 `nc -vz … 22`·`443` 실패).

포트를 4317이 아니라 **4327로 고정**한 이유: 원격 모드의 데스크톱은 같은 번호를 로컬에 포워드해요(§4.4). 로컬 기본 포트 4317(`app/apps/desktop/src/main/args.ts:20`)과 겹치지 않게 하고, 서버의 Origin 허용 목록이 포트를 포함하므로(`loopbackOrigins(port)`, `security.ts:95-98`. 쓰는 곳은 `app/apps/server/src/server.ts:602`) 양쪽 번호를 같게 둬요. 포워드 포트가 이미 쓰이고 있으면 다른 포트를 고르지 않고 실패해요.

### 3.3 세 가지 길

| 길 | 쓰는 쪽 | 전송 | 서버가 보는 것 | 권한 |
|---|---|---|---|---|
| ① SSH 포워드 | 데스크톱 앱 | `ssh -N -L 127.0.0.1:4327:127.0.0.1:4327 afdesk@vm` (tailnet) | loopback 피어 + 설치 토큰 | 소유자 전체(로컬 데스크톱과 같아요) |
| ② SSH exec | 터미널의 `af --remote`(§4) | `ssh afdesk@vm -- af <argv>` | 서버를 거치지 않아요. af가 직접 돌아요 | af의 주체 규칙 그대로(§4.2) |
| ③ Tailscale Serve | 폰, QA 노드 | tailnet HTTPS → loopback 리스너 | `tailscale-remote` 진입(`security.ts:232-234`) | `mobile:standard`, `mobile:readonly`(`app/packages/contracts/src/network.ts:236`), 새로 `qa:node`(§8.4) |

- SSH는 **OpenSSH sshd를 tailnet 인터페이스에만** 열어요. Tailscale SSH는 쓰지 않아요. 이유: `check` 모드의 주기적 브라우저 재인증이 데스크톱의 자동 재연결과 스크립트의 `af --remote`를 끊고, tailscaled를 재시작하면 세션이 끊기며([Tailscale SSH 문서](https://tailscale.com/docs/features/tailscale-ssh)), `-L` 포워드 지원은 닫힌 이슈([tailscale#5091](https://github.com/tailscale/tailscale/issues/5091))에서 짐작만 했어요 [추정]. OpenSSH는 따분하고 검증된 길이에요.
- Tailscale Serve는 tailnet 안에서만 보이고 `http://127.0.0.1` 대상만 프록시해요([serve 문서](https://tailscale.com/docs/reference/tailscale-cli/serve)). **Funnel은 켜지 않아요**(공인 노출).
- tailnet 정책(ACL)의 뜻은 아래와 같아요. 문법은 CD-2에서 정책 편집기의 검증을 통과한 것을 저장소에 넣어요.

| 출발 | 도착 | 허용 |
|---|---|---|
| 소유자 계정의 기기 | `tag:afdesk-vm` | tcp 22, 443 |
| `tag:qa-node`(전용 QA Mac을 따로 둘 때) | `tag:afdesk-vm` | tcp 443 만 |
| `tag:afdesk-vm` | 어디든 | **없음.** VM은 Mac·폰으로 연결을 시작하지 못해요 |

### 3.4 문서 문구의 변경(§10의 제안 1)

T9("원격 접속 … 끈다", `design/DESIGN.md:224`)와 G9("끈다. 127.0.0.1에만 바인딩한다", `design/DESIGN.md:1221`)의 **규칙은 유지**하고 각주만 더해요: "tailnet 안의 SSH 포워드와 Tailscale Serve는 서버가 loopback에만 묶인 채로 쓰는 길이라 이 규칙의 예외가 아니다. `remoteAccess` 플래그(LAN 비밀번호 방식, `app/docs/remote-access.md`)는 계속 끈다."

## 4. 원격 af 호출 — UD7

UD7의 문장은 "원격 af 호출은 core 저장소에 둔다. af 동사의 `argv`를 그대로 나르는 얇은 길 하나다. desk나 서버 쪽에 해석 층을 만들면 두 번째 코어가 된다"예요(이슈 #67의 UD7 댓글). 그대로 해요.

### 4.1 `af --remote`

```
af remote add <별칭> --ssh <user@host> [--af <원격 af 경로>]    # ~/.config/af/remotes.json. 비밀 없음
af remote list [--json]
af remote remove <별칭>
af --remote <별칭> <동사> [인자…]                               # 아래 규칙
```

- 구현 위치는 core 저장소(`agentflow-core`)의 `crates/af-cli`예요. 지금 core에 `--remote`는 없어요(로컬 4f9bf4e5에서 확인).
- `af --remote`는 **상태 뿌리 탐색·relay·sweep보다 먼저** 갈라져요. 로컬 af 상태를 읽지도 쓰지도 않아요. 하는 일은 `ssh`를 `exec`하는 것 하나예요.
- **argv 보존.** `ssh`는 인자를 공백으로 이어 붙여 원격 셸에 넘기므로, 각 인자를 POSIX 작은따옴표로 감싸서(`'` → `'\''`) 한 줄로 만들어요. 원격에서 도는 명령은 `<원격 af 경로> <감싼 argv…>`뿐이고, af는 인자를 해석하거나 바꾸지 않아요. 환경 변수는 하나도 넘기지 않아요.
- **종료 코드는 그대로 돌려줘요.** af의 종료 코드는 0, 1, 2, 3, 4, 78이에요(`CONTRACTS.md` §3.1). `ssh`가 255(연결 실패, 또는 원격 종료 상태를 못 받음)로 끝나면 `af --remote`는 **75**로 끝나고 표준 오류에 `{"error":"remote_unreachable","accepted":"unknown"}` 한 줄을 써요. 75의 뜻은 "실패"가 아니라 **"접수 여부 미확인"**이에요.
- **자동 재시도는 없어요.** 다시 시도할지는 호출한 쪽이 `af --remote <별칭> status …`를 다시 읽고 정해요.

### 4.2 주체(principal)와 pty

core는 범위 밖 호출의 주체를 `AF_HUMAN_SURFACE` → Human, `CI` → Ci, 표준 입력이 tty → Human, 그 밖은 Ci로 정해요(core `principal.rs:710-721`의 `derive_outside_scope`). 원격에서도 이 규칙이 그대로 일하게 해요.

| 로컬 상황 | `ssh` 옵션 | 원격 af가 보는 것 | 주체 |
|---|---|---|---|
| 표준 입력과 표준 출력이 **둘 다** tty(사람이 터미널에서 침) | `-tt` | tty | Human |
| 그 밖(스크립트, 파이프, 에이전트의 하위 프로세스, CI) | `-T` | tty 아님 | Ci |

- `AF_HUMAN_SURFACE`는 **절대 넘기지 않아요.** sshd의 `AcceptEnv`에도 넣지 않아요. 넘기면 Mac의 에이전트가 원격에서 사람 행세를 할 수 있어요.
- 사람이 `af --remote vm status --json | jq`처럼 파이프를 걸면 Ci가 돼요. 읽기 동사는 그대로 되고, 사람 전용 동사(`af hold` 등, `CONTRACTS.md` §16.2)는 거절돼요. 의도한 동작이에요.
- 원장에 "원격으로 왔음" 같은 새 표지는 남기지 않아요. af에게는 VM의 터미널에서 친 것과 같아요.

### 4.3 멱등성과 request-id

`af --remote`는 자기 request-id를 만들지 않아요. 멱등성은 **동사의 성질**이고 이미 계약에 있어요.

| 동사 | 응답을 못 받았을 때(75) | 근거 |
|---|---|---|
| `af start --request-id <uuid>` | 같은 uuid로 다시 내도 run은 하나예요. 호출하는 쪽이 uuid를 만들어 쥐고 있어야 해요 | `CONTRACTS.md` §3.4(`start.requested`가 없을 때만 적는다) |
| `af abort` | 다시 내도 돼요. 표지는 한 번만 공개되고, 이미 끝난 run이면 0으로 끝나요 | §3.5, §6.4 |
| `af hold …` | 사람이 `af status --board`로 보류 상태를 읽고 다시 정해요 | §16.2 |
| 그 밖의 쓰기 동사(`--request-id` 없는 `af start`, 병합·승인 등) | **다시 내지 않아요.** `af status`를 읽고 사람이 판단해요 | 멱등 보증이 계약에 없는 동사 |

### 4.4 데스크톱의 "원격 서버에 붙기"

Mac 앱은 VM에서 도는 **같은 Desk 서버**의 화면이 돼요. Mac에서 서버를 띄우지 않아요.

1. 설정에서 원격을 고르면 앱은 `af remote list --json`(읽기 호출)으로 별칭과 SSH 목적지를 얻어요. 목적지를 앱이 따로 저장하지 않아요(설정이 두 곳에 생기지 않게).
2. Electron main이 `ssh -N -o ExitOnForwardFailure=yes -o ServerAliveInterval=15 -o ServerAliveCountMax=3 -L 127.0.0.1:4327:127.0.0.1:4327 <목적지>`를 띄워요.
3. 같은 SSH 목적지로 `<home>/install-token`을 읽어 **메모리에만** 둬요. Mac 디스크에 쓰지 않아요.
4. 지금의 attach 경로와 같은 모양으로 붙어요: `Connection{ url: "http://127.0.0.1:4327", token, server: null }`(`app/apps/desktop/src/main/connection.ts:49-62`, attach 계획은 `server-plan.ts:65,79-83`).
5. 화면에서 누른 것은 VM의 서버가 **VM 안에서** 단일 호출기(`app/apps/server/src/af/invoke.ts`, `CONTRACTS.md` §7.1)로 af를 불러요. 응답은 지금처럼 af의 종료 코드와 표준 출력 그대로예요(§7.2). 새 해석 층은 없어요.

원격 모드에서 **끄는 것**: Mac의 로컬 파일·화면·키체인에 기대는 기능(봇의 컴퓨터 사용, vault, 네이티브 폴더 선택으로 하는 프로젝트 추가). 프로젝트 추가는 VM의 경로를 글로 받아요. SSH 프로세스가 죽으면 화면 전체에 "연결 끊김 — hh:mm 기준" 띠를 띄우고 상태를 바꾸는 버튼을 모두 막아요(§6.2).

터미널의 `af --remote`와 앱의 HTTP 길은 **같은 VM의 같은 af**로 모여요. 섞어 써도 되는지는 §7.5의 P1–P7이 이미 정했고(판정 시나리오는 `M1.md` §7의 E-8–E-10, `CONTRACTS.md:597`), 원격 터미널을 한쪽으로 한 시나리오를 더해요(§10의 제안 2).

## 5. 인증(UD2 재결정), 비밀의 자리, 비용 천장

### 5.1 재결정

**VM의 워커는 API 키로 돌아요.**

| 프로바이더 | VM에서 쓰는 것 | 쓰지 않는 것 |
|---|---|---|
| Claude | `ANTHROPIC_API_KEY`(공식 CLI가 읽는 환경 변수. [인증 문서](https://code.claude.com/docs/en/authentication)) | Mac의 `~/.claude` 복사. `claude setup-token`(`CLAUDE_CODE_OAUTH_TOKEN`)은 아래 조건에서만 |
| Codex | API 키 로그인(`codex login --with-api-key` 또는 `CODEX_API_KEY`. [Codex 인증 문서](https://developers.openai.com/codex/auth)가 자동화에는 API 키를 권해요) | Mac의 `~/.codex/auth.json` 복사(문서가 "비밀번호처럼 다루라"고 해요) |

UD2의 (1)번 근거("워커는 공식 CLI를 하위 프로세스로 띄울 뿐, 인증 정보를 읽거나 옮기지 않는다", `design/DESIGN.md:201`, K1)는 VM에서도 그대로예요. 키는 systemd가 환경으로 주입하고, Desk와 af는 그 값을 읽지 않아요.

구독 토큰을 기본으로 삼지 않은 이유:

- Anthropic의 [법률·준수 문서](https://code.claude.com/docs/en/legal-and-compliance)는 OAuth 인증이 "ordinary use of Claude Code"를 위한 것이고 한도가 "ordinary, individual usage"를 전제한다고 적어요. 사람이 없는 VM에서 종일 도는 워커가 여기에 드는지는 문서만으로 판정할 수 없어요.
- `claude -p`·Agent SDK가 구독 한도에서 빠지는 방식은 2026년에 바뀌는 중이에요([도움말 15036540](https://support.claude.com/en/articles/15036540-use-the-claude-agent-sdk-with-your-claude-plan), [월간 API 크레딧 17154008](https://support.claude.com/en/articles/17154008-monthly-api-credits-for-max-ultra-and-team-plans)). 움직이는 정책에 무인 서버를 걸지 않아요.
- 사람이 약관을 확인하고 "본인이 빌린 VM에서 본인 구독으로 공식 CLI를 돌리는 것"을 허용하면, 바꾸는 것은 주입하는 환경 변수 하나(`CLAUDE_CODE_OAUTH_TOKEN`)예요. 설계는 같아요. 이것이 §12의 확인 항목 1이에요. Codex 쪽 같은 선택지는 `codex login --device-auth`(헤드리스용, 베타)예요.

### 5.2 비밀의 자리

| 비밀 | 자리 | 규칙 |
|---|---|---|
| 모델 API 키 | 루트 볼륨 `/etc/afdesk/credentials/`(소유 `root`, 0600). systemd `LoadCredential=`로 워커 환경에만 | 저장소·원장·Desk DB·스냅숏에 들어가지 않아요. 전용 키(이 VM만 쓰는 워크스페이스)로 발급해요 |
| GitHub 쓰기 자격 | 같은 디렉터리. 저장소 범위를 좁힌 토큰 또는 배포 키(`app/docs/remote-runners.md` §9.2의 A안) | 조직 전체 토큰 금지 |
| Tailscale 노드 키 | 루트 볼륨 `/var/lib/tailscale` | 스냅숏에 없으므로 복원한 VM은 새 노드로 등록돼요(§7.2) |
| 프로바이더 CLI의 설정 디렉터리 | 루트 볼륨(`CODEX_HOME` 등으로 지정. Claude 쪽 변수 이름은 확인 안 함) | 데이터 볼륨에 인증 파일이 생기지 않게 해요. CD-2의 수락 검사가 `/data` 아래에 인증 파일이 없음을 봐요 |
| Desk 설치 토큰 | 데이터 볼륨 `<home>/install-token` | 스냅숏에 들어가요. 그래서 복원 뒤 `adopt`가 다시 발급해요(§7.3). 스냅숏은 암호화돼요 |
| Mac | 모델 키 없음, VM의 GitHub 쓰기 자격 없음. QA 노드는 읽기 전용 fetch 자격과 노드 토큰만 | 서명 키·스토어 자격은 QA 노드 계정에 두지 않아요(K4) |

**데이터와 비밀을 볼륨으로 가른 것**이 핵심이에요. 백업은 데이터 볼륨만 찍으므로 비밀이 스냅숏으로 새지 않고, 복원은 항상 "새 루트(프로비저닝 스크립트) + 스냅숏에서 만든 데이터 볼륨"이에요.

### 5.3 비용 천장과의 순서

`cost.call` 천장은 영구 장치(A)이고 착수 조건이 "한 달치 `cost.call` 기록"이에요(`design/DESIGN.md:265`). 아직 없어요. 그래서 단계를 갈라요.

| 단계 | 허용 | 천장 |
|---|---|---|
| 리허설(Lima, EC2) | Fake 프로바이더만. 유료 호출 0 | 필요 없음 |
| 사람이 지켜보는 실모델 run | API 키. 사람이 화면 앞에서 시작하고 끝까지 봐요. #135를 닫는 증거는 이 한 건이에요 | 바깥 천장: 전용 워크스페이스의 선불 크레딧 + 자동 충전 끔(콘솔의 동작은 확인 안 함. §12의 항목 2) |
| 무인 실행(예약, routine, 사람 없는 밤샘) | **금지.** `cost.call` 천장이 들어온 뒤에 풀어요 | 안쪽 천장(M7) |

"무인 실행 금지"는 말이 아니라 장치로 걸어요. VM은 `automations`·`factory` 플래그를 끈 채로 두고(`afdesk-flags.ts:28-36`의 기본값), 부팅 가드가 사람의 재개 없이는 자동 실행을 시작하지 않아요(§7.3).

### 5.4 월 비용(공개 요금표 산수)

서울 리전 온디맨드, 2026-11-24 게시 요금표 기준이에요(부록 C). 실제 청구서는 확인하지 않았어요.

| 항목 | 단가 | 월 |
|---|---|---|
| t4g.xlarge 24시간 | $0.1664/시간 × 730 | $121.47 |
| 루트 gp3 30GB | $0.0912/GB·월 | $2.74 |
| 데이터 gp3 100GB | $0.0912/GB·월 | $9.12 |
| 스냅숏(상한: 100GB가 다 찼을 때) | $0.05/GB·월 | ≤ $5.00 |
| **합** | | **≈ $138** (공인 IPv4, 전송량, 세금 제외. 확인 안 함) |

x86이 필요하면 t3.xlarge가 $0.208/시간(월 $151.84)이에요. 작게 시작하려면 m7g.large($0.1003/시간, 월 $73.22)인데 워커 여럿과 빌드를 같이 돌리기엔 메모리가 빠듯할 거예요 [추정]. 인스턴스를 멈춰도 EBS 요금은 나가요([EC2 수명 주기](https://docs.aws.amazon.com/AWSEC2/latest/UserGuide/ec2-instance-lifecycle.html)).

## 6. 중단과 고장 모델

### 6.1 무엇이 그대로이고 무엇이 새로운가

`design/DESIGN.md:266`은 원격 러너의 새 고장으로 "네트워크 분리"를 들고 "닿지 못하면 화면에 미접수를 보이고, 대역 밖 수단으로 VM 자체를 정지한다. 그때 모델의 변이 하나로 확인한다"고 적었어요. 구조 A에서는 이렇게 돼요.

| | 구조 A에서 |
|---|---|
| 접수의 정의 | 그대로. 원장이 있는 기계(VM)에 표지가 공개되고 fsync된 때(§6.4의 2단계) |
| VM 안의 중단 절차 | 그대로. 중단 명령은 0단계에서 SIGHUP·SIGPIPE를 무시하므로(§6.4) SSH가 끊겨도 계속 가요 |
| 네트워크 분리가 깨뜨리는 것 | 화면이 **아는 것**뿐이에요. 요청이 닿았는지, 응답이 왜 안 오는지 |
| 새로 필요한 장치 | (가) 화면의 정직한 상태 표시, (나) Desk 서버와 클라이언트가 모두 없어도 오는 후속 호출(F2의 출처) |

고장별 정리예요.

| 고장 | VM(원장·프로세스) | 화면 | 사람이 할 일 |
|---|---|---|---|
| Mac이 꺼짐, 노트북을 덮음 | 아무 영향 없음. 워커는 계속 돌아요 | 없음 | 폰으로 보거나 나중에 다시 붙어요 |
| 취소를 누른 순간 연결이 끊김 | 요청이 닿았으면 접수되고 끝까지 정리돼요. 안 닿았으면 아무 일도 없어요 | "접수 여부 미확인". 연결이 돌아오면 스냅숏으로 풀려요 | 급하면 대역 밖 수단 |
| VM의 Desk 서버가 죽음 | af 상태는 무사해요. 접수된 취소의 정리는 상시 타이머가 이어요 | 화면이 안 열려요 | `af --remote vm status …`, `af --remote vm abort …` |
| tailnet·sshd가 죽음 | 영향 없음 | 전부 "연결 끊김" | **대역 밖 수단: AWS 콘솔에서 인스턴스 stop.** 전원 손실과 같고 고장 모델(§0) 안이에요. 다시 켜면 부팅 보류로 올라와요(§7.3) |
| Mac의 QA 노드가 끊김 | af와 무관해요 | QA 줄만 "대기" 또는 "노드 오프라인 · 실행 미확인"(§8.5) | 없음. 노드가 돌아오면 이어져요 |

### 6.2 화면의 상태(모델 12)

카드의 상태와 요청 띠를 가르는 것이 규칙의 전부예요.

- **카드의 상태는 스냅숏(`af status`의 투영)에서만 바뀌어요.** 종료 코드로 카드를 그리지 않아요. `af abort`의 0은 "수렴"이지 "취소됨"이 아니에요. 이미 완료된 run에도 0이 와요(§3.5).
- **요청 띠**는 네 가지예요.

| 띠 | 되는 때 | 금지 |
|---|---|---|
| 요청 중 | 보낸 직후 | 기한 없이 머무는 것. 기한이 지나면 미확인 |
| 접수됨 | 종료 코드 0·4를 받았거나, 스냅숏에 표지가 보일 때 | 보내자마자 표시(낙관적 표시) |
| 접수 여부 미확인 | 연결 실패, 기한 만료, 종료 코드 없이 연결이 닫힘, 종료 코드 1·3 | 이것을 "접수됨"이나 "미접수"로 뭉개는 것 |
| 미접수(다시 누를 수 있음) | 연결이 살아 있고 **스냅숏에 표지가 없음을 읽은 뒤**에만 | 연결이 끊긴 뒤에도 그대로 두는 것. 끊기면 미확인으로 내려요 |

"취소 완료"는 띠가 아니라 카드의 상태예요. 스냅숏이 run을 aborted로 보일 때만 나와요.

**`abort_model.py`의 모델 1–4는 바꾸지 않아요.** VM 안의 절차가 그대로이기 때문이에요. 대신 **모델 12(원격 표면)**를 `design/model/gates_model.py`에 더해요(`abort_model.py`의 탐색기를 빌려 쓰는 기존 방식. 몇 초에 돌아요. 모델 1은 1,326,540 상태에 20분 안팎이라 거기에 넣지 않아요). 시안의 전체 소스는 부록 A에 있고, 저장소 밖에서 돌린 결과는 아래와 같아요.

| 설정 | 상태 수 | 결과 |
|---|---|---|
| 설계(모든 장치 켬) | 628 | 반례 0, 순환 0 |
| 겹침: SIGHUP 무시 끔 | 624 | 반례 0 (F2와 재시도가 덮어요) |
| 겹침: 상시 타이머 끔 + 서버는 안 죽는다고 가정 | 314 | 반례 0 |

성질:

| 이름 | 뜻 | 종류 |
|---|---|---|
| R1 | 띠가 "접수됨"이면 VM에 표지가 있다 | 안전 |
| R2 | 카드가 "취소됨"이면 run이 aborted다. "완료"면 done이다 | 안전 |
| R3 | 표지가 있으면, 연결이 영영 끊겨 있어도 VM은 범위 0 + 끝 상태로 간다 | 수렴 |
| R4 | "요청 중"에 머무는 끝 상태가 없다 | 수렴 |
| R5 | 연결이 살아 있는 끝 상태에서는 미확인이 없고, 카드가 사실과 같고, 누른 취소는 접수돼 있다 | 수렴 |
| R6 | 연결이 끊긴 끝 상태에서 "미접수(확인됨)"를 주장하지 않는다 | 수렴 |

**더할 변이 7개**(장치를 끄면 반례가 나와야 해요. 시안에서 7/7 검출):

| 변이 이름 | 끄는 장치 | 시안의 반례 |
|---|---|---|
| `remote_optimistic` | 보내자마자 "접수됨" | R1, R5 |
| `remote_eof_accept` | 종료 코드 없는 종료를 접수로 봄 | R1, R5 |
| `remote_code0_cancelled` | 종료 코드 0을 "취소됨"으로 그림 | R2 (완료된 run을 취소됨으로 그려요) |
| `remote_no_deadline` | 요청에 기한 없음 | R4 |
| `remote_no_reread` | 스냅숏을 다시 읽지 않음 | R5 |
| `remote_no_vm_timer` | VM의 후속 호출이 Desk 서버뿐 | R3 (서버가 죽고, 중단 명령과 감시자가 죽으면 표지만 남아요) |
| `remote_stale_nak` | 끊긴 뒤에도 "미접수"를 그대로 둠 | R6 |

모델 12의 "중단 명령이 죽음"은 모델 1의 "중단 명령과 감시자가 모두 죽고 후속 호출이 필요한 상황"을 한 전이로 줄인 것이에요. 감시자·감독자의 겹침은 모델 1이 이미 봐요. 모델 12가 새로 보는 것은 **그 후속 호출을 누가 내느냐**와 **화면이 무엇을 주장하느냐**예요.

### 6.3 상시 조정 타이머(F2의 출처)

§6.6은 이어받는 주체로 "데스크톱이 10초마다 `af reconcile --all --timeout 5`"와 run마다의 일시 OS 타이머(재부팅을 넘지 못해요)를 들어요. 로컬에서는 사람이 앱을 켜 두니 충분했어요. VM에서는 Desk 서버가 죽어 있고 클라이언트도 없을 수 있어요. 그래서 하나를 더해요.

- `afdesk-reconcile.timer`: `afdesk` 사용자의 systemd 타이머. `OnBootSec=30s`, `OnUnitActiveSec=10s`. 하는 일은 `af reconcile --all --timeout 5` 하나예요. `loginctl enable-linger afdesk`로 로그인 세션 없이도 돌게 해요 [추정: 리허설에서 재부팅 뒤 `systemctl --user list-timers`로 확인].
- 이 호출은 run의 범위 **밖**에서 와요(F2의 조건). 워커를 붙이거나 시작하지 않아요. 접수된 취소·보류의 정리만 이어요.
- 격리 상태에서는 돌지 않아요(§7.3).
- TypeScript가 아니라 systemd 유닛이에요. 새 코어가 아니고, af의 기존 동사를 부를 뿐이에요.

### 6.4 Mac QA 노드의 단절

QA 노드는 af의 실행 범위에 없어요. Mac의 app-qa 프로세스는 어느 run의 cgroup에도 들지 않고, af lock을 잡지 않고, 원장에 쓰지 않아요. 그래서 **`af abort`는 Mac 없이 끝나고**, 이 단절은 `abort_model.py`의 대상이 아니에요. QA 쪽의 취소·임대·결과는 Desk DB의 별도 상태기계이고 모델 13이 봐요(§8.6). 카드를 취소해도 QA 요청은 자동으로 취소되지 않아요. 화면이 "태스크가 취소됨" 표시와 QA 취소 버튼을 따로 보여요.

## 7. 내구성

### 7.1 무엇을 지키나

| 자료 | 자리 | 잃으면 |
|---|---|---|
| 저장소·worktree·원장(`.agent-flow`)·af 상태 뿌리(`<state>/host-id` 포함, §15.3) | 데이터 볼륨 `/data` | run의 기록과 진행을 잃어요. **권위 자료** |
| Desk home(`agentflow.db`, `qa-evidence/`, `install-token`. `paths.ts:19-35`) | 데이터 볼륨 | 투영은 원장에서 다시 만들 수 있지만 QA 기록·승인·페어링은 잃어요 |
| 루트 볼륨(OS, 바이너리, 비밀) | 스냅숏 안 함 | 프로비저닝 스크립트로 다시 만들어요 |

- 데이터 볼륨은 암호화한 gp3 한 개, ext4예요. 저장소와 원장을 네트워크 FS에 두지 않아요(§0의 환경 가정). Lima 리허설에서도 저장소를 virtiofs·reverse-sshfs 마운트([Lima 마운트 문서](https://lima-vm.io/docs/config/mount/))가 아니라 **게스트의 로컬 디스크**에 둬요.
- 모든 유닛에 `RequiresMountsFor=/data`와 표식 파일 조건(`ConditionPathExists=/data/.afdesk-data`)을 걸어요. 볼륨이 안 붙은 채로 빈 디렉터리에 새 home을 만드는 사고를 막아요.

### 7.2 백업과 복원

- **백업 = 데이터 볼륨 한 개의 EBS 스냅숏.** 스냅숏은 시점 일관·증분이에요([EBS 스냅숏](https://docs.aws.amazon.com/ebs/latest/userguide/ebs-snapshots.html)). 볼륨이 하나라서 스냅숏은 "그 순간 전원이 나간 디스크"와 같고, 이것은 고장 모델(§0) 안이에요. 접수된 취소는 남고, 낡은 수신 기록은 boot_id로 걸러져요.
- 주기는 하루 한 번, 일간 7개 + 주간 4개 보관이에요. AWS 쪽 수명 주기 정책으로 걸어서 **VM에 AWS 자격을 두지 않아요**(정책 서비스의 세부는 확인 안 함. CD-7에서 정해요).
- RPO는 24시간이에요. 스냅숏 뒤에 push된 브랜치·PR은 GitHub에는 있고 복원한 원장에는 없어요. 복원 훈련에 이 경우를 반드시 넣어요.
- **복원 = 새 루트 + 스냅숏에서 만든 데이터 볼륨.** 프로비저닝 스크립트가 새 인스턴스를 만들고(새 machine-id, 새 Tailscale 노드, 비밀은 사람이 다시 넣어요) 데이터 볼륨을 붙여요. 루트를 복제하지 않으므로 노드 키·API 키가 두 곳에서 살아나는 일이 없어요.
- **"EBS는 stop 뒤에도 남는다"는 백업 검증이 아니에요.** 검증은 스냅숏에서 새 볼륨을 만들어 다른 인스턴스에서 읽어 보는 훈련뿐이에요.

### 7.3 부팅 가드 — 복원한 VM이 스스로 일을 시작하지 않게

VM에서만 켜는 플래그 `headlessHost`(기본 `false`, `AFDESK_HEADLESS_HOST=1`)를 더해요. Mac의 로컬 Desk는 지금 동작 그대로예요.

부팅 때 `afdesk-bootguard.service`(oneshot, 서버와 타이머보다 먼저)가 모드를 정해 `/run/afdesk/mode`에 써요.

| 모드 | 조건 | 서버 | 조정 타이머 | 푸는 법 |
|---|---|---|---|---|
| `normal` | 결속이 맞고, 지난번과 같은 부팅 | 전부 | 돎 | — |
| `boot-hold` | 결속은 맞는데 boot_id가 바뀜(재부팅, stop→start) | 화면·조회·사람이 낸 af 호출은 됨. **자동으로 시작하는 것은 전부 안 함** | 돎(정리는 언제나 안전) | 사람이 화면이나 `codeden host resume`으로 재개 |
| `quarantine` | 결속이 안 맞음(다른 기계, 또는 되돌린 볼륨) | loopback 화면 읽기 전용. 단일 호출기가 읽기 종류만 통과시켜요. tailscale 진입·QA 배정 안 함 | **안 돎** | `codeden host adopt`(아래) |

- **결속**은 두 값이에요. (가) 루트의 `/etc/machine-id`와 데이터 볼륨 `<home>/host-binding.json`의 `machineId`, (나) 루트의 `/var/lib/afdesk/epoch`와 `host-binding.json`의 `epoch`. epoch는 `normal`로 들어갈 때마다 새 난수를 데이터 쪽 → 루트 쪽 순서로 써요. 새 루트에 옛 볼륨(복원)은 (가)가 어긋나고, 같은 기계에서 볼륨만 옛 스냅숏으로 바꾼 경우는 (나)가 어긋나요. 쓰는 도중 죽으면 어긋난 것으로 보여 격리돼요(안전한 쪽).
- **"자동으로 시작하는 것"**은 서버가 기동 때 켜는 루프들이에요: `af.start()`가 켜는 붙이기 루프(`app/apps/server/src/af/runtime.ts:92`), `services.orchestration.start()`, `automations`·`factory`, `botRunDriver`의 drain(`app/apps/server/src/server.ts:420-441` 구간), 그리고 routine과 새로 생길 QA 배정이에요. 이것들을 한 함수로 묶고 모드가 `normal`일 때만 불러요. 붙이기 루프는 host id가 이 호스트인 카드에 워커를 붙이므로(§7.3 계약) 이것을 막지 않으면 복원한 VM이 옛 run을 이어서 돌려요.
- **`boot-hold`를 둔 이유.** 대역 밖 정지(§6.1)가 진짜 정지가 되려면 다시 켰을 때 워커가 저절로 살아나면 안 돼요. 대가는 AWS 점검 재부팅 뒤 사람이 한 번 눌러야 한다는 것이에요. 정확성을 먼저 골랐어요.
- **`codeden host adopt`**(VM의 로컬 CLI, 서버가 꺼진 상태에서 `desk.server.lock`을 잡고 돌아요. §26.4의 복원과 같은 잠금):
  1. `af status --board`가 **전체 보류**를 보이지 않으면 거절해요(읽는 필드는 CD-3에서 §3.7에 맞춰요). 보류는 사람이 `af hold --global --pause`로 걸어요(사람 전용 동사, §16.2). `adopt` 자신은 af 상태를 바꾸지 않아요.
  2. §26.4의 정화 5항목(estop 보존, policy_epoch 상향, 미결 승인 void, 진행 중 사용 기록 uncertain, routine 전부 paused)을 그 자리에서 돌려요.
  3. QA 항목을 더해요: 끝나지 않은 attempt는 `unknown`, 미결 QA 승인은 void, 임대는 회수, 노드 토큰은 폐기.
  4. 설치 토큰을 다시 발급하고 페어링 세션을 모두 지워요.
  5. `host-binding.json`을 새 값으로 쓰고 모드를 `boot-hold`로 둬요. 재개는 사람이 따로 해요.

### 7.4 복원 훈련

훈련은 **격리 상태에서 읽기만 하고 버려요.** `adopt`하지 않아요. 원장에 한 줄도 쓰지 않아요.

1. 원본 VM에서 기준을 떠요: `af status --all`, `af status --board`의 출력과 각 run 원장의 `run.done` 줄.
2. 스냅숏을 찍고, 그 스냅숏으로 새 볼륨 + 새 인스턴스를 만들어요.
3. 새 인스턴스가 `quarantine`으로 올라오는지 봐요: 모드 파일, 워커 프로세스 0, 조정 타이머 비활성, tailscale serve 설정 없음.
4. 읽기 동사만으로 기준과 비교해요: 끝난 run의 `run.done` 줄이 같고, Desk 화면의 카드 상태가 `af status`와 같아요.
5. 훈련 전후로 복원 볼륨의 원장 파일 해시가 같음을 확인하고(쓰지 않았다는 증거), 걸린 시간(스냅숏, 볼륨 생성, 부팅, 비교)을 적어요. 인스턴스와 볼륨을 지워요.

## 8. 모바일 QA 분리

### 8.1 원칙

- **QA는 af의 입력이 아니에요.** QA 결과는 `run.done`, 병합, 릴리스, 카드 완료를 승인하지 않아요. 기존 계약도 QA 판정에 `isAfRunDone: z.literal(false)`를 박아 뒀어요(`app/packages/contracts/src/harness-progress.ts:548`). QA 서비스는 af 호출기를 import하지 않아요(lint로 강제, §11).
- **서버가 Mac에 명령을 보내지 않아요.** Mac이 당겨 가요. 서버가 줄 수 있는 것은 "등록된 suite 중 하나 + 커밋 SHA"뿐이에요. 셸 명령, 기기 이름, 빌드 인자는 Mac의 로컬 카탈로그에만 있어요.
- **실행은 app-qa CLI가 해요.** Desk는 app-qa의 리포트를 읽고 연결해요. 화면 캡처나 에이전트의 "완료" 문장으로 판정하지 않아요.

### 8.2 단계

| 단계 | 구성 | 전송 | #135에 필요한가 |
|---|---|---|---|
| P0 | 지금의 Mac 한 대: Desk + app-qa + AVD 1 + Simulator 1 | 없음. Desk 서버가 같은 Mac에서 실행기를 프로세스 안에서 불러요. 원격 큐·새 HTTP 서버 없음 | 예 |
| P1 | VM의 Desk + Mac의 `codeden qa-node` | Mac → VM, tailnet HTTPS(§3.3의 ③). 당기기 | 예 |
| P2 | GitHub Actions의 가상 기기 | — | **아니오.** 이슈를 만들지 않아요. Linux 2코어 $0.006/분, macOS $0.062/분이라 20분 + 15분 한 세트가 $1.05예요([요금표](https://docs.github.com/en/billing/reference/actions-runner-pricing)). 필요가 생기고 지출 차단을 확인한 뒤 따로 열어요. 유료 폴백을 자동으로 타지 않아요 |

P0와 P1은 **같은 서비스, 같은 표, 같은 실행기**를 써요. 다른 것은 실행기를 부르는 자리(서버 프로세스 안 / Mac의 노드 프로세스)뿐이에요.

### 8.3 자료 모델(Desk DB, 새 Drizzle 스키마 `schema-qa.ts`)

지금 QA 증거는 메모리의 `Map`에만 있어서(`app/apps/server/src/qa-evidence/store.ts:35`) 서버를 다시 켜면 사라져요. 이것부터 고쳐요. P4의 `bot_runs`는 다시 쓰지 않아요(도메인 CHECK에 qa가 없어요. `schema-p4.ts:305-306`). §26.4대로 Drizzle 마이그레이션으로만 만들어요.

| 표 | 열쇠 | 주요 열 |
|---|---|---|
| `qa_evidence_records` | `evidence_id` | 기존 `QaEvidenceRecord`를 그대로 담아요(구조 변경 없음). `Map`을 대체 |
| `qa_requests` | `request_id`(클라이언트가 만든 UUID) | `project_id`, `card_origin`, `commit_sha`(40자), `suite_id`, `suite_version`(카탈로그 항목의 SHA-256), `required_platforms`, `payload_sha256`, `state`(`draft`·`approved`·`closed`), `approved_by`, `approved_at`, `created_by` |
| `qa_attempts` | (`request_id`, `attempt`) | `state`(`queued`·`leased`·`running`·`reported`·`unknown`·`cancelled`), `node_id`, `lease_gen`, `lease_expires_at`, `cancel_requested_at`, `cancel_acked_at`, `cause`(`initial`·`human_rerun`) |
| `qa_platform_results` | (`request_id`, `attempt`, `platform`) | `status`, `code`, `artifact_sha256`, `app_qa_run_id`, `device_label`, `os_version`, `required_test_ids`, `tests`(id·verdict·qaStatus), `failed_step`, `result_sha256`, `submitted_at` |
| `qa_result_artifacts` | (`request_id`, `attempt`, `platform`, `artifact_id`) | `kind`(`report_html`·`junit_xml`·`summary_json`·`screenshot_png`·`ui_tree_xml`·`log_text`), `rel_path`, `sha256`, `bytes` |
| `qa_nodes` | `node_id` | `label`, `platforms`, `last_seen_at`, `state`(`active`·`revoked`). 인증은 기존 페어링 세션을 써요(§8.4) |

파일은 지금의 증거 뿌리(`<home>/qa-evidence` 또는 `AFDESK_QA_ARTIFACT_ROOT`, `app/apps/server/src/routes/api.ts:187-193`) 아래 `requests/<request_id>/<attempt>/<platform>/`에 둬요. 다른 실행의 "최신 리포트"가 섞일 자리가 없어요.

요청이 싣는 것은 `requestId, projectId, commitSha, suiteId, suiteVersion, platforms`가 전부예요. 셸, 서명 키, 운영 토큰은 실리지 않아요.

### 8.4 흐름

```mermaid
sequenceDiagram
  participant H as 사람(화면·폰)
  participant S as Desk 서버(qa 서비스)
  participant N as 실행기 (P0 서버 안, P1 Mac 노드)
  participant Q as app-qa
  H->>S: 요청 만들기(requestId, 카드, 커밋, suite) → draft
  H->>S: 승인(payload_sha256) → approved, attempt 1 = queued
  N->>S: claim(nodeId, platforms)
  S-->>N: 임대(attempt, lease_gen) 또는 없음
  N->>S: started(lease_gen) — 받아들여져야 기기를 건드려요
  N->>Q: qa run (run-id 는 요청·attempt·플랫폼에서 정함, result-json 지정)
  Q-->>N: summary.json, 리포트, JUnit
  N->>S: 증거 올리기(해시)
  N->>S: 결과 보고(result_sha256)
  S-->>H: 플랫폼별 결과, 실패면 알림
```

- **요청 만들기.** 같은 `requestId` + 같은 내용이면 기존 것을 돌려줘요. 내용이 다르면 409예요. 커밋은 사람이 타이핑하지 않고 카드의 run이 가리키는 SHA에서 골라요. 봇·PM은 초안(`draft`)까지만 만들 수 있어요.
- **승인.** 사람만 해요(데스크톱 소유자 또는 `mobile:standard` 세션). `payload_sha256`을 같이 보내서 본 내용과 승인한 내용이 같음을 묶어요. `mobile:readonly`는 GET이 아닌 요청이 이미 막혀 있어요(`security.ts:385-400`). Slack·GitHub 메시지와 MCP 도구는 승인 권한이 아니에요.
- **실행기**는 Mac의 로컬 카탈로그(`qa-suites.json`: suite마다 저장소, 플랫폼별 빌드 argv, 산출물 경로, 앱 id, 전용 기기, 필수 테스트 id)를 읽어요. 카탈로그 항목의 해시가 요청의 `suite_version`과 다르면 실행하지 않고 `BLOCKED(suite_mismatch)`예요. 소스는 Mac이 직접 원격에서 fetch해요(P0는 로컬 경로도 허용). **af가 관리하는 worktree를 쓰지 않고** QA 전용 체크아웃에서 빌드해요. 그래서 원격에 올라간 커밋만 QA할 수 있어요.
- **P1의 인증**은 새 방식을 만들지 않아요. 지금의 페어링(`/api/network/tailscale/pair` → `/api/network/pair/exchange`, `app/apps/server/src/routes/network.ts:403,496`)으로 세션을 만들되 범위를 새 값 **`qa:node`**로 줘요. `tailscaleGate`에 가지 하나를 더해요: `qa:node` 세션은 `/api/qa-node/*`와 `/api/health`만, 모바일 세션은 `/api/qa-node/*`를 못 봐요. 지금의 `POST /api/qa-evidence`에는 노드 전용 인증이 없으므로(`app/apps/server/src/routes/harness-progress.ts:155-168`, 주체 판정은 `:31-40`) 노드는 그 길을 쓰지 않아요.
- **기기 충돌.** 노드는 한 번에 attempt 하나만 쥐어요. 두 번째 요청은 `queued`로 기다려요.
- **알림.** 실패·BLOCKED·미확인은 `requestId`, 플랫폼, 실패 단계, 증거 링크(세션이 있어야 열려요)를 담아 기존 푸시 경로(`app/apps/server/src/push/`)로 보내요 [추정: 푸시 경로의 재사용 가능 여부는 QA-4에서 확인].

### 8.5 판정의 뜻

| 값 | 뜻 | 되는 때 |
|---|---|---|
| **PASS** | 판정했고 통과 | 그 플랫폼의 **필수 테스트 id 전부**가 `summary.json`에 있고 전부 PASS, 개수가 카탈로그와 같고, 설치한 산출물의 SHA-256과 커밋이 요청과 같을 때만 |
| **FAIL** | 판정했고 실패 | 앱을 설치·실행했고 필수 테스트 중 하나 이상이 FAIL |
| **BLOCKED** | 판정할 수 없었음 | 기기 없음·미준비, 빌드·설치 실패, 인프라 오류, 필수 테스트 미실행, 리포트 없음, 해시 불일치, 실행 도중 노드가 죽음(`interrupted`). `code`에 사유를 남겨요 |
| **미확인**(`UNKNOWN`) | Desk가 모름 | 임대를 준 뒤 노드가 사라짐, 실행 중 임대 만료, 복원 정화. 끝 상태가 아니에요. 같은 attempt의 늦은 보고가 오면 풀려요 |

- app-qa의 `qaStatus`(PASS·FAIL·INCONCLUSIVE·BLOCKED·NOT_RUN·SKIPPED, app-qa `src/report/status.ts`)는 닫힌 쪽으로 옮겨요: PASS→PASS, FAIL→FAIL, 나머지는 전부 BLOCKED예요.
- **전체 표시**는 저장하지 않고 계산해요. 현재 attempt에서 필수 플랫폼이 **전부 PASS일 때만** 전체 PASS예요. 하나라도 FAIL이면 FAIL, 아니면 BLOCKED, 아니면 미확인, 아니면 대기예요. iOS Simulator를 끄면 iOS가 BLOCKED라서 전체 PASS가 나올 수 없어요.
- 생체 인증·PIN·실제 푸시처럼 실기기가 필요한 항목은 필수 테스트에 넣지 않고 "실기기 확인 필요(자동 판정 없음)" 줄로만 보여요. Simulator 결과로 통과시키지 않아요.

### 8.6 멱등성과 단절(모델 13)

| 상황 | 규칙 |
|---|---|
| 같은 요청을 두 번 보냄 | `request_id`가 유일해요. 두 번째는 기존 것을 돌려줘요 |
| claim 응답이 유실됨 | 노드가 다시 claim하면 **같은 임대**를 받아요. 새 attempt가 생기지 않아요 |
| 임대만 받고 시작 전에 끊김 | 임대가 만료되면 `queued`로 돌아가요. 아무것도 실행되지 않았으니 안전해요 |
| 노드가 옛 임대를 들고 돌아옴 | `started`가 거절돼요. 노드는 실행하지 않고 버려요. **`started`가 받아들여지기 전에는 기기를 건드리지 않아요** |
| 실행 중에 끊김 | 임대가 만료되면 `unknown`("노드 오프라인 · 실행 미확인")이에요. **자동으로 다시 대기열에 넣지 않아요.** 이미 실행했을 수 있기 때문이에요 |
| 끊겼다 돌아와 결과를 보냄 | 같은 attempt·같은 `lease_gen`이면 받아서 `reported`가 돼요 |
| 결과 보고 응답이 유실돼 다시 보냄 | `result_sha256`이 같으면 변화 없이 200, 다르면 409예요. 먼저 기록된 결과를 덮어쓰지 않아요 |
| 노드가 실행 중 죽었다 재시작 | 노드의 저널에 시작 표지만 있고 `summary.json`이 없으면 `BLOCKED(interrupted)`로 보고해요. **자동 재실행 금지.** `summary.json`이 있으면 그것을 다시 보고해요. app-qa run id가 (요청, attempt, 플랫폼)에서 정해지고 app-qa가 이미 있는 run 디렉터리를 거부하므로 같은 id로 두 번 실행할 수 없어요 |
| 증거 없이 완료 처리 | 결과 보고 트랜잭션이 참조한 증거 파일이 디스크에 있고 해시가 맞는지 확인해요(지금의 `verifyQaArtifactsOnDisk`, `store.ts:51-56`). 없으면 409 |
| 취소 | 아무도 안 쥔 attempt는 바로 `cancelled`예요. 임대·실행 중이면 "취소 요청됨"이고, **노드가 ack한 뒤에만 "취소 완료"**예요. 노드가 오프라인이면 "취소 요청됨 · 노드 오프라인"에 머물러요 |
| 다시 실행 | 사람이 누를 때만 attempt가 하나 늘어요. 옛 attempt와 그 늦은 보고는 기록으로 남고 현재 판정을 바꾸지 않아요 |

이 상태기계를 새 파일 `design/model/qa_lease_model.py`(모델 13)로 둬요. af의 절차가 아니므로 `abort_model.py`에 넣지 않아요. 시안(부록 B)을 돌린 결과예요.

| 설정 | 상태 수 | 결과 |
|---|---|---|
| 설계(모든 장치 켬) | 518 | 반례 0, 순환 0 |
| 겹침: 먼저 온 결과 우선 끔 | 518 | 반례 0 (실행이 한 번뿐이라 다른 결과가 오지 않아요. 방어 겹침이에요) |

성질은 Q1(attempt 하나는 기기에서 한 번만 실행), Q2(기록된 결과는 바뀌지 않음), Q3("취소 완료"면 노드가 실행 중이 아님), Q4(노드가 돌아온 끝 상태는 `reported` 또는 `cancelled`), Q5(노드가 없는 끝 상태에 `leased`·`running`이 남지 않음)예요. 변이 6개는 모두 검출됐어요.

| 변이 이름 | 끄는 장치 | 시안의 반례 |
|---|---|---|
| `qa_requeue_running` | 실행 중 만료를 대기로 되돌림 | Q1 |
| `qa_no_start_check` | 시작 전에 임대를 다시 확인하지 않음 | Q1 |
| `qa_rerun_on_restart` | 노드 재시작 뒤 자동 재실행 | Q1 |
| `qa_cancel_optimistic` | 누르자마자 "취소 완료" | Q3 |
| `qa_no_lease_expiry` | 임대에 기한 없음 | Q5 |
| `qa_no_late_report` | 미확인 뒤의 늦은 보고를 받지 않음 | Q4 |

### 8.7 화면과 app-qa

- **태스크의 QA 탭**(카드 상세, `app/apps/web/src/components/af/af-run-panel.tsx` 옆): 요청 목록, 승인 버튼(권한이 있을 때만), attempt별 플랫폼 결과, 증거 링크, 취소·다시 실행. 표시는 카드·커밋·산출물 해시·attempt에 묶인 것만 보여요. 수동 증거(기존 `QaEvidencePanel.tsx`)는 그 아래에 그대로 둬요. 둘을 한 표로 합치지 않아요.
- **app-qa에 더할 것**(app-qa 저장소, 86d5685 기준 `run.ts`는 "리포트: <경로>"만 찍어요): `qa run --run-id <id>`(이미 있는 run 디렉터리면 거부), `qa run --result-json <파일>`(`RunSummary`를 파일로). Desk는 표준 출력을 긁지 않아요.

## 9. 보안 — 위협과 막는 장치

| # | 위협 | 막는 장치 | 남는 위험 |
|---|---|---|---|
| 1 | 인터넷에서 VM의 Desk·SSH에 닿음 | 보안 그룹 인바운드 0, 서버는 loopback(`listener.ts:30-34`), sshd는 `tailscale0`만, Funnel 끔 | Tailscale 계정 탈취 → 계정에 2단계 인증. 사람의 일 |
| 2 | tailnet의 다른 기기가 VM에 닿음 | ACL: 소유자 기기와 `tag:qa-node`만. sshd는 공개키만 | 소유자 기기가 뚫리면 VM도 뚫려요. 로컬 Desk도 같은 가정이에요 |
| 3 | 폰 세션으로 과한 일을 함 | 기존 `tailscaleGate`: 프로젝트 추가·제거·설치 금지(`security.ts:22-26`), readonly는 변경 금지(`:385-400`) | — |
| 4 | QA 노드(또는 뚫린 Mac)가 VM을 조종함 | `qa:node` 범위는 `/api/qa-node/*`만. 노드는 SSH 자격이 없어요. 결과는 자기 임대의 attempt에만 쓸 수 있어요 | 거짓 PASS를 보고할 수 있어요 → QA는 아무것도 자동 승인하지 않아요(§8.1) |
| 5 | 뚫린 VM이 Mac에서 명령을 실행함 | VM은 Mac으로 연결을 시작하지 못해요(ACL). 서버가 줄 수 있는 것은 suite id와 커밋 SHA뿐이고 명령은 Mac의 카탈로그에 있어요 | **후보 커밋의 빌드 스크립트는 Mac에서 돌아요.** QA 노드를 전용 macOS 계정으로 돌리고 서명 키·운영 토큰을 두지 않아요. 저장소는 카탈로그의 허용 목록만 |
| 6 | Mac의 에이전트가 `af --remote`로 사람 전용 동사를 냄 | tty가 없으면 pty를 안 줘서 Ci예요. `AF_HUMAN_SURFACE`를 넘기지 않아요(§4.2) | Mac의 에이전트가 pty를 흉내 내면 로컬에서도 같은 일이 돼요. 기존 한계와 같아요 |
| 7 | 원격 모드에서 설치 토큰이 Mac으로 옴 | 메모리에만 두고 디스크에 안 써요. 포워드 포트는 Mac의 loopback이고 토큰 없이는 못 써요 | Mac의 같은 사용자 프로세스가 앱의 메모리를 읽을 수 있으면 토큰을 얻어요. SSH 키로도 같은 권한을 얻으므로 새 권한은 아니에요 |
| 8 | 스냅숏에서 비밀이 샘 | 비밀은 루트 볼륨, 스냅숏은 데이터 볼륨만(§5.2). 스냅숏 암호화([EBS 암호화](https://docs.aws.amazon.com/ebs/latest/userguide/ebs-encryption.html)) | 설치 토큰·세션 해시는 스냅숏에 있어요 → `adopt`가 다시 발급·삭제 |
| 9 | 복원한 VM이 옛 승인·예약으로 일을 벌임 | 부팅 가드의 격리, `adopt`의 정화(§7.3) | 사람이 격리된 VM에서 손으로 af 변경 동사를 치는 것은 못 막아요. 훈련 절차가 읽기만 하라고 정해요 |
| 10 | 요금 폭주 | 무인 실행 금지 + 바깥 천장(§5.3). `automations`·`factory` 끔 | 사람이 지켜보는 run 안의 폭주 → 선불 한도까지 |
| 11 | `/mcp`가 tailnet에 보임 | loopback 전용 경로(`server-network.ts:81-82`). 진입 종류가 `tailscale-remote`면 거절 | — |
| 12 | 프롬프트 주입된 워커가 VM의 비밀을 읽음 | 워커의 샌드박스와 등급 A는 기존 계약대로. 키는 워커 환경에만, GitHub 토큰은 저장소 범위로 | 워커는 자기 API 키를 볼 수 있어요. 전용 키 + 선불 한도로 피해를 묶어요 |

## 10. 계약 변경 제안 (승인 필요)

이 문서는 `CONTRACTS.md`, `DESIGN.md`를 고치지 않았어요. 아래를 설계 변경 절차로 승인받은 뒤 DS-0에서 반영해요.

| # | 문서·절 | 제안 |
|---|---|---|
| 1 | `DESIGN.md` §0.6 T9, §9.2 G9 | 규칙 유지 + 각주: tailnet 안 SSH 포워드와 Tailscale Serve는 loopback 바인딩을 유지하는 길이므로 허용. `remoteAccess`는 계속 끔 |
| 2 | `CONTRACTS.md` §3(동사), §3.1(종료 코드), §7.5 | `af remote add/list/remove`, `af --remote <별칭> <argv…>` 신설. 로컬 상태를 건드리지 않고 `ssh` exec, argv는 POSIX 인용으로 보존, 환경 변수 전달 없음, pty는 표준 입출력이 둘 다 tty일 때만. 종료 코드 **75** = 전송 실패(접수 여부 미확인). `M1.md` §7의 섞어 쓰기 시나리오(E-8–E-10)에 "터미널 쪽이 `af --remote`"인 경우를 더함 |
| 3 | `CONTRACTS.md` §6.6(이어받는 주체) | 줄 추가: "헤드리스 호스트의 상시 OS 타이머 — 10초마다 `af reconcile --all --timeout 5`. 재부팅을 넘는다. 격리 상태에서는 돌지 않는다" |
| 4 | `CONTRACTS.md` §7.2 또는 화면 계약(C13) | 원격 표면의 표시 규칙: 카드 상태는 스냅숏에서만, 요청 띠 네 가지(§6.2), 종료 코드 0을 "취소됨"으로 그리지 않음, 끊기면 "미접수"를 "미확인"으로 내림 |
| 5 | `DESIGN.md` §0.5 UD2 | 재결정 문구: "원격 VM의 워커는 API 키. 구독 토큰은 사용자가 약관을 확인한 뒤의 선택지. 인증 파일 복사 금지" |
| 6 | `DESIGN.md` §0.8 M7 "원격 러너 = VM 검증 환경" 줄 | 이 줄을 독립 트랙으로 당김. 착수 조건 중 UD2 재결정은 충족. 구조 A는 `loopback` 전송을 쓰므로 새 전송 방식은 범위 밖. 무인 실모델 실행은 비용 천장 뒤 |
| 7 | `CONTRACTS.md` §26.4 | 정화 항목 추가(끝나지 않은 QA attempt → `unknown`, 미결 QA 승인 void, 임대 회수·노드 토큰 폐기, 설치 토큰 재발급). 헤드리스 호스트의 결속·부팅 가드·`adopt` 규칙(§7.3) |
| 8 | `CONTRACTS.md` 새 절(§27 제안) "모바일 QA 요청과 결과의 경계" | `qa_*`는 Desk 영역이고 af의 입력이 아님. 승인은 사람만. PASS·FAIL·BLOCKED·미확인의 정의(§8.5). 임대·보고의 멱등 규칙(§8.6). QA는 완료·병합·릴리스를 승인하지 않음 |
| 9 | TS 코드 계약 | `app/packages/contracts`: `MobileScope`에 `"qa:node"` 추가(`network.ts:236`), QA 요청·결과 스키마, 호스트 모드 상태. `app/apps/server/src/afdesk-flags.ts`의 `AfdeskFlags`에 `headlessHost`(기본 `false`, CD-3에서). `CONTRACTS.md`가 아니라 코드 계약이지만 같이 승인받아요 |
| 10 | `design/model/` | `gates_model.py`에 모델 12와 변이 7개(§6.2, 부록 A), 새 파일 `qa_lease_model.py`에 모델 13과 변이 6개(§8.6, 부록 B), 각 출력 파일과 `README.md`. **`abort_model.py`와 `output.txt`는 변경 없음** |

## 11. 구현 분해

한 패키지 = 한 브랜치 = 한 PR이에요. 저장소가 다르면 이슈도 그 저장소에 열어요.

### 11.1 순서

```mermaid
flowchart LR
  DS0["DS-0 설계 변경 + 모델"] --> CT1["CT-1 contracts"]
  DS0 --> CD1["CD-1 af --remote (core)"]
  DS0 --> CD2["CD-2 deploy/vm"]
  DS0 --> QA2["QA-2 app-qa 옵션"]
  CT1 --> CD3["CD-3 server: headless host"]
  CD3 --> CD4["CD-4 cli: codeden host"]
  CT1 --> CD5["CD-5 web: 원격 표시"]
  CD1 --> CD6["CD-6 desktop: 원격 붙기"]
  CD5 --> CD6
  CT1 --> QA1["QA-1 server: QA 영속화"]
  QA1 --> QA3["QA-3 server: 요청·승인·P0 실행기"]
  QA2 --> QA3
  QA3 --> QA4["QA-4 web: QA 탭"]
  QA3 --> QA5["QA-5 server: 노드 API"]
  QA5 --> QA6["QA-6 cli: codeden qa-node"]
  CD2 --> EV1["EV-1 Lima 리허설"]
  CD4 --> EV1
  CD6 --> EV1
  QA4 --> EV2["EV-2 P0 QA 증거"]
  EV1 --> EV3["EV-3 AWS 이전 + 복원 훈련"]
  EV3 --> EV4["EV-4 P1 QA 증거"]
  QA6 --> EV4
  EV3 --> EV5["EV-5 실모델 한 건"]
```

클라우드 트랙(CD)과 QA 트랙(QA)은 CT-1 뒤로 서로 기다리지 않아요. 같은 패키지를 건드리는 것끼리만 순서가 있어요(server: CD-3 → QA-1 → QA-3 → QA-5).

### 11.2 하위 이슈

| ID | 패키지(저장소) | 내용 | 수락 명령 | 수락 기준 |
|---|---|---|---|---|
| DS-0 | `design/` | §10의 1–8·10을 반영. 모델 12·13과 출력, README | `cd design/model && python3 -I gates_model.py > /tmp/g.txt; echo rc=$?; diff /tmp/g.txt gates_output.txt && echo SAME` · `python3 -I qa_lease_model.py > /tmp/q.txt; echo rc=$?; diff /tmp/q.txt qa_output.txt && echo SAME` · `git diff --stat main -- design/model/abort_model.py design/model/output.txt` | rc=0, SAME 둘. 모델 12는 설계 반례 0·변이 7/7, 모델 13은 반례 0·변이 6/6. 마지막 명령의 출력이 비어 있음. 소유자의 설계 변경 승인 |
| CT-1 | `app/packages/contracts` | §10의 9 | `cd app && pnpm --filter @codeden/contracts typecheck && pnpm --filter @codeden/contracts test` | 통과. 기존 스키마의 값은 그대로(추가만) |
| CD-1 | `agentflow-core` `crates/af-cli` | `af remote …`, `af --remote`(§4.1–4.2) | `cargo test -p af-cli remote`(가짜 `ssh`를 PATH 앞에 둔 argv 왕복 테스트 포함) · `af remote add t --ssh localhost && af --remote t status --all; echo rc=$?` · `af remote add dead --ssh 192.0.2.1 && af --remote dead status --all; echo rc=$?` | 공백·따옴표·`$()`·빈 문자열 인자가 그대로 도착. 원격 종료 코드 0·1·2·3·4·78이 그대로 나옴. 닿지 못하면 75와 `remote_unreachable`. 파이프에서는 pty 없음. `AF_HUMAN_SURFACE`를 설정해도 원격에 안 감. `--remote` 호출 뒤 로컬 상태 뿌리에 새 파일 0 |
| CD-2 | `deploy/vm/`(새 디렉터리) | 멱등 `provision.sh`, systemd 유닛(서버, 조정 타이머, 부팅 가드), 방화벽, sshd 설정, tailnet 정책 파일, Lima 템플릿 `lima.yaml`, 운영 문서 | `limactl start --name afdesk-reh deploy/vm/lima.yaml` · `limactl shell afdesk-reh -- sudo /opt/afdesk/provision.sh --check` · `limactl shell afdesk-reh -- sudo -u afdesk af doctor` · `limactl shell afdesk-reh -- ss -ltnH` · `limactl shell afdesk-reh -- sudo find /data -name 'auth.json' -o -name '.credentials*'` | `--check`가 rc=0. `af doctor`가 **등급 A**. 듣는 소켓이 loopback·`tailscale0`·Lima 자체 SSH뿐. `/data` 아래 인증 파일 0. 재부팅 뒤 `systemctl --user -M afdesk@ list-timers`에 조정 타이머가 있음. 볼륨 표식이 없으면 서버 유닛이 뜨지 않음 |
| CD-3 | `app/apps/server` | `headlessHost` 플래그, 모드 읽기, 자동 시작 루프 묶기(§7.3), 격리 때 호출기의 읽기 전용, `adopt`의 정화 함수 | `cd app && pnpm --filter @codeden/server exec vitest run src/host` · `pnpm lint:af && pnpm lint:single-core` | 모드별 테스트: `boot-hold`에서 붙이기 루프·routine·botRunDriver·QA 배정이 시작되지 않고 사람의 abort는 됨. `quarantine`에서 쓰기 종류 af 호출이 호출기에서 거절됨. `headlessHost=false`면 기존 테스트가 전부 그대로 통과 |
| CD-4 | `app/apps/cli` | `codeden host status\|resume\|adopt` | `cd app && pnpm --filter codeden exec vitest run` · 리허설에서 `codeden host status --json` | 전체 보류가 없으면 `adopt` 거절. 서버가 떠 있으면(`desk.server.lock`) `adopt` 거절. `adopt` 뒤 모드는 `boot-hold` |
| CD-5 | `app/apps/web` | 요청 띠 상태기계(§6.2), 오프라인 띠와 버튼 잠금, 호스트 모드 배너와 재개 버튼 | `cd app && pnpm --filter @codeden/web exec vitest run src/components/af` | 모델 12의 변이 7개에 대응하는 단위 테스트가 있음(낙관적 표시 없음, 종료 코드 0을 취소됨으로 안 그림, 기한, EOF → 미확인, 다시 읽기, 끊기면 미접수 → 미확인) |
| CD-6 | `app/apps/desktop` | 원격 서버에 붙기(§4.4), 끄는 기능 | `cd app && pnpm --filter @codeden/desktop typecheck && pnpm lint:electron` · 리허설의 수동 절차 | 로컬 서버를 띄우지 않음. 토큰이 Mac 디스크에 없음(`grep -r` 로 home 확인). 포워드 포트가 쓰이고 있으면 다른 포트를 고르지 않고 오류. SSH를 죽이면 5초 안에 오프라인 띠 |
| QA-1 | `app/apps/server` | `schema-qa.ts` + 마이그레이션, `QaEvidenceCollector`를 DB로 | `cd app && pnpm --filter @codeden/server exec vitest run src/qa-evidence src/db` | 증거를 넣고 서버(스토어)를 다시 만들어도 같은 기록이 나옴. `Map` 저장이 없음. 기존 라우트 테스트 통과 |
| QA-2 | `app-qa` 저장소 | `--run-id`, `--result-json` | app-qa 저장소의 테스트 명령 [추정: 구현 때 README에서 확인] · `node bin/qa.ts run … --run-id x --result-json /tmp/r.json; node bin/qa.ts run … --run-id x; echo rc=$?` | 두 번째 호출이 실행 없이 0이 아닌 코드로 거부. `/tmp/r.json`이 `RunSummary` 모양 |
| QA-3 | `app/apps/server` | QA 서비스(요청·승인·attempt·보고·취소), P0 로컬 실행기, 알림 | `cd app && pnpm --filter @codeden/server exec vitest run src/qa` · `pnpm lint:af` | 모델 13의 변이 6개에 대응하는 테스트. 가짜 실행기로 한 바퀴 돈 뒤 `af-calls.jsonl`의 쓰기 종류 호출 0. `src/qa/`가 `af/invoke`를 import하면 lint 실패. `mobile:readonly`의 승인이 403 |
| QA-4 | `app/apps/web` | 태스크 QA 탭(§8.7) | `cd app && pnpm --filter @codeden/web exec vitest run src/components/qa` | 필수 플랫폼 하나가 BLOCKED·미확인이면 전체 PASS가 안 나옴. 다른 attempt의 증거가 섞이지 않음. 권한 없는 세션에는 승인 버튼이 없음 |
| QA-5 | `app/apps/server` | `/api/qa-node/*`, `tailscaleGate`의 `qa:node` 가지 | `cd app && pnpm --filter @codeden/server exec vitest run src/qa src/security.test.ts` [추정: 테스트 파일 이름] | `qa:node` 세션이 `/api/af/*`·`/api/sessions/*`에 403/404. 모바일 세션이 `/api/qa-node/*`에 403/404. 남의 임대로 보고하면 409 |
| QA-6 | `app/apps/cli` | `codeden qa-node`(claim → 실행 → 보고, 저널) | `cd app && pnpm --filter codeden exec vitest run` · EV-4의 절차 | 저널 테스트: 시작 표지만 있으면 재실행하지 않고 BLOCKED 보고. 임대가 무효면 app-qa를 부르지 않음 |
| EV-1 | 증거(문서 PR, `docs/evidence/135/`) | Lima 리허설, Fake 프로바이더만 | 아래 §11.3의 절차 | 체크리스트 전부에 명령과 출력이 붙음 |
| EV-2 | 증거 | P0 QA: 같은 Mac, AVD 1 + Simulator 1 | §11.3 | 〃 |
| EV-3 | 증거 | AWS 이전, 복원 훈련, 비용 기록 | §11.3. 사람이 계정으로 실행 | 〃 |
| EV-4 | 증거 | P1 QA: VM + Mac 노드 | §11.3 | 〃 |
| EV-5 | 증거 | VM에서 실모델 run 한 건을 PR까지(사람이 지켜봄) | `af --remote vm start …` 뒤 `af --remote vm status …`, 콘솔의 사용량 화면 | PR이 열리고 `run.done`이 원장에 있음. 쓴 금액을 적음. §12의 1·2가 먼저 확인됨 |

### 11.3 증거 절차(수락 체크리스트)

**EV-1 Lima 리허설** — 유료 호출 0.

- [ ] `af doctor`가 `afdesk` 사용자로 등급 A. 안 나오면 M4의 K16을 선행으로 걸고 멈춰요. **root로 돌리지 않아요.**
- [ ] Mac 앱을 원격 모드로 붙여 Fake 프로바이더로 태스크 하나를 `run.done`까지.
- [ ] 워커가 도는 중에 `systemctl --user stop afdesk-server`. 워커가 살아 있고(`af --remote reh status`), `af --remote reh abort …`만으로 끝나요.
- [ ] 취소를 누른 직후 SSH를 끊어요(`kill` ssh). 화면은 "접수 여부 미확인", VM의 원장에는 표지와 `run.aborted`. 다시 붙으면 카드가 취소됨.
- [ ] 서버를 죽이고 중단 명령도 `kill -9`. 20초 안에 조정 타이머가 정리를 끝내요.
- [ ] Mac을 재우고 30분 뒤 깨워요. 워커는 그동안 진행했어요.
- [ ] `limactl stop` → `start`. `boot-hold`로 올라오고 워커 0. 재개를 누르면 이어져요.
- [ ] 터미널 `af --remote`와 앱을 번갈아 써요(`M1.md` §7의 E-8–E-10을 원격 터미널로). 전부 터미널로 한 결과와 원장·board가 같아요.
- [ ] 포워드한 Origin·Host로 변경 요청이 통과해요(§3.2의 포트 가정 확인).

**EV-2 P0 QA** — 이슈 댓글의 기준을 그대로 옮겼어요.

- [ ] 잠근 Mac, 폰 LTE에서 요청 한 건을 승인. AVD와 Simulator에 후보 빌드가 설치되고 고정 smoke가 돌아요.
- [ ] 정상 빌드 → PASS, 일부러 깨뜨린 빌드 → FAIL, 기기 미준비 → BLOCKED.
- [ ] Simulator를 끄거나 필수 케이스를 빼면 전체 PASS가 안 나와요.
- [ ] 읽기 전용 폰은 승인하지 못해요. 백그라운드·단절 뒤 같은 `requestId`와 상태로 돌아와요.
- [ ] 같은 요청을 두 번 보내도 한 번만 실행. Desk를 실행 중에 재시작해도 재실행하지 않고 사실에 맞는 상태가 남아요.
- [ ] 서버 재시작 뒤 증거가 남아 있어요. 다른 실행의 리포트가 섞이지 않아요.
- [ ] QA가 PASS여도 카드·병합 상태가 그대로예요. 새 LLM 호출·유료 폴백 0.

**EV-3 AWS 이전과 복원 훈련** — 사람이 계정으로 해요.

- [ ] 리전, 인스턴스 유형, 볼륨 크기, 한 달 예상액과 첫 주의 실제 청구액.
- [ ] 보안 그룹 인바운드 0(`aws ec2 describe-security-groups`), 바깥에서 22·443 닫힘.
- [ ] EV-1의 체크리스트를 EC2에서 다시(Fake 프로바이더).
- [ ] §7.4의 복원 훈련 1회. 격리로 올라옴, 워커 0, 읽기만으로 일치, 원장 해시 불변, 걸린 시간.
- [ ] 스냅숏 뒤에 push한 PR이 있는 상태로 복원했을 때의 모습을 적어요.
- [ ] 폰 페어링 두 개(`standard`, `readonly`)로 LTE에서 조회·접수.

**EV-4 P1 QA**

- [ ] Mac을 끊은 채 EC2에서 조회·요청·승인이 돼요. QA는 "대기".
- [ ] 임대만 받은 요청과 이미 실행을 시작한 요청이 화면에서 구분돼요(대기 / 실행 미확인).
- [ ] 중복 전달, Desk 재시작, Mac 재접속 뒤에도 재실행·덮어쓰기 없음.
- [ ] 취소는 노드가 확인한 뒤에만 "취소 완료".
- [ ] 노드 세션으로 `/api/af/*`가 막혀요. VM에서 Mac으로 가는 연결이 ACL에 막혀요.

### 11.4 #135를 닫는 조건

DS-0 … QA-6의 PR이 병합되고, EV-1 … EV-5의 체크리스트가 전부 명령·출력과 함께 채워졌을 때예요. P2(CI 가상 기기), 무인 실모델 실행, 구독 토큰은 닫는 조건이 아니에요.

## 12. 사람이 확인해야 하는 것

도구로 정할 수 없는 것만 남겼어요.

1. **구독 토큰을 쓸 것인가.** 쓰지 않으면 확인할 것이 없어요(기본이 API 키). 쓰려면 Anthropic 약관에서 "본인이 빌린 VM에서 본인 구독으로 공식 CLI를 사람 없이 돌리는 것"이 허용되는지 사람이 읽고 정해요.
2. **바깥 비용 천장.** Console(와 OpenAI)에서 전용 워크스페이스·선불 크레딧·자동 충전 끔이 실제로 요청을 멈추는지, 한도를 얼마로 둘지.
3. **AWS 계정의 실제 값.** 리전의 잔여 용량, 인스턴스 유형(arm64가 프로젝트의 빌드 도구와 맞는지), 실제 청구액.
4. **설계 변경 승인.** §10의 표. 특히 종료 코드 75와 `boot-hold`(재부팅 뒤 사람이 한 번 눌러야 함)는 운영 습관을 바꿔요.
5. **QA 카탈로그의 내용.** 어느 저장소·어느 기기·어느 테스트 id가 "필수"인지는 소유자가 Mac에서 정해요.

## 부록 A. 모델 12 시안 (원격 표면)

저장소 밖에서 `python3 -I remote_surface_model.py --trace`로 돌렸어요(2026-11-26). `gates_model.py`로 옮길 때는 자체 탐색기 대신 `abort_model.explore`·`report`를 써요. 상태는 `run`(L/A/D), `intent`(표지), `mem`(범위 안 프로세스), `cmd`(중단 명령: 1 표지 전, 2 표지 뒤), `srv`(Desk 서버), `link`, `wire`(1 요청, 3·4·5 응답), `b`(띠: 0 없음, 1 요청 중, 2 접수됨, 3 미확인, 4 미접수), `k`(카드), `want`예요.

```
== 모델 12(시안): 원격 표면 ==
설계(모든 장치 켬)                              상태   628 전이   3032  반례 0
SIGHUP 무시 끔(F2 와 재시도가 덮는다)            상태   624 전이   3014  반례 0
상시 타이머 끔 + 서버는 죽지 않는다고 가정        상태   314 전이   1359  반례 0
remote_optimistic                               상태   676 전이   3266  반례: R1,R5
remote_eof_accept                               상태   652 전이   3152  반례: R1,R5
remote_code0_cancelled                          상태   680 전이   3240  반례: R2
remote_no_deadline                              상태   448 전이   1992  반례: R4
remote_no_reread                                상태   284 전이   1326  반례: R5
remote_no_vm_timer                              상태   628 전이   2970  반례: R3
remote_stale_nak                                상태   628 전이   2964  반례: R6
모델 12 변이 검출: 7 / 7
```

<details>
<summary>소스 (remote_surface_model.py)</summary>

```python
#!/usr/bin/env python3
"""모델 12 시안: 원격 표면(클라이언트 C ↔ core 기계 V). abort_model.py 의 BFS 관례를 따른다.
V 의 중단 절차(계약 §6.4)는 바꾸지 않고 추상화한다: cmd(중단 명령) 1=표지 전, 2=표지 뒤 정리 중.
"""
import sys
from collections import deque

L, A, D = 0, 2, 3
F = ["run", "intent", "mem", "cmd", "srv", "link", "wire", "b", "k", "want"]
IX = {n: i for i, n in enumerate(F)}
#        run intent mem cmd srv link wire b  k  want
INIT = (L,  0,     1,  0,  1,  1,   0,   0, 0, 0)
BASE = dict(deadline=True, eof_unknown=True, optimistic=False, code0_cancelled=False,
            status_reread=True, vm_timer=True, server_tick=True, server_immortal=False,
            offline_demotes=True, ignore_sighup=True, retry=True)
TRUTH = {L: 0, A: 5, D: 6}


def upd(s, **kw):
    t = list(s)
    for k, v in kw.items():
        t[IX[k]] = v
    return tuple(t)


def trans(s, c):
    run, intent, mem, cmd, srv, link, wire, b, k, want = s
    o = []
    E = lambda lab, **kw: o.append((lab, "env", upd(s, **kw)))
    P = lambda lab, **kw: o.append((lab, "prog", upd(s, **kw)))
    # ---- 환경 -----------------------------------------------------------
    if b != 1 and wire == 0:
        if link == 1:
            E("user:화면에서 취소", want=1, wire=1, b=(2 if c["optimistic"] else 1))
        else:
            E("user:화면에서 취소(연결 없음, 보내지 못함)", want=1, b=3)
    if cmd == 0 and run != A and not (run == D and intent == 1):
        E("other:다른 표면(V 의 터미널, 폰)이 af abort", cmd=1)
    if run == L and intent == 0 and cmd != 2:
        E("run 이 완료됨(run.done)", run=D)
    if link == 1:
        kw = dict(link=0)
        if wire in (3, 4, 5):
            kw["wire"] = 0
        if not c["ignore_sighup"] and cmd in (1, 2):
            kw["cmd"] = 0
        E("net:연결 끊김(가던 응답은 유실)", **kw)
        if wire == 1:
            E("net:연결 끊김(가던 요청도 유실)", link=0, wire=0)
    else:
        E("net:연결 복구", link=1)
    if cmd in (1, 2):
        E("fault:V 의 중단 명령이 죽음", cmd=0)
    if cmd == 1:
        E("fault:표지를 공개하지 못함(종료 코드 1·3)", cmd=0, wire=(5 if (link == 1 and b == 1 and wire == 0) else wire))
    if srv == 1 and not c["server_immortal"]:
        E("fault:V 의 Desk 서버가 죽음", srv=0)
    # ---- 진행 -----------------------------------------------------------
    if wire == 1 and link == 1 and cmd == 0:
        if run == A or (run == D and intent == 1):
            P("V:요청 도착, 이미 끝 상태 → 종료 코드 0", wire=(3 if b == 1 else 0))
        else:
            P("V:요청 도착, af abort 시작", wire=0, cmd=1)
    if cmd == 1:
        P("V:표지 공개 + fsync (접수)", intent=1, cmd=2)
    if cmd == 2:
        resp = lambda code: (code if (link == 1 and b == 1 and wire == 0) else wire)
        P("V:범위 종료, 원장 기록 → 종료 코드 0", mem=0, run=(A if run == L else run), cmd=0, wire=resp(3))
        P("V:예산 소진 → 종료 코드 4(정리 남음)", cmd=0, wire=resp(4))
    f2 = c["vm_timer"] or (c["server_tick"] and srv == 1)
    if intent == 1 and cmd == 0 and (mem or run == L) and f2:
        P("F2:V 의 범위 밖 후속 호출(상시 타이머 또는 서버의 주기 호출)", mem=0, run=(A if run == L else run))
    if wire in (3, 4, 5) and link == 1:
        if wire == 5:
            P("C:응답 도착(1·3) → 미확인으로 두고 스냅숏을 기다림", wire=0, b=3)
        elif wire == 3 and c["code0_cancelled"]:
            P("C:응답 도착(0) → [변이] 카드를 '취소됨'으로", wire=0, b=2, k=5)
        else:
            P("C:응답 도착(0·4) → 접수됨", wire=0, b=2)
    if b == 1 and c["deadline"]:
        P("C:요청 기한 만료 → 미확인(가던 응답은 버림)", b=3, wire=(0 if wire in (3, 4, 5) else wire))
    if b == 1 and link == 1 and wire == 0 and cmd == 0:
        if c["eof_unknown"]:
            P("C:연결이 종료 코드 없이 닫힘 → 미확인", b=3)
        else:
            P("C:연결이 종료 코드 없이 닫힘 → [변이] 접수됨", b=2)
    if link == 0 and b == 4 and c["offline_demotes"]:
        P("C:연결 끊김 감지 → '미접수'를 '미확인'으로 내림", b=3)
    if link == 1 and c["status_reread"]:
        if k != TRUTH[run]:
            P("C:스냅숏 반영(카드)", k=TRUTH[run])
        if b in (3, 4) and intent == 1:
            P("C:스냅숏에 표지 → 접수됨", b=2)
        elif b == 0 and want == 1 and intent == 1:
            P("C:스냅숏에 표지 → 접수됨", b=2)
        elif b == 3 and intent == 0:
            P("C:스냅숏에 표지 없음 → 미접수(다시 누를 수 있음)", b=(4 if want == 1 else 0))
    if c["retry"] and not any(kind == "prog" for _, kind, _ in o):
        if b == 4 and want == 1 and link == 1 and wire == 0 and intent == 0 and cmd == 0:
            P("F3:사용자가 다시 누름", wire=1, b=1)
    return o


def safety(s):
    run, intent, mem, cmd, srv, link, wire, b, k, want = s
    bad = []
    if b == 2 and intent == 0:
        bad.append("R1")
    if (k == 5 and run != A) or (k == 6 and run != D):
        bad.append("R2")
    return bad


def sink(s):
    run, intent, mem, cmd, srv, link, wire, b, k, want = s
    bad = []
    if intent == 1 and (mem or run == L or cmd):
        bad.append("R3")
    if b == 1:
        bad.append("R4")
    if link == 1:
        if b == 3 or k != TRUTH[run] or (b == 4 and intent == 1) or (want == 1 and intent == 0):
            bad.append("R5")
    else:
        if b == 4:
            bad.append("R6")
    return bad


def explore(cfg):
    seen = {INIT: None}
    q = deque([INIT])
    viol = {}
    ntr = 0
    prog = {}
    while q:
        s = q.popleft()
        for p in safety(s):
            viol.setdefault(p, s)
        ts = trans(s, cfg)
        ntr += len(ts)
        pg = [t for _, kind, t in ts if kind == "prog"]
        prog[s] = pg
        if not pg:
            for p in sink(s):
                viol.setdefault(p, s)
        for lab, kind, t in ts:
            if t not in seen:
                seen[t] = (s, lab)
                q.append(t)
    color = {}
    for root in prog:
        if root in color:
            continue
        stack = [(root, iter(prog[root]))]
        color[root] = 1
        while stack:
            node, it = stack[-1]
            for nxt in it:
                cst = color.get(nxt, 0)
                if cst == 1:
                    viol.setdefault("CYCLE", nxt)
                elif cst == 0:
                    color[nxt] = 1
                    stack.append((nxt, iter(prog[nxt])))
                    break
            else:
                color[node] = 2
                stack.pop()
    return seen, ntr, viol


def path(seen, s):
    out = []
    while seen[s] is not None:
        p, lab = seen[s]
        out.append(lab)
        s = p
    return list(reversed(out))


def report(name, cfg, expect_clean, show=False):
    seen, ntr, viol = explore(cfg)
    ok = (not viol) == expect_clean
    print("%-66s 상태 %5d 전이 %6d  %s  [%s]" % (name, len(seen), ntr,
          "반례 0" if not viol else "반례: " + ",".join(sorted(viol)), "기대대로" if ok else "기대와 다름"))
    if show and viol:
        p0 = sorted(viol)[0]
        for lab in path(seen, viol[p0]):
            print("      ", lab)
        print("       => %s 위반, 상태 %s" % (p0, dict(zip(F, viol[p0]))))
    return ok


def main():
    show = "--trace" in sys.argv
    ok = True
    print("== 모델 12(시안): 원격 표면 ==")
    ok &= report("설계(모든 장치 켬)", BASE, True)
    print("-- 겹침 확인: 꺼도 반례가 없어야 한다")
    ok &= report("SIGHUP 무시 끔(F2 와 재시도가 덮는다)", dict(BASE, ignore_sighup=False), True)
    ok &= report("상시 타이머 끔 + 서버는 죽지 않는다고 가정", dict(BASE, vm_timer=False, server_immortal=True), True)
    print("-- 변이: 반례가 나와야 한다")
    muts = [
        (dict(optimistic=True), "remote_optimistic: 보내자마자 '접수됨'"),
        (dict(eof_unknown=False), "remote_eof_accept: 종료 코드 없는 종료를 접수로 봄"),
        (dict(code0_cancelled=True), "remote_code0_cancelled: 종료 코드 0 을 '취소됨'으로 그림"),
        (dict(deadline=False), "remote_no_deadline: 요청에 기한 없음"),
        (dict(status_reread=False), "remote_no_reread: 미확인 뒤 스냅숏을 다시 읽지 않음"),
        (dict(vm_timer=False), "remote_no_vm_timer: V 의 후속 호출이 Desk 서버뿐"),
        (dict(offline_demotes=False), "remote_stale_nak: 끊긴 뒤에도 '미접수'를 그대로 둠"),
    ]
    n = 0
    for kw, name in muts:
        r = report(name, dict(BASE, **kw), False, show)
        n += 1 if r else 0
        ok &= r
    print("모델 12 변이 검출: %d / %d" % (n, len(muts)))
    print("결과: %s" % ("기대대로" if ok else "기대와 다른 항목 있음"))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
```

</details>

## 부록 B. 모델 13 시안 (QA 임대와 결과)

`python3 -I qa_lease_model.py --trace`로 돌렸어요(2026-11-26). 상태는 `att`(Q 대기, LS 임대, RN 실행 중, UK 미확인, RP 보고됨, CN 취소됨), `gen`(임대 세대), `h`(노드가 쥔 것: 1 임대, 2 실행 중, 3 저널에 결과, 4 시작 표지만), `hgen`, `execs`(기기 실행 횟수), `res`(기록된 결과), `jres`(저널의 결과), `link`, `nd`(노드 프로세스), `cq`(취소 요청)예요.

```
== 모델 13(시안): QA 임대와 결과 ==
설계(모든 장치 켬)                              상태   518 전이   1613  반례 0
first-wins 끔                                   상태   518 전이   1613  반례 0
qa_requeue_running                              상태  1485 전이   4776  반례: Q1,Q3
qa_no_start_check                               상태  2697 전이   9186  반례: Q1,Q3
qa_rerun_on_restart                             상태   818 전이   2531  반례: Q1
qa_cancel_optimistic                            상태   376 전이   1152  반례: Q3
qa_no_lease_expiry                              상태    96 전이    255  반례: Q5
qa_no_late_report                               상태   590 전이   1793  반례: Q4
모델 13 변이 검출: 6 / 6
```

<details>
<summary>소스 (qa_lease_model.py)</summary>

```python
#!/usr/bin/env python3
"""모델 13 시안: 모바일 QA 요청 하나의 attempt 하나(서버 S ↔ QA 노드 N). af 의 상태가 아니다(Desk DB 의 qa_* 표)."""
import sys
from collections import deque

Q, LS, RN, UK, RP, CN = range(6)
F = ["att", "gen", "h", "hgen", "execs", "res", "jres", "link", "nd", "cq"]
IX = {n: i for i, n in enumerate(F)}
INIT = (Q, 0, 0, 0, 0, 0, 0, 1, 1, 0)
BASE = dict(lease_expiry=True, requeue_running=False, start_check=True, rerun_on_restart=False,
            cancel_optimistic=False, first_wins=True, late_report=True)
MAXGEN = 3


def upd(s, **kw):
    t = list(s)
    for k, v in kw.items():
        t[IX[k]] = v
    return tuple(t)


def trans(s, c):
    att, gen, h, hgen, execs, res, jres, link, nd, cq = s
    o = []
    E = lambda lab, t: o.append((lab, "env", t))
    P = lambda lab, t: o.append((lab, "prog", t))
    U = lambda **kw: upd(s, **kw)
    up = link == 1 and nd == 1
    # ---- 환경 -----------------------------------------------------------
    E("net:연결 끊김" if link else "net:연결 복구", U(link=1 - link))
    if nd == 1:
        E("fault:노드 프로세스가 죽음(Mac 재부팅 포함)", U(nd=0, h={1: 0, 2: 4}.get(h, h)))
    else:
        E("노드 재시작", U(nd=1))
    if cq == 0 and att in (Q, LS, RN, UK):
        if att == Q:
            E("user:QA 취소(아직 아무 노드도 갖지 않음) → 취소 완료", U(cq=1, att=CN))
        elif c["cancel_optimistic"]:
            E("user:QA 취소 → [변이] 바로 '취소 완료'", U(cq=1, att=CN))
        else:
            E("user:QA 취소 → '취소 요청됨'", U(cq=1))
    if up and h == 0 and att == Q and cq == 0 and gen < MAXGEN:
        E("claim 처리됨, 응답 유실", U(att=LS, gen=gen + 1))
    # ---- 진행 -----------------------------------------------------------
    cannot_beat = link == 0 or nd == 0 or h == 0
    if c["lease_expiry"] and cannot_beat:
        if att == LS:
            P("S:임대 만료(시작 전) → 대기로", U(att=Q))
        elif att == RN:
            P("S:임대 만료(실행 중) → " + ("[변이] 대기로" if c["requeue_running"] else "미확인"),
              U(att=(Q if c["requeue_running"] else UK)))
    if att == Q and cq == 1:
        P("S:취소 요청 + 아무도 갖지 않음 → 취소 완료", U(att=CN))
    if up and h == 0:
        if att == Q and cq == 0 and gen < MAXGEN:
            P("N:claim → 임대", U(att=LS, gen=gen + 1, h=1, hgen=gen + 1))
        elif att == LS:
            P("N:claim(같은 임대를 다시 받음)", U(h=1, hgen=gen))
    if nd == 1 and h == 1:
        valid = att == LS and hgen == gen
        if cq == 1 and link == 1 and valid:
            P("N:시작 전 취소 확인 → 취소 완료", U(h=0, att=CN))
        elif link == 1 and valid:
            P("N:started 접수 → 기기에서 실행 시작", U(att=RN, h=2, execs=min(execs + 1, 2)))
        elif link == 1 and c["start_check"]:
            P("N:임대가 무효 → 실행하지 않고 버림", U(h=0))
        elif not c["start_check"]:
            P("N:[변이] 임대 확인 없이 실행 시작", U(h=2, execs=min(execs + 1, 2)))
    if nd == 1 and h == 2:
        if cq == 1 and link == 1:
            P("N:실행 중 취소 확인 → 중단하고 ack", U(h=0, att=(CN if att in (RN, UK) else att)))
        for r, name in ((1, "PASS"), (2, "FAIL"), (3, "BLOCKED")):
            P("N:실행 끝(%s), 저널에 기록" % name, U(h=3, jres=r))
    if nd == 1 and h == 4:
        if c["rerun_on_restart"]:
            P("N:[변이] 재시작 뒤 자동 재실행", U(h=2, execs=min(execs + 1, 2)))
        else:
            P("N:재시작, 저널에 시작 표지만 있음 → BLOCKED(interrupted) 로 보고 준비", U(h=3, jres=3))
    if up and h == 3:
        ok_state = att in ((RN, UK) if c["late_report"] else (RN,))
        if ok_state and hgen == gen and res == 0:
            P("N:증거 올린 뒤 결과 보고 → 기록", U(h=0, res=jres, att=RP))
        elif res != 0 and res != jres and not c["first_wins"]:
            P("N:[변이] 다른 결과로 덮어씀", U(h=0, res=jres, att=RP))
        else:
            P("N:보고 거절 또는 같은 결과 재전송(변화 없음)", U(h=0))
    return o


def safety(p, s):
    att, gen, h, hgen, execs, res, jres, link, nd, cq = s
    bad = []
    if execs > 1:
        bad.append("Q1")
    if p is not None and p[IX["res"]] != 0 and res != p[IX["res"]]:
        bad.append("Q2")
    if att == CN and h == 2:
        bad.append("Q3")
    return bad


def sink(s):
    att, gen, h, hgen, execs, res, jres, link, nd, cq = s
    bad = []
    if link == 1 and nd == 1:
        if att not in (RP, CN) and gen < MAXGEN:
            bad.append("Q4")
        if att == UK:
            bad.append("Q4")
    elif att in (LS, RN):
        bad.append("Q5")
    return bad


def explore(cfg):
    seen = {INIT: None}
    q = deque([INIT])
    viol = {}
    ntr = 0
    prog = {}
    while q:
        s = q.popleft()
        ts = trans(s, cfg)
        ntr += len(ts)
        pg = [t for _, k, t in ts if k == "prog"]
        prog[s] = pg
        if not pg:
            for p in sink(s):
                viol.setdefault(p, s)
        for lab, k, t in ts:
            for p in safety(s, t):
                if p not in viol:
                    if t not in seen:
                        seen[t] = (s, lab)
                    viol[p] = t
            if t not in seen:
                seen[t] = (s, lab)
                q.append(t)
    color = {}
    for root in prog:
        if root in color:
            continue
        stack = [(root, iter(prog[root]))]
        color[root] = 1
        while stack:
            node, it = stack[-1]
            for nxt in it:
                cst = color.get(nxt, 0)
                if cst == 1:
                    viol.setdefault("CYCLE", nxt)
                elif cst == 0:
                    color[nxt] = 1
                    stack.append((nxt, iter(prog.get(nxt, []))))
                    break
            else:
                color[node] = 2
                stack.pop()
    return seen, ntr, viol


def path(seen, s):
    out = []
    while seen[s] is not None:
        p, lab = seen[s]
        out.append(lab)
        s = p
    return list(reversed(out))


def report(name, cfg, expect_clean, show=False):
    seen, ntr, viol = explore(cfg)
    ok = (not viol) == expect_clean
    print("%-62s 상태 %5d 전이 %6d  %s  [%s]" % (name, len(seen), ntr,
          "반례 0" if not viol else "반례: " + ",".join(sorted(viol)), "기대대로" if ok else "기대와 다름"))
    if show and viol:
        p0 = sorted(viol)[0]
        for lab in path(seen, viol[p0]):
            print("      ", lab)
        print("       => %s 위반, 상태 %s" % (p0, dict(zip(F, viol[p0]))))
    return ok


def main():
    show = "--trace" in sys.argv
    ok = True
    print("== 모델 13(시안): QA 임대와 결과 ==")
    ok &= report("설계(모든 장치 켬)", BASE, True)
    print("-- 겹침 확인: 꺼도 반례가 없어야 한다")
    ok &= report("first-wins 끔(실행이 한 번뿐이라 다른 결과가 오지 않는다)", dict(BASE, first_wins=False), True)
    print("-- 변이: 반례가 나와야 한다")
    muts = [
        (dict(requeue_running=True), "qa_requeue_running: 실행 중 만료를 대기로 되돌림"),
        (dict(start_check=False), "qa_no_start_check: 시작 전에 임대를 다시 확인하지 않음"),
        (dict(rerun_on_restart=True), "qa_rerun_on_restart: 노드 재시작 뒤 자동 재실행"),
        (dict(cancel_optimistic=True), "qa_cancel_optimistic: 누르자마자 '취소 완료'"),
        (dict(lease_expiry=False), "qa_no_lease_expiry: 임대에 기한 없음"),
        (dict(late_report=False), "qa_no_late_report: 미확인 뒤의 늦은 보고를 받지 않음"),
    ]
    n = 0
    for kw, name in muts:
        r = report(name, dict(BASE, **kw), False, show)
        n += 1 if r else 0
        ok &= r
    print("모델 13 변이 검출: %d / %d" % (n, len(muts)))
    print("결과: %s" % ("기대대로" if ok else "기대와 다른 항목 있음"))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
```

</details>

## 부록 C. 외부 자료

| 주제 | 출처 | 이 문서가 쓴 사실 |
|---|---|---|
| Claude Code 인증 | https://code.claude.com/docs/en/authentication | 인증 우선순위, `ANTHROPIC_API_KEY`, `claude setup-token`과 `CLAUDE_CODE_OAUTH_TOKEN` |
| Claude Code 법률·준수 | https://code.claude.com/docs/en/legal-and-compliance | OAuth는 "ordinary use", 한도는 "ordinary, individual usage" 전제 |
| Agent SDK와 구독 | https://support.claude.com/en/articles/15036540-use-the-claude-agent-sdk-with-your-claude-plan | `claude -p`·SDK의 구독 한도 처리가 바뀌는 중 |
| 월간 API 크레딧 | https://support.claude.com/en/articles/17154008-monthly-api-credits-for-max-ultra-and-team-plans | 크레딧 소진 뒤 자동 충전이 없으면 멈춤(이 크레딧에 한해) |
| Codex 인증 | https://developers.openai.com/codex/auth | 자동화는 API 키 권장, `codex login --device-auth`, `auth.json`은 비밀번호처럼 |
| Tailscale Serve | https://tailscale.com/docs/reference/tailscale-cli/serve | tailnet 전용, `--bg`는 재부팅 뒤에도 유지, loopback 대상, Funnel은 공인 |
| Tailscale SSH | https://tailscale.com/docs/features/tailscale-ssh | `check` 모드, tailscaled 재시작 때 세션 끊김 |
| Tailscale 태그 | https://tailscale.com/docs/features/tags | 서버에 태그를 붙이는 방식 |
| GitHub Actions 요금 | https://docs.github.com/en/billing/reference/actions-runner-pricing | Linux 2코어 $0.006/분, macOS $0.062/분 |
| AWS 서울 EC2 온디맨드 | AWS 공개 요금 JSON(`b0.p.awsstatic.com/pricing/2.0/meteredUnitMaps/ec2/USD/current/ec2-ondemand-without-sec-sel/Asia Pacific (Seoul)/Linux/index.json`, 2026-11-24 게시) | t4g.xlarge $0.1664, t3.xlarge $0.208, m7g.large $0.1003 |
| AWS EBS 요금 | 같은 곳의 `…/ec2/USD/current/ebs.json` | gp3 $0.0912/GB·월, 스냅숏 $0.05/GB·월 |
| EC2 수명 주기 | https://docs.aws.amazon.com/AWSEC2/latest/UserGuide/ec2-instance-lifecycle.html | stop 중에도 EBS 과금 |
| EBS 스냅숏·암호화 | https://docs.aws.amazon.com/ebs/latest/userguide/ebs-snapshots.html , https://docs.aws.amazon.com/ebs/latest/userguide/ebs-encryption.html | 시점 일관·증분, 스냅숏 암호화 |
| Lima | https://lima-vm.io/docs/config/vmtype/vz/ , https://lima-vm.io/docs/config/mount/ | macOS 기본 vz(1.0부터), 마운트 종류 |

확인 안 함: AWS 스냅숏 수명 주기 정책 서비스의 세부, 공인 IPv4·전송 요금, 인스턴스 유형의 vCPU·메모리 표, Tailscale이 쓰는 아웃바운드 포트, Console 선불 크레딧의 차단 동작, Claude Code의 설정 디렉터리 환경 변수 이름, OpenSSH가 신호로 죽은 원격 명령에 주는 종료 코드.
