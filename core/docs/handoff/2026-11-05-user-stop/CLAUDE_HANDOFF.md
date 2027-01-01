> 원격 전달을 사용할 때는 같은 폴더의 `REMOTE_HANDOFF.md`를 먼저 읽는다. 현재 검증된 기준과 후보가 서로 다른 원격 브랜치로 제공된다. 이 문서의 과거 로컬 전용 기록은 당시 상태다.

# Claude 재개용 인계

준비 시점: 2026-11-05 KST. **지금은 중단 상태이며 이 문서는 실행 지시가 아니다.** 사용자가 새 세션에서 재개를 명시한 후에만 아래 절차를 적용한다. 현재 세션에서는 추가 개발·테스트·Claude 실행을 하지 않았다.

## 1. 처음 읽을 자료

1. 루트 `CLAUDE.md`, `AGENTS.md` — 사용자 중단/모델/원격 발행/보안 제약.
2. 이 폴더 `README.md` — 전체 완료 내역, 두 문제, 회귀 판단, 보존 공백.
3. `CHECKPOINTS.json`, `LOCAL_REFS.txt` — stable/candidate/patch 계보. 원격 GitHub에 아직 없는 로컬 SHA다.
4. `evidence/reviews/opus55-managed-prerequisites-recheck.json` — source4834974의 최신 **조건부** 검토. `conditional_acceptance.required_before_connection`과 R1–R5/U1–U5를 우선 읽는다.
5. `evidence/reviews/opus55-managed-n1-primitives.json` — source84630d3의 첫 F1–F10 지적. 이미 정정된 finding을 현재 main 결함으로 되풀이하지 않는다.
6. `docs/design/agent-flow-v2-design.md` §4.3, §7.1a, §7.2, §13, §14.1, §16.2/16.3 및 `docs/regression-ledger/v2-mapping.*`의 #314. N1 후보에서는 명시한 변화가 있으며 main 문서와 구분한다.
7. `consolidation-history/requirement-mapping.json` — 원문 28개/댓글53개/419요구. 기존 이슈/에픽을 다시 만들지 않는다. 추적은 v2 #12 하나다.

## 2. 저장소·분기 — T13을 잃지 말 것

현재 로컬 저장소는 `/tmp/agentFlow-v2-local`, 원본 더러운 checkout은 `/workspace/agentFlow`다. 원본 6개 수정 파일을 reset/clean 하지 않는다. 이 환경의 `/workspace`는 공간이 없어서 `/tmp`로 개발 사본을 옮겼다.

| 용도 | 기준 |
|---|---|
| 검증된 실행 코드 | main의 `62d3f0c2cc4253971ad14637da62b584a40222ec` |
| 중단 기록 main | 인계 bundle의 `main` HEAD. 실행 코드는 위와 같고 문서/비활성 패치만 추가 |
| N1 후보 | `4834974723ca4e5005a903f16ba7e9100a085852`, `fix/3-managed-launch-prerequisites` |
| N1/현재 main 공통 조상 | `299dcbd68ed52b75778ebc0f13c10898cf9a9901` |
| 동결 Stage C | `4cb0eb9985d099eadcead62c6ab3f11fea13560c`, 수정 금지 |
| 원격 main 기록 | `76653a015ca33abbc706f0d6d2e417d46ed17531`, 최신 로컬 작업을 포함하지 않음 |

N1 후보는 통합 T13보다 먼저 갈라졌다. **N1 후보 tree로 main을 강제 교체하면 검증한 T13을 잃는다.** 이 폴더 패치는 공통 조상→N1 차이만 담았다. 보통은 패치 적용보다, 새 사용자 재개 지시 후 별도 worktree에서 현재 main에 N1 commit을 Git merge하는 방식이 계보를 보존한다.

재개 승인 후의 예시이며, 지금 실행하지 않는다:

```sh
git status --short
git worktree add -b fix/n1-security-resume ../agentFlow-n1-security main
cd ../agentFlow-n1-security
git merge --no-ff --no-commit 4834974723ca4e5005a903f16ba7e9100a085852
```

이 merge는 별도 작업 브랜치에 후보를 가져오는 단계이며 보안 수용/메인 병합이 아니다. 충돌은 실제 두 계보와 정본을 읽어 해결하고, 기존 T13·B1/B4·T9를 삭제하거나 검사 조건을 느슨하게 만들어 통과시키지 않는다. 미수용 코드를 main/설치본에 배포하지 않는다. 의도적으로 잘못 만든 `test/*mutant*` 브랜치는 재현 비교용이지 병합 대상이 아니다.

## 3. 재개할 첫 경계

전체 제품 기능을 넓히기 전에 아래 경계부터 해결한다.

- **R1:** `managed_cwd`의 Dir::open/read 오류를 부재와 구분한다. EACCES/EMFILE/ENOMEM/EIO 등을 일반 폴더로 넘기지 않는 실제 실패→수정 대조가 필요하다. 정상 폴더·외국/복사/빈 `.af-managed-task` 대조도 계속 통과해야 한다. 이름만 보고 광역 차단하는 F1로 되돌리면 안 된다.
- **R2:** signal sentinel을 supervisor 자신의 자식으로 만든 시험 구조를 먼저 고친다. 현 시험은 실제 signal 격리 증거가 아니다. 수정한 뒤 실제 backend에서 결과/errno/효과를 남긴다.
- **U1:** Landlock의 chmod/utimes/setxattr에 대한 리뷰어 기억은 가정이다. 실제 backend에서 제어한 임시 fixture로만 측정하고, 외부 anchor/기록의 mode와 CLI 판정을 남긴다. 실제 사용자 저장소나 인증 경로를 대상으로 실험하지 않는다. 원래 mode를 복원하고 Unknown을 보존한다.
- **소유자 관측:** worker가 private Git/root를 바꿔도 외부 owner 진단이 남아야 한다. 외부 기록·controller anchor가 손상되면 새 launch/adoption/collection 권한으로 변환하지 않는다. 새로운 immutable owner 관찰 경로를 이전 strict task Git 검사와 다시 합치지 않는다.
- **R3/R4/R5:** 진단 원인, path-only self-asserted anchor의 정상 폴더 차단 처분, 원장 guard 누락을 문서와 실제 검사로 정리한다. 정본 결정이 필요한 사항을 이미 확정한 것으로 처리하지 않는다.

실제 cancel/stop/재할당·collection/adoption·CLI/ledger 연결은 이 선행 조건들이 충족된 뒤의 별도 미완료 작업이다. PID/start/boot만으로 다른 PID namespace나 미확인 후손의 완전 종료를 추정하지 않는다. SIGKILL을 재부팅/전원 상실 시험으로 표현하지 않는다. 단일 host 제품에 새 HA/SSO/Temporal/daemon 요구를 추가하지 않는다.

## 4. 기존 실행과 미검증을 구분

- stable62d3: fmt/workspace Rust/Linux+Darwin clippy/static release 기존 기록 통과. 실제 Linux 영향104개 중103통과·선택 realJDK1미실행. 전체 CI는 미완료.
- T13c215: 실제 Linux97통과·선택1미실행, 실행 고장 변형3개 각각 의도한 실패, pure 변형11개. 실제 인터넷 다운로드/JDK8 runtime 미검증.
- N1 da5: 실제 Linux ABI4 library1통과·검사 제거 변형1실패와 금지 위치 쓰기 관측. 전체 managedCLI/stop·최신483의 OS/signal·Mac 통과를 뜻하지 않는다.
- 483의 native/clippy와 source 리뷰는 실제 최신 backend 시험과 다르다. Opus는 Read/Glob/Grep 검토이며 시험을 실행하지 않았다.
- 구현자가 회수·검사한 후속 원시는 독립 부모/모델의 재실행으로 부르지 않는다.
- 원래 pytest94 RED fixture는 keep3 정리로 제거됐다. 로그/JUnit/고정 binary/source 및 부분 archive는 남았다. 새로 재실행하더라도 원본 회복이라고 하지 않는다.

## 5. 환경과 재현 시 주의

기존 작업 경로(같은 환경에서만 유효):

- 감사: `/tmp/agentFlow-v2-audit` — reviews/evidence/experiments, 정확 argv/source/binary/hash/사건 순서.
- Linux actual backend 도구: `/workspace/tools/af-linux-guest` 및 `/tmp/af-linux-guest-current`.
- 기존 guest: Linux6.8.0-147, Landlock ABI4, QEMU8.2.2, noNIC. focused 4GiB, 큰 영향 suite6GiB. 3GiB는 initramfs를 다 풀지 못했고4GiB 대형 suite는 fixture ENOSPC였다. 그런 실행은 통과/제품 회귀로 세지 않았다.
- host native: Landlock ENOSYS. native 정상 경로가 unavailable이면 그걸 GREEN으로 세지 않는다.
- 실제 musl binary/harness는 `/tmp/af-v2-...`에 보존돼 있다. 전달 archive에는 기존 원시·명령/해시/fixture archive를 넣고 OS image/toolchain/계정 상태는 포함하지 않는다. 다른 환경에서는 같은 도구 경로나 실제 backend가 있다고 가정하지 않는다.

**공유 Cargo target 재사용으로 stale binary가 나온 전력**이 있다. 서로 다른 worktree에는 별도 target을 사용하고, copied binary hash와 실제 변경 동작을 모두 확인한다. Rust1.97.0은 저장소 `rust-toolchain.toml`을 따른다. build jobs2/incremental0을 사용한 기록이 있다.

**pytest 기본 keep3가 원시 fixture를 삭제했다.** 재개 후 모든 실행에는 명시적이고 고유한 `--basetemp`를 쓰며 해당 경로를 pytest가 덮어쓰지 않게 한다. raw 보존 전에 정리하지 않는다. artifact 모양 검사는 native GNU debug가 아닌 실제 static release로 해야 한다.

권장 검증 명령의 범주(재개 후 필요한 것만): `cargo fmt --all --check`, 관련 crate tests, 명시 Linux/Darwin clippy, source별 fresh static build, 실제 backend의 대상 pytest/ignored Rust OS case. 저장소 `tools/local-ci.sh`는 전체 CI 경로지만 현재 환경 한계를 먼저 확인하고 skip/ENOSYS/환경 실패를 통과로 포장하지 않는다. 최신 signal case는 R2 수정 전 실행 증거로 쓰지 않는다.

## 6. 전달 파일

같은 폴더의 `TRANSFER.md`와 사용자가 받은 외부 전달 패키지 `PACKAGE.json`을 따른다. Git bundle은 main과 미수용/고장 변형을 포함한 로컬 refs를 보존한다. evidence archive는 기존 기록을 보존하며 새로운 실행 결과가 아니다.

로그인 cookie/token/API key·Claude 설정 폴더·결제 설정은 전달하지 않는다. 다른 환경에서 인증이 필요하면 사용자가 정상 CLI 로그인으로 처리한다. 과거 일회용 인증 코드를 재사용하거나 문서에 적지 않는다. 과거 실제 모델은 기록 그대로 보존하고 새 Fable/Astra를 자동 호출하지 않는다.
