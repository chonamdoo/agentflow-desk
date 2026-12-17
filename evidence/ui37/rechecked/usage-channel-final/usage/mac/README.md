# Mac 계정 스위치와 한도 표시 검증

#1669 baab4af61과 #1716 e4f64edd0의 merge-tree b081a4f6f에 resolution 3개 파일과 toggle.diff를 적용한 임시 통합 사본입니다. 원본 시안은 design/ui/agentflow/index.html의 Mac base-pref1입니다.

- [라이트](off-settings-light.png)와 [다크](off-settings-dark.png)에서 프로바이더 켜기/끄기 스위치를 확인했습니다. 시안과 같은 38 × 22pt, 손잡이 16pt입니다. 설치 상태와 CLI 업데이트 지원 여부는 실제 서버를 따릅니다.
- [서버 한도 상세](off-quotas-dark.png)는 합성 관측값을 격리 서버에 넣고 앱이 실제 API로 읽었습니다. Claude 0%, Codex 주간 37%와 5시간 75%, AGY 미확인을 확인했습니다.
- Tab으로 [초점 이동](off-switch-focus-dark.png) 후 Enter로 껐습니다. [다크 꺼짐](off-switch-off-dark.png)과 [라이트 꺼짐](off-switch-off-light.png)을 확인한 후 Space로 [켰습니다](off-switch-on-light.png). [서버 GET /api/snapshot의 settings.providers.disabled 값](keyboard.txt)이 [] → ["claude"] → []로 바뀌었습니다.
- [관련 단위 시험](unit.txt)을 실행했습니다. 임시 서버와 비활성 GPUI 창의 계측 사본으로 확인했습니다. 운영체제 포인터와 VoiceOver, 실계정, 외부 모델은 사용하지 않았습니다.

[격리 실서버 시험](integration.txt)에서 세 프로바이더의 초기 사용량 미확인과 단일 프로바이더를 껐다 켰을 때 나머지 두 프로바이더의 설정 유지를 확인했습니다.
