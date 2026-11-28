import { mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afActionChoiceKey, afActionKey, UiServerMessage } from "@codeden/contracts";
import { getRequestListener } from "@hono/node-server";
import { Hono } from "hono";
import { afterEach, describe, expect, it } from "vitest";
import { AfPrObserver } from "../../src/af/pr-observer";
import { ProjectionDb } from "../../src/af/projection-db";
import { projectionSnapshot } from "../../src/af/projection-snapshot";
import {
  AF_ROUTES,
  type AfCall,
  type AfInvokeFn,
  type AfResult,
  type BoardAction,
  type ProjectedProject,
  type ProjectedRun,
  type ProjectionReader,
} from "../../src/af/routes-table";
import { type AfRouteDeps, afRoutes } from "../../src/routes/af";
import { startServer } from "../../src/server";
import { TestWsClient } from "../support/ws-client";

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
  "hold-global",
  "claim",
  "project-add",
  "project-remove",
  "install",
  "merge",
] as const;

interface Deferred<T> {
  promise: Promise<T>;
  resolve: (value: T) => void;
  reject: (reason?: unknown) => void;
}

function createDeferred<T = void>(): Deferred<T> {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

async function flushMicrotasks(rounds = 6): Promise<void> {
  for (let i = 0; i < rounds; i += 1) {
    await Promise.resolve();
  }
}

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

  const af: AfInvokeFn = async (call) => {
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
  nonIndexedStrings: string[];
  identifiers: string[];
  imports: string[];
}

function scanTypeScriptSource(source: string): ScannedTokens {
  const comments: string[] = [];
  const strings: string[] = [];
  const nonIndexedStrings: string[] = [];
  const identifiers: string[] = [];
  const imports: string[] = [];
  let i = 0;
  let expectRegex = true;
  const templateDepths: number[] = [];
  let braceDepth = 0;
  let prevTokenKind: "ident" | "close" | "openBracket" | "other" = "other";
  let openBracketWasIndexed = false;

  const isIdentStart = (ch: string) => /[A-Za-z_$]/.test(ch);
  const isIdentPart = (ch: string) => /[A-Za-z0-9_$]/.test(ch);

  const peekNextNonWs = (from: number): string => {
    let pos = from;
    while (pos < source.length) {
      const c = source[pos] ?? "";
      if (c === " " || c === "\t" || c === "\n" || c === "\r") {
        pos += 1;
        continue;
      }
      return c;
    }
    return "";
  };

  const recordString = (text: string) => {
    strings.push(text);
    const isIndexedAccess =
      prevTokenKind === "openBracket" && openBracketWasIndexed && peekNextNonWs(i) === "]";
    if (!isIndexedAccess) {
      nonIndexedStrings.push(text);
    }
    prevTokenKind = "other";
  };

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
        recordString(text);
        expectRegex = false;
        return;
      }
      if (ch === "$" && source[i + 1] === "{") {
        i += 2;
        recordString(text);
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
      recordString(text);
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
      prevTokenKind = "other";
      continue;
    }

    if (isIdentStart(ch)) {
      const start = i;
      i += 1;
      while (i < source.length && isIdentPart(source[i] ?? "")) i += 1;
      const ident = source.slice(start, i);
      identifiers.push(ident);
      expectRegex = ident === "return" || ident === "throw" || ident === "case";
      prevTokenKind = "ident";
      continue;
    }

    if (ch === "{") {
      braceDepth += 1;
      i += 1;
      expectRegex = true;
      prevTokenKind = "other";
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
      prevTokenKind = "other";
      continue;
    }

    if (ch === "[") {
      openBracketWasIndexed = prevTokenKind === "ident" || prevTokenKind === "close";
      prevTokenKind = "openBracket";
      i += 1;
      expectRegex = true;
      continue;
    }

    if (ch === ")" || ch === "]") {
      i += 1;
      expectRegex = false;
      prevTokenKind = "close";
      continue;
    }

    if (/[0-9]/.test(ch)) {
      while (i < source.length && /[0-9a-fA-FxXoObBn_.]/.test(source[i] ?? "")) i += 1;
      expectRegex = false;
      prevTokenKind = "other";
      continue;
    }

    i += 1;
    expectRegex = "([,;:=!&|?+-*%^~<>".includes(ch);
    prevTokenKind = "other";
  }

  for (const match of source.matchAll(/\bimport\s+[\s\S]*?\bfrom\s+["']([^"']+)["']/g)) {
    const spec = match[1];
    if (spec) imports.push(spec);
  }

  return { comments, strings, nonIndexedStrings, identifiers, imports };
}

function collectTsFiles(dir: string): string[] {
  const results: string[] = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) {
      results.push(...collectTsFiles(full));
    } else if (entry.isFile() && entry.name.endsWith(".ts")) {
      results.push(full);
    }
  }
  return results;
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
        body: {
          project: "proj-1",
          run: "run-1",
          op: "approve",
          index: 0,
          action_key: afActionKey(boardActions[0]),
        },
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
        op: "hold-global",
        body: { mode: "pause" },
        expectedArgv: ["hold", "--global", "--pause"],
        expectedCwd: "/tmp/af-home",
        expectedTimeoutMs: 600_000,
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
        setupResponder: () =>
          h.setResponder(() => ({
            code: 0,
            stdout: JSON.stringify({
              project: { id: "proj-2", path: "/tmp/af-repos/proj-2" },
              added: true,
              kit: { action: "current", version: "0.2.0", capabilities: [] },
            }),
            stderr: "",
            timedOut: false,
          })),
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
        expectedArgv: ["install", "--root", "/tmp/af-repos/proj-1"],
        expectedCwd: "/tmp/af-repos/proj-1",
        expectedTimeoutMs: 60_000,
      },
      {
        op: "merge",
        body: { project: "proj-1", run: "run-merge", expect: "sha-123" },
        expectedArgv: ["merge", "--run", "run-merge", "--expect", "sha-123"],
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

    const queuedId = "19d80c32-a467-4f0d-9e95-3e7c287d24e4";
    h.calls.length = 0;
    h.setResponder(() => ({ code: 4, stdout: "", stderr: "", timedOut: false }));
    const cleanupRetry = await postOp(h.app, "abort", { project: "proj-1", request_id: queuedId });
    expect(cleanupRetry.status).toBe(200);
    expect(h.calls[0]?.argv).toEqual(["abort", "--request", queuedId]);
    const conflictingTarget = await postOp(h.app, "abort", {
      project: "proj-1",
      card: "c-10",
      request_id: queuedId,
    });
    expect(conflictingTarget.status).toBe(400);
    expect(h.calls).toHaveLength(1);

    h.setResponder(() => ({ code: 0, stdout: "{}", stderr: "", timedOut: false }));
    const invalidAdd = await postOp(h.app, "project-add", { path: "/tmp/af-repos/invalid" });
    expect(invalidAdd.status).toBe(502);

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

    const invokerObjCalls: AfCall[] = [];
    const objApp = new Hono().route(
      "/api",
      afRoutes({
        af: {
          af: async (call) => {
            invokerObjCalls.push(call);
            return { code: 0, stdout: "ok\n", stderr: "", timedOut: false };
          },
        },
        projection: {
          getProjects: () => [{ id: "proj-1", path: "/tmp/af-repos/proj-1" }],
          getRun: () => null,
        },
        hostId: "host-desktop-1",
        homeDir: "/tmp/af-home",
      }),
    );
    const objRes = await postOp(objApp, "pause", { project: "proj-1", run: "run-obj" });
    expect(objRes.status).toBe(200);
    expect(invokerObjCalls).toHaveLength(1);
    expect(invokerObjCalls[0]?.argv).toEqual(["pause", "--run", "run-obj"]);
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

    for (const op of ["unknown", "rebase", "status", "toString", "constructor", "__proto__"]) {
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
      {
        op: "start",
        body: {
          project: "proj-1",
          title: "T",
          provider: "gemini",
          composition: "core-stage1",
          task: "x",
        },
      },
      { op: "start", body: { project: "proj-1", title: "T", provider: "claude", task: "x" } },
      {
        op: "start",
        body: {
          project: "proj-1",
          title: "T",
          provider: "claude",
          composition: "core-stage1",
          host: "extra-host",
          task: "x",
        },
      },
      {
        op: "start",
        body: {
          project: "proj-1",
          title: "T",
          provider: "claude",
          composition: "core-stage1",
          exec_arg: "--unsafe",
          task: "x",
        },
      },
      {
        op: "start",
        body: {
          project: "proj-1",
          title: "T",
          provider: "claude",
          composition: "core-stage1",
          allow_dirty: true,
          task: "x",
        },
      },
      {
        op: "start",
        body: {
          project: "proj-1",
          title: "T",
          provider: "claude",
          composition: "core-stage1",
          global: true,
          task: "x",
        },
      },
      {
        op: "start",
        body: {
          project: "proj-1",
          title: "T",
          provider: "claude",
          composition: "core-stage1",
          task: "--no-approval",
        },
      },
      {
        op: "start",
        body: {
          project: "proj-1",
          title: "T",
          provider: "claude",
          composition: "core-stage1",
          task: "--allow-dirty",
        },
      },
      {
        op: "start",
        body: {
          project: "proj-1",
          title: "T",
          provider: "claude",
          composition: "core-stage1",
          task: "-x",
        },
      },
      {
        op: "start",
        body: {
          project: "proj-1",
          title: "T",
          provider: "claude",
          composition: "core-stage1",
          task: " -x",
        },
      },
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
      { op: "install", body: { path: "/tmp/af-repos/v1-repo" } },
      { op: "install", body: { path: "/tmp/af-repos/v1-repo", removeV1Registrations: false } },
      { op: "install", body: { path: "--root", removeV1Registrations: true } },
      {
        op: "install",
        body: { project: "proj-1", path: "/tmp/af-repos/v1-repo", removeV1Registrations: true },
      },
      { op: "merge", body: { project: "proj-1", run: "run-1" } },
      { op: "merge", body: { project: "proj-1", run: "run-1", sha: "abc123" } },
      { op: "merge", body: { project: "proj-1", run: "run-1", expect: "--flag" } },
      { op: "merge", body: { project: "proj-1", run: "run-1", expect: "abc", extra: true } },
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
      composition: "core-stage1",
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
        composition: "core-stage1",
        task: "Should fail",
      });
      expect(badHostRes.status).toBe(500);
      expect(badHostRes.json).toMatchObject({ error: { code: "missing_host_id" } });
      expect(badHostHarness.calls).toHaveLength(0);
    }
  });

  it.each([
    "{}",
    "{malformed",
    '{"requested":"00000000-0000-4000-8000-000000000001","run":"run-1"}',
    '{"requested":"00000000-0000-4000-8000-000000000001","origin":"card:other","run":"run-1"}',
    '{"requested":"99999999-9999-4999-8999-999999999999","origin":"card:c-1","run":"run-1"}',
    '{"requested":"00000000-0000-4000-8000-000000000001","origin":"card:c-1","run":"--wrong"}',
  ])("rejects a successful start exit without a matching requested line: %s", async (stdout) => {
    const h = createHarness();
    h.setResponder((call) => {
      call.onLine?.(stdout);
      return { code: 0, stdout, stderr: "", timedOut: false };
    });
    const res = await postOp(h.app, "start", {
      project: "proj-1",
      card: "c-1",
      title: "Start",
      provider: "claude",
      composition: "single",
      task: "Run",
    });

    expect(res.status).toBe(502);
    expect(res.json).toMatchObject({ error: { code: "invalid_start_response" } });
    expect(h.calls).toHaveLength(1);
  });

  it("validates a requested line received in the final stdout", async () => {
    const h = createHarness();
    const requested = {
      requested: "00000000-0000-4000-8000-000000000001",
      origin: "card:c-1",
      run: "run-1",
    };
    h.setResponder(() => ({
      code: 0,
      stdout: `diagnostic\n${JSON.stringify(requested)}\n`,
      stderr: "",
      timedOut: false,
    }));
    const res = await postOp(h.app, "start", {
      project: "proj-1",
      card: "c-1",
      title: "Start",
      provider: "claude",
      composition: "single",
      task: "Run",
    });

    expect(res.status).toBe(200);
    expect(res.json).toMatchObject({ code: 0, ...requested });
  });

  it("start responds after requested line while still observing the in-flight af promise", async () => {
    const h = createHarness();
    const invokeStarted = createDeferred<void>();
    const afSettled = createDeferred<void>();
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
            afSettled.resolve();
          };
          invokeStarted.resolve();
        }),
    );

    const responsePromise = postOp(h.app, "start", {
      project: "proj-1",
      title: "- Async start",
      provider: "codex",
      flow: "bugfix@1",
      reason: "- repro",
      task: "Fix race",
    });

    await invokeStarted.promise;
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
      "- Async start",
      "--provider",
      "codex",
      "--flow",
      "bugfix@1",
      "--reason",
      "- repro",
      "Fix race",
    ]);

    let resolvedEarly = false;
    void responsePromise.then(() => {
      resolvedEarly = true;
    });

    emitLine?.("not-json-diagnostic-line");
    emitLine?.('{"stage":"validating"}');
    emitLine?.(
      '{"requested":"99999999-9999-4999-8999-999999999999","origin":"card:other","run":"r0"}',
    );
    await flushMicrotasks();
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
    await afSettled.promise;
    await flushMicrotasks();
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
      composition: "core-stage1",
      task: "Should return 2",
    });
    expect(earlyFail.status).toBe(502);
    expect(earlyFail.json).toEqual({
      error: {
        code: "af_start_failed",
        message: "af start failed (exit 2): af: on_hold: repo is held",
      },
      code: 2,
      stdout: "",
      stderr: "af: on_hold: repo is held\n",
      timedOut: false,
    });

    h.calls.length = 0;
    h.setResponder(() => ({
      code: 124,
      stdout: "",
      stderr: "timed out",
      timedOut: true,
    }));
    const timedOutStart = await postOp(h.app, "start", {
      project: "proj-1",
      card: "c-timeout",
      title: "Timed out",
      provider: "claude",
      composition: "core-stage1",
      task: "Should timeout",
    });
    expect(timedOutStart.status).toBe(504);
    expect(timedOutStart.json).toEqual({
      error: {
        code: "af_start_timeout",
        message: "af start timed out (exit 124): timed out",
      },
      code: 124,
      stdout: "",
      stderr: "timed out",
      timedOut: true,
    });

    h.calls.length = 0;
    h.setResponder(() => ({
      code: 143,
      stdout: "",
      stderr: "lock wait timed out\n",
      timedOut: true,
    }));
    const sigtermTimedOutStart = await postOp(h.app, "start", {
      project: "proj-1",
      card: "c-timeout-143",
      title: "Timed out 143",
      provider: "claude",
      composition: "core-stage1",
      task: "Should preserve code 143 and stderr",
    });
    expect(sigtermTimedOutStart.status).toBe(504);
    expect(sigtermTimedOutStart.json).toEqual({
      error: {
        code: "af_start_timeout",
        message: "af start timed out (exit 143): lock wait timed out",
      },
      code: 143,
      stdout: "",
      stderr: "lock wait timed out\n",
      timedOut: true,
    });

    h.calls.length = 0;
    h.setResponder(() => ({
      code: 0,
      stdout: "diagnostic only\n",
      stderr: "missing receipt detail\n",
      timedOut: false,
    }));
    const missingLineStart = await postOp(h.app, "start", {
      project: "proj-1",
      card: "c-missing-line",
      title: "Missing confirmation line",
      provider: "claude",
      composition: "core-stage1",
      task: "Should preserve code 0 and stderr",
    });
    expect(missingLineStart.status).toBe(502);
    expect(missingLineStart.json).toEqual({
      error: {
        code: "invalid_start_response",
        message: "af start did not confirm the requested run (exit 0): missing receipt detail",
      },
      code: 0,
      stdout: "diagnostic only\n",
      stderr: "missing receipt detail\n",
      timedOut: false,
    });

    const unreadyCalls: AfCall[] = [];
    const unreadyApp = new Hono().route(
      "/api",
      afRoutes({
        af: async (call) => {
          unreadyCalls.push(call);
          return {
            code: 0,
            stdout: JSON.stringify({
              project: { id: "p-added", path: "/tmp/af-repos/added" },
              added: true,
              kit: { action: "current", version: "0.2.0", capabilities: [] },
            }),
            stderr: "",
            timedOut: false,
          };
        },
        projection: {
          isReady: () => false,
          getProjects: () => [],
          getRun: () => null,
        },
        resolveProjectPath: async () => "/tmp/af-repos/proj-1",
        hostId: "host-1",
        homeDir: "/tmp/af-home",
      }),
    );
    const unreadyHold = await postOp(unreadyApp, "hold", { project: "proj-1", mode: "pause" });
    expect(unreadyHold.status).toBe(503);
    expect(unreadyHold.json).toMatchObject({ error: { code: "projection_unavailable" } });
    expect(unreadyCalls).toHaveLength(0);

    const homeAddWhileUnready = await postOp(unreadyApp, "project-add", {
      path: "/tmp/af-repos/added",
    });
    expect(homeAddWhileUnready.status).toBe(200);
    expect(unreadyCalls).toHaveLength(1);

    const homeInstallV1Cleanup = await postOp(unreadyApp, "install", {
      path: "/tmp/af-repos/legacy-v1",
      removeV1Registrations: true,
    });
    expect(homeInstallV1Cleanup.status).toBe(200);
    expect(unreadyCalls).toHaveLength(2);
    expect(unreadyCalls[1]).toMatchObject({
      argv: ["install", "--root", "/tmp/af-repos/legacy-v1", "--remove-v1-registrations"],
      cwd: "/tmp/af-home",
      kind: "write",
      human: true,
      timeoutMs: 60_000,
    });

    const staleFallbackHarness = createHarness({
      projects: [{ id: "af-b", path: "/tmp/af-repos/old-path" }],
      resolveProjectPath: async (projectId) =>
        projectId === "af-a" ? "/tmp/af-repos/old-path" : undefined,
    });
    const staleHold = await postOp(staleFallbackHarness.app, "hold", {
      project: "af-a",
      mode: "pause",
    });
    expect(staleHold.status).toBe(404);
    expect(staleHold.json).toMatchObject({ error: { code: "project_not_found" } });
    expect(staleFallbackHarness.calls).toHaveLength(0);
  });

  it("client disconnect and mid-flight promise error handling avoid compensating calls and unhandled rejections (real SIGKILL X10 awaits C9)", async () => {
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

      const startInvoked = createDeferred<void>();
      const startRejected = createDeferred<void>();
      let emitStartLine: ((line: string) => void) | undefined;
      let rejectStart: ((err: Error) => void) | undefined;
      h.setResponder(
        (call) =>
          new Promise<AfResult>((_resolve, reject) => {
            emitStartLine = call.onLine;
            rejectStart = (err) => {
              reject(err);
              startRejected.resolve();
            };
            startInvoked.resolve();
          }),
      );

      const startReq = postOp(h.app, "start", {
        project: "proj-1",
        card: "c-crash",
        title: "Crash after requested",
        provider: "claude",
        composition: "core-stage1",
        task: "Do work",
      });
      await startInvoked.promise;
      emitStartLine?.(
        '{"requested":"00000000-0000-4000-8000-000000000001","origin":"card:c-crash","run":"run-c"}',
      );
      const startRes = await startReq;
      expect(startRes.status).toBe(200);

      rejectStart?.(new Error("af process exited abnormally"));
      await startRejected.promise;
      await flushMicrotasks();
      expect(h.calls).toHaveLength(1);
      expect(h.backgroundErrors).toHaveLength(1);
      expect(h.backgroundErrors[0]?.op).toBe("start");
      expect(unhandled).toHaveLength(0);

      h.calls.length = 0;
      const abortInvoked = createDeferred<void>();
      const abortFinished = createDeferred<void>();
      let finishAbort!: (r: AfResult) => void;
      let abortCompleted = false;
      h.setResponder(
        () =>
          new Promise<AfResult>((resolve) => {
            finishAbort = (r) => {
              abortCompleted = true;
              resolve(r);
              abortFinished.resolve();
            };
            abortInvoked.resolve();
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

      await abortInvoked.promise;
      expect(h.calls).toHaveLength(1);
      ac.abort();
      httpServer.closeAllConnections();
      await fetchPromise;

      expect(abortCompleted).toBe(false);
      finishAbort({ code: 0, stdout: "", stderr: "", timedOut: false });
      await abortFinished.promise;
      await flushMicrotasks();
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
        composition: "core-stage1",
        task: "Fail before requested line",
      });
      expect(preRejectRes.status).toBe(500);
      expect(preRejectRes.json).toMatchObject({ error: { code: "internal" } });

      for (const completion of [
        { code: 2, stdout: "", stderr: "failed after requested", timedOut: false },
        { code: 0, stdout: "", stderr: "", timedOut: true },
      ]) {
        const bgLogs: string[] = [];
        const bgInvoked = createDeferred<void>();
        const bgLogged = createDeferred<void>();
        let emitBgLine: ((line: string) => void) | undefined;
        let finishBg!: (res: AfResult) => void;
        const bgHarness = createHarness({
          onBackgroundError: () => {
            throw new Error("observer boom");
          },
          log: (msg) => {
            bgLogs.push(msg);
            bgLogged.resolve();
          },
        });
        bgHarness.setResponder(
          (call) =>
            new Promise<AfResult>((resolve) => {
              emitBgLine = call.onLine;
              finishBg = resolve;
              bgInvoked.resolve();
            }),
        );
        const bgReq = postOp(bgHarness.app, "start", {
          project: "proj-1",
          card: "c-bg",
          title: "Background failure",
          provider: "claude",
          composition: "core-stage1",
          task: "Complete with error after requested",
        });
        await bgInvoked.promise;
        emitBgLine?.(
          '{"requested":"00000000-0000-4000-8000-000000000001","origin":"card:c-bg","run":"run-bg"}',
        );
        const bgHttpRes = await bgReq;
        expect(bgHttpRes.status).toBe(200);
        finishBg(completion);
        await bgLogged.promise;
        expect(bgLogs.some((line) => line.includes("observer boom"))).toBe(true);
      }

      const defaultLogErrors: string[] = [];
      const defaultLogInvoked = createDeferred<void>();
      const defaultLogDone = createDeferred<void>();
      let emitDefaultLine: ((line: string) => void) | undefined;
      let finishDefault!: (res: AfResult) => void;
      const defaultLogHarness = createHarness({
        onBackgroundError: undefined,
        log: {
          error: (msg) => {
            defaultLogErrors.push(msg);
            defaultLogDone.resolve();
          },
        },
      });
      defaultLogHarness.setResponder(
        (call) =>
          new Promise<AfResult>((resolve) => {
            emitDefaultLine = call.onLine;
            finishDefault = resolve;
            defaultLogInvoked.resolve();
          }),
      );
      const defaultLogReq = postOp(defaultLogHarness.app, "start", {
        project: "proj-1",
        card: "c-deflog",
        title: "Default logger fallback",
        provider: "claude",
        composition: "core-stage1",
        task: "Log without onBackgroundError",
      });
      await defaultLogInvoked.promise;
      emitDefaultLine?.(
        '{"requested":"00000000-0000-4000-8000-000000000001","origin":"card:c-deflog","run":"run-dl"}',
      );
      expect((await defaultLogReq).status).toBe(200);
      finishDefault({ code: 2, stdout: "", stderr: "background error", timedOut: false });
      await defaultLogDone.promise;
      expect(
        defaultLogErrors.some((msg) => msg.includes("af background call failed for start")),
      ).toBe(true);
      expect(unhandled).toHaveLength(0);
    } finally {
      process.off("unhandledRejection", onUnhandled);
    }
  });

  it("delivers C18 merge results over loopback TCP and clears the live WebSocket inbox", async () => {
    const dir = mkdtempSync(join(tmpdir(), "af-c18-tcp-"));
    const token = "s".repeat(64);
    const project = "proj-c18";
    const run = "run-1";
    const expectSha = "head-sha-abc";
    const alertId = `af:${project}:feature:${run}:pr_unreachable`;
    const projectionDb = ProjectionDb.forHome(dir);
    function publishBoard(merged: boolean) {
      projectionDb.applySnapshot({
        schema: "af-board/1",
        projects: [
          {
            id: project,
            path: dir,
            board: {
              runs: [],
              cards: [
                {
                  key: "feature",
                  title: "Feature",
                  origin: "card:feature",
                  host: null,
                  provider: null,
                  request_id: null,
                  run,
                  card_state: merged ? "MERGED" : "PR_OPEN",
                },
              ],
              prs: [
                { run, sha: expectSha, url: "https://github.com/acme/widgets/pull/42", merged },
              ],
            },
          },
        ],
      });
    }
    const calls: AfCall[] = [];
    const result = { code: 0, stdout: '{"merged":true}\n', stderr: "", timedOut: false };
    const invoker: AfInvokeFn = async (call) => {
      if (call.argv.includes("--watch")) return new Promise(() => {});
      if (call.argv[0] === "status" && call.argv.includes("--board")) {
        return {
          code: 0,
          stdout: JSON.stringify(projectionSnapshot(projectionDb, () => {})),
          stderr: "",
          timedOut: false,
        };
      }
      if (call.argv[0] === "host" && call.argv[1] === "id") {
        return { code: 0, stdout: "host-1\n", stderr: "", timedOut: false };
      }
      if (call.argv[0] === "doctor") {
        return { code: 0, stdout: '{"doctor":{"scope":{}}}', stderr: "", timedOut: false };
      }
      calls.push(call);
      if (call.argv[0] === "merge") publishBoard(true);
      return result;
    };
    let now = 1_700_000_000_000;
    const beforeOutage = now;
    const prObserver = new AfPrObserver(
      { invoker, db: projectionDb, fetch: async () => new Response(null, { status: 503 }) },
      { now: () => now },
    );
    let server: Awaited<ReturnType<typeof startServer>> | undefined;
    let ws: TestWsClient | undefined;
    try {
      publishBoard(false);
      server = await startServer({
        dataDir: dir,
        port: 0,
        token,
        runner: false,
        secrets: "memory",
        checkSetupOnStart: false,
        github: { sync: false },
        projectionDb,
        prObserver,
        invoker,
      });
      for (const elapsed of [0, 60_000, 180_000, 420_000, 600_001]) {
        now = beforeOutage + elapsed;
        await prObserver.tick();
      }
      ws = await TestWsClient.connect(server.url, token);
      ws.send({ type: "subscribe", fromSeq: server.store.headSeq(), agentEvents: false });
      const currentInbox = await ws.waitFor((msg) => msg.type === "inbox", 5_000);
      expect(UiServerMessage.parse(currentInbox)).toMatchObject({
        type: "inbox",
        items: [{ id: alertId }],
      });
      const res = await fetch(`${server.url}/api/af/merge`, {
        method: "POST",
        headers: { authorization: `Bearer ${token}`, "content-type": "application/json" },
        body: JSON.stringify({ project, run, expect: expectSha }),
        signal: AbortSignal.timeout(5_000),
      });
      expect(res.status).toBe(200);
      expect(await res.json()).toEqual(result);
      expect(calls).toEqual([
        {
          argv: ["merge", "--run", run, "--expect", expectSha],
          cwd: dir,
          kind: "write",
          human: true,
          timeoutMs: 60_000,
        },
      ]);
      expect(
        UiServerMessage.parse(
          await ws.waitFor((msg) => msg.type === "inbox" && msg.items.length === 0, 5_000),
        ),
      ).toEqual({
        type: "inbox",
        items: [],
        afInboxVersion: { serverId: expect.any(String), revision: expect.any(Number) },
      });
    } finally {
      ws?.close();
      if (server) await server.close();
      else {
        await prObserver.stop();
        projectionDb.close();
      }
      rmSync(dir, { recursive: true, force: true });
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
      composition: "core-stage1",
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
      "--composition",
      "core-stage1",
      "Run S0",
    ]);

    h.calls.length = 0;
    const badUuid = await postOp(h.app, "start", {
      project: "proj-1",
      card: "c-det",
      request_id: "not-a-uuid",
      title: "Bad UUID",
      provider: "claude",
      composition: "core-stage1",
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
            composition: "core-stage1",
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

  it("act uses argv from board as is and server src has zero forbidden flag assembly or comments", async () => {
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
    const choiceArgv = (run: string, option: string) => [
      "decision",
      "answer",
      "--worktree",
      "/tmp/af-repos/proj-1/int-run",
      "--run",
      run,
      "--option",
      option,
      "--if-unanswered",
      "--",
      "d1",
    ];
    const choice0Argv = choiceArgv("run-act", "1");
    const choice1Argv = choiceArgv("run-act", "2");
    const choice0C4Argv = choiceArgv("run-c4", "1");

    const parsedActions: BoardAction[] = [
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
    ];
    const rowJson = JSON.stringify({ run: "run-act", actions: parsedActions });

    const h = createHarness({
      runs: {
        "proj-1:run-act": { project: "proj-1", run: "run-act", row_json: rowJson },
        "proj-1:run-c4": {
          project: "proj-1",
          run: "run-c4",
          origin: "card:c4",
          card_state: "NEEDS_YOU",
          desired: "live",
          row: {
            actions: parsedActions.map((action) =>
              action.op === "decide"
                ? {
                    ...action,
                    choices: [
                      { label: "Fast", argv: choice0C4Argv },
                      { label: "Safe", argv: choiceArgv("run-c4", "2") },
                    ],
                  }
                : action,
            ),
          },
        },
      },
    });

    const actCases: Array<{
      body: { index: number } & Record<string, unknown>;
      expectedArgv: string[];
      choiceKey?: string;
    }> = [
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
        choiceKey: afActionChoiceKey({ label: "Safe", argv: choice1Argv }),
      },
      {
        body: { project: "proj-1", run: "run-act", op: "decide", index: 3, choice: "Fast" },
        expectedArgv: choice0Argv,
        choiceKey: afActionChoiceKey({ label: "Fast", argv: choice0Argv }),
      },
      {
        body: { project: "proj-1", run: "run-act", op: "decide", index: 3, text: "Safe" },
        expectedArgv: choice1Argv,
        choiceKey: afActionChoiceKey({ label: "Safe", argv: choice1Argv }),
      },
      {
        body: { project: "proj-1", run: "run-c4", op: "approve", index: 0 },
        expectedArgv: approveArgv,
      },
      {
        body: { project: "proj-1", run: "run-c4", op: "decide", index: 3, choice: 0 },
        expectedArgv: choice0C4Argv,
        choiceKey: afActionChoiceKey({ label: "Fast", argv: choice0C4Argv }),
      },
    ];

    for (const item of actCases) {
      h.calls.length = 0;
      const res = await postOp(h.app, "act", {
        ...item.body,
        action_key: afActionKey(parsedActions[item.body.index]),
        choice_key: item.choiceKey,
      });
      expect(res.status).toBe(200);
      expect(h.calls).toHaveLength(1);
      expect(h.calls[0]?.argv).toEqual(item.expectedArgv);
      expect(h.calls[0]?.human).toBe(true);
    }

    const routesSchemasPath = join(SERVER_SRC_DIR, "af/routes-schemas.ts");
    const routesTablePath = join(SERVER_SRC_DIR, "af/routes-table.ts");
    const routesAfPath = join(SERVER_SRC_DIR, "routes/af.ts");
    const testSelfPath = join(TEST_DIR, "routes.test.ts");

    for (const filePath of collectTsFiles(SERVER_SRC_DIR)) {
      const scanned = scanTypeScriptSource(readFileSync(filePath, "utf8"));
      expect(scanned.strings).not.toContain("--approve");
      expect(scanned.strings).not.toContain("--override");
      expect(scanned.strings).not.toContain("--take-over");
      expect(scanned.nonIndexedStrings).not.toContain("spec");
      expect(scanned.nonIndexedStrings).not.toContain("decision");
    }

    for (const filePath of [routesSchemasPath, routesTablePath, routesAfPath]) {
      const scanned = scanTypeScriptSource(readFileSync(filePath, "utf8"));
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

    for (const filePath of [routesSchemasPath, routesTablePath, routesAfPath, testSelfPath]) {
      const scanned = scanTypeScriptSource(readFileSync(filePath, "utf8"));
      expect(scanned.comments).toEqual([]);
    }
  });

  it("rejects stale approval tokens, decision IDs, and choice targets in unchanged slots", async () => {
    const h = createHarness();
    const project = "proj-1";
    const run = "run-stale";
    const approval = (token: string) => ({
      op: "approve",
      label: "Approve",
      argv: ["continue", "--run", run, "--approve", token],
    });
    const choice = (id: string, option: string) => ({
      label: "Continue",
      argv: [
        "decision",
        "answer",
        "--worktree",
        "/wt",
        "--run",
        run,
        "--option",
        option,
        "--if-unanswered",
        "--",
        id,
      ],
    });
    const decision = (id: string, option: string) => ({
      op: "decide",
      decision: id,
      question: "Proceed?",
      choices: [choice(id, option)],
    });
    const cases = [
      { rendered: approval("old"), projected: approval("new"), selection: {} },
      {
        rendered: decision("d1", "1"),
        projected: decision("d2", "1"),
        selection: { choice: 0, choice_key: afActionChoiceKey(choice("d1", "1")) },
      },
      {
        rendered: decision("d1", "1"),
        projected: decision("d1", "2"),
        selection: { choice: "Continue", choice_key: afActionChoiceKey(choice("d1", "1")) },
      },
    ];
    for (const { rendered, projected, selection } of cases) {
      h.setRun(project, run, { project, run, actions: [rendered] });
      const body = {
        project,
        run,
        op: rendered.op,
        index: 0,
        action_key: afActionKey(rendered),
        ...selection,
      };
      const current = await postOp(h.app, "act", body);
      expect(current.status).toBe(200);

      h.calls.length = 0;
      h.setRun(project, run, { project, run, actions: [projected] });
      const stale = await postOp(h.app, "act", body);
      expect(stale.status).toBe(409);
      expect(stale.json).toMatchObject({ error: { code: "action_unavailable" } });
      expect(h.calls).toHaveLength(0);
    }

    const indexOnly = await postOp(h.app, "act", {
      project,
      run,
      op: "decide",
      index: 0,
      choice: 0,
    });
    expect(indexOnly.status).toBe(409);
    expect(indexOnly.json).toMatchObject({ error: { code: "action_unavailable" } });
    expect(h.calls).toHaveLength(0);
  });

  it("passes free text only to stdin for the current projected action", async () => {
    const h = createHarness();
    const project = "proj-1";
    const run = "run-text";
    const argv = [
      "decision",
      "answer",
      "--worktree",
      "/tmp/af-repos/proj-1/run-text",
      "--run",
      run,
      "--id",
      "d1",
      "--text-stdin",
    ];
    const action: BoardAction = { op: "decide", decision: "d1", input: "text", argv, choices: [] };
    const text = "  --literal\n한글 answer  \n";
    const body = { project, run, op: "decide", index: 0, action_key: afActionKey(action), text };
    h.setRun(project, run, { project, run, actions: [action] });

    const result = await postOp(h.app, "act", body);
    expect(result.status).toBe(200);
    expect(h.calls).toHaveLength(1);
    expect(h.calls[0]).toMatchObject({ argv, stdin: text, human: true });
    const alreadyAnswered = "af: action_unavailable: decision already answered";
    h.setResponder(() => ({
      code: 2,
      stdout: "",
      stderr: `${alreadyAnswered}\n`,
      timedOut: false,
    }));
    const duplicate = await postOp(h.app, "act", body);
    expect(duplicate.status).toBe(409);
    expect(duplicate.json).toMatchObject({ error: { code: "action_unavailable" } });
    expect(h.calls).toHaveLength(2);
    expect(h.calls[1]).toEqual(h.calls[0]);

    for (const result of [
      { code: 2, stderr: `af: invalid answer\n${alreadyAnswered}\n`, timedOut: false },
      { code: 2, stderr: `${alreadyAnswered} elsewhere\n`, timedOut: false },
      { code: 1, stderr: `${alreadyAnswered}\n`, timedOut: false },
      { code: 2, stderr: `${alreadyAnswered}\n`, timedOut: true },
    ]) {
      h.setResponder(() => ({ ...result, stdout: "" }));
      const other = await postOp(h.app, "act", body);
      expect(other).toMatchObject({ status: 200, json: result });
    }

    const approval = { op: "approve", argv: ["continue", "--run", run, "--approve", "tok"] };
    const option = { label: "yes", argv: [...argv.slice(0, -1), "--option", "1"] };
    const choice = { op: "decide", decision: "d1", choices: [option] };
    h.setRun(project, run, { project, run, actions: [approval, choice] });
    h.setResponder(() => ({ code: 2, stdout: "", stderr: alreadyAnswered, timedOut: false }));
    expect(
      await postOp(h.app, "act", {
        project,
        run,
        op: "approve",
        index: 0,
        action_key: afActionKey(approval),
      }),
    ).toMatchObject({ status: 200, json: { code: 2, stderr: alreadyAnswered } });
    expect(
      await postOp(h.app, "act", {
        project,
        run,
        op: "decide",
        index: 1,
        action_key: afActionKey(choice),
        choice: 0,
        choice_key: afActionChoiceKey(option),
      }),
    ).toMatchObject({ status: 409, json: { error: { code: "action_unavailable" } } });
    expect(h.calls).toHaveLength(7);
    expect(h.calls.at(-1)).toMatchObject({ argv: approval.argv });
    expect(h.calls.at(-1)?.stdin).toBeUndefined();
    h.calls.length = 0;

    for (const invalid of [
      { ...action, decision: "new", argv: argv.map((value) => (value === "d1" ? "new" : value)) },
      { ...action, argv: [...argv.slice(0, -1), "--text"] },
      { ...action, input: undefined, choices: [{ label: text, argv }] },
    ]) {
      h.setRun(project, run, { project, run, actions: [invalid] });
      const rejected = await postOp(h.app, "act", body);
      expect(rejected.status).toBe(409);
      expect(rejected.json).toMatchObject({ error: { code: "action_unavailable" } });
    }
    expect(h.calls).toHaveLength(0);
  });

  it("rejects a conditionless legacy board choice without invoking af", async () => {
    const h = createHarness();
    const project = "proj-1";
    const run = "run-legacy-choice";
    const choice = {
      label: "Safe",
      argv: ["decision", "answer", "--worktree", "/wt", "--run", run, "--option", "2", "--", "d1"],
    };
    const action = { op: "decide", decision: "d1", choices: [choice] };
    h.setRun(project, run, { project, run, actions: [action] });
    const response = await postOp(h.app, "act", {
      project,
      run,
      op: "decide",
      index: 0,
      action_key: afActionKey(action),
      choice: 0,
      choice_key: afActionChoiceKey(choice),
    });
    expect(response).toMatchObject({
      status: 409,
      json: { error: { code: "action_unavailable" } },
    });
    expect(h.calls).toHaveLength(0);
  });

  it("rejects a projected choice after a terminal answer without changing the emitted argv", async () => {
    const project = "proj-1";
    const run = "run-choice";
    const choices = ["Fast", "Safe"].map((label, index) => ({
      label,
      argv: [
        "decision",
        "answer",
        "--worktree",
        "/tmp/af-repos/proj-1/run-choice",
        "--run",
        run,
        "--option",
        String(index + 1),
        "--if-unanswered",
        "--",
        "d1",
      ],
    }));
    const [fast, safe] = choices;
    if (!fast || !safe) throw new Error("Missing projected choices");
    const action = { op: "decide", decision: "d1", choices };
    const h = createHarness();
    h.setRun(project, run, { project, run, actions: [action] });
    const alreadyAnswered = "af: action_unavailable: decision already answered";
    let answer: string | undefined;
    const answerFromCli = ({ argv }: Pick<AfCall, "argv">): AfResult => {
      if (answer !== undefined && argv.at(-3) === "--if-unanswered") {
        return { code: 2, stdout: "", stderr: `${alreadyAnswered}\n`, timedOut: false };
      }
      answer = argv[7];
      return { code: 0, stdout: "", stderr: "", timedOut: false };
    };
    h.setResponder(answerFromCli);
    const body = {
      project,
      run,
      op: "decide",
      index: 0,
      action_key: afActionKey(action),
      choice: 1,
      choice_key: afActionChoiceKey(safe),
    };
    expect(answerFromCli(fast).code).toBe(0);
    const stale = await postOp(h.app, "act", body);
    expect(stale).toMatchObject({
      status: 409,
      json: { error: { code: "action_unavailable" } },
    });
    expect(answer).toBe("1");
    expect(h.calls).toHaveLength(1);
    expect(h.calls[0]).toMatchObject({ argv: safe.argv, human: true });
    expect(h.calls[0]?.stdin).toBeUndefined();

    for (const result of [
      { code: 2, stderr: `af: invalid option\n${alreadyAnswered}\n`, timedOut: false },
      { code: 2, stderr: `${alreadyAnswered} elsewhere\n`, timedOut: false },
      { code: 1, stderr: `${alreadyAnswered}\n`, timedOut: false },
      { code: 2, stderr: `${alreadyAnswered}\n`, timedOut: true },
    ]) {
      h.setResponder(() => ({ ...result, stdout: "" }));
      expect(await postOp(h.app, "act", body)).toMatchObject({ status: 200, json: result });
    }
    const forged = await postOp(h.app, "act", {
      ...body,
      choice_key: afActionChoiceKey({ ...safe, argv: [...safe.argv, "--injected"] }),
    });
    expect(forged.status).toBe(409);
    expect(h.calls).toHaveLength(5);
  });

  it("act without action is 409", async () => {
    const approval = {
      op: "approve",
      label: "Approve",
      argv: ["continue", "--run", "run-mismatch", "--approve", "tok"],
    };
    const onlyChoice = { label: "Only", argv: ["decision", "answer", "--worktree", "/wt", "only"] };
    const decision = {
      op: "decide",
      decision: "d1",
      argv: ["decision", "answer", "--worktree", "/wt", "fallback-never-used"],
      choices: [onlyChoice],
    };
    const approvalKey = afActionKey(approval);
    const decideKey = afActionKey(decision);
    const choiceKey = afActionChoiceKey(onlyChoice);
    const h = createHarness({
      runs: {
        "proj-1:run-empty": { project: "proj-1", run: "run-empty", actions: [] },
        "proj-1:run-mismatch": {
          project: "proj-1",
          run: "run-mismatch",
          actions: [approval, decision],
        },
        "proj-1:run-malformed": {
          project: "proj-1",
          run: "run-malformed",
          row_json: JSON.stringify({
            run: "run-malformed",
            actions: [
              null,
              { ...decision, choices: "not-an-array" },
              { ...decision, choices: [null, "bad", { label: "Broken", argv: [] }] },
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
      action_key: approvalKey,
    });
    expect(missingRun.status).toBe(409);
    expect(missingRun.json).toMatchObject({ error: { code: "action_unavailable" } });

    const emptyActions = await postOp(h.app, "act", {
      project: "proj-1",
      run: "run-empty",
      op: "approve",
      index: 0,
      action_key: approvalKey,
    });
    expect(emptyActions.status).toBe(409);
    expect(emptyActions.json).toMatchObject({ error: { code: "action_unavailable" } });

    const outOfRange = await postOp(h.app, "act", {
      project: "proj-1",
      run: "run-mismatch",
      op: "approve",
      index: 2,
      action_key: approvalKey,
    });
    expect(outOfRange.status).toBe(409);
    expect(outOfRange.json).toMatchObject({ error: { code: "action_unavailable" } });

    const opMismatch = await postOp(h.app, "act", {
      project: "proj-1",
      run: "run-mismatch",
      op: "spec_approve",
      index: 0,
      action_key: approvalKey,
    });
    expect(opMismatch.status).toBe(409);
    expect(opMismatch.json).toMatchObject({ error: { code: "action_unavailable" } });

    const missingChoiceIndex = await postOp(h.app, "act", {
      project: "proj-1",
      run: "run-mismatch",
      op: "decide",
      index: 1,
      action_key: decideKey,
      choice: 5,
      choice_key: choiceKey,
    });
    expect(missingChoiceIndex.status).toBe(409);
    expect(missingChoiceIndex.json).toMatchObject({ error: { code: "action_unavailable" } });

    const missingChoiceLabel = await postOp(h.app, "act", {
      project: "proj-1",
      run: "run-mismatch",
      op: "decide",
      index: 1,
      action_key: decideKey,
      choice: "Nonexistent",
      choice_key: choiceKey,
    });
    expect(missingChoiceLabel.status).toBe(409);
    expect(missingChoiceLabel.json).toMatchObject({ error: { code: "action_unavailable" } });

    const unmatchedText = await postOp(h.app, "act", {
      project: "proj-1",
      run: "run-mismatch",
      op: "decide",
      index: 1,
      action_key: decideKey,
      text: "arbitrary",
      choice_key: choiceKey,
    });
    expect(unmatchedText.status).toBe(409);
    expect(unmatchedText.json).toMatchObject({ error: { code: "action_unavailable" } });

    for (const malformedBody of [
      { op: "approve", index: 0, action_key: approvalKey },
      { op: "decide", index: 1, action_key: decideKey, choice: 0, choice_key: choiceKey },
      { op: "decide", index: 2, action_key: decideKey, choice: 0, choice_key: choiceKey },
      { op: "decide", index: 2, action_key: decideKey, choice: "Broken", choice_key: choiceKey },
      { op: "decide", index: 2, action_key: decideKey, text: "Broken", choice_key: choiceKey },
    ]) {
      const malformedRes = await postOp(h.app, "act", {
        project: "proj-1",
        run: "run-malformed",
        ...malformedBody,
      });
      expect(malformedRes.status).toBe(409);
      expect(malformedRes.json).toMatchObject({ error: { code: "action_unavailable" } });
    }

    const throwingProjectionApp = new Hono().route(
      "/api",
      afRoutes({
        af: async () => ({ code: 0, stdout: "", stderr: "", timedOut: false }),
        projection: {
          getProjects: () => [{ id: "proj-1", path: "/tmp/af-repos/proj-1" }],
          getRun: () => {
            throw new SyntaxError("corrupt row_json");
          },
        },
        hostId: "host-1",
        homeDir: "/tmp/af-home",
      }),
    );
    const throwingRes = await postOp(throwingProjectionApp, "act", {
      project: "proj-1",
      run: "run-corrupt",
      op: "approve",
      index: 0,
      action_key: approvalKey,
    });
    expect(throwingRes.status).toBe(409);
    expect(throwingRes.json).toMatchObject({ error: { code: "action_unavailable" } });

    expect(h.calls).toHaveLength(0);
  });

  it("0-C: rejects direct model on unmanaged /api/af/start and bare --model on managed /api/af/start", async () => {
    const h = createHarness();
    h.setResponder((call) => {
      const reqId = call.argv[call.argv.indexOf("--request-id") + 1] ?? "";
      const origin = call.argv[call.argv.indexOf("--origin") + 1] ?? "";
      call.onLine?.(JSON.stringify({ requested: reqId, origin, run: "run-ok" }));
      return { code: 0, stdout: "", stderr: "", timedOut: false };
    });

    const unmanagedBare = await postOp(h.app, "start", {
      project: "proj-1",
      card: "c-bad-1",
      title: "Reject bare model",
      provider: "claude",
      composition: "core-stage1@1",
      model: "claude-sonnet-4-6",
      task: "Must fail closed",
    });
    expect(unmanagedBare.status).toBe(400);
    expect(unmanagedBare.json).toMatchObject({ error: { code: "af_preset_required" } });

    const unmanagedRole = await postOp(h.app, "start", {
      project: "proj-1",
      card: "c-bad-2",
      title: "Reject unmanaged worker model",
      provider: "claude",
      composition: "core-stage1@1",
      model: "worker=sonnet",
      task: "Must use presets.json",
    });
    expect(unmanagedRole.status).toBe(400);
    expect(unmanagedRole.json).toMatchObject({ error: { code: "af_preset_required" } });

    const managedBare = await postOp(h.app, "start", {
      project: "proj-1",
      card: "c-bad-3",
      title: "Reject managed bare model",
      provider: "claude",
      composition: "core-stage1@1",
      managed: true,
      model: "claude-sonnet-4-6",
      task: "Managed bare model must fail",
    });
    expect(managedBare.status).toBe(400);
    expect(managedBare.json).toMatchObject({ error: { code: "af_preset_required" } });
    expect(h.calls).toHaveLength(0);

    const okRes = await postOp(h.app, "start", {
      project: "proj-1",
      card: "c-ok",
      title: "Unmanaged without model",
      provider: "claude",
      composition: "core-stage1@1",
      task: "Run without --model",
    });
    expect(okRes.status).toBe(200);
    expect(h.calls).toHaveLength(1);
    expect(h.calls[0]?.argv).not.toContain("--model");
  });

  it("ADR-0007 (afdesk/5): passes through custom v2 composition ids/paths, rejects unsafe paths, and maps composition_invalid / kit_too_old cleanly", async () => {
    const h = createHarness();
    h.setResponder((call) => {
      const reqId = call.argv[call.argv.indexOf("--request-id") + 1] ?? "";
      const origin = call.argv[call.argv.indexOf("--origin") + 1] ?? "";
      call.onLine?.(JSON.stringify({ requested: reqId, origin, run: "run-custom-1" }));
      return { code: 0, stdout: "", stderr: "", timedOut: false };
    });

    for (const validComposition of [
      "my-custom-flow",
      "my-custom-flow@2",
      ".agent-flow/compositions/custom-flow.yaml",
      ".agent-flow/compositions/team/custom-flow.yml",
      ".agent-flow/compositions/v1..v2.yaml",
      "./.agent-flow/compositions/custom-flow.yaml",
      "compositions/custom-flow.yaml",
    ]) {
      h.calls.length = 0;
      const res = await postOp(h.app, "start", {
        project: "proj-1",
        card: "c-custom",
        title: "Custom v2 flow",
        provider: "claude",
        composition: validComposition,
        task: "Run custom v2 composition",
      });
      expect(res.status, validComposition).toBe(200);
      expect(h.calls).toHaveLength(1);
      const compIdx = h.calls[0]?.argv.indexOf("--composition") ?? -1;
      expect(compIdx).toBeGreaterThan(-1);
      expect(h.calls[0]?.argv[compIdx + 1]).toBe(validComposition);
      expect(h.calls[0]?.human).toBe(true);
    }

    h.calls.length = 0;
    for (const unsafeComposition of [
      "--managed",
      "-x",
      " --flag",
      "./-flag.yaml",
      "../outside.yaml",
      ".agent-flow/compositions/../../etc/passwd.yaml",
      "..",
      "a/../b.yaml",
      "foo..bar",
      "MyCustomFlow",
      ".agent-flow/compositions/CUSTOM.YAML",
      "/etc/passwd",
      "/tmp/custom.yaml",
      "~/custom.yaml",
      "C:/evil.yaml",
      ".agent-flow\\compositions\\custom.yaml",
      ".agent-flow/compositions/not-yaml.txt",
      ".agent-flow/compositions//custom.yaml",
      "a/./b.yaml",
      "custom\n--managed",
      "custom\0",
      "custom flow",
    ]) {
      const res = await postOp(h.app, "start", {
        project: "proj-1",
        card: "c-unsafe",
        title: "Unsafe composition",
        provider: "claude",
        composition: unsafeComposition,
        task: "Must be rejected before af spawn",
      });
      expect(res.status, unsafeComposition).toBe(400);
      expect(res.json).toMatchObject({ error: { code: "bad_request" } });
    }
    expect(h.calls).toHaveLength(0);

    const validationErrors = [{ code: "V07", path: "edges.review", message: "forward cycle" }];
    const invalidStdout = JSON.stringify({
      refused: "composition_invalid",
      message: "forward cycle detected",
      errors: validationErrors,
    });
    h.setResponder(() => ({
      code: 2,
      stdout: `${invalidStdout}\n`,
      stderr: "af: composition_invalid: V07 forward cycle detected\n",
      timedOut: false,
    }));
    const invalidComp = await postOp(h.app, "start", {
      project: "proj-1",
      card: "c-invalid-yaml",
      title: "Invalid v2 YAML",
      provider: "claude",
      composition: ".agent-flow/compositions/bad.yaml",
      task: "Should return 422 composition_invalid",
    });
    expect(invalidComp.status).toBe(422);
    expect(invalidComp.json).toEqual({
      error: {
        code: "composition_invalid",
        message: "af: composition_invalid: V07 forward cycle detected",
      },
      code: 2,
      stdout: `${invalidStdout}\n`,
      stderr: "af: composition_invalid: V07 forward cycle detected\n",
      timedOut: false,
      diagnostic: {
        code: "composition_invalid",
        exitCode: 2,
        message: "Fix the custom v2 YAML composition validation errors and retry `af start`.",
        errors: validationErrors,
      },
    });
    expect(h.backgroundErrors).toHaveLength(0);

    h.setResponder(() => ({
      code: 78,
      stdout: "",
      stderr: "af: kit_too_old: custom compositions require capability afdesk/5\n",
      timedOut: false,
    }));
    const oldKit = await postOp(h.app, "start", {
      project: "proj-1",
      card: "c-old-kit",
      title: "Old kit",
      provider: "claude",
      composition: ".agent-flow/compositions/custom.yaml",
      task: "Should return 409 kit_too_old",
    });
    expect(oldKit.status).toBe(409);
    expect(oldKit.json).toEqual({
      error: {
        code: "kit_too_old",
        message: "af: kit_too_old: custom compositions require capability afdesk/5",
      },
      code: 78,
      stdout: "",
      stderr: "af: kit_too_old: custom compositions require capability afdesk/5\n",
      timedOut: false,
      diagnostic: {
        code: "kit_too_old",
        exitCode: 78,
        message: "Run `af install` for this repository after unfinished runs settle.",
      },
    });

    h.setResponder(() => ({
      code: 78,
      stdout: "",
      stderr: "af: kit_upgrade_blocked: 1 unfinished run uses an older kit\n",
      timedOut: false,
    }));
    const blockedKit = await postOp(h.app, "start", {
      project: "proj-1",
      card: "c-blocked-kit",
      title: "Blocked kit upgrade",
      provider: "claude",
      composition: ".agent-flow/compositions/custom.yaml",
      task: "Should return 409 kit_upgrade_blocked",
    });
    expect(blockedKit.status).toBe(409);
    expect(blockedKit.json).toMatchObject({
      error: { code: "kit_upgrade_blocked" },
      code: 78,
      diagnostic: {
        code: "kit_upgrade_blocked",
        exitCode: 78,
      },
    });

    h.calls.length = 0;
    h.setResponder(() => ({
      code: 2,
      stdout: '{"refused":"secret_shaped"}\n',
      stderr: "af: secret_shaped: argument looks like a secret\n",
      timedOut: false,
    }));
    const secretRes = await postOp(h.app, "start", {
      project: "proj-1",
      card: "c-secret",
      title: "Secret check",
      provider: "claude",
      composition: "sk-1234567890abcdef1234567890abcdef",
      task: "Delegated to af seal_all",
    });
    expect(secretRes.status).toBe(502);
    expect(secretRes.json).toMatchObject({
      error: { code: "af_start_failed" },
      code: 2,
      stdout: '{"refused":"secret_shaped"}\n',
    });
    expect(h.calls).toHaveLength(1);
    expect(h.backgroundErrors).toHaveLength(0);
  });
});
