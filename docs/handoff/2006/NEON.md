# 네온에게 전달할 작업 지시

네온아, [AgentFlow Desk](https://github.com/chonamdoo/agentflow-desk)의 [개인 비서 #1997](https://github.com/chonamdoo/agentflow-desk/issues/1997)을 이어서 개발해 줘. 첫 작업은 [#2006](https://github.com/chonamdoo/agentflow-desk/issues/2006) 웹·Mac 연결 관리야. 기존 구현을 검증하고, #2006 수락 기준을 충족한 뒤 #2007부터 #2018까지 번호순으로 진행해 줘. 캐치테이블은 전체 범위에서 제외해.

## 1. 시작 위치를 먼저 확인해 줘

이 문서와 같은 폴더의 [설계와 검증 기록](DESIGN.md), [이슈별 수락 기준](ISSUES.md), [변경 파일 목록](FILES.txt)을 읽어 줘. GitHub에서 최신 이슈, 댓글, main, [선행 PR #2069](https://github.com/chonamdoo/agentflow-desk/pull/2069)의 상태와 변경을 확인해 줘. 선행 PR 13개는 인계 시점에 모두 열린 초안이야. #1999~#2005를 다시 만들거나 완료 처리하지 마.

저장소의 AGENTS.md와 담당 영역 지침, REVIEW.md, IMPLEMENTER-GUIDE §3~5·§8, CONTRACTS §7.6·§11·§26.10·§28에서 관련 부분을 읽어 줘. 이 문서는 인계 시점의 기록이야. 이후 변경과 충돌하면 변경된 근거와 영향을 먼저 확인해 줘.

### 새 작업 폴더에서 시작

```sh
git clone --branch codex/2006-personal-management https://github.com/chonamdoo/agentflow-desk.git agentflow-neon-pa08
cd agentflow-neon-pa08 || exit 1
git status -sb
git merge-base --is-ancestor 045602a3dd82df2d67507a45c8e5884f855b53f0 HEAD
git log -3 --oneline
git diff --stat origin/codex/2064-personal-management-contract...HEAD
```

같은 브랜치가 이미 있으면 먼저 현재 작업과 원격을 대조해 줘. 작업을 보존하고 최신 변경을 가져온 뒤 이어서 진행해 줘. 강제 푸시나 초기화는 하지 마. 이 브랜치에는 [코드 24개 파일](https://github.com/chonamdoo/agentflow-desk/commit/045602a3dd82df2d67507a45c8e5884f855b53f0)과 인계 문서가 들어 있어. 별도 패치를 적용할 필요가 없어. 코드와 문서의 기준은 #2069의 `92f05a342`야. 선행 PR이 병합돼 브랜치가 사라졌다면 GitHub의 현재 병합 상태를 확인해 줘.

## 2. #2006을 이 순서로 처리해 줘

1. 웹에서 `personal-management.spec.ts`를 단독 실행해 줘. 첫 실행은 240초 뒤 실패했어. 당시 화면에 `AgentFlow is locked`가 보였고 `Gmail 연결` 버튼을 기다리고 있었어. 현재 패치의 이동 방식은 변경 후 미실행이야. 앱의 시작 링크 인증, 브라우저 세션, 관리 API 응답을 차례로 확인해 줘. 인증을 우회하거나 대기 시간만 늘리지 마.
2. 웹에서 연결, 별칭, 봇과 작업 허용, 비공개 대화와 워크플로 조회, 만료, 재인증, 해제를 완성해 줘. 계정 전환과 권한 철회 후 늦게 도착한 응답을 버리는지 확인해 줘.
3. Mac GPUI의 기존 연결 화면과 Rust 통신 계층에 같은 동작을 구현해 줘. Mac 구현은 아직 시작 전이야. 화면별 검증 항목은 DESIGN.md를 따라 줘.
4. 서버 시험 36건을 최종 코드로 다시 실행해 줘. 웹·Mac 각각 격리된 실제 서버와 실제 클라이언트로 검증해 줘. 외부 서비스만 합성 응답으로 대체해 줘. 개인 계정 로그인, 실제 발송·예약·일정 등록, 유료 호출은 시험에서 하지 마.
5. 이슈의 수락 명령과 리뷰를 마치고 실패 재현, 수정 후 출력, 미확인 범위를 PR에 남겨 줘. #2069가 그대로 열려 있으면 #2006 초안 PR의 대상은 `codex/2064-personal-management-contract`야. 선행 PR이 병합됐으면 현재 선행 코드가 들어간 브랜치를 확인해 줘.

## 3. 이후에도 지킬 기준

- 승인받은 다섯 결정은 DESIGN.md에 정리했어. 같은 질문을 반복하지 말고 새로운 계약 충돌이 생길 때만 근거, 선택지와 영향을 알려 줘.
- #2006은 기존 브랜치와 초안 PR에 이어서 커밋해 줘. 후속 이슈마다 브랜치 하나와 초안 PR 하나를 유지해 줘. 커밋 전에 `sh tools/lint-diff.sh --staged` 위반 0건을 확인해 줘. 변경한 파일만 선별해 줘. 개인 로컬 파일과 시험 산출물은 커밋에서 제외해 줘.
- 주요 변경은 자체 리뷰와 로컬 `claude --model opus --effort high` 리뷰를 병행해 줘. 리뷰는 최대 3회야. 3회차에도 중대 지적이 남으면 패치를 멈추고 사람에게 판단을 요청해 줘. #2006은 인계한 코드 기준으로 1차 리뷰를 진행했어. [리뷰 기록](DESIGN.md#review-2006)을 확인해 줘.
- 원장 변경은 `af` 동사만 사용해 줘. `run.done`을 확인하기 전에는 완료로 보고하지 마. 임의 병합과 이슈 종료는 하지 마.
- 각 단계에서 확인한 파일과 줄, 시험 출력, PR 링크, 남은 위험을 짧게 한국어로 보고해 줘. 인증값, 개인 원문, 사용자 식별 정보는 로그와 문서에서 제외해 줘.
