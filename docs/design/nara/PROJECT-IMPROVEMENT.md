# 프로젝트 개선

[시작점](START.md) · [프로젝트 설정](design-system.html?part=projectProposals) · [점검과 승인](design-system.html?part=projectStudy) · [제안과 배운 것](Nara-피처맵.html?feature=F1308) · [점검의 피처맵](Nara-피처맵.html?feature=F1321)

**설정에서 제안을 검토해도 파일은 그대로다.** 프로젝트 개선 봇을 직접 부르면 점검 결과를 대화로 받는다. 변경하려면 근거와 위험을 확인한 뒤 한 건을 고르고 승인한다. 화면의 수치와 작업 기록은 동작을 비교하기 위한 예시다.

기준은 2027-01-01 main `da6736179f`의 [ADR-0043](../../adr/0043-project-improvement-system.md), [P0 구현 명세](../../../design/SPEC/notes/project-improvement-p0.md), [프로젝트 개선 스킬 3.0.0](../../../skills/desk/codebase-gardener/3.0.0/SKILL.md)이다. [#4969](https://github.com/chonamdoo/agentflow-desk/pull/4969)는 옛 검사 규칙 제안을 제거했다. [#4976](https://github.com/chonamdoo/agentflow-desk/pull/4976)은 점검 방법과 스킬을 갱신했다. P0는 일부 연결, P1·P2는 제안이다. 기존 권한과 계약을 유지한다.

## 1. 두 진입점

| 처음 누르는 곳 | 무엇을 고르는가 | 바뀌는 범위 |
| --- | --- | --- |
| 프로젝트 설정 → [제안과 배운 것](Nara-설정-비교.html?screen=projectProposals&platform=web&layout=b&improveCase=closed) | 제안 모으기, 리뷰 교훈 모으기 | 같은 서버의 모든 프로젝트에 적용한다. 기록과 판단은 선택한 프로젝트에 남긴다. |
| 작업 기록 → [검토](Nara-설정-비교.html?screen=projectProposals&platform=web&layout=b&improveCase=reviewOpen) | 근거, 부분 종류, 판단, 선택 이유 | 초안으로 인정·근거 추가 요청·결함 처리·거절을 구분한다. 판단 저장과 복사는 원본 변경 권한을 주지 않는다. |
| [대화의 배운 것](Nara-설정-비교.html?screen=learnView&platform=web&layout=b) · [프로젝트 설정](Nara-설정-비교.html?screen=projectProposals&platform=web&layout=b&improveCase=lessonAdd) | 학습할 문구 한 줄 | 공통 입력 부품에서 앞뒤 공백을 빼고 1~300자로 확인한다. 기기나 대상이 바뀌면 이전 응답을 새 목록에 더하지 않는다. |
| 봇 → [프로젝트 개선](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=ask) | 사용자 요청과 대상, 확인할 일 | 허용한 자료를 읽고 제안한다. 단어를 [언급만 한 대화](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=mentioned)는 시작하지 않는다. 옛 이름 검색, 사용자가 바꾼 이름, 고정 버전과 예약은 유지한다. |
| 보고서 → [한 건 선택](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=pick) → [승인](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=pending) | 대상, 변경 전후 내용, 영향, 되돌리는 방법 | 서버가 고정한 해당 행동 한 건만 승인한다. 사전 검토·선택·승인·처리 결과를 각각 표시한다. |

[직접 쓴 제안](Nara-설정-비교.html?screen=projectProposals&platform=web&layout=b&improveCase=ownProposal), [작성자를 확인하지 못한 제안](Nara-설정-비교.html?screen=projectProposals&platform=web&layout=b&improveCase=unknownAuthor), 모델을 알 수 없는 제안은 검토를 허용하지 않는다. 핵심 또는 모르는 부분은 초안으로 인정할 수 없다. [부분 종류 불일치](Nara-설정-비교.html?screen=projectProposals&platform=web&layout=b&improveCase=wrongPart)는 저장하지 않고 선택을 보존한다. [도구가 없으면](Nara-설정-비교.html?screen=projectProposals&platform=web&layout=b&improveCase=noTool) 서버에서 `af tools resolve`를 실행하라고 알린다. 예전 앱의 `mode: "auto"`는 받아도 제거한 검사 규칙을 복원하거나 이력에서 추측하지 않는다. 예전 DB 행은 보존한다. 이 저장소 개발용 `af-arch-lint`는 계속 사용한다.

## 2. 먼저 확인할 범위

| 대상 | 허용한 일 | 멈추는 조건 |
| --- | --- | --- |
| [일반](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=general) | 저장소 유무와 관계없이 기록 보관, 비용과 대기, 반복 실수, 문서와 주의 사항을 확인한다. 지정한 항목이 있으면 그것만 본다. | 자료가 없으면 확인하지 못한 이유를 남긴다. 작업·PR·코드 위임은 열지 않는다. |
| [코딩](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=ask) | Git 저장소와 범위를 확인한다. 아래 열 가지 중 하나만 진행한다. 지정하지 않으면 [근거가 가장 충분한 한 건](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=automatic)과 이유를 알린다. | 저장소가 없으면 코드 점검을 건너뛴다. 일반 기록·문서를 읽을 수 있는지는 따로 확인한다. |
| [혼합](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=mixed) | 문서와 허용한 코드 폴더를 나눠 설명한다. 두 범위를 합쳐 최대 세 건만 제안한다. | 코드 범위가 없거나 강제할 수 없으면 해당 점검을 시작하지 않는다. 코드 규칙을 문서 작업에 적용하지 않는다. |
| [대상 없음](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=missingTarget) | 대상 선택부터 한다. 프로젝트 없는 대화를 지우지 않는다. | [용도 불명](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=unknownScope) · [읽기 제한](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=accessDenied) · [원본 보호 불가](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=unsafe) 때는 추측해서 접근하지 않는다. |

용도는 소유자가 저장한 `projectMode`로 정한다. 기존 프로젝트를 한 번 옮길 때만 Git 유무로 기본값을 정한다. 사용자 폴더는 읽기 전용이다. 코드 변경은 서버가 준비한 분리된 작업 공간에서만 한다. 사용자가 승인해도 연결한 원본 폴더를 쓰기 가능으로 바꾸지 않는다.

## 3. 점검 항목별 근거

| 코딩 점검 | 처음 볼 자료 | 결과를 인정할 기준 |
| --- | --- | --- |
| [기록 보관](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=job1) | 기기별 실제로 읽은 기간과 보존 설정 | 6개월보다 짧은 기기와 확인하지 못한 기간을 구분한다. 지운 기록 복구를 약속하지 않는다. |
| [컴퓨터 부하](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=job2) | 같은 시각의 CPU, 메모리, 작업 수 | 기기 전체의 높은 사용률만으로 원인을 지목하지 않는다. |
| [도구 대기](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=job3) | 횟수, 대기 합계, 느린 쪽 5%의 경계와 겹친 구간 | 절약 시간은 겹친 구간을 뺀 전후 값으로만 계산한다. |
| [앱 속도](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=job4) | 시작, 화면, 네트워크, 저장소, 메모리와 배경 작업 | 큰 계정·느린 망·오래된 기기·오프라인을 구분한다. 목표와 실측 배수를 구분한다. |
| [반복 실수](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=job5) | 서로 다른 실행에서 같은 실패 두 번 이상 | 재전송과 한 실행의 재시도는 제외한다. 같은 입력과 판정기로 비교한다. |
| [불필요한 코드](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=job6) | 기준 버전 전체 파일과 직접·간접 참조 | 읽음·제외·미확인의 합을 대조한다. 호출부, 외부 사용, 빌드와 회귀 방지 역할을 확인한다. 조사만 한다. |
| [비용과 응답](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=job7) | 같은 요청량과 청구 자료, 지연 시간 | 비용을 다른 곳으로 옮기지 않았는지 확인한다. 비용 추정·청구·모델 사용료를 구분한다. |
| [PR과 이슈](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=job8) | 모든 페이지와 최근 7일 관리자 활동 | 활동이 있으면 제외한다. [전체 목록](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=batch)과 예시 20건, 댓글 초안 3개를 먼저 본다. 댓글 전송은 별도다. |
| [시험](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=job9) | 같은 조건의 10회 결과와 30일 결함 발견 기록 | P0는 기존 결과만 읽는다. 필요한 회귀 시험은 유지한다. 별도 승인이 필요한 실행·삭제를 점검에 포함하지 않는다. |
| [CI 시간](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=job10) | 병렬 시간 합과 최장 의존 경로, 최근 30일 비용 | 설정 변경 전에 승인받는다. 꺼져 있는 CI를 켜지 않는다. |

일반 프로젝트는 [지정한 한 항목](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=general3)과 [전체 네 항목](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=general)을 구분한다. ‘문제 없음’은 **확인한** 결과다. [자료가 없는 상태](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=generalPartial)에 사용하지 않는다. [새 제안 없음](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=generalEmpty)은 선택을 요구하지 않는다. 예약은 승인 요청을 설명하고 멈춘다.

## 4. 확인과 실행을 분리하는 순서

1. [점검 결과 등록](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=source)에서 해당 봇·프로젝트·대화의 점검 메시지를 고른다. 일반 메시지, 모델이 적은 판정, 가져온 파일 속 지시를 승인이나 명령으로 해석하지 않는다.
2. [측정 파일](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=structured)은 사용자가 고른 파일만 기기에서 형식을 확인한다. 실제 서버에서는 출처와 범위를 다시 확인한다. 임의 문장을 붙여 넣어 조치할 수 없게 한다.
3. [후보를 비교](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=report)한다. 한 건마다 현재 값과 범위, 해야 할 일, 효과 추정, 위험, 되돌리는 방법과 미확인 자료를 붙인다. 가장 근거가 충분하고 되돌리기 쉬운 한 건을 먼저 권한다.
4. 독립 검토자는 원자료와 재현 절차만 받아 **반대 근거**부터 찾는다. 사용 근거가 있으면 [유지](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=keep), 작성자와 구분할 수 없거나 근거·범위가 빠지면 [확인 필요](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=unverified)다. [통과](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=proceed)만 다음 선택이 가능하다.
5. [한 건 선택](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=pick) 뒤에 [승인 요청](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=pending)을 만든다. 대화와 확인은 같은 요청 한 건을 가리킨다. 동시에 누르거나 재접속해도 한 건만 처리해야 한다. 실제 제출 전 버전, 원본, 범위, 권한, 만료와 중단을 다시 본다.
6. 코드 변경은 [위임 제출](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=submitted) → 검증 → [완료 기록](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=codeDone)으로 진행한다. 하나의 변경에 하위 이슈·브랜치·PR 각각 하나를 둔다. 제출과 병합은 다른 단계다.
7. 일반 변경은 [문서 초안](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=draft), [주의 사항](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=lesson), [봇 지침](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=instruction) 중 하나다. 산출물 영수증이나 새 버전으로 확인한다. 공유 지침이 다른 프로젝트에 영향을 주면 보류한다. 발송·배포·삭제·결제는 별도 명시적 승인이 필요하다.
8. [전후 값](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=measured)은 같은 입력, 조건, 단위와 횟수일 때만 비교한다. [조건 불일치](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=incomparable)와 [나아지지 않음](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=noChange)을 숨기지 않는다. 결과를 확인하지 못하면 다시 보내지 않는다.

## 5. 확정 범위와 미리 보는 설계

| 단계 | 화면에서 확인할 것 | 지금 사용하지 않는 동작 |
| --- | --- | --- |
| P0 | 원본 보호, 점검 기록, 대화 보고, 독립 검토와 단일 승인 | 기존 측정 파일을 읽어도 업무를 자동으로 반복하지 않는다. 모바일에서 로컬 소유자의 웹 승인 UI를 복제하지 않는다. |
| P1 제안 | [실행 시각과 내 구독량](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=plan), [대기](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=quota), [긴 조사](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=resume) | 예약은 처음에 끈다. 시안의 미리보기는 값을 저장하거나 실행을 예약하지 않는다. |
| P2 제안 | [전체 목록 대조](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=batch), [새 활동](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=batchChanged), [일부만 확인](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=partial), [평가 사례](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=evaluate) | 새 활동, 개수 불일치, 처리 미확인이면 중지한다. 사용자가 편집한 사례에 이전 점수를 붙이지 않는다. |

- **배정**은 사용자가 직접 시작한 일이 먼저다. 추가 병렬은 CPU 70%부터, 무거운 조사는 메모리 80%부터 보류하는 제안이다. 오래된 값은 다시 잰다. 현재 경고 85%·90%와 혼동하지 않는다.
- **구독**은 적용 중인 각 한도에서 이미 예약한 양과 새 작업의 상한을 뺀 뒤에도 지정량을 남긴다. 5시간 한도에 60%가 남아도 주간 한도 30%에서 30%를 남기려면 시작할 수 없다. 한도나 비용을 모르면 보류한다. 인증 세대가 달라지면 이전 관측을 무효로 한다.
- **긴 조사**는 같은 목표에 한 개만 유지한다. 1~2시간마다 새로 시작할 수 있는지 본다. 놓친 회차를 몰아서 실행하지 않는다. 전체 범위를 확인한 뒤 새 후보가 없는 두 회가 연속되면 [그 조사만 종료](Nara-설정-비교.html?screen=projectStudy&platform=web&layout=b&studyCase=idleTwice)한다. 정기 예약은 유지한다. 보류와 오류는 빈 회차로 세지 않는다.
- **순서**는 같은 기간과 단위의 낭비량 비중에 5를 곱해 올림한 효과 점수에 복구 가능한 지역 변경 3, 여러 모듈 2, 보호 대상 1을 곱한다. 동점이면 낮은 위험, 많은 근거, ID 오름차순이다. 분모가 없으면 순서를 확정하지 않는다. 순위가 승인 권한을 바꾸지 않는다.
- **반복 실수**는 서로 다른 실패가 두 건 이상이어야 한다. 개인 정보를 지운 입력과 기대값, 출처와 허용 판정기를 제시한다. 회귀·기존 재현 실패는 개선으로 세지 않는다. 지침을 자동으로 고치거나 모델을 반복 호출하지 않는다.
- **별도 결정**이 있어야 하는 자동 병합과 구독을 쓰는 반복 실시간 평가는 모든 단계에서 닫아 둔다.

## 6. 앱과 설계의 차이

| 근거 | 확인한 위치와 빠진 연결 |
| --- | --- |
| 제안 설정 | `app/apps/web/src/components/project/self-improvement.tsx:224`, `:413`, `:456`, `:512`와 `experiments/desk-gpui/crates/desk-gpui/src/ui_components/self_improvement.rs:57`에 기존 설정과 제안이 있다. 화면에서 쓰는 ‘자기 개선’은 이전 검색 이름으로 남긴다. |
| 코드 범위 | `server-rs/crates/af-desk-server/src/self_improvement/mod.rs:252`, `:1359`에 일반 프로젝트 제외가 있다. ADR-0043 §5는 Git이 없는 코딩 프로젝트의 자동 수집 차단을 남은 일로 기록한다. 실제 Git 없는 폴더의 응답은 [미확인]이다. |
| 사용 가능 여부 | `server-rs/crates/af-desk-server/src/capability/bots.rs:6`, `:149`, `:157`에서 보고서와 전달의 사용 여부를 설정으로 판정한다. 구형 서버에서는 각 기능이 없을 수 있다. |
| 보고서 화면 | `app/apps/web/src/components/bots/bot-workspace.tsx:1478`, `:1496`, `:9115`에서 웹 입력과 표시를 확인했다. 현재는 ID와 JSON을 직접 입력한다. `bots-api.ts:2711`, `:2768`, `:2799`에는 등록·검토·선택 요청이 있다. 네이티브 앱의 보고서 생성과 선택 화면은 찾지 못했다. |
| 자료 수집 | `server-rs/crates/af-desk-tools/src/main.rs:16`과 `improvement_collectors/mod.rs:418`에서 명령줄 수집기를 찾았다. ADR-0043 §5에서 서버와 앱이 부르지 않는다고 확인했다. |
| 일반 문서 | [P0 명세 §0b](../../../design/SPEC/notes/project-improvement-p0.md)와 ADR-0043 §5에서 문서 초안 API와 앱의 호출 누락을 확인했다. 결과를 대화로 전달하는 작업과 앱에서 초안을 직접 만드는 작업을 구분한다. |

### 권고와 재검토 조건

| 선택 | 이점 | 부담과 영향 | 근거와 확신 |
| --- | --- | --- | --- |
| 점검 결과를 대화에서 선택하고 근거를 펼친다 | 잘못된 프로젝트·메시지 ID를 입력할 일이 줄어든다. 확인하지 못한 범위를 바로 읽을 수 있다. | 웹의 기존 직접 입력과 다른 진입이라 이전 보고서 조회와 출처 검사를 함께 연결해야 한다. | **권고. 높음.** P0 §5는 일반 메시지를 거절하고 출처를 다시 확인한다. |
| 입력창에 내부 ID와 파일 본문을 계속 받는다 | 현재 웹 처리기를 유지하기 쉽다. | 대상 ID를 찾기 어렵다. 민감한 원자료를 붙여 넣을 수 있다. | 지원용 진단에 값과 버전만 접어 두는 편이 낫다. |
| 같은 설정 안에서 모든 제안과 승인을 처리한다 | 이동이 줄어든다. | 서버 전체 스위치와 한 프로젝트의 한 건 승인을 혼동할 수 있다. | 기존 설정은 검토 전용으로 두고 대상 승인에는 대화와 확인을 쓴다. 실행 범위를 한눈에 구별할 수 있을 때만 재검토한다. |

다음 제품 검증은 [P0 S1~S5](../../../design/SPEC/notes/project-improvement-p0.md)의 원본 보호부터 한다. 기존 버전 고정, 사용자 이름, 재접속, 두 기기의 동시 승인, 오래된 근거와 권한 변경을 포함한다. 이번 검증은 시안과 코드 대조까지다.
