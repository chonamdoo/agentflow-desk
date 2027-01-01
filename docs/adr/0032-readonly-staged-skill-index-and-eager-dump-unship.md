---
status: superseded
date: 2026-12-08
superseded_by: ADR-0031
scope: agentflow-desk (server-rs/crates/af-desk-server, agent_instructions, session_runner, providers)
---

# ADR-0032: 읽기 전용 스킬 스테이징과 1줄 목차 (대체됨)

[`ADR-0031`](0031-core-skill-mcp-desk-integration.md)로 합쳤다(2027-01-01, #5024). 이 문서의 규칙을 새 작업의 근거로 쓰지 않는다.

| 찾는 내용 | 지금 있는 곳 |
|---|---|
| 직접 지정한 스킬의 선택 규칙 (#2088, 옛 §5) | ADR-0031 §5 |
| 본문을 미리 넣지 않는 까닭과 실측, 스테이징을 그만 쓴 경위 (옛 §1–§3) | ADR-0031 §6 |
| 영구 경계와 삭제 조건 (옛 §4) | ADR-0031 §2 |
| 작업자별 스킬 조회 규칙 (#4794) | `design/SPEC/CONTRACTS.md` §7.6 |

대체된 이유는 둘이다. 세션 경로가 #4819에서 `af_skills` 조회로 바뀌어 스테이징을 더는 쓰지 않는다. 같은 스킬 전달 결정을 두 ADR에 나눠 적으면 서로 어긋난다.

원문은 `git show da6736179f:docs/adr/0032-readonly-staged-skill-index-and-eager-dump-unship.md`로 본다.
