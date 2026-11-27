# 이 저장소에서 일하는 에이전트를 위한 지침

1. **먼저 읽는다.** `design/SPEC/IMPLEMENTER-GUIDE.md` → `design/SPEC/CONTRACTS.md` → 맡은 단계의 `design/SPEC/M<n>.md`. 배경이 필요할 때만 `design/DESIGN.md`를 본다. 코드 작성·수정·리뷰 시에는 `docs/adr/0001-coding-and-design-principles.md`(기본 점검 기준 10항목·8가지 설계·작성 원칙)도 함께 지킨다. `agentFlow` 커밋 전에는 변경분만 `sh tools/lint-diff.sh --staged`로 안티패턴·주석 린트를 통과시킨다.
2. **일은 이슈 단위로 한다.** 에픽 이슈의 하위 이슈 하나 = 패키지 하나 = 브랜치 하나 = PR 하나. 하위 이슈 본문의 "수락 명령"과 그 출력을 PR에 붙인다.
3. **절대 규칙**(전체는 IMPLEMENTER-GUIDE §3에 있다)
   - 상태를 바꾸는 것은 `af` 동사뿐이다. 원장 파일을 직접 고치지 않는다. TypeScript 쪽에 두 번째 코어를 만들지 않는다.
   - 완료는 `run.done`뿐이다. 자기 신고는 완료가 아니다.
   - 시험을 약하게 만들거나 skip·xfail로 통과시키지 않는다. 미실행은 통과가 아니다.
   - 장치를 끄면 실패하지 않는 시험을 쓰지 않는다.
   - 비밀(로그인 파일, 토큰, 서명 인증서)을 읽거나 옮기거나 커밋하지 않는다.
   - **GitHub CI를 돌리지 않는다(2026-12-02 전).** PR을 열기 전에 아래 명령의 결과가 전부 `disabled_manually`인지 확인한다. 아니면 PR을 열지 않고 사람에게 묻는다.
     ```bash
     gh api repos/<owner>/<repo>/actions/workflows --jq '.workflows[].state'
     ```
   - 남의 프로세스를 cgroup에 넣거나 신호를 보내지 않는다. 특히 root로 실험할 때 PID 1을 건드리지 않는다.
   - 유료 모델 호출 시험을 쓰지 않는다.
   - `CONTRACTS.md`와 다르게 구현해야 할 것 같으면 멈추고 묻는다.
4. **멈추고 묻는 조건**은 IMPLEMENTER-GUIDE §5를 따른다. 묻는 글에는 세 가지를 쓴다: 하려던 것, 막는 것(명령과 출력), 고를 수 있는 길과 각각의 영향.
5. 중단 절차를 바꿔야 할 것 같으면 코드보다 먼저 `design/model/src/bin/abort_model.rs`를 고치고 다시 돌려(`cargo run --release --manifest-path design/model/Cargo.toml --bin abort_model`) 반례가 없는 것을 본다.
