# Gemini Carbon: Fable 설계의 독립 문서 검토

2026-11-22. 사람이 요청한 문서 단위 검토. 설계 담당은 `fable52-designer`(Fable 5.2 high). 검토는 공식 `agy 1.5.14` 직접 CLI에 자체 작성한 근거표와 설계문만 전달했다. CLI가 반환한 모델 ID·결과와 작성자의 원문 대조를 구분한다. 모델 간 동의, `result:SUCCESS`는 제품 수락·정책 인증·기기 시험·`af run.done`이 아니다.

## 1. 네이티브 CLI·모바일 QA·출시 준비

입력: [근거](native-cli-mobile-evidence.md) SHA-256 `49eece6eb37b162bed1a9b4084886b3aa522613fa431d1ab85d063917d1765f8`, [Fable 초안](native-cli-mobile-fable52.md) `72b3c16511ec76af51576234c90aff619aa6889bb5fdeda5970c05617e42bce5`. 출력: `init.model=gemini-4-carbon-high`, `permission_mode=strict`, `result.status=SUCCESS`, `num_turns=1`, 응답 본문 SHA-256 `29fea992e1c71727d78f8dc98f081a1967f5e3a1cd7c0db248cb14ad71689f6b`. `gemini-pro-orchestrator`가 아니라 단일 Carbon 모델이다. slash 비활성으로 CLI가 `--mode plan has no effect` 경고를 냈다. 계획 모드를 보안 경계로 사용하지 않았다. 검토자가 제품·스토어·단말이나 링크를 직접 실행/조회한 것은 아니다.

**Carbon의 판정: 조건부.** 다음은 원답의 여섯 지적과 작성자의 채택 판단이다.

| 지적 | 원문 대조와 최종 처리 |
|---|---|
| 외부 SHA 반입이 관리 카드 완료로 오해될 수 있다. | 채택(D1–3). 외부 자료는 관리 run 이전·완료가 아니다. 단, Carbon이 제안한 ‘동일 SHA 반입은 불가’는 범위를 좁혔다. 조사한 계약에서 **지원 절차를 확인하지 못했다**는 것이지 불가능 증명은 아니다. 사람의 수동 기기 관찰은 M6의 `mode: observe`와도 별개다. |
| 예약·Inbox·공유 문서가 조용히 실행/모델 변경 권한이 될 수 있다. | 채택(D2). 새 카드 시작은 사용자 턴에서만, 외부 자료는 참고, 워커 모델은 시작 때 고정한다. 현 설계의 이미 허가된 `waiting.argv` 진행·재개까지 금지한다는 뜻은 아니다. |
| `worktree`·cgroup만으로 파일 읽기 전용을 보장할 수 없고, Teleport는 프로세스 이식이 아니다. | 채택(D3–4, C2–4). 관리형은 별도 격리·중단 보증이 선행해야 한다. 외부 공식 CLI는 Desk 제어 밖. Cloudroom의 대화/파일 이동 코드를 근거로 기능을 설명하는 것과 사용자 대화 DB를 Desk로 가져오는 것을 구분한다. |
| CLI 모델 이름·effort와 ACP 옵션 이름 및 세션 설정을 섞을 위험. | 채택(A1/A4). CLI `gemini-4-carbon-high`와 ACP의 모델 메뉴·`thought_level`을 재활용하지 않는다. 특정 `Orchestrator` 값의 ACP echo만 실측. 다른 계정·재접속·하위 모델 인계 실연 아님. |
| Play·Sentry 문자열이 APK를 증명하지 않는다. 캡처 저장 전 마스킹은 모델 전송보다 늦다. | 채택(M2–5, D4). 소스·빌드·설치본의 연결이 불명이면 그대로 표시. 전용 단말·계정, 첫 캡처 전 동의·테스트 데이터, 배포 주체 분리. |
| guard의 `0`과 `CLEAR`가 승인이 아니다. 차단·미검사는 공존한다. ORA Compute와 Moru NOTICE를 구분해야 한다. | 채택(S1–3, M1). 공식 정책을 기본값으로, 적법한 상태 요약만 선택 반입. 스캐너 원시 출력을 메모리·검색·임베딩에 재사용하지 않는다. 포크 코드를 배포하는 경우 Apache-2.0·상위 귀속/NOTICE 유지. |

Carbon은 전체 `CONTRACTS.md`, 기존 UI 조사, 실제 기기·스토어·원격 실행을 보지 않았다고 명시했다. 작성자는 해당 저장소 문서·공식 인터페이스·포크 소스를 별도 대조했다. 최종 채택안은 [제품 설계](native-cli-mobile-final.md)다.

## 2. 공통 하네스 진행 패널

입력: [H1–H9](harness-progress-evidence.md) SHA-256 `90f7f877e535d61a9d7ea6024693175f7188fe6eec0c2df737865023986a0780`, [Fable 보충 설계](harness-progress-fable52.md) `dba14c6a20bb97b468b2e6ab2ab8527356ca2a4ad2cdb343a4bfcaf1bba80ca9`. 별도 `agy -p` 호출의 `init.model=gemini-4-carbon-high`, `permission_mode=strict`, `result.status=SUCCESS`, `num_turns=1`. 응답 본문 SHA-256 `06455f7c74d9522aa6b6a47857fb33b8887fa659905c8670144465f871c36cfd`. Carbon이 본 것은 두 문서이며 CodeDen 원본 소스는 작성자가 별도로 대조했다.

**Carbon의 판정: 조건부 채택.** 네이티브 런타임 유지, 공통 ACP 전송과 제품별 변형 분리, OMP와 기본 Pi 구분, 진행 패널에 제어 권한을 주지 않는 원칙은 유지했다. `plan_update`는 ACP 클라이언트가 `plan`을 선언했을 때 해당 `planId` 전체를 교체하는 형식이라는 단서와 다음 네 반례를 [최종 판단](native-cli-mobile-final.md)에 반영했다.

| Fable 초안의 반례 | 작성자의 판단 |
|---|---|
| 구독 전 스냅샷은 이벤트를 놓치고, 구독 후 스냅샷도 인과 순서를 보장하지 않는다. | 채택. 순서 근거 없으면 충돌 구간은 `동기화 중/마지막 관측`; 늦은 빈 스냅샷이나 초기 상태로 종료된 자식을 되살리지 않는다. |
| N1의 `TODO 0개, 아직 미수신`은 모순. | 채택. 관측된 빈 목록과 상태를 알 수 없는 경우를 구분. 명시적인 일부 자식 상태는 전체 수가 아니라 확인된 부분이다. |
| 연결 세대를 행의 키로 쓰면 복구 때 동일 자식이 두 줄 된다. | 조건부 채택. 세대는 낡은 입력을 버리는 용도다. 공급자별로 **동일 세션·동일 작업·동일 자식임이 확인될 때만** 같은 행을 갱신한다. ACP처럼 재접속 간 ID 연속성을 확인하지 못한 경우 같은 문자열만으로 병합하지도, 옛 행과 함께 현재 수로 세지도 않는다. |
| `agy` Orchestrator의 두 역할이 자식 둘이 아니라고 해서 전체 자식이 0인 것은 아니다. | 채택. 외부 전용일 때는 관측 배지·수치 없음. 사용자가 고른 모델을 표시한다면 **설정/요청값**에만 표시. 향후 허용된 어댑터에서도 실제 신호 전에는 `아직 미수신`. |

양쪽 검토자가 ‘미검증’이라 한 점 중 작성자가 이후 직접 원문으로 확인한 범위: CodeDen의 고정된 Codex mapper가 해당 계획·자식 통지를 처리하고 UI에 기존 카드 두 종류가 있다는 것. 실제 Desk에서의 병렬 실행·표시·재연결, Android 실기기, 스토어 결정은 확인하지 않았다.
