# Issue 74 redelivery evidence and independent review

고정 main `76653a015ca33abbc706f0d6d2e417d46ed17531`에서 #74의 재개 명령 적용 → 성공 응답 유실 → 재전달 경계를 검증한 자료다. 제품 구현·정본·동결 treatment 변경은 없다.

**현재 결론:** stable command/action 결속·원래 결과 조회 계약을 다음 검증 단위로 진행하고, 해당 계약 없는 managed 자동 재전달은 보류한다. raw `continue` 재호출은 이미 #74가 경고한 동작이며 새 CLI 결함이나 A/C 런타임 승패 판정이 아니다.

- [검증 보고서](REPORT.md)
- [Astra 독립 최종 검토](astra-final-audit.md)
- [재현 방법](REPRODUCE.md)
- [원자료 묶음](evidence.zip)과 [파일별 hash](evidence-manifest.json)
- [페이블 5.1 검토 요청](FABLE_REQUEST.md)과 [실행 상태](fable-status.json)

Astra 검증 기준은 실제 fixture 20개(로컬 9조건을 각각 두 번, Temporal 2조건), `continue` 35회, SIGKILL 4회, replay 20회다. 모델 33 trace와 원자료 판정기 변형 12개는 실제 runtime 실행 수에 합치지 않는다. 원래 기록의 절대 경로는 당시 실행 위치이며, 재실행은 아래 재현 문서의 새 임시 경로를 쓴다.

페이블은 사용자의 2026-11-04 최신 지시로 이번 검토에 한해 허용됐다. Claude 구독 OAuth 로그인을 확인하고 `claude-fable-5-1`을 요청했으나, CLI가 월간 지출 한도 오류로 모델 실행 전에 종료했다. **페이블 검토는 아직 미실행**이다. 성공한 검토 원문이나 관측 모델 ID로 취급할 출력은 없다. 다른 모델 또는 API 과금으로 대체하지 않았다.

이 디렉터리의 소스 파일은 검토하기 쉽게 노출한 사본이다. 실제 재실행은 검증된 archive를 새 폴더에 푼 뒤 수행한다. archive 안의 원래 REPORT/REPRODUCE는 최초 실행 snapshot이며, Git 게시본의 시작점은 이 README와 인접 REPRODUCE다. 전체 제3자 글 본문은 archive에서 제외하고 [원문 링크](https://felixrieseberg.com/how-to-be-more-ambitious-a-tutorial-for-humans-with-models/)를 사용한다. 원시 실험 기록은 변경하지 않았다.
