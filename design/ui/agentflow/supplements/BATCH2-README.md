# #1042 보완 시안 Batch 2 · 기준 없는 뷰어·스킬·업데이트·승인 상태 정본

기준 시안 `e810204d4`(기존 196장)와 Batch 1(`#1052`, 40장)에 없는 뷰어·오류·빈 목록·권한 거절·숨김 복원 상태만 선별해 정본화했습니다. 기존 196장 `journeys/*.jpg`·`AgentFlow.html`·`Mobile.html`과 Batch 1 파일은 수정하지 않았습니다.

- 원본 HTML: [viewers-and-states.html](viewers-and-states.html) (`SHA-256: fa7a3b4e526512ab155cf698c00fea30eeea44b835157780730fb19ae461bc40`)
- 원본 CSS: [viewers-and-states.css](viewers-and-states.css) (`SHA-256: 36f42175963339a035b895267cb83fa603a1b18a788b8f8b51423e3dae8c9f97`)
- 수치·해시 매니페스트: [batch2-manifest.json](batch2-manifest.json)
- Batch 1 문서: [README.md](README.md)
- 관련 이슈·PR: `#1042` · `#1060`(`#807`) · `#1063`(`#842`) · `#1053`(`#1045`) · `#1065`(`#811`) · `#1049` · `#1051` · `#1062` · `#797`

## 1. 계승한 `e810204d4` 정본 토큰

|구분|데스크톱·웹 다크|데스크톱·웹 라이트|모바일 다크|모바일 라이트|
|---|---|---|---|---|
|바탕 (`--paper`)|`#1c1b22`|`#fcfbfd`|`#1b1a21`|`#f5f4fa`|
|카드 (`--panel`)|`#282731`|`#ffffff`|`#27262f`|`#ffffff`|
|경계 (`--line`)|`#3d3b49`|`#dfdfe8`|`#393741`|`#dedbe9`|
|강조 (`--accent`)|`#c5adff`|`#6442ba`|`#c9afff`|`#6945aa`|
|기본 버튼 (`--primary` / `--on`)|`#b69af8` / `#211838`|`#6745bf` / `#ffffff`|`#b69af8` / `#211838`|`#6745bf` / `#ffffff`|
|포커스 링|`2px solid var(--accent)`|`2px solid var(--accent)`|`2px solid var(--accent)`|`2px solid var(--accent)`|
|기본 버튼 최소 높이|`44px`|`44px`|`48px`|`48px`|

## 2. Batch 2 보완 장면 범위 (28장, 기존 196+40장과 중복 0건)

|장면 ID|해상도|대상 이슈·PR|포함 상태|
|---|---|---|---|
|`stored-page-blocks`|`1280×800`, `1440×900`|`#1060` (`#807`)|`StoredPage` 정상 블록 5종(`KpiGrid`, `SlideDeck`, `DataTable`, `Callout`, `SvgChart`), 무폴링·`sandbox=""` 불활성 표시|
|`stored-page-states`|`1280×800`, `1440×900`|`#1060` (`#807`)|로딩(`loading`), 만료(`expired`), 오류·철회(`error · 410`), `html_subset` 불활성 빈 본문 구분|
|`skills-sync-states`|`1280×800`, `1440×900`|`#1063` (`#842`)|`/agents?tab=skills` `SkillSyncPanel` 4상태(`ready` 제안 있음, `ready` 0건, `error` HTTP 500, `feature_disabled`)|
|`bot-pinned-skills`|`1280×800`, `1440×900`|`#1063` (`#842`)|봇 인스펙터 `BotPinnedSkillsSection` 3상태(목록 있음, 빈 상태 0건, 오류 HTTP 500)|
|`update-entry-states`|`1280×800`, `1440×900`|`#1053` · `#1062`|사이드바 하단 44px 업데이트 배지·축소 레일 아이콘, `checking`(웹/서버 버전 분리), `dismissed` 알림 숨기기 취소, `unconfigured`, `WebRefreshGuideDialog`(초안·첨부 경고)|
|`mobile-update-states`|`360×740`, `390×844`|`#1049` · `#1051`|모바일 업데이트 누락 상태 3종(`checking` 앱/서버 분리, `dismissed` 알림 숨기기 취소 + 토글, `targetMismatch` / 피드 미설정)|
|`approvals-edge-states`|`360×740`, `390×844`|`#1065` (`#811`)|승인 대기 누락 4상태(실제 빈 목록 `Authoritative 0건`, 조회 오류 `HTTP 500`, 읽기 전용 `403 mobile:readonly`, 인증 만료 `401 AuthExpired`)|

## 3. Chromium 실측 요약 (`Google Chrome for Testing 156.0.8078.4`, DPR 1)

- 전체 렌더: **28장** · 스크립트 오류: **0건** · 실측 위반: **0건** · 최대 가로 넘침: **0px**
- 모든 상호작용 버튼은 데스크톱·웹 `>=44px`, 모바일 `>=48px`(아이콘 `44×44px`), `2px solid var(--accent)` 포커스 링, WCAG AA 명암비 `>= 6.60:1`을 충족합니다.

|요소 ID|최소 크기(px)|최소 명암비(AA >= 4.5)|판정|
|---|---:|---:|---|
| `approval-error-retry` | `302.0 × 48.0` | `11.56:1` | 통과 |
| `approval-readonly-approve` | `302.0 × 48.0` | `6.60:1` | 비활성(터치 충족) |
| `approval-reauth-btn` | `302.0 × 48.0` | `6.60:1` | 통과 |
| `close-page-viewer-btn` | `103.2 × 44.0` | `11.03:1` | 통과 |
| `mob-alert-toggle` | `302.0 × 59.8` | `13.78:1` | 통과 |
| `mob-checking-btn` | `302.0 × 48.0` | `11.56:1` | 비활성(터치 충족) |
| `mob-undo-dismiss-btn` | `302.0 × 48.0` | `6.60:1` | 통과 |
| `pinned-empty-upload` | `127.5 × 44.0` | `11.03:1` | 통과 |
| `pinned-error-retry` | `103.5 × 44.0` | `11.03:1` | 통과 |
| `pinned-id-input` | `287.3 × 44.0` | `13.28:1` | 통과 |
| `pinned-import-btn` | `125.5 × 44.0` | `6.60:1` | 통과 |
| `pinned-unpin-btn` | `80.5 × 44.0` | `11.03:1` | 통과 |
| `pinned-unpin-btn-2` | `80.5 × 44.0` | `11.03:1` | 통과 |
| `sidebar-rail-update-notice` | `44.0 × 44.0` | `8.17:1` | 통과 |
| `sidebar-update-notice` | `215.0 × 44.0` | `8.17:1` | 통과 |
| `skills-sync-disabled-btn` | `91.8 × 44.0` | `11.03:1` | 비활성(터치 충족) |
| `skills-sync-empty-refresh` | `103.5 × 44.0` | `11.03:1` | 통과 |
| `skills-sync-error-retry` | `103.5 × 44.0` | `11.03:1` | 통과 |
| `skills-sync-run-btn` | `112.8 × 44.0` | `6.60:1` | 통과 |
| `stored-error-close` | `54.7 × 44.0` | `11.03:1` | 통과 |
| `stored-error-retry` | `80.5 × 44.0` | `11.03:1` | 통과 |
| `stored-expired-reload` | `164.5 × 44.0` | `6.60:1` | 통과 |
| `stored-loading-close` | `54.7 × 44.0` | `11.03:1` | 통과 |
| `update-checking-btn` | `104.2 × 44.0` | `11.03:1` | 비활성(터치 충족) |
| `update-undo-dismiss-btn` | `115.7 × 44.0` | `6.60:1` | 통과 |
| `web-refresh-guide-close` | `50.0 × 44.0` | `11.03:1` | 통과 |
| `web-refresh-guide-confirm` | `52.7 × 44.0` | `6.60:1` | 통과 |

## 4. 보완 실렌더 JPG 및 SHA-256 목록 (28장)

|화면 ID|관련 이슈·PR|해상도|테마|이미지|SHA-256|
|---|---|---|---|---|---|
| `1280-dark-stored-page-blocks` | `#1060 · #807 · #1042` | `1280×800` | `dark` | [renders-b2/1280-dark-stored-page-blocks.jpg](renders-b2/1280-dark-stored-page-blocks.jpg) | `db271dc285fbd8ce7ec6260df2cbda120db63d198fa3e294965e5b2462ffb2f6` |
| `1280-dark-stored-page-states` | `#1060 · #807 · #1042` | `1280×800` | `dark` | [renders-b2/1280-dark-stored-page-states.jpg](renders-b2/1280-dark-stored-page-states.jpg) | `c3af88786bb6d755cb51310986ed11f13bd0d6ad2e0fe136d739dddb81c86850` |
| `1280-dark-skills-sync-states` | `#1063 · #842 · #1042` | `1280×800` | `dark` | [renders-b2/1280-dark-skills-sync-states.jpg](renders-b2/1280-dark-skills-sync-states.jpg) | `59ced136a07ee2978979d50a26856eff28d0af01b82d4f259f0c4f6a7ad22e15` |
| `1280-dark-bot-pinned-skills` | `#1063 · #842 · #1042` | `1280×800` | `dark` | [renders-b2/1280-dark-bot-pinned-skills.jpg](renders-b2/1280-dark-bot-pinned-skills.jpg) | `ffcb0a86ac44cece0d3f913bcbb4b9d4f71090fe47fb9649fdfd3900c1545cbd` |
| `1280-dark-update-entry-states` | `#1053 · #1062 · #1042` | `1280×800` | `dark` | [renders-b2/1280-dark-update-entry-states.jpg](renders-b2/1280-dark-update-entry-states.jpg) | `72f4a380032b9793ea9b0aa7db034788e40ca05a7ff5940aa10194b9e93110c1` |
| `1280-light-stored-page-blocks` | `#1060 · #807 · #1042` | `1280×800` | `light` | [renders-b2/1280-light-stored-page-blocks.jpg](renders-b2/1280-light-stored-page-blocks.jpg) | `0baab2218b703c41d303755df1a4141661409c087beb97a7002eedf57d34d1c4` |
| `1280-light-stored-page-states` | `#1060 · #807 · #1042` | `1280×800` | `light` | [renders-b2/1280-light-stored-page-states.jpg](renders-b2/1280-light-stored-page-states.jpg) | `afbd1e3e1c720853298897a6085cae08c58d433e9995d150c28cacd9ed079033` |
| `1280-light-skills-sync-states` | `#1063 · #842 · #1042` | `1280×800` | `light` | [renders-b2/1280-light-skills-sync-states.jpg](renders-b2/1280-light-skills-sync-states.jpg) | `cee0a505126a2f5ef4106d20c1d93d4108c08b952d03e2bf6f2929fcf8f46b62` |
| `1280-light-bot-pinned-skills` | `#1063 · #842 · #1042` | `1280×800` | `light` | [renders-b2/1280-light-bot-pinned-skills.jpg](renders-b2/1280-light-bot-pinned-skills.jpg) | `d2aae4bbda878fff5992a1abdc3ada433972b6145f83fe6e93178d875eb9e738` |
| `1280-light-update-entry-states` | `#1053 · #1062 · #1042` | `1280×800` | `light` | [renders-b2/1280-light-update-entry-states.jpg](renders-b2/1280-light-update-entry-states.jpg) | `a03fcd47ba4ff1230d05696f7413a260bc5017c45583a066123a55dbf035e4ca` |
| `1440-dark-stored-page-blocks` | `#1060 · #807 · #1042` | `1440×900` | `dark` | [renders-b2/1440-dark-stored-page-blocks.jpg](renders-b2/1440-dark-stored-page-blocks.jpg) | `6bb791dfc52c7729c37098e6d72ccf6cdcbbb956ba198838c2c86802b8b7f03f` |
| `1440-dark-stored-page-states` | `#1060 · #807 · #1042` | `1440×900` | `dark` | [renders-b2/1440-dark-stored-page-states.jpg](renders-b2/1440-dark-stored-page-states.jpg) | `df2baeced3579f43983f7a8528f86c1c3595dae2fb4ea62e141c9c44c61836e1` |
| `1440-dark-skills-sync-states` | `#1063 · #842 · #1042` | `1440×900` | `dark` | [renders-b2/1440-dark-skills-sync-states.jpg](renders-b2/1440-dark-skills-sync-states.jpg) | `028de06c0c182cd199e4cc1fa9d5a3b59269c8545c00ef948b03d922bd52a0c7` |
| `1440-dark-bot-pinned-skills` | `#1063 · #842 · #1042` | `1440×900` | `dark` | [renders-b2/1440-dark-bot-pinned-skills.jpg](renders-b2/1440-dark-bot-pinned-skills.jpg) | `74cc9d7c58b1cb1ddf74866a61461bf911275d0c2e026cdf5efc5968f0695a5e` |
| `1440-dark-update-entry-states` | `#1053 · #1062 · #1042` | `1440×900` | `dark` | [renders-b2/1440-dark-update-entry-states.jpg](renders-b2/1440-dark-update-entry-states.jpg) | `844cdd1aba6797883e23d5b0c78db4e9d3258ea763f9b0d139241e65560d6c82` |
| `1440-light-stored-page-blocks` | `#1060 · #807 · #1042` | `1440×900` | `light` | [renders-b2/1440-light-stored-page-blocks.jpg](renders-b2/1440-light-stored-page-blocks.jpg) | `d1fddb1a0ab5054a88e728863feee55f341bf0691c280b05437f5a4bb5b41033` |
| `1440-light-stored-page-states` | `#1060 · #807 · #1042` | `1440×900` | `light` | [renders-b2/1440-light-stored-page-states.jpg](renders-b2/1440-light-stored-page-states.jpg) | `bb2e688ad13cb580d5c23c013a9c7fc686d57f825a6480dcbb8e438c514feda6` |
| `1440-light-skills-sync-states` | `#1063 · #842 · #1042` | `1440×900` | `light` | [renders-b2/1440-light-skills-sync-states.jpg](renders-b2/1440-light-skills-sync-states.jpg) | `a37fe599049a71482a0a74d4fff6d069c47e72a519d93d61516bfe8c3620af3a` |
| `1440-light-bot-pinned-skills` | `#1063 · #842 · #1042` | `1440×900` | `light` | [renders-b2/1440-light-bot-pinned-skills.jpg](renders-b2/1440-light-bot-pinned-skills.jpg) | `0b4f939b6ad080c50c2adb40dea621efabf1a1902f48b31ecd9cfe6c27921bba` |
| `1440-light-update-entry-states` | `#1053 · #1062 · #1042` | `1440×900` | `light` | [renders-b2/1440-light-update-entry-states.jpg](renders-b2/1440-light-update-entry-states.jpg) | `a7d4ba286ab384409803c614cc0ba41f7b514a39496b4f498c5f9e84856b2aea` |
| `360-dark-mobile-update-states` | `#1049 · #1051 · #1042` | `360×740` | `dark` | [renders-b2/360-dark-mobile-update-states.jpg](renders-b2/360-dark-mobile-update-states.jpg) | `62a4489eb2c90c686621dfffd66659c64d6174a5d0a26010dbd1420784db5262` |
| `360-dark-approvals-edge-states` | `#1065 · #811 · #1042` | `360×740` | `dark` | [renders-b2/360-dark-approvals-edge-states.jpg](renders-b2/360-dark-approvals-edge-states.jpg) | `2329ab72027d3e2b7c9488ec93caa57b476c4c242a90c369ea17cdbe1273d727` |
| `360-light-mobile-update-states` | `#1049 · #1051 · #1042` | `360×740` | `light` | [renders-b2/360-light-mobile-update-states.jpg](renders-b2/360-light-mobile-update-states.jpg) | `914b646e12b4bea919403fe62ae9b6075994955a9becc307372d5850cf8bf9e0` |
| `360-light-approvals-edge-states` | `#1065 · #811 · #1042` | `360×740` | `light` | [renders-b2/360-light-approvals-edge-states.jpg](renders-b2/360-light-approvals-edge-states.jpg) | `0dc0ab10a1e65251dab296e3463223d0370575a24a69a38466025cdc60f70bdc` |
| `390-dark-mobile-update-states` | `#1049 · #1051 · #1042` | `390×844` | `dark` | [renders-b2/390-dark-mobile-update-states.jpg](renders-b2/390-dark-mobile-update-states.jpg) | `e7310ae046c50edd4263cbbe3d77b0aba9cd0609c4eefc9a54ddc07be86aa129` |
| `390-dark-approvals-edge-states` | `#1065 · #811 · #1042` | `390×844` | `dark` | [renders-b2/390-dark-approvals-edge-states.jpg](renders-b2/390-dark-approvals-edge-states.jpg) | `e7b3d6ae3543096ed67c628e4af92df48eb0a4ce76965cfb3b15c29d5f00a404` |
| `390-light-mobile-update-states` | `#1049 · #1051 · #1042` | `390×844` | `light` | [renders-b2/390-light-mobile-update-states.jpg](renders-b2/390-light-mobile-update-states.jpg) | `be867aa3b9e952090accc0bb8db5c4264a663dcc6189949fc1060b77974ee4f2` |
| `390-light-approvals-edge-states` | `#1065 · #811 · #1042` | `390×844` | `light` | [renders-b2/390-light-approvals-edge-states.jpg](renders-b2/390-light-approvals-edge-states.jpg) | `3e9b1e38a83d468922533facc3685cb32a57440269d96d062404ca33135ee756` |

## 5. 검증 범위와 미확인 항목

- [미확인] 본 문서는 `#1042` 대조 기준용 정적 HTML/CSS 보완 시안입니다. 실제 서버 응답·만료 타이머·승인 거절·네이티브 기기 픽셀 대조는 각 제품 PR(`#1060`, `#1063`, `#1053`, `#1065`, `#1049`, `#1051`, `#1062`)에서 별도 검증합니다.
