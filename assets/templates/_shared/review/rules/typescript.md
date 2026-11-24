# TypeScript / JavaScript Review Rules

Focus on runtime logic, async races, security boundaries, and contract drift that `tsc` and `biome`/`eslint` do not prove.

- **Type-assertion bypasses**: Flag `as any`, `as unknown as T`, or non-null `!` on external API, JSON, IPC, or DOM inputs where malformed data causes silent corruption or runtime crashes.
- **Async & timer leaks**: Check unhandled promise rejections, missing `AbortSignal`/cleanup on intervals/listeners/subscriptions, stale closure captures, and out-of-order async responses overwriting newer state.
- **Security & injection**: Flag unsanitized HTML (`dangerouslySetInnerHTML`, `innerHTML`), shell/command string interpolation, path traversal (`path.join` without containment check), prototype pollution, and secret leakage in logs or client bundles.
- **Boundary & state consistency**: Check missing `404`/`403`/`409`/`413` guards, partial multi-step state updates without rollback, and React effect dependency bugs causing infinite loops or dropped updates.
- **Caller-breaking changes**: When exported types, route contracts, default flags, or CLI options change or are deleted, verify every caller and test in the workspace matches.
