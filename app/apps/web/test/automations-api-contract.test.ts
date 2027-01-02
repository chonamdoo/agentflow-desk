import { describe, expect, it } from "vitest";
import { formatStarterSetToast } from "@/components/automations/meta";
import { httpAutomationsApi } from "@/lib/api/automations-api";
import type { Fetcher } from "@/lib/api/http";
import { mockAutomationsApi } from "@/lib/api/mock/automations";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { inboxItems } from "@/lib/api/mock/fixtures/sessions";
import { MockWorld } from "@/lib/api/mock/world";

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

  it("aligns mock templates and starterSet defaults with #5261 and #5252", async () => {
    const world = new MockWorld();
    world.snapshot.automations = [];
    const api = mockAutomationsApi(world);

    const templates = await api.templates();
    const coverage = templates.find((item) => item.id === "test-coverage");
    const triage = templates.find((item) => item.id === "issue-triage");
    expect(coverage?.starter).toBe(false);
    expect(triage?.action.type).toBe("triage");
    if (triage?.action.type === "triage") {
      expect(triage.action.policy?.comment).toBe(false);
    }

    const localFirst = await api.starterSet("p-notes", false);
    const localIds = localFirst.automations.map((item) => item.templateId);
    expect(localIds).toEqual(["security-audit", "dependency-updates"]);
    expect(localFirst.automations.every((item) => item.enabled === false)).toBe(true);

    const audit = localFirst.automations.find((item) => item.templateId === "security-audit");
    expect(audit).toBeDefined();
    if (audit) {
      await api.setEnabled(audit.id, true);
    }
    const localReadd = await api.starterSet("p-notes", false);
    expect(
      localReadd.automations.find((item) => item.templateId === "security-audit")?.enabled,
    ).toBe(true);
    expect(
      localReadd.automations.find((item) => item.templateId === "dependency-updates")?.enabled,
    ).toBe(false);

    const githubFirst = await api.starterSet("p-billing", false);
    const githubIds = githubFirst.automations.map((item) => item.templateId);
    expect(githubIds).toContain("issue-triage");
    expect(githubIds).toContain("stale-pr-follow-up");
    expect(githubIds).not.toContain("test-coverage");
    expect(githubFirst.automations.every((item) => item.enabled === false)).toBe(true);

    await expect(api.starterSet("missing-project", false)).rejects.toThrow(/No project/);
    const archivedProject = world.snapshot.projects.find((p) => p.id === "p-notes");
    if (archivedProject) archivedProject.archivedAt = "2027-01-01T00:00:00.000Z";
    await expect(api.starterSet("p-notes", false)).rejects.toThrow(/read-only/i);

    expect(
      formatStarterSetToast(
        [
          { id: "a-remote-on", enabled: true },
          { id: "a-new-off", enabled: false },
        ],
        new Set(),
        true,
        true,
      ),
    ).toBe("기본 묶음 1개를 꺼진 상태로 추가했어요 (이미 켜 둔 1개는 유지)");
    expect(
      formatStarterSetToast([{ id: "a-remote-on", enabled: true }], new Set(), true, false),
    ).toBe("Starter set already added (1 on kept on)");
    expect(
      formatStarterSetToast(
        [
          { id: "a-1", enabled: false },
          { id: "a-2", enabled: false },
        ],
        new Set(["a-1", "a-2"]),
        true,
        true,
      ),
    ).toBe("기본 묶음 2개가 이미 꺼진 상태로 들어 있어요");
  });
});
