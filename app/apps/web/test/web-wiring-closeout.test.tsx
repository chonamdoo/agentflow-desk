import { FactoryLimits, FactoryStatus, type Settings, type Snapshot } from "@codeden/contracts";
import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { installBotSkillRelease } from "@/components/agents/skill-sync-api";
import { BotPackGallery } from "@/components/bots/bot-pack-gallery";
import { BotPinnedSkillsSection } from "@/components/bots/bot-pinned-skills-section";
import { fetchBotRolePacks, fetchBotTemplates } from "@/components/bots/bot-templates-api";
import { DrainChip } from "@/components/factory/drain-chip";
import { KillSwitchButton } from "@/components/factory/kill-switch";
import { McpRemoteRegistryHostsSettings } from "@/components/settings/mcp-remote-registry-hosts-settings";
import { ApiRequestError } from "@/lib/api";
import { httpFactoryApi } from "@/lib/api/factory-api";
import { createFetcher } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const VALID_SHA = "a".repeat(64);

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  useConnectionStore.setState({ viewOnly: false });
  useLocaleStore.getState().setLanguage("en");
});

async function makeSettingsClient(
  initialHosts: string[] = [],
  opts: { remote?: boolean; updateError?: Error } = {},
) {
  const base = createMockClient();
  const snapshot = await base.getSnapshot();
  let current: Snapshot = {
    ...snapshot,
    settings: {
      ...snapshot.settings,
      mcp: { remoteRegistryHosts: initialHosts },
    },
  };
  const updateSettings = vi.fn(async (patch: { mcp?: Partial<Settings["mcp"]> }) => {
    if (opts.updateError) throw opts.updateError;
    const settings = {
      ...current.settings,
      mcp: { ...current.settings.mcp, ...patch.mcp },
    };
    current = { ...current, settings };
    return settings;
  });
  return {
    ...base,
    getSnapshot: async () => current,
    updateSettings,
    diagnostics: {
      ...base.diagnostics,
      getRealtimeAuthContext: vi.fn(async () => ({
        authenticated: true,
        signedIn: true,
        remote: Boolean(opts.remote),
        mode: opts.remote ? ("lan-token" as const) : ("loopback" as const),
      })),
    },
  };
}

describe("factory drain mapping into UI", () => {
  it("renders DrainChip and KillSwitchButton draining state from mapped server payload", async () => {
    const drain = {
      since: "2026-12-28T01:00:00.000Z",
      inFlight: 2,
      total: 4,
      deadline: "2026-12-28T02:00:00.000Z",
    };
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue(
        Response.json({
          projectId: "p-1",
          state: "draining",
          drain,
          loop: {
            projectId: "p-1",
            loop: {
              mode: "software_factory",
              spendToday: 0,
              pausedReason: null,
            },
            updatedAt: "2026-12-28T01:05:00.000Z",
          },
          items: [],
          worker: { attached: true },
        }),
      ),
    );
    const status = await httpFactoryApi(createFetcher("http://localhost")).status("p-1");
    expect(status.drain).toEqual(drain);
    const client = createMockClient();
    const parsed = FactoryStatus.parse({
      ...status,
      limits: FactoryLimits.parse({}),
    });
    renderWithClient(
      <div>
        <DrainChip f={parsed} />
        <KillSwitchButton scope={{ projectId: "p-1" }} on={false} drain={parsed.drain} />
      </div>,
      client,
    );
    expect(screen.getByTestId("factory-drain").textContent).toContain(
      "Draining: 2 items in flight",
    );
    expect(screen.getByTestId("factory-drain-resume")).toBeTruthy();
  });
});

describe("MCP remote registry hosts settings", () => {
  it("validates, adds, removes, and surfaces server refusals for remoteRegistryHosts", async () => {
    const client = await makeSettingsClient(["registry.example.com"]);
    renderWithClient(<McpRemoteRegistryHostsSettings />, client);
    await screen.findByTestId("mcp-remote-registry-host-registry.example.com");
    const input = screen.getByTestId("mcp-remote-registry-host-input");
    const addBtn = screen.getByTestId("mcp-remote-registry-host-add");
    await waitFor(() => expect(addBtn.hasAttribute("disabled")).toBe(false));

    fireEvent.change(input, { target: { value: "*.bad.example.com" } });
    fireEvent.click(addBtn);
    expect(screen.getByTestId("mcp-remote-registry-host-error").textContent).toBeTruthy();
    expect(client.updateSettings).not.toHaveBeenCalled();

    fireEvent.change(input, { target: { value: "catalog.example.org" } });
    fireEvent.click(addBtn);
    await waitFor(() =>
      expect(client.updateSettings).toHaveBeenCalledWith({
        mcp: { remoteRegistryHosts: ["registry.example.com", "catalog.example.org"] },
      }),
    );

    const row = await screen.findByTestId("mcp-remote-registry-host-registry.example.com");
    fireEvent.click(within(row).getByRole("button"));
    await waitFor(() =>
      expect(client.updateSettings).toHaveBeenLastCalledWith({
        mcp: { remoteRegistryHosts: ["catalog.example.org"] },
      }),
    );
  });

  it("locks editing for non-owner contexts and displays owner_required refusals", async () => {
    const remoteClient = await makeSettingsClient(["registry.example.com"], { remote: true });
    renderWithClient(<McpRemoteRegistryHostsSettings />, remoteClient);
    await screen.findByTestId("mcp-remote-registry-hosts-lock");
    expect(screen.getByTestId("mcp-remote-registry-host-input").hasAttribute("disabled")).toBe(
      true,
    );
    expect(screen.getByTestId("mcp-remote-registry-host-add").hasAttribute("disabled")).toBe(true);
    cleanup();

    const refusalClient = await makeSettingsClient([], {
      updateError: new ApiRequestError(403, "owner_required", "Owner required"),
    });
    renderWithClient(<McpRemoteRegistryHostsSettings />, refusalClient);
    const addBtn = await screen.findByTestId("mcp-remote-registry-host-add");
    await waitFor(() => expect(addBtn.hasAttribute("disabled")).toBe(false));
    fireEvent.change(screen.getByTestId("mcp-remote-registry-host-input"), {
      target: { value: "registry.example.com" },
    });
    fireEvent.click(addBtn);
    const alert = await screen.findByTestId("mcp-remote-registry-host-error");
    expect(alert.textContent).toContain("Only the owner");
  });
});

describe("bot gallery rolePacks wiring", () => {
  it("parses rolePacks from templates and role-packs endpoints and renders them", async () => {
    const payload = {
      categories: [{ id: "all", labelKo: "전체" }],
      templates: [],
      rolePacks: [
        {
          packId: "qa_engineer",
          packVersion: 1,
          title: "QA Engineer Bot",
          summary: "Verifies test reproduction read-only.",
          category: "coding",
          autonomyLevel: 0,
          skills: [{ skillId: "bug-reproduction", name: "Bug repro" }],
          routines: [{ routineId: "qa_hook" }],
        },
      ],
    };
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(Response.json(payload)));
    const templates = await fetchBotTemplates();
    expect(templates.rolePacks).toHaveLength(1);
    expect(templates.rolePacks?.[0]?.packId).toBe("qa_engineer");

    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(Response.json(payload)));
    const rolePacks = await fetchBotRolePacks("coding");
    expect(rolePacks[0]?.skills).toHaveLength(1);

    renderWithClient(
      <BotPackGallery packs={[]} initialTemplatesData={templates} onPreviewPack={vi.fn()} />,
      createMockClient(),
    );
    const section = screen.getByTestId("bot-role-packs-section");
    expect(section.textContent).toContain("QA Engineer Bot");
    expect(section.textContent).toContain("1 skills · 1 routines");
  });
});

describe("bot verified skill release install wiring", () => {
  it("posts exact release contract and refreshes pinned skills on success", async () => {
    const fetchMock = vi.fn().mockResolvedValue(
      Response.json(
        {
          ok: true,
          botId: "bot-1",
          skillId: "bug-reproduction",
          version: "1.0.0",
          treeSha256: VALID_SHA,
        },
        { status: 201 },
      ),
    );
    vi.stubGlobal("fetch", fetchMock);
    const onRefreshSkills = vi.fn(async () => {});
    const onMutationCompleted = vi.fn();

    renderWithClient(
      <BotPinnedSkillsSection
        botId="bot-1"
        skillsState={{ kind: "ready", botId: "bot-1", skills: [] }}
        estopActive={false}
        onRefreshSkills={onRefreshSkills}
        onMutationCompleted={onMutationCompleted}
      />,
      createMockClient(),
    );

    fireEvent.change(screen.getByTestId("bot-skill-release-id-input"), {
      target: { value: "bug-reproduction" },
    });
    fireEvent.change(screen.getByTestId("bot-skill-release-version-input"), {
      target: { value: "1.0.0" },
    });
    fireEvent.change(screen.getByTestId("bot-skill-release-sha-input"), {
      target: { value: "short" },
    });
    fireEvent.click(screen.getByTestId("bot-skill-release-install-btn"));
    expect(screen.getByTestId("bot-skills-feedback").getAttribute("role")).toBe("alert");
    expect(fetchMock).not.toHaveBeenCalled();

    fireEvent.change(screen.getByTestId("bot-skill-release-sha-input"), {
      target: { value: VALID_SHA.toUpperCase() },
    });
    fireEvent.click(screen.getByTestId("bot-skill-release-install-btn"));
    await waitFor(() => expect(onRefreshSkills).toHaveBeenCalledWith("bot-1"));
    expect(onMutationCompleted).toHaveBeenCalledWith("bot-1");
    expect(fetchMock).toHaveBeenCalledWith(
      expect.stringContaining("/api/bots/bot-1/skills/install-release"),
      expect.objectContaining({
        method: "POST",
        body: JSON.stringify({
          id: "bug-reproduction",
          version: "1.0.0",
          expectedTreeSha256: VALID_SHA,
        }),
      }),
    );
  });

  it("returns structured server refusal and disables inputs when viewOnly", async () => {
    vi.stubGlobal(
      "fetch",
      vi
        .fn()
        .mockResolvedValue(
          Response.json(
            { error: { code: "tree_sha256_mismatch", message: "Digest mismatch" } },
            { status: 409 },
          ),
        ),
    );
    const res = await installBotSkillRelease("bot-1", {
      id: "bug-reproduction",
      version: "1.0.0",
      expectedTreeSha256: VALID_SHA,
    });
    expect(res).toEqual({
      ok: false,
      status: 409,
      code: "tree_sha256_mismatch",
      message: "Digest mismatch",
    });

    useConnectionStore.setState({ viewOnly: true });
    renderWithClient(
      <BotPinnedSkillsSection
        botId="bot-1"
        skillsState={{ kind: "ready", botId: "bot-1", skills: [] }}
        estopActive={false}
        onRefreshSkills={vi.fn()}
      />,
      createMockClient(),
    );
    expect(screen.getByTestId("bot-skill-release-id-input").hasAttribute("disabled")).toBe(true);
    expect(screen.getByTestId("bot-skill-release-install-btn").hasAttribute("disabled")).toBe(true);
  });
});
