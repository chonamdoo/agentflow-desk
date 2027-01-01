# 기준선 A — v1 Android 스킬 묶음을 현재 v2에 그대로 붙였을 때 (모델 호출 0)

- 날짜: 2026-11-04. af = `claude/friendly-maxwell-jg5b1z` @ `eb90b7a` (x86_64 musl release).
- 앱: `agent-flow-evals-private` `feat/lumi-ui-v1` → `lumi-app-chain/b0.bundle` @ `f133c98` (B0, lumi-app-v1 기준 구현).
- 스킬: `chonamdoo/agent-flow@b421c97` `skills/`에서 Android 8개 + 리뷰 3개 시드, `requires:` 폐쇄로 15개
  (SKILL.md 112,778 B, 디렉터리 201,448 B). project tier(`.agent-flow/project-skills/`)에 복사, `requires:` → `manifest.yaml requires_skills`.
- attach: Android 8개 → plan·work, `code-review`·`architecture-reviewer`·`solid-architecture-review`·`android-code-review` → review.
- profile: `lumi_app_pilot.py`와 같은 gate(build·test 3모듈).

## 관찰

| 단계 | 결과 |
|---|---|
| 앱 `.gitignore`가 `.agent-flow/` 전체를 무시 | `af install`이 "exclude hides a team-tracked path"를 경고(이번엔 **정탐**). 그 줄을 지워야 project skill을 추적할 수 있음 |
| `af skill check` | ok, 오류·경고 0, unattached 15 |
| `af skill attach` ×20 | 전부 수락, **경고 0**. 노드 합계 plan·work 98,770 B, review 47,311 B(의존 폐쇄로 `code-generation-discipline`·`write-for-work` 포함). 노드 상한 128 KiB 미만이라 아무 경고 없음 → W-HOOK 필요 |
| `af start`(기본 예산 8,000) | **V27 거부**: work render 하한 26,238 est_tokens(prefix 3,657 B + criteria 269 + skeleton 333 + skills 100,690) |
| `af start`(team envelope `render.max_tokens: 32000`) | 통과 |
| plan 노드 render | prefix 102,839 B + suffix 2,455 B = **105,294 B, 1,590줄**, 스킬 12개 |
| Claude hook 상한 10,000 B 적용 시 | prefix 전체(규칙·prompt·스킬 12개 본문·spec 참조)가 파일 포인터로 빠지고 suffix 2,455 B만 인라인 → `scope: suffix`. 모델은 스킬 이름만 받고, 105 KB 파일을 직접 읽어야 함 |
| 그 파일 읽기 | 1,590줄로 Claude Read 기본 줄 한도(2,000) 안. 다만 약 26k 토큰이라 Read 1회 토큰 한도에 걸릴 수 있음 `[추정 — 0번 실측 대상]` |

## 결론 (3번 작업의 완료 조건)

같은 앱·같은 15개 스킬·같은 attach로:
1. 기본 예산에서 `start`가 통과한다.
2. 1단계 Claude hook에서 인라인되는 것이 색인 + 규칙(`scope: full`)이고, 스킬 본문은 pin된 파일로 제공된다.
3. 모델이 pin된 파일을 읽으면 `skill.read`로 기록된다(읽음·일부·미관측).
4. reviewer가 review 노드의 4개 스킬(+ 의존)을 inject까지 받는다.
