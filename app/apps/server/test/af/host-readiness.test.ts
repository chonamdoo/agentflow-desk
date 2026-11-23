import { mkdirSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, it, vi } from "vitest";
import { ProjectionDb } from "../../src/af/projection-db";
import type { AfInvokeFn, AfResult } from "../../src/af/routes-table";
import { openDatabase } from "../../src/db/client";
import { mountAfApi } from "../support/af-api";
import { removeTree } from "../support/remove-tree";

it.each(["ready", "timeout"] as const)("uses shared startup host readiness (%s)", async (mode) => {
  const home = mkdtempSync(join(tmpdir(), "af-host-readiness-"));
  const path = join(home, "repo");
  mkdirSync(path);
  const db = openDatabase(":memory:");
  const projection = new ProjectionDb(":memory:");
  const board = {
    schema: "af-board/1",
    projects: [{ id: "p1", path, board: { cards: [], runs: [] } }],
  };
  const ok: AfResult = { code: 0, stdout: "", stderr: "", timedOut: false };
  const checks: AbortSignal[] = [];
  const invoke = vi.fn<AfInvokeFn>(async (call) => {
    if (call.argv.includes("--board")) return { ...ok, stdout: JSON.stringify(board) };
    if (call.argv[0] === "host") {
      if (!call.signal) throw new Error("Missing host readiness signal");
      checks.push(call.signal);
      if (mode === "timeout" && checks.length === 1) return new Promise<never>(() => {});
      return { ...ok, stdout: "host-startup\n" };
    }
    if (call.argv[0] === "start") {
      const requested = call.argv[call.argv.indexOf("--request-id") + 1];
      const origin = call.argv[call.argv.indexOf("--origin") + 1];
      const stdout = JSON.stringify({ requested, origin, run: "run-1" });
      call.onLine?.(stdout);
      return { ...ok, stdout };
    }
    if (call.argv.includes("--watch")) return new Promise<never>(() => {});
    return ok;
  });
  const { app, wiring } = mountAfApi({ home, db, projection, bootstrapHost: true }, invoke);
  const start = () =>
    app.request("/api/af/start", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        project: "p1",
        title: "First action",
        provider: "claude",
        task: "Run task",
        composition: "single",
      }),
    });
  vi.useFakeTimers();
  try {
    await wiring.start();
    expect(checks).toHaveLength(1);
    const prepared = wiring.prepareHost();
    if (mode === "timeout") {
      await vi.advanceTimersByTimeAsync(5_000);
      await prepared;
      expect(checks[0]?.aborted).toBe(true);
      const before = invoke.mock.calls.length;
      const response = await start();
      expect(response.status).toBe(500);
      expect(await response.json()).toMatchObject({ error: { code: "missing_host_id" } });
      expect(invoke.mock.calls).toHaveLength(before);
      await vi.advanceTimersByTimeAsync(5_000);
      expect(checks).toHaveLength(2);
    } else {
      await prepared;
    }
    const before = invoke.mock.calls.length;
    const response = await start();
    expect(response.status).toBe(200);
    expect(invoke.mock.calls.slice(before)).toMatchObject([
      [
        {
          argv: expect.arrayContaining(["start", "--host", "host-startup"]),
          cwd: path,
          human: true,
        },
      ],
    ]);
  } finally {
    wiring.stop();
    vi.useRealTimers();
    projection.close();
    db.close();
    await removeTree(home);
  }
});
