# Stage C 탐색 실행 (2026-10-29) — 확증 아님

설계 §17 Stage C 사전등록(1차 가설 (a′)(b′)(c)(d′))대로 봉인 코퍼스 v1(S1–S4 × 10과제 × 3 arm, 120 run)과 S5 웹(lumi-web)을 돌렸다. **이 결과는 확증 판정으로 쓰지 않는다**(사용자 결정 2026-10-29): on arm이 측정 중 제품 결함(review `request-changes` 사유가 rework render에 전달되지 않음, 설계 §34)을 드러냈고, 설계 동결 전 실행이었다. 봉인 코퍼스 v1은 이 실행으로 소진됐다 — 확증은 설계 동결 뒤 새 봉인 코퍼스로 한다.

S5는 27 run 계획 중 4 run 뒤 중단했다(남은 비용 약 $200·9시간 추정이 승인 범위를 넘음). 그래서 S5 triple은 1개(rep 0)뿐이고 (d′)는 1과제 1쌍이라 판정력이 없다.

| 가설 | 판정 | 추정 [95% CI] |
|---|---|---|
| (a′) 준수 비열등 on−native | inconclusive | −2.4%p [−15.3, +10.1] |
| (b′) 성공 비열등 on−native | pass | +2.4%p [−6.6, +12.5] |
| (c) false complete | pass | on 2 · native 4 · off 2 |
| (d′) S5 토큰비 on/native | fail (n=1) | 2.29 |
| overall | fail (탐색) | |

- 규칙 준수(규칙 전부 지킴): on 37/40 · native 38/40 · off 0/40 — 스킬 효과는 크고, on과 native는 같다.
- on 미완료 10/40(완료 30): 미완료 중 다수가 reviewer `request-changes` 뒤 rework에서 작업자가 사유를 못 보고 멈춤(§34). reviewer 판정: Claude request-changes 4/41, Codex 13/41.
- 비용: on의 usd 중앙값이 native의 약 1.7–2.8배(stratum별 `strata.*.usd_median`), reviewer 비용 중앙 $0.16–0.44/run 포함.
- 총 비용 $117.4(봉인 $86 + S5 $31).

파일: `report.json`(`stage_c_report.py` 출력, 집계만 — 과제 원문·과제 id·규칙 판정 상세는 비공개 저장소), `af.sha256`(동결 af 바이너리).
