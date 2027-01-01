# 구현 언어·배포·설치 제안 r0 적대적 리뷰 — GPT-6.1-sol (Codex CLI 0.164.0, reasoning medium)

대상: `docs/design/proposals/packaging-install.md` r0. 처분은 r1 끝 처분표.

**판정: r0 전체를 그대로 채택하면 안 됩니다. Rust는 유력하지만, 현재 근거로 다른 언어를 기각할 수는 없습니다. 더 큰 차단 사유는 바이너리 자기 검증의 순환성, 검증 전 exec relay, install 트랜잭션·lease 수명, 회귀 guard의 의미 축소입니다.**

저장소는 수정하지 않았고 `references/`는 읽기만 했습니다. `/tmp`도 읽기 전용이라 측정용 Rust 바이너리 생성은 실패했습니다. 아래에서 구현되지 않은 공격 경로의 결과는 `[추정]`으로 구분합니다.

파일 약칭:

- **P**: `docs/design/proposals/packaging-install.md`
- **D**: `docs/design/agent-flow-v2-design.md`
- **R**: `references/v1@b421c977/`

**재측정 결과**

동일 컨테이너에서 `subprocess.run(argv, input=b"{}", cwd="/tmp")`로 측정했습니다. 명령 순서는 seed 42로 섞었고, 명령별 준비 실행 5회 후 60회를 기록했습니다. 파일을 생성하지 않았습니다.

| 실행 | 평균 ms | p50 ms | p95 ms |
|---|---:|---:|---:|
| `/bin/true` | 1.84 | 1.78 | 2.21 |
| `bun -e ''` | 3.34 | 3.17 | 3.98 |
| Bun stdin 읽기 + JSON 파싱 | 8.39 | 7.78 | 10.95 |
| `node -e ''` | 28.93 | 27.28 | 38.00 |
| Node stdin 읽기 + JSON 파싱 | 29.02 | 26.82 | 41.03 |
| Python 3.11 JSON 처리 | 25.17 | 23.13 | 32.73 |
| Python 3.12 JSON 처리 | 28.06 | 26.54 | 35.26 |
| Python 3.13 JSON 처리 | 28.03 | 25.95 | 36.09 |
| Python 3.11 모듈 import 포함 | 53.45 | 50.34 | 71.25 |
| Python 3.12 모듈 import 포함 | 57.14 | 55.80 | 71.74 |
| Python 3.13 모듈 import 포함 | 58.18 | 55.07 | 72.56 |

Python은 제안과 같은 `-I -P -B`를 사용했습니다. import 집합도 `json, hashlib, subprocess, pathlib, hmac, fcntl, re, shlex, ctypes, tomllib`로 맞췄습니다. 버전은 Rust 1.97.0, Bun 1.4.4, Node 22.22.0, Python 3.11.17/3.12.3/3.13.17입니다. 이 측정은 캐시가 데워진 최소 실행이며 제품 hook 측정은 아닙니다.

1. **critical / 위치: 제안 §4.2·§9, 정본 §13 / 주장: 교체된 바이너리가 자기 무결성을 검사한다는 방어는 성립하지 않는다.**

   **근거:** [P:244](docs/design/proposals/packaging-install.md:244)는 `start/continue/status`와 hook 자신이 바이너리를 검증한다고 하고, [P:457](docs/design/proposals/packaging-install.md:457)은 launcher 교체를 tripwire와 integrity로 탐지한다고 주장한다. 그러나 launcher·hook·tripwire·검증기가 모두 교체 대상 바이너리 하나다. 그 파일을 정상 동작을 흉내 내는 실행 파일로 교체하면 검증 코드는 실행되지 않는다 `[추정]`. 원문 guard도 교체된 launcher를 실행하는 방식이 아니라 별도 검증 경로에서 변조를 검사한다([R `test_hook_integrity.py`:490](references/v1@b421c977/tests/test_hook_integrity.py:490)). 정본은 **실행 전 검증**을 요구한다([D:487](docs/design/agent-flow-v2-design.md:487)).

   **대안:** 신뢰된 외부 진입점이 실행 대상을 검증하도록 하거나, worker가 실행 파일·검증 기준을 변경하지 못하도록 OS 경계를 먼저 갖춘다. 같은 UID의 임의 교체까지 막지 않는 1단계라면 그 한계를 명시하고 “교체 후 반드시 blocked”라는 보장은 삭제해야 한다. 파일 수 하나로 만드는 것이 신뢰 경계의 대체물이 될 수 없다.

2. **high / 위치: 제안 §5.1(3)·P3, 정본 §13 / 주장: origin 자기 digest 제안은 빌드 순환성과 신뢰 순환성을 혼동한다.**

   **근거:** [P:322](docs/design/proposals/packaging-install.md:322)는 완성 바이너리의 SHA256을 그 바이너리에 주입하거나 trailer로 붙이는 방식을 제안한다. 값을 주입하면 해시 대상 바이트가 다시 바뀐다. 특정 영역을 제외하는 별도 해시 규약도 없다. sidecar는 이 문제를 피하지만 바이너리와 함께 바꿀 수 있으므로 배포자의 진위를 증명하지 못한다. `cargo auditable` 의존 목록도 이 신뢰 문제를 해결하지 않는다. 반면 CI 예제의 외부 `AF_SHA256`은 별도 신뢰 경로로 제공된다면 유효하다([P:354](docs/design/proposals/packaging-install.md:354)).

   **대안:** P3 추천을 기각한다. 배포 바이트의 외부 digest pin 또는 고정한 발행자·저장소·workflow identity에 대한 서명/attestation 검증을 **첫 실행 전** 수행한다. 설치 후 자기 해시는 관측·사고 분석용으로만 기록한다.

3. **high / 위치: 제안 §4.2·§5.5, 정본 §6·§14.1 / 주장: 설치본 밖 relay가 무결성 검증과 복구를 모두 우회하거나 막는다.**

   **근거:** [P:236](docs/design/proposals/packaging-install.md:236)는 경로를 찾은 뒤 설치본을 그대로 exec한다. 그 전에 digest·소유자·실행 권한·schema를 확인하는 절차가 없다. 따라서 신뢰된 origin에서 `status`를 호출해도 변조된 설치본으로 진입할 수 있다 `[추정]`. 더 직접적으로, 설치본이 삭제됐으면 `abort`도 설치본을 찾지 못해 실패한다. 하지만 정본의 복구 절차는 바로 `abort → 재설치`이고 install 예외가 없다([D:509](docs/design/agent-flow-v2-design.md:509)).

   **대안:** origin에서 실행할 최소 복구 경로를 명시한다. durable runtime root를 읽는 `status/abort`가 설치본 부재·손상에도 동작해야 한다. 일반 relay는 검증한 대상과 실행 대상을 같은 inode에 결속해야 하며, 복구 명령의 경계 특권 확대와는 별도로 설계해야 한다.

4. **high / 위치: 제안 §4.2, 정본 §6·§13 / 주장: `current_exe().realpath()`는 설치본의 진위나 hardlink의 원래 위치를 증명하지 못한다.**

   **근거:** [P:235](docs/design/proposals/packaging-install.md:235)는 경로 모양만으로 설치본 호출을 판별한다. hardlink에는 symlink와 같은 “원본 경로”가 없다. 다른 경로로 만든 hardlink를 실행하면 그 경로를 기준으로 가짜 설치 root를 구성할 수 있다 `[추정]`. Rust 공식 문서도 `current_exe`의 symlink 동작은 플랫폼별로 다르고 hardlink·경로 교체 공격에 주의하라고 설명한다. [Rust `current_exe`](https://doc.rust-lang.org/std/env/fn.current_exe.html).

   **대안:** 실행 경로는 탐색 단서로만 쓴다. git 등록부의 leader identity, 설치 기록, 검증한 실행 inode를 함께 확인한다. `O_NOFOLLOW`를 마지막 파일에 붙이는 것만으로 부모 경로 교체나 검증 후 rename 경쟁이 해결된다고 주장하지 말고, 디렉터리 fd와 실행 inode 결속을 명시한다.

5. **high / 위치: 제안 §3.2·§3.4·§9, 정본 §13 / 주장: npm wrapper의 checksum 검사는 npm 설치 중 실행되는 코드를 보호하지 못한다.**

   **근거:** [P:158](docs/design/proposals/packaging-install.md:158)의 검증은 wrapper 실행 시점이다. 문서에는 wrapper·플랫폼 패키지·전이 의존성의 `preinstall/install/postinstall` 허용 여부가 없다. lifecycle script가 있으면 이 검사보다 먼저 실행될 수 있다. optional dependency는 설치 실패나 생략도 허용하므로 “설치 성공”과 “실행 바이너리 확보”가 다르다. [npm scripts](https://docs.npmjs.com/cli/v11/using-npm/scripts/), [optionalDependencies](https://docs.npmjs.com/cli/v11/configuring-npm/package-json/#optionaldependencies).

   또한 provenance 생성과 사용자의 검증은 별개다. npm도 provenance가 악성 코드 부재를 보장하지 않는다고 명시한다. [npm provenance](https://docs.npmjs.com/generating-provenance-statements/#provenance-limitations).

   **대안:** 배포 패키지는 lifecycle script·동적 다운로드·native build 없이 바이너리를 동봉하도록 결정한다. 플랫폼 의존성은 정확 버전으로 고정하고, 생략·불일치 시 PATH fallback이나 다운로드 없이 실패시킨다. `--ignore-scripts`, `--omit=optional`, 잘못된 플랫폼 패키지, 일부 패키지만 publish된 상태를 release guard에 넣는다.

6. **high / 위치: 제안 §3.2·§5.1(10), 정본 §13 / 주장: `npx`로 들어온 PATH를 쓰면 “대상 프로젝트 안 파일 실행 금지”를 깨뜨릴 수 있다.**

   **근거:** [P:329](docs/design/proposals/packaging-install.md:329)는 git·uv·node·provider의 `--version`을 실행하면서 대상 안 파일은 실행하지 않는다고 한다. 그러나 대상 안 실행 파일을 후보에서 배제하는 알고리즘이 없다. npm exec는 로컬 패키지 실행 파일도 PATH에 넣는다. [npm exec](https://docs.npmjs.com/cli/v11/commands/npm-exec/#description). 따라서 프로젝트의 `node_modules/.bin/git` 또는 provider 이름이 최초 pin·probe 후보가 될 수 있다 `[추정]`. 절대 경로로 바꾼 뒤 실행하는 것만으로 최초 선택의 신뢰성이 생기지는 않는다.

   **대안:** probe 전에 후보를 정규화하고 대상 checkout·관리 workspace 내부 여부를 확인한다. 대상을 배제한 명시적 bootstrap 탐색 경로와 사용자 지정 경로의 검증 규약을 정한다. 이를 #200의 행동 guard로 고정한다.

7. **high / 위치: 제안 §5.1(7), 정본 §15·§18 / 주장: 파일별 rename은 설치 전체의 원자적 publish가 아니다.**

   **근거:** [P:326](docs/design/proposals/packaging-install.md:326)는 바이너리, alias, 자산, host 등록, gitconfig, kit.json, receipt를 순차 갱신한다. 중간에 죽으면 서로 다른 세대가 섞인다 `[추정]`. “kit.json 마지막”이라고 쓰면서 실제 순서는 그 뒤 receipt다. 인용한 `test_interrupted_publish_keeps_the_previous_config_readable`은 **한 설정 파일**의 staging+rename 검사다([R:184](references/v1@b421c977/tests/test_installer_atomic_writes.py:184)). 별도로 원문에는 중단된 설치를 run이 거부하고 재개하는 guard가 있다([R:703](references/v1@b421c977/tests/test_installer_atomic_writes.py:703)).

   **대안:** durable install journal, 세대 번호, commit 지점, 중단 상태의 run 차단, 사용자 사후 편집 보존을 명시한다. 단일 파일 원자성과 다중 파일 트랜잭션을 구분하고 각 publish 경계의 crash guard를 둔다.

8. **high / 위치: 제안 §5.4, 정본 §15·원장 #140·#226 / 주장: uninstall에서 공유 lock 파일을 삭제하면 inode 결속 lease가 갈라질 수 있다.**

   **근거:** [P:338](docs/design/proposals/packaging-install.md:338)는 `install.lock` 삭제를 명시한다. 프로세스 A가 inode L을 잠근 상태에서 경로를 지우면 B는 새 inode L′를 만들어 잠글 수 있다. 기존 대기자와 신규 호출자가 서로 다른 lock을 소유하는 경로다 `[추정]`. #226은 실제 잠긴 descriptor와 판정한 inode의 결속을 요구한다([원장:205](references/v1@b421c977/regression-ledger/ledger.md:205)).

   **대안:** repo identity 수명 동안 공유 lease inode를 유지한다. 잠금을 푼 뒤 unlink하는 방식도 신규 진입자와 경쟁하므로 충분하지 않다. lock 제거가 꼭 필요하면 별도의 상위 수명 관리 프로토콜이 필요하다.

9. **high / 위치: 제안 §5.1(4)·§5.5, 정본 §14.1·§15 / 주장: 활성 claim만으로 install을 막으면 claim 소실 복구 계약과 충돌한다.**

   **근거:** [P:323](docs/design/proposals/packaging-install.md:323)의 차단 조건은 “활성 claim”이다. 그러나 정본은 claim 소실 상태에서도 ledger가 보존되고 install은 계속 차단되어야 한다([D:509](docs/design/agent-flow-v2-design.md:509)). claim 부재를 inactive로 읽으면 진행 run의 바이너리를 교체할 수 있다 `[추정]`.

   **대안:** 같은 lease 아래 durable run 상태를 권위로 조회하고, claim 부재·손상은 inactive가 아닌 복구 필요 상태로 처리한다. “claim 삭제 후 install 쓰기 0”, “손상 ledger 후 install 쓰기 0”, “abort 뒤에만 재설치 가능”을 명시한다.

10. **high / 위치: 제안 §4.4·§5.1, 정본 §13·원장 #100·#157 / 주장: 실행 바이너리에 일반 자산 보존 규칙을 적용할 때의 처분이 빠졌다.**

    **근거:** [P:272](docs/design/proposals/packaging-install.md:272)는 바이너리 둘을 receipt에 포함하고, 다음 줄은 기록과 다른 파일을 보존하도록 한다. 이후 install은 kit.json을 새로 쓴다. 수정된 구 바이너리를 보존하면서 새 바이너리 digest를 기록하면 설치가 깨지고, 보존한 실제 바이트의 digest를 기록하면 변조를 승인하는 세탁이 된다 `[추정]`. 문서는 이 분기를 정하지 않았다. #100은 현재 hook 해시의 재승인을 금지한다([원장:106](references/v1@b421c977/regression-ledger/ledger.md:106)).

    **대안:** 실행 자산과 편집 가능한 자산의 충돌 처분을 분리한다. 실행 자산 digest 불일치는 쓰기 전에 중단·보고하고, 복구를 선택한 경우에도 바이트 정확 백업과 신뢰된 배포 바이트로의 교체만 허용한다. 기록 없는 바이너리를 일반 “1회 갱신”으로 처리할지도 별도 결정해야 한다.

11. **high / 위치: 제안 §2.6·§4.5·§6.3, 정본 §13 / 주장: “kit 소유 실행 코드는 바이너리 하나”가 OMP extension과 맞지 않는다.**

    **근거:** [P:219](docs/design/proposals/packaging-install.md:219)는 `.omp/extensions/agent-flow-hooks.ts`를 생성하고, [P:397](docs/design/proposals/packaging-install.md:397)도 이를 설치본 생성물로 인정한다. 이것은 host가 실행하는 외부 코드다. 하지만 [P:295](docs/design/proposals/packaging-install.md:295)는 전부 바이너리 digest 하나로 분류하고 receipt 목록에도 extension이 없다. 생성 원천이 바이너리에 들어 있다고 해서 추출된 코드의 변조 검증까지 자동으로 충족되지는 않는다.

    **대안:** OMP extension을 kit 소유 실행 자산으로 별도 분류하고 생성 바이트·digest·등록·실행 host의 경계를 명시한다. “생성물 == 원천” 검사는 빌드 CI뿐 아니라 설치된 생성물에도 적용해야 한다.

12. **high / 위치: 제안 §2.2·§2.3·§2.6, 정본 §7.3 / 주장: 최소 기동 측정으로 제품 hook의 지배항과 p95 목표를 확정했다.**

    **근거:** [P:92](docs/design/proposals/packaging-install.md:92)는 기동이 지배항이라고 단정하고, [P:133](docs/design/proposals/packaging-install.md:133)은 N=32 p95를 100ms로 바꾸려 한다. 그러나 Rust 측정체는 stdin 읽기와 `current_exe`뿐이고 JSON·설치 기록·binding·git·digest·실패 경로가 없다. Python은 여러 모듈 import까지 포함한다. 제안의 hook 표에서도 comment-checker는 command tool과 matcher가 달라 “모든 도구 호출에 6개”가 성립하지 않는다([P:284](docs/design/proposals/packaging-install.md:284)).

    재측정은 Python 비용의 대략적 크기는 지지하지만, Node 평균은 29ms였고 Bun은 JSON 처리 시 8.4ms였다. 최소 실행 수치만으로 제품 경로를 비교할 수 없다는 증거다.

    **대안:** 동일 payload·동일 작업을 수행하는 후보 측정체로 정상·blocked·복구·캐시 적중/실패를 비교한다. 원래 N=32 p95 예산은 유지하고, 실제 hook·host event 단위의 분포를 얻은 뒤 변경한다.

13. **medium / 위치: 제안 §2.1·§2.3·§3, 정본 §16.1 / 주장: “host가 있으면 Node가 반드시 있다”는 배포 채널 선정 근거가 사실이 아니다.**

    **근거:** [P:102](docs/design/proposals/packaging-install.md:102)는 세 host의 npm 배포에서 Node의 필수 존재를 도출한다. Claude 공식 문서는 native 설치를 추천하고, npm 설치도 native 바이너리를 설치한다고 설명한다. 현재 npm 경로의 요구 버전도 제안의 Node 18과 다르다. [Claude 설치 문서](https://code.claude.com/docs/en/setup).

    **대안:** npm을 **Node가 있는 사용자를 위한 선택 채널**로 정당화한다. Node 없는 host 환경에서도 검증된 Release 설치가 동등한 제품 경로여야 한다. npm primary 여부는 사용자 환경 분포나 지원 비용으로 결정한다.

14. **high / 위치: 제안 §2.3·§8, 정본 §9·§18 / 주장: Rust의 안전성 우위를 과장하고 하이브리드를 잘못 정의해 기각했다.**

    **근거:** [P:98](docs/design/proposals/packaging-install.md:98)는 Rust `pre_exec`에는 Python의 스레드 제약이 없다고 설명한다. 하지만 Rust도 fork 이후 malloc·env 접근·mutex 등의 안전 제약을 가진 `unsafe` API다. [Rust `CommandExt`](https://doc.rust-lang.org/std/os/unix/process/trait.CommandExt.html). Landlock crate 사용이 그 제약을 없애지 않는다.

    [P:441](docs/design/proposals/packaging-install.md:441)는 두 언어이면 파서·binding 구현도 반드시 둘이라고 가정한다. Rust가 경계 판정 전체를 소유하고 Python CLI가 같은 Rust API/서브커맨드를 호출하면 중복 구현은 필요 없다. Node core의 flock 부재는 addon 필요성의 근거이지 구현 불가능의 근거가 아니다. Bun의 개발 속도 이점을 인정하면서 “strictly dominated”라고 한 표현도 부정확하다([P:440](docs/design/proposals/packaging-install.md:440)).

    **대안:** Rust는 저수준 경계 코드의 직접성·배포 표면 축소로 평가한다. 비교 대안은 구체적으로 **Python orchestration + Rust 단일 경계 판정기·sandbox launcher**로 다시 정의한다. 그 대안의 실제 비용은 API 버전·오류 전달·추가 실행 자산·Python provisioning이며, 파서 중복은 필연이 아니다.

15. **high / 위치: 제안 §2.3(7)·§7, 정본 §17·§20 / 주장: Rust의 1단계 비용과 제품 검증 일정을 과소평가했다.**

    **근거:** [P:86](docs/design/proposals/packaging-install.md:86)의 1.3–1.5배는 `[추정]`이고 산정 근거가 없다. 정본 1단계에는 이미 ledger·spool·비용 선기록·graph 해석기·verify provisioning·test-first·reviewer·Landlock이 있다([D:644](docs/design/agent-flow-v2-design.md:644)). 여기에 제안은 installer 전체, uninstall, 세 host, npm·Release, 두 Linux 아키텍처를 더한다([P:420](docs/design/proposals/packaging-install.md:420)).

    “L1-min/L1-crit는 ledger 불필요”는 특정 실험을 먼저 할 수 있다는 뜻이다. Rust로 만든 제품의 설치·복구·sandbox 검증이 늦어지지 않는다는 증거는 아니다. 또한 §7 표는 packaging 증분인지 전체 최소 범위인지 불명확하다.

    **대안:** 정본 기능 계약은 유지하되 1단계를 내부 마일스톤으로 나눈다. 먼저 Linux 단일 아키텍처·Release 설치로 crash-safe ledger와 설치/복구, 실제 Landlock fixture done을 닫고, 이후 npm·추가 아키텍처·host release qualification을 붙인다. 제품 공개 완료 조건에는 전부 포함하되 동시에 착수하는 “최소 scaffold”로 취급하지 않는다. Rust 유지 여부는 이 수직 경로의 검증 결과로 재판정한다.

16. **medium / 위치: 제안 §4.6·§12, 정본 §18·원장 #15·#27·#29 / 주장: managed worktree install의 일괄 rc 2는 계약 유지가 아니다.**

    **근거:** [P:298](docs/design/proposals/packaging-install.md:298)는 모든 linked worktree에 rc 2를 반환한다. 원문은 기존 leader 설치본이 있으면 rc 0과 `"worktree install skipped"`를 요구한다([R `test_cli.py`:2895](references/v1@b421c977/tests/test_cli.py:2895)). 외부 Codex worktree guard는 rc만 달라져도 bootstrap 스크립트가 중단된다고 이유까지 적었다([R:3733](references/v1@b421c977/tests/test_cli.py:3733)).

    **대안:** leader 설치본이 있으면 rc 0·쓰기 0 skip, 없으면 rc 2·쓰기 0을 유지한다. 전부 rc 2로 바꾸려면 #15·#27·#29를 명시적 “변경”으로 처분하고 호환성 파괴 사유를 제시해야 한다.

17. **high / 위치: 제안 §3.3·§12, 정본 §18·§23 / 주장: parity의 구현 형태를 제거하면서 행동 계약까지 소스 구조 검사로 축소했다.**

    **근거:** [P:179](docs/design/proposals/packaging-install.md:179)는 #166을 “파서가 한 벌”인지 검사하는 guard로 대체한다. 그러나 원문에는 folded/literal scalar, CRLF, chomping, 들여쓰기, 설치된 description이 올바른 값인지 검사하는 계약이 있다([R:1897](references/v1@b421c977/tests/test_installer_single_source.py:1897), [R:2013](references/v1@b421c977/tests/test_installer_single_source.py:2013)). 파서 하나도 일관되게 틀릴 수 있다.

    #195도 OMP 생성 원천이 하나라는 검사만으로 실제 tool 이름 matcher·exit code 전달의 동등성을 증명하지 못한다. #103의 “기록과의 차이”와 nonce provenance 역시 구현 수와 독립적이다([원장:115](references/v1@b421c977/regression-ledger/ledger.md:115)).

    **대안:** 언어 간 비교만 제거하고 예상 결과를 고정한 black-box fixture를 유지한다. #166의 YAML 의미, #195의 실제 payload, #103의 기록 부재·삭제·추가·placement·잘못된 provenance를 각각 남긴다. #329·brew Python pin처럼 인터프리터 제거로 사라지는 계약의 “변경” 처분은 정당하다.

18. **medium / 위치: 제안 §4.7·P5·§12, 정본 §3·§5·§16 / 주장: P5는 경로 정리가 아니라 상태 namespace 변경이며, “그대로 유지”와 양립하지 않는다.**

    **근거:** [P:302](docs/design/proposals/packaging-install.md:302)는 `$XDG_STATE_HOME/agent-flow`와 `~/.local/state/agent-flow`를 새 기본값으로 삼는다. 원문 guard는 `$XDG_STATE_HOME/worktrees`와 `~/.agent-flow/worktrees`를 요구한다([R `test_worktree_layout.py`:76](references/v1@b421c977/tests/test_worktree_layout.py:76)). 정본 자체도 §3의 `~/.agent-flow/state/<repo_id>`와 §5·§16의 resolver 규약이 불일치한다([D:106](docs/design/agent-flow-v2-design.md:106), [D:176](docs/design/agent-flow-v2-design.md:176), [D:529](docs/design/agent-flow-v2-design.md:529)).

    새·옛 루트에 같은 repo의 항목이 동시에 있을 때 조회·중복·active 판정의 우선순위가 없다. `<common>/agent-flow/` 자체는 git-private 계약과 양립하지만 기존 per-worktree runtime 상태를 어떻게 조회할지는 별도 문제다.

    **대안:** P5를 명시적 변경으로 승인하고, 신규 생성 위치와 기존 상태 조회 위치를 분리한다. 복수 루트의 active 상태가 충돌하면 fail-closed하며 자동 이동하지 않는 규칙을 정한다. 정본 §3·§5·§16과 대응표를 함께 수정한다.

19. **medium / 위치: 제안 §4.7, 정본 §16·원장 #315·#330 / 주장: Rust로 통합해도 HOME/XDG 정책의 모호함은 사라지지 않는다.**

    **근거:** [P:303](docs/design/proposals/packaging-install.md:303)는 HOME env·passwd 모두 없을 때와 `HOME=""`를 같은 상태로 취급한다. passwd에 정상 home이 있는 빈 HOME도 거부할지 명확하지 않다. XDG·명시 state root의 상대 경로·빈 값 처리도 없다. 원문 HOME guard의 근거는 OMP extension의 `os.homedir()` 실패다([R `test_hook_integrity.py`:755](references/v1@b421c977/tests/test_hook_integrity.py:755)). 그 JS host 코드는 제안에도 남는다.

    **대안:** HOME 미설정/빈 값/상대 경로/정상 passwd/조회 실패, XDG 미설정/빈 값/상대 경로를 표로 결정한다. Rust root 판정과 OMP host의 실제 home 판정을 같은 fixture로 검증한다. 정상 git root를 이미 아는 복구 명령까지 HOME 문제로 막을지도 별도 결정한다.

20. **medium / 위치: 제안 §4.3·§5.6·P8, 정본 §15·§20 / 주장: schema 2와 v1 거부는 가능하지만, 현재 운영 전환 경로가 불완전하다.**

    **근거:** [P:268](docs/design/proposals/packaging-install.md:268)는 v1 설치본을 거부하고 migration을 6단계로 미룬다. [P:346](docs/design/proposals/packaging-install.md:346)는 “병행”을 프로젝트 단위 선택으로 재정의한다. 이는 코드 재사용 금지와는 별개이며, 기존 v1 프로젝트에서 v2를 평가하려면 새 clone을 쓸지 기존 설치본을 제거할지 운영 절차가 필요하다. 또한 schema 2 필드 부재를 “구버전”으로 부르는 규칙만으로는 실제 구버전과 변조를 구별할 수 없다.

    **대안:** 초기에는 새 clone·별도 프로젝트 cohort만 지원한다고 명시하고, v1 감지 시 어떤 파일도 변경하지 않는 guard를 둔다. schema별 필수 필드·지원 reader 범위·손상 처분을 정한다. “predates”는 진단 문구이며 실행 허용 근거가 아니어야 한다.

21. **high / 위치: 제안 §5.4, 정본 §7.5 / 주장: `--purge-state`의 삭제 조건이 정본보다 약하게 서술돼 있다.**

    **근거:** [P:338](docs/design/proposals/packaging-install.md:338)는 활성 run·미머지 workspace가 없으면 runtime root와 중앙 workspace를 지울 수 있다고 한다. 정본은 여기에 worker 종료, 미커밋 0, ignored 파일 소유 증명, archive digest 봉인을 요구한다([D:267](docs/design/agent-flow-v2-design.md:267)). 브랜치가 이미 merge됐어도 이후 생긴 미커밋·ignored 사용자 파일은 존재할 수 있다.

    **대안:** 단순 조건 나열을 삭제하고 정본의 **같은 cleanup 판정 함수**를 반드시 사용하도록 정한다. ledger/archive 보존 정책과 설치 제거를 분리하며, 한 workspace라도 소유·조회·보관을 증명하지 못하면 해당 상태를 보존한다.

22. **medium / 위치: 제안 §6.4·K10, 정본 §10.6·§13 / 주장: 바이너리 digest는 좋은 아티팩트 식별자지만 소스 입력 커버리지를 대신하지 못한다.**

    **근거:** [P:401](docs/design/proposals/packaging-install.md:401)는 `KIT_SOURCE_DIGEST_ROOTS=("crates","assets")`를 남기면서 실질 guard는 내장 asset 목록 비교로 바꾼다. 하지만 제안 자체가 `Cargo.toml`, `Cargo.lock`, toolchain, release 설정을 빌드 입력으로 사용한다([P:373](docs/design/proposals/packaging-install.md:373)). 이 입력은 해당 목록에 없다. `sha256(binary)`는 결과 바이트를 식별할 뿐 누락된 빌드 입력이나 소스-아티팩트 관계를 설명하지 않는다.

    **대안:** `artifact_digest`와 source/build provenance를 구분한다. `kit_source_digest` 이름을 유지한다면 의미 변경을 명시하고 소비자도 바꾼다. 소스 입력·내장 asset·설치 receipt는 각각 다른 목록과 guard로 검증한다.

현재 가장 설득력 있는 선택은 **Rust를 조건부 유지하면서 신뢰·복구·설치 트랜잭션을 먼저 닫는 것**입니다. Python 코어+Rust 경계 모듈은 일정 대안으로 비교할 가치가 있지만, 추가 API·배포·인터프리터 관리 비용을 실제로 비교해야 합니다. 사용자 전제의 원칙 7은 어느 선택에도 언어 제약을 추가하지 않습니다.

요청한 결정 항목별 판정은 다음과 같습니다.

| 결정 | 판정 | 조건·사유 |
|---|---|---|
| K1 Rust 단일 바이너리·pytest | 수정 후 채택 | Rust 조건부 유지. 기동 지배항·하이브리드 필연 중복 주장은 철회 |
| K2 Release + npm | 수정 후 채택 | 외부 신뢰 pin, script 없는 패키지, Node 없는 설치 경로 필요 |
| K3 프로젝트별 바이너리 사본 | 채택 | 전역 갱신이 활성 프로젝트를 바꾸지 않는 방향은 타당 |
| K4 launcher=바이너리 | 수정 후 채택 | 자기 검증 보장 삭제·외부 검증/OS 보호·inode 결속 필요 |
| K5 kit.json schema 2 | 수정 후 채택 | 필수 필드·손상·버전 호환·실행 자산 충돌 처분 명시 |
| K6 설치·상태 레이아웃 | 수정 후 채택 | P5 migration·OMP 실행 자산·기존 runtime 조회 규칙 필요 |
| K7 install 알고리즘 | 수정 후 채택 | 트랜잭션 journal·durable active 판정·lease 수명 보완 |
| K8 업그레이드·제거·relay | 수정 후 채택 | 설치본 소실 복구, 검증 전 exec, lock 삭제, purge 수정 |
| K9 실행 파일 4등급 변경 | 수정 후 채택 | Python 예외 제거는 타당. OMP 등 추출 실행 코드는 별도 분류 |
| K10 소스 저장소 레이아웃 | 수정 후 채택 | 빌드 입력·artifact digest 구분, 단계별 범위 명확화 |
| P0 구현 언어 Rust | 수정 후 채택 | 동일 작업 측정·수직 구현 검증을 조건으로 결정 |
| P1 npm 이름·버전 | 수정 후 채택 | namespace 소유·플랫폼 패키지 정확 버전·부분 publish 정책 확정 |
| P2 전역 `af` 없음 | 채택 | 기존 좁은 이름·면제 계약에 부합 |
| P3 sidecar 자기 digest | 기각 | 자기 검증을 신뢰 증명으로 사용 불가 |
| P4 macOS 2단계 | 채택 | Linux 우선 환경과 부합 |
| P5 새 사용자 상태 루트 | 수정 후 채택 | 계약 변경으로 처분하고 복수 루트 조회·충돌 규칙 확정 |
| P6 기계 로컬 host 등록 | 수정 후 채택 | 공백·따옴표·셸 특수문자 경로의 정확한 quoting guard 필요 |
| P7 checksum 우선·attestation 후순위 | 수정 후 채택 | 외부에서 pin한 checksum 경로만 허용. 자체 동봉 checksum은 부족 |
| P8 v1 거부·migration 6단계 | 수정 후 채택 | 새 clone cohort·쓰기 0 거부·전환 지원 범위 명시 |
| P9 start·continue digest 검사 | 수정 후 채택 | 실행 전 검증과 구분. status·hook·alias·경쟁 조건 포함 |
| P10 Homebrew 6단계 | 채택 | 바이너리 formula 전환 사유 타당 |
| P11 Claude plugin 보류 | 채택 | #228 유지 |
| P12 비git install 허용 | 채택 | start 거부·별도 lease·HOME 경계 유지 조건 |
| P13 cargo vet 2단계 | 채택 | 자기 검증·발행자 검증의 대체 수단으로 취급하지 않음 |
| P14 saphyr | 수정 후 채택 | #300 거부 규칙뿐 아니라 #166 scalar·CRLF 행동 fixture 통과 필요 |

## 프롬프트

```text
너는 적대적 리뷰어다. 저장소 /home/user/agentFlow 에서 파일을 읽기만 하고 아무것도 수정하지 마라. (측정이 필요하면 scratchpad 밖에 쓰지 말고 /tmp 아래 임시 디렉터리에서만.)

대상: docs/design/proposals/packaging-install.md (r0 — 구현 언어 Rust 단일 바이너리, 배포 채널 GitHub Release + npm wrapper, 대상 프로젝트 설치 레이아웃, kit 소스 저장소 레이아웃, 1단계 최소 범위).
근거: docs/design/agent-flow-v2-design.md(정본 v2.4), docs/design/proposals/stage1-gaps-recommendation.md(r2), docs/design/proposals/composition-graph.md(r1), docs/regression-ledger/v2-mapping.md(installer·hooks-host 행), /home/user/agentFlow/AGENTS.md, references/v1@b421c977/(원장·guard·hooks; 읽기 전용, 실행·import 금지).
사용자 전제: 프로덕트 수준. v1 코드 재사용 없이 새로 만든다. 원칙 7("arm과 제품은 같은 코드")은 harness가 같은 빌드를 구동한다는 뜻(언어 요구 아님).

공격할 것:
1. 언어 결정(Rust)의 근거가 사실인가: 기동 지연 측정 방법의 타당성(직접 재현 가능하면 재현), 비교 기각 사유(TS·Bun·Python 코어+Rust hot-path)의 정확성, 1단계 일정·범위 위험(Rust로 ledger·해석기·CLI·설치기·Landlock·리뷰어 launcher를 1단계에)의 과소평가 여부. 더 나은 대안이 있으면 구체적으로.
2. 배포·설치 모델의 보안: npm wrapper·postinstall·optionalDependencies 공급망, 바이너리 자기 digest 검증의 순환성(자기가 자기를 검증), launcher=바이너리 위조·PATH 하이재킹·hardlink, 설치본 밖 호출의 exec relay 경로, HOME/XDG 판정, managed worktree 안 install skip(#15·#27·#29).
3. 원장 계약(installer 35·hooks-host·#100·#103·#164·#166·#216·#226·#368 등)과 정본 INV·§13 실행 파일 4등급·§15 install 차단과의 충돌. parity 계약 "변경" 처분이 정당한가.
4. 상태 루트·runtime root 위치(P5) 정본 불일치, kit.json schema 2·v1 거부(P8)의 운영 영향.
5. 1단계 최소 범위가 현실적인가, 빠진 결정.

출력(한국어, 마크다운): 항목마다 `severity(critical|high|medium|low) / 위치(제안 §·정본 §) / 주장 / 근거(파일:줄·실측) / 대안`. 추정은 `[추정]`. 마지막에 결정 항목(K1–K10, P0–P14)별 판정 표(채택/수정 후 채택/기각). 근거 없는 일반론 금지.
```
