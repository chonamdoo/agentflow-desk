/**
 * Runner process entry. Started detached by the server:
 *   node main.js --home <dir> [--fake] [--no-builtin] [--replay <fixture.json>] [--mcp-upstream <url>]
 *     [--opencode <path to the opencode executable>] [--backend <local|docker|upstash-box>]
 */
import { parseArgs } from "node:util";
import { RunnerBackendId } from "@codeden/contracts";
import { applyLoginShellPath } from "@codeden/providers";
import { runnerArgOptions } from "./lock";
import { startRunner } from "./runner";

const { values } = parseArgs({
  options: {
    home: runnerArgOptions.home,
    fake: runnerArgOptions.fake,
    /** Skip the real Claude Code / Codex adapters (tests that only use Fake or Replay). */
    "no-builtin": runnerArgOptions["no-builtin"],
    /** Serve a recorded fixture as the `replay` provider (repeatable). */
    replay: runnerArgOptions.replay,
    "mcp-upstream": runnerArgOptions["mcp-upstream"],
    /** Run OpenCode from this executable (an install outside PATH, or the fake in tests). */
    opencode: runnerArgOptions.opencode,
    /** Where this runner runs (a sandbox backend starts it with its own id). Default `local`. */
    backend: runnerArgOptions.backend,
  },
  allowPositionals: false,
});

const home = values.home ?? process.env.CODEDEN_HOME;
if (!home) {
  console.error("codeden runner: --home or CODEDEN_HOME is required");
  process.exit(2);
}
const backend = RunnerBackendId.safeParse(values.backend ?? "local");
if (!backend.success) {
  console.error(`codeden runner: unknown --backend "${values.backend}"`);
  process.exit(2);
}

const log = (m: string) => console.log(`[${new Date().toISOString()}] ${m}`);

// The real agent CLIs, terminals and git run with the user's login-shell PATH, even when the
// app that started this runner was opened from the Dock or Finder (tests run `--no-builtin`).
if (!values["no-builtin"]) await applyLoginShellPath();

try {
  const runner = await startRunner({
    home,
    backend: backend.data,
    enableFakeProvider: values.fake,
    builtinProviders: !values["no-builtin"],
    replayFixtures: values.replay,
    openCodeExecutable: values.opencode,
    mcpUpstreamUrl: values["mcp-upstream"],
    sweepDescendants: true,
    log,
    onShutdown: (error) => process.exit(error ? 1 : 0),
  });
  let stopping = false;
  for (const signal of ["SIGINT", "SIGTERM", "SIGHUP", "SIGBREAK"] as const) {
    process.on(signal, () => {
      if (stopping) return;
      stopping = true;
      log(`runner: received ${signal}`);
      setTimeout(() => process.exit(1), 60_000).unref();
      void runner.close().then(
        () => process.exit(0),
        (error: unknown) => {
          log(`runner shutdown failed: ${String(error)}`);
          process.exit(1);
        },
      );
    });
  }
} catch (error) {
  log(`failed to start: ${error instanceof Error ? error.message : String(error)}`);
  process.exit(1);
}
