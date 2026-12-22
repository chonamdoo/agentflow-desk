import type { PackInstallPreview, ScenarioPackV1 } from "@codeden/contracts/bots";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { type ReactNode, useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  BUILTIN_BOT_PACK_IDS,
  resolveBuiltinPackId,
  resolveLocalizedPackCopy,
} from "@/components/bots/bot-pack-copy";
import { BotPackGallery } from "@/components/bots/bot-pack-gallery";
import { type BotRosterItem, BotWorkspace } from "@/components/bots/bot-workspace";
import {
  type BotApiSummaryRow,
  type BotDetailPayload,
  mapApiBotToRosterItem,
  mergeBotDetailIntoRosterItem,
} from "@/components/bots/bots-api";
import { BotPackInstallerModal } from "@/components/bots/p45-pages/BotPackInstallerModal";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { translate } from "@/lib/i18n";
import { BotsPage } from "@/routes/bots";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

function ClientWrapper({ children }: { children: ReactNode }) {
  const [client] = useState(() => createMockClient());
  const [queryClient] = useState(
    () =>
      new QueryClient({
        defaultOptions: {
          queries: { retry: false },
          mutations: { retry: false },
        },
      }),
  );
  return (
    <ClientProvider client={client}>
      <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
    </ClientProvider>
  );
}

const clientWrapper = ClientWrapper;

const HEX_A = "a".repeat(64);
const HEX_B = "b".repeat(64);
const HEX_C = "c".repeat(64);

const ORIGINAL_BUILTIN_EN_TITLES: Record<(typeof BUILTIN_BOT_PACK_IDS)[number], string> = {
  research_watch: "Research & Watch Bot",
  content_studio: "Content Studio Bot",
  inbox_triage: "Inbox & Calendar Read-and-Draft Bot",
  ops_incident: "Ops & Incident Triage Bot",
  data_analyst: "Data Analyst Bot",
  coding_coordinator: "Coding Coordinator Bot",
  codebase_gardener: "Codebase Gardener",
  tinkerbot: "TinkerBot (Draft Tool Spec Builder)",
  eggbot: "Dr. Eggbot (0-LLM Routine Doctor)",
};

function makePack(
  packId: string,
  title: string,
  summary: string,
  category: ScenarioPackV1["category"] = "coding",
): ScenarioPackV1 {
  return {
    schema: "afdesk.scenario-pack",
    version: 1,
    packId,
    packVersion: 1,
    title,
    summary,
    category,
    domain: "custom",
    executionProfile: packId === "coding_coordinator" ? "af_delegate_only" : "standard",
    instructionsMd: `Instructions for ${title}`,
    setupNoteMd: `Setup for ${title}`,
    sampleOutputMd: `# ${title}`,
    skills: [],
    routines: [],
    connectorSlots: [],
    requestedCapabilities: [],
    deliverables: [],
    pinnedLanEndpoints: [],
    autonomyLevel: 0,
    providerBinding: null,
    enabledCapabilities: [],
    execTier: 1,
  };
}

function makeAllBuiltinPacks(): ScenarioPackV1[] {
  return BUILTIN_BOT_PACK_IDS.map((id) =>
    makePack(id, ORIGINAL_BUILTIN_EN_TITLES[id], `Original English summary for ${id}`),
  );
}

function makeBot(overrides?: Partial<BotRosterItem>): BotRosterItem {
  return {
    botId: "bot-cc-1",
    name: "Coding Coordinator Bot",
    role: "coding",
    originTemplateId: "coding_coordinator",
    isPrimary: false,
    status: "idle",
    autonomyLevel: 0,
    soulSha256: HEX_A,
    modelLabel: "default",
    harnessLabel: "tier-2",
    currentRunId: null,
    ephemeralSessions: [],
    computerState: "idle",
    memoryNotes: [],
    guards: [],
    capabilities: [],
    routines: [],
    deliverables: [],
    vaultCredentialRefs: [],
    usageSummary: { tokens24h: 0, costUsd24h: 0 },
    ...overrides,
  };
}

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  act(() => {
    useLocaleStore.getState().setLanguage("en");
  });
});

describe("D1 Bot Pack i18n, Workspace Descriptions, InstallerModal & Starter Chips", () => {
  it("switches all 9 built-in packs and gallery chrome across ko -> en -> ko without mutating pack objects", () => {
    const packs = makeAllBuiltinPacks().map((p) => Object.freeze({ ...p }));
    const onPreviewPack = vi.fn();

    act(() => {
      useLocaleStore.getState().setLanguage("ko");
    });

    render(<BotPackGallery packs={packs} onPreviewPack={onPreviewPack} />);

    const gallery = screen.getByTestId("bot-pack-gallery");
    expect(gallery.textContent).toContain("추천 봇 팩 (9)");
    expect(gallery.textContent).toContain("안전 모드 추가");
    expect(screen.getByTestId("open-templates-gallery-btn").textContent).toBe("36개 템플릿 갤러리");

    for (const id of BUILTIN_BOT_PACK_IDS) {
      const card = screen.getByTestId(`scenario-pack-card-${id}`);
      expect(card.textContent).toContain(translate("ko", `bots.pack.${id}.title`));
      expect(card.textContent).toContain(translate("ko", `bots.pack.${id}.summary`));
    }

    act(() => {
      useLocaleStore.getState().setLanguage("en");
    });

    expect(gallery.textContent).toContain("Recommended bot packs (9)");
    expect(gallery.textContent).toContain("Safe mode install");
    expect(screen.getByTestId("open-templates-gallery-btn").textContent).toBe(
      "36 template gallery",
    );
    for (const id of BUILTIN_BOT_PACK_IDS) {
      const card = screen.getByTestId(`scenario-pack-card-${id}`);
      expect(card.textContent).toContain(ORIGINAL_BUILTIN_EN_TITLES[id]);
      expect(card.textContent).toContain(translate("en", `bots.pack.${id}.summary`));
    }

    act(() => {
      useLocaleStore.getState().setLanguage("ko");
    });

    expect(screen.getByTestId("scenario-pack-card-coding_coordinator").textContent).toContain(
      "코딩",
    );

    fireEvent.click(screen.getByTestId("install-pack-btn-coding_coordinator"));
    expect(onPreviewPack).toHaveBeenCalledTimes(1);
    expect(onPreviewPack.mock.calls[0]?.[0]).toBe(
      packs.find((p) => p.packId === "coding_coordinator"),
    );
    expect(packs.find((p) => p.packId === "coding_coordinator")?.title).toBe(
      "Coding Coordinator Bot",
    );
  });

  it("preserves verbatim title and summary for custom/imported packs in both ko and en", () => {
    const customPack = makePack(
      "custom_finance_watch",
      "Quarterly Margin Bot",
      "Tracks internal quarterly margin spreadsheets for finance ops.",
    );

    expect(resolveBuiltinPackId(customPack)).toBeNull();
    expect(resolveLocalizedPackCopy(customPack, "ko")).toEqual({
      packId: null,
      title: "Quarterly Margin Bot",
      summary: "Tracks internal quarterly margin spreadsheets for finance ops.",
      starters: [],
    });

    act(() => {
      useLocaleStore.getState().setLanguage("ko");
    });

    render(<BotPackGallery packs={[customPack]} onPreviewPack={() => {}} />);

    const card = screen.getByTestId("scenario-pack-card-custom_finance_watch");
    expect(card.textContent).toContain("Quarterly Margin Bot");
    expect(card.textContent).toContain(
      "Tracks internal quarterly margin spreadsheets for finance ops.",
    );

    act(() => {
      useLocaleStore.getState().setLanguage("en");
    });

    expect(card.textContent).toContain("Quarterly Margin Bot");
    expect(card.textContent).toContain(
      "Tracks internal quarterly margin spreadsheets for finance ops.",
    );
  });

  it("toggles Coding Coordinator Bot descriptions in BotWorkspace across ko -> en -> ko without crashing on Constructor or hijacking colliding custom bots", () => {
    const botWithOrigin = makeBot();
    const customConstructorBot = makeBot({
      botId: "bot-constructor",
      name: "Constructor",
      role: "constructor",
      originTemplateId: null,
    });
    const customCollidingBot = makeBot({
      botId: "bot-custom-collide",
      name: "Coding Coordinator Bot",
      role: "data_analysis",
      originTemplateId: null,
    });

    act(() => {
      useLocaleStore.getState().setLanguage("ko");
    });

    const { rerender } = render(
      <BotWorkspace
        bots={[botWithOrigin]}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        focusBotTrigger={1}
        onDispatchTicket={() => {}}
      />,
      { wrapper: clientWrapper },
    );

    expect(screen.getByTestId("bot-thread-localized-title").textContent).toBe("코딩");
    expect(screen.getByTestId("bot-thread-description").textContent).toBe(
      translate("ko", "bots.pack.coding_coordinator.summary"),
    );
    expect(screen.queryByTestId("inspector-bot-description")).toBeNull();
    fireEvent.click(screen.getByTestId("toggle-inspector-btn"));
    expect(screen.getByTestId("inspector-bot-description").textContent).toContain(
      translate("ko", "bots.pack.coding_coordinator.summary"),
    );

    act(() => {
      useLocaleStore.getState().setLanguage("en");
    });

    expect(screen.queryByTestId("bot-thread-localized-title")).toBeNull();
    expect(screen.getByTestId("bot-thread-description").textContent).toBe(
      translate("en", "bots.pack.coding_coordinator.summary"),
    );
    expect(screen.getByTestId("inspector-bot-description").textContent).toContain(
      translate("en", "bots.pack.coding_coordinator.summary"),
    );

    act(() => {
      useLocaleStore.getState().setLanguage("ko");
    });

    rerender(
      <BotWorkspace
        bots={[customConstructorBot]}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        botRuns={[]}
        focusBotTrigger={1}
        onDispatchTicket={() => {}}
      />,
    );

    expect(screen.queryByTestId("bot-thread-localized-title")).toBeNull();
    expect(screen.queryByTestId("bot-starter-chips")).toBeNull();

    rerender(
      <BotWorkspace
        bots={[customCollidingBot]}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        botRuns={[]}
        focusBotTrigger={1}
        onDispatchTicket={() => {}}
      />,
    );

    expect(screen.queryByTestId("bot-thread-localized-title")).toBeNull();
    expect(screen.queryByTestId("bot-starter-chips")).toBeNull();
    expect(screen.queryByTestId("bot-thread-description")).toBeNull();
  });

  it("fills composer textarea when clicking a starter prompt chip without calling onRunBot, and hides chips when runs exist", () => {
    const onRunBot = vi.fn();

    act(() => {
      useLocaleStore.getState().setLanguage("ko");
    });

    const { rerender } = render(
      <BotWorkspace
        bots={[makeBot()]}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        botRuns={[]}
        focusBotTrigger={1}
        onDispatchTicket={() => {}}
        onRunBot={onRunBot}
      />,
      { wrapper: clientWrapper },
    );

    const chipsBox = screen.getByTestId("bot-starter-chips");
    expect(chipsBox).toBeTruthy();

    const firstChip = screen.getByTestId("bot-starter-chip-0");
    expect(firstChip.textContent).toBe(translate("ko", "bots.pack.coding_coordinator.starter1"));
    fireEvent.click(firstChip);

    const textarea = screen.getByTestId("bot-run-prompt-input") as HTMLTextAreaElement;
    expect(textarea.value).toBe(translate("ko", "bots.pack.coding_coordinator.starter1"));
    expect(onRunBot).not.toHaveBeenCalled();

    act(() => {
      useLocaleStore.getState().setLanguage("en");
    });

    const secondChip = screen.getByTestId("bot-starter-chip-1");
    expect(secondChip.textContent).toBe(translate("en", "bots.pack.coding_coordinator.starter2"));
    fireEvent.click(secondChip);
    expect(textarea.value).toBe(translate("ko", "bots.pack.coding_coordinator.starter1"));
    fireEvent.click(screen.getByTestId("starter-overwrite-keep"));
    fireEvent.click(secondChip);
    fireEvent.click(screen.getByTestId("starter-overwrite-replace"));
    expect(textarea.value).toBe(translate("en", "bots.pack.coding_coordinator.starter2"));
    expect(onRunBot).not.toHaveBeenCalled();

    rerender(
      <BotWorkspace
        bots={[makeBot()]}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        botRuns={[
          {
            runId: "run-1",
            botId: "bot-cc-1",
            state: "done",
            prompt: "Previous prompt",
            summary: "Done",
            createdAt: 1000,
            updatedAt: 2000,
          },
        ]}
        focusBotTrigger={1}
        onDispatchTicket={() => {}}
        onRunBot={onRunBot}
      />,
    );

    expect(screen.queryByTestId("bot-starter-chips")).toBeNull();
  });

  it("displays localized title and summary in BotPackInstallerModal across ko -> en -> ko both standalone and via BotsPage", async () => {
    const preview: PackInstallPreview = {
      intentId: "intent-i18n-1",
      packName: "Coding Coordinator Bot",
      sourceFormat: "native_recipe_v2",
      bundleSha256: HEX_A,
      previewSha256: HEX_B,
      targetAutonomyLevel: 0,
      routinesPaused: true,
      scriptsInert: true,
      enabledCapabilities: [],
      skillsCount: 0,
      blockers: [],
      lossReport: {
        droppedFields: [],
        droppedMultiAgentTopology: false,
        warnings: [],
      },
    };

    act(() => {
      useLocaleStore.getState().setLanguage("ko");
    });

    const standalone = render(
      <BotPackInstallerModal
        preview={preview}
        isBuiltinCatalog
        onConfirmInstall={() => {}}
        onCancel={() => {}}
      />,
    );

    expect(screen.getByTestId("bot-pack-installer-modal").textContent).toContain("코딩 추가");
    expect(screen.getByTestId("pack-installer-summary").textContent).toContain(
      translate("ko", "bots.pack.coding_coordinator.summary"),
    );

    act(() => {
      useLocaleStore.getState().setLanguage("en");
    });

    expect(screen.getByTestId("bot-pack-installer-modal").textContent).toContain(
      "Install Coding Coordinator Bot",
    );
    expect(screen.getByTestId("pack-installer-summary").textContent).toContain(
      translate("en", "bots.pack.coding_coordinator.summary"),
    );

    standalone.unmount();

    act(() => {
      useLocaleStore.getState().setLanguage("ko");
    });
    const externalNative = render(
      <BotPackInstallerModal preview={preview} onConfirmInstall={() => {}} onCancel={() => {}} />,
    );
    expect(screen.getByTestId("bot-pack-installer-modal").textContent).toContain(
      "Coding Coordinator Bot",
    );
    expect(screen.queryByTestId("pack-installer-summary")).toBeNull();
    externalNative.unmount();

    const pack = makePack(
      "coding_coordinator",
      "Coding Coordinator Bot",
      "Coordinates coding briefs.",
    );
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const path = new URL(String(input), "http://127.0.0.1:4317").pathname;
      if (path === "/api/bots/status") {
        return jsonResponse({
          estop: false,
          estopEpoch: 1,
          runDriverRunning: true,
          classBEnabled: true,
        });
      }
      if (path === "/api/bots/packs") {
        return jsonResponse({ packs: [pack] });
      }
      if (path === "/api/bots/packs/preview") {
        return jsonResponse({
          intentId: "intent-live-cc",
          ownerId: "local-human",
          format: "native_recipe_v2",
          importerVersion: 1,
          bundleSha256: HEX_A,
          previewSha256: HEX_B,
          packSha256: HEX_C,
          pack,
          hasBlockers: false,
          findings: [],
          lossReport: {
            droppedKeys: [],
            droppedMultiAgentTopology: false,
            droppedRooms: [],
            droppedChiefOfStaff: false,
            droppedRequiredApps: [],
            splitAgentPreviews: [],
          },
          expiresAt: Date.now() + 600_000,
          forced: {
            autonomyLevel: 0,
            providerBinding: null,
            enabledCapabilities: [],
            routinesPaused: true,
            scriptsInert: true,
          },
        });
      }
      return jsonResponse({});
    });

    act(() => {
      useLocaleStore.getState().setLanguage("ko");
    });

    renderWithClient(<BotsPage />);
    fireEvent.click(await screen.findByTestId("install-pack-btn-coding_coordinator"));

    const modal = await screen.findByTestId("bot-pack-installer-modal");
    await waitFor(() => {
      expect(within(modal).getByTestId("pack-installer-summary").textContent).toContain(
        translate("ko", "bots.pack.coding_coordinator.summary"),
      );
    });

    act(() => {
      useLocaleStore.getState().setLanguage("en");
    });
    expect(within(modal).getByTestId("pack-installer-summary").textContent).toContain(
      translate("en", "bots.pack.coding_coordinator.summary"),
    );
  });

  it("propagates originTemplateId through mapApiBotToRosterItem and mergeBotDetailIntoRosterItem", () => {
    const row: BotApiSummaryRow = {
      botId: "bot-mapped-1",
      slug: "coding-coordinator",
      displayName: "Coding Coordinator Bot",
      kind: "specialist",
      role: "coding",
      autonomyLevel: 0,
      execTier: 2,
      policyEpoch: 1,
      state: "active",
      originTemplateId: "coding_coordinator",
    };

    const rosterItem = mapApiBotToRosterItem(row);
    expect(rosterItem.originTemplateId).toBe("coding_coordinator");

    const detail: BotDetailPayload = {
      bot: {
        ...row,
        originTemplateId: null,
      },
    };
    const mergedPreserved = mergeBotDetailIntoRosterItem(rosterItem, detail);
    expect(mergedPreserved.originTemplateId).toBe("coding_coordinator");

    const mergedUpdated = mergeBotDetailIntoRosterItem(
      { ...rosterItem, originTemplateId: null },
      { bot: { ...row, originTemplateId: "data_analyst" } },
    );
    expect(mergedUpdated.originTemplateId).toBe("data_analyst");
  });

  it("enforces ADR-0003 and exact safety boundaries across all 9 Korean pack descriptions", () => {
    const forbiddenExternalRe = /\b(?:orca|rakazo|hermes|openclaw|nanoclaw|goose|paseo)\b/i;

    for (const id of BUILTIN_BOT_PACK_IDS) {
      const koCopy = resolveLocalizedPackCopy({ packId: id }, "ko");
      const allKo = [koCopy.title, koCopy.summary, ...koCopy.starters].join(" ");
      expect(allKo).not.toContain("당신");
      expect(allKo).not.toMatch(forbiddenExternalRe);
      expect(koCopy.starters).toHaveLength(2);
    }

    const ccKo = resolveLocalizedPackCopy({ packId: "coding_coordinator" }, "ko").summary;
    expect(ccKo).toContain("읽기 전용");
    expect(ccKo).toContain("맡깁니다");
    expect(ccKo).not.toContain("run.done");

    const inboxKo = resolveLocalizedPackCopy({ packId: "inbox_triage" }, "ko").summary;
    expect(inboxKo).toContain("보낼 수 없");

    const tinkerKo = resolveLocalizedPackCopy({ packId: "tinkerbot" }, "ko").summary;
    expect(tinkerKo).toContain("비활성");

    const eggKo = resolveLocalizedPackCopy({ packId: "eggbot" }, "ko").summary;
    expect(eggKo).toContain("0회");

    const gardenerKo = resolveLocalizedPackCopy({ originTemplateId: "codebase-gardener" }, "ko");
    expect(gardenerKo.packId).toBe("codebase_gardener");
    expect(gardenerKo.title).toBe("코드 정원사");
    expect(gardenerKo.summary).toContain("읽기 전용");
    expect(gardenerKo.summary).toContain("3건");
    expect(gardenerKo.summary).toContain("HTML");
    expect(gardenerKo.summary).not.toContain("run.done");

    const gardenerEn = resolveLocalizedPackCopy({ originTemplateId: "codebase-gardener" }, "en");
    expect(gardenerEn.title).toBe("Codebase Gardener");
    expect(gardenerEn.summary).toContain("read-only");
    expect(gardenerEn.summary).toContain("3");
    expect(gardenerEn.summary).toContain("HTML");
  });

  it("matches legacy built-in bots missing originTemplateId via canonical role+alias and fills starter prompt only on chip click without auto-submit", () => {
    const legacyCodingBot = makeBot({
      botId: "bot-legacy-cc",
      name: "Coding Coordinator Bot",
      role: "coding",
      originTemplateId: null,
    });
    const legacyContentBot = makeBot({
      botId: "bot-legacy-cs",
      name: "Content Studio Bot",
      role: "content",
      originTemplateId: null,
    });
    const collidingCustomBot = makeBot({
      botId: "bot-collide-role",
      name: "Coding Coordinator Bot",
      role: "data_analysis",
      originTemplateId: null,
    });

    expect(resolveBuiltinPackId(legacyCodingBot)).toBe("coding_coordinator");
    expect(resolveBuiltinPackId(legacyContentBot)).toBe("content_studio");
    expect(resolveBuiltinPackId(collidingCustomBot)).toBeNull();

    const onRunBot = vi.fn();
    act(() => {
      useLocaleStore.getState().setLanguage("ko");
    });

    const { rerender } = render(
      <BotWorkspace
        bots={[legacyCodingBot, legacyContentBot]}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        botRuns={[]}
        focusBotTrigger={1}
        onDispatchTicket={() => {}}
        onRunBot={onRunBot}
      />,
      { wrapper: clientWrapper },
    );

    const textarea = screen.getByTestId("bot-run-prompt-input") as HTMLTextAreaElement;
    expect(screen.getByTestId("bot-starter-chips")).toBeTruthy();
    expect(textarea.value).toBe("");
    expect(onRunBot).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("bot-starter-chip-0"));
    expect(textarea.value).toBe(translate("ko", "bots.pack.coding_coordinator.starter1"));
    expect(onRunBot).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("bot-run-clear-btn"));
    expect(textarea.value).toBe("");

    fireEvent.change(textarea, { target: { value: "User custom brief" } });
    expect(textarea.value).toBe("User custom brief");

    rerender(
      <BotWorkspace
        bots={[legacyContentBot]}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        botRuns={[]}
        focusBotTrigger={1}
        onDispatchTicket={() => {}}
        onRunBot={onRunBot}
      />,
    );
    fireEvent.click(screen.getByTestId("bot-starter-chip-0"));
    expect((screen.getByTestId("bot-run-prompt-input") as HTMLTextAreaElement).value).toBe(
      translate("ko", "bots.pack.content_studio.starter1"),
    );
    expect(onRunBot).not.toHaveBeenCalled();

    rerender(
      <BotWorkspace
        bots={[legacyContentBot]}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        botRuns={[
          {
            runId: "run-done-1",
            botId: "bot-legacy-cs",
            state: "done",
            prompt: "Previous prompt",
            summary: "Done",
            createdAt: 1000,
            updatedAt: 2000,
          },
        ]}
        focusBotTrigger={1}
        onDispatchTicket={() => {}}
        onRunBot={onRunBot}
      />,
    );
    expect(screen.queryByTestId("bot-starter-chips")).toBeNull();
  });
});
