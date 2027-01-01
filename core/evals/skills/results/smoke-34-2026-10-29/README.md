# §34 스모크 (2026-10-29) — 판정 없음

§34(재작업 사유 전달, PR #38) 머지 뒤 on arm만, 개발 코퍼스(봉인 아님) S1–S4 × 2과제, 실 reviewer(Claude + 구독 Codex), on 완료 = `run.done`. 목적은 "on이 review rework에서 멈추지 않고 끝까지 가는가" 확인 하나다(가설 판정 없음).

| | Stage C 탐색(§34 전, 봉인 v1) | 이 스모크(§34 후, dev) |
|---|---|---|
| `request-changes` 뒤 `done` 회복 | 0/9 | 3/3 |
| on 완료(`run.done`) | 30/40 | 8/8(전부 세션 안) |
| 성공(oracle) | — | 7/8 |

- 회복 3건: Codex 거절 2·Claude 거절 1 → 작업자가 Rework reasons를 받아 수정 → 두 번째 review 둘 다 approve.
- 거짓 완료 1건(`s4-timesheet`): 작업자가 frozen 파일 제약으로 수정을 일부 경로에만 적용하고 "Decision for you"로 남겼는데 두 reviewer가 approve → `done`. §34와 무관; "작업자가 열린 결정을 남긴 채 done" 경로는 별도 검토 항목.
- 비용 $7.13(8 run, reviewer 포함). 표본이 작아 비율 비교는 참고용.

파일: `results.jsonl`·`plan.json`(dev 코퍼스라 과제 id 공개 가능), `af.sha256`.
