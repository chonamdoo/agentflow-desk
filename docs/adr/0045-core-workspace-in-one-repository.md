# ADR-0045: 코어를 `core/`에 두고 Desk와 한 저장소에서 관리한다

- **상태**: 채택 (Accepted, 2027-01-01 소유자 결정, [#4933](https://github.com/chonamdoo/agentflow-desk/issues/4933))
- **적용**: `core/`, `server-rs/crates/af-adr-lint`, `tools/`, `experiments/desk-gpui/scripts/bundle-macos-app.sh`
- **병합**: [#4937](https://github.com/chonamdoo/agentflow-desk/pull/4937)(가져오기), [#4955](https://github.com/chonamdoo/agentflow-desk/pull/4955)(Mac task Git), [#4956](https://github.com/chonamdoo/agentflow-desk/pull/4956)(변경 감지와 린트 시작점)

## 1. 결정

1. `chonamdoo/agentflow-core`를 이력째 이 저장소의 `core/`로 옮긴다. 새 코어 변경은 `core/`에서만 한다.
2. `af`는 별도 실행 파일로 남는다. `core/`도 별도 Cargo 작업 공간으로 남는다. 코어 기능은 없애지 않는다.
3. Desk와 `af` 사이의 경계는 바뀌지 않는다. Desk는 `af` 동사로만 상태를 바꾸고 원장을 직접 고치지 않는다.
4. Mac 앱에는 같은 커밋에서 빌드한 `af`를 넣는다. 없으면 앱 묶음이 실패한다.
5. 옛 저장소는 이력용으로 남긴다. 지우지 않는다. 읽기 전용으로 바꾸는 일은 소유자가 따로 승인한다.

당분간 데스크톱만 쓴다. VM 배포와 `af` 단독 배포는 이 결정의 범위가 아니다. 관련 코드와 시험은 지우지 않는다.

## 2. 까닭

- 설치된 `af`가 Desk `main`이 쓰는 스킬 매니페스트 스키마 3을 `unknown field`로 거절했다. 두 저장소의 버전이 어긋나도 알려 주는 검사가 없었다.
- Mac 앱 묶음은 먼저 찾은 `af`를 넣었고, 없으면 경고만 했다.
- 2026-12-03 이후 병합된 코어 PR 12개 중 8개가 Desk 작업과 이어졌다. 한 기능에 PR 두 개와 병합 순서가 필요했다.

## 3. 대안

| 안 | 장점 | 단점 | 판단 |
|---|---|---|---|
| **코어만 `core/`로 합치기** | `af`와 Desk를 한 커밋으로 맞춘다. 한 PR에서 함께 고치고 시험한다 | 저장소가 커진다. 툴체인과 린트가 두 벌이다 | **채택** |
| 저장소 둘을 유지하고 버전 고정과 빌드 검사만 넣기 | 옮기는 일이 없다 | 이어진 변경마다 PR 두 개와 고정값 갱신이 남는다 | 기각. 통합의 수락 조건을 못 지킬 때의 대비책이었다 |
| 코어와 CLI까지 저장소 셋으로 나누기 | 구성 요소마다 따로 배포한다 | 맞출 버전이 늘어 §2의 문제가 커진다. 단독 배포는 지금 필요 없다 | 기각 |

합치면서 Cargo 작업 공간까지 하나로 만드는 방법도 쓰지 않았다. 두 쪽의 잠금 파일, 툴체인, 린트 기준을 한꺼번에 바꿔야 해서 이번 결정에서 뺐다.

## 4. 두 툴체인과 린트의 경계

| 항목 | `core/` | 그 밖 |
|---|---|---|
| Cargo 작업 공간과 잠금 파일 | `core/Cargo.toml`, `core/Cargo.lock` | `server-rs/`, `experiments/desk-gpui/`가 각자 가진다 |
| Rust | `core/rust-toolchain.toml`의 1.97.0 | 1.101.0(`README.md`의 개발 빌드 절) |
| 지침 | 루트 `AGENTS.md`와 `core/AGENTS.md` | 루트 `AGENTS.md`와 영역별 `AGENTS.md` |
| 차이 린트 | `core/tools/lint-diff.sh`의 코어 규칙과 `af-adr-lint`의 비밀 파일 규칙 | `af-adr-lint` 전체 규칙 |
| 선별 시험 | `python3 tools/dev-check.py --parallel --wait 60 core -p <크레이트> --lib` | 영역별 `dev-check.py` 작업 |

- 명령은 하나다. `sh tools/lint-diff.sh`가 바뀐 경로를 나누고 `core/` 부분을 코어 린트에 넘긴다(`af-adr-lint`의 `core_workspace.rs`). Desk의 나머지 규칙을 `core/`에 적용하지 않는다.
- `core/`로 가져오기 전 커밋에서 시작하는 비교는 첫 가져오기 커밋을 시작점으로 쓴다. 그 커밋을 확인하지 못하면 통과시키지 않고 실패한다.
- `dev-check.py`의 `core`·`core-build`와 `tools/check-adr-ci.sh` 3·4단계는 `RUSTUP_TOOLCHAIN`을 무시하고 1.97.0을 쓴다. 한쪽 툴체인을 올릴 때 다른 쪽을 함께 올리지 않는다.

## 5. 장단점

- **얻는 것**: `af`와 Desk의 버전이 어긋나지 않는다. 계약과 두 쪽 코드를 한 PR에서 고친다. 과거 코어 커밋도 같은 저장소에서 꺼낸다.
- **치르는 값**: 저장소와 `target`이 커진다. 툴체인 두 벌을 유지한다. 두 영역을 함께 고치는 PR은 두 기준을 모두 통과해야 한다.
- **남은 점**: `deploy/vm/gcp/cloud-host.sh`는 고정한 코어 커밋이 로컬에 없으면 옛 저장소에서 내려받는다. 그래서 옛 저장소를 지우면 안 된다.

## 6. 이력을 지키는 규칙

- 코어 가져오기는 merge commit `1e3a0f04c6`이다. squash나 rebase로 다시 쓰지 않는다.
- 호환 시험은 과거 코어 커밋 `fd40a7f4b3`, `1383c43534`, `4543c89fe4`를 꺼내 빌드한다(`core/tools/local-ci.sh`). 이 커밋들은 `main`의 이력에 있어야 한다.
- `core/` 안 문서의 `#12` 같은 번호는 옛 저장소의 이슈 번호다. 이 저장소의 이슈로 읽지 않는다.

## 7. 되돌리는 법과 다시 볼 조건

1. `core/`를 `git subtree split --prefix=core`로 떼어 옛 저장소에 올린다. 합친 뒤의 코어 이력이 보존된다.
2. 옛 저장소의 커밋을 고정하고, 그 `af`를 `AF_BIN`으로 넘기게 Mac 앱 묶음을 바꾼다. 스키마 호환 검사는 남긴다.
3. `core/`를 지우고 `af-adr-lint`의 `core_workspace.rs`, `dev-check.py`의 `core` 작업, `check-adr-ci.sh`의 코어 단계를 함께 뺀다.

합친 직후라면 merge commit을 되돌리는 것으로 충분했다. 지금은 그 위에 코어 변경이 쌓였으므로 위 순서를 쓴다.

`af`를 Desk와 다른 일정으로 배포해야 하면 이 결정을 다시 본다. 두 작업 공간의 Rust 버전이 같아지면 툴체인과 린트를 합칠지 따로 정한다.
