import { type AutonomyLevel, type Session, Settings, type Snapshot } from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { AutonomyPicker } from "@/components/composer/pickers";
import { AutonomySettings } from "@/components/settings/autonomy-settings";
import { createMockClient } from "@/lib/api/mock";
import { levelsWithin, withinCap } from "@/lib/autonomy-cap";
import { renderWithClient } from "./utils";

async function setup(ownerCap: AutonomyLevel, levels: AutonomyLevel[] = []) {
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
  }));
  let current: Snapshot = {
    ...snapshot,
    sessions,
    settings: { ...snapshot.settings, autonomy: { default: "auto", ownerCap } },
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
    expect(withinCap("full", "supervised")).toBe("supervised");
    expect(withinCap("read_only", "supervised")).toBe("read_only");
    expect(levelsWithin("auto")).toEqual(["read_only", "supervised", "auto"]);
  });

  it("saves the limit and never offers a default above it", async () => {
    const client = await setup("full");
    renderWithClient(<AutonomySettings />, client);
    await screen.findByTestId("owner-cap-warning");
    fireEvent.click(
      within(screen.getByTestId("owner-cap-cards")).getByRole("button", { name: /Supervised/ }),
    );
    await waitFor(() => expect(levelsIn("autonomy-cards")).toHaveLength(2));
    expect(client.updateSettings).toHaveBeenCalledWith({ autonomy: { ownerCap: "supervised" } });
    expect(levelsIn("autonomy-cards")).toEqual([
      ["read_only", "false"],
      ["supervised", "true"],
    ]);
    expect(screen.queryByTestId("owner-cap-warning")).toBeNull();
  });

  it("shows a session no higher than the limit and offers nothing above it", async () => {
    const client = await setup("supervised");
    renderWithClient(<AutonomyPicker value="full" onChange={() => {}} />, client);
    const trigger = await screen.findByRole("button", { name: "Permissions" });
    await waitFor(() => expect(trigger.textContent).toContain("Supervised"));
    fireEvent.keyDown(trigger, { key: "Enter" });
    expect(await screen.findAllByRole("menuitem")).toHaveLength(2);
    expect(screen.getByTestId("permissions-cap").textContent).toContain("Supervised");
  });
});

describe("what each level says", () => {
  it("uses one text in settings and in the composer", async () => {
    const client = await setup("full");
    renderWithClient(
      <>
        <AutonomySettings />
        <AutonomyPicker value="auto" onChange={() => {}} />
      </>,
      client,
    );
    const cards = within(await screen.findByTestId("owner-cap-cards")).getAllByRole("button");
    const said = cards.map((card) => card.textContent);
    fireEvent.keyDown(screen.getByRole("button", { name: "Permissions" }), { key: "Enter" });
    const items = await screen.findAllByRole("menuitem");
    expect(items.map((item) => item.textContent)).toEqual(said);
    expect(said[1]).toContain("cannot ask");
    expect(said[2]).toContain("depends on the provider");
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

  it("stays away when every session already matches", async () => {
    const client = await setup("auto", ["auto"]);
    renderWithClient(<AutonomySettings />, client);
    await waitFor(() => expect(levelsIn("autonomy-cards")).toHaveLength(3));
    expect(screen.queryByTestId("settings-open-sessions")).toBeNull();
  });
});
