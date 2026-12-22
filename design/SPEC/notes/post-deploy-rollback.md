# 배포 뒤 문제 감지와 되돌리기 설계안

- **상태**: 초안. 소유자 결정(§6) 전이며 `CONTRACTS.md`는 바꾸지 않았다.
- **날짜**: 2026-12-22
- **기준 커밋**: `ed60514`
- **방법**: 소스 읽기와 임시 저장소의 git 실측(§3.4). 서버와 시험은 실행하지 않았다.
- 표시 없는 사실은 파일을 열어 확인한 것이다. `[제안]`은 이 문서가 새로 정하는 것, `[미확인]`은 확인하지 못한 것이다.

## 1. 결론

대상이 둘이고 되돌리는 방법이 서로 다르다.

| | 가. 고객 프로젝트 | 나. Desk 자체 |
|---|---|---|
| 되돌리는 것 | 기본 브랜치의 병합 커밋 | 서버 실행 파일의 판 |
| 문제 감지 | 병합 커밋의 CI, 배포 결과, 상태 확인 주소 | 교체 직후 `/readyz`와 판 번호 |
| 자동으로 하는 것 | 공장 정지, 알림, 되돌리기 PR 준비 | **이전 판으로 복귀까지** |
| 사람이 하는 것 | 되돌리기 PR 병합 | 배포 시작. DB 구조가 바뀐 판의 복귀 |
| 바탕 | 기존 2차 계획 `S10` | 새로 만든다 |

- 고객 쪽에서 병합을 사람이 하는 이유는 `af merge --expect`가 사람 전용이기 때문이다(`CONTRACTS.md` §16.6, §7.7).
- Desk 쪽은 DB 구조가 같으면 실행 파일만 바꾸면 되므로 자동 복귀가 안전하다. 배포는 사람이 시작하므로 §23의 "갱신은 사람이 시작한다"도 지킨다.
- 고객 쪽을 먼저 만든다. 상태와 전이가 이미 있다.

## 2. 지금 있는 것과 빈 곳

| 사실 | 근거 |
|---|---|
| `watching`, `reverted` 상태와 전이가 있다 | `server-rs/crates/af-factory-core/src/events.rs:979`, `server-rs/crates/af-factory-core/src/events.rs:1004` |
| 병합 관측이 `watch_main_ci: false`로 고정돼 `watching`에 들어가지 않는다 | `server-rs/crates/af-desk-server/src/factory/loop_task.rs:1625` |
| 병합 sha 자리에 병합 커밋이 아니라 **PR head sha**를 넣는다. `gh` 조회 항목에도 `mergeCommit`이 없다 | `server-rs/crates/af-desk-server/src/factory/loop_task.rs:1580`, `server-rs/crates/af-desk-server/src/factory/github_gh.rs:29` |
| 브랜치와 커밋으로 CI를 읽는 `branch_ci`가 있으나 시험 말고는 부르는 곳이 없다 | `server-rs/crates/af-desk-server/src/factory/github_gh.rs:1199` |
| 정지 사유 `Regression`이 있고 사람이 재개하면 풀린다. 넣는 곳은 없다 | `server-rs/crates/af-factory-core/src/plan.rs:33` |
| `app.self_update`는 꺼져 있고 `canRollback`은 항상 `false`다 | `server-rs/crates/af-desk-server/src/capability/misc.rs:272`, `server-rs/crates/af-desk-server/src/routes_batch2/providers_secrets.rs:2704` |
| DB를 열 때 자기가 모르는 마이그레이션이 적용돼 있는지 보지 않는다. 옛 판이 새 DB를 그대로 연다 | `server-rs/crates/af-desk-db/src/migrate.rs:431` |
| 서버 유닛은 `/usr/local/bin/af-desk-server` 한 경로를 실행한다. 이전 판을 남기는 배치가 없다 | `deploy/vm/systemd/user/afdesk-server.service` |

**먼저 고칠 결함.** 스쿼시 병합이면 PR head sha는 기본 브랜치에 없다. 그 sha로 CI를 조회하면 결과가 비고, 되돌리기 비율 지표도 `This reverts commit <병합 sha>`와 맞지 않아 적게 셀 수 있다. 코드 읽기로 찾았고 재현은 하지 않았다.

## 3. 고객 프로젝트

### 3.1 흐름 `[제안]`

1. PR 병합을 관측하면 병합 커밋 sha를 확인하고 `watching`으로 간다.
2. 감시 기간(기본 60분) 동안 신호를 읽는다.
3. 모두 통과하면 `merged`로 닫는다.
4. 실패를 확정하면 공장을 `paused(regression)`으로 멈추고 INBOX에 올린다.
5. 원인이 이 병합이라고 판정되면 되돌리기 run을 시작하고 PR을 연다.
6. PR이 정확한 역이면 "되돌리기 준비됨"으로 알린다. 사람이 병합한다.
7. 병합을 관측하면 `reverted`로 닫는다. 공장 재개는 사람이 한다.

### 3.2 신호

| 신호 | 출처 | 기본값 |
|---|---|---|
| CI | 병합 커밋의 워크플로 결과(`branch_ci`) | 켜짐 |
| 배포 | GitHub Deployments에서 병합 커밋의 환경 상태 | 환경 이름을 적은 프로젝트만 |
| 상태 확인 | 소유자가 등록한 HTTPS 주소의 응답 코드 | 등록한 프로젝트만 |

- **못 읽은 것은 통과가 아니다.** 결과가 없거나 조회에 실패하면 `unknown`이다. 감시 기간이 `unknown`으로 끝나면 `merged`로 닫되 "배포 확인 못 함"을 남긴다.
- 상태 확인은 60초 간격 연속 3회 실패일 때만 실패다. 등록할 때 사설 주소와 리다이렉트를 막는다.
- GitHub를 쓰지 않는 배포는 상태 확인 주소로만 본다.

### 3.3 되돌리기를 준비하는 조건

모두 참일 때만 run을 시작한다. 하나라도 아니면 정지와 알림까지만 한다.

| 조건 | 이유 |
|---|---|
| 직전 커밋은 같은 신호가 통과였다 | 이미 깨져 있던 것을 이 병합 탓으로 돌리지 않는다 |
| 실패한 CI가 취소나 대기가 아니라 실패다 | 일시적 상태를 실패로 세지 않는다 |
| 이 병합 뒤 다른 병합이 없다 | 원인을 하나로 좁힐 수 없다 |
| DB 마이그레이션이나 보호 경로를 바꾸지 않았다 | 코드만 되돌리면 데이터와 어긋난다 |
| 이 병합이 되돌리기 PR이 아니다 | 되돌리기가 되풀이되는 것을 막는다 |
| 여러 커밋을 옮긴 rebase 병합이 아니다 | 병합 커밋 하나의 역으로는 전체를 되돌리지 못한다 |

되돌리기 run은 기존 `af start`와 `af publish`만 쓴다. `origin`은 `revert:<PR 번호>`다. `paused(regression)`에서 시작할 수 있는 유일한 run이며, `estop`·`boot-hold`·`kill switch`·일일 예산은 그대로 막는다. 병합 하나에 최대 1회다.

### 3.4 정확한 역인지 판정

작업자는 모델이므로 결과를 믿지 않고 트리로 비교한다.

```sh
git merge-tree --write-tree --merge-base=<병합 커밋> <기본 브랜치 끝> <병합 커밋의 첫 부모>
```

나온 트리가 PR head의 트리와 같아야 한다. git 2.43.0 임시 저장소에서 확인한 결과다.

| 경우 | 결과 |
|---|---|
| 스쿼시 병합 뒤 다른 커밋이 있고 `git revert` | 트리 일치 |
| 병합 커밋(부모 2개)을 `git revert -m 1` | 트리 일치 |
| 되돌리기에 다른 변경 한 줄을 더함 | 트리 불일치 |
| 뒤 커밋이 같은 줄을 고침 | 충돌, 종료 코드 1 |

불일치와 충돌은 `held`로 두고 사람에게 알린다.

### 3.5 대안

| 대안 | 장점 | 단점 | 판정 |
|---|---|---|---|
| **A. PR까지 자동, 병합은 사람** | 지금 계약 안에서 된다. 오탐이 운영에 닿지 않는다 | 사람이 볼 때까지 복구가 늦다 | 추천 |
| B. 병합까지 자동 | 가장 빠르다 | §16.6 개정이 필요하다. 오탐이 정상 배포를 되돌린다 | A의 오탐률을 잰 뒤 재검토 |
| C. 고객 배포 도구의 이전 판 재배포 | 빌드를 다시 하지 않아 빠르다 | 도구마다 자격증명과 연동이 필요하다. 다음 배포에 문제 커밋이 다시 나간다 | 이번 범위 밖 |

## 4. Desk 자체

### 4.1 범위

1차는 Linux VM 서버다. Mac 앱은 서명·공증 검증(§38) 뒤로 미루고, 모바일은 스토어 배포라 제외한다.

### 4.2 배치와 순서 `[제안]`

판마다 `/opt/afdesk/releases/<판>-<해시 앞 8자>/`에 두고 `current` 링크로 고른다. 유닛은 `current`를 실행한다. 이전 판은 지우지 않는다. 마이그레이션 파일도 판 디렉터리에 함께 둔다.

1. 사람이 `afdesk-hostctl deploy --release <경로> --sha256 <값>`을 실행한다.
2. 해시, 호스트 모드 `normal`, 진행 중인 run 0건을 확인한다. 아니면 거절한다.
3. 두 판의 마이그레이션 목록을 비교하고 DB를 백업한다.
4. 서버만 멈추고 링크를 바꾼 뒤 켠다. `afdesk-root.service`는 건드리지 않는다.
5. 120초 안에 `/readyz`가 새 판 번호로 연속 3회 성공하면 확정한다.
6. 실패하면 아래 표대로 한다.

| 새 판의 마이그레이션 | 실패했을 때 |
|---|---|
| 없음 | 링크를 되돌리고 다시 켠다. **자동** |
| 있음 | 서버를 멈춘 채 알린다. 사람이 `rollback --restore-db`로 백업을 복원한다 |

- 감시와 복귀는 서버 밖의 `afdesk-hostctl`이 한다. 죽은 서버는 자기를 되돌릴 수 없다.
- 단계마다 기록 파일을 남긴다. 도중에 호스트가 꺼지면 다음 부팅 때 기록을 보고 이전 판을 고른다. 부팅은 `boot-hold`로 시작하므로 그 상태에서는 확정하지 않는다.
- 복귀한 판도 실패하면 멈추고 알린다. 두 판을 오가지 않는다.
- 확정한 뒤 생긴 문제는 자동으로 되돌리지 않는다. 사람이 `rollback`을 실행한다.

### 4.3 옛 판의 DB 보호

서버는 자기가 모르는 마이그레이션이 적용된 DB를 열지 않고 끝나야 한다. 이 가드가 있는 판부터 복귀 대상으로 삼는다. 이미 배포된 판에는 가드가 없으므로 3단계의 비교가 첫 전환을 막는다.

### 4.4 화면

웹에는 현재 판, 이전 판, 마지막 배포 결과를 보인다. 설치와 되돌리기 버튼은 계속 끈다. 웹에서 호스트 권한을 여는 일은 별도 결정이다.

## 5. 부류와 삭제 조건

| 대상 | 부류 |
|---|---|
| 상태 전이, 되돌리기 조건과 트리 비교, DB 가드, 판 전환 기록 | Class A |
| CI·배포·상태 확인을 읽는 폴링, 감시 시간 기본값 | Class B |

코어가 배포 결과 사건을 직접 주거나 배포 도구가 같은 정지·되돌리기 계약을 제공하면 Class B를 지운다. `AFDESK_B_OFF=1`이면 새 감시를 만들지 않고, 진행 중인 감시는 "확인 못 함"으로 닫는다.

## 6. 소유자 결정

| # | 질문 | 추천 | 다른 선택의 영향 |
|---|---|---|---|
| R1 | 고객 되돌리기 PR을 누가 병합하나 | 사람 | 자동이면 §16.6 개정과 `S12`가 먼저다 |
| R2 | Desk는 DB 구조가 같을 때 자동 복귀하나 | 예 | 아니면 서버가 멈춘 채 사람을 기다린다 |
| R3 | 고객 감시를 기본으로 켜나 | 끔, 프로젝트별로 켬 | 기본 켜짐이면 기존 프로젝트의 공장이 갑자기 멈출 수 있다 |
| R4 | 되돌리기 run에 드는 모델 비용을 허용하나 | 예, 일일 예산 안에서 병합당 1회 | 아니면 정지와 알림만 한다 |

## 7. 이슈 초안

순서대로 만든다. 시험 이름은 `[제안]`이며 구현 때 만든다. 모든 이슈는 `sh tools/lint-diff.sh --staged` 위반 0건을 함께 요구한다.

### 고객 프로젝트

**C1. [Server] 공장 병합 기록에 PR head 대신 병합 커밋을 저장**
- 패키지: `af-desk-server`. 선행 없음. 이 설계의 결정과 무관하게 진행할 수 있다.
- 할 일: `gh` 조회에 `mergeCommit`을 넣고 `MergedObserved.sha`에 쓴다. 아직 모르면 사건을 미룬다.
- 수락: 스쿼시 병합에서 병합 커밋이 저장되고, 되돌린 커밋이 지표에 잡힌다. head sha를 쓰면 시험이 실패한다.
- 명령: `cargo test --manifest-path server-rs/Cargo.toml -p af-desk-server --test factory_loop_e2e merge_commit_`

**C2. [설계] 배포 감시와 되돌리기 run 계약**
- 패키지: `design`. 선행: R1, R3, R4.
- 할 일: `factory_loop_model`을 먼저 넓히고 `CONTRACTS.md` §7.7에 신호, `revert:<번호>` 출처, 정지 중 예외를 적는다.
- 수락: 반례 0건. "정지 중 일반 run 시작", "되돌리기 두 번", "`unknown`을 통과로 처리" 변이를 모두 잡는다.
- 명령: `cargo run --release --manifest-path design/model/Cargo.toml --bin factory_loop_model`

**C3. [Core] 신호 판정, 되돌리기 조건, 트리 비교**
- 패키지: `af-factory-core`. 선행: C2.
- 수락: §3.3의 조건마다 하나만 거짓일 때 run이 생기지 않는다. §3.4의 네 경우를 구분한다.
- 명령: `cargo test --manifest-path server-rs/Cargo.toml -p af-factory-core regression_`

**C4. [Server] 병합 뒤 CI 감시와 공장 정지**
- 패키지: `af-desk-server`. 선행: C1, C3.
- 수락: CI가 실패하면 `paused(regression)`과 INBOX 1건이 생기고 새 일반 `af start`는 0건이다. 재시작해도 중복되지 않는다.
- 명령: `cargo test --manifest-path server-rs/Cargo.toml -p af-desk-server --test factory_loop_e2e regression_watch_`

**C5. [Server] 되돌리기 run과 PR 준비**
- 패키지: `af-desk-server`. 선행: C4.
- 수락: 되돌리기 run 1회, PR 1개, 자동 병합 0건. 역이 아니면 `held`다.
- 명령: `cargo test --manifest-path server-rs/Cargo.toml -p af-desk-server --test factory_loop_e2e regression_revert_`

**C6. [Server] 배포 상태와 상태 확인 주소**
- 패키지: `af-desk-server`. 선행: C4.
- 수락: 배포 실패와 연속 3회 확인 실패를 잡는다. 1회 실패는 잡지 않는다. 사설 주소와 리다이렉트를 거절한다.
- 명령: `cargo test --manifest-path server-rs/Cargo.toml -p af-desk-server --test factory_loop_e2e regression_deploy_`

**C7. [Web] 감시 설정과 되돌리기 상태**, **C8. [Mac] 되돌리기 상태**
- 패키지: `app/apps/web`, `experiments/desk-gpui`. 선행: C5, C6.
- 수락: 감시 중, 확인 못 함, 정지 이유, 되돌리기 PR 링크가 보인다. 명령은 각 하위 `AGENTS.md`를 따른다.

### Desk 자체

**D1. [DB] 모르는 마이그레이션이 적용된 DB 열기 거절**
- 패키지: `af-desk-db`. 선행 없음. 다른 항목보다 먼저 배포한다.
- 수락: 새 판이 만든 DB를 옛 마이그레이션 목록으로 열면 쓰기 없이 오류로 끝난다. 이름이 바뀌었거나 이미 적용된 기존 DB는 그대로 열린다.
- 명령: `cargo test --manifest-path server-rs/Cargo.toml -p af-desk-db unknown_migration_`

**D2. [설계] 서버 판 배치와 자동 복귀 계약**
- 패키지: `design`. 선행: R2.
- 할 일: 단계마다 호스트가 꺼지는 경우를 모델로 만들고 §23과 §38에 적는다.
- 수락: "옛 판이 새 DB를 염", "두 판이 동시에 뜸", "복귀 반복" 반례가 0건이다.

**D3. [VM] `deploy`, `rollback`과 자동 복귀**
- 패키지: `deploy/vm`. 선행: D1, D2.
- 수락: 뜨지 않는 새 판을 배포하면 이전 판이 `/readyz`에 응답한다. 마이그레이션이 있으면 자동 복귀하지 않는다. 단계마다 강제 종료해도 판 하나만 선택된다.
- 명령: `bash deploy/vm/test-static.sh`

**D4. [Server] 배포 상태 읽기**, **D5. [Web] 배포 상태 표시**
- 패키지: `af-desk-server`, `app/apps/web`. 선행: D3.
- 수락: 현재 판, 이전 판, 마지막 결과가 보인다. 설치와 되돌리기 경로는 계속 `503`이다.

## 8. 남은 확인

- `[미확인]` 고객 프로젝트가 GitHub Deployments를 실제로 쓰는지. C6 전에 대상 프로젝트로 확인한다.
- `[미확인]` 되돌리기 run이 작업자의 `git revert` 결과를 바꾸지 않고 `run.done`까지 가는지. C5 전에 가짜 작업자로 확인한다.
- `[미확인]` 지금 운영 중인 VM의 실행 파일 설치 방법. `provision.sh`에는 `af-desk-server` 설치 단계가 없다.
