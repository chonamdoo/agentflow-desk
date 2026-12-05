# app/: 웹 클라이언트와 러너 작업 안내

> 서버는 이 폴더에 없다. Desk 서버는 Rust `server-rs/`(`af-desk-server`, `af-desk-db`)이고, TS 서버(`apps/server`)와 TS CLI(`apps/cli`)는 `1c2b7368e`에서, Electron 데스크톱(`apps/desktop`)은 `c23a631e8`에서 지웠다. 데스크톱은 `experiments/desk-gpui/`다. 저장소 전체 규칙은 루트 `AGENTS.md`를 먼저 따른다.

이 파일은 `app/` 아래 남은 TypeScript 패키지(웹, 러너, 공용 패키지)를 고칠 때만 쓴다. 이전 upstream 안내와 사용자 문서는 `docs/archive-upstream/`에 보관했다. 보관본은 지금 코드와 다르므로 구현 근거로 쓰지 않는다. `docs/factory-loop.md`는 웹 앱이 번들하는 화면 안 안내라서(`apps/web/src/lib/factory-guide.ts:6`) 제자리에 둔다.

## 구성

```
apps/
  web/        React 19 + Vite 웹 클라이언트
  runner/     러너 프로세스: 프로바이더 세션, 이벤트 기록, 잠금 파일
packages/
  contracts/  경계를 넘는 모든 것의 zod 스키마
  providers/  프로바이더 어댑터와 Fake 프로바이더
scripts/      경계 린트(lint-*.mjs), 릴리스 보조 스크립트
changes/      변경 기록 조각
```

주요 진입점:
- 웹 셸: `apps/web/src/components/shell/`
- 러너: `apps/runner/src/runner.ts`(`startRunner`), 프로세스 진입 `src/main.ts`
- 계약: `packages/contracts/src/`

## 명령

Node 24 이상, pnpm 10(`corepack enable`).

| 명령 | 하는 일 |
|---|---|
| `pnpm install` | 워크스페이스 설치 |
| `pnpm dev` | 웹 Vite 개발 서버. API는 `CODEDEN_SERVER_URL`(기본 `http://127.0.0.1:4318`)로 넘긴다. 서버는 `server-rs`의 `af-desk-server`를 따로 띄운다 |
| `pnpm build` / `pnpm typecheck` / `pnpm lint` / `pnpm test` | 빌드, 타입 검사, Biome와 경계 린트, Vitest |
| `pnpm e2e` | 빌드 뒤 Playwright(`apps/web/e2e`). 서버는 `server-rs/target/{release,debug}/af-desk-server` 또는 `AFDESK_SERVER_BIN`을 쓴다 |
| `pnpm desktop:dev` / `pnpm desktop:build` | `experiments/desk-gpui/scripts/`의 GPUI 실행·번들 스크립트를 부른다 |

## 규칙

- **계약 먼저.** 새 메시지, 이벤트, 엔티티, 설정은 쓰기 전에 `packages/contracts`에 더한다.
- **무거운 UI는 필요할 때 읽는다.** 터미널, diff 뷰어, 코드 편집기는 `apps/web/src/components/on-demand.tsx`로만 불러온다. `apps/web/test/entry-chunk.test.ts`가 검사한다.
- **다른 제품 이름을 쓰지 않는다**(`docs/adr/0008-design-system-ssot-and-shared-components.md`).
- **시험은 결정론적으로.** 실제 모델 호출 없이 Fake 프로바이더를 쓴다.
- **커밋**은 conventional commits. 커밋 전에 루트에서 `sh tools/lint-diff.sh --staged`가 0 위반이어야 한다.
