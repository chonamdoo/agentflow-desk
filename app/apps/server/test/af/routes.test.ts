import { readFileSync } from "node:fs";
import { createServer } from "node:http";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { getRequestListener } from "@hono/node-server";
import { Hono } from "hono";
import { afterEach, describe, expect, it } from "vitest";
import {
  AF_ROUTES,
  type AfCall,
  type AfInvoker,
  type AfResult,
  type BoardAction,
  type ProjectedProject,
  type ProjectedRun,
  type ProjectionReader,
} from "../../src/af/routes-table";
import { type AfRouteDeps, afRoutes } from "../../src/routes/af";

const TEST_DIR = dirname(fileURLToPath(import.meta.url));
const SERVER_SRC_DIR = join(TEST_DIR, "../../src");

const ALL_OPS = [
  "start",
  "abort",
  "abort-run",
  "pause",
  "resume",
  "act",
  "reconcile",
  "close",
  "gc",
  "publish",
  "hold",
  "claim",
  "project-add",
  "project-remove",
  "install",
] as const;

interface TestHarness {
  app: Hono;
  calls: AfCall[];
  setProjects: (projects: ProjectedProject[]) => void;
  setRun: (projectId: string, runId: string, run: ProjectedRun | null) => void;
  setResponder: (fn: (call: AfCall) => Promise<AfResult> | AfResult) => void;
  backgroundErrors: Array<{ op: string; error: unknown }>;
}

function createHarness(
  overrides: Partial<AfRouteDeps> & {
    projects?: ProjectedProject[];
    runs?: Record<string, ProjectedRun>;
  } = {},
): TestHarness {
  const calls: AfCall[] = [];
  const backgroundErrors: Array<{ op: string; error: unknown }> = [];
  let projects: ProjectedProject[] = overrides.projects ?? [
    { id: "proj-1", path: "/tmp/af-repos/proj-1" },
  ];
  const runs = new Map<string, ProjectedRun>(Object.entries(overrides.runs ?? {}));
  let responder: (call: AfCall) => Promise<AfResult> | AfResult = () => ({
    code: 0,
    stdout: '{"ok":true}\n',
    stderr: "",
    timedOut: false,
  });

  const af: AfInvoker = async (call) => {
    calls.push(call);
    return responder(call);
  };

  const projection: ProjectionReader = {
    getProjects: () => projects,
    getRun: (projectId, runId) => runs.get(`${projectId}:${runId}`) ?? null,
  };

  let seq = 0;
  const deps: AfRouteDeps = {
    af,
    projection,
    hostId: "host-desktop-1",
    homeDir: "/tmp/af-home",
    testMode: false,
    newRequestId: () => `00000000-0000-4000-8000-00000000000${++seq}`,
    newCardId: () => `card-gen-${++seq}`,
    onBackgroundError: (op, error) => {
      backgroundErrors.push({ op, error });
    },
    ...overrides,
  };

  const app = new Hono().route("/api", afRoutes(deps));

  return {
    app,
    calls,
    backgroundErrors,
    setProjects: (next) => {
      projects = next;
    },
    setRun: (projectId, runId, run) => {
      const key = `${projectId}:${runId}`;
      if (run === null) runs.delete(key);
      else runs.set(key, run);
    },
    setResponder: (fn) => {
      responder = fn;
    },
  };
}

async function postOp(
  app: Hono,
  op: string,
  body: unknown,
): Promise<{ status: number; json: unknown; text: string }> {
  const res = await app.request(`/api/af/${op}`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: typeof body === "string" ? body : JSON.stringify(body),
  });
  const text = await res.text();
  let json: unknown = null;
  try {
    json = JSON.parse(text);
  } catch {
    json = null;
  }
  return { status: res.status, json, text };
}

interface ScannedTokens {
  comments: string[];
  strings: string[];
  identifiers: string[];
  imports: string[];
}

function scanTypeScriptSource(source: string): ScannedTokens {
  const comments: string[] = [];
  const strings: string[] = [];
  const identifiers: string[] = [];
  const imports: string[] = [];
  let i = 0;
  let expectRegex = true;
  const templateDepths: number[] = [];
  let braceDepth = 0;

  const isIdentStart = (ch: string) => /[A-Za-z_$]/.test(ch);
  const isIdentPart = (ch: string) => /[A-Za-z0-9_$]/.test(ch);

  const readTemplateChunk = () => {
    let text = "";
    while (i < source.length) {
      const ch = source[i] ?? "";
      if (ch === "\\") {
        text += source.slice(i, i + 2);
        i += 2;
        continue;
      }
      if (ch === "`") {
        i += 1;
        strings.push(text);
        expectRegex = false;
        return;
      }
      if (ch === "$" && source[i + 1] === "{") {
        i += 2;
        strings.push(text);
        braceDepth += 1;
        templateDepths.push(braceDepth);
        expectRegex = true;
        return;
      }
      text += ch;
      i += 1;
    }
  };

  while (i < source.length) {
    const ch = source[i] ?? "";
    const next = source[i + 1] ?? "";

    if (ch === " " || ch === "\t" || ch === "\n" || ch === "\r") {
      i += 1;
      continue;
    }

    if (ch === "/" && next === "/") {
      const start = i;
      i += 2;
      while (i < source.length && source[i] !== "\n") i += 1;
      comments.push(source.slice(start, i));
      continue;
    }

    if (ch === "/" && next === "*") {
      const start = i;
      i += 2;
      while (i < source.length && !(source[i] === "*" && source[i + 1] === "/")) i += 1;
      i = Math.min(source.length, i + 2);
      comments.push(source.slice(start, i));
      continue;
    }

    if (ch === "'" || ch === '"') {
      const quote = ch;
      i += 1;
      let text = "";
      while (i < source.length && source[i] !== quote) {
        if (source[i] === "\\") {
          text += source.slice(i, i + 2);
          i += 2;
        } else {
          text += source[i] ?? "";
          i += 1;
        }
      }
      i += 1;
      strings.push(text);
      expectRegex = false;
      continue;
    }

    if (ch === "`") {
      i += 1;
      readTemplateChunk();
      continue;
    }

    if (ch === "/" && expectRegex) {
      i += 1;
      let inClass = false;
      while (i < source.length) {
        const rc = source[i] ?? "";
        if (rc === "\\") {
          i += 2;
          continue;
        }
        if (rc === "[") inClass = true;
        else if (rc === "]") inClass = false;
        else if (rc === "/" && !inClass) {
          i += 1;
          while (i < source.length && /[a-z]/i.test(source[i] ?? "")) i += 1;
          break;
        }
        i += 1;
      }
      expectRegex = false;
      continue;
    }

    if (isIdentStart(ch)) {
      const start = i;
      i += 1;
      while (i < source.length && isIdentPart(source[i] ?? "")) i += 1;
      const ident = source.slice(start, i);
      identifiers.push(ident);
      expectRegex = ident === "return" || ident === "throw" || ident === "case";
      continue;
    }

    if (ch === "{") {
      braceDepth += 1;
      i += 1;
      expectRegex = true;
      continue;
    }

    if (ch === "}") {
      const topTemplateDepth = templateDepths[templateDepths.length - 1];
      if (topTemplateDepth !== undefined && braceDepth === topTemplateDepth) {
        templateDepths.pop();
        braceDepth -= 1;
        i += 1;
        readTemplateChunk();
        continue;
      }
      braceDepth = Math.max(0, braceDepth - 1);
      i += 1;
      expectRegex = false;
      continue;
    }

    if (ch === ")" || ch === "]") {
      i += 1;
      expectRegex = false;
      continue;
    }

    if (/[0-9]/.test(ch)) {
      while (i < source.length && /[0-9a-fA-FxXoObBn_.]/.test(source[i] ?? "")) i += 1;
      expectRegex = false;
      continue;
    }

    i += 1;
    expectRegex = "([,;:=!&|?+-*%^~<>".includes(ch);
  }

  for (const match of source.matchAll(/\bimport\s+[\s\S]*?\bfrom\s+["']([^"']+)["']/g)) {
    const spec = match[1];
    if (spec) imports.push(spec);
  }

  return { comments, strings, identifiers, imports };
}

const activeServers: Array<{ close: () => Promise<void> }> = [];

afterEach(async () => {
  while (activeServers.length > 0) {
    const srv = activeServers.pop();
    if (srv) await srv.close();
  }
});

describe("M1 C5 AF_ROUTES and /api/af/:op handler", () => {
  it("one op one call: maps every one of the 15 ops to a single human af call with exact argv, cwd, and timeout", async () => {
    const boardActions: BoardAction[] = [
      {
        op: "approve",
        label: "Approve run",
        argv: ["continue", "--run", "run-1", "--approve", "tok-1"],
      },
    ];
    const h = createHarness({
      runs: {
        "proj-1:run-1": { project: "proj-1", run: "run-1", actions: boardActions },
      },
    });

    const cases: Array<{
      op: string;
      body: Record<string, unknown>;
      expectedArgv: string[];
      expectedCwd: string;
      expectedTimeoutMs: number;
      setupResponder?: () => void;
    }> = [
      {
        op: "start",
        body: {
          project: "proj-1",
          card: "c-10",
          title: "Implement C5",
          provider: "claude",
          composition: "core-stage1@1",
          route: ".agent-flow/route.yaml",
          spec: ".agent-flow/spec.md",
          profile: "default",
          model: ["worker=sonnet", "reviewer=opus"],
          allowDirty: true,
          reuseExistingWorktree: true,
          noApproval: true,
          budget: 5,
          managed: true,
          task: "Build closed action table",
        },
        expectedArgv: [
          "start",
          "--request-id",
          "00000000-0000-4000-8000-000000000001",
          "--origin",
          "card:c-10",
          "--host",
          "host-desktop-1",
          "--title",
          "Implement C5",
          "--provider",
          "claude",
          "--composition",
          "core-stage1@1",
          "--route",
          ".agent-flow/route.yaml",
          "--spec",
          ".agent-flow/spec.md",
          "--profile",
          "default",
          "--model",
          "worker=sonnet",
          "--model",
          "reviewer=opus",
          "--allow-dirty",
          "--reuse-existing-worktree",
          "--no-approval",
          "--budget",
          "5",
          "--managed",
          "Build closed action table",
        ],
        expectedCwd: "/tmp/af-repos/proj-1",
        expectedTimeoutMs: 600_000,
        setupResponder: () => {
          h.setResponder((call) => {
            call.onLine?.(
              '{"requested":"00000000-0000-4000-8000-000000000001","origin":"card:c-10","run":"run-new"}',
            );
            return { code: 0, stdout: "", stderr: "", timedOut: false };
          });
        },
      },
      {
        op: "abort",
        body: { project: "proj-1", card: "c-10" },
        expectedArgv: ["abort", "--origin", "card:c-10"],
        expectedCwd: "/tmp/af-repos/proj-1",
        expectedTimeoutMs: 60_000,
      },
      {
        op: "abort-run",
        body: { project: "proj-1", run: "run-1" },
        expectedArgv: ["abort", "--run", "run-1"],
        expectedCwd: "/tmp/af-repos/proj-1",
        expectedTimeoutMs: 60_000,
      },
      {
        op: "pause",
        body: { project: "proj-1", run: "run-1" },
        expectedArgv: ["pause", "--run", "run-1"],
        expectedCwd: "/tmp/af-repos/proj-1",
        expectedTimeoutMs: 60_000,
      },
      {
        op: "resume",
        body: { project: "proj-1", run: "run-1" },
        expectedArgv: ["resume", "--run", "run-1"],
        expectedCwd: "/tmp/af-repos/proj-1",
        expectedTimeoutMs: 60_000,
      },
      {
        op: "act",
        body: { project: "proj-1", run: "run-1", op: "approve", index: 0 },
        expectedArgv: ["continue", "--run", "run-1", "--approve", "tok-1"],
        expectedCwd: "/tmp/af-repos/proj-1",
        expectedTimeoutMs: 60_000,
      },
      {
        op: "reconcile",
        body: { project: "proj-1", run: "run-1" },
        expectedArgv: ["reconcile", "--run", "run-1"],
        expectedCwd: "/tmp/af-repos/proj-1",
        expectedTimeoutMs: 60_000,
      },
      {
        op: "close",
        body: { project: "proj-1", run: "run-1" },
        expectedArgv: ["reconcile", "--run", "run-1", "--end-workers"],
        expectedCwd: "/tmp/af-repos/proj-1",
        expectedTimeoutMs: 60_000,
      },
      {
        op: "gc",
        body: { project: "proj-1", run: "run-1" },
        expectedArgv: ["gc", "--run", "run-1"],
        expectedCwd: "/tmp/af-repos/proj-1",
        expectedTimeoutMs: 60_000,
      },
      {
        op: "publish",
        body: { project: "proj-1", run: "run-1" },
        expectedArgv: ["publish", "--run", "run-1"],
        expectedCwd: "/tmp/af-repos/proj-1",
        expectedTimeoutMs: 60_000,
      },
      {
        op: "hold",
        body: { project: "proj-1", mode: "pause" },
        expectedArgv: ["hold", "--pause"],
        expectedCwd: "/tmp/af-repos/proj-1",
        expectedTimeoutMs: 60_000,
      },
      {
        op: "claim",
        body: { project: "proj-1", card: "c-10" },
        expectedArgv: ["host", "claim", "--origin", "card:c-10"],
        expectedCwd: "/tmp/af-repos/proj-1",
        expectedTimeoutMs: 60_000,
      },
      {
        op: "project-add",
        body: { path: "/tmp/af-repos/proj-2" },
        expectedArgv: ["project", "add", "/tmp/af-repos/proj-2"],
        expectedCwd: "/tmp/af-home",
        expectedTimeoutMs: 60_000,
      },
      {
        op: "project-remove",
        body: { id: "proj-1" },
        expectedArgv: ["project", "remove", "proj-1"],
        expectedCwd: "/tmp/af-home",
        expectedTimeoutMs: 60_000,
      },
      {
        op: "install",
        body: { project: "proj-1" },
        expectedArgv: ["install", "--project", "proj-1"],
        expectedCwd: "/tmp/af-repos/proj-1",
        expectedTimeoutMs: 60_000,
      },
    ];

    expect(cases.map((c) => c.op)).toEqual([...ALL_OPS]);

    for (const item of cases) {
      h.calls.length = 0;
      if (item.setupResponder) {
        item.setupResponder();
      } else {
        h.setResponder(() => ({
          code: 0,
          stdout: `done:${item.op}\n`,
          stderr: "",
          timedOut: false,
        }));
      }

      const res = await postOp(h.app, item.op, item.body);
      expect(res.status).toBe(200);
      expect(h.calls).toHaveLength(1);
      const call = h.calls[0];
      expect(call?.kind).toBe("write");
      expect(call?.human).toBe(true);
      expect(call?.cwd).toBe(item.expectedCwd);
      expect(call?.timeoutMs).toBe(item.expectedTimeoutMs);
      expect(call?.argv).toEqual(item.expectedArgv);
    }

    h.calls.length = 0;
    h.setResponder(() => ({
      code: 78,
      stdout: "",
      stderr: "af: kit_upgrade_blocked: unfinished run exists\n",
      timedOut: false,
    }));
    const blockedRes = await postOp(h.app, "project-add", { path: "/tmp/af-repos/old-kit" });
    expect(blockedRes.status).toBe(200);
    expect(blockedRes.json).toEqual({
      code: 78,
      stdout: "",
      stderr: "af: kit_upgrade_blocked: unfinished run exists\n",
      timedOut: false,
    });
    expect(h.calls).toHaveLength(1);
  });

  it("table is closed: rejects unknown ops, prototype keys, invalid payloads, and missing projects with zero af calls", async () => {
    expect(Object.isFrozen(AF_ROUTES)).toBe(true);
    expect(Object.keys(AF_ROUTES).sort()).toEqual([...ALL_OPS].sort());

    const directRouter = afRoutes({
      af: async () => ({ code: 0, stdout: "", stderr: "", timedOut: false }),
      projection: { getProjects: () => [], getRun: () => null },
      hostId: "host-1",
      homeDir: "/tmp/af-home",
    });
    expect(directRouter.routes.map((r) => ({ method: r.method, path: r.path }))).toEqual([
      { method: "POST", path: "/af/:op" },
    ]);

    const h = createHarness();

    for (const op of [
      "unknown",
      "merge",
      "hold-global",
      "status",
      "toString",
      "constructor",
      "__proto__",
    ]) {
      const res = await postOp(h.app, op, { project: "proj-1" });
      expect(res.status).toBe(404);
      expect(res.json).toMatchObject({ error: { code: "unknown_af_op" } });
    }

    const invalidBodies: Array<{ op: string; body: unknown }> = [
      { op: "abort", body: "not-json{" },
      { op: "abort", body: ["not", "an", "object"] },
      { op: "abort", body: { project: "proj-1", card: "bad:card" } },
      { op: "abort-run", body: { project: "proj-1", run: "--all" } },
      { op: "pause", body: { project: "proj-1", run: "run-1", extra: true } },
      { op: "hold", body: { project: "proj-1", mode: "destroy" } },
      { op: "hold", body: { project: "proj-1", mode: "global" } },
      { op: "hold", body: { project: "proj-1", mode: "pause", global: true } },
      { op: "start", body: { project: "proj-1", title: "T", provider: "gemini", task: "x" } },
      {
        op: "start",
        body: { project: "proj-1", title: "T", provider: "claude", task: "--no-approval" },
      },
      {
        op: "start",
        body: { project: "proj-1", title: "T", provider: "claude", task: "--allow-dirty" },
      },
      { op: "start", body: { project: "proj-1", title: "T", provider: "claude", task: "-x" } },
      { op: "start", body: { project: "proj-1", title: "T", provider: "claude", task: " -x" } },
      {
        op: "start",
        body: {
          project: "proj-1",
          title: "T",
          provider: "codex",
          composition: "c",
          flow: "f",
          reason: "r",
          task: "x",
        },
      },
      {
        op: "start",
        body: {
          project: "proj-1",
          title: "T",
          provider: "codex",
          flow: "f",
          task: "x",
        },
      },
      {
        op: "start",
        body: {
          project: "proj-1",
          title: "T",
          provider: "codex",
          route: "r.yaml",
          task: "x",
        },
      },
      {
        op: "act",
        body: { project: "proj-1", run: "run-1", op: "override", index: 0 },
      },
      {
        op: "act",
        body: { project: "proj-1", run: "run-1", op: "decide", index: 0 },
      },
      {
        op: "act",
        body: {
          project: "proj-1",
          run: "run-1",
          op: "decide",
          index: 0,
          choice: 0,
          text: "extra",
        },
      },
      {
        op: "act",
        body: {
          project: "proj-1",
          run: "run-1",
          op: "approve",
          index: 0,
          choice: 0,
        },
      },
      { op: "project-add", body: { path: "--rebind" } },
      { op: "project-remove", body: { id: "--all" } },
    ];

    for (const bad of invalidBodies) {
      const res = await postOp(h.app, bad.op, bad.body);
      expect(res.status).toBe(400);
      expect(res.json).toMatchObject({ error: { code: "bad_request" } });
    }

    const missingProject = await postOp(h.app, "pause", {
      project: "proj-missing",
      run: "run-1",
    });
    expect(missingProject.status).toBe(404);
    expect(missingProject.json).toMatchObject({ error: { code: "project_not_found" } });

    expect(h.calls).toHaveLength(0);

    for (const [mode, expectedFlag] of [
      ["pause", "--pause"],
      ["cancel", "--cancel"],
      ["clear", "--clear"],
    ] as const) {
      h.calls.length = 0;
      const holdRes = await postOp(h.app, "hold", { project: "proj-1", mode });
      expect(holdRes.status).toBe(200);
      expect(h.calls[0]?.argv).toEqual(["hold", expectedFlag]);
    }

    const fallbackHarness = createHarness({
      projects: [],
      resolveProjectPath: async (projectId) =>
        projectId === "proj-fallback" ? "/tmp/af-repos/fallback" : undefined,
      hostId: async () => "host-async-1",
    });
    fallbackHarness.setResponder((call) => {
      call.onLine?.(
        '{"requested":"00000000-0000-4000-8000-000000000001","origin":"card:c-fb","run":"run-fb"}',
      );
      return { code: 0, stdout: "", stderr: "", timedOut: false };
    });
    const fbRes = await postOp(fallbackHarness.app, "start", {
      project: "proj-fallback",
      card: "c-fb",
      title: "Fallback project",
      provider: "claude",
      task: "Run fallback",
    });
    expect(fbRes.status).toBe(200);
    expect(fallbackHarness.calls[0]?.cwd).toBe("/tmp/af-repos/fallback");
    expect(fallbackHarness.calls[0]?.argv).toContain("host-async-1");

    for (const badHostId of ["", "host-1\n", "host 1", "--flag"]) {
      const badHostHarness = createHarness({ hostId: badHostId });
      const badHostRes = await postOp(badHostHarness.app, "start", {
        project: "proj-1",
        title: "Bad host",
        provider: "claude",
        task: "Should fail",
      });
      expect(badHostRes.status).toBe(500);
      expect(badHostRes.json).toMatchObject({ error: { code: "missing_host_id" } });
      expect(badHostHarness.calls).toHaveLength(0);
    }
  });

  it("start responds after requested line while still observing the in-flight af promise", async () => {
    const h = createHarness();
    let emitLine: ((line: string) => void) | undefined;
    let finishAf: ((result: AfResult) => void) | undefined;
    let afCompleted = false;

    h.setResponder(
      (call) =>
        new Promise<AfResult>((resolve) => {
          emitLine = call.onLine;
          finishAf = (result) => {
            afCompleted = true;
            resolve(result);
          };
        }),
    );

    const responsePromise = postOp(h.app, "start", {
      project: "proj-1",
      title: "Async start",
      provider: "codex",
      flow: "bugfix@1",
      reason: "repro",
      task: "Fix race",
    });

    await new Promise((r) => setTimeout(r, 15));
    expect(h.calls).toHaveLength(1);
    expect(h.calls[0]?.argv).toEqual([
      "start",
      "--request-id",
      "00000000-0000-4000-8000-000000000001",
      "--origin",
      "card:card-gen-2",
      "--host",
      "host-desktop-1",
      "--title",
      "Async start",
      "--provider",
      "codex",
      "--flow",
      "bugfix@1",
      "--reason",
      "repro",
      "Fix race",
    ]);

    let resolvedEarly = false;
    void responsePromise.then(() => {
      resolvedEarly = true;
    });

    emitLine?.("not-json-diagnostic-line");
    emitLine?.('{"stage":"validating"}');
    await new Promise((r) => setTimeout(r, 15));
    expect(resolvedEarly).toBe(false);

    const requestedLine =
      '{"requested":"00000000-0000-4000-8000-000000000001","origin":"card:card-gen-2","run":"run-async-1"}';
    emitLine?.(requestedLine);

    const res = await responsePromise;
    expect(res.status).toBe(200);
    expect(afCompleted).toBe(false);
    expect(res.json).toEqual({
      code: 0,
      stdout: requestedLine,
      stderr: "",
      timedOut: false,
      requested: "00000000-0000-4000-8000-000000000001",
      origin: "card:card-gen-2",
      run: "run-async-1",
    });

    finishAf?.({ code: 0, stdout: `${requestedLine}\n`, stderr: "", timedOut: false });
    await new Promise((r) => setTimeout(r, 15));
    expect(afCompleted).toBe(true);
    expect(h.backgroundErrors).toHaveLength(0);

    h.calls.length = 0;
    h.setResponder(() => ({
      code: 2,
      stdout: "",
      stderr: "af: on_hold: repo is held\n",
      timedOut: false,
    }));
    const earlyFail = await postOp(h.app, "start", {
      project: "proj-1",
      card: "c-held",
      title: "Held",
      provider: "claude",
      task: "Should return 2",
    });
    expect(earlyFail.status).toBe(200);
    expect(earlyFail.json).toEqual({
      code: 2,
      stdout: "",
      stderr: "af: on_hold: repo is held\n",
      timedOut: false,
    });
  });

  it("server crash mid-op (X10): pre-invoke failures trigger zero calls, and mid-flight disconnects or post-requested rejections avoid compensating calls and unhandled rejections", async () => {
    const unhandled: unknown[] = [];
    const onUnhandled = (reason: unknown) => {
      unhandled.push(reason);
    };
    process.on("unhandledRejection", onUnhandled);

    try {
      const h = createHarness();
      const badPreInvoke = await postOp(h.app, "abort", {
        project: "proj-missing",
        card: "c1",
      });
      expect(badPreInvoke.status).toBe(404);
      expect(h.calls).toHaveLength(0);

      let emitStartLine: ((line: string) => void) | undefined;
      let rejectStart: ((err: Error) => void) | undefined;
      h.setResponder(
        (call) =>
          new Promise<AfResult>((_resolve, reject) => {
            emitStartLine = call.onLine;
            rejectStart = reject;
          }),
      );

      const startReq = postOp(h.app, "start", {
        project: "proj-1",
        card: "c-crash",
        title: "Crash after requested",
        provider: "claude",
        task: "Do work",
      });
      await new Promise((r) => setTimeout(r, 10));
      emitStartLine?.(
        '{"requested":"00000000-0000-4000-8000-000000000001","origin":"card:c-crash","run":"run-c"}',
      );
      const startRes = await startReq;
      expect(startRes.status).toBe(200);

      rejectStart?.(new Error("af process exited abnormally"));
      await new Promise((r) => setTimeout(r, 20));
      expect(h.calls).toHaveLength(1);
      expect(h.backgroundErrors).toHaveLength(1);
      expect(h.backgroundErrors[0]?.op).toBe("start");
      expect(unhandled).toHaveLength(0);

      h.calls.length = 0;
      let finishAbort!: (r: AfResult) => void;
      let abortCompleted = false;
      h.setResponder(
        () =>
          new Promise<AfResult>((resolve) => {
            finishAbort = (r) => {
              abortCompleted = true;
              resolve(r);
            };
          }),
      );

      const listener = getRequestListener(h.app.fetch);
      const httpServer = createServer(listener);
      await new Promise<void>((resolve) => httpServer.listen(0, "127.0.0.1", resolve));
      const address = httpServer.address();
      if (!address || typeof address === "string") throw new Error("Expected numeric port");
      activeServers.push({
        close: () =>
          new Promise<void>((resolve, reject) => {
            httpServer.close((err) => (err ? reject(err) : resolve()));
          }),
      });

      const ac = new AbortController();
      const fetchPromise = fetch(`http://127.0.0.1:${address.port}/api/af/abort`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ project: "proj-1", card: "c-mid" }),
        signal: ac.signal,
      }).catch((err: unknown) => err);

      await new Promise((r) => setTimeout(r, 20));
      expect(h.calls).toHaveLength(1);
      ac.abort();
      httpServer.closeAllConnections();
      await fetchPromise;

      expect(abortCompleted).toBe(false);
      finishAbort({ code: 0, stdout: "", stderr: "", timedOut: false });
      await new Promise((r) => setTimeout(r, 20));
      expect(abortCompleted).toBe(true);
      expect(h.calls).toHaveLength(1);
      expect(unhandled).toHaveLength(0);

      const preRejectHarness = createHarness();
      preRejectHarness.setResponder(async () => {
        throw new Error("spawn ENOENT");
      });
      const preRejectRes = await postOp(preRejectHarness.app, "start", {
        project: "proj-1",
        card: "c-prerej",
        title: "Pre-requested reject",
        provider: "claude",
        task: "Fail before requested line",
      });
      expect(preRejectRes.status).toBe(500);
      expect(preRejectRes.json).toMatchObject({ error: { code: "internal" } });

      for (const completion of [
        { code: 2, stdout: "", stderr: "failed after requested", timedOut: false },
        { code: 0, stdout: "", stderr: "", timedOut: true },
      ]) {
        const bgLogs: string[] = [];
        let emitBgLine: ((line: string) => void) | undefined;
        let finishBg!: (res: AfResult) => void;
        const bgHarness = createHarness({
          onBackgroundError: () => {
            throw new Error("observer boom");
          },
          log: (msg) => bgLogs.push(msg),
        });
        bgHarness.setResponder(
          (call) =>
            new Promise<AfResult>((resolve) => {
              emitBgLine = call.onLine;
              finishBg = resolve;
            }),
        );
        const bgReq = postOp(bgHarness.app, "start", {
          project: "proj-1",
          card: "c-bg",
          title: "Background failure",
          provider: "claude",
          task: "Complete with error after requested",
        });
        await new Promise((r) => setTimeout(r, 10));
        emitBgLine?.(
          '{"requested":"00000000-0000-4000-8000-000000000001","origin":"card:c-bg","run":"run-bg"}',
        );
        const bgHttpRes = await bgReq;
        expect(bgHttpRes.status).toBe(200);
        finishBg(completion);
        await new Promise((r) => setTimeout(r, 20));
        expect(bgLogs.some((line) => line.includes("observer boom"))).toBe(true);
      }
      expect(unhandled).toHaveLength(0);
    } finally {
      process.off("unhandledRejection", onUnhandled);
    }
  });

  it("test mode uses body request id when testMode === true and validates UUID", async () => {
    const bodyRequestId = "11111111-1111-4111-8111-111111111111";
    const h = createHarness({ testMode: true });
    h.setResponder((call) => {
      call.onLine?.(`{"requested":"${bodyRequestId}","origin":"card:c-det","run":"run-det-1"}`);
      return { code: 0, stdout: "", stderr: "", timedOut: false };
    });

    const res = await postOp(h.app, "start", {
      project: "proj-1",
      card: "c-det",
      request_id: bodyRequestId,
      title: "Deterministic test",
      provider: "claude",
      task: "Run S0",
    });

    expect(res.status).toBe(200);
    expect(h.calls).toHaveLength(1);
    expect(h.calls[0]?.argv).toEqual([
      "start",
      "--request-id",
      bodyRequestId,
      "--origin",
      "card:c-det",
      "--host",
      "host-desktop-1",
      "--title",
      "Deterministic test",
      "--provider",
      "claude",
      "Run S0",
    ]);

    h.calls.length = 0;
    const badUuid = await postOp(h.app, "start", {
      project: "proj-1",
      card: "c-det",
      request_id: "not-a-uuid",
      title: "Bad UUID",
      provider: "claude",
      task: "Fail",
    });
    expect(badUuid.status).toBe(400);
    expect(h.calls).toHaveLength(0);
  });

  it("prod ignores body request id and always generates a server UUID", async () => {
    const bodyRequestId = "11111111-1111-4111-8111-111111111111";
    const serverUuid = "22222222-2222-4222-8222-222222222222";
    const priorEnv = process.env.AFDESK_TEST;
    process.env.AFDESK_TEST = "1";

    try {
      for (const testMode of [false, undefined] as const) {
        for (const suppliedReqId of [bodyRequestId, "not-a-uuid"]) {
          const h = createHarness({
            testMode,
            newRequestId: () => serverUuid,
          });
          h.setResponder((call) => {
            call.onLine?.(
              `{"requested":"${serverUuid}","origin":"card:c-prod","run":"run-prod-1"}`,
            );
            return { code: 0, stdout: "", stderr: "", timedOut: false };
          });

          const res = await postOp(h.app, "start", {
            project: "proj-1",
            card: "c-prod",
            request_id: suppliedReqId,
            title: "Prod start",
            provider: "codex",
            task: "Ignore client request id",
          });

          expect(res.status).toBe(200);
          expect(h.calls).toHaveLength(1);
          expect(h.calls[0]?.argv).toContain(serverUuid);
          expect(h.calls[0]?.argv).not.toContain(suppliedReqId);
          expect(h.calls[0]?.argv.slice(0, 3)).toEqual(["start", "--request-id", serverUuid]);
        }
      }
    } finally {
      if (priorEnv === undefined) delete process.env.AFDESK_TEST;
      else process.env.AFDESK_TEST = priorEnv;
    }
  });

  it("act uses argv from board as is and source files contain zero forbidden flag assembly or comments", async () => {
    const approveArgv = ["continue", "--run", "run-act", "--approve", "opaque-token-xyz"];
    const specApproveArgv = [
      "spec",
      "approve",
      "--worktree",
      "/tmp/af-repos/proj-1/int-run",
      "--rev",
      "3",
    ];
    const specConfirmArgv = ["spec", "confirm", "--worktree", "/tmp/af-repos/proj-1/int-run"];
    const choice0Argv = [
      "decision",
      "answer",
      "--worktree",
      "/tmp/af-repos/proj-1/int-run",
      "opt-0",
    ];
    const choice1Argv = [
      "decision",
      "answer",
      "--worktree",
      "/tmp/af-repos/proj-1/int-run",
      "opt-1",
    ];

    const rowJson = JSON.stringify({
      run: "run-act",
      actions: [
        { op: "approve", label: "Approve", argv: approveArgv },
        { op: "spec_approve", label: "Approve spec", rev: 3, argv: specApproveArgv },
        { op: "spec_confirm", label: "Confirm spec", argv: specConfirmArgv },
        {
          op: "decide",
          decision: "d1",
          question: "Pick strategy",
          choices: [
            { label: "Fast", argv: choice0Argv },
            { label: "Safe", argv: choice1Argv },
          ],
        },
      ],
    });

    const h = createHarness({
      runs: {
        "proj-1:run-act": { project: "proj-1", run: "run-act", row_json: rowJson },
      },
    });

    const actCases: Array<{ body: Record<string, unknown>; expectedArgv: string[] }> = [
      {
        body: { project: "proj-1", run: "run-act", op: "approve", index: 0 },
        expectedArgv: approveArgv,
      },
      {
        body: { project: "proj-1", run: "run-act", op: "spec_approve", index: 1 },
        expectedArgv: specApproveArgv,
      },
      {
        body: { project: "proj-1", run: "run-act", op: "spec_confirm", index: 2 },
        expectedArgv: specConfirmArgv,
      },
      {
        body: { project: "proj-1", run: "run-act", op: "decide", index: 3, choice: 1 },
        expectedArgv: choice1Argv,
      },
      {
        body: { project: "proj-1", run: "run-act", op: "decide", index: 3, choice: "Fast" },
        expectedArgv: choice0Argv,
      },
      {
        body: { project: "proj-1", run: "run-act", op: "decide", index: 3, text: "Safe" },
        expectedArgv: choice1Argv,
      },
    ];

    for (const item of actCases) {
      h.calls.length = 0;
      const res = await postOp(h.app, "act", item.body);
      expect(res.status).toBe(200);
      expect(h.calls).toHaveLength(1);
      expect(h.calls[0]?.argv).toEqual(item.expectedArgv);
      expect(h.calls[0]?.human).toBe(true);
    }

    const routesTablePath = join(SERVER_SRC_DIR, "af/routes-table.ts");
    const routesAfPath = join(SERVER_SRC_DIR, "routes/af.ts");
    const testSelfPath = join(TEST_DIR, "routes.test.ts");

    for (const filePath of [routesTablePath, routesAfPath]) {
      const scanned = scanTypeScriptSource(readFileSync(filePath, "utf8"));
      expect(scanned.strings).not.toContain("--approve");
      expect(scanned.strings).not.toContain("--override");
      expect(scanned.strings).not.toContain("--take-over");
      expect(scanned.strings).not.toContain("spec");
      expect(scanned.strings).not.toContain("decision");
      expect(scanned.strings).not.toContain("--choice");
      expect(scanned.strings).not.toContain("--text");

      expect(scanned.imports.some((spec) => spec.includes("child_process"))).toBe(false);
      expect(
        scanned.imports.some(
          (spec) => spec.includes("node:fs") || spec === "fs" || spec.startsWith("fs/"),
        ),
      ).toBe(false);
      expect(scanned.imports.some((spec) => spec.includes("/db"))).toBe(false);
    }

    const routesAfScanned = scanTypeScriptSource(readFileSync(routesAfPath, "utf8"));
    expect(routesAfScanned.identifiers).not.toContain("switch");
    for (const op of ALL_OPS) {
      expect(routesAfScanned.strings).not.toContain(op);
    }

    for (const filePath of [routesTablePath, routesAfPath, testSelfPath]) {
      const scanned = scanTypeScriptSource(readFileSync(filePath, "utf8"));
      expect(scanned.comments).toEqual([]);
    }
  });

  it("act without action is 409", async () => {
    const h = createHarness({
      runs: {
        "proj-1:run-empty": { project: "proj-1", run: "run-empty", actions: [] },
        "proj-1:run-mismatch": {
          project: "proj-1",
          run: "run-mismatch",
          actions: [
            {
              op: "approve",
              label: "Approve",
              argv: ["continue", "--run", "run-mismatch", "--approve", "tok"],
            },
            {
              op: "decide",
              decision: "d1",
              argv: ["decision", "answer", "--worktree", "/wt", "fallback-never-used"],
              choices: [
                { label: "Only", argv: ["decision", "answer", "--worktree", "/wt", "only"] },
              ],
            },
          ],
        },
        "proj-1:run-malformed": {
          project: "proj-1",
          run: "run-malformed",
          row_json: JSON.stringify({
            run: "run-malformed",
            actions: [
              null,
              { op: "decide", choices: "not-an-array" },
              { op: "decide", choices: [null, "bad", { label: "Broken", argv: [] }] },
            ],
          }),
        },
      },
    });

    const missingRun = await postOp(h.app, "act", {
      project: "proj-1",
      run: "run-missing",
      op: "approve",
      index: 0,
    });
    expect(missingRun.status).toBe(409);
    expect(missingRun.json).toMatchObject({ error: { code: "action_unavailable" } });

    const emptyActions = await postOp(h.app, "act", {
      project: "proj-1",
      run: "run-empty",
      op: "approve",
      index: 0,
    });
    expect(emptyActions.status).toBe(409);
    expect(emptyActions.json).toMatchObject({ error: { code: "action_unavailable" } });

    const outOfRange = await postOp(h.app, "act", {
      project: "proj-1",
      run: "run-mismatch",
      op: "approve",
      index: 2,
    });
    expect(outOfRange.status).toBe(409);
    expect(outOfRange.json).toMatchObject({ error: { code: "action_unavailable" } });

    const opMismatch = await postOp(h.app, "act", {
      project: "proj-1",
      run: "run-mismatch",
      op: "spec_approve",
      index: 0,
    });
    expect(opMismatch.status).toBe(409);
    expect(opMismatch.json).toMatchObject({ error: { code: "action_unavailable" } });

    const missingChoiceIndex = await postOp(h.app, "act", {
      project: "proj-1",
      run: "run-mismatch",
      op: "decide",
      index: 1,
      choice: 5,
    });
    expect(missingChoiceIndex.status).toBe(409);
    expect(missingChoiceIndex.json).toMatchObject({ error: { code: "action_unavailable" } });

    const missingChoiceLabel = await postOp(h.app, "act", {
      project: "proj-1",
      run: "run-mismatch",
      op: "decide",
      index: 1,
      choice: "Nonexistent",
    });
    expect(missingChoiceLabel.status).toBe(409);
    expect(missingChoiceLabel.json).toMatchObject({ error: { code: "action_unavailable" } });

    const unmatchedText = await postOp(h.app, "act", {
      project: "proj-1",
      run: "run-mismatch",
      op: "decide",
      index: 1,
      text: "arbitrary",
    });
    expect(unmatchedText.status).toBe(409);
    expect(unmatchedText.json).toMatchObject({ error: { code: "action_unavailable" } });

    for (const malformedBody of [
      { project: "proj-1", run: "run-malformed", op: "approve", index: 0 },
      { project: "proj-1", run: "run-malformed", op: "decide", index: 1, choice: 0 },
      { project: "proj-1", run: "run-malformed", op: "decide", index: 2, choice: 0 },
      { project: "proj-1", run: "run-malformed", op: "decide", index: 2, choice: "Broken" },
      { project: "proj-1", run: "run-malformed", op: "decide", index: 2, text: "Broken" },
    ]) {
      const malformedRes = await postOp(h.app, "act", malformedBody);
      expect(malformedRes.status).toBe(409);
      expect(malformedRes.json).toMatchObject({ error: { code: "action_unavailable" } });
    }

    expect(h.calls).toHaveLength(0);
  });
});
