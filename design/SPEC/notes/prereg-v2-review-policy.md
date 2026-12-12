# PREREG v2: 결과 기반 리뷰 정책 측정 사전 등록 (Issue #691 Stage 2)

- **상태**: 고정(결과 열람 전 사전 등록), **소유자 결정 대기 항목 명시**
- **범위**: 결과 기반 리뷰 정책의 측정 기반(표본 추출, 신뢰구간 보고, 소유자 평문 판정 스키마, 크기 층화 B-3 기준선 확립)
- **명시적 비목표(HOLD)**: **리뷰 바닥 완화(`single` 완화 및 자동 완화)는 이번 범위 밖이며 무기한 보류(HOLD)한다.**
  - `GateMode::Shadow`는 판정과 지표를 기록만 하며 병합 결정·자격을 변경하지 않는다.
  - 리뷰 바닥 완화를 추후 검토하려면 (1) `design/SPEC/CONTRACTS.md` §15.2 개정(`IMPLEMENTER-GUIDE.md` §8), (2) `design/model/src/bin/review_gate_model.rs`의 "같은 프로바이더 리뷰 2회" 및 "run 쪼개기" 변이 반례 0건 증명, (3) 소유자 명시 승인이 모두 선행돼야 한다.

---

## 1. 배경 및 기준 이력 요약 (`origin/main@62b1a877d`, 모델 호출 0)

- 관측 구간: 2026-11-19 ~ 2026-12-10(21.3일), first-parent 커밋 998건, 작성자 1명.
- 되돌림(`revert`) 커밋은 0건이므로 revert 기반 단독 지표는 사용할 수 없다.
- 제목이 `fix`로 시작하는 first-parent 커밋은 130건이며, 병합 커밋 685건 중 401건이 안쪽 커밋에 `fix` 제목을 포함하므로 first-parent 제목만 보면 라벨이 누락된다.
- SZZ `fix`-원인 쌍 기준 수정 지연: p50 1.68일, p90 6.26일, 7일 이내 수정 비율 91.3%.
- 크기 신호 편향: 줄 수 비례 무작위 귀속 비교 기준(null)의 재현율이 `0.88 [0.80, 0.95]`로 관측 크기 규칙(`0.69 [0.59, 0.78]`)보다 높고, 수정 밀도도 100–499줄 커밋 `12.7/kLOC` 대비 10,000줄 이상 `2.5/kLOC`로 낮아져 "큰 변경이 줄당 더 위험하다"는 근거가 없다.
- 예비 실측 14일 후속 수정률: `<= 949 LOC` 층 `0.24` (`2400 bps`), 전체 `0.46` (`4600 bps`). 단, 라벨 정확도 검증은 소유자 판정 전이므로 `[미확인]` 잠정치로 취급한다.

---

## 2. 표본 설계 (Commit-Level Stratified Sampling)

1. **추출 단위**: first-parent 커밋 단위(로직 변경 줄 수 `> 0`인 커밋 대상).
   - 제외 경로(라벨 산출 제외): `.md`, `.json`, `.yaml`, `.yml`, `.toml`, `.lock`, `.txt`, 테스트 경로(`tests/`, `*_test.rs`, `*.test.ts(x)`, `*.spec.ts(x)`).
   - 병합 안쪽 커밋 SZZ는 브랜치 내부 리뷰 수정을 사후 수정으로 과대 귀속할 수 있으므로 상한(upper bound)으로 병렬 보고한다.
2. **양성·음성 표본 크기**:
   - **양성(후속 수정 귀속) 30건 + 음성(미귀속) 30건 = 총 60건**.
   - 양성·음성 각 30건은 무작위 시드 고정 추출(`af-review-gate attribute --seed <N>`)로 재현 가능하게 뽑는다.
3. **크기 층(Size Strata) 분리 보고**:
   - `small`: 변경량 `<= 949 LOC`
   - `large`: 변경량 `> 949 LOC`
   - 표본 추출 비율과 정밀도·재현율·후속 수정률·null 비교 기준은 전체 합산과 함께 **`small` (`<= 949 LOC`) / `large` (`> 949 LOC`) 두 층별로 반드시 분리 보고**한다.

---

## 3. 신뢰구간 보고 규약 (Wilson 95% CI + Fix-Cluster Bootstrap CI)

1. **Wilson 95% 신뢰구간**:
   - 각 비율 지표(양성 정밀도, 음성 정확도, 층별 14일 후속 수정률)에 대해 Wilson score 95% CI를 산출해 함께 기재한다.
2. **Fix 커밋 군집 부트스트랩 95% 신뢰구간 (Fix-Cluster Bootstrap CI)**:
   - 단일 `fix` 커밋이 10–30개 파일과 다수의 원인 커밋을 한꺼번에 수정하는 군집 구조 때문에, 독립 이항 가정을 쓰는 Wilson 구간은 실제 불확실성보다 좁게 추정된다.
   - 따라서 모든 비율 지표는 **`fix` 커밋 SHA를 군집(cluster) 단위로 리샘플링하는 비모수 부트스트랩 95% CI**(`B >= 2,000` 반복, 고정 시드, 2.5%–97.5% 백분위수)를 Wilson 95% CI 옆에 나란히 보고한다.
   - 의사결정 기준(하한·상한 통과 여부)은 Wilson 구간이 아니라 더 보수적인 **fix-cluster bootstrap CI**를 기준으로 판정한다.

---

## 4. 소유자 판정용 평문 한국어 동작 요약 스키마

소유자가 소스 diff를 직접 읽지 않고도 실제 결함 여부를 판정할 수 있도록, 표본 60건 각각에 대해 **"어떤 동작이 어떻게 잘못됐고 어떻게 고쳤나"**를 쉬운 한국어로 정리한 카드를 첨부한다.

### 4.1 필수 스키마 (JSONL 레코드 1건 = 표본 1건)

```json
{
  "schema": "af-review-gate.prereg-v2-sample/1",
  "sample_id": "PREREG2-POS-001",
  "commit_sha": "<40-hex>",
  "size_stratum": "small",
  "diff_loc": 142,
  "szz_label": "positive",
  "szz_source": "title_fix",
  "fix_cluster_sha": "<40-hex-or-null>",
  "fix_lag_days": 1.4,
  "behavior_summary": {
    "affected_behavior": "어떤 사용자 기능이나 시스템 동작을 다루는 변경인지 평문 한국어로 1~2문장",
    "what_went_wrong": "어떤 조건에서 무엇이 어떻게 잘못 동작했는지 평문 한국어로 1~2문장 (음성 표본은 '후속 수정 없음')",
    "how_it_was_fixed": "후속 변경에서 동작을 어떻게 고쳤는지 평문 한국어로 1~2문장 (음성 표본은 '해당 없음')"
  },
  "owner_verdict": null,
  "owner_notes": ""
}
```

### 4.2 작성 및 판정 규칙

- `behavior_summary` 작성 시 파일 경로, 내부 심볼명, diff 줄 번호를 나열하지 않고 **관측 가능한 동작 변화**만 적는다.
- 작성자·리뷰어·에이전트는 `owner_verdict`를 미리 채우지 않는다(소유자 직접 기입 전용).
- `owner_verdict` 허용 값:
  - `true_defect`: 실제 결함이 있었고 후속 수정이 그 결함을 고침
  - `false_positive`: SZZ가 묶었지만 실제 결함 수정이 아님(리팩터링, 문구, 기능 추가, 묶음 잡음 등)
  - `non_reviewable_escape`: 당시 diff 리뷰로는 발견할 수 없는 외부 환경·계약 변화
  - `unclear`: 동작 요약만으로 판정 불가(별도 확인 필요)
- 라벨 정확도는 소유자가 60건 판정을 완료한 뒤에만 확정치로 기록한다. 완료 전 수치는 `[미확인]`으로 표시한다.

---

## 5. 소유자 결정 대기 항목 (Explicit Owner Decision Placeholders)

아래 항목은 구현이 임의로 고정하지 않으며, 소유자 확정 전까지 보수적 안전 기본값(fail-closed)만 유지한다.

| 항목 | 의미 | 참고 수치 / 제약 | 소유자 확정 값 |
|---|---|---|---|
| `k` (오판 비용 비율) | 결함 놓침 1건 = 오경보 `k`건 | PREREG v2 결과 해석 및 분류기 효용 기준 | `[TBD: 소유자 확정 대기]` |
| `breaker.small_followup.min_samples` | `<= 949 LOC` 층 B-3 최소 표본 수 | `n=20`: 정상 오작동 13% · +10%p 미탐 59% / `n=100`: 정상 오작동 2% · +20%p 탐지 98% | `[TBD: 소유자 확정 대기]` (코드 기본값 `100`) |
| `breaker.large_followup.min_samples` | `> 949 LOC` 층 B-3 최소 표본 수 | 표본 부족 시 완화 금지(fail-closed) | `[TBD: 소유자 확정 대기]` (코드 기본값 `100`) |
| `breaker.small_followup.delta_bps` | `<= 949 LOC` 층 허용 여유 폭(bps) | 기준선 + 여유 폭 초과 시 차단기 Open | `[TBD: 소유자 확정 대기]` (코드 기본값 `1000`) |
| `breaker.large_followup.delta_bps` | `> 949 LOC` 층 허용 여유 폭(bps) | 기준선 + 여유 폭 초과 시 차단기 Open | `[TBD: 소유자 확정 대기]` (코드 기본값 `1000`) |
| `breaker.small_followup.baseline_bps` | `<= 949 LOC` 층 기준선(bps) | 예비 실측 `2400 bps` (소유자 라벨 검증 후 확정) | `[TBD: 소유자 확정 대기]` |
| `breaker.large_followup.baseline_bps` | `> 949 LOC` 층 기준선(bps) | 예비 실측 전체 `4600 bps` (소유자 라벨 검증 후 확정) | `[TBD: 소유자 확정 대기]` |
| `mode` 강제 전환(`Enforce`) 여부 | 섀도 관측에서 강제 모드 전환 | **이 이슈 범위 밖 — 별도 설계 변경 이슈로 결정** | `[HOLD: 별도 설계 변경 이슈]` |

---

## 6. 측정 무결성 및 조작 대응 불변식

1. **자기 신고 금지**: `followup_fix_within_14d`는 `--origin fixes:<run>` 같은 작성자/에이전트 자기 신고로 채우지 않고, 제어기가 `af-review-gate shadow-link`(`attribute_repo` SZZ 귀속)로 결정론적 계산해 기록한다.
2. **차단기 단방향성**: B-3 차단기는 `GateMode`를 자동으로 전환하지 않으며 자격(`Auto` -> `HumanOnly`)을 조이는 방향으로만 동작한다. 표본 부족 상태는 어떤 완화도 허용하지 않는다(fail-closed).
3. **에이전트 조작 6종 대응**:
   - **run/PR 쪼개기**: 크기 층화 보고 + `small` 층 독립 B-3 감시 + 추후 `review_gate_model` 변이 검증 전까지 `single` 완화 보류.
   - **결과 연결 생략**: 제어기 측 `shadow-link` 산출 강제(자기 신고 경로 제거).
   - **결함 줄 우회 수정**: SZZ 상한(병합 안쪽 커밋 포함)과 소유자 표본 감사 병행.
   - **7일 밖 수정 지연**: B-3 기본 창을 14일로 유지하고 7일 null 창과 분리 집계.
   - **라벨 제외 확장자 이전**: `policy_paths`·`human_required_globs` 고정 하한 유지(위험 예측기가 아닌 고정 하한).
   - **같은 프로바이더 리뷰 2회**: `ShadowEvalRecord.same_provider_duplicate` 상시 기록 + `review_gate_model.rs` 불변식 `I10` 및 변이 `mut10`으로 반례 검출 강제(`ADR-0033` §4.4).
4. **리뷰 바닥 완화 보류 재확인**: 본 사전 등록 문서는 측정과 보정 기반의 규범만 고정한다. 리뷰 바닥 `single` 완화, run 크기 강제 상한, 사람 0명 병합, 모델 분류기는 모두 범위 밖(HOLD)이다.
