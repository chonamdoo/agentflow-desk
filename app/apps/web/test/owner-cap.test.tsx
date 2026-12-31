import {
  type AutonomyLevel,
  type ExecutionDecision,
  type ForkKind,
  type Project,
  ProviderCapabilities,
  type ProviderInfo,
  type Session,
  Settings,
  type Snapshot,
} from "@codeden/contracts";
import { QueryClient } from "@tanstack/react-query";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ProjectGithub } from "@/components/github/project-github";
import { ProjectSettings } from "@/components/project/project-settings";
import { AutonomySettings } from "@/components/settings/autonomy-settings";
import type { CodeDenClient, PolicyEvaluateInput } from "@/lib/api/client";
import { createMockClient } from "@/lib/api/mock";
import { projects as fixtureProjects, providers as known } from "@/lib/api/mock/fixtures/world";
import { applyLevels } from "@/lib/apply-level";
import { planLevelChanges } from "@/lib/project-permissions";
import { snapshotKey } from "@/lib/queries";
import { setSnapshotHost } from "@/lib/snapshot-inbox";
import { useConnectionStore } from "@/stores/connection";
import { renderWithClient } from "./utils";

async function setup(
  ownerCap: AutonomyLevel,
  levels: AutonomyLevel[] = [],
  unattendedCap: AutonomyLevel = "full",
  provider?: ProviderInfo,
  forks: (ForkKind | null)[] = [],
  effectiveLevels?: (AutonomyLevel | undefined)[],
) {
  const base = createMockClient();
  const snapshot = await base.getSnapshot();
  const template = snapshot.sessions.find((s) => s.role === "agent") as Session;
  const sessions = levels.map((autonomy, i) => ({
    ...template,
    id: `s-${i}`,
    title: `Task ${i}`,
    status: i === 0 ? ("running" as const) : ("idle" as const),
    archivedAt: null,
    autonomy,
    ...(effectiveLevels && effectiveLevels[i] !== undefined
      ? { effectiveAutonomy: effectiveLevels[i] }
      : {}),
    ...(forks[i]
      ? { forkedFrom: { sessionId: "s-0", checkpoint: null, kind: forks[i] as ForkKind } }
      : {}),
    ...(provider ? { provider: provider.id, model: null, accountId: null } : {}),
  }));
  let current: Snapshot = {
    ...snapshot,
    sessions,
    ...(provider ? { runner: { ...snapshot.runner, providers: [provider] } } : {}),
    settings: { ...snapshot.settings, autonomy: { default: "auto", ownerCap, unattendedCap } },
  };
  const updateSession = vi.fn(async (id: string, patch: { autonomy?: AutonomyLevel }) => {
    const found = current.sessions.find((s) => s.id === id) as Session;
    const next = { ...found, ...patch } as Session;
    current = { ...current, sessions: current.sessions.map((s) => (s.id === id ? next : s)) };
    return next;
  });
  const updateSettings = vi.fn(async (patch: { autonomy?: Partial<Settings["autonomy"]> }) => {
    const settings = {
      ...current.settings,
      autonomy: { ...current.settings.autonomy, ...patch.autonomy },
    };
    current = { ...current, settings };
    return settings;
  });
  const getSessions = vi.fn(async (ids: readonly string[]) =>
    current.sessions.filter((s) => ids.includes(s.id)),
  );
  return { ...base, getSnapshot: async () => current, getSessions, updateSession, updateSettings };
}

const levelsIn = (id: string) =>
  Array.from(screen.getByTestId(id).querySelectorAll("[data-autonomy-level]")).map((node) => [
    node.getAttribute("data-autonomy-level"),
    node.getAttribute("aria-pressed"),
  ]);

describe("the owner's permission limit", () => {
  it("saves the limit and keeps every default level on offer, saying what is lowered", async () => {
    const client = await setup("full");
    renderWithClient(<AutonomySettings />, client);
    await screen.findByTestId("owner-cap-warning");
    fireEvent.click(
      within(screen.getByTestId("owner-cap-cards")).getByRole("button", { name: /Supervised/ }),
    );
    const cards = screen.getByTestId("autonomy-cards");
    await waitFor(() =>
      expect(within(cards).getAllByText("Lowered to Supervised when it runs.")).toHaveLength(2),
    );
    expect(client.updateSettings).toHaveBeenCalledWith({ autonomy: { ownerCap: "supervised" } });
    expect(levelsIn("autonomy-cards")).toEqual([
      ["read_only", "false"],
      ["supervised", "false"],
      ["auto", "true"],
      ["full", "false"],
    ]);
    expect(screen.queryByTestId("owner-cap-warning")).toBeNull();
    fireEvent.click(within(cards).getByRole("button", { name: /^Full/ }));
    await waitFor(() =>
      expect(client.updateSettings).toHaveBeenLastCalledWith({ autonomy: { default: "full" } }),
    );
  });
});

const unheardOf: ProviderInfo = {
  id: "acme",
  displayName: "Acme local",
  capabilities: ProviderCapabilities.parse({}),
  models: [],
};

describe.each([...known, unheardOf])("on $id", (provider) => {
  const note = "Lowered to Supervised when it runs.";

  it("starts work on an issue with the level that was picked", async () => {
    const client = await setup("supervised", [], "full", provider);
    const startSession = vi.fn(async () => ({ status: "skipped" as const }));
    client.startSession = startSession;
    const project = fixtureProjects.find((p) => p.id === "p-storefront") as Project;
    const { issues } = await client.github.issues(project.id, "open");
    const issue = issues.find((i) => i.sessionIds.length === 0);
    renderWithClient(<ProjectGithub project={project} />, client, { withRouter: true });
    fireEvent.click(await screen.findByTestId(`issue-start-${issue?.number}`));
    const levels = await screen.findByTestId<HTMLSelectElement>("issue-start-permission");
    await waitFor(() =>
      expect(Array.from(levels.options).map((o) => o.value)).toEqual([
        ...(provider.capabilities.readOnly ? ["read_only"] : []),
        "supervised",
        "auto",
        "full",
      ]),
    );
    fireEvent.change(levels, { target: { value: "full" } });
    expect(levels.selectedOptions[0]?.textContent).toContain(note);
    fireEvent.click(screen.getByTestId("issue-start-confirm"));
    await waitFor(() =>
      expect(startSession).toHaveBeenCalledWith(
        expect.objectContaining({ autonomy: "full", provider: provider.id }),
      ),
    );
  });
});

describe("changing every open session", () => {
  it("asks first, says how many go up, and reports what did not change", async () => {
    const client = await setup("auto", ["full", "supervised", "auto"]);
    client.updateSession.mockRejectedValueOnce(new Error("busy"));
    renderWithClient(<AutonomySettings />, client);
    const section = await screen.findByTestId("settings-open-sessions");
    expect(section.textContent).toContain("Task 0, Task 1");
    expect(section.textContent).toContain("Saved above the limit: 1.");
    fireEvent.click(within(section).getByRole("button", { name: "Change all" }));
    expect(client.updateSession).not.toHaveBeenCalled();
    expect(section.textContent).toContain("Permissions go up for 1 of them.");
    fireEvent.click(within(section).getByRole("button", { name: "Change all 2" }));
    const alert = await within(section).findByRole("alert");
    expect(alert.textContent).toContain("Task 0: busy");
    expect(client.updateSession.mock.calls).toEqual([
      ["s-0", { autonomy: "auto" }],
      ["s-1", { autonomy: "auto" }],
    ]);
    expect(section.textContent).toContain("Changed to Auto: 1");
  });

  const readers: (ForkKind | null)[] = [null, "side_chat", "review"];

  it("leaves side chats and reviews read-only when changing every project at once", async () => {
    const client = await setup(
      "full",
      ["supervised", "read_only", "read_only"],
      "full",
      undefined,
      readers,
    );
    renderWithClient(<AutonomySettings />, client);
    const section = await screen.findByTestId("settings-open-sessions");
    expect(section.textContent).toContain("Task 0");
    expect(section.textContent).not.toContain("Task 1");
    expect(section.textContent).not.toContain("Task 2");
    fireEvent.click(within(section).getByRole("button", { name: "Change all" }));
    fireEvent.click(within(section).getByRole("button", { name: "Change all 1" }));
    await waitFor(() => expect(section.textContent).toContain("Changed to Full: 1"));
    expect(client.updateSession.mock.calls).toEqual([["s-0", { autonomy: "full" }]]);
  });

  it("does not put an older answer over a newer session", async () => {
    const client = await setup("auto", ["full"]);
    const queryClient = new QueryClient();
    const snapshot = await client.getSnapshot();
    const session = snapshot.sessions[0] as Session;
    const newer = { ...session, status: "idle" as const, updatedAt: "2099-01-01T00:00:00.000Z" };
    client.updateSession.mockImplementationOnce(async () => {
      queryClient.setQueryData(snapshotKey, { ...snapshot, sessions: [newer] });
      return { ...session, autonomy: "auto" };
    });
    await applyLevels(client, queryClient, planLevelChanges([session], "auto", []));
    expect(queryClient.getQueryData<Snapshot>(snapshotKey)?.sessions).toEqual([newer]);
  });
});

describe("the unattended permission limit", () => {
  it("saves unattendedCap and reflects ownerCap lowering", async () => {
    const client = await setup("supervised", [], "full");
    renderWithClient(<AutonomySettings />, client);
    const cards = await screen.findByTestId("unattended-cap-cards");
    await waitFor(() => expect(cards.hasAttribute("disabled")).toBe(false));
    expect(screen.getByTestId("unattended-cap-warning")).toBeTruthy();
    expect(within(cards).getAllByText("Lowered to Supervised when it runs.")).toHaveLength(2);
    fireEvent.click(within(cards).getByRole("button", { name: /^Auto/ }));
    await waitFor(() =>
      expect(client.updateSettings).toHaveBeenCalledWith({
        autonomy: { unattendedCap: "auto" },
      }),
    );
  });

  it("locks unattendedCap for non-owner remote contexts", async () => {
    const client = await setup("auto", [], "auto");
    const remoteClient = {
      ...client,
      diagnostics: {
        ...client.diagnostics,
        getRealtimeAuthContext: vi.fn(async () => ({
          authenticated: true,
          signedIn: true,
          remote: true,
          mode: "lan-token" as const,
        })),
      },
    };
    renderWithClient(<AutonomySettings />, remoteClient);
    await screen.findByTestId("unattended-cap-lock-notice");
    expect(screen.getByTestId("unattended-cap-cards").hasAttribute("disabled")).toBe(true);
  });
});

describe("permission scope server policy evaluation", () => {
  afterEach(() => {
    useConnectionStore.getState().resetHostConnection();
  });

  async function setupWithPolicy(
    evaluate: (input: PolicyEvaluateInput) => Promise<ExecutionDecision>,
    opts?: {
      ownerCap?: AutonomyLevel;
      levels?: AutonomyLevel[];
      effectiveLevels?: (AutonomyLevel | undefined)[];
      forks?: (ForkKind | null)[];
      getSnapshot?: CodeDenClient["getSnapshot"];
      getSessions?: CodeDenClient["getSessions"];
    },
  ) {
    const base = await setup(
      opts?.ownerCap ?? "full",
      opts?.levels ?? ["full"],
      "full",
      undefined,
      opts?.forks ?? [],
      opts?.effectiveLevels,
    );
    const startSession = vi.fn(base.startSession);
    const updateProject = vi.fn(base.updateProject);
    const evaluateMock = vi.fn(evaluate);
    const getSessionsMock = opts?.getSessions ? vi.fn(opts.getSessions) : base.getSessions;
    const client: CodeDenClient = {
      ...base,
      kind: "http",
      ...(opts?.getSnapshot ? { getSnapshot: opts.getSnapshot } : {}),
      getSessions: getSessionsMock,
      startSession,
      updateProject,
      sessionPolicy: {
        evaluate: evaluateMock,
        candidates: vi.fn(async () => []),
      },
    };
    return {
      client,
      evaluateMock,
      getSessionsMock,
      updateSettings: base.updateSettings,
      updateSession: base.updateSession,
      startSession,
      updateProject,
    };
  }

  it("renders server explanation across scopes without guessing session policy", async () => {
    const {
      client,
      evaluateMock,
      getSessionsMock,
      updateSettings,
      updateSession,
      startSession,
      updateProject,
    } = await setupWithPolicy(
      async (input) => {
        if (input.surface === "automation") {
          return {
            allowed: true,
            code: null,
            reason: null,
            effectiveAutonomy: "supervised",
            requestedAutonomy: "auto",
            requestedAutonomySource: "surface_default",
            autonomyRestrictions: [{ reason: "unattended_cap", cap: "supervised" }],
          };
        }
        if (input.role === "pm") {
          return {
            allowed: true,
            code: null,
            reason: null,
            effectiveAutonomy: "read_only",
            requestedAutonomy: "read_only",
            requestedAutonomySource: "role_default",
            autonomyRestrictions: [],
          };
        }
        if (input.projectId) {
          return {
            allowed: true,
            code: null,
            reason: null,
            effectiveAutonomy: "supervised",
            requestedAutonomy: "supervised",
            requestedAutonomySource: "project_override",
            autonomyRestrictions: [],
          };
        }
        return {
          allowed: true,
          code: null,
          reason: null,
          effectiveAutonomy: "supervised",
          requestedAutonomy: "full",
          requestedAutonomySource: "global_default",
          autonomyRestrictions: [{ reason: "non_owner_grant", cap: "supervised" }],
        };
      },
      {
        levels: ["full"],
        effectiveLevels: ["auto"],
        forks: ["fork"],
      },
    );

    renderWithClient(<AutonomySettings />, client);

    const policySection = await screen.findByTestId("permission-scope-policy");
    await waitFor(() =>
      expect(
        within(policySection)
          .getByTestId("permission-scope-result")
          .getAttribute("data-scope-status"),
      ).toBe("confirmed"),
    );
    expect(within(policySection).getByTestId("permission-scope-requested").textContent).toBe(
      "Full · Global default",
    );
    expect(within(policySection).getByTestId("permission-scope-effective").textContent).toBe(
      "Supervised",
    );
    expect(within(policySection).getByTestId("permission-scope-chain").textContent).toContain(
      "Non-owner grant limit: Supervised",
    );

    const selector = within(policySection).getByTestId("permission-scope-selector");

    fireEvent.click(within(selector).getByRole("button", { name: "Project" }));
    await waitFor(() =>
      expect(within(policySection).getByTestId("permission-scope-requested").textContent).toBe(
        "Supervised · Project override",
      ),
    );
    expect(within(policySection).getByTestId("permission-scope-badge").textContent).toBe(
      "Project override",
    );

    fireEvent.click(within(selector).getByRole("button", { name: "Session" }));
    await waitFor(() =>
      expect(
        within(policySection)
          .getByTestId("permission-scope-result")
          .getAttribute("data-scope-status"),
      ).toBe("session_effective"),
    );
    expect(getSessionsMock).toHaveBeenCalledWith(["s-0"]);
    expect(evaluateMock).toHaveBeenCalledTimes(2);
    expect(within(policySection).getByTestId("permission-scope-badge").textContent).toBe(
      "Source & reason unconfirmed",
    );
    expect(within(policySection).getByTestId("permission-scope-requested").textContent).toBe(
      "Unconfirmed",
    );
    expect(within(policySection).getByTestId("permission-scope-effective").textContent).toBe(
      "Auto",
    );
    const sessionChainText =
      within(policySection).getByTestId("permission-scope-chain").textContent ?? "";
    expect(sessionChainText).toContain("Source & reason: Unconfirmed");
    expect(sessionChainText).toContain("Effective: Auto");
    expect(sessionChainText).not.toContain("Explicit request");
    expect(sessionChainText).not.toContain("Parent session cap");

    fireEvent.click(within(selector).getByRole("button", { name: "PM role" }));
    await waitFor(() =>
      expect(within(policySection).getByTestId("permission-scope-requested").textContent).toBe(
        "Read-only · Role default",
      ),
    );
    expect(within(policySection).getByTestId("permission-scope-effective").textContent).toBe(
      "Read-only",
    );

    fireEvent.click(within(selector).getByRole("button", { name: "Unattended" }));
    await waitFor(() =>
      expect(within(policySection).getByTestId("permission-scope-chain").textContent).toContain(
        "Unattended cap: Supervised",
      ),
    );
    expect(within(policySection).getByTestId("permission-scope-effective").textContent).toBe(
      "Supervised",
    );

    const table = screen.getByTestId("permission-scope-table");
    expect(within(table).getByTestId("permission-scope-row-caps").textContent).toBe(
      "Connected server",
    );
    expect(within(table).getByTestId("permission-scope-row-default").textContent).toBe(
      "Connected server",
    );
    expect(within(table).getByTestId("permission-scope-row-project").textContent).toBe("Project");
    expect(within(table).getByTestId("permission-scope-row-session").textContent).toBe("Session");
    expect(within(table).getByTestId("permission-scope-row-notifications").textContent).toBe(
      "This browser",
    );
    expect(within(table).getByTestId("permission-scope-row-microphone").textContent).toBe(
      "This browser",
    );

    expect(evaluateMock).toHaveBeenCalledTimes(4);
    expect(updateSettings).not.toHaveBeenCalled();
    expect(updateSession).not.toHaveBeenCalled();
    expect(startSession).not.toHaveBeenCalled();
    expect(updateProject).not.toHaveBeenCalled();
  });

  it("leaves existing session unconfirmed when server omits effectiveAutonomy", async () => {
    const { client, evaluateMock, getSessionsMock } = await setupWithPolicy(
      async () => ({
        allowed: true,
        code: null,
        reason: null,
        effectiveAutonomy: "auto",
        requestedAutonomy: "auto",
        requestedAutonomySource: "global_default",
        autonomyRestrictions: [],
      }),
      {
        levels: ["full"],
        effectiveLevels: [undefined],
      },
    );

    renderWithClient(<AutonomySettings />, client);
    const policySection = await screen.findByTestId("permission-scope-policy");
    await waitFor(() =>
      expect(
        within(policySection)
          .getByTestId("permission-scope-result")
          .getAttribute("data-scope-status"),
      ).toBe("confirmed"),
    );

    const selector = within(policySection).getByTestId("permission-scope-selector");
    fireEvent.click(within(selector).getByRole("button", { name: "Session" }));
    const result = within(policySection).getByTestId("permission-scope-result");
    await waitFor(() => {
      expect(result.getAttribute("data-scope-status")).toBe("unconfirmed");
      expect(result.getAttribute("data-unconfirmed-reason")).toBe("legacy_server");
    });
    expect(getSessionsMock).toHaveBeenCalledWith(["s-0"]);
    expect(evaluateMock).toHaveBeenCalledTimes(1);
    expect(within(policySection).getByTestId("permission-scope-effective").textContent).toContain(
      "Unconfirmed",
    );
    expect(within(policySection).getByTestId("permission-scope-requested").textContent).toBe(
      "Unconfirmed",
    );
  });

  it("keeps existing session unconfirmed on disconnect and host switch", async () => {
    const { client, evaluateMock } = await setupWithPolicy(
      async () => ({
        allowed: true,
        code: null,
        reason: null,
        effectiveAutonomy: "auto",
        requestedAutonomy: "auto",
        requestedAutonomySource: "global_default",
        autonomyRestrictions: [],
      }),
      {
        levels: ["full"],
        effectiveLevels: ["supervised"],
      },
    );

    useConnectionStore.getState().setHostMode("normal", "server-a");
    renderWithClient(<AutonomySettings />, client);
    const policySection = await screen.findByTestId("permission-scope-policy");
    await waitFor(() =>
      expect(
        within(policySection)
          .getByTestId("permission-scope-result")
          .getAttribute("data-scope-status"),
      ).toBe("confirmed"),
    );

    const selector = within(policySection).getByTestId("permission-scope-selector");
    fireEvent.click(within(selector).getByRole("button", { name: "Session" }));
    const result = within(policySection).getByTestId("permission-scope-result");
    await waitFor(() => expect(result.getAttribute("data-scope-status")).toBe("session_effective"));
    expect(within(policySection).getByTestId("permission-scope-effective").textContent).toBe(
      "Supervised",
    );

    act(() => {
      useConnectionStore.getState().markDisconnected(Date.now());
    });
    await waitFor(() => {
      expect(result.getAttribute("data-scope-status")).toBe("unconfirmed");
      expect(result.getAttribute("data-unconfirmed-reason")).toBe("offline");
    });

    act(() => {
      useConnectionStore.getState().markHealthy(Date.now(), { instanceId: "server-b" });
    });
    await waitFor(() => {
      expect(result.getAttribute("data-scope-status")).toBe("unconfirmed");
      expect(result.getAttribute("data-unconfirmed-reason")).toBe("server_switching");
    });
    expect(within(policySection).getByTestId("permission-scope-effective").textContent).toContain(
      "Unconfirmed",
    );
    expect(evaluateMock).toHaveBeenCalledTimes(1);
  });

  it("treats missing snapshot as unavailable without guessing permissions", async () => {
    const { client, evaluateMock, getSessionsMock } = await setupWithPolicy(
      async () => ({
        allowed: true,
        code: null,
        reason: null,
        effectiveAutonomy: "auto",
        requestedAutonomy: "auto",
        requestedAutonomySource: "global_default",
        autonomyRestrictions: [],
      }),
      {
        getSnapshot: vi.fn(async () => {
          throw new Error("snapshot unavailable");
        }),
      },
    );

    renderWithClient(<AutonomySettings />, client);
    const result = await screen.findByTestId("permission-scope-result");
    await waitFor(() => {
      expect(result.getAttribute("data-scope-status")).toBe("unconfirmed");
      expect(result.getAttribute("data-unconfirmed-reason")).toBe("unavailable");
    });
    expect(screen.getByTestId("permission-scope-effective").textContent).toContain("Unconfirmed");
    expect(evaluateMock).not.toHaveBeenCalled();

    const selector = screen.getByTestId("permission-scope-selector");
    fireEvent.click(within(selector).getByRole("button", { name: "Session" }));
    await waitFor(() => {
      expect(result.getAttribute("data-scope-status")).toBe("unconfirmed");
      expect(result.getAttribute("data-unconfirmed-reason")).toBe("unavailable");
    });
    expect(getSessionsMock).not.toHaveBeenCalled();
    expect(evaluateMock).not.toHaveBeenCalled();
  });

  it("shows legacy server 4-field responses as unconfirmed without guessing source or caps", async () => {
    const { client, updateSettings, startSession } = await setupWithPolicy(async () => ({
      allowed: true,
      code: null,
      reason: null,
      effectiveAutonomy: "auto",
    }));

    renderWithClient(<AutonomySettings />, client);

    const result = await screen.findByTestId("permission-scope-result");
    await waitFor(() => {
      expect(result.getAttribute("data-scope-status")).toBe("unconfirmed");
      expect(result.getAttribute("data-unconfirmed-reason")).toBe("legacy_server");
    });
    expect(screen.getByTestId("permission-scope-effective").textContent).toContain("Unconfirmed");
    expect(screen.getByTestId("permission-scope-requested").textContent).toBe("Unconfirmed");
    expect(updateSettings).not.toHaveBeenCalled();
    expect(startSession).not.toHaveBeenCalled();
  });

  it("keeps scope unconfirmed while offline or switching servers without leaking stale decisions", async () => {
    let resolveSecond: ((value: ExecutionDecision) => void) | null = null;
    let callCount = 0;
    const { client, evaluateMock } = await setupWithPolicy(async () => {
      callCount += 1;
      if (callCount === 1) {
        return {
          allowed: true,
          code: null,
          reason: null,
          effectiveAutonomy: "auto",
          requestedAutonomy: "auto",
          requestedAutonomySource: "global_default",
          autonomyRestrictions: [],
        };
      }
      return new Promise<ExecutionDecision>((resolve) => {
        resolveSecond = resolve;
      });
    });

    useConnectionStore.getState().setHostMode("normal", "server-a");
    renderWithClient(<AutonomySettings />, client);

    const result = await screen.findByTestId("permission-scope-result");
    await waitFor(() => expect(result.getAttribute("data-scope-status")).toBe("confirmed"));
    expect(screen.getByTestId("permission-scope-effective").textContent).toBe("Auto");

    act(() => {
      useConnectionStore.getState().markDisconnected(Date.now());
    });
    await waitFor(() => {
      expect(result.getAttribute("data-scope-status")).toBe("unconfirmed");
      expect(result.getAttribute("data-unconfirmed-reason")).toBe("offline");
    });

    act(() => {
      useConnectionStore.getState().markHealthy(Date.now(), { instanceId: "server-b" });
    });
    await waitFor(() =>
      expect(result.getAttribute("data-unconfirmed-reason")).toBe("server_switching"),
    );
    expect(evaluateMock).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole("button", { name: "Recheck" }));
    await waitFor(() => expect(evaluateMock).toHaveBeenCalledTimes(2));
    expect(result.getAttribute("data-scope-status")).toBe("unconfirmed");
    expect(result.getAttribute("data-unconfirmed-reason")).toBe("loading");

    act(() => {
      resolveSecond?.({
        allowed: false,
        code: "estop_active",
        reason: "Emergency stop active",
        effectiveAutonomy: null,
        requestedAutonomy: "auto",
        requestedAutonomySource: "global_default",
        autonomyRestrictions: [],
      });
    });
    await waitFor(() => expect(result.getAttribute("data-scope-status")).toBe("denied"));
    expect(screen.getByTestId("permission-scope-effective").textContent).toContain("estop_active");
  });

  it("displays server policy decision inside ProjectSettings without writing settings", async () => {
    const project = fixtureProjects[0] as Project;
    const { client, updateSettings, updateProject } = await setupWithPolicy(async (input) => ({
      allowed: true,
      code: null,
      reason: null,
      effectiveAutonomy: "supervised",
      requestedAutonomy: "full",
      requestedAutonomySource: input.projectId ? "project_override" : "global_default",
      autonomyRestrictions: [{ reason: "owner_cap", cap: "supervised" }],
    }));

    renderWithClient(<ProjectSettings project={{ ...project, autonomy: "full" }} />, client, {
      withRouter: true,
    });

    const result = await screen.findByTestId("project-permission-scope-result");
    await waitFor(() => expect(result.getAttribute("data-scope-status")).toBe("confirmed"));
    expect(screen.getByTestId("project-permission-scope-requested").textContent).toBe(
      "Full · Project override",
    );
    expect(screen.getByTestId("project-permission-scope-effective").textContent).toBe("Supervised");
    expect(updateSettings).not.toHaveBeenCalled();
    expect(updateProject).not.toHaveBeenCalled();
  });

  it("isolates accountScope and ignores late policy responses across same-origin account swap", async () => {
    let resolveFirst: ((value: ExecutionDecision) => void) | null = null;
    let callCount = 0;
    const { client, evaluateMock } = await setupWithPolicy(async () => {
      callCount += 1;
      if (callCount === 1) {
        return new Promise<ExecutionDecision>((resolve) => {
          resolveFirst = resolve;
        });
      }
      return {
        allowed: true,
        code: null,
        reason: null,
        effectiveAutonomy: "supervised",
        requestedAutonomy: "auto",
        requestedAutonomySource: "global_default",
        autonomyRestrictions: [{ reason: "non_owner_grant", cap: "supervised" }],
      };
    });

    useConnectionStore.getState().setHostMode("normal", "server-a");
    useConnectionStore.getState().setAccountScope("acct-a");
    renderWithClient(<AutonomySettings />, client);

    const result = await screen.findByTestId("permission-scope-result");
    await waitFor(() => expect(evaluateMock).toHaveBeenCalledTimes(1));
    expect(result.getAttribute("data-scope-status")).toBe("unconfirmed");

    act(() => {
      useConnectionStore.getState().setAccountScope("acct-b");
    });
    await waitFor(() => expect(evaluateMock).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(result.getAttribute("data-scope-status")).toBe("confirmed"));
    expect(screen.getByTestId("permission-scope-effective").textContent).toBe("Supervised");

    act(() => {
      resolveFirst?.({
        allowed: true,
        code: null,
        reason: null,
        effectiveAutonomy: "full",
        requestedAutonomy: "full",
        requestedAutonomySource: "global_default",
        autonomyRestrictions: [],
      });
    });
    await Promise.resolve();
    await Promise.resolve();
    expect(result.getAttribute("data-scope-status")).toBe("confirmed");
    expect(screen.getByTestId("permission-scope-effective").textContent).toBe("Supervised");
  });

  it("drops stale policy decision on boot-hold and re-evaluates until server answers", async () => {
    let resolveBootHold: ((value: ExecutionDecision) => void) | null = null;
    let callCount = 0;
    const { client, evaluateMock } = await setupWithPolicy(async () => {
      callCount += 1;
      if (callCount === 1) {
        return {
          allowed: true,
          code: null,
          reason: null,
          effectiveAutonomy: "auto",
          requestedAutonomy: "auto",
          requestedAutonomySource: "global_default",
          autonomyRestrictions: [],
        };
      }
      return new Promise<ExecutionDecision>((resolve) => {
        resolveBootHold = resolve;
      });
    });

    useConnectionStore.getState().setHostMode("normal", "server-a");
    renderWithClient(<AutonomySettings />, client);

    const result = await screen.findByTestId("permission-scope-result");
    await waitFor(() => expect(result.getAttribute("data-scope-status")).toBe("confirmed"));
    expect(screen.getByTestId("permission-scope-effective").textContent).toBe("Auto");

    act(() => {
      useConnectionStore.getState().setHostMode("boot-hold", "server-a");
    });
    await waitFor(() => {
      expect(evaluateMock).toHaveBeenCalledTimes(2);
      expect(result.getAttribute("data-scope-status")).toBe("unconfirmed");
      expect(result.getAttribute("data-unconfirmed-reason")).toBe("loading");
    });

    act(() => {
      resolveBootHold?.({
        allowed: false,
        code: "host_boot_hold",
        reason: "Host is in boot-hold mode; resume the host before starting new work.",
        effectiveAutonomy: null,
        requestedAutonomy: "auto",
        requestedAutonomySource: "global_default",
        autonomyRestrictions: [],
      });
    });
    await waitFor(() => expect(result.getAttribute("data-scope-status")).toBe("denied"));
    expect(screen.getByTestId("permission-scope-effective").textContent).toContain(
      "host_boot_hold",
    );
  });

  it("shows unavailable when new host snapshot fails with null snapshotHost, recovers on Recheck, and keeps first host binding guarded", async () => {
    const baseSnapshot = await createMockClient().getSnapshot();
    let shouldFailSnapshot = false;
    const getSnapshot = vi.fn(async () => {
      if (shouldFailSnapshot) {
        throw new Error("new host snapshot unavailable");
      }
      return baseSnapshot;
    });
    const { client, evaluateMock } = await setupWithPolicy(
      async () => ({
        allowed: true,
        code: null,
        reason: null,
        effectiveAutonomy: "auto",
        requestedAutonomy: "auto",
        requestedAutonomySource: "global_default",
        autonomyRestrictions: [],
      }),
      { getSnapshot },
    );

    const { queryClient } = renderWithClient(<AutonomySettings />, client);
    const result = await screen.findByTestId("permission-scope-result");
    await waitFor(() => expect(result.getAttribute("data-scope-status")).toBe("confirmed"));
    expect(evaluateMock).toHaveBeenCalledTimes(1);

    act(() => {
      useConnectionStore.getState().setHostMode("normal", "server-a");
    });
    await waitFor(() => {
      expect(result.getAttribute("data-scope-status")).toBe("unconfirmed");
      expect(result.getAttribute("data-unconfirmed-reason")).toBe("server_switching");
    });
    expect(evaluateMock).toHaveBeenCalledTimes(1);

    shouldFailSnapshot = true;
    act(() => {
      useConnectionStore.getState().setHostMode("normal", "server-b");
      setSnapshotHost(queryClient, null);
      queryClient.removeQueries({ queryKey: snapshotKey });
    });
    await waitFor(() => {
      expect(result.getAttribute("data-scope-status")).toBe("unconfirmed");
      expect(result.getAttribute("data-unconfirmed-reason")).toBe("unavailable");
    });
    expect(evaluateMock).toHaveBeenCalledTimes(1);

    shouldFailSnapshot = false;
    fireEvent.click(screen.getByRole("button", { name: "Recheck" }));
    await waitFor(() => expect(result.getAttribute("data-scope-status")).toBe("confirmed"));
    expect(evaluateMock).toHaveBeenCalledTimes(2);
  });

  it("re-evaluates policy scope when settings allowlist or defaultModels change", async () => {
    let callCount = 0;
    const { client, evaluateMock } = await setupWithPolicy(async () => {
      callCount += 1;
      if (callCount === 1) {
        return {
          allowed: false,
          code: "model_not_allowed",
          reason: "Model not allowlisted",
          effectiveAutonomy: null,
          requestedAutonomy: "auto",
          requestedAutonomySource: "global_default",
          autonomyRestrictions: [],
        };
      }
      if (callCount === 2) {
        return {
          allowed: true,
          code: null,
          reason: null,
          effectiveAutonomy: "auto",
          requestedAutonomy: "auto",
          requestedAutonomySource: "global_default",
          autonomyRestrictions: [],
        };
      }
      return {
        allowed: true,
        code: null,
        reason: null,
        effectiveAutonomy: "supervised",
        requestedAutonomy: "auto",
        requestedAutonomySource: "global_default",
        autonomyRestrictions: [{ reason: "owner_cap", cap: "supervised" }],
      };
    });

    const { queryClient } = renderWithClient(<AutonomySettings />, client);
    const result = await screen.findByTestId("permission-scope-result");
    await waitFor(() => expect(result.getAttribute("data-scope-status")).toBe("denied"));
    expect(evaluateMock).toHaveBeenCalledTimes(1);

    act(() => {
      queryClient.setQueryData<Snapshot>(snapshotKey, (current) => {
        if (!current) return current;
        const nextSettings = Settings.parse({
          ...current.settings,
          providers: {
            ...current.settings.providers,
            allowlist: [{ provider: "claude", model: "claude-sonnet-4", account: "default" }],
            defaultModels: { claude: "claude-sonnet-4" },
          },
        });
        return { ...current, settings: nextSettings };
      });
    });
    await waitFor(() => expect(result.getAttribute("data-scope-status")).toBe("confirmed"));
    expect(screen.getByTestId("permission-scope-effective").textContent).toBe("Auto");
    expect(evaluateMock).toHaveBeenCalledTimes(2);

    act(() => {
      queryClient.setQueryData<Snapshot>(snapshotKey, (current) => {
        if (!current) return current;
        const nextSettings = Settings.parse({
          ...current.settings,
          providers: {
            ...current.settings.providers,
            allowlist: [{ provider: "claude", model: "claude-sonnet-4", account: "default" }],
            defaultModels: { claude: "claude-opus-4" },
          },
        });
        return { ...current, settings: nextSettings };
      });
    });
    await waitFor(() =>
      expect(screen.getByTestId("permission-scope-effective").textContent).toBe("Supervised"),
    );
    expect(evaluateMock).toHaveBeenCalledTimes(3);
  });
});
