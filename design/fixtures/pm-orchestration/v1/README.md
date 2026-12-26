# 대표 PM 자율 위임 오케스트레이션 공용 fixture (`v1`)

`CONTRACTS.md` `§18.4` · `§28` · `§28.1` · `§33` · `§53` · `§54`, `M2.md` `C16`, `ADR-0041`의 D22 Option A 계약을 서버·Web·Mac GPUI·iOS·Android가 같은 기준으로 검증하는 공용 데이터다.

## 공통 불변식

- 단일 조정 주체 상호배제를 강제한다(`native_spawn_enabled + desk_spawn_enabled <= 1`).
- 능력이나 근거가 `unknown`이면 `humanApproved == true`라도 무조건 `direct_only`로 fail-closed한다.
- `consult_read_only`는 검증된 `host_exclusive` 턴이고 Class B가 켜진 경우에만 6번째 PM 도구로 노출한다. 영속 작업 세션·카드·워크트리·코딩 run을 만들지 않는다.
- `native_exclusive` 또는 `AFDESK_B_OFF=1`에서는 PM 자율 위임 도구를 0개 노출한다.
- `K >= 2` 관리형 코딩·작업 세션은 기존 `plan_slices -> 사람 승인 -> 호스트 시작` 경로를 유지한다.
- `liveSubagentStream`·`subagentStop`은 관찰·제어 신호일 뿐 자율 위임 권한을 부여하지 않는다.
- fixture에는 실제 비밀·토큰·프로바이더 이름 리터럴·경쟁 제품명을 넣지 않고 합성 ID(`provider-alpha`, `provider-beta`, `provider-gamma`, `provider-next`)만 사용한다.

## 파일 목록

| 파일 | 검증 대상 |
|---|---|
| `01-model-orchestration-capability.json` | `runner.providers[].models[].orchestration` 능력 판정 8개 프로필, 빈 객체·미지 enum `unknown` 폴백 |
| `02-pm-turn-decision.json` | PM 턴 결정 요약(`executionMode`, `reason`, `observability`, `cancelScope`, spawn 플래그, 자율 수준 상한) 및 미래 enum 호환 |
| `03-consult-read-only-tool.json` | `consult_read_only` 4-힌트 `annotations`, 유효 요청·응답(최대 2질문·4,096 B), 거절 케이스 12종(`unknown_field` 포함) |
| `04-native-vs-host-exclusivity.json` | 단일 조정 주체 위반 11종 거절, `unknown` + `humanApproved: true` fail-closed, D22 S0-Models 검증 수치(5모델·반례 0·변이 53/53) |
| `05-access-control-and-unknown.json` | `sessions.pm_auto_delegation` 예약 표지(`routes: []`, 기본 `disabled`), 호출자 7종 권한 표, `AFDESK_B_OFF=1` 격리, 관찰 신호 비권한화, PM 도구 노출 수 |
