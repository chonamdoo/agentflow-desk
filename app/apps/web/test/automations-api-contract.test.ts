import { EventEnvelope } from "@codeden/contracts";
import { QueryClient } from "@tanstack/react-query";
import { describe, expect, it, vi } from "vitest";
import { httpAutomationsApi } from "@/lib/api/automations-api";
import type { Fetcher } from "@/lib/api/http";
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
});
