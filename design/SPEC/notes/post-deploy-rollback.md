# 배포 뒤 문제 감지와 되돌리기 설계안

- **상태**: 방향 승인(2026-12-22, §6). 고객 쪽 규칙은 `CONTRACTS.md` §52 초안이 정본이고 소유자 승인을 기다린다. 이 문서와 다르면 §52를 따른다.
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
| 바탕 | 기존 2차 계획 `S10`. 되돌리기를 만드는 주체만 바꾼다(§3.6) | 새로 만든다 |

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
2. 감시 기간(기본 120분) 동안 신호를 읽는다.
3. 모두 통과하면 `merged`로 닫는다.
4. 실패를 확정하면 공장을 `paused(regression)`으로 멈추고 INBOX에 올린다.
5. 원인이 이 병합이라고 판정되면 Desk가 `gh pr revert`로 되돌리기 PR 초안을 연다. 모델은 부르지 않는다.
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

모두 참일 때만 PR을 연다. 하나라도 아니면 정지와 알림까지만 한다.

| 조건 | 이유 |
|---|---|
| 직전 커밋은 같은 신호가 통과였다 | 이미 깨져 있던 것을 이 병합 탓으로 돌리지 않는다 |
| 실패한 CI가 취소나 대기가 아니라 실패다 | 일시적 상태를 실패로 세지 않는다 |
| 이 병합 뒤 다른 병합이 없다 | 원인을 하나로 좁힐 수 없다 |
| DB 마이그레이션이나 보호 경로를 바꾸지 않았다 | 코드만 되돌리면 데이터와 어긋난다 |
| 이 병합이 되돌리기 PR이 아니다 | 되돌리기가 되풀이되는 것을 막는다 |
| 여러 커밋을 옮긴 rebase 병합이 아니다 | 병합 커밋 하나의 역으로는 전체를 되돌리지 못한다 |

명령은 `gh pr revert <PR 번호> --draft --title … --body …` 하나다(gh 2.89.0에서 옵션 확인). 되돌리는 커밋은 GitHub가 만든다. `af start`는 0회다.

- 본문에 `<!-- afdesk-revert:<항목 id> -->` 표식을 넣는다. 생성 호출은 한 번만 하고, 결과를 모르면 표식으로 찾기만 한다. 재시작하거나 첫 요청이 늦게 도착해도 PR은 하나다.
- `estop`, `boot-hold`, `kill switch`는 PR 생성도 막는다. 모델 비용이 0이므로 일일 예산은 막지 않는다.
- `gh`에 이 명령이 없거나 권한이 없거나 충돌하면 정지와 알림만 하고 이유를 남긴다.
- 지금 공장의 GitHub 접근은 읽기와 `af publish`뿐이다(§7.7). 이 쓰기 하나를 계약에 더해야 한다(C2).

### 3.4 정확한 역인지 판정

누가 만들었든 결과를 믿지 않고 트리로 비교한다. PR이 열린 뒤 사람이 커밋을 더해도 다시 비교한다.

```sh
git merge-tree --write-tree --merge-base=<병합 커밋> <기본 브랜치 끝> <병합 커밋의 첫 부모>
git merge-tree --write-tree <기본 브랜치 끝> <PR head>
```

두 트리가 같아야 한다. 처음 안은 첫 트리를 PR head의 트리와 비교했다. 그러면 PR을 만든 뒤 기본 브랜치에 관계없는 커밋이 더해져도 불일치가 된다. git 2.54.0 임시 저장소에서 두 방법을 비교해 확인했다. 아래 표의 나머지는 git 2.43.0에서 확인한 결과다.

| 경우 | 결과 |
|---|---|
| 스쿼시 병합 뒤 다른 커밋이 있고 `git revert` | 트리 일치 |
| 되돌리기 PR을 만든 뒤 기본 브랜치에 다른 파일 커밋이 더해짐 | PR head의 트리와는 불일치, PR을 합친 트리와는 일치 |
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

### 3.6 되돌리기를 누가 만드나

| 대안 | 장점 | 단점 | 판정 |
|---|---|---|---|
| **A. Desk가 `gh pr revert` 실행** | 모든 모델에서 결과가 같다. 모델 비용 0. 한도에 걸려도 된다 | Desk에 GitHub 쓰기 하나를 더 허용해야 한다 | 추천 |
| B. `af start` 작업자가 `git revert` | 기존 실행 경로를 쓴다 | 지금 작업자는 `claude`, `codex`뿐이라 `agy` 프로젝트에서 안 된다(`CONTRACTS.md` §5.3). 결과가 모델마다 다를 수 있다 | 제외 |

### 3.7 모든 모델에서 같은 동작

Claude, Codex, agy, 앞으로 추가되는 프로바이더에서 결과가 같아야 한다.

1. 감시, 판정, 정지, 되돌리기, 알림은 모델을 부르지 않는다. 입력에 프로바이더가 없다.
2. 이 기능의 코드는 프로바이더 이름이나 모델 이름으로 갈라지지 않는다.
3. 시험은 `SupportedProvider::ALL`을 순회한다. 기본 프로바이더만 바꿔 같은 상황을 돌리고 상태, INBOX, `gh` 인자가 모두 같은지 본다. 새 프로바이더는 등록만 하면 시험에 들어온다.
4. ADR-0013 부록 A 점검표에 이 시험을 한 줄 더한다.

`agy`가 공장의 **구현 작업자**로 아직 꺼져 있는 것(ADR-0028 §2.2)은 별개이고 따로 진행한다. 이 기능은 이미 병합된 PR을 보므로 그 결과를 기다리지 않는다. Desk 자체의 배포와 복귀(§4)도 모델을 쓰지 않는다.

### 3.8 화면까지 이어야 하는 것

| 기능 | 서버 안 | API | Web | Mac | Android·iOS |
|---|---|---|---|---|---|
| 병합 커밋 저장(C1) | 필요 | 그대로 | 불필요 | 불필요 | 불필요 |
| 판정과 트리 비교(C3) | 필요 | 없음 | 불필요 | 불필요 | 불필요 |
| 감시와 정지(C4) | 필요 | 감시 결과, 정지 이유 | 상태와 이유 문구, 기존 재개 버튼 | 같음 | 공장 화면 없음. INBOX로 받음 |
| 되돌리기 PR(C5) | 필요 | PR 번호, 판정 결과 | PR 링크, 판정 결과 | 같음 | 기존 "PR 검토" 알림으로 받음 |
| 켜기, 배포 환경, 상태 확인 주소(C4, C6) | 필요 | 설정 읽기·쓰기 | 설정 입력 | 읽기만 | 없음 |
| 모르는 DB 거절(D1) | 필요 | 없음 | 불필요. 서버가 뜨지 않으므로 로그로 남김 | 불필요 | 불필요 |
| 배포와 복귀(D3) | 호스트 명령 | 없음 | 불필요 | 불필요 | 불필요 |
| 배포 결과(D4) | 필요 | 읽기 전용 | 현재·이전 판, 마지막 결과 | 불필요 | 불필요 |

지금 코드에서 이어지지 않은 곳:

- `Regression` 정지 이유는 타입과 해제 코드만 있고 만드는 곳이 없다(`server-rs/crates/af-factory-core/src/plan.rs:33`).
- 정지 알림 제목이 영문 이름 그대로 나온다(`server-rs/crates/af-desk-server/src/factory/loop_task.rs:4166`). Web도 `Paused: regression`으로 보인다(`app/apps/web/src/components/factory/factory-panel.tsx:202`).
- 정지 알림의 종류는 `message`인데 Mac의 "막힘 · 오류" 필터에 없다(`experiments/desk-gpui/crates/desk-gpui/src/inbox_pane.rs:61`).
- Web은 문제가 생기면 되돌리기를 연다고 이미 안내한다(`app/apps/web/src/components/factory/meta.ts:202`). 구현이 없으므로 실제 동작에 맞춰 고친다.

완성 전에는 기능 표지 `factory.regression_watch`(`[제안]`)를 `disabled`로 두고 화면에서 숨긴다(ADR-0027). 설정값마다 실제로 읽는 코드와 동작이 바뀌는 시험을 등록한다(ADR-0029 `G3`).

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

## 6. 소유자 결정 (2026-12-22 승인)

| # | 결정 |
|---|---|
| R1 | 고객 되돌리기 PR은 사람이 병합한다 |
| R2 | Desk는 DB 구조가 같을 때만 자동 복귀한다 |
| R3 | 고객 감시는 기본 꺼짐이고 프로젝트별로 켠다 |
| R4 | 되돌리기는 병합당 1회다. 승인된 모델 비용은 §3.6의 A로 바뀌어 0이 된다 |
| R5 | Claude, Codex, agy, 앞으로 추가되는 모델에서 똑같이 동작한다(§3.7) |

R5 때문에 필요한 GitHub 쓰기 하나와 계약 문구 전체는 C2 초안에서 소유자가 승인한다.

## 7. 이슈

상위 이슈는 [#2564](https://github.com/chonamdoo/agentflow-desk/issues/2564)다. 수락 조건과 명령은 각 이슈에 있다. 본문의 C1–C9, D1–D5는 아래 표의 순서대로다.

| 이슈 | 내용 | 연결 범위 | 선행 |
|---|---|---|---|
| [#2565](https://github.com/chonamdoo/agentflow-desk/issues/2565) | 병합 커밋 저장 | 서버 안에서만 | 없음 |
| [#2566](https://github.com/chonamdoo/agentflow-desk/issues/2566) | 고객 쪽 계약 | - | 없음 |
| [#2567](https://github.com/chonamdoo/agentflow-desk/issues/2567) | 판정과 비교 | 서버 안에서만 | [#2566](https://github.com/chonamdoo/agentflow-desk/issues/2566) |
| [#2568](https://github.com/chonamdoo/agentflow-desk/issues/2568) | 감시와 정지 | API까지 | [#2565](https://github.com/chonamdoo/agentflow-desk/issues/2565), [#2567](https://github.com/chonamdoo/agentflow-desk/issues/2567) |
| [#2569](https://github.com/chonamdoo/agentflow-desk/issues/2569) | 되돌리기 PR | API까지, 모바일은 기존 알림 | [#2568](https://github.com/chonamdoo/agentflow-desk/issues/2568) |
| [#2570](https://github.com/chonamdoo/agentflow-desk/issues/2570) | 배포 결과와 상태 확인 | API까지 | [#2568](https://github.com/chonamdoo/agentflow-desk/issues/2568) |
| [#2571](https://github.com/chonamdoo/agentflow-desk/issues/2571) | Web | Web 화면 | [#2569](https://github.com/chonamdoo/agentflow-desk/issues/2569), [#2570](https://github.com/chonamdoo/agentflow-desk/issues/2570) |
| [#2572](https://github.com/chonamdoo/agentflow-desk/issues/2572) | Mac | Mac 화면 | [#2569](https://github.com/chonamdoo/agentflow-desk/issues/2569) |
| [#2573](https://github.com/chonamdoo/agentflow-desk/issues/2573) | 모바일 확인 | 기존 INBOX 확인 | [#2569](https://github.com/chonamdoo/agentflow-desk/issues/2569) |
| [#2574](https://github.com/chonamdoo/agentflow-desk/issues/2574) | 모르는 DB 거절 | 서버 안에서만 | 없음 |
| [#2575](https://github.com/chonamdoo/agentflow-desk/issues/2575) | Desk 쪽 계약 | - | 없음 |
| [#2576](https://github.com/chonamdoo/agentflow-desk/issues/2576) | 배포와 복귀 명령 | 호스트 명령 | [#2574](https://github.com/chonamdoo/agentflow-desk/issues/2574), [#2575](https://github.com/chonamdoo/agentflow-desk/issues/2575) |
| [#2577](https://github.com/chonamdoo/agentflow-desk/issues/2577) | 배포 결과 API | API까지 | [#2576](https://github.com/chonamdoo/agentflow-desk/issues/2576) |
| [#2578](https://github.com/chonamdoo/agentflow-desk/issues/2578) | 배포 결과 화면 | Web 화면 | [#2577](https://github.com/chonamdoo/agentflow-desk/issues/2577) |

## 8. 남은 확인

- `[미확인]` 고객 프로젝트가 GitHub Deployments를 실제로 쓰는지. C6 전에 대상 프로젝트로 확인한다.
- `[미확인]` 충돌이나 rebase 병합에서 `gh pr revert`가 어떻게 끝나는지, 운영 기계의 `gh`에 이 명령이 있는지. C5 전에 시험용 저장소에서 확인한다.
- `[미확인]` 지금 운영 중인 VM의 실행 파일 설치 방법. `provision.sh`에는 `af-desk-server` 설치 단계가 없다.
