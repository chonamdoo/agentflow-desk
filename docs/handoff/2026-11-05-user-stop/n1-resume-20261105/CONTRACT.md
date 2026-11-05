# N1 재개 — 등록 판정 계약 (R1 범위)

대상 함수: `af_git::task::journal::managed_cwd(cwd)`.
호출자:
- `af-cli` `main()` 진입부: 모든 명령 앞에서 실행합니다. `--version`, `help`, `--help`만 제외합니다.
- `af_install::relay()`

호출자 처리 방식은 다음과 같습니다.

| 반환값 | `main()` | `relay()` |
|---|---|---|
| `Ok(None)` | 일반 경로로 진행 | 저장소 로컬 kit을 relay(exec)할 수 있음 |
| `Ok(Some)` | rc 2 거부, `af hook`이면 rc 0으로 판단 없음 | `Unverified`(거부) |
| `Err` | rc 2 거부, `af hook`이면 rc 0으로 판단 없음 | `Unverified`(거부) |

따라서 **`Ok(None)`이 유일한 "보호 해제" 결과**입니다.

## 판정표 — cwd의 각 조상 `checkout`에 대해 후보 `<parent>/.af-managed-task`

| # | 관측 | 기대 | 근거 |
|---|---|---|---|
| 1 | lstat → ENOENT | 다음 조상으로 넘어감(부재) | 실제 부재 |
| 2 | lstat → 그 밖의 errno(EACCES 등) | `Err` | 부재를 관측하지 못함. 기존 동작 그대로 |
| 3 | 이름은 맞지만 디렉터리가 아님(일반 파일, 심볼릭 링크) | 넘어감 | 등록 writer는 실제 디렉터리만 만든다. F1 대조군 |
| 4 | 디렉터리이지만 소유자가 다른 uid | 넘어감 | writer는 자기 소유 디렉터리만 만든다. 다른 사용자의 사본은 권한이 아니다 |
| 5 | parent 디렉터리의 소유자가 다른 uid | 넘어감 | writer의 `begin`은 `Dir::open(parent)`로 자기 소유를 요구한다 |
| 6 | 자기 소유의 실제 디렉터리인데 open 실패: ENOENT(동시 제거) | 넘어감 | 조금 늦게 관측한 부재와 같다 |
| 7 | 자기 소유의 실제 디렉터리인데 open 실패: ENOENT 외 모든 오류(EACCES, EMFILE, ENFILE, ENOMEM, EIO, ENOTDIR·ELOOP 동시 교체 포함) | **`Err`** | 관측 실패이며 부재가 아니다. **R1 수정 대상** |
| 8 | journal 안의 기록 lstat → ENOENT | 그 기록은 미고정 | 빈 journal은 일반 폴더다(F1 `empty`) |
| 9 | 기록이 일반 파일이 아님, 소유자가 다른 uid, nlink≠1, 크기 초과 | 그 기록은 미고정 | 모양이 기록이 아니다(F1 `symlink`·쓰레기 성격) |
| 10 | 기록 lstat → ENOENT 외 errno | **`Err`** | 관측 실패. **R1** |
| 11 | 기록의 모양은 맞는데 read 실패(EACCES, EMFILE, EIO, 관측 중 변경) | **`Err`** | 관측 실패 또는 동시 변경. **R1** |
| 12 | 기록을 읽었지만 JSON 파싱 실패 | 미고정 | F1 `garbage` 대조군 |
| 13 | 파싱은 됐지만 identity와 경로가 모두 다름 | 미고정 | 복사된 등록(F2 수용 판정 그대로) |
| 14 | 고정됨 → 이후 검사 실패 | `Err` | 기존 동작 그대로(F2·F3) |

**불변식**
- I1. 자기 소유의 실제 등록 디렉터리를 관측하지 못하면 `Ok(None)`을 반환하지 않는다.
- I2. 이름만 같은 파일·링크·쓰레기, 다른 uid의 사본, 다른 위치의 복사본은 `Ok(None)` 그대로다. F1 회귀를 금지한다.
- I3. `.af-managed-task` 이름이 전혀 없는 일반 저장소는 fd가 부족해도 `managed_task_workspace` 오류로 바뀌지 않는다. 이 경로는 lstat만 쓰고 fd를 열지 않는다.
- I4. 조회는 읽기 전용이다. create, flock, fsync, 정리를 하지 않는다(F9).
- I5. owner 관찰(`launch_owner`·`observe_launch`)은 worker의 가변 private Git을 읽지 않는다(84630d3의 성질). 이번 변경 범위 밖이므로 회귀가 없는지만 확인한다.

**의도한 Unknown(차단) 범위**
- 자기 소유의 `.af-managed-task` 디렉터리를 사람이 일부러 읽을 수 없게 만든 경우는 등록이라도 판정할 수 없어 거부한다.
- 이름과 소유자와 디렉터리 모양이 모두 맞아야 하므로 F1처럼 넓은 범위를 막지 않는다.
- 메시지는 "external task registration is unavailable"이다.

**이번 범위에서 바꾸지 않는 것**
- R4: 경로만 맞춘 자기 주장 기록. 정본 결정이 필요하다.
- R3: ECANCELED 원인 보고.
- R5: 원장 guard.
- U1: OS metadata. 아래 결과 파일에 Unknown으로 둔다.
- 삭제된 cwd에서 나오는 메시지(main.rs `current_dir` 실패를 등록 불가로 표시). 결과는 fail closed이고 문구만 부정확하다.
