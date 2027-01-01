# Reviewer 읽기 허용 목록 — strace 원자료에서 뽑기 (#111 P1, G-1)

기준 main `170b83d`(af sha256 `a7501ebe62f3fcc72f3d45664db4e351ccf2db5e177de9bd8be5fbdcff1591df`), 현행 reviewer
profile(`/` read, env 상속) 아래에서 reviewer 프로세스 트리를 기록했다.

```
strace -f -qq -s 256 -e trace=%file,%process -o <file> <driver>
python3 -I tools/strace_paths.py <file> '<reviewer exec regex>' <run root>=@T|@R
```

`tools/strace_paths.py`는 reviewer 기동(`--version` probe가 아닌 `-p`·`exec` 실행)을 뿌리로 clone/fork 반환값을
따라 트리를 만들고, 그 트리의 경로 인자(첫 두 따옴표 인자 중 절대 경로)를 성공·errno·호출 종류로 센다.
`<unfinished ...>`·`<... resumed>` 반쪽은 pid별로 이어 붙인다. 요약은 `evidence/strace-{fixture,claude,codex}.json`
(경로 정규화: `<id>`·`<pid>`·`review-<n>`; 원시 strace는 커밋하지 않는다 — 크기 6.6 MB·6.7 MB).

| 기록 | 실행 | 뿌리 | pid | 경로 |
|---|---|---|---|---|
| fixture | `tests/test_review.py::test_done_requires_two_independent_reviewer_approvals` (afnr, 통과) | 4 (claude·codex × 2 setup) | 4 | 134 |
| Claude 실제 | `tools/real_reviewer_once.py` — `/opt/claude-code/bin/claude` 2.1.318 pin, 깨끗한 env(PATH·HOME·LC_ALL; 자격 증명·proxy 없음) | 1 | 23 | 426 |
| Codex 실제 | 같은 실행 — `/home/user/frozen/codex-dist/bin/codex` 0.165.0 pin | 1 | 123 | 995 |

**실제 provider 기록은 부분 기록이다.** 자격 증명과 proxy를 주지 않았으므로 두 CLI 모두 모델 호출 전에 끝났다
(Codex `evidence.review{verdict: unavailable}`, run `blocked(provider_unavailable)`). 인증 뒤 모델이 도구로 읽는 경로
(suffix 파일 Read, checkout 탐색의 나머지)는 이 기록에 없다 — G-7 smoke에서만 확인된다.

## Landlock이 중재하는 접근만 허용 근거로 쓴다

Landlock은 `open`(읽기·디렉터리 목록)·`execve`·쓰기 계열만 판정한다. `stat`·`lstat`·`statx`·`newfstatat`·`readlink`·
`access`/`faccessat2`·`statfs`·`chdir`·`getcwd`는 판정하지 않는다(kernel `security/landlock/fs.c`에 해당 hook 없음). 기록의
상위 디렉터리 `stat`/`readlink` 연쇄(`/home`, `/home/afnr`, `@R/home/.local/...`)는 그래서 규칙이 필요 없다.

## 성공한 `open`/`execve` — 묶음별 처리

| 묶음 | fixture | Claude | Codex | 새 profile | 근거 |
|---|---|---|---|---|---|
| `/usr`·`/lib*`·`/bin`·`/sbin` | ✓ | ✓ | ✓ | verify 시스템 읽기 집합 | 셋 다 이 안에서만 라이브러리·인터프리터를 연다 |
| `/etc/{ld.so.cache,localtime,alternatives,ssl,hosts,resolv.conf,nsswitch.conf,os-release,passwd}` | ✓ | ✓ | ✓ | verify `/etc` 열거 | 전부 기존 열거 안 |
| `/etc/gitconfig` | — | ✓ 6 | ✓ 68 | **넣지 않음** | verify와 같은 계약: env `GIT_CONFIG_NOSYSTEM=1` (§9 v2.10.2 (f)) |
| `/etc/{host.conf,machine-id,gnutls,debuginfod,profile,profile.d}` | — | host.conf·machine-id | host.conf·gnutls·debuginfod·profile·profile.d | **넣지 않음** | 판정 입력이 아니다(resolver 기본값·telemetry id·login shell 스냅숏). 없을 때 동작은 G-7 smoke로만 확인 — 미실행이면 미검증 |
| provider pin 디렉터리 | fixture-bin | `/opt/claude-code/bin` | `/home/user/frozen/codex-dist/bin` | **pin 디렉터리 자체** (`toolchain_dirs`) | execve 대상. Codex는 부모의 `codex-package.json`도 열었다 — 부모는 넣지 않는다(verify pin 규칙과 같음) |
| 리뷰 대상 checkout | stat | open·inotify | stat | **read** | 리뷰 대상 |
| `review-<n>/prompt-prefix.md`·`prompt-suffix.md` | ✓ 둘 다 | prefix | (모델 호출 전 종료) | **두 파일 각각 read** (`input_files`) | argv가 둘을 가리킨다(`launch::argv`) |
| `home-<provider>`·`scratch-<provider>` | 쓰기 | 쓰기 | 쓰기 | **read-write** | 기존과 같음 |
| `/proc/self/*` | — | statm·stat·cgroup·fd·exe·uid_map | cgroup·exe | `proc_self: true` | 직접 실행된 프로세스만 성립(G45) |
| `/proc/{version,filesystems,mounts,sys/vm/*}`, `/sys/{fs/cgroup,kernel/mm,devices/system/cpu}` | overcommit_memory | ✓ | ✓ | **넣지 않음** | "`/proc/self`만"(작업 지시). 없을 때 동작은 G-4(fixture)·G-7(실제)로 확인 |
| `/dev/{null,urandom,tty}` | — | null | null·urandom | 장치 파일 규칙 | 기존 `DEVICE_FILES` |
| `/dev/shm` | — | — | — | **넣지 않음** | 셋 다 쓰지 않았다 |
| fixture 설정(`AF_FIXTURE_REVIEW` → tmp 경로) | ✓ | — | — | 시험 쪽 변경: pin 디렉터리의 `review.json` | 제품 허용 목록에 시험 전용 경로·env를 넣지 않는다 |

기록에서 거부(DAC)로 끝난 접근 가운데 눈여겨볼 것: Claude CLI는 `/home/claude/.claude/remote/.oauth_token`·
`.session_ingress_token`을 고정 경로로 열어 본다(이 실행에서는 DAC EACCES). `/` read profile에서는 그 파일이 읽을 수
있는 곳에 있으면 reviewer가 읽는다 — 열거 profile에서는 목록 밖이다.

## env 명시 목록

`%file,%process` 기록은 env 값을 보이지 않는다(`execve`의 envp는 개수만). 목록은 두 출처에서 정했다.

1. **profile 고정 키**(managed worker와 같은 틀): `PATH=/usr/bin:/bin:/usr/sbin:/sbin`, `HOME`·`XDG_{CONFIG,CACHE,DATA,STATE}_HOME`
   = provider home(기존 reviewer 값 유지), `TMPDIR`·`TMP`·`TEMP` = scratch, `GIT_CONFIG_NOSYSTEM=1`,
   `GIT_CONFIG_GLOBAL=/dev/null`, `GIT_TERMINAL_PROMPT=0`.
2. **제어기가 이름으로 넘기는 키**(`review.rs::reviewer_handed`): 그 provider의 `launch::auth_env`(Claude
   `ANTHROPIC_API_KEY`·`ANTHROPIC_AUTH_TOKEN`·`CLAUDE_CODE_OAUTH_TOKEN`, Codex `OPENAI_API_KEY`·`CODEX_API_KEY` — 값이
   있을 때만), `Proxies::read`로 검증한 `HTTP(S)_PROXY`·`NO_PROXY`(대·소문자 둘 다; 잘못된 값은 기동 거부),
   `SSL_CERT_FILE`·`NODE_EXTRA_CA_CERTS`(값이 가리키는 파일을 제어기가 `review-<n>/ca-<provider>/<KEY>.pem`로 복사하고
   그 사본 경로를 준다 — 사본만 read 규칙; 읽을 수 없거나 8 MiB 초과면 기동 거부), Codex 로그인 사본의 `CODEX_HOME`.
   CA 키 둘은 provider 런타임이 읽는 변수(Node: `NODE_EXTRA_CA_CERTS`, OpenSSL/rustls: `SSL_CERT_FILE`)다 — 이
   컨테이너의 proxy CA 설정(`/etc/profile.d/ccr-agent-proxy-ca.sh`)이 내보내는 16개 중 reviewer 런타임에 해당하는
   것만이며, 실제로 충분한지는 G-7 smoke 전까지 미검증이다.

`AF_ATTEMPT_TOKEN`·`AGENT_FLOW_STATE_ROOT`는 어느 목록에도 없다(#111 P2).
