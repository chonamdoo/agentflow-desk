# 스킬 주입·컨텍스트 수명 적대적 리뷰 — 통합 처분 (2026-10-28)

검토 기준: agentFlow `bc604b6dab21793a397dbe9890921505f2dd3374`, Moru Core `547df5deb4419791bf6b105fa40613412e746f1a`. 사용자 HTML, 최신 에픽 본문 및 페이지에 포함된 댓글, 현행 정본·제안·회귀 계약·구현을 대조했다. 모든 GitHub 댓글 이력을 조회했다는 뜻은 아니다. 설계 정본은 [agent-flow-v2-design.md §33](../design/agent-flow-v2-design.md#33-제품-품질과-스킬-컨텍스트-수명-계약-2026-10-28-설계-보완)이다. 이 보고서는 검토 근거이며 별도 설계 권위가 아니다.

## 핵심 판단

스킬이 설치되어 있음, 필수 목록에 있음, 렌더 파일에 있음, hook 응답에 있음, 현재 모델 요청에 있음, 규칙을 행동으로 지킴은 서로 다른 주장이다. 전 단계의 해시나 성공 표시로 다음 단계를 증명하면 안 된다. 가장 높은 수준의 전송 관측도 모델의 이해를 증명하지 않는다.

Moru의 전문/분할 읽기 검사는 유용한 **트랜스크립트 관측**이다. 동일 세션·해시·takeaway 재사용은 **요약 재사용 정책**이며 현재 컨텍스트에 전문이 있다는 증거가 아니다. 이를 agentFlow의 완료 판정이나 모든 host에 적용하는 강제 열람 gate로 가져오면 기존 자기신고 금지·hook 비의존 계약과 충돌한다.

## 현재 코드에서 재현한 우선 문제

1. **agentFlow 프롬프트 사본 무결성 누락.** `lifecycle.rs::bundle_now`가 composition/profile/skill 사본은 검사하지만 node prompt 사본은 검사하지 않는다. `interp.rs::render_now`는 읽기 실패를 `None`으로 삼킨다. 실제 install→start→plan submit→continue에서 첫 work render 전 prompt를 삭제/변조해도 `decision=render`, `bundle.observed=[]`이고, 예전 pin SHA를 표기하면서 누락·변경된 내용을 산출했다. 이후 재구성도 같은 잘못된 산출물에 대해 성공한다. 렌더 자신의 digest가 맞는다는 것과 pin한 입력으로 렌더했다는 것은 다르다.
2. **Moru 전달 마커의 증거 수준 과장.** `delivery_text`는 `marker.exists()`에서 먼저 반환한다. 마커는 `_render` 및 host 전달 전에 기록된다. 같은 run에서 첫 전달 뒤 compact, 마커 이후 실패, 첫 시도 때 누락된 문서 복구를 주입한 fixture에서 재전달이 비어 있었다. 기존 의도는 fail-quiet·once-per-run soft delivery다. 현재 컨텍스트 도달 보장으로 홍보하거나 완료 증거로 쓰면 안 된다.
3. **Moru reuse/finish는 실제 열람 증명과 결속되지 않는다.** 동일 문서 스냅샷과 takeaway `x`만 가진 합성 완료-run fixture에서 실제 문서·트랜스크립트 없이 `reused`가 된다. finish의 loaded 목록은 required_docs에서 유도되고, 회고 검사는 그 목록과 이름 하나가 겹치는지 검사한다. 이 결과는 helper 계약의 반례이며 실제 host 전체 lifecycle을 우회했다는 실측은 아니다.
4. **agentFlow의 지원범위와 조용한 수용을 구분해야 한다.** 팀 lock/shadow·manifest inject/requires_skills는 기존 1a 약속이며 재현에서 의미가 적용되지 않았다. 외부 Git source 등 후속 단계의 의미도 로컬 동명 파일로 조용히 대체됐다. 개발 중 미구현 선언은 명확히 거부하되 이것으로 1a R14 기능·guards의 종료 조건을 대체해서는 안 된다.
5. **바이트 동일성과 전달 등급을 실제 증거에 맞춰야 한다.** invalid UTF-8 skill을 받으면 원문 SHA와 달리 렌더에서 U+FFFD가 들어가는 재현이 있다. 지원 인코딩을 입력에서 검증하거나 raw/effective 본문 해시를 명확히 구분해야 한다. 실제 hook additionalContext에 전문이 들어가도 현재 emitted 메타는 offered/stdout_path를 유지한다. 이것은 모델 도달을 과대 주장하는 오류는 아니지만 채널별 전달률을 측정할 수 없게 한다.

## 최소 검증 매트릭스

| 층 | 긍정 대조 | 반드시 실패/미확인으로 남길 부정 대조 | 증명 가능한 범위 |
|---|---|---|---|
| 출처·선택 | 명시 attach 및 pin된 원문/manifest/필수참조가 정확히 해석됨 | 같은 이름 덮어쓰기, 잠긴 항목 detach, 지원하지 않는 source, 의존성 누락, pin 뒤 변조 | 어떤 규칙을 선택했는가 |
| 렌더 | pin 순서·본문·경계·해시·원본 바이트가 일치 | prompt/skill 삭제·변조, invalid UTF-8, 본문 일부 누락, 순서 교체, 예산 초과 | 제어기 산출물에 규칙이 존재함 |
| 채널 전달 | fake adapter가 prefix/suffix 전체를 받고 request 바이트와 digest가 일치 | hook 무발화, 오류, context 잘림, 잘못된 prompt-file, unsupported flag, 전송 전 종료 | 그 채널에 제출한 바이트 |
| 현재 컨텍스트 관측 | 해당 run/attempt/invocation/spec rev 및 context 세대에 결속된 관측 | compact/resume/clear/fork, stale session/token, 첫 전달 마커만 재사용, 읽기 전후 문서 변경 | 특정 시점의 관측; 이해 보장은 아님 |
| 행동 효과 | 사전등록한 과제에서 해당 규칙이 정하는 결과를 외부 검사기로 검증 | 스킬 제거·변조·상충 버전·주입 실패 대조군, canary만 회수하고 실제 규칙은 위반하는 경우 | 그 과제·모델·조건에서의 준수 효과 |
| 완료 | 기존 verify/review/SPEC evidence가 대상 tree와 결속 | `읽었습니다`, takeaway, nonce 복창, delivered 마커만 존재 | 기존 작업 완료 계약 |

`submitted` 수준 증거는 제어기가 실제 직렬화/전송하는 경계에서 수집해야 한다. CLI argv만 기록한 것을 provider 요청의 수신 증명으로 부르지 않는다. live host는 버전별 conformance와 관측 가능한 경계를 명시한다. raw prompt/트랜스크립트를 운영 원장에 무조건 저장하지 말고, 시험에서는 합성 규칙과 필요한 digest·크기·결속정보로 관측한다.

## 압축·재사용의 처리

- 같은 session ID가 유지되어도 컨텍스트는 바뀔 수 있다. 현재 컨텍스트에서 전문을 관측했다는 증거는 compact/clear/resume 등에서 재평가한다. 관측 불가면 unknown/offered로 표시한다.
- 요약 재사용을 허용한다면 `summary replay`라고 명시한다. 원문 전달 보장과 같은 통계로 합산하지 않는다.
- host hook의 자기보고를 Decision 권위로 추가하지 않는다. 기존 제어기 관측·spool 수집 경계를 지키고, host 관측은 전달 측정 및 상태 설명으로 사용한다.
- 자체 launcher 경로에서 필수 입력이 누락됐으면 모델 실행 전에 실패시킬 수 있다. 모든 host의 첫 쓰기를 새 규칙으로 차단하는 것은 별개 설계 변경이며 이번 권고가 아니다.

## 릴리스 판단

먼저 pin→render의 무결성 오류와 미지원 선언의 조용한 수용을 닫는다. 다음으로 adapter conformance에 누락·절단·실패·재진입 대조군을 넣는다. 마지막으로 별도 C-skill 실험에서 전달률과 행동 준수율, 비용을 각각 측정한다. HTML의 81/86 재사용 비율은 재열람 절약률의 주장일 뿐이며, 감사 원자료와 준수 결과가 없으면 안전성 수치로 해석할 수 없다.

현재 실행 결과: 최신 agentFlow musl 빌드 성공. 관련 pytest 210 passed / 1 failed / 1 skipped. 실패는 Landlock 미지원으로 verify 후 attempt 회전이 안 된 경로이며, skip은 CAP_CHOWN이 필요한 owner 복구 검사다. Moru 필수 문서 관련 기존 unittest 55개 통과. agentFlow 결함 주입 9건은 실제 install→start→plan submit→continue/hook 경로이며, Moru 결함 주입 6건은 기존 unittest fixture/helper를 사용한 합성 반례다. 실제 host 모델 요청을 캡처한 시험은 아니다. 원시 결과와 스크립트는 이 작업의 `/workspace/reviews/skill-injection/`에 보관했다. 정상 테스트 통과는 위 누락된 부정 대조가 안전하다는 증거가 아니다.

## 독립 리뷰의 합의와 처분

Astra(`gpt-6-astra` 요청, provider 모델 ID는 도구에서 미노출)와 Claude CLI Fable 5.1(`modelUsage: claude-fable-5-1` 관측)을 사용했다. Fable은 현행 문서/코드, 라이브 에픽, 실제 Moru 소스를 각각 읽기 전용으로 검토했고, Astra는 재현 및 최종 §33 재검토까지 수행했다. 두 리뷰의 점수나 주장 자체를 사실 증거로 사용하지 않는다.

| 리뷰 제안/관측 | 최종 처분 |
|---|---|
| 주입·현재성·행동 준수는 다른 주장 | 수용. §33.1의 증거 단계와 제품 문구에 적용 |
| host 등록 여부만으로 offered를 hook으로 올림 | 기각. 실제 채널 제출 관측이 필요하며 등록 capability는 전송 증거가 아님 |
| transcript 매칭/argv 소유를 최종 요청·이해 증명으로 사용 | 기각. 관측 경계를 명시한 host conformance가 별도로 필요 |
| 스킬 본문 byte-exact/golden 양성 사례 및 누락 대조 보강 | 수용. 기존 변조·소유권 guard는 존재하므로 모든 테스트가 없다고 일반화하지 않음 |
| 1a SessionStart와 1b session-render 단계 충돌 | §20 및 §33.6 정정. 자동 복구는 1b, reviewer launcher는 기존 1a PR12, worker spawn은 3단계 |
| 동일 pin이면 전체 render 동일 | 범위 정정. effective inputs/SPEC/node가 같은 prefix와 ledger/snapshot까지 같은 전체 render를 구분 |
| 같은 context 세대에서 중복 생략 | 조건부. 기존 placement 계약 유지, 세대 일치는 추가 필요조건, 제출 marker로 생략 금지 |
| Moru 81/86 재사용률을 안전성/정확성 수치로 사용 | 기각. 원자료·행동 oracle 없이 안전성을 주장할 수 없음 |

추가 정적 발견(2026-10-28 재검토로 범위 정정): `---`를 구조 표지로 쓰는 곳은 셋이다 — `render.rs`의 층 경계(`\n---\n\n## Run state`), `hook.rs`의 `\n---\nAF_ATTEMPT_TOKEN=` 줄(모델이 보는 `additionalContext` 안), `interp.rs`의 `split_once("\n---\n")`(stdout 2 KiB 요약에만 영향이고 digest·전달과 무관). 앞의 둘이 SKILL.md 내부 Markdown/YAML 구분자와 섞일 수 있어 §33.3이 `prefix_bytes` 분리와 token 표지를 요구한다. 같은 재검토에서 `render.emitted.delivery`가 bind hook의 실제 `additionalContext` 제출보다 먼저 `offered`로 기록되는 구조(`hook.rs::owner_context`)를 확인했고, 그 처분은 §33.1 `render.submitted`다. hook 출력 상한·절단·무발화·token 전달 경로는 실 host probe로 확인하고, 미관측을 0이나 성공으로 기록하지 않는다.

## 설계 반영과 구현 상태

정본 v2.10.15 §33에 제품 품질·압축/재개·무결성·팀 확장·토큰 비용·비교 실험·단계별 수용 조건을 반영하고 §20의 충돌 문구를 정정했다. Astra의 최종 재검토에서 직접적인 INV 위반은 발견되지 않았고, 단계 구분·종료 조건·재현성·중복 억제에 대한 네 가지 보완을 반영했다. 실행 코드는 변경하지 않았다. 따라서 위 결함이 수정됐거나 실제 host 압축 복구가 검증됐다는 뜻은 아니다.

기존 INV-1–9, 두 가지 사전 차단 규칙, host 비의존 완료 판정, 자기신고 완료 증거 금지, 자동 memory/default 승격 금지를 유지한다. 기술적 완료와 별개로 제품 출시 측정에서 품질 하한·비용 상한·표본 수를 사전등록하며, 미확정/미측정은 inconclusive다.
