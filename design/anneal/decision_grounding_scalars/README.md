# decision_grounding_scalars 형식 검증 (Class B)

`google/anneal`(Lean 4)로 `server-rs/crates/af-desk-server/src/decision_grounding_scalars.rs`의 스칼라 판정 4개를 증명한다. 하네스 고정값(anneal 커밋·Lean·Rust 툴체인)은 `design/anneal/README.md`와 `tools/check-anneal.sh`를 따른다. 운영 코드는 한 줄도 복제하지 않고 `request.json`이 원본을 직접 가리킨다(`scope: crate`).

## 실행 방법

```bash
bash tools/check-anneal.sh design/anneal/decision_grounding_scalars/request.json
```

macOS에서는 Lima VM `af-anneal`이 자동으로 뜬다. 첫 실행은 툴체인을 받느라 오래 걸리고 이후에는 30초 안팎이다. 통과하면 `Anneal Receipt v3: crate_verified`, `taint: untainted`, `scope: crate (4 selected body(s) …)`가 출력된다. 끝나면 `limactl stop af-anneal`로 VM을 끈다.

## 증명 대상 (`Spec.specs`)

`BitVec 64`와 `Bool` 입력 전체에 대해 다음을 증명한다.

1. 크레이트의 모든 본문 4개가 `BodyVerified`다(미정의 동작 없음, 종료 보장).
2. `classify_line_range`는 `line_count < line`이거나 `has_line_end && line_count < line_end`이면 `GROUNDING_LINE_OUT_OF_RANGE`(1), 아니면 `GROUNDING_OK`(0)를 반환한다.
3. `fence_closes`는 `open_is_backtick == close_is_backtick && open_len <= close_len`일 때만 참이다.
4. `admit_grounding_file`은 캐시되어 있으면 `FILE_ADMIT_CACHED`(1), 캐시가 없고 `distinct_files_checked >= 32`이면 `FILE_ADMIT_SKIP`(2), 그 밖에는 `FILE_ADMIT_CHECK`(0)를 반환한다.
5. `admit_genui_block`은 `blocks_kept < 8 && bytes_kept + block_bytes <= 262144`일 때만 참이다. 합은 수학적 합이며 감김(wraparound)이 없다. 실제 코드는 뺄셈 형태(`bytes_kept <= 262144 - block_bytes`)이고, 증명이 두 식의 동치를 보인다.

## 변이 확인

임시 복사본에서 상수·비교를 하나씩 바꾸면 증명이 깨진다(`32→33`, `>=`→`>`, `<=`→`<`). 운영 코드와 증명이 어긋나면 `symProgRunPaths` 경로 구조가 달라져 `Proof.lean`이 컴파일되지 않는다.

## Anneal 한계

`fence_closes`의 `bool == bool`은 추상 해석기(`autoVerifyAcyclic`)가 지원하지 않는다. 그래서 `body_1`만 기호 실행 경로(`symProgRunPaths_entry_behavior`)로 `BodyVerified`를 직접 증명한다. Rust 코드 변경은 필요 없다.

## Class B 비활성화·Unship (`ADR-0002 §2.3`)

- 로컬 게이트 건너뛰기: `AFDESK_B_OFF=1 bash tools/check-anneal.sh …`
- Unship 조건: Actions가 복구되어 Rust 형식 검증이 자동 게이트로 돌거나, 이 스칼라 판정이 `af` 코어 크레이트로 흡수되면 `design/anneal/decision_grounding_scalars/`를 한 커밋으로 삭제한다. `decision_grounding_scalars.rs` 자체는 Class A로 남는다.
