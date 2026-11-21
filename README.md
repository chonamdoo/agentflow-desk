# AgentFlow Desk (가칭, 비공개)

CodeDen(MIT, v0.7.7)의 화면과 러너를 포크해 쓰되, **상태를 바꾸는 일은 전부 agentFlow `af`가 하는** 에이전트 개발 도구다.

- CLI는 `af` 자체다. `afx`는 같은 실행 파일의 별칭이다.
- 데스크톱은 얇은 클라이언트다. 버튼 하나를 `af` 호출 하나로 바꾸고, `af status`를 화면에 그리고, 워커를 `af scope exec`로 감싼다.
- 운영은 3단 구조다: Orchestrator → 프로젝트 PM → 작업 워커. 사람은 INBOX에서 결정한다.
- 최종 목표는 Devin형 운영이다. 목표를 주면 나눠서 실행하고, 증거로 판정하고, 사람은 결정만 한다.

## 지금 상태

설계는 끝났다(5판). 구현은 M0부터 시작한다. 작업 관리는 이 저장소의 에픽 이슈와 하위 이슈로 한다.

| 문서 | 내용 |
|---|---|
| `design/SPEC/IMPLEMENTER-GUIDE.md` | **구현자가 처음 읽는 문서.** 준비, 금지 규칙, 작업 방식, 멈추고 물을 조건 |
| `design/SPEC/CONTRACTS.md` | 인터페이스의 유일한 정의: af 동사, 원장 레코드, 오류 코드, 기한 |
| `design/SPEC/M0.md` … `M6.md` | 단계별 구현 명세. M0이 가장 자세하다 |
| `design/model/` | 중단 프로토콜의 전수 모델 검사기. 구현이 맞춰야 할 기준이다 |
| `design/DESIGN.md` | 결정과 근거, 구조, 상태 원본 표, FMEA, 리뷰 반영 표 |
| `design/RESEARCH.md` | CodeDen·t3code·Codex·agentFlow 코드 조사(파일:줄 근거) |

## 코드의 위치

- **M0**: agentFlow 저장소(`chonamdoo/agentflow-core`)를 고친다. PR도 그 저장소에 연다.
- **M1부터**: 이 저장소에 CodeDen 포크가 들어온다(기준 커밋 `911551159b30ae44367c1cea5f2ba3fa9f755346`).

## 라이선스

CodeDen은 MIT다. 포크를 들일 때 `LICENSE`와 원저작자 고지를 그대로 둔다. "CodeDen" 이름과 로고는 쓰지 않는다.
