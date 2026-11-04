# agentFlow v2 사용자 중단 기록 — 2026-11-05 KST

사용자는 보안 제약을 유지하면서 **추가 개발을 중단하고, 현재 작업을 커밋·보존하고, 단일 이슈에 작업 내역과 두 문제를 기록한 뒤 멈추라**고 지시했다. 이 기록 이후 새 명시적 요청 전에는 구현·테스트·모델 검토·배포를 자동 재개하지 않는다.

대상은 `chonamdoo/agentFlow` Rust v2, 추적 정본은 https://github.com/chonamdoo/agentFlow/issues/12 하나다. v1 `agent-flow`는 개발 대상이 아니다.

## 메인과 보존 범위

- 검증된 실행 코드 기준: local main `62d3f0c2cc4253971ad14637da62b584a40222ec`.
- 원격 main 기록: `76653a015ca33abbc706f0d6d2e417d46ed17531`. 이번 정리에서 코드 push·PR·배포를 하지 않는다.
- 미수용 N1 후보: `4834974723ca4e5005a903f16ba7e9100a085852`. 최신 Opus 검토에서 남은 지적이 있어 실행 코드로 main에 합치지 않는다. 이는 사용자의 앞선 보안 제약을 유지하기 위한 처분이다.
- 대신 **공통 조상 `299dcbd` → N1 `4834974` 차이를 비활성 패치** [N1_UNMERGED_4834974.patch](N1_UNMERGED_4834974.patch)로 이 기록과 함께 main에 커밋·병합한다. 원래 N1 브랜치·중간 커밋·고장 변형 브랜치도 보존한다. 패치 저장은 기능 활성화나 보안 수용을 뜻하지 않는다. 현재 main에만 있는 검증된 T13 변경을 되돌리는 tree 전환 패치가 아니며, 재개할 때는 별도 worktree에서 Git merge로 두 계보를 결합해야 한다.
- [CHECKPOINTS.json](CHECKPOINTS.json)에 패치 SHA-256, 증거 파일 해시, 범위와 중단 상태를 기록했다. [LOCAL_REFS.txt](LOCAL_REFS.txt)는 보존 시점 로컬 ref 목록이다. 고장 변형은 의도적으로 잘못 만든 시험 자료이며 실행 코드에 합치지 않는다.
- 원본 `/workspace/agentFlow`의 `2acf052623a0bf4988af75b94a6ea9d268c0a7a7`과 기존 수정 6개 파일은 그대로 보존했다. Stage C 동결 `4cb0eb9985d099eadcead62c6ab3f11fea13560c`도 변경하지 않았다.

## 지금까지 완료되어 main에 들어간 작업

아래 수치는 기존 실행 기록이다. 중단 요청 후 새 테스트나 모델 검토를 실행하지 않았다.

| 작업 | 구현·병합 기준 | 기존 검증과 한계 |
|---|---|---|
| v2 이슈·에픽 통합 | 기존 #12 정본 유지 | 원문 28개·댓글 53개, 당시 명시 요청에 따른 실제 Fable 5.1/Astra 독립 3그룹씩 검토. 요구 419개 보존, 대응 검사 고장 변형 9개 거부. 다른 이슈 닫힘은 추적 통합이며 기능 완료가 아님 |
| 설치 ignore 예외 | `4901bae` → `5bec86b` | `!` 예외 오탐 수정, 실제 ignore 경고 유지. Python 3.11/3.12/3.13 각각 91 통과, Rust 355·receipt/approval/hook 51 통과. Mac 전체 CI 수치는 아님 |
| 기존 브랜치 기능 통합 | `727522e` | reviewer inject/전달 등급, index/directory pin, npm/Gradle, Darwin 타입 수정. 중간 symlink·이중 capture 수정. Linux 영향 305개 중 304 distinct 통과·선택 real JDK/Gradle 1 미실행. Rust 359 통과 |
| Read와 render | `727522e` 및 후속 main | 실제 반환 범위·digest가 충분할 때만 `skill.read full`; 부재는 unknown/partial. 무토큰 render는 stdout 비움·rc0 유지, stderr 일반 안내. Read/전달 관측을 완료·준수 증거로 승격하지 않음 |
| 비용 조회 | `8aa97bf` | `af cost --run/--since`, 그룹 집계·중복 방지·known subtotal/null 총액. 영향 81개와 CLI unit 59 통과. 장부 밖 비용·구독 실제 청구·장기 TCO를 포함했다고 주장하지 않음 |
| reviewer 예산 admission | `e03a26b` → `1017e8e` | opt-in 예약을 spawn 전에 기록, unknown은 예약 전액 차감, 실패·중단 비용 보존. 실제 Linux 42 통과. host/worker 전체 예산·물리 청구 hard cap·cross-run 집계는 아님 |
| private task Git·할당 journal 기반 | `feccd68` → `920c1c2` | 객체/ref/index 독립, bounded candidate closure, 원자 import, expected-int CAS, symbolic-ref leader 쓰기 방지, Unknown, intent/prepared/manifest 복구. 최종 native 34 entries(32 substantive)·누적 고장 변형 14개. library 기반이며 관리형 worker 완료가 아님 |
| B1 SPEC 변경 확인 | `99dce7d` → `70ae594` | reviewer request-changes 후 confirm하면 같은 run에서 rev+1·완료, confirm 없으면 완료 금지. B1/B4 실제 Linux 합계 3 pytest/6 시나리오 통과, 독립 ledger/receipt 검사와 음성 대조 3개 |
| B4 고정 SHA 검증 | `99dce7d` → `70ae594` | 검증 중 live tracked/untracked 변경 4대조. 유효한 live-read 고장 변형은 정상 대조 2개를 통과한 뒤 잘못된 차단으로 검출. 첫 부적합 변형은 제외 |
| T9 스킬 미리보기 | `1f151fc` → `de15474` | attach/check inline/index·W-HOOK, SPEC/가변 suffix 제외 하한을 JSON으로 표시. Plan 시작 경고 일치. Opus 지적 3개 수정, 실제 RED2→GREEN3·detach 변형 검출, blackbox 63·unit 59 통과 |
| Mac CI probe 호출 준비 | `8050a50` → `299dcbd` | 설치 없는 개발 폴더에서 probe가 거부되는 실제 Linux 경로 재현. 임시 Git/독립 HOME에 실제 설치한 뒤 probe하는 공통 helper. 63 검사와 설치 제거 변형 검출. Seatbelt 기대값 유지, Mac 실행은 미실행 |
| T13 proxy 전달·복구 | `c215990` → `62d3f0c` | credential-free 설정만 전달, non-UTF-8 정적 거부, 의미 바이트와 최종 진단 분리, proxy 변경 시 base-only prefetch 재시도, JVM HTTP CONNECT·IPv6·옵션 길이 제한. 실제 Linux 97 통과·선택 JDK 1 미실행, 실행 고장 변형 3개 각각 의도한 실패, pure 변형 11개. 실제 다운로드/JDK 8 runtime은 미검증 |

통합 main `62d3f0c`는 별도 새 빌드에서 fmt, workspace Rust test, Linux musl/Darwin clippy, x64 static release를 통과한 기록이 있다. 같은 통합 바이너리 `93abebe784a10de2b57026cf061d1dabfc6f6bf870174edd10b06667b4df3e5c`의 실제 Linux 영향 **104개 중 103 통과·선택 real JDK 1 미실행, 실패/오류 0**이다. 전체 pytest matrix나 전체 CI를 완료했다는 뜻은 아니다.

구현자가 실행하고 stdlib observer로 확인한 후속 결과는 독립 모델/부모의 재실행으로 표현하지 않는다. 통합 실행 observer는 72 ledger/1,998 records/93 receipts를 확인했고, receipt 없는 오래된 수동 fixture records 83개를 별도 표시했다. T13 후보 observer도 67 chains/1,824 records/88 receipts와 별도 수동 fixture 누락을 구분했다.

의존성 검사는 `de15474`의 Cargo 파일 해시와 advisory DB `965bf9ad083b58e6340d65829d85217b18be9290` 기준 통과했다(캐시 위치만 변경). ARM64는 `de15474`에서 static build와 QEMU-user `--version`을 통과했다. 추가 설치 실험은 host binfmt 부재로 self-exec ENOEXEC였으며 ARM 설치/실기기 통과로 세지 않는다. Mac은 사용자 마지막 시험으로 남았다.

## N1 시도별 보존된 중간 결과 — 실행 main에는 미병합

| 기준 | 수행한 내용 | 남아 있는 제한 |
|---|---|---|
| `8f811b3` / `81132ce` | exec 전 owner 승인 handshake, EOF/거부/부모 SIGKILL 대조, fd 0/1/2 닫힘 오류 수정. native 37 unit +5 admission process 통과 | library primitive, 실제 CLI 연결 전 |
| `4dbd4e2` | 외부 launch-once journal과 admitted 실행 연결, fsync→원자 link→journal fsync→exec→첫 쓰기 syscall 순서 기록 | 프로세스 시험이며 전원 상실 증거 아님 |
| `1ea9f95` | kernel boot UUID, foreign/미관측 epoch를 오류로 유지, launch schema2. epoch/반복 launch/manifest 고장 변형 4개 검출 | 다른 PID namespace·재부팅·Mac 실제 동작 미검증 |
| `21f7193` | 외부 등록에 따른 origin/설치본/직접 install 사칭 방지. native relay 10+install-first 2, 관련 설치 4, source CI/dev 60 통과 | native debug에서 release/static 형태 검사 3개는 부적합해 제외했으며 통과로 세지 않음 |
| `da5bdda` | 독립 worker data·HOME·scratch와 controller 보호 분리, env 상속/공유 shm 제거. 실제 ABI4 library guard 1 통과, 보호 검사 제거 변형 1 실패와 실제 금지 위치 쓰기 확인 | 같은 구현자 실행. 전체 worker CLI/stop 또는 signal 격리 증거가 아님 |
| `84630d3` | private Git 변경과 무관한 owner 진단, strict 새 launch/collection 검사는 유지 | 첫 Opus 검토에서 F1–F10 지적; 당시 미수용 |
| `f6a5850` / `4834974` | 등록 anchor, layout, lock-free owner 관찰, 필수 보호 경로·공개 API 조건·진단 원인 보완과 회귀 대조 | 최신 Opus 조건부 검토의 R1/R2 등 미해결. 실제 최신 OS/signal 시험 미완료 |

[consolidation-history/FILES.json](consolidation-history/FILES.json)에 원문 28개/댓글 53개·419 요구 대응표·당시 독립 리뷰와 과거 검사 결과를 해시와 함께 보존했다. 이는 중단 후 새 리뷰나 새 검사 실행을 뜻하지 않는다.

## 문제 1 — worker의 Git 변경이 실행 소유자 진단을 가리는 문제

### 재현과 영향

초기 N1 journal의 `launch_owner`가 외부에 저장된 실행 소유자 정보를 읽기 전에 `launch_prepared → manifest → check_allocation`으로 worker의 사적 `.git/objects`를 다시 열었다. 실제 admitted child가 살아 있는 상태에서 자기 `.git`을 이동·재생성하자 PID/start/boot liveness 대조는 살아 있음을 확인했는데 owner 조회는 실패했다. 원래 외부 launch receipt는 남아 있었다.

재현 기준 `3bc59b1`, 원시 로그 `managed-owner-private-git-red.log`. 이것은 소유자 진단의 실제 실패다. 아직 전체 managed cancel/stop CLI가 없으므로 실제 제품의 취소 명령 실패까지 검증했다고 말하지 않는다. 향후 종료·재할당에 연결하면 소유자를 놓치거나 Unknown을 잘못 해석할 위험이 있어 연결을 보류했다.

### 수행한 수정과 남은 상태

`84630d3`에서 owner 조회를 worker 가변 Git/root와 분리해, 제어기 소유 외부 journal·등록·controller anchor를 통해 읽도록 바꿨다. 새 launch·manifest·collection용 엄격한 task Git identity 검사는 유지했다. live Git 교체, root 교체 시 진단, 외부 기록 손상·controller anchor 거부 검사와 반대 변형 기록을 남겼다.

그 후 PID+start-time만으로 재부팅을 구분하지 못하는 문제를 피하도록 kernel boot UUID를 기록하고 foreign/unavailable epoch를 Unknown/error로 처리했다. 별도 관찰 경로에는 create/flock/fsync를 하지 않도록 보완했다. **실제 stop·복구 신호·재할당·collection/adoption·다른 PID namespace·재부팅·전원 상실·Mac runtime은 완료하지 않았다.**

### 회귀 판단

이 문제는 **새 N1 후보 안의 진단 의존성 결함**이다. 해당 N1 API/호출 경로가 없는 현재 실행 main `62d3f0c`, remote main, 동결 Stage C의 기존 취소 회귀로 재인용하면 안 된다. 수정 후보를 전체 관리형 지원 완료로 간주하지도 않는다.

## 문제 2 — 손상·교체된 등록의 일반 폴더 오판과 정상 폴더 차단

### 왜 보안 경계인가

새 managed task는 정상 Git commit과 tracked SPEC 수정을 위해 자기 checkout과 private Git을 쓸 수 있어야 한다. Landlock의 디렉터리 allow-list 아래에서 중첩 이름만 따로 deny한다고 주장할 수 없다. 따라서 worker가 만든 `.git/agent-flow/kit`를 이후 제어기가 신뢰하면 안 된다.

두 임시 일반 저장소에서 실제 origin `af status`가 worker가 조작 가능한 kit record/hash와 `touch` 바이너리를 신뢰해 marker를 만든 기계적 대조가 있다. 이것은 새 profile 설계의 신뢰 가정을 검증한 자료이며, 등록된 managed task에 대한 현재 서비스 침해를 검증한 것은 아니다. 원래 #314의 **설치본 사칭 방지 효과**를 새 layout에서도 보존해야 했다.

### 초기 후보에서 발견·수정한 회귀

`84630d3`의 외부 sibling 등록 검색은 다음 두 방향으로 잘못될 수 있었다.

- **F1, high:** 이름이 `.af-managed-task`라는 이유만으로 빈 폴더·파일·쓰레기·관계없는 상위 폴더를 등록으로 취급해 정상 폴더를 막거나 hook 판단을 비웠다. 기존 일반 저장소 동작을 깨뜨릴 수 있는 새 후보의 회귀였다.
- **F2, medium:** parent/journal identity의 부분 교체 또는 같은 경로의 재생성을 일반 폴더로 넘겨, task 내부에서 origin relay가 심어진 kit로 진행할 가능성이 있었다.
- **F3:** 등록 검색이 인식하지 못하는 layout에서도 launch가 GO를 줄 수 있었다.

`1248d3b`/`f6a5850`에서 identity anchor 판별, anchored mismatch 거부, canonical `checkout/`와 sibling `.af-managed-task/` 검사, launch 직전 재검사, 원자 게시 중 남은 자기 stage 처리 등을 보완했다. 실제 7 RED 이후 등록 21 GREEN, admitted child의 실제 CLI 거부, 잘못된 layout·stage 변형 기록을 남겼다. 일반/복사 기록 대조도 분리했다.

### 최신 검토에서 아직 열린 사항

Opus 5.5의 source `4834974` 재검토는 **조건부이며 CLI 연결 전 요건이 남았다**. 리뷰는 소스 읽기이고 시험 실행이 아니다.

1. **R1, medium:** 등록의 parent/journal을 열거나 identity 기록을 읽는 과정에서 EACCES·EMFILE·ENOMEM·EIO 같은 ‘부재가 아닌 오류’를 일반 폴더 부재처럼 넘길 수 있다. 실패 시 일반 폴더로 전환하는 경로가 아직 남았다. 중단 시 새 RED/GREEN은 실행하지 않았다.
2. **R2, medium:** signal 시험의 sentinel이 감독 프로세스 자신의 자식이라 supervisor가 정리하는 구조였다. 안전성 측정 도구의 결함이며, 해당 결과로 signal 격리를 입증할 수 없다. 수정·실제 실행 전이다.
3. **R3, low:** callback 전 거부에서 실제 원인 대신 ECANCELED가 보고되는 경로.
4. **R4, low:** 경로만 맞춘 self-asserted record를 거부 anchor로 취급해 정상 하위 폴더를 막을 수 있는 처분이 정본에 확정되지 않았다.
5. **R5, low:** 회귀 원장에 새 characterization guard 일부가 빠졌다.

외부 root가 container 밖으로 이동하거나 journal/모든 anchor가 사라지면 로컬 sibling 검색만으로는 일반 저장소와 구분할 수 없는 잔여 한계도 있다. worker의 chmod/utimes/setxattr가 외부 anchor에 미치는 영향(U1)은 리뷰의 OS 지식 가정으로, 실제 재현 전이다. 이를 이미 막았거나 실제 악용됐다고 기록하지 않는다.

### 회귀 판단과 병합 처분

정상 폴더를 막는 F1은 **기존 동작과 비교하면 새 N1 후보의 회귀가 맞다**. 일부 교체/오류를 부재로 해석하는 F2/R1은 새 등록 판정기의 결함이다. 그러나 이 코드는 실행 main에 병합하지 않았다. 현재 main/배포 제품이 해당 등록 판정 때문에 회귀했다고 단정할 근거는 없다.

보안 수용 전 후보를 활성화하지 않는다. 전체 차이와 중간 커밋은 이 폴더의 비활성 패치·로컬 refs로 보존하고, 원래 실행 코드는 `62d3f0c` 상태를 유지한다. 사용자가 재개를 요청하기 전 R1/R2를 비롯한 추가 수정·실험·모델 호출도 하지 않는다.

## 보존·검증 공백

- 원시 자료: `/tmp/agentFlow-v2-audit/`의 reviews/evidence/experiments. 중요한 요약과 실제 Opus 보고서/metadata를 이 폴더 `evidence/`에 복사했다. 로컬 경로와 SHA는 원격 게시를 뜻하지 않는다.
- **누락을 숨기지 않음:** host pytest의 기본 keep3 정리로 초기 RED의 pytest94 fixture가 나중 pytest97에서 제거됐다. 원래 RED log·JUnit·고정 source/binary는 남았고, 시도한 archive는 부분 자료다. 새로운 retained RED 재실행은 중단 시 완료 전이므로 원본 fixture가 완전 보존됐다고 주장하지 않는다.
- 초기 guest ENOSPC, 잘못된 메모리 크기의 initramfs 실패, native backend 부재, stale 공유 Cargo artifact, fixture/Python 선택 실수는 제품 회귀나 통과로 세지 않았다. 각 기록을 보존했다.
- 모델 규칙: 구현 GPT-6.1 Sol, 기본 검토 Opus 5.5. 과거 Fable/Astra는 당시 명시 요청에 따른 이력이고, 새 호출은 하지 않는다. CLI 정가 추정은 구독 청구가 아니다.
- 중단 당시 새 managed CLI/ledger 연결·실제 취소/완전 종료·handoff/collect 통합·DAG/병렬·다중 CLI·registry/full-feature·앱 비교·전체 CI/패키징·Mac 수용은 완료하지 않았다. 기록·문서·library 검증 완료를 전체 개발 완료로 표시하지 않는다.

**상태: 사용자 요청으로 중단. 추가 개발·검토·시험·자동 재개·원격 코드 발행·배포 없음.**

## Claude 인계

[CLAUDE_HANDOFF.md](CLAUDE_HANDOFF.md)에 읽을 순서·분기/병합 방법·재현 자료·환경 제약을 정리했다. [START_PROMPT_KO.txt](START_PROMPT_KO.txt)는 사용자가 새 Claude 세션에서 재개를 지시할 때 붙여 넣을 요청문이다. 준비가 자동 재개나 Claude 실행을 뜻하지 않는다. 인증 정보는 인계하지 않는다.
