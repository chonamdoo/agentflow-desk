# 모바일 패널과 시스템 바 대조

- Android #1651 단독 커밋 `afb2fd4d77a3b681e18392ac5c1ef967855618b7` [서랍 열기·닫기](trial-verification.md)
- Android #1636 `f2efc3dd1`과 #1651 임시 통합 [배경](integrated-verification.md) · [3탭과 키보드](verification.md)
- [iOS #1643 실제 화면](../1643-ios/README.md) · [두 플랫폼 경계 실측](edges.csv)

양쪽 x축에서 너비 16, 높이 2의 구간 최빈색을 확인했다. 단위는 Android dp, iOS pt다. 상단 경계는 안팎 2씩, 하단 경계도 안팎 2씩 측정했다. iOS x=102·354, y=47·810. Android x=102·341, y=24·692 또는 716. 안쪽은 패널이며 오른쪽에는 어두운 배경이 있다. 키보드가 닫힌 상태에서 측정했다. 라이트 모드의 오른쪽 배터리 아이콘 대비는 별도 문제로 남는다.
