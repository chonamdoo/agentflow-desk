import {
  type AutonomyLevel,
  type ForkKind,
  type Project,
  ProviderCapabilities,
  type ProviderInfo,
  type Session,
  Settings,
  type Snapshot,
} from "@codeden/contracts";
import { QueryClient } from "@tanstack/react-query";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { PermissionsField } from "@/components/automations/permissions-field";
import { AutonomyPicker } from "@/components/composer/pickers";
import { ProjectGithub } from "@/components/github/project-github";
import { SessionsKeepingLevel } from "@/components/project/sessions-keeping-level";
import { AutonomySettings } from "@/components/settings/autonomy-settings";
import { DetailsPanel } from "@/components/workbench/details-panel";
import { createMockClient } from "@/lib/api/mock";
import { projects as fixtureProjects, providers as known } from "@/lib/api/mock/fixtures/world";
import { applyLevels } from "@/lib/apply-level";
import { planLevelChanges } from "@/lib/project-permissions";
import { snapshotKey } from "@/lib/queries";
import { NewSessionPage } from "@/routes/new-session";
import { renderWithClient } from "./utils";

async function setup(
  ownerCap: AutonomyLevel,
  levels: AutonomyLevel[] = [],
  unattendedCap: AutonomyLevel = "full",
  provider?: ProviderInfo,
  forks: (ForkKind | null)[] = [],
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
  return { ...base, getSnapshot: async () => current, updateSession, updateSettings };
}

const levelsIn = (id: string) =>
  Array.from(screen.getByTestId(id).querySelectorAll("[data-autonomy-level]")).map((node) => [
    node.getAttribute("data-autonomy-level"),
    node.getAttribute("aria-pressed"),
  ]);

describe("the owner's permission limit", () => {
  it("reads a missing or empty limit as Full, the server's default", () => {
    expect(Settings.parse({}).autonomy.ownerCap).toBe("full");
    expect(Settings.parse({ autonomy: { ownerCap: null } }).autonomy.ownerCap).toBe("full");
    expect(Settings.parse({}).autonomy.unattendedCap).toBe("full");
  });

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

  it("keeps the recommended mark and the risky actions line", async () => {
    renderWithClient(<AutonomySettings />, await setup("full"));
    const cards = await screen.findByTestId("autonomy-cards");
    expect(within(cards).getByRole("button", { name: /^Auto/ }).textContent).toContain(
      "recommended",
    );
    expect(within(cards).getAllByText("recommended")).toHaveLength(1);
    expect(screen.getByText("Risky actions")).toBeTruthy();
    expect(screen.getByText("Asks only in Supervised")).toBeTruthy();
    expect(screen.getByText(/do not ask, even for force pushes or deleting branches/)).toBeTruthy();
    expect(screen.queryByText("Always ask")).toBeNull();
  });

  it("shows a session's saved level and lets a level above the limit be picked", async () => {
    const onChange = vi.fn();
    const client = await setup("supervised");
    renderWithClient(<AutonomyPicker value="full" onChange={onChange} />, client);
    const trigger = await screen.findByRole("button", { name: "Permissions" });
    expect(trigger.textContent).toContain("Full");
    fireEvent.keyDown(trigger, { key: "Enter" });
    const items = await screen.findAllByRole("menuitem");
    await waitFor(() =>
      expect(items.map((item) => item.textContent?.includes("Lowered to Supervised"))).toEqual([
        false,
        false,
        true,
        true,
      ]),
    );
    expect(screen.getByTestId("permissions-cap").textContent).toContain("Supervised");
    fireEvent.click(items[2] as HTMLElement);
    expect(onChange).toHaveBeenCalledWith("auto");
  });

  it("names the lower of the two limits on an automation", async () => {
    const onChange = vi.fn();
    const client = await setup("auto", [], "supervised");
    renderWithClient(<PermissionsField value="full" onChange={onChange} />, client);
    const field = screen.getByTestId("permissions-field");
    await waitFor(() =>
      expect(within(field).getAllByText("Lowered to Supervised when it runs.")).toHaveLength(2),
    );
    expect(within(field).getByRole("button", { name: /^Full/ })).toHaveProperty(
      "ariaPressed",
      "true",
    );
    fireEvent.click(within(field).getByRole("button", { name: /^Auto/ }));
    expect(onChange).toHaveBeenCalledWith("auto");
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

  it("changes its open sessions together", async () => {
    const client = await setup("supervised", ["full", "read_only"], "full", provider);
    renderWithClient(<AutonomySettings />, client);
    const section = await screen.findByTestId("settings-open-sessions");
    fireEvent.click(within(section).getByRole("button", { name: "Change all" }));
    fireEvent.click(within(section).getByRole("button", { name: "Change all 2" }));
    await waitFor(() => expect(section.textContent).toContain("Changed to Supervised: 2"));
    expect(levelsIn("autonomy-cards")).toHaveLength(4);
  });

  it("shows a session's saved level and that it is lowered", async () => {
    const client = await setup("supervised", ["full"], "full", provider);
    const session = (await client.getSnapshot()).sessions[0] as Session;
    renderWithClient(<DetailsPanel session={session} />, client, { withRouter: true });
    await screen.findByText(note);
    expect(screen.getAllByText("Full").length).toBeGreaterThan(0);
  });

  it("names the saved default and that it is lowered before a session starts", async () => {
    const client = await setup("supervised", [], "full", provider);
    renderWithClient(<NewSessionPage projectId="p-storefront" />, client, { withRouter: true });
    await waitFor(() =>
      expect(document.querySelector('[data-preflight="permission"]')?.textContent).toBe(
        `Auto · ${note}`,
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

  it("leaves side chats and reviews read-only in one project's open sessions", async () => {
    const client = await setup(
      "full",
      ["supervised", "read_only", "read_only"],
      "full",
      undefined,
      readers,
    );
    const { projectId } = (await client.getSnapshot()).sessions[0] as Session;
    renderWithClient(
      <SessionsKeepingLevel projectId={projectId as string} level="full" />,
      client,
      {
        withRouter: true,
      },
    );
    const listed = await screen.findByTestId("sessions-keeping-level");
    expect(listed.textContent).toContain("1 open session is on another level");
    expect(listed.textContent).not.toContain("Task 1");
    expect(listed.textContent).not.toContain("Task 2");
    fireEvent.click(screen.getByTestId("apply-level"));
    fireEvent.click(await screen.findByRole("button", { name: /^Apply to 1/ }));
    await waitFor(() => expect(client.updateSession).toHaveBeenCalled());
    expect(client.updateSession.mock.calls).toEqual([["s-0", { autonomy: "full" }]]);
  });

  it("moves a plain conversation that was set to read-only by hand", async () => {
    const client = await setup("full", ["read_only"], "full");
    renderWithClient(<AutonomySettings />, client);
    const section = await screen.findByTestId("settings-open-sessions");
    expect(section.textContent).toContain("Task 0");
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

  it("stays away when every session already matches", async () => {
    const client = await setup("auto", ["auto"]);
    renderWithClient(<AutonomySettings />, client);
    await waitFor(() => expect(levelsIn("autonomy-cards")).toHaveLength(4));
    expect(screen.queryByTestId("settings-open-sessions")).toBeNull();
  });
});
