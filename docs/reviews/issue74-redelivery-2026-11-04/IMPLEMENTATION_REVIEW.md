# 승인 거부 수정 구현 검토와 처분

[#107](https://github.com/chonamdoo/agentFlow/pull/107)의 구현 HEAD는 `9d043f03f3560cac6470157b6fc3ba5dd25ca1c6`다. 이 문서는 검증 자료 PR #106에 추가하는 구현 후속 기록이며 최초 archive는 변경하지 않는다.

실제 Fable 5.1(`claude-fable-5-1`, Claude 구독 OAuth)의 읽기 전용 재검토를 완료했다. 모델은 제품 실행 경로에서 새 반례를 찾지 못했고 아래 두 finding을 제시했다. 이 재검토는 최초 수정 `a1669fd` 시점의 실행 제어 흐름을 읽었으며, 테스트 대조군과 메시지는 이후 부모가 보강했다. Fable은 테스트를 실행하지 않았다.

| finding | 실제 처분 | 최종 근거 |
|---|---|---|
| verify 대조군의 가짜 commit/profile 때문에 실제 실행 대조가 성립하지 않을 수 있음 | 유효한 Git commit을 사용하고, fixture에 profile 사본이 없을 때 반환되는 `observed.verify=profile_copy_invalid`를 대조. 거부 응답에는 verify/review 관측 키가 없어야 함도 단언 | 최종 관련 black-box 24개 통과. 기존 main에서는 신규 거부 경계 10조건 중 8조건 실패/2조건 통과. 실제 gate/provider 검증으로 주장하지 않음 |
| 승인 거부 호출도 명시한 `--clear-stale-lock` 복구는 수행하므로 “no action applied”가 넓음 | 메시지를 `approval and step execution skipped`로 한정. 복구 기록은 남고 거부된 승인·takeover·step은 적용되지 않는 조합 테스트 추가 | lock 제거와 ws.lock_cleared 1건, 승인/회전/edge 추가 0을 실제 CLI로 확인 |

musl release build, fmt, clippy, 관련 pytest 24개를 최종 코드에서 확인했다. 최초 제어 흐름 수정에서 Rust workspace 355개가 통과했고, 마지막 메시지 보강 후 af-cli 58개도 다시 통과했다(58개는 355개의 일부이며 합산하지 않는다). GitHub Actions는 조회 시 실행 기록이 없어 CI 통과로 표기하지 않는다.

수정한 것은 활성 run의 승인 거부 후 실행 경계다. stable command/action receipt·원래 결과 조회·Unknown 복구·managed 자동 재전달은 여전히 미구현이다. 런타임 통합·배포·동결 treatment 변경은 하지 않았다.

아래는 모델 응답 원문이다. 당시 테스트에 대한 지적은 위 처분과 함께 읽는다. 전체 모델 stream은 배포하지 않으며 공개 metadata·최종 테스트 결과·실제 명령은 [검증 기록](approval-fix-validation.json)에 보존한다.

---

## 전제

읽기 도구만 사용했고 어떤 테스트도 실행하지 않았습니다. 아래는 전부 코드 추론이며 실행 근거는 없습니다. `/workspace/reviews/issue74-approval-validation/diff.patch`는 작업 디렉터리 밖이라 읽기 도구가 거부했습니다. 대신 작업 트리의 수정 상태인 `crates/af-cli/src/lifecycle.rs`, 설계 §6, `tests/test_approval.py`를 직접 대조했습니다.

## 호출 흐름 대조 결과

`continue_cmd`의 순서는 관측 → collect → orphan 정리 → 승인 검증 → take-over → advance → verify → review → `run.blocked` CAS입니다. 거부 플래그는 take-over, advance, verify job, review job 네 곳을 모두 막습니다. 해당 위치는 `crates/af-cli/src/lifecycle.rs:1067`, `:1096`, `:1120`, `:1212`입니다. 승인 검증이 collect 뒤, 회전 앞에 있어 설계 §6의 "승인 검증이 회전보다 먼저" 조건을 만족합니다. 거부 시에도 `status_json`과 `approval_command`는 `lifecycle.rs:1333`에서 최신 ledger로 다시 계산되어 보존됩니다. revision cap 토큰은 `revision_ack_due`가 현재 Decision이 `revision_cap`일 때만 값을 주므로 다른 상태에서 오용될 경로는 없습니다. 거부 후 `run.blocked`가 추가될 수 있으나 이는 Decision 기록이며 설계 §6이 허용하는 범주입니다. 제품 코드에서 불변식을 깨는 counterexample은 찾지 못했습니다.

## Finding 1 (중, 테스트): verify 변형의 대조 절반이 fixture에서 성립하지 않을 가능성이 높음

`tests/test_approval.py:182`의 `test_refused_approval_does_not_start_controller_jobs[verify]`는 거부 뒤 `run.cont()`를 호출하고 `evidence.verify`가 생기길 기대합니다. 코드 추론으로는 생기지 않습니다.

- fixture repo는 `install --ci`로 git을 pin하므로 `ctl`이 존재합니다. 같은 fixture에서 review job이 `AT_REVIEW`에 도달하는 기존 테스트가 이를 뒷받침합니다.
- 따라서 `lifecycle.rs:1146`이 `verify::run`을 부르고, `verify.rs:2446`이 `rev-parse --verify <sha>^{tree}`를 실행합니다. sha는 `ledger_fixture.py:30`의 가짜 값 `"a"*40`이라 git이 실패하고 함수는 rc 1로 반환합니다. 아무것도 append되지 않습니다.
- 저장소 자체의 기존 기대가 이를 확인합니다. `tests/test_revision.py:284`는 같은 fixture 경로에서 `cont()` 뒤 replay 최종 Decision이 여전히 `verify`임을 단언합니다.

결과적으로 거부 절반은 통과해도 대조 절반에서 테스트가 실패할 가능성이 높습니다. 더 중요한 점은, 대조가 성립하지 않으면 "거부가 verify를 막았다"와 "이 fixture에서는 어차피 verify가 돌지 않는다"를 구분할 수 없다는 것입니다. review 변형은 pool이 비어 `unavailable` fact가 append되므로 대조가 성립합니다.

최소 수정안은 두 가지입니다. 작은 쪽은 ledger 대조를 review 변형에만 두고 verify 변형은 거부 보고의 `observed`에 `verify` 키가 없음만 단언하는 것입니다. 올바른 쪽은 verify 변형을 `tests/test_review_loop.py:515`처럼 `verify_helpers`의 실제 run으로 옮겨 `evidence.verify`가 실제로 생기는 조건에서 거부와 대조를 비교하는 것입니다.

## Finding 2 (저, 경계 메시지): `--clear-stale-lock`은 승인 검증 전에 적용됨

재현 조건은 `af continue --worktree int-<run> --take-over --clear-stale-lock --approve <무효 토큰>`입니다. `lifecycle.rs:985`에서 `index.lock` unlink와 `ws.lock_cleared` append가 일어난 뒤, `:1019`에서 거부가 판정되고 `:1367`의 stderr는 "no approval or action applied"라고 말합니다. 설계 §6은 "복구 기록은 남을 수 있다"고 명시하므로 불변식 위반은 아닙니다. 다만 같은 호출에서 `--take-over`는 막히고 lock 제거는 적용되는 비대칭이 있고, 메시지가 그 조합에서는 사실과 다릅니다. 최소 수정안은 `:984`부터 `:995`의 블록을 승인 블록 뒤로 옮기고 거부 시 건너뛰는 것, 또는 메시지에서 "action"의 범위를 승인 종속 action으로 한정하는 것입니다. 기존 `test_approval.py`는 이 조합을 다루지 않습니다.

## 확인한 비발견 사항

- 이미 적용된 토큰의 재전달은 Decision이 `leader_status_drift`가 아니므로 rc 2가 됩니다. 설계 §6이 멱등성 미구현을 명시하므로 그대로 둡니다.
- `test_refused_approval_never_executes_a_new_action`의 네 변형은 코드 추론상 모두 성립합니다. 거부 호출에서 관측이 바뀔 요소가 없어 ledger 바이트 동일 단언도 유지됩니다.
- 유효 승인과 take-over 조합은 ack 뒤 회전만 하고 advance를 건너뜁니다. `test_valid_approval_can_still_take_over_the_reported_worktree`의 단언과 일치합니다.

## 최종 판단

제품 수정은 명시된 불변식을 코드 추론상 만족하며, 거부 토큰이 승인·회전·advance·verify·review·done 효과를 만드는 경로는 찾지 못했습니다. 다만 `test_approval.py:182`의 verify 변형은 실행 시 대조 절반에서 실패할 가능성이 높아 머지 전 수정 또는 실측 확인이 필요합니다. Finding 2는 선택 사항입니다. 판정은 "테스트 수정 후 승인"입니다.