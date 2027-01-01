> 게시자 안내: 아래는 최초 Fable 응답 원문이다. **F-2의 “응답만 수정” 권고와 principal 관련 서술은 [후속 검토](FABLE_FOLLOWUP.md)에서 정정됐다.** 현재 처분은 [최종 제안](FINAL_RECOMMENDATION.md)을 따른다. 안내문 없는 원문은 추가 archive의 `fable/retry-2101/report.md`에 보존돼 있다.

---

코드·원시 기록 대조와 4개 허용 명령 실행을 마쳤습니다. 승인 경계(`--approve`) 코드 경로까지 확인했으므로 이제 최종 보고서를 작성합니다.

# agentFlow #74 Fable 5.1 독립 검토 보고 (2026-11-04)

요청 모델은 Fable 5.1이며 실제 모델은 부모가 CLI metadata로 확인한다. 제품·정본·동결·git·외부 쓰기는 하지 않았다. 쓰기는 `fable-independent-run/`과 세 검사기의 결과 파일뿐이다.

## 1. 결론과 capability별 처분

**결론.** Astra의 핵심 결론은 재현된다. 같은 논리 명령을 원시 재전달하면 현재 main의 `continue --take-over`와 일반 `continue` 모두 원래 결과를 돌려주지 않고 다음 효과를 만든다. 실제 Temporal 재시도도 같은 결과다. 다만 Astra가 고른 take-over 경계는 "호출마다 회전"이 제품 테스트로 고정된 계약이라, 반례라기보다 정의의 확인에 가깝다. 요청문이 지목한 승인 대기 경계(`--approve`)는 코드상 이미 효과 단일성을 갖고 있고 부족한 것은 응답 identity뿐이다. 이 차이는 최소 변경 범위를 바꾸므로 아래에 별도 finding과 추가 실험으로 적었다.

| capability | 처분 | 근거 수준 | Astra와의 차이 |
|---|---|---|---|
| 원래 command/action 조회 계약(§10.3a resolve_action) | **진행** | 실제 코드·실행 | 동의. 단, 경계별로 필요한 최소 변경이 다르다(아래 F-2) |
| 단순 `continue` 자동 재전달 연결 | **보류** | 실제 코드·실행 | 동의 |
| `--approve` 재전달 | **수정 후 진행 후보** | 코드 읽기 + 제품 테스트, 미실행 | Astra 미검토. 효과는 이미 1회, 응답이 Rejected와 구분 안 됨 |
| bounded local A | **조건부 진행** (같은 host 복구 허용 profile) | 실행 결과는 경계 하나 | 동의 |
| Temporal C | **조건부 진행** (HA/다중 host 필수 profile에서 비교) | devserver 1대, Python SDK | 동의. 승자 판정 없음 |
| 자체 분산 B | **보류** | 추가 근거 없음 | 동의 |

**profile 조건.** 같은 host·disk 복구를 기다릴 수 있으면 A를 contract prototype 수준으로 진행한다. 자동 host 이전·RTO가 필수면 C를 먼저 비교한다. 어느 쪽이든 이번 경계 문제는 전달기가 아니라 af 쪽 계약으로만 닫힌다. 이는 두 profile 모두에서 동일하다.

## 2. 재현된 finding과 증거

실행한 명령과 결과는 다음과 같다. 네 명령 모두 종료 코드 0이다.

| 명령 | 결과 |
|---|---|
| `harness.py --out fable-independent-run` | 9조건 분류가 `runs/local-1`, `astra-independent-run`과 9/9 동일 |
| `protocol_model.py` | 29 순차 + 4 지정 interleaving, assert 전부 통과 |
| `adversarial_raw_check.py` | 정상 trace 2/2 수용, 변형 12/12 거절 |
| `temporal/verify_raw.py` | normal 1회/ack-lost 2회 effect, 동일 activity·argv 확인 |

Fable 재실행 집계는 기존 20fixture·continue35·kill4·replay20과 별도다.

| Fable 재실행 | 수 |
|---|---|
| fixture | 9 |
| `af continue` 호출 | 16 |
| SIGKILL | 2 |
| `af replay` | 9 |
| `plan submit` | 2 |

**F-1. 같은 논리 명령의 원시 재전달은 효과를 반복한다.** severity는 managed 자동 재전달 capability에 대한 출시 차단급 gate이며 현행 대화형 CLI의 결함이 아니다. 조건은 성공 응답 유실 뒤 동일 argv 재전달이다. 고정 SHA 코드 위치와 원시 근거는 다음과 같다.

| 항목 | 위치·근거 |
|---|---|
| 회전 commit 지점 | `main/crates/af-cli/src/lifecycle.rs:1003-1031` attempt+1, 새 nonce, `supersedes_attempt` |
| 동시 호출만 보호 | `lifecycle.rs:794-804` `read_attempt` 비교. 순차 재전달은 새 attempt를 읽어 통과 |
| 제품 테스트가 계약으로 고정 | `main/tests/test_cli_lifecycle.py:523-525` 두 번째 take-over가 attempt 3을 만든다고 단언 |
| ack_loss 원시 결과 | `fable-independent-run/takeover-ack_loss/commands/010-delivery-1.stdout` appended [9,10,11], `015-delivery-2.stdout` appended [12,13,14]; 두 출력의 `continue_receipt` 줄은 바이트 동일 |
| kill_after | `takeover-kill_after/snapshots/after-first/ledger.jsonl` 9번째 기록이 attempt 2 reserved. 재전달 뒤 기록 12개, attempt [1,2,3] |
| plain-delayed | `plain-delayed/snapshots/after-plan-submit/view.json` edges 1 → final edges 2. 다음 action(work)을 원래 명령이 실행 |
| Temporal ack-lost | `temporal/case-ack-lost/temporal-artifacts/history.json` eventId 6 `attempt: 2`, lastFailure `SimulatedCompletionResponseLost`; attempt-1/2.json 둘 다 exit 0, ledger 6648→8385→10123 bytes |

최소 변경은 효과 fact 자체에 origin(command_id·payload digest)을 결속하는 것이다. `attempt.reserved`와 `edge.taken`은 단일 기록 CAS append(`store.rs:524-548`)로 쓰이므로, origin을 그 payload 안에 넣으면 별도 batch 없이 §10.3a의 "fact에 identity 결속"을 만족한다. 추천을 뒤집을 증거는 같은 ID·digest 재전달이 원래 `appended`·`binding_takeover`를 반환하고 attempt가 늘지 않는 실행 trace다.

**F-2. 승인 경계는 효과가 이미 1회이고 응답만 Rejected와 섞인다.** 이것은 코드 읽기와 제품 테스트에 근거하며 이번에 실행하지 않았다. `lifecycle.rs:1069-1092`는 토큰이 현재 Blocked(LeaderStatusDrift) 보고와 일치할 때만 `approval.leader_drift_ack`를 쓴다. ack가 기록되면 `af-core/src/next.rs:411-415`가 baseline을 그 보고로 바꿔 더 이상 blocked가 아니다. 같은 토큰을 재전달하면 `valid`가 false가 되어 `approval_refused`가 서고 `lifecycle.rs:1364-1370`에서 exit 2와 "refused; nothing recorded"를 낸다. `main/tests/test_approval.py:96-98`은 재전달 뒤 ack가 1건임을 단언하지만 종료 코드는 단언하지 않는다. 결과적으로 전달기는 "이미 적용됨"과 "잘못된 토큰"을 구분할 수 없다. `temporal/actual_retry.py:51-52`처럼 exit≠0을 non-retryable 실패로 매핑하는 adapter는 승인이 적용됐는데도 전달 실패로 끝난다. 이는 af의 false_block이 아니라 전달 계층의 contract 혼동이다. 최소 변경은 resolve 결과에 AlreadyApplied를 두고 승인 재전달에 원래 receipt를 돌려주는 것이다. 뒤집을 증거는 아래 추가 실험에서 재전달이 exit 0과 동일 ack 참조를 반환하는 경우다.

**F-3. take-over는 2기록 전이인데 open-tail 수선 대상이 아니다.** P2 설계 메모다. kill_after에서 attempt 2는 `attempt.reserved`만 남고 `cost.call`이 없다. 재전달은 이를 완성하지 않고 attempt 3을 연다. `interp.rs:1346-1358`의 수선은 `edge.taken`·`node.entered` 사이의 graph 전이에만 적용된다. `af replay`는 이 불완전 takeover를 `reproduced`로 통과시킨다. §10.3a의 다단계 origin 요구가 take-over에도 적용돼야 한다는 근거다.

**F-4. 기존 `continue_receipt`는 command receipt가 아니다.** `main.rs:262-288`은 exit 0이고 status_json이 있을 때만 schema·verb·run·exit를 붙이며 저장하지 않는다. 소비자는 `hook.rs:560-570`의 bind hook뿐이다. ack_loss의 두 전달이 바이트 동일한 receipt 줄을 냈으므로 전달 구분에 쓸 수 없다. Astra 정정과 일치한다.

**계약과 구현 대응.** `ActionRef`, `resolve_action`, `dispatch_id`, `command_id`, `CommandReceipt`는 `main/crates` 전체에서 0건이다. 미구현이 맞다. `ContinueOpts`(`lifecycle.rs:327-332`)는 run·worktree·approve·take-over·clear-stale-lock만 받는다. 정본 §21(`agent-flow-v2-design.md:989`)은 `af continue` 멱등성을 확인 대상으로 남겼으므로 이번 결과는 그 미결을 닫는 쪽 증거다.

**Temporal 동일 잣대.** 유실은 af exit 0 뒤 `ApplicationError` 발생이며 packet drop이나 worker kill이 아니다(`actual_retry.py:53-63`). history는 실패한 attempt 1을 별도 event로 남기지 않고 attempt 2의 lastFailure로만 보인다. 따라서 "Workflow Completed"는 전달 상태일 뿐이다. 이 점에서 로컬 재호출과 Temporal 재시도는 같은 등급의 증거다. devserver·Python SDK 1대이므로 HA·Rust SDK·production은 미검증이다.

**모델 검토.** `bound_origin`에 더 강한 순차 반례를 시도했다. A 접수 후 crash, B가 action 1 적용, A 재전달에 다른 payload까지 섞어도 Conflict가 Superseded보다 먼저 나와 효과 0이다. A·B가 둘 다 action 1에 pending인 채 교차해도 효과는 1회다. 모델 자체 가정 안에서는 깨지지 않았다. 다만 모델은 terminal/abort run, 권한·freshness 재검사, 진짜 동시 전달, Superseded 뒤 pending 항목 잔존, 다기록 전이의 record별 origin을 다루지 않는다. 실제 af의 `attempt.reserved`+`cost.call`은 모델의 "원자적 effect+receipt" 가정에 맞지 않으므로 F-3이 그 틈이다.

**판정기 검토.** `harness.py:192-210` oracle은 takeover 수·edge 수·run.done·leader 변화만 센다. `results.json`의 `false_block: false`와 `human_recovery_actions: 0`은 `harness.py:233,259,301`에 적힌 상수이며 측정값이 아니다. `same_stdout`·`same_response`는 기록만 하고 판정하지 않는다. `adversarial_raw_check.py`는 응답의 `appended`와 `binding_takeover`를 ledger delta에 결속하므로 count만의 oracle보다 강하다. 두 독립 검사기는 harness와 af를 import하지 않으며 hash 정규화가 실제 ledger에서 검증됐다. 주의할 점은 harness가 불안전 결과를 `expected`로 단언한다는 것이다. 제품이 멱등해지면 이 harness는 실패하므로 수용 gate로 재사용하려면 기대값을 뒤집어야 한다.

## 3. 미검증·제한·다음 실험

**새 finding이 없는 부분.** 로컬 9조건과 Temporal 2조건의 분류는 Astra와 동일하다. 모델 반례 2개의 처리도 동일하다. 12/12 변형 탐지도 재현된다.

**근거 수준 구분.**
- 실제 코드·실행: F-1, F-4, 정상 대조 통과, Temporal 재시도.
- 코드 읽기·제품 테스트만: F-2, F-3의 수선 범위.
- 모델만: bound_origin의 Superseded/Conflict, intent_unknown의 Unknown 보존.
- 의도된 미지원: stable command ID 인자, resolve_action, batch append.
- 미측정: outcome_false_complete(업무 oracle 없음), 비용(`cost.call` usd null 유지, 사람 조정 비용), macOS, 전원 상실, dirfsync 오류, HA·복원·인증.
- 이번에 확인 못 함: interp.rs/store.rs/next.rs가 두 SHA 사이 바이트 동일하다는 Astra 주장. git 실행이 허용 범위 밖이었다.

**세 오류 지표 분리.** contract_false_done은 모든 trace에서 0이고 허위 done 변형은 탐지됐다. outcome_false_complete는 null이다. false_block은 정상 대조와 새 명령 대조가 전진했으므로 이 fixture에서 관측되지 않았으나, F-2는 전달 계층에서 적용된 승인을 실패로 읽는 별도 유형이다. 정상 경로 차단은 없었다.

**선택 편향.** 모든 fixture가 CI principal, 모델 CLI 없음, Linux 단일 host다. take-over는 회전이 정의인 명령이라 중복을 가장 쉽게 보이는 선택이다. 승인 경계는 제외됐다. 이 선택은 제품을 실제보다 약하게 보이게 할 수 있다.

**가장 작은 추가 실험 1개.** 승인 재전달의 효과 수와 응답을 동시에 본다. 허용 명령 밖이므로 부모가 실행한다.

```python
# approve_redelivery_probe.py — harness.py 옆에 두고 실행: python approve_redelivery_probe.py <새 출력 경로>
import json, sys
from pathlib import Path
sys.path.insert(0, "/workspace/reviews/issue74-depth-20261104")
from harness import Case, dump, read_ledger

HOST = {"CLAUDECODE": "1"}  # main/tests/test_approval.py:21 과 같은 human principal

def main(out):
    c = Case(Path(out) / "approve-ack-loss").setup()
    (c.leader / "README.md").write_text("the user edits the leader\n")
    blocked = c.execute("drift-observe", c.continue_args, HOST)
    assert blocked.returncode == 2, blocked.stdout + blocked.stderr
    status = json.loads(next(l for l in blocked.stdout.splitlines()
                             if l.startswith("status_json: ")).split(": ", 1)[1])
    argv = status["approval_command"].split()[1:]
    c.snapshot("before-approve")
    c.event("dispatch", logical_command="approve-001", delivery=1)
    one = c.execute("approve-delivery-1", argv, HOST)
    c.snapshot("after-first")
    c.event("ack_missing", logical_command="approve-001", reason="response discarded after af exit")
    c.event("dispatch", logical_command="approve-001", delivery=2)
    two = c.execute("approve-delivery-2", argv, HOST)
    c.snapshot("after-retry")
    final = c.finish()
    acks = [r for r in read_ledger(c.ledger) if r["type"] == "approval.leader_drift_ack"]
    dump(c.root / "result.json", {"exit": [one.returncode, two.returncode], "ack_count": len(acks),
         "same_stdout": one.stdout == two.stdout, "delivery_2_stderr": two.stderr,
         "edges_after": len(final["edges"])})
    print(json.dumps({"exit": [one.returncode, two.returncode], "acks": len(acks)}))

if __name__ == "__main__":
    main(sys.argv[1])
```

기대 관측은 다음과 같다. 첫 전달 exit 0, ack 1건. 재전달 exit 2, stderr에 "the approval token does not approve the current report or revision cap (refused; nothing recorded)", ack는 여전히 1건, 재전달 stdout에 `continue_receipt` 없음. 이 관측이 나오면 F-2가 확정되고, 승인 경계의 최소 변경은 효과 dedupe가 아니라 AlreadyApplied 응답이다. 재전달이 exit 0에 동일 ack 참조를 돌려주면 F-2는 철회한다. Temporal 변형은 같은 argv를 `actual_retry.py` config에 넣으면 attempt 2가 non-retryable 실패로 끝날 것으로 예상하지만 이번 실험 범위에는 넣지 않는다.

**완료와 미완료.** 완료한 것은 소스·정정 복원, 실제 코드 대조, 허용 4명령 재실행, 원시 기록 독립 검사, 모델 반례 시도, 이 보고서다. 제품 구현·정본 반영·통합·배포·동결 변경은 하지 않았다. F-2 실행 검증은 부모의 추가 실험에 달려 있다.
