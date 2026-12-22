import { EventEnvelope } from "@codeden/contracts";
import { QueryClient } from "@tanstack/react-query";
import { describe, expect, it, vi } from "vitest";
import { httpAutomationsApi } from "@/lib/api/automations-api";
import type { Fetcher } from "@/lib/api/http";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { inboxItems } from "@/lib/api/mock/fixtures/sessions";
import { automationKeys, invalidateAutomations } from "@/lib/automations";

const SERVER_LIST_ITEM = {
  automation: {
    id: "auto-1",
    name: "Refactor sweep",
    description: "Small, safe cleanups.",
    enabled: true,
    source: "database",
    templateId: "refactor-sweep",
    trigger: { type: "cron", expression: "0 3 * * 6" },
    action: { type: "start_session", prompt: "Run the refactor sweep." },
    target: { type: "project", projectId: "p-1" },
    guards: {
      overlapPolicy: "skip-if-running",
      maxConcurrent: 1,
      maxPerDay: null,
      quietHours: null,
      catchUpMissed: false,
    },
    workKey: "automation:refactor-sweep",
    createdBy: "user",
    createdAt: "2026-12-13T00:00:00.000Z",
    updatedAt: "2026-12-13T00:00:00.000Z",
  },
  states: [
    {
      projectId: "p-1",
      enabled: true,
      enabledOverride: null,
      paused: false,
      nextRunAt: "2026-12-19T03:00:00.000Z",
      skipNextAt: "2026-12-19T03:00:00.000Z",
    },
  ],
  lastRun: null,
  path: null,
  readOnly: false,
};

const FILE_LIST_ITEM = {
  ...SERVER_LIST_ITEM,
  automation: {
    ...SERVER_LIST_ITEM.automation,
    id: "auto-file",
    source: "project_file",
  },
  states: [
    {
      ...SERVER_LIST_ITEM.states[0],
      enabled: false,
      paused: true,
      nextRunAt: null,
      skipNextAt: null,
    },
  ],
  readOnly: true,
};

describe("httpAutomationsApi contract alignment (#1176)", () => {
  it("requests ?format=list on unscoped list and all single-item mutations/reads without fabricating client state", async () => {
    const calls: string[] = [];
    const listEnvelope = {
      automations: [SERVER_LIST_ITEM, FILE_LIST_ITEM],
      errors: [],
    };
    const http: Fetcher = {
      get: async <T>(path: string, parse: (v: unknown) => T) => {
        calls.push(`GET ${path}`);
        if (path.startsWith("/automations/auto-file")) return parse(FILE_LIST_ITEM);
        if (path.startsWith("/automations/auto-1")) return parse(SERVER_LIST_ITEM);
        return parse(listEnvelope);
      },
      post: async <T>(path: string, _body: unknown, parse: (v: unknown) => T) => {
        calls.push(`POST ${path}`);
        if (path.endsWith("/skip-next")) {
          return parse({
            ok: true,
            skipped: {
              automationId: "auto-1",
              projectId: "p-1",
              name: "Refactor sweep",
              workKey: "automation:refactor-sweep",
              at: "2026-12-19T03:00:00.000Z",
              skipped: true,
            },
          });
        }
        if (path.endsWith("/unskip-next")) {
          return parse({
            ok: true,
            next: {
              automationId: "auto-1",
              projectId: "p-1",
              name: "Refactor sweep",
              workKey: "automation:refactor-sweep",
              at: "2026-12-19T03:00:00.000Z",
              skipped: false,
            },
          });
        }
        if (path.endsWith("/starter")) {
          return parse({ automations: [SERVER_LIST_ITEM.automation] });
        }
        return parse(SERVER_LIST_ITEM);
      },
      call: async <T>(method: string, path: string, _body?: unknown, parse?: (v: unknown) => T) => {
        calls.push(`${method} ${path}`);
        return (parse ? parse(SERVER_LIST_ITEM) : undefined) as T;
      },
      raw: async () => new Response(null, { status: 200 }),
    };

    const api = httpAutomationsApi(http);
    const scoped = await api.list("p-1");
    expect(scoped.automations).toHaveLength(2);
    expect(scoped.automations[0]?.automation.guards.maxPerDay).toBeNull();
    expect(scoped.automations[0]?.states[0]?.skipNextAt).toBe("2026-12-19T03:00:00.000Z");
    expect(scoped.automations[1]?.readOnly).toBe(true);
    expect(scoped.automations[1]?.states[0]?.paused).toBe(true);

    await api.list();
    const fetched = await api.get("auto-file");
    expect(fetched.readOnly).toBe(true);
    expect(fetched.states[0]?.paused).toBe(true);

    const created = await api.create({
      templateId: "refactor-sweep",
      projectId: "p-1",
      enabled: true,
    });
    expect(created.automation.guards.maxPerDay).toBeNull();
    expect(created.states[0]?.nextRunAt).toBe("2026-12-19T03:00:00.000Z");

    await api.update("auto-1", { name: "Refactor sweep" });
    await api.setEnabled("auto-1", true, "p-1");
    await api.setEnabled("auto-1", false);
    await api.duplicate("auto-1");
    const skipped = await api.skipNext("auto-1", "p-1");
    expect(skipped?.skipped).toBe(true);
    const unskipped = await api.unskipNext("auto-1", "p-1");
    expect(unskipped?.skipped).toBe(false);

    expect(calls).toEqual([
      "GET /automations?projectId=p-1",
      "GET /automations?format=list",
      "GET /automations/auto-file?format=list",
      "POST /automations?format=list",
      "PATCH /automations/auto-1?format=list",
      "POST /automations/auto-1/enable?format=list",
      "POST /automations/auto-1/disable?format=list",
      "POST /automations/auto-1/duplicate?format=list",
      "POST /automations/auto-1/skip-next",
      "POST /automations/auto-1/unskip-next",
    ]);
  });

  it("rejects raw flat AutomationRecord responses instead of fabricating client state", async () => {
    const rawFlat = SERVER_LIST_ITEM.automation;
    const rawHttp: Fetcher = {
      get: async <T>(_path: string, parse: (v: unknown) => T) => parse(rawFlat),
      post: async <T>(_path: string, _body: unknown, parse: (v: unknown) => T) => parse(rawFlat),
      call: async <T>(_method: string, _path: string, _body?: unknown, parse?: (v: unknown) => T) =>
        (parse ? parse(rawFlat) : undefined) as T,
      raw: async () => new Response(null, { status: 200 }),
    };

    const api = httpAutomationsApi(rawHttp);
    await expect(api.get("auto-1")).rejects.toThrow();
    await expect(
      api.create({ templateId: "refactor-sweep", projectId: "p-1", enabled: true }),
    ).rejects.toThrow();
    await expect(api.update("auto-1", { name: "Renamed" })).rejects.toThrow();
    await expect(api.setEnabled("auto-1", true)).rejects.toThrow();
    await expect(api.duplicate("auto-1")).rejects.toThrow();
  });

  it("parses real schedule.updated wire envelopes and invalidates automations and project-status queries", () => {
    const qc = new QueryClient();
    const spy = vi.spyOn(qc, "invalidateQueries");
    const parsed = EventEnvelope.parse({
      seq: 1,
      ts: "2026-12-13T00:00:00.000Z",
      sessionId: null,
      type: "schedule.updated",
      payload: {
        action: "automation_schedule_updated",
        automationId: "auto-1",
        projectId: "p-1",
        paused: null,
        botId: null,
        routineId: null,
        runId: null,
        estop: null,
      },
    });
    invalidateAutomations(qc, parsed);
    expect(spy).toHaveBeenCalledWith({ queryKey: automationKeys.all });
    expect(spy).toHaveBeenCalledWith({ queryKey: ["project-status"] });
  });

  it("validates precheck args and all 4 triage/report wire outcomes strictly", async () => {
    const calls: { path: string; body: unknown }[] = [];
    const sampleSession = makeSession({
      id: "sess-1",
      role: "agent",
      status: "running",
      provider: "claude",
      purpose: "Fix bug",
      workKey: "issue:42",
      projectId: "p-1",
    });
    const sampleInboxItem = {
      ...inboxItems[0],
      id: "inbox-1",
      projectId: "p-1",
    };
    let nextTriageResponse: unknown = { status: "recorded" };
    const http: Fetcher = {
      get: async <T>(_path: string, parse: (v: unknown) => T) => parse(SERVER_LIST_ITEM),
      post: async <T>(path: string, body: unknown, parse: (v: unknown) => T) => {
        calls.push({ path, body });
        if (path === "/automations/precheck/validate-args") {
          return parse({ ok: true });
        }
        if (path === "/automations/triage/report") {
          return parse(nextTriageResponse);
        }
        return parse(SERVER_LIST_ITEM);
      },
      call: async <T>(_method: string, _path: string, _body?: unknown, parse?: (v: unknown) => T) =>
        (parse ? parse(SERVER_LIST_ITEM) : undefined) as T,
      raw: async () => new Response(null, { status: 200 }),
    };

    const api = httpAutomationsApi(http);

    const precheck = await api.validateArgs({
      trigger: { type: "cron", expression: "0 9 * * 1-5" },
    });
    expect(precheck).toEqual({ ok: true });

    const recorded = await api.reportTriage({
      projectId: "p-1",
      issueNumber: 42,
      decision: "needs_info",
      summary: "Missing repro steps",
    });
    expect(recorded).toEqual({ status: "recorded" });

    nextTriageResponse = {
      status: "inbox",
      workKey: "issue:42",
      item: sampleInboxItem,
      seq: 7,
    };
    const inbox = await api.reportTriage({
      projectId: "p-1",
      issueNumber: 42,
      title: "Issue #42",
      decision: "ready",
      summary: "Ready to triage",
      policyAllowStart: false,
    });
    expect(inbox.status).toBe("inbox");
    if (inbox.status === "inbox") {
      expect(inbox.item.id).toBe("inbox-1");
    }

    nextTriageResponse = {
      status: "already_running",
      workKey: "issue:42",
      existing: sampleSession,
      settledCount: 1,
      seq: 8,
    };
    const alreadyRunning = await api.reportTriage({
      projectId: "p-1",
      issueNumber: 42,
      decision: "ready",
      summary: "Already running",
    });
    expect(alreadyRunning.status).toBe("already_running");
    if (alreadyRunning.status === "already_running") {
      expect(alreadyRunning.existing.id).toBe("sess-1");
    }

    nextTriageResponse = {
      status: "started",
      workKey: "issue:42",
      session: sampleSession,
      start: {
        status: "started",
        sessionId: "sess-1",
        session: sampleSession,
      },
      seq: 9,
    };
    const started = await api.reportTriage({
      projectId: "p-1",
      issueNumber: 42,
      decision: "ready",
      summary: "Start immediately",
      policyAllowStart: true,
    });
    expect(started.status).toBe("started");
    if (started.status === "started") {
      expect(started.session.id).toBe("sess-1");
    }

    nextTriageResponse = { status: "inbox" };
    await expect(
      api.reportTriage({
        projectId: "p-1",
        issueNumber: 42,
        decision: "ready",
        summary: "Missing wire fields",
      }),
    ).rejects.toThrow();

    await expect(
      api.reportTriage({
        projectId: "",
        issueNumber: 0,
        decision: "ready",
        summary: "",
      }),
    ).rejects.toThrow();

    expect(calls[0]?.path).toBe("/automations/precheck/validate-args");
    expect(calls[1]?.path).toBe("/automations/triage/report");
  });
});

describe("automation events the server sends", () => {
  it.each([
    ["automation.created", { automationId: "auto-1" }],
    ["automation.updated", { automationId: "auto-1" }],
    ["automation.deleted", { automationId: "auto-1" }],
    ["automation.imported", { count: 1, ids: ["auto-1"] }],
    ["automation.guard.denied", { automationId: "auto-1", skippedRunId: "run-1" }],
    ["automation.run.waiting", { runId: "run-1", automationId: "auto-1" }],
    ["automation.run.admitted", { runId: "run-1", automationId: "auto-1" }],
    ["automation.run.started", { runId: "run-1", automationId: "auto-1" }],
    ["automation.run.updated", { runId: "run-1", status: "running" }],
    ["automation.run.completed", { runId: "run-1", status: "completed" }],
    ["automation.run.failed", { runId: "run-1", status: "failed" }],
    ["automation.run.cancelled", { runId: "run-1" }],
    ["automation.reservation.released", { runId: "run-1", status: "failed" }],
  ])("%s refreshes the automation views", (type, payload) => {
    const event = EventEnvelope.parse({
      seq: 7,
      ts: "2026-12-22T00:00:00.000Z",
      sessionId: null,
      type,
      payload,
    });
    const queryClient = new QueryClient();
    const invalidate = vi.spyOn(queryClient, "invalidateQueries");
    invalidateAutomations(queryClient, event);
    expect(invalidate).toHaveBeenCalledWith({ queryKey: automationKeys.all });
    expect(invalidate).toHaveBeenCalledWith({ queryKey: ["project-status"] });
  });
});
