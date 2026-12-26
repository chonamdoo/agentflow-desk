# 프로바이더 로그인 세션 · N-계정 능력 표 공용 fixture (`v1`)

`CONTRACTS.md` `§7.6` · `§26.7` · `§28`과 `ADR-0028`의 D20 S0 계약을 서버·Web·Mac·iOS·Android가 같은 기준으로 검증하는 공용 데이터다.

## 공통 불변식

- 모든 현행·향후 프로바이더와 모델은 동일한 능력 표 기반 N-계정(`officialLogin && identityVerification && isolatedMultiProfile`) 계약을 따른다. `×2` 고정 상한과 프로바이더 이름 분기를 두지 않는다.
- 미검증 능력 필드는 모두 기본값 `false`로 닫는다.
- 자동 전환·무음 대체·다른 계정 원문 전달·토큰 중계는 모든 제공자에서 영구 금지한다.
- fixture에는 실제 비밀·토큰·이메일·경쟁 제품명을 넣지 않고 합성 ID(`provider-alpha`, `provider-single`, `provider-next`)만 사용한다.

## 파일 목록

| 파일 | 검증 대상 |
|---|---|
| `01-legacy-copy-command.json` | 기존 `{}`(및 `rebind`) 명령 복사 요청·응답 하위 호환(`shellCommand`·`envRemove` 포함/생략) |
| `02-login-session-requests.json` | `start`·`status`·`cancel` 유효 요청과 미허용 필드·액션 거절 케이스 |
| `03-login-session-states.json` | 상태 기계(`starting`→`awaiting_user`→`verifying`→`succeeded`/`failed`/`cancelled`/`expired`), `deduplicated`, `recheckRequired`, `authGeneration` 펜싱 |
| `04-access-control-errors.json` | 호출자 권한 표(`local_owner`, `ssh_attach`, `mobile_standard`, `mobile_readonly`, `remote_browser`), 모바일 `403 forbidden`, 자동 전환·전환 차단 오류 코드 |
| `05-capabilities-n-account.json` | 8필드 `ProviderAccountCapabilities`: 전부 `false`, 단일 미검증, 검증 완료 N-계정(3계정 이상), 향후 합성 제공자(`provider-next`) |
