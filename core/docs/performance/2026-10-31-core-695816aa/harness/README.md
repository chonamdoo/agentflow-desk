# 외부 하네스 재현

제품 Cargo workspace에 하네스를 추가하지 않는다. `run.sh`는 원본 checkout 밖의 새 디렉터리에 필요한 파일을 복사하고, 그 디렉터리에 입력·결과·빌드 출력을 만든다. 원본 `tests/ledger_fixture.py`는 bytecode 쓰기를 끈 상태로 읽기 전용 import한다. 모델 호출·Git 작업 경합은 없다.

필요 도구: Linux x86_64 GNU, Git, Python 3, Rust 1.97.0 및 Cargo 의존성. 의존성이 캐시되어 있으면 `CARGO_NET_OFFLINE=true`로 실행할 수 있다. musl 빌드는 이 기록의 재현 조건이 아니다.

## 측정한 소스 고정

`repo`는 문서 PR을 받은 checkout, `measured_repo`와 `bench_output`은 사용자가 정하는 **서로 다른 새 외부 경로**다. 기존 디렉터리나 사용자 작업을 덮어쓰지 않는다.

```bash
repo="$(git rev-parse --show-toplevel)"
measured_repo="${TMPDIR:-/tmp}/af-core-measured-695816aa"
bench_output="${TMPDIR:-/tmp}/af-core-measurement-run"

git clone --no-checkout https://github.com/chonamdoo/agentFlow.git "$measured_repo"
git -C "$measured_repo" switch --detach 695816aa1a5cb53537fc7bac7c18b5e83a8e769d

# 기존 테스트를 변경하지 않고 먼저 실행한다. 출력도 checkout 밖에 둔다.
CARGO_TARGET_DIR="${TMPDIR:-/tmp}/af-core-unit-build" \
  cargo +1.97.0 test --manifest-path "$measured_repo/Cargo.toml" --locked -p af-core

# 기본 --check는 release 정확성 검사만 수행한다.
bash "$repo/docs/performance/2026-10-31-core-695816aa/harness/run.sh" \
  "$measured_repo" "$bench_output" --check
```

전체 540배치를 새로 측정하려면 기존 출력과 다른 새 경로를 지정한다.

```bash
bash "$repo/docs/performance/2026-10-31-core-695816aa/harness/run.sh" \
  "$measured_repo" "${TMPDIR:-/tmp}/af-core-full-measurement-run" --bench
```

실행 시간은 머신에 따라 다르다. 기존 실험의 배치 벽시계 합은 약 114.8초이며 빌드·정확성 검사·워밍업 시간은 별도다. 기존 결과를 게시하는 데 전체 측정을 다시 실행할 필요는 없다.

## 비교할 산출물

- `inputs/manifest.json`: [공개 입력 manifest](../evidence/inputs-manifest.json)와 18개 이름·기록 수·바이트 수·SHA-256·예상 판정이 일치해야 한다. 입력 경로는 외부 실행 디렉터리 기준 상대 경로다.
- `results/correctness.jsonl`: 유효 입력 18개와 2,709개 명시적 검사 통과. 이 수에 입력 로딩의 해시·기록 수 검사와 측정 중 출력 검사는 별도로 추가된다.
- `results/raw.jsonl`: 개별 요청 표본과 배치 벽시계·CPU·RSS. 기본 `--check`에서는 생성하지 않는다.
- `results/summary.csv` / `summary.json`: `--bench` 또는 원시값을 넣고 `python3 analyze.py`를 실행하면 생성된다. p50/p95는 배치 평균이나 배치 백분위 평균이 아니다.

원래 측정한 Rust `src/main.rs`를 바이트 그대로 보존했다. 게시 시 generator의 입력 경로를 인자로 바꾸고, Cargo path를 외부 checkout에 연결하며, 분석기의 문서 생성 부분만 제외했다. 측정 루프와 통계 산식은 바꾸지 않았다. 이 배치의 `run.sh`는 게시용 경로 처리 코드이며 원래 실행기의 절대 경로를 공개하지 않는다.

`Cargo.toml`의 `[workspace]`는 문서 하네스가 제품 workspace에 편입되지 않도록 한다. 원래 실험과 같은 release 옵션을 사용한다. lockfile은 이 하네스의 의존성을 고정하며, 제품 lockfile을 수정하지 않는다.

## 측정 해석

스레드 생성·복사·파일 읽기·워밍업은 배치 타이머 밖이다. assertion과 표본 기록은 개별 호출 타이머 밖이지만 배치 처리량 시간 안이다. 타이머 비용은 차감하지 않는다. `getrusage`의 RSS는 누적 프로세스 최고값이라 조건별 전용 메모리나 호출당 메모리로 해석할 수 없다. 새 머신에서는 CPU quota·cpuset·메모리 제한과 native target을 별도로 기록해야 한다.
