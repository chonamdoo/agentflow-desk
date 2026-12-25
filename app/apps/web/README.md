# @codeden/web

The CodeDen web UI: a React 19 + Vite single-page app that the CodeDen server serves. Commands are in the repository's `AGENTS.md` (`pnpm dev`, `pnpm build`, `pnpm test`).

## Keeping the first load small

Phones and tablets open CodeDen over plain http on the LAN or a VPN, where no service worker caches the app. Every first load downloads and parses whatever the entry chunk (and the chunks `index.html` preloads) holds before Home, the inbox or a session can render. Keep heavy code out of it:

- **Pages load on demand.** Every page in `src/router.tsx` is a `lazyRouteComponent`. The router fetches a page's chunk before it shows the route, and when a link to it is hovered or focused, so pages don't flash a loading state. Add new pages the same way, and keep `validateSearch` helpers in a small module of their own (like `src/routes/agent-tabs.ts`) so the router doesn't import the page.
- **Heavy panels load on demand.** Libraries only some panels need are imported through `src/components/on-demand.tsx`: the terminal (`@xterm/*`), the diff viewer (`@pierre/diffs`), the code editor (`@codemirror/*`) and the Factory view's Floor mode (`three`). Charts (`recharts`) are used only by their own pages. To add one, export a `lazyComponent` there with a fallback sized like the component, and import that instead of the module.
- **Never import a heavy module statically** from the shell, the router or anything else the entry reaches, not even through a helper module that also imports it. `import type` is fine: it is erased at build time.
- **The test guards it.** `test/entry-chunk.test.ts` walks the static imports from `src/main.tsx` and fails, showing the import chain, when one of these libraries becomes reachable from the entry again. Add a new heavy library to its list.
- **Updates.** A tab that was open across an update still asks for the old chunk names. For a page the app reloads once; for a panel it shows a reload prompt (`ChunkErrorBoundary` in `src/components/common/lazy-component.tsx`).

`pnpm --filter @codeden/web build` prints every chunk's size; `index-*.js` is the entry.

## e2e 실행 조건

- `AFDESK_TEST_DISCOVERY_BIN_CLAUDE`·`_CODEX`·`_AGY`를 `/nonexistent`로 두고 돌리지 않아요. 프로바이더 목록이 비어 `new-session-starters` 같은 시험이 실패해요.
- `health-studio` 시험 전에 `cargo build --manifest-path server-rs/Cargo.toml -p af-desk-tools --bin af-skill-eval-loop`를 돌려요. 다른 폴더에 빌드했다면 `AF_SKILL_EVAL_LOOP_BIN`에 그 실행 파일 경로를 넣어요.
