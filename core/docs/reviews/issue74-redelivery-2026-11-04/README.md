# Issue 74 redelivery evidence and independent review

최초 자료는 고정 main `76653a015ca33abbc706f0d6d2e417d46ed17531`에서 #74의 재개 명령 적용 → 성공 응답 유실 → 재전달 경계를 검증한 snapshot이다. 당시에는 제품 구현·정본·동결 treatment 변경이 없었다. 이후 로컬 구현은 아래 후속 문서로 구분한다.

**최종 제안:** 승인 거부 시 다음 action 적용을 막고 stable command/action 결속·원래 결과 조회 계약을 먼저 검증한다. 해당 계약 없는 managed 자동 재전달은 보류한다. Fable 후속 실행에서 승인 토큰을 거부하면서도 다음 action으로 전진하는 반례를 확인했다. A/C 런타임 승패를 판정한 실험은 아니다.

- [최종 제안·처분·실제 반영 범위](FINAL_RECOMMENDATION.md)
- [승인·takeover 단일 action receipt의 로컬 구현과 검증](COMMAND_IMPLEMENTATION.md) — 원래 결과 조회와 중복 방지는 이 두 action에 한정하며 whole-continue 자동 재전달은 보류
- [승인 거부 수정 구현 후속·Fable 검토 처분](IMPLEMENTATION_REVIEW.md) — [PR #107](https://github.com/chonamdoo/agentFlow/pull/107)의 당시 기록. 단일 action receipt는 위 로컬 구현 문서를 따른다
- [Fable 최초 원문](FABLE_REVIEW.md)과 [반례 재현 후 정정 원문](FABLE_FOLLOWUP.md) — 최초 F-2의 응답만 수정 권고는 철회됨
- [검증 보고서](REPORT.md)
- [Astra 독립 최종 검토](astra-final-audit.md)
- [재현 방법](REPRODUCE.md)
- [원자료 묶음](evidence.zip)과 [파일별 hash](evidence-manifest.json)
- [Fable 및 승인 후속 원자료](fable-evidence.zip)와 [추가 파일별 hash](fable-evidence-manifest.json)
- [페이블 5.1 검토 요청](FABLE_REQUEST.md)과 [실행 상태](fable-status.json)

Astra 검증 기준은 실제 fixture 20개(로컬 9조건을 각각 두 번, Temporal 2조건), `continue` 35회, SIGKILL 4회, replay 20회다. 모델 33 trace와 원자료 판정기 변형 12개는 실제 runtime 실행 수에 합치지 않는다. 원래 기록의 절대 경로는 당시 실행 위치이며, 재실행은 아래 재현 문서의 새 임시 경로를 쓴다.

페이블은 사용자의 2026-11-04 최신 지시로 이번 검토에 한해 허용됐다. 초기 월간 한도 오류 후 재시도에서 **두 차례 실제 Fable 검토를 완료**했고 두 실행의 관측 모델은 `claude-fable-5-1`이다. Claude 구독 OAuth를 사용했으며 다른 모델로 대체하지 않았다. Fable 최초 9 fixture, 부모 승인 4 fixture, Fable 승인 3 fixture를 추가 실행했다. 기존 Astra 자료와 별도 집계 및 정정 사항은 최종 제안 문서에 있다. 실패한 첫 시도의 `fable-attempt-result.json`은 이력으로 유지한다.

이 디렉터리의 소스 파일은 검토하기 쉽게 노출한 사본이다. 실제 재실행은 두 archive를 hash 검증한 뒤 새 폴더에 함께 푼 상태에서 수행한다. archive 안의 원래 REPORT/REPRODUCE는 최초 실행 snapshot이며, Git 게시본의 시작점은 이 README·최종 제안·인접 REPRODUCE다. 전체 제3자 글 본문과 전체 모델 stream은 재배포하지 않고 [원문 링크](https://felixrieseberg.com/how-to-be-more-ambitious-a-tutorial-for-humans-with-models/)·도구 호출 색인·모델 metadata·실제 실행 원자료를 보존한다. 최초 archive와 원시 실험 기록은 변경하지 않았다.
