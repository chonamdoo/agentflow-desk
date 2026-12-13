import {
  BotPinnedSkillsListResponseSchema,
  ImportBotSkillZipPayloadSchema,
  SkillsSyncProposalsResponseSchema,
  SkillsSyncRunResponseSchema,
  SkillsSyncStatusSchema,
} from "@codeden/contracts";
import { EditorView } from "@codemirror/view";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { type ReactNode, StrictMode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SkillsView } from "@/components/agents/memory-editor";
import {
  fetchBotPinnedSkills,
  fetchSkillsSyncProposals,
  runSkillsSyncNow,
} from "@/components/agents/skill-sync-api";
import { SkillSyncPanel } from "@/components/agents/skill-sync-panel";
import { BotPinnedSkillsSection } from "@/components/bots/bot-pinned-skills-section";
import { type BotRosterItem, BotWorkspace } from "@/components/bots/bot-workspace";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

function makeBot(overrides?: Partial<BotRosterItem>): BotRosterItem {
  return {
    botId: "bot-c32-1",
    name: "C32 Skill Bot",
    role: "스킬 검증 봇",
    isPrimary: true,
    status: "idle",
    autonomyLevel: 1,
    soulSha256: "a".repeat(64),
    modelLabel: "default",
    harnessLabel: "claude",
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

function makeQueryWrapper(client = createMockClient()) {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  return ({ children }: { readonly children: ReactNode }) => (
    <QueryClientProvider client={queryClient}>
      <ClientProvider client={client}>{children}</ClientProvider>
    </QueryClientProvider>
  );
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
});

describe("C32 progressive discovery across 3 providers", () => {
  it("lists Claude, Codex, and AGY skill metadata with zero body reads until clicked and resets on project switch", async () => {
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      if (url.includes("/api/skills/sync/status")) {
        return jsonResponse({ code: "feature_disabled", message: "disabled" }, 404);
      }
      if (url.includes("/api/skills/sync/proposals")) {
        return jsonResponse({ code: "feature_disabled", message: "disabled" }, 404);
      }
      return jsonResponse({});
    });

    const client = createMockClient();
    const listSpy = vi
      .spyOn(client.agentConfig, "list")
      .mockImplementation(async ({ projectId }) => {
        if (projectId === "p-empty") {
          return { files: [], autoMemoryDir: null };
        }
        return {
          files: [
            {
              root: "home",
              path: ".claude/skills/triage/SKILL.md",
              provider: "claude",
              kind: "skill",
              scope: "user",
              name: "triage",
              description: "Claude triage skill",
              absolutePath: "/tmp/.claude/skills/triage/SKILL.md",
              exists: true,
              sizeBytes: 120,
              modifiedAt: null,
            },
            {
              root: "home",
              path: ".codex/skills/review/SKILL.md",
              provider: "codex",
              kind: "skill",
              scope: "user",
              name: "review",
              description: "Codex review skill",
              absolutePath: "/tmp/.codex/skills/review/SKILL.md",
              exists: true,
              sizeBytes: 140,
              modifiedAt: null,
            },
            {
              root: "home",
              path: ".gemini/antigravity-cli/skills/plan/SKILL.md",
              provider: "agy",
              kind: "skill",
              scope: "user",
              name: "plan",
              description: "AGY planning skill",
              absolutePath: "/tmp/.gemini/antigravity-cli/skills/plan/SKILL.md",
              exists: true,
              sizeBytes: 110,
              modifiedAt: null,
            },
          ],
          autoMemoryDir: null,
        };
      });
    const readSpy = vi.spyOn(client.agentConfig, "read").mockResolvedValue({
      root: "home",
      path: ".gemini/antigravity-cli/skills/plan/SKILL.md",
      absolutePath: "/tmp/.gemini/antigravity-cli/skills/plan/SKILL.md",
      content: "# Plan\nSteps here",
      exists: true,
      sha256: "0".repeat(64),
    });

    const Wrapper = makeQueryWrapper(client);
    const view = render(
      <Wrapper>
        <SkillsView projectId="p-storefront" />
      </Wrapper>,
    );

    expect(await screen.findByText("triage")).toBeTruthy();
    expect(screen.getByText("review")).toBeTruthy();
    expect(screen.getByText("plan")).toBeTruthy();
    expect(screen.getByText("목록에서 스킬을 선택하면 본문을 불러옵니다.")).toBeTruthy();
    expect(readSpy).toHaveBeenCalledTimes(0);

    fireEvent.click(screen.getByRole("button", { name: /plan/ }));
    await waitFor(() => {
      expect(readSpy).toHaveBeenCalledTimes(1);
    });
    expect(readSpy.mock.calls[0]?.[0]?.path).toBe(".gemini/antigravity-cli/skills/plan/SKILL.md");

    view.rerender(
      <Wrapper>
        <SkillsView projectId="p-empty" />
      </Wrapper>,
    );
    await waitFor(() => {
      expect(listSpy).toHaveBeenCalledWith({ projectId: "p-empty" });
    });
    expect(await screen.findByTestId("config-files-empty")).toBeTruthy();
    expect(screen.queryByText("목록에서 스킬을 선택하면 본문을 불러옵니다.")).toBeNull();

    view.rerender(
      <Wrapper>
        <SkillsView projectId="p-storefront" />
      </Wrapper>,
    );
    expect(await screen.findByText("plan")).toBeTruthy();
    expect(screen.getByText("목록에서 스킬을 선택하면 본문을 불러옵니다.")).toBeTruthy();
    expect(readSpy).toHaveBeenCalledTimes(1);
  });
});

describe("C32 counterexample 1: error state strictly separated from empty 0-count", () => {
  it("renders HTTP 500 on /api/skills/sync/proposals as explicit error alert and never as 0 proposals", async () => {
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      if (url.includes("/api/skills/sync/status")) {
        return jsonResponse({
          enabled: true,
          server: "https://skills.internal",
          channel: "stable",
          lastAcceptedRevision: 12,
          lastSigner: "key-1",
          lastSyncAt: "2026-12-13T03:00:00Z",
          state: "ok",
          reason: null,
          lastError: null,
          ttlMs: 60000,
          trustedKeys: ["key-1"],
          applied: [],
          removed: [],
          rejected: [],
        });
      }
      if (url.includes("/api/skills/sync/proposals")) {
        return jsonResponse(
          { error: { code: "pins_unreadable", message: "sqlite database is locked" } },
          500,
        );
      }
      return jsonResponse({}, 404);
    });

    const Wrapper = makeQueryWrapper();
    render(
      <Wrapper>
        <SkillSyncPanel />
      </Wrapper>,
    );

    const errBox = await screen.findByTestId("skills-sync-proposals-error");
    expect(errBox.textContent).toContain("HTTP 500");
    expect(errBox.textContent).toContain("pins_unreadable");
    expect(errBox.textContent).toContain("sqlite database is locked");
    expect(screen.queryByTestId("skills-sync-proposals-empty")).toBeNull();
    expect(screen.queryByTestId("skills-sync-proposals")).toBeNull();
  });

  it("renders corrupted proposals JSON as invalid_proposals_payload error rather than 0 proposals", async () => {
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      if (url.includes("/api/skills/sync/status")) {
        return jsonResponse({
          enabled: true,
          server: null,
          channel: "stable",
          lastAcceptedRevision: 3,
          lastSigner: null,
          lastSyncAt: null,
          state: "ok",
          reason: null,
          lastError: null,
          ttlMs: null,
          trustedKeys: [],
          applied: [],
          removed: [],
          rejected: [],
        });
      }
      if (url.includes("/api/skills/sync/proposals")) {
        return new Response("{corrupt-json", {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      return jsonResponse({}, 404);
    });

    const parsed = await fetchSkillsSyncProposals();
    expect(parsed.kind).toBe("error");
    if (parsed.kind === "error") {
      expect(parsed.code).toBe("invalid_proposals_payload");
    }

    const Wrapper = makeQueryWrapper();
    render(
      <Wrapper>
        <SkillSyncPanel />
      </Wrapper>,
    );

    const errBox = await screen.findByTestId("skills-sync-proposals-error");
    expect(errBox.textContent).toContain("invalid_proposals_payload");
    expect(screen.queryByTestId("skills-sync-proposals-empty")).toBeNull();
  });

  it("renders 0 proposals only when server returns valid empty array", async () => {
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      if (url.includes("/api/skills/sync/status")) {
        return jsonResponse({
          enabled: true,
          server: null,
          channel: "stable",
          lastAcceptedRevision: 5,
          lastSigner: null,
          lastSyncAt: null,
          state: "ok",
          reason: null,
          lastError: null,
          ttlMs: null,
          trustedKeys: [],
          applied: [],
          removed: [],
          rejected: [],
        });
      }
      if (url.includes("/api/skills/sync/proposals")) {
        return jsonResponse({
          channel: "stable",
          lastAcceptedRevision: 5,
          proposals: [],
        });
      }
      return jsonResponse({}, 404);
    });

    const Wrapper = makeQueryWrapper();
    render(
      <Wrapper>
        <SkillSyncPanel />
      </Wrapper>,
    );

    const emptyBox = await screen.findByTestId("skills-sync-proposals-empty");
    expect(emptyBox.textContent).toContain("0건");
    expect(screen.queryByTestId("skills-sync-proposals-error")).toBeNull();
  });

  it("rejects ran:false, report.fault, and rejected releases without invoking onSynced", async () => {
    const onSynced = vi.fn();
    let runMode: "not_ran" | "fault" | "rejected" | "ok" = "not_ran";
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      const okStatus = {
        enabled: true,
        server: null,
        channel: "stable",
        lastAcceptedRevision: 8,
        lastSigner: "key-1",
        lastSyncAt: "2026-12-13T03:00:00Z",
        state: "ok",
        reason: null,
        lastError: null,
        ttlMs: 60000,
        trustedKeys: ["key-1"],
        applied: [],
        removed: [],
        rejected: [],
      };
      if (url.includes("/api/skills/sync/status")) return jsonResponse(okStatus);
      if (url.includes("/api/skills/sync/proposals")) {
        return jsonResponse({ channel: "stable", lastAcceptedRevision: 8, proposals: [] });
      }
      if (url.includes("/api/skills/sync/run")) {
        if (runMode === "not_ran") {
          return jsonResponse({ ran: false, status: okStatus });
        }
        if (runMode === "fault") {
          return jsonResponse({
            ran: true,
            report: {
              revision: 8,
              applied: [],
              removed: [],
              rejected: [],
              fault: "signature verification failed",
            },
            status: okStatus,
          });
        }
        if (runMode === "rejected") {
          return jsonResponse({
            ran: true,
            report: {
              revision: 8,
              applied: [],
              removed: [],
              rejected: [{ release: "evil@1.0", reason: "untrusted_key" }],
              fault: null,
            },
            status: okStatus,
          });
        }
        return jsonResponse({
          ran: true,
          report: {
            revision: 9,
            applied: ["good@2.0"],
            removed: [],
            rejected: [],
            fault: null,
          },
          status: okStatus,
        });
      }
      return jsonResponse({}, 404);
    });

    const notRan = await runSkillsSyncNow();
    expect(notRan.kind).toBe("error");
    if (notRan.kind === "error") expect(notRan.code).toBe("sync_not_executed");

    const Wrapper = makeQueryWrapper();
    render(
      <Wrapper>
        <SkillSyncPanel onSynced={onSynced} />
      </Wrapper>,
    );
    const runBtn = await screen.findByTestId("skills-sync-run-btn");

    runMode = "fault";
    fireEvent.click(runBtn);
    const faultFb = await screen.findByTestId("skills-sync-feedback");
    expect(faultFb.textContent).toContain("signature verification failed");
    expect(onSynced).toHaveBeenCalledTimes(0);

    runMode = "rejected";
    fireEvent.click(runBtn);
    await waitFor(() => {
      expect(screen.getByTestId("skills-sync-feedback").textContent).toContain("untrusted_key");
    });
    expect(onSynced).toHaveBeenCalledTimes(0);

    runMode = "ok";
    fireEvent.click(runBtn);
    await waitFor(() => {
      expect(screen.getByTestId("skills-sync-feedback").textContent).toContain("동기화 완료");
    });
    expect(onSynced).toHaveBeenCalledTimes(1);
  });

  it("separates HTTP 500 on GET /api/bots/:id/skills from empty 0 pinned skills and drops stale skills after partial unpin", async () => {
    let mode: "error500" | "empty" | "partial" = "error500";
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      if (url.includes("/api/bots/bot-c32-1/skills")) {
        if (mode === "error500") {
          return jsonResponse(
            { error: { code: "skills_db_error", message: "database disk image is malformed" } },
            500,
          );
        }
        if (mode === "empty") {
          return jsonResponse({ botId: "bot-c32-1", skills: [] });
        }
        return jsonResponse({
          botId: "bot-c32-1",
          skills: [
            {
              botId: "bot-c32-1",
              skillId: "skill-two",
              name: "skill-two",
              description: "Still pinned on server",
              version: "2.0.0",
              origin: "owner",
              pinnedBy: "local-human",
              treeSha256: "b".repeat(64),
            },
          ],
        });
      }
      return jsonResponse({});
    });

    const directErr = await fetchBotPinnedSkills("bot-c32-1");
    expect(directErr.kind).toBe("error");
    if (directErr.kind === "error") {
      expect(directErr.status).toBe(500);
      expect(directErr.code).toBe("skills_db_error");
    }

    renderWithClient(
      <BotWorkspace
        bots={[
          makeBot({
            skills: [
              { skillId: "skill-one", name: "skill-one", description: "Stale local snapshot" },
              { skillId: "skill-two", name: "skill-two", description: "Second skill" },
            ],
          }),
        ]}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        focusBotTrigger={1}
        boardSnapshot={{
          kind: "snapshot",
          epoch: 1,
          seq: 1,
          asOf: 1_700_000_000_000,
          workingCount: 0,
          needsYouCount: 0,
          bots: [],
          rows: [],
          nextCursor: null,
        }}
        onDispatchTicket={() => {}}
      />,
      createMockClient(),
    );

    fireEvent.click(screen.getByTestId("toggle-inspector-btn"));

    const errorEl = await screen.findByTestId("bot-pinned-skills-error");
    expect(errorEl.textContent).toContain("HTTP 500");
    expect(errorEl.textContent).toContain("skills_db_error");
    expect(screen.queryByTestId("bot-pinned-skills-empty")).toBeNull();
    expect(screen.getByTestId("bot-pinned-skills-count").textContent).toBe("오류");

    const input = screen.getByTestId("bot-run-prompt-input");
    fireEvent.change(input, { target: { value: "/skills" } });
    fireEvent.submit(screen.getByTestId("bot-run-form"));
    const skillsPanel = await screen.findByTestId("bot-skills-panel");
    expect(within(skillsPanel).getByTestId("bot-skills-panel-error").textContent).toContain(
      "HTTP 500",
    );
    expect(within(skillsPanel).queryAllByTestId("bot-skills-panel-pinned-badge")).toHaveLength(0);
    expect(within(skillsPanel).queryByText("/skill:skill-one")).toBeNull();
    expect(
      within(skillsPanel).getAllByTestId("bot-skills-panel-suggested-badge").length,
    ).toBeGreaterThan(0);

    mode = "empty";
    fireEvent.click(screen.getByTestId("bot-skills-refresh-btn"));
    expect(await screen.findByTestId("bot-pinned-skills-empty")).toBeTruthy();
    expect(screen.queryByTestId("bot-pinned-skills-error")).toBeNull();
    expect(screen.getByTestId("bot-pinned-skills-count").textContent).toBe("0");

    mode = "partial";
    fireEvent.click(screen.getByTestId("bot-skills-refresh-btn"));
    expect(await screen.findByTestId("bot-pinned-skill-skill-two")).toBeTruthy();
    expect(
      within(screen.getByTestId("bot-skills-panel")).queryByText("/skill:skill-one"),
    ).toBeNull();
    expect(
      within(screen.getByTestId("bot-skills-panel")).getByText("/skill:skill-two"),
    ).toBeTruthy();
  });
});

describe("C32 bot switch and StrictMode unmount isolation", () => {
  it("prevents Bot A in-flight import and delayed fetch from mutating or overwriting Bot B", async () => {
    let resolveBotAImport!: (res: Response) => void;
    const botAImportPromise = new Promise<Response>((resolve) => {
      resolveBotAImport = resolve;
    });
    const onRefreshSkills = vi.fn();
    const onMutationCompleted = vi.fn();

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      if (url.includes("/api/bots/bot-a/skills/import")) {
        return botAImportPromise;
      }
      return jsonResponse({});
    });

    const { rerender } = render(
      <StrictMode>
        <BotPinnedSkillsSection
          key="pinned-skills-bot-a"
          botId="bot-a"
          skillsState={{ kind: "ready", botId: "bot-a", skills: [] }}
          estopActive={false}
          onRefreshSkills={onRefreshSkills}
          onMutationCompleted={onMutationCompleted}
        />
      </StrictMode>,
    );

    const fileInput = screen.getByTestId("bot-skill-zip-input") as HTMLInputElement;
    const file = new File([new Uint8Array([0x50, 0x4b, 0x05, 0x06])], "alpha.zip", {
      type: "application/zip",
    });
    fireEvent.change(fileInput, { target: { files: [file] } });
    fireEvent.click(screen.getByTestId("bot-skill-import-btn"));

    rerender(
      <StrictMode>
        <BotPinnedSkillsSection
          key="pinned-skills-bot-b"
          botId="bot-b"
          skillsState={{
            kind: "ready",
            botId: "bot-b",
            skills: [
              {
                botId: "bot-b",
                skillId: "beta-skill",
                name: "beta-skill",
                description: "Bot B only",
                gitCommit: "1".repeat(40),
                treeSha256: "2".repeat(64),
                version: "1.0.0",
                origin: "owner",
                pinnedBy: "local-human",
                pinnedAt: 1_700_000_000_000,
                triggers: ["/skill:beta-skill"],
                allowedTools: [],
                instructionsBytes: 42,
              },
            ],
          }}
          estopActive={false}
          onRefreshSkills={onRefreshSkills}
          onMutationCompleted={onMutationCompleted}
        />
      </StrictMode>,
    );

    resolveBotAImport(
      jsonResponse(
        {
          ok: true,
          botId: "bot-a",
          skill: {
            botId: "bot-a",
            skillId: "alpha-skill",
            name: "alpha-skill",
            description: "Bot A skill",
            version: "1.0.0",
            origin: "owner",
            pinnedBy: "local-human",
            treeSha256: "3".repeat(64),
          },
        },
        201,
      ),
    );
    await Promise.resolve();
    await Promise.resolve();

    expect(screen.getByTestId("bot-pinned-skill-beta-skill")).toBeTruthy();
    expect(screen.queryByTestId("bot-pinned-skill-alpha-skill")).toBeNull();
    expect(screen.queryByTestId("bot-skills-feedback")).toBeNull();
    expect(onRefreshSkills).not.toHaveBeenCalled();
    expect(onMutationCompleted).not.toHaveBeenCalled();
  });
});

describe("C32 PR #1063 R1 fixes (shared contracts, partial sync refresh, editor sync & draft preservation)", () => {
  it("validates wire payloads through shared @codeden/contracts schemas", () => {
    expect(
      SkillsSyncStatusSchema.safeParse({
        enabled: true,
        state: "ok",
        applied: [],
        removed: [],
        rejected: [],
      }).success,
    ).toBe(true);
    expect(SkillsSyncStatusSchema.safeParse({ enabled: true }).success).toBe(false);
    expect(
      SkillsSyncProposalsResponseSchema.safeParse({
        channel: "stable",
        lastAcceptedRevision: 2,
        proposals: [],
      }).success,
    ).toBe(true);
    expect(
      SkillsSyncRunResponseSchema.safeParse({
        ran: false,
        report: { applied: [], removed: [], rejected: [], fault: null },
        status: { enabled: true, state: "ok" },
      }).success,
    ).toBe(false);
    expect(BotPinnedSkillsListResponseSchema.safeParse({ skills: [] }).success).toBe(true);
    expect(BotPinnedSkillsListResponseSchema.safeParse({ botId: "b1" }).success).toBe(false);
    expect(ImportBotSkillZipPayloadSchema.safeParse({ zipBase64: "UEsFBg==" }).success).toBe(true);
    expect(ImportBotSkillZipPayloadSchema.safeParse({ zipBase64: "   " }).success).toBe(false);
  });

  it("fails closed with invalid_skills_payload on malformed bot pinned skill rows and shows status reason on non-ok state", async () => {
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      if (url.includes("/api/bots/bot-bad/skills")) {
        return jsonResponse({ botId: "bot-bad", skills: [{ description: "missing id and name" }] });
      }
      if (url.includes("/api/skills/sync/status")) {
        return jsonResponse({
          enabled: true,
          state: "error",
          reason: "trust anchor mismatch",
          lastError: null,
          applied: [],
          removed: [],
          rejected: [],
        });
      }
      if (url.includes("/api/skills/sync/proposals")) {
        return jsonResponse({ channel: "stable", lastAcceptedRevision: 1, proposals: [] });
      }
      return jsonResponse({}, 404);
    });

    const badSkills = await fetchBotPinnedSkills("bot-bad");
    expect(badSkills.kind).toBe("error");
    if (badSkills.kind === "error") {
      expect(badSkills.code).toBe("invalid_skills_payload");
    }

    const Wrapper = makeQueryWrapper();
    render(
      <Wrapper>
        <SkillSyncPanel />
      </Wrapper>,
    );
    const statusErr = await screen.findByTestId("skills-sync-status-error");
    expect(statusErr.textContent).toContain("trust anchor mismatch");
  });

  it("refreshes discovery via onSynced on partially rejected syncs with removals while preserving error feedback", async () => {
    const onSynced = vi.fn();
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      const okStatus = {
        enabled: true,
        server: null,
        channel: "stable",
        lastAcceptedRevision: 10,
        lastSigner: "key-1",
        lastSyncAt: "2026-12-13T05:00:00Z",
        state: "ok",
        reason: null,
        lastError: null,
        ttlMs: 60000,
        trustedKeys: ["key-1"],
        applied: [],
        removed: [{ release: "revoked@1.0", reason: "revoked", at: "2026-12-13T05:00:00Z" }],
        rejected: [{ release: "bad@2.0", reason: "untrusted_key" }],
      };
      if (url.includes("/api/skills/sync/status")) return jsonResponse(okStatus);
      if (url.includes("/api/skills/sync/proposals")) {
        return jsonResponse({ channel: "stable", lastAcceptedRevision: 10, proposals: [] });
      }
      if (url.includes("/api/skills/sync/run")) {
        return jsonResponse({
          ran: true,
          report: {
            revision: 10,
            applied: [],
            removed: ["revoked@1.0"],
            rejected: [{ release: "bad@2.0", reason: "untrusted_key" }],
            fault: null,
          },
          status: okStatus,
        });
      }
      return jsonResponse({}, 404);
    });

    const Wrapper = makeQueryWrapper();
    render(
      <Wrapper>
        <SkillSyncPanel onSynced={onSynced} />
      </Wrapper>,
    );

    const runBtn = await screen.findByTestId("skills-sync-run-btn");
    fireEvent.click(runBtn);
    const fb = await screen.findByTestId("skills-sync-feedback");
    expect(fb.getAttribute("role")).toBe("alert");
    expect(fb.textContent).toContain("untrusted_key");
    expect(onSynced).toHaveBeenCalledTimes(1);
  });

  it("reloads clean open editor content and hash after sync while preserving unsaved drafts when dirty", async () => {
    let diskVersion: "v1" | "v2" | "v3" = "v1";
    const okStatus = {
      enabled: true,
      server: null,
      channel: "stable",
      lastAcceptedRevision: 11,
      lastSigner: "key-1",
      lastSyncAt: "2026-12-13T05:00:00Z",
      state: "ok",
      reason: null,
      lastError: null,
      ttlMs: 60000,
      trustedKeys: ["key-1"],
      applied: [],
      removed: [],
      rejected: [],
    };
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      if (url.includes("/api/skills/sync/status")) return jsonResponse(okStatus);
      if (url.includes("/api/skills/sync/proposals")) {
        return jsonResponse({ channel: "stable", lastAcceptedRevision: 11, proposals: [] });
      }
      if (url.includes("/api/skills/sync/run")) {
        diskVersion = diskVersion === "v1" ? "v2" : "v3";
        return jsonResponse({
          ran: true,
          report: {
            revision: diskVersion === "v2" ? 12 : 13,
            applied: [`plan@${diskVersion}`],
            removed: [],
            rejected: [],
            fault: null,
          },
          status: okStatus,
        });
      }
      return jsonResponse({}, 404);
    });

    const client = createMockClient();
    vi.spyOn(client.agentConfig, "list").mockResolvedValue({
      files: [
        {
          root: "home",
          path: ".gemini/antigravity-cli/skills/plan/SKILL.md",
          provider: "agy",
          kind: "skill",
          scope: "user",
          name: "plan",
          description: "AGY planning skill",
          absolutePath: "/tmp/.gemini/antigravity-cli/skills/plan/SKILL.md",
          exists: true,
          sizeBytes: 110,
          modifiedAt: null,
        },
      ],
      autoMemoryDir: null,
    });
    const readSpy = vi.spyOn(client.agentConfig, "read").mockImplementation(async () => ({
      root: "home",
      path: ".gemini/antigravity-cli/skills/plan/SKILL.md",
      absolutePath: "/tmp/.gemini/antigravity-cli/skills/plan/SKILL.md",
      content: `# Plan ${diskVersion}`,
      exists: true,
      sha256:
        diskVersion === "v1"
          ? "1".repeat(64)
          : diskVersion === "v2"
            ? "2".repeat(64)
            : "3".repeat(64),
    }));

    const Wrapper = makeQueryWrapper(client);
    render(
      <Wrapper>
        <SkillsView projectId="p-storefront" />
      </Wrapper>,
    );

    fireEvent.click(await screen.findByRole("button", { name: /plan/ }));
    const editor = await screen.findByTestId("config-file-editor");
    await waitFor(() => {
      const cm = editor.querySelector(".cm-editor");
      expect(cm).toBeTruthy();
      expect(EditorView.findFromDOM(cm as HTMLElement)?.state.doc.toString()).toBe("# Plan v1");
    });

    fireEvent.click(screen.getByTestId("skills-sync-run-btn"));
    await waitFor(() => {
      expect(readSpy).toHaveBeenCalledTimes(2);
      const cm = editor.querySelector(".cm-editor");
      expect(EditorView.findFromDOM(cm as HTMLElement)?.state.doc.toString()).toBe("# Plan v2");
    });
    expect(screen.queryByTestId("config-file-disk-updated")).toBeNull();

    const cmBeforeDirty = editor.querySelector(".cm-editor") as HTMLElement;
    const view = EditorView.findFromDOM(cmBeforeDirty);
    view?.dispatch({
      changes: { from: 0, to: view.state.doc.length, insert: "# Plan v2 local unsaved draft" },
    });
    await waitFor(() => {
      expect(
        EditorView.findFromDOM(
          editor.querySelector(".cm-editor") as HTMLElement,
        )?.state.doc.toString(),
      ).toBe("# Plan v2 local unsaved draft");
    });

    fireEvent.click(screen.getByTestId("skills-sync-run-btn"));
    const diskBanner = await screen.findByTestId("config-file-disk-updated");
    expect(diskBanner).toBeTruthy();
    expect(
      EditorView.findFromDOM(
        editor.querySelector(".cm-editor") as HTMLElement,
      )?.state.doc.toString(),
    ).toBe("# Plan v2 local unsaved draft");

    fireEvent.click(screen.getByTestId("config-file-reload-latest-btn"));
    await waitFor(() => {
      expect(
        EditorView.findFromDOM(
          editor.querySelector(".cm-editor") as HTMLElement,
        )?.state.doc.toString(),
      ).toBe("# Plan v3");
    });
    expect(screen.queryByTestId("config-file-disk-updated")).toBeNull();
  });
});
