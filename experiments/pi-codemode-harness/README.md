# Pi RPC & QuickJS-WASI Codemode Experiment Harness (`AFDESK_EXPERIMENT_PI=1`)

AgentFlow Desk Issue #211 P2 실험 전용 하네스입니다. Desk 코어(`SupportedProvider`)나 기본 런타임에는 포함되지 않으며, 격리된 `experiments/pi-codemode-harness/` 디렉터리에서만 실행합니다.

This isolated experiment harness evaluates Pi RPC mode and `@earendil-works/pi-codemode` (QuickJS-WASI) against Desk's read-only loopback MCP server (`afdesk_ro`) for Issue #211 P2.

## Modules

- `src/desk-ro-client.ts`: Loopback-only (`127.0.0.1` / `localhost` / `[::1]`, HTTP only) JSON-RPC 2.0 client for `afdesk_ro` (`AFDESK_RO_URL`, `AFDESK_RO_TOKEN`) with response byte cap, `tools/list` (`inputSchema` + `outputSchema`), and `tools/call` (`structuredContent` + `content` + `isError`).
- `src/readonly-extension.ts`: Controlled Pi extension factory exposing only the 4 read-only Desk tools (`get_project_brief`, `get_qa_status`, `list_incomplete_items`, `get_af_runs`) plus hardened `codemode` (`models: false`, no `appendEntry` persistence), blocking `user_bash` unconditionally (`bash_disabled_in_readonly_experiment`), and blocking non-allowlisted tool calls.
- `src/pi-rpc-runner.ts`: Env-gated (`AFDESK_EXPERIMENT_PI=1`) Pi RPC launcher with ephemeral `--agent-dir` and `TMPDIR` cleanup, minimal explicit child `env` (never spreading `process.env`), strict LF-only JSONL framing (safe against `U+2028`/`U+2029`), outbound RPC command allowlist (`prompt`, `get_state`, `get_session_stats`, `abort`), pre-prompt `get_state` active-tool verification, `details.calls` (`<toolCallId>/<n>`) extraction, `agent_settled` wait, `get_session_stats` collection, and stdin EOF orderly shutdown.
- `src/stage2-sandbox-bridge.ts`: Stage 2a reference wrapper around `@earendil-works/pi-codemode` (`CodemodeSandbox` QuickJS-WASI) with hardened defaults (`memoryLimitBytes: 64 MiB`, `timeoutMs: 15s`, `maxSubCalls: 6`, no `globals`, empty `store` + discarded `storeWrites`, TypeScript declarations rendered from `outputSchema`).

## Security Boundaries / 보안 경계

1. **Opt-in Env Gate**: `PiRpcRunner` refuses to spawn unless `AFDESK_EXPERIMENT_PI=1`.
2. **Loopback Only**: `DeskRoClient` rejects non-loopback hosts, non-`http:` protocols, and embedded URL credentials.
3. **Minimal Environment**: Child process `env` receives only `PATH`, `TMPDIR`, `AFDESK_RO_URL`, `AFDESK_RO_TOKEN`, and the single requested experiment provider API key variable. Parent secrets are never inherited.
4. **Strict Tool & Command Allowlists**: Only `codemode` and the 4 read-only `afdesk_ro` tools may be registered or active; `user_bash` and outbound `bash` RPC commands are unconditionally rejected.
5. **No Persistence / No Model Calls Inside Sandbox**: QuickJS-WASI runs with `models: false`, no `globals`, empty `store`, discarded `storeWrites`, 64 MiB heap limit, 15s timeout, and a 6 sub-call cap.

## Offline Verification

```bash
cd experiments/pi-codemode-harness
npm run typecheck
npm test
```

Automated tests run 100% offline with local loopback mocks and real QuickJS-WASI execution (zero paid LLM calls).
