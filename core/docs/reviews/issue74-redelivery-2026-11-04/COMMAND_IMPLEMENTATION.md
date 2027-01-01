# #74 로컬 구현 — 승인·takeover 한 건의 durable receipt

2026-11-04 사용자 지시에 따라 원격 작업 없이 구현·검증했다. 제품 코드 기준은 `ecb20a9d37cabe8b5adad6296c999bd85e1d2f58`다. 기존 승인 거부 수정과 최초 검증 자료는 로컬 main에 먼저 병합했다. 아래 기능은 명시적으로 선택하는 새 경로이며, 기존 whole-continue의 자동 재전달을 활성화하지 않는다.

## 구현한 경계

지원 action은 **승인 fact 한 건**(leader status 또는 revision cap)과 **attempt 회전 한 건**이다. 회전의 `attempt.reserved`·새 `cost.call` 및 `command.applied`가 한 번의 ledger 교체로 확정된다. 승인도 승인 fact와 receipt를 같은 교체로 쓴다. 승인 뒤 graph 전진·verify·review·done을 추가 실행하지 않는다. 과거 host 호출의 passive 수집은 별도 관측이며 다음 action 실행이 아니다.

```sh
af continue --command-schema
af continue --inspect-action takeover --worktree int-<run>
af continue --command request.json --worktree int-<run>
af continue --resolve-command <command-uuidv7> --worktree int-<run>
```

요청은 schema 1의 `command_id`, `expected`(inspect가 반환한 ActionRef), `action`을 담는다. action은 `{"kind":"takeover"}` 또는 `{"kind":"approve","token":"<현재 64자리 token>"}`뿐이다. JSON의 actor·shell·추가 키는 거부하며 principal은 기존 run/host 경로에서 유도한다. 입력 상한은 32 KiB다. UUID의 시간 정렬은 권한 증거가 아니다. 이 동기 API에서는 명령 한 건이 dispatch 한 건이며 외부 job/workflow/operation identity를 대신하지 않는다.

ActionRef는 run·원래 head·invocation·attempt·action 종류·입력 digest를 결속한다. 최초 적용은 관측/collect 뒤에도 원래 ActionRef가 맞고 현재 권한·승인 token이 유효할 때만 허용한다. 관측 때문에 head가 바뀌어도 보수적으로 Superseded가 될 수 있다. 이는 미접수이므로 호출자가 상태를 다시 확인해 새 action을 결정한다. 명령 ID의 durable 결속은 effect+receipt commit에서 생기며 거부된 요청을 접수됐다고 보고하지 않는다.

| 결과 | 실제 의미 |
|---|---|
| Applied | 동일 run·ID·payload의 원래 receipt. 재전달은 revision/새 관측 전에 조회하며 같은 실행 응답 바이트를 반환 |
| NotStarted | 조회 시 이 run에 receipt 없음. 다음 action을 대신 실행하지 않음 |
| Conflict | 이미 확정된 ID가 다른 payload를 이름. 새 효과 없음 |
| Superseded | 원래 action/head가 바뀜. 다음 action 실행 없음 |
| Rejected | 잘못된 principal/token/kit/selector 또는 관측 중 runtime 교체. action 적용 없음 |
| Unknown | 원장 읽기·저장·durability 불명 또는 receipt/effect 결속 손상. 성공이나 재실행 가능으로 승격하지 않음 |

외부 효과를 포함한 장기 intent/InFlight는 구현하지 않았다. response cache를 ledger 밖에 추가하지 않았고, 승인 token 원문도 원장에 남기지 않는다. 새 record를 모르는 옛 kit으로 새 원장을 재개하면 안 된다.

## 실패·소유권 경계

- batch는 파일 fsync → rename → directory fsync를 사용한다. rename 뒤 오류는 canonical path를 fresh reopen해 조회하고, durability를 확인하지 못하면 Unknown이다. SIGKILL과 fsync 오류 seam은 전원 상실 시험이 아니다.
- receipt 조회는 효과의 연속 seq·원래 head/action·nonce digest·task·attempt·principal을 원장과 대조한다. hash chain을 정상으로 다시 봉합한 변형도 별도 결속 검사로 거부한다. `af replay`가 통과해도 receipt가 맞다는 뜻은 아니다.
- 관측을 위해 lock을 놓은 뒤 canonical run 경로를 다시 열고, lock을 잡은 뒤에도 경로를 다시 열어 `(dev,ino)`를 확인한다. 교체됐다면 옛 directory와 교체본 모두에 action을 쓰지 않는다. 실제 교체 fixture에서 옛 handle에 성공을 쓰던 반례를 먼저 재현한 뒤 수정했다.
- takeover 실행 응답은 기존 hook 접두어를 제공한다. hook은 `--command` 의도와 원장의 실제 receipt/effect를 확인하고 최신 attempt/nonce까지 검사한다. 응답 유실 뒤 재전달로도 bind하며, 위조 marker와 오래된 receipt로 다음 attempt를 bind할 수 없다. 조회 응답은 binding hint를 내지 않는다. Claude/Codex 이벤트 fixture를 사용했으며 실제 호스트 인증 통합 측정으로 주장하지 않는다.

## 독립 검토와 검증

실제 관측 모델 `claude-fable-5-1`의 읽기 전용 검토를 두 차례 받았다. 최초에는 hook 결속 누락과 결정적 거부/Unknown 분류 문제가 발견됐고, 실제 재현과 수정 후 후속 검토에서 두 건의 해소를 확인했다. 후속의 lock 직후 canonical identity 재검사 지적도 반영했다. 모델은 테스트를 실행하지 않았으며 최종 실행 검증은 아래 실제 CLI guard다.

- [최초 검토 원문](FABLE_COMMAND_REVIEW.md), [후속 검토 원문](FABLE_COMMAND_FOLLOWUP.md)
- [실행 명령·환경·결과·artifact hash](command-validation.json)
- Python 최소 지원 버전 3.11의 집중 guard: ACK 유실·동시 동일/다른 ID·정상 새 명령·run 격리·현재 principal·schema·SIGKILL·rename 오류·유효 hash 변형·hook bind·runtime 교체를 포함한다.
- Rust workspace, 최종 af-cli, fmt/clippy, musl build, cargo-deny, v1 왕복, npm 설치를 로컬에서 검사한다. 판정과 실행 SHA는 metadata에 분리한다.
- 설치 smoke의 review 완료 guard는 현재 환경에서 `gate_unavailable`로 실패했다. 이전 바이너리에서도 동일 실패를 재현했고 커널 probe는 Landlock `ENOSYS`였다. 전체 sandbox/모델 작업 성공으로 보고하지 않는다. Mac 실행·전원 상실·HA·외부 효과·장기 TCO도 미검증이다.

이 기능을 근거로 runtime A/C의 제품 전체 우위를 결정하지 않는다. managed writer enrollment, 일반 Wake/취소/외부 효과의 resolve, 자동 배포는 남아 있다. 다음 작업으로 로컬 CI runner를 통합했으며, 2026-12-02 전까지 원격 GitHub 작업은 하지 않는다.
