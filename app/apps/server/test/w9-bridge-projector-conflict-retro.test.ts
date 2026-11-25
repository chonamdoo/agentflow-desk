import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Hono } from "hono";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AfConflictTracker } from "../src/af/conflict";
import { FileIncidentTrackingStore } from "../src/af/incident-tracking-store";
import { type AfBoardAllSnapshot, ProjectionDb, projectionDbPath } from "../src/af/projection-db";
import {
  Projector,
  type ProjectorCall,
  type ProjectorResult,
  type WatchProcess,
} from "../src/af/projector";
import { type AfRetroReport, projectRetroProposals } from "../src/af/retro-proposals";
import { afRetroRoutes } from "../src/routes/af-retro";
import { errorResponse } from "../src/routes/validate";

const tempDirs: string[] = [];

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

afterEach(() => {
  vi.useRealTimers();
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

async function flushMicrotasks(): Promise<void> {
  for (let i = 0; i < 8; i += 1) {
    await Promise.resolve();
  }
}

function makeBoardSnapshot(projectPath: string, runCount: number): AfBoardAllSnapshot {
  const runs = Array.from({ length: runCount }, (_, i) => {
    const id = `run-${String(i).padStart(2, "0")}`;
    return {
      run: id,
      desired: "live" as const,
      intent_pending: false,
      origin: `card:c-${i}`,
      request_id: `req-${i}`,
      attempt: { task: "t1", n: 1 },
      waiting_on: "none",
      scope: { frozen: false, leaves: [] },
      cleanup: { pending: [], recovery: [] },
      lock: { held: false },
      card_state: "WORKING" as const,
      host: "local-host",
      worktree: join(projectPath, `wt-${id}`),
    };
  });
  const cards = runs.map((r, i) => ({
    key: `card:c-${i}`,
    origin: `card:c-${i}`,
    title: `Card ${i}`,
    provider: "claude",
    host: "local-host",
    request_id: `req-${i}`,
    run: r.run,
    card_state: "WORKING" as const,
  }));
  return {
    schema: "af-board/1",
    projects: [
      {
        id: "proj-w9",
        path: projectPath,
        board: { schema: "af-board/1", cards, runs },
      },
    ],
  };
}

function makeCoreRetroReport(overrides: Partial<AfRetroReport> = {}): AfRetroReport {
  return {
    format: "af-retro/1",
    read_only: true,
    run: null,
    runs_analyzed: 5,
    outcomes: {
      done: 5,
      aborted: 0,
      active: 0,
      blocked_events: 0,
      task_failures: 0,
      provider_errors: 0,
    },
    verify: {
      total: 5,
      green: 5,
      failed: 0,
      error: 0,
      unavailable: 0,
      incomplete: 0,
      invalid: 0,
      flaky: 0,
      contract_broken: 0,
      test_first: 5,
      failing_gates: {},
    },
    cost: {
      calls: 5,
      usd: 0.5,
      known_usd: 0.5,
      usd_missing: 0,
      effort_drift_calls: 0,
      effort_unknown_calls: 0,
      model_drift_calls: 0,
    },
    review: {
      total: 5,
      approve: 5,
      request_changes: 0,
      unavailable: 0,
      rework_renders: 0,
      ungrounded_findings: 0,
      partial_or_failed_coverage: 0,
      limit_reached: 0,
      max_request_changes_per_run: 0,
    },
    skills: {
      renders: 5,
      budget_over_renders: 0,
      truncated_renders: 0,
      total_render_bytes: 2048,
      total_skill_bytes: 512,
      skipped_skill_events: 0,
      skill_reads: 5,
      full_reads: 5,
      partial_reads: 0,
      duplicate_reads: 0,
      top_read_files: [],
    },
    runs: Array.from({ length: 5 }, (_, idx) => ({
      run: `019a0000-0000-7000-8000-00000000000${idx + 1}`,
      composition: "bugfix@1",
      models_observed: ["claude-opus-5-5"],
      status: "done" as const,
      verify_total: 1,
      verify_failed: 0,
      verify_error: 0,
      verify_unavailable: 0,
      verify_incomplete: 0,
      verify_invalid: 0,
      verify_flaky: 0,
      review_request_changes: 0,
      rework_renders: 0,
      calls: 1,
      known_usd: 0.1,
      usd_missing: 0,
      effort_drift_calls: 0,
      skill_reads: 1,
      duplicate_skill_reads: 0,
      budget_over_renders: 0,
    })),
    recommendations: [],
    ...overrides,
  };
}

describe("Wave-9 Track A: Projector M-11, Conflict P1-7, and Retro #79", () => {
  it("accepts 64 KiB cursors, extracts watch_seq, and backs off stalled-cursor exit-1 after healthyWindowReached (M-11)", async () => {
    vi.useFakeTimers();
    const home = makeTempDir("w9-proj-");
    const db = new ProjectionDb(projectionDbPath(home));
    const snapshot = makeBoardSnapshot(home, 1);

    const watchCalls: ProjectorCall[] = [];
    const streams: Array<{
      emit: (line: string) => void;
      exit: (code: number, stderr?: string) => void;
    }> = [];

    const projector = new Projector({
      db,
      invoke: async (call) =>
        call.argv.includes("--board")
          ? { code: 0, stdout: JSON.stringify(snapshot), stderr: "", timedOut: false }
          : { code: 0, stdout: "{}", stderr: "", timedOut: false },
      watch: (call): WatchProcess => {
        watchCalls.push(call);
        let resolveResult!: (res: ProjectorResult) => void;
        const result = new Promise<ProjectorResult>((resolve) => {
          resolveResult = resolve;
        });
        let settled = false;
        streams.push({
          emit: (line) => {
            if (!settled) call.onLine?.(line);
          },
          exit: (code, stderr = "") => {
            if (settled) return;
            settled = true;
            resolveResult({ code, stdout: "", stderr, timedOut: false });
          },
        });
        return {
          result,
          stop: () => {
            if (!settled) {
              settled = true;
              resolveResult({ code: 0, stdout: "", stderr: "", timedOut: false });
            }
          },
        };
      },
      cwd: home,
    });

    try {
      await projector.start();
      expect(watchCalls).toHaveLength(1);

      const largeRunEntries = Array.from(
        { length: 220 },
        (_, i) => `proj-w9/019a0000-0000-7000-8000-${String(i).padStart(12, "0")}=${i + 1}`,
      ).join(",");
      const longCursor = `v1:2500:2500;${largeRunEntries}`;
      expect(longCursor.length).toBeGreaterThan(4_096);
      expect(longCursor.length).toBeLessThan(65_536);

      streams[0]?.emit('{"watch_seq":2500,"global_seq":10,"seq":1,"name":"ledger.appended"}');
      streams[0]?.exit(1, `watch event limit reached — resume with --cursor ${longCursor}`);
      await flushMicrotasks();

      expect(watchCalls).toHaveLength(2);
      expect(watchCalls[1]?.argv).toEqual([
        "status",
        "--all",
        "--watch",
        "--events",
        "--cursor",
        longCursor,
      ]);

      await vi.advanceTimersByTimeAsync(6_000);
      await flushMicrotasks();
      streams[1]?.exit(1, `watch stalled — resume with --cursor ${longCursor}`);
      await flushMicrotasks();

      expect(watchCalls).toHaveLength(2);
      expect(projector.getWatchState().status).toBe("backoff");
      expect(projector.getWatchState().consecutiveErrors).toBe(1);
    } finally {
      projector.stop();
      db.close();
    }
  });

  it("covers antipodal pairs in 50 live runs across bounded refreshes without blind spots (New P1-7)", async () => {
    const dir = makeTempDir("w9-conflict-50-");
    const db = new ProjectionDb(projectionDbPath(dir));
    const snapshot = makeBoardSnapshot(dir, 50);
    for (const run of snapshot.projects[0]?.board.runs ?? []) {
      if (run.worktree) mkdirSync(run.worktree, { recursive: true });
    }
    db.applySnapshot(snapshot);

    const fileByRun = new Map<string, string>([
      ["wt-run-00", "antipodal-a.ts\n"],
      ["wt-run-25", "antipodal-a.ts\n"],
      ["wt-run-10", "antipodal-b.ts\n"],
      ["wt-run-35", "antipodal-b.ts\n"],
      ["wt-run-24", "antipodal-c.ts\n"],
      ["wt-run-49", "antipodal-c.ts\n"],
    ]);

    const tracker = new AfConflictTracker({
      db,
      maxRunsPerProject: 25,
      maxPairsPerProject: 300,
      exec: async (_cmd, _args, opts) => {
        const baseName = (opts?.cwd ?? "").split("/").at(-1) ?? "";
        return {
          code: 0,
          stdout: fileByRun.get(baseName) ?? "",
          stderr: "",
          notFound: false,
          timedOut: false,
          path: "/usr/bin/git",
        };
      },
    });

    const detectedPairs = new Set<string>();
    for (let tick = 0; tick < 10; tick += 1) {
      const overlaps = await tracker.refresh();
      for (const ov of overlaps) {
        const pairKey = [ov.runA, ov.runB].sort().join(":");
        detectedPairs.add(pairKey);
      }
    }

    expect(detectedPairs.has("run-00:run-25")).toBe(true);
    expect(detectedPairs.has("run-10:run-35")).toBe(true);
    expect(detectedPairs.has("run-24:run-49")).toBe(true);

    await tracker.stop();
    db.close();
  });

  it("holds proposals when Core #181 observations comparability is withheld, emits complete subtract_lx_skill fields, and wires incidentTrackingStore in afRetroRoutes (Desk #79)", async () => {
    const withheldReport = makeCoreRetroReport({
      observations: {
        confirmed_started_runs: 5,
        unreadable_runs: 0,
        comparability: {
          status: "withheld",
          causal_claim: "not_declared",
          reason: "observational_p0_only",
        },
        cohorts: [
          {
            treatment_digest: "digest-1",
            environment: {
              host: "mac",
              provider: "claude",
              models_observed: ["claude-opus-5-5"],
            },
            runs_started: 5,
            done: 5,
            aborted: 0,
            active: 0,
          },
        ],
      },
      recommendations: [
        {
          code: "skill_budget_or_truncation",
          severity: "medium",
          category: "skills",
          targetSurface: "skills",
          evidence: "2 over-budget renders",
          action: "Convert oversized inline skill to index form",
        },
      ],
    });

    const held = projectRetroProposals(withheldReport, {
      projectId: "proj-w9",
      modelObserved: "claude-opus-5-5",
    });
    expect(held.judgmentHeld).toBe(true);
    expect(held.proposals).toHaveLength(0);
    expect(held.holdReasons.some((r) => r.startsWith("core_comparability_withheld:"))).toBe(true);
    expect(held.observationsSummary).toEqual({
      confirmedStartedRuns: 5,
      unreadableRuns: 0,
      cohortCount: 1,
      comparabilityStatus: "withheld",
      comparabilityReason: "observational_p0_only",
    });

    const comparableReport = makeCoreRetroReport({
      observations: {
        confirmed_started_runs: 5,
        unreadable_runs: 0,
        comparability: {
          status: "comparable",
          causal_claim: "not_declared",
        },
        cohorts: [
          {
            treatment_digest: "digest-2",
            runs_started: 5,
            done: 5,
            aborted: 0,
            active: 0,
          },
        ],
      },
    });
    const projected = projectRetroProposals(comparableReport, {
      projectId: "proj-w9",
      modelObserved: "claude-opus-5-5",
      attachedLessons: [
        {
          lessonId: "lx-old-skill-hint",
          attachedAtModel: "claude-sonnet-4-5",
          category: "skills",
          relatedCodes: ["skill_budget_or_truncation"],
        },
      ],
    });
    expect(projected.judgmentHeld).toBe(false);
    const sub = projected.proposals.find((p) => p.kind === "subtract_lx_skill");
    expect(sub).toBeDefined();
    if (sub && sub.kind === "subtract_lx_skill") {
      expect(sub.triggerCondition.length).toBeGreaterThan(0);
      expect(sub.summarySentence.length).toBeGreaterThan(0);
      expect(sub.removeWhen.length).toBeGreaterThan(0);
    }

    const home = makeTempDir("w9-retro-inc-");
    const incidentStore = new FileIncidentTrackingStore(home);
    const app = new Hono()
      .onError((error, c) => errorResponse(error, c))
      .route(
        "/",
        afRetroRoutes({
          af: async () => ({ code: 0, stdout: "{}", stderr: "", timedOut: false }),
          resolveProjectPath: async () => home,
          incidentTrackingStore: incidentStore,
        }),
      );
    const incRes = await app.request("/incidents");
    expect(incRes.status).toBe(200);
    expect(await incRes.json()).toEqual({
      readOnly: true,
      trackedCount: 0,
      tracking: {},
    });
  });
});
