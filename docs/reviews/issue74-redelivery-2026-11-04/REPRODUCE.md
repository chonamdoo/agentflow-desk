# Reproduce the issue 74 boundary experiment

저장소 루트에서 시작한다. 출력 `/tmp/af74-review-01`은 존재하지 않는 새 경로여야 한다. 아래 명령은 evidence hash를 검증한 뒤 압축을 풀고, 제품의 고정 SHA를 별도 worktree에 배치한다. 원래 작업 트리나 제품 소스를 수정하지 않는다. Python 3.12 표준 라이브러리, Git, 저장소의 Rust toolchain 및 musl target이 필요하다.

```sh
python docs/reviews/issue74-redelivery-2026-11-04/prepare_review.py --out /tmp/af74-review-01
git worktree add --detach /tmp/af74-review-01/product 76653a015ca33abbc706f0d6d2e417d46ed17531
cd /tmp/af74-review-01/product
cargo build --release --locked --target x86_64-unknown-linux-musl --target-dir /tmp/af74-review-01/build
cd /tmp/af74-review-01
python harness.py --out /tmp/af74-review-01/runs/new-01
python protocol_model.py
python adversarial_raw_check.py
python temporal/verify_raw.py
```

`harness.py`는 새 실제 fixture 9조건을 실행한다. 두 raw checker는 archive에 보존된 원래 정상·Temporal trace를 독립 검사한다. 모델은 29개 순차 trace와 4개 지정 interleaving을 실행하며 제품 resolver의 구현 증명이 아니다. 같은 Python 스크립트가 실패 반례를 기대대로 발견한 것도 성공적인 실험 재현으로 표시한다. 모든 시나리오가 안전하다는 뜻은 아니다.

원래 사건 순서는 `events.jsonl`, 명령·환경·PID/exit·stdout/stderr는 `commands/`, ledger와 파일 inventory는 `snapshots/`에 있다. seed는 없으며 명시적 순차 barrier를 사용한다. 실제 run UUID/nonce는 재생성된다. 논리 명령 ID는 시험 전달기의 외부 식별자이며 현행 af 인수에 전달하지 않는다.

## Actual Temporal

archive에는 실제 history와 종료된 server DB가 있으므로 원자료 검사는 서버 없이 가능하다. 새 Temporal 실행에는 checksum으로 고정한 CLI 1.10.0(embedded Server 1.32.2), Python SDK 1.35.0이 필요하다. 공개 GitHub release의 tarball과 checksum을 대조한다.

```sh
cd /tmp/af74-review-01
gh release download v1.10.0 --repo temporalio/cli --pattern temporal_cli_1.10.0_linux_amd64.tar.gz --dir temporal
python -c 'import hashlib,pathlib; p=pathlib.Path("temporal/temporal_cli_1.10.0_linux_amd64.tar.gz"); assert hashlib.sha256(p.read_bytes()).hexdigest()=="521f461f3d108902763bb71e85cd0fd382dc9357b59604ae03da6ae734d16890"'
tar -xzf temporal/temporal_cli_1.10.0_linux_amd64.tar.gz -C temporal temporal
python -m venv temporal/venv
temporal/venv/bin/pip install -r temporal/requirements-lock.txt
temporal/temporal server start-dev --ip 127.0.0.1 --port 17233 --headless --db-filename /tmp/af74-review-01/temporal/new-server.sqlite
```

서버 터미널을 유지하고 다른 터미널에서 실행한다.

```sh
cd /tmp/af74-review-01
temporal/venv/bin/python temporal/run_cases.py --out /tmp/af74-review-01/temporal/new-cases
cd temporal
python -c 'from pathlib import Path; from verify_raw import verify; print(verify(Path("/tmp/af74-review-01/temporal/new-cases")))'
```

완료 후 서버 터미널에서 Ctrl-C로 정상 종료한다. 성공 보고 유실은 af 성공 뒤 retryable exception으로 모사한다. 실제 패킷 손실·Temporal worker kill·HA·Rust SDK 통합 시험으로 해석하지 않는다. 로컬 cache 시험은 SQLite response cache 대역이며 제품 A 구현이 아니다.

기존 결과 집계는 `metrics.json`, 모델 결과는 `model-results.json`, 판정기 변형은 `adversarial-raw-results.json`, 바이너리/환경은 `environment-capabilities.json`과 각 case metadata, Temporal 출처는 `temporal/provenance.json`에 있다. 사용량 미관측은 null이며 비용 0이나 제품 TCO로 환산하지 않는다.
