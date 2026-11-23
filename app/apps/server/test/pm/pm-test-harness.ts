import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import type { Role } from "@codeden/contracts";
import type { AfBoardAllSnapshot, AfBoardRunRow } from "../../src/af/projection-db";
import type { AfCall, AfInvokerLike, AfResult } from "../../src/af/routes-table";
import {
  isLoginShellPathApplied,
  markLoginShellPathApplied,
  resetLoginShellPathApplied,
} from "../../src/af/tools";
import { startServer } from "../../src/server";
import {
  RUNNER_REQUEST_TIMEOUT_FLOOR_MS,
  TOKEN,
  waitForAfProjectionReady,
} from "../support/harness";
import { removeTree } from "../support/remove-tree";

export interface AfPmHarness {
  home: string;
  repo: string;
  stateRoot: string;
  afProjectId: string;
  projectId: string;
  calls: AfCall[];
  board: AfBoardAllSnapshot;
  setResponder: (fn: (call: AfCall) => Promise<AfResult> | AfResult) => void;
  setBoard: (board: AfBoardAllSnapshot) => Promise<void>;
  callTool: (
    role: Role,
    name: string,
    args: unknown,
    sessionId: string | null,
    projectId?: string | null,
  ) => ReturnType<Awaited<ReturnType<typeof startServer>>["services"]["tools"]["call"]>;
  api: (method: string, path: string, body?: unknown) => Promise<{ status: number; body: unknown }>;
  server: Awaited<ReturnType<typeof startServer>>;
  close: () => Promise<void>;
}

export async function startAfPmHarness(opts: { afProjectId?: string } = {}): Promise<AfPmHarness> {
  const prevLoginShellApplied = isLoginShellPathApplied();
  markLoginShellPathApplied();
  const home = mkdtempSync(join(tmpdir(), "codeden-af-pm-"));
  const repo = join(home, "repo");
  const stateRoot = join(home, "af-state");
  const afProjectId = opts.afProjectId ?? "af_proj_1";
  mkdirSync(repo, { recursive: true });
  mkdirSync(stateRoot, { recursive: true });
  const git = (...args: string[]) => execFileSync("git", ["-C", repo, ...args], { stdio: "pipe" });
  git("init", "-q", "-b", "main");
  git("config", "user.email", "test@example.com");
  git("config", "user.name", "Test");
  writeFileSync(join(repo, "README.md"), "# test\n");
  git("add", ".");
  git("commit", "-q", "-m", "init");

  const calls: AfCall[] = [];
  let board: AfBoardAllSnapshot = {
    schema: "af-board/1",
    state_root: stateRoot,
    projects: [
      {
        id: afProjectId,
        path: repo,
        board: {
          runs: [],
          cards: [],
          requests: [],
          prs: [],
          roles: [],
        },
      },
    ],
  };

  let customResponder: ((call: AfCall) => Promise<AfResult> | AfResult) | undefined;
  const invoker: AfInvokerLike = {
    resolveStateRoot: async () => stateRoot,
    af: async (call) => {
      calls.push(call);
      if (call.argv[0] === "status" && call.argv.includes("--watch")) {
        return new Promise<AfResult>((resolve) => {
          const done = () => resolve({ code: 0, stdout: "", stderr: "", timedOut: false });
          if (call.signal?.aborted) {
            done();
            return;
          }
          call.signal?.addEventListener("abort", done, { once: true });
        });
      }
      if (call.argv[0] === "status" && call.argv.includes("--board")) {
        if (customResponder) {
          const override = await customResponder(call);
          return override;
        }
        return { code: 0, stdout: `${JSON.stringify(board)}\n`, stderr: "", timedOut: false };
      }
      if (call.argv[0] === "host" && call.argv[1] === "id") {
        return { code: 0, stdout: "test-host\n", stderr: "", timedOut: false };
      }
      if (customResponder) {
        return customResponder(call);
      }
      return { code: 0, stdout: '{"ok":true}\n', stderr: "", timedOut: false };
    },
  };

  const server = await startServer({
    port: 0,
    dataDir: join(home, "data"),
    token: TOKEN,
    enableFakeProvider: true,
    waitForRunner: true,
    secrets: "memory",
    checkSetupOnStart: false,
    userHome: home,
    realtimeFlushMs: 10,
    runnerRequestTimeoutFloorMs: RUNNER_REQUEST_TIMEOUT_FLOOR_MS,
    afInvoker: invoker,
  });
  await waitForAfProjectionReady(server);

  const api = async (method: string, path: string, body?: unknown) => {
    const res = await fetch(`${server.url}/api${path}`, {
      method,
      headers: { authorization: `Bearer ${TOKEN}`, "content-type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    return { status: res.status, body: (await res.json()) as unknown };
  };

  const snapRes = (await api("GET", "/snapshot")).body as {
    projects: Array<{ id: string; path: string }>;
  };
  const projectId = snapRes.projects[0]?.id ?? afProjectId;

  return {
    home,
    repo,
    stateRoot,
    afProjectId,
    projectId,
    calls,
    board,
    setResponder: (fn) => {
      customResponder = fn;
    },
    setBoard: async (next) => {
      board = next;
      await server.projector?.refresh();
    },
    callTool: (role, name, args, sessionId, pid = projectId) =>
      server.services.tools.call(name, args, {
        role,
        sessionId: sessionId ?? "",
        projectId: pid,
        caller: "mcp",
        signal: new AbortController().signal,
      }),
    api,
    server,
    close: async () => {
      try {
        await server.close({ stopRunner: true });
      } finally {
        if (!prevLoginShellApplied) resetLoginShellPathApplied();
      }
      await removeTree(home);
    },
  };
}

export function writeLockedFakeAf(
  stateRoot: string,
  scriptBody: string,
): {
  afPath: string;
  fakeDir: string;
} {
  const fakeDir = dirname(stateRoot);
  const afPath = join(fakeDir, "af");
  const claudePath = join(fakeDir, "claude");
  writeFileSync(afPath, scriptBody, { mode: 0o755 });
  writeFileSync(claudePath, "#!/bin/sh\necho fake-claude\n", { mode: 0o755 });
  return { afPath, fakeDir };
}

export function makeRunRow(
  overrides: Partial<AfBoardRunRow> & Pick<AfBoardRunRow, "run" | "card_state" | "desired">,
): AfBoardRunRow {
  return {
    intent_pending: false,
    origin: null,
    request_id: null,
    attempt: null,
    waiting_on: "",
    scope: { frozen: false, leaves: [] },
    cleanup: { pending: [], recovery: [] },
    lock: { held: false },
    ...overrides,
  };
}
