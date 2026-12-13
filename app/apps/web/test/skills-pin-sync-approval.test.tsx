import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SkillsView } from "@/components/agents/memory-editor";
import {
  type BotPinnedSkill,
  fetchSkillsSyncProposals,
  fetchSkillsSyncStatus,
  runSkillsSyncNow,
} from "@/components/agents/skill-sync-api";
import { SkillSyncPanel } from "@/components/agents/skill-sync-panel";
import { BotPinnedSkillsSection } from "@/components/bots/bot-pinned-skills-section";
import { type BotRosterItem, BotWorkspace } from "@/components/bots/bot-workspace";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

function makePinnedSkill(overrides: Partial<BotPinnedSkill> = {}): BotPinnedSkill {
  return {
    botId: "bot-c32",
    skillId: "release-audit",
    name: "release-audit",
    description: "Pinned release audit workflow",
    gitCommit: "1111111111111111111111111111111111111111",
    treeSha256: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    version: "1.0.0",
    origin: "imported",
    pinnedBy: "owner",
    pinnedAt: 1_700_000_000_000,
    triggers: ["/skill:release-audit"],
    allowedTools: [],
    instructionsBytes: 120,
    ...overrides,
  };
}

function makeBotRoster(overrides: Partial<BotRosterItem> = {}): BotRosterItem {
  return {
    botId: "bot-a",
    name: "Bot A",
    role: "engineer",
    isPrimary: true,
    status: "idle",
    autonomyLevel: 0,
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

describe("SkillsView progressive 3-provider discovery and empty copy", () => {
  afterEach(() => vi.restoreAllMocks());

  it("lists claude, codex, and agy skills first without reading any SKILL.md until selected", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      new Response(
        JSON.stringify({
          enabled: false,
          state: "disabled",
          applied: [],
          removed: [],
          rejected: [],
          trustedKeys: [],
        }),
        {
          status: 200,
          headers: { "content-type": "application/json" },
        },
      ),
    );
    const client = createMockClient();
    const baseFiles = await client.agentConfig.list({ projectId: "p-storefront" });
    vi.spyOn(client.agentConfig, "list").mockResolvedValue({
      ...baseFiles,
      files: [
        ...baseFiles.files,
        {
          root: "home",
          path: ".gemini/antigravity-cli/skills/agy-check/SKILL.md",
          provider: "agy",
          kind: "skill",
          scope: "user",
          name: "agy-check",
          description: "AGY skill metadata",
          absolutePath: "/home/user/.gemini/antigravity-cli/skills/agy-check/SKILL.md",
          exists: true,
          sizeBytes: 96,
          modifiedAt: null,
        },
      ],
    });
    const readSpy = vi.spyOn(client.agentConfig, "read").mockResolvedValue({
      root: "home",
      path: ".claude/skills/frontend-design/SKILL.md",
      absolutePath: "/home/user/.claude/skills/frontend-design/SKILL.md",
      exists: true,
      content: "# Skill body\n",
      sha256: "abc",
    });

    renderWithClient(<SkillsView projectId="p-storefront" />, client, { withRouter: true });

    await screen.findByText("frontend-design");
    expect(screen.getByText("release-notes")).toBeTruthy();
    expect(screen.getByText("agy-check")).toBeTruthy();
    expect(screen.getByText("Select a skill from the list to load its SKILL.md.")).toBeTruthy();
    expect(readSpy).toHaveBeenCalledTimes(0);

    fireEvent.click(screen.getByRole("button", { name: /frontend-design/ }));
    await waitFor(() => expect(readSpy).toHaveBeenCalledTimes(1));
    expect(readSpy).toHaveBeenLastCalledWith(
      expect.objectContaining({ path: ".claude/skills/frontend-design/SKILL.md" }),
    );

    fireEvent.click(screen.getByRole("button", { name: /release-notes/ }));
    await waitFor(() => expect(readSpy).toHaveBeenCalledTimes(2));
    expect(readSpy).toHaveBeenLastCalledWith(
      expect.objectContaining({ path: ".codex/skills/release-notes/SKILL.md" }),
    );

    fireEvent.click(screen.getByRole("button", { name: /agy-check/ }));
    await waitFor(() => expect(readSpy).toHaveBeenCalledTimes(3));
    expect(readSpy).toHaveBeenLastCalledWith(
      expect.objectContaining({ path: ".gemini/antigravity-cli/skills/agy-check/SKILL.md" }),
    );
  });

  it("shows true empty-list copy rather than select-from-list copy when no skills exist", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      new Response(JSON.stringify({ enabled: false, state: "disabled" }), {
        status: 200,
        headers: { "content-type": "application/json" },
      }),
    );
    const client = createMockClient();
    vi.spyOn(client.agentConfig, "list").mockResolvedValue({ files: [], autoMemoryDir: null });
    vi.spyOn(client.agentConfig, "listSkills").mockResolvedValue({ skills: [] });

    renderWithClient(<SkillsView projectId="p-storefront" />, client, { withRouter: true });

    const matches = await screen.findAllByText(
      "No skills yet. Create one to teach agents a repeatable workflow.",
    );
    expect(matches.length).toBeGreaterThanOrEqual(1);
    expect(screen.queryByText("Select a skill from the list to load its SKILL.md.")).toBeNull();
  });
});

describe("SkillSyncPanel and status normalization", () => {
  afterEach(() => vi.restoreAllMocks());

  it("rejects missing status.state instead of coercing to disabled", async () => {
    vi.spyOn(globalThis, "fetch")
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ enabled: true }), {
          status: 200,
          headers: { "content-type": "application/json" },
        }),
      )
      .mockResolvedValueOnce(
        new Response(
          JSON.stringify({
            ran: true,
            report: { applied: [], removed: [], rejected: [], fault: null },
          }),
          {
            status: 200,
            headers: { "content-type": "application/json" },
          },
        ),
      );

    const statusRes = await fetchSkillsSyncStatus();
    expect(statusRes.ok).toBe(false);
    if (!statusRes.ok) {
      expect(statusRes.code).toBe("invalid_status_payload");
    }

    const runRes = await runSkillsSyncNow();
    expect(runRes.ok).toBe(false);
    if (!runRes.ok) {
      expect(runRes.code).toBe("invalid_status_payload");
    }
  });

  it("renders status and non-auto-applied proposals, and surfaces sync_disabled without side effects", async () => {
    const fetchMock = vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input.toString();
      if (url.endsWith("/api/skills/sync/status")) {
        return new Response(
          JSON.stringify({
            enabled: true,
            server: "http://127.0.0.1:9999/mcp",
            channel: "stable",
            lastAcceptedRevision: 4,
            lastSigner: "key-1",
            lastSyncAt: "2026-12-13T00:00:00Z",
            state: "ok",
            reason: null,
            lastError: null,
            ttlMs: 60000,
            trustedKeys: ["key-1"],
            applied: [{ name: "tdd", release: "tdd@1.0.0", at: "2026-12-13T00:00:00Z" }],
            removed: [],
            rejected: [],
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      if (url.endsWith("/api/skills/sync/proposals")) {
        return new Response(
          JSON.stringify({
            channel: "stable",
            lastAcceptedRevision: 4,
            proposals: [
              {
                botId: "bot-c32",
                botName: "Review Bot",
                skill: "tdd",
                pinnedVersion: "1.0.0",
                availableVersion: "2.0.0",
                release: "tdd@2.0.0",
              },
            ],
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      if (url.endsWith("/api/skills/sync/run") && init?.method === "POST") {
        return new Response(
          JSON.stringify({ code: "sync_disabled", message: "skills sync is not configured" }),
          { status: 409, headers: { "content-type": "application/json" } },
        );
      }
      return new Response("{}", { status: 404 });
    });

    const onSynced = vi.fn();
    renderWithClient(<SkillSyncPanel onSynced={onSynced} />, createMockClient());

    expect((await screen.findByTestId("skills-sync-state")).textContent).toContain("ok");
    const proposals = await screen.findByTestId("skills-sync-proposals");
    expect(proposals.textContent).toContain("자동 적용 안 함");
    expect(proposals.textContent).toContain("1.0.0 → 2.0.0");

    fireEvent.click(screen.getByTestId("skills-sync-run-btn"));
    const feedback = await screen.findByTestId("skills-sync-feedback");
    expect(feedback.textContent).toContain("sync_disabled");
    expect(onSynced).toHaveBeenCalledTimes(0);
    expect(fetchMock).toHaveBeenCalledWith(
      expect.stringContaining("/api/skills/sync/run"),
      expect.objectContaining({ method: "POST" }),
    );
  });

  it("treats HTTP 200 with report.fault or rejected releases or error status as failure and never calls onSynced", async () => {
    const onSynced = vi.fn();
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input.toString();
      if (url.endsWith("/api/skills/sync/status")) {
        return new Response(
          JSON.stringify({
            enabled: true,
            state: "error",
            lastError: {
              code: "bad_sig",
              message: "invalid signature",
              at: "2026-12-13T00:00:00Z",
            },
            applied: [],
            removed: [],
            rejected: [],
            trustedKeys: [],
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      if (url.endsWith("/api/skills/sync/proposals")) {
        return new Response(
          JSON.stringify({ channel: "stable", lastAcceptedRevision: 1, proposals: [] }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      if (url.endsWith("/api/skills/sync/run") && init?.method === "POST") {
        return new Response(
          JSON.stringify({
            ran: true,
            report: {
              revision: 2,
              applied: [],
              removed: [],
              rejected: ["tampered@2.0.0"],
              fault: "signature verification failed",
            },
            status: {
              enabled: true,
              state: "error",
              lastError: {
                code: "bad_sig",
                message: "invalid signature",
                at: "2026-12-13T00:00:00Z",
              },
              applied: [],
              removed: [],
              rejected: [],
              trustedKeys: [],
            },
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      return new Response("{}", { status: 404 });
    });

    renderWithClient(<SkillSyncPanel onSynced={onSynced} />, createMockClient());
    await screen.findByTestId("skills-sync-state");

    fireEvent.click(screen.getByTestId("skills-sync-run-btn"));
    const feedback = await screen.findByTestId("skills-sync-feedback");
    expect(feedback.textContent).toContain("동기화 거절·실패");
    expect(feedback.textContent).toContain("signature verification failed");
    expect(feedback.textContent).toContain("tampered@2.0.0");
    expect(feedback.textContent).not.toContain("동기화 완료");
    expect(onSynced).toHaveBeenCalledTimes(0);
  });

  it("rejects HTTP 200 ran:false or missing report and rejects invalid proposals JSON", async () => {
    const fetchMock = vi
      .spyOn(globalThis, "fetch")
      .mockResolvedValueOnce(
        new Response("not-json", { status: 200, headers: { "content-type": "application/json" } }),
      )
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ channel: "stable" }), {
          status: 200,
          headers: { "content-type": "application/json" },
        }),
      )
      .mockResolvedValueOnce(
        new Response(
          JSON.stringify({
            ran: false,
            status: {
              enabled: true,
              state: "ok",
              applied: [],
              removed: [],
              rejected: [],
              trustedKeys: [],
            },
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        ),
      )
      .mockResolvedValueOnce(
        new Response(
          JSON.stringify({
            ran: true,
            status: {
              enabled: true,
              state: "ok",
              applied: [],
              removed: [],
              rejected: [],
              trustedKeys: [],
            },
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        ),
      );

    const badJsonProposals = await fetchSkillsSyncProposals();
    expect(badJsonProposals.ok).toBe(false);
    if (!badJsonProposals.ok) {
      expect(badJsonProposals.code).toBe("invalid_proposals_payload");
    }

    const missingArrayProposals = await fetchSkillsSyncProposals();
    expect(missingArrayProposals.ok).toBe(false);
    if (!missingArrayProposals.ok) {
      expect(missingArrayProposals.code).toBe("invalid_proposals_payload");
    }

    const notRan = await runSkillsSyncNow();
    expect(notRan.ok).toBe(false);
    if (!notRan.ok) {
      expect(notRan.code).toBe("sync_not_ran");
    }

    const missingReport = await runSkillsSyncNow();
    expect(missingReport.ok).toBe(false);
    if (!missingReport.ok) {
      expect(missingReport.code).toBe("invalid_report_payload");
    }
    expect(fetchMock).toHaveBeenCalledTimes(4);
  });

  it("displays failure and skips onSynced when SkillSyncPanel receives HTTP 200 ran:false", async () => {
    const onSynced = vi.fn();
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input.toString();
      if (url.endsWith("/api/skills/sync/status")) {
        return new Response(
          JSON.stringify({
            enabled: true,
            state: "ok",
            applied: [],
            removed: [],
            rejected: [],
            trustedKeys: [],
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      if (url.endsWith("/api/skills/sync/proposals")) {
        return new Response(
          JSON.stringify({ channel: "stable", lastAcceptedRevision: 1, proposals: [] }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      if (url.endsWith("/api/skills/sync/run") && init?.method === "POST") {
        return new Response(
          JSON.stringify({
            ran: false,
            status: {
              enabled: true,
              state: "ok",
              applied: [],
              removed: [],
              rejected: [],
              trustedKeys: [],
            },
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      return new Response("{}", { status: 404 });
    });

    renderWithClient(<SkillSyncPanel onSynced={onSynced} />, createMockClient());
    await screen.findByTestId("skills-sync-state");

    fireEvent.click(screen.getByTestId("skills-sync-run-btn"));
    const feedback = await screen.findByTestId("skills-sync-feedback");
    expect(feedback.textContent).toContain("sync_not_ran");
    expect(feedback.textContent).not.toContain("동기화 완료");
    expect(onSynced).toHaveBeenCalledTimes(0);
  });
});

describe("BotPinnedSkillsSection and BotWorkspace bot-switch & single-source invariants", () => {
  afterEach(() => vi.restoreAllMocks());

  it("separates pinned vs unpinned catalog skills and keeps 0 side effects on read-only 403 and offline errors", async () => {
    const onRefreshSkills = vi.fn(async () => undefined);
    const onMutationCompleted = vi.fn();

    const fetchMock = vi
      .spyOn(globalThis, "fetch")
      .mockResolvedValueOnce(
        new Response(
          JSON.stringify({
            code: "owner_approval_required",
            message: "Only a desktop owner or ssh-attach session may modify bot skills.",
          }),
          { status: 403, headers: { "content-type": "application/json" } },
        ),
      )
      .mockRejectedValueOnce(new Error("offline"))
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ ok: true, removed: true }), {
          status: 200,
          headers: { "content-type": "application/json" },
        }),
      );

    renderWithClient(
      <BotPinnedSkillsSection
        botId="bot-c32"
        pinnedSkills={[makePinnedSkill()]}
        recommendedSkills={[
          { name: "release-audit", description: "Already pinned" },
          { name: "status-brief", description: "Catalog recommendation" },
        ]}
        loading={false}
        loadError={null}
        estopActive={false}
        bootHold={false}
        onRefreshSkills={onRefreshSkills}
        onMutationCompleted={onMutationCompleted}
      />,
      createMockClient(),
    );

    expect(screen.getByTestId("bot-skills-catalog-guard-note").textContent).toContain(
      "카탈로그 공개만으로 실행되지 않습니다",
    );

    const pinnedList = screen.getByTestId("bot-pinned-skills-list");
    expect(within(pinnedList).getByTestId("bot-pinned-skill-release-audit")).toBeTruthy();
    expect(within(pinnedList).getByTestId("skill-origin-pinned").textContent).toContain("고정됨");

    const recommendedList = screen.getByTestId("bot-recommended-skills-list");
    expect(within(recommendedList).queryByTestId("bot-recommended-skill-release-audit")).toBeNull();
    expect(within(recommendedList).getByTestId("bot-recommended-skill-status-brief")).toBeTruthy();
    expect(within(recommendedList).getByTestId("skill-origin-recommended").textContent).toContain(
      "자동 추천 · 미고정",
    );

    fireEvent.click(screen.getByTestId("bot-unpin-skill-release-audit"));
    expect((await screen.findByTestId("bot-skills-mutation-error")).textContent).toContain(
      "owner_approval_required",
    );
    expect(onRefreshSkills).toHaveBeenCalledTimes(0);
    expect(onMutationCompleted).toHaveBeenCalledTimes(0);

    fireEvent.click(screen.getByTestId("bot-unpin-skill-release-audit"));
    expect((await screen.findByTestId("bot-skills-mutation-error")).textContent).toContain(
      "offline",
    );
    expect(onRefreshSkills).toHaveBeenCalledTimes(0);
    expect(onMutationCompleted).toHaveBeenCalledTimes(0);

    fireEvent.click(screen.getByTestId("bot-unpin-skill-release-audit"));
    expect((await screen.findByTestId("bot-skills-mutation-ok")).textContent).toContain(
      "이전 실행 승인은 무효화",
    );
    expect(onRefreshSkills).toHaveBeenCalledTimes(1);
    expect(onMutationCompleted).toHaveBeenCalledTimes(1);
    expect(fetchMock).toHaveBeenCalledTimes(3);
  });

  it("resets ZIP/skillId input on bot switch and drops delayed Bot A skill responses with 0 cross-bot writes", async () => {
    const deferredBotA: { resolve: ((res: Response) => void) | null } = { resolve: null };
    const mutationRequests: Array<{ url: string; method: string }> = [];

    vi.spyOn(globalThis, "fetch").mockImplementation((input, init) => {
      const url = typeof input === "string" ? input : input.toString();
      const method = init?.method ?? "GET";
      if (method !== "GET") {
        mutationRequests.push({ url, method });
      }
      if (url.includes("/api/bots/bot-a/skills")) {
        return new Promise<Response>((resolve) => {
          deferredBotA.resolve = resolve;
        });
      }
      if (url.includes("/api/bots/bot-b/skills")) {
        return Promise.resolve(
          new Response(
            JSON.stringify({
              botId: "bot-b",
              skills: [
                makePinnedSkill({ botId: "bot-b", skillId: "bot-b-only", name: "bot-b-only" }),
              ],
            }),
            { status: 200, headers: { "content-type": "application/json" } },
          ),
        );
      }
      return Promise.resolve(
        new Response(JSON.stringify({ connectors: [] }), {
          status: 200,
          headers: { "content-type": "application/json" },
        }),
      );
    });

    const bots = [
      makeBotRoster({ botId: "bot-a", name: "Bot Alpha" }),
      makeBotRoster({ botId: "bot-b", name: "Bot Beta", isPrimary: false }),
    ];

    const client = createMockClient();
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const wrapper = ({ children }: { children: ReactNode }) => (
      <ClientProvider client={client}>
        <QueryClientProvider client={queryClient}>
          <TooltipProvider>{children}</TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>
    );
    const { rerender } = render(
      <BotWorkspace
        bots={bots}
        selectedBotId="bot-a"
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        focusBotTrigger={1}
        onDispatchTicket={() => {}}
      />,
      { wrapper },
    );

    fireEvent.click(screen.getByTestId("toggle-inspector-btn"));
    const skillsDisclosure = screen.getByTestId("inspector-disclosure-skills");
    fireEvent.click(within(skillsDisclosure).getByText("고정 스킬"));

    const idInputA = screen.getByTestId("bot-skill-id-input") as HTMLInputElement;
    fireEvent.change(idInputA, { target: { value: "only-for-bot-a" } });
    expect(idInputA.value).toBe("only-for-bot-a");

    const zipInputA = screen.getByTestId("bot-skill-zip-input") as HTMLInputElement;
    const dummyZip = new File([new Uint8Array([0x50, 0x4b, 0x05, 0x06])], "bot-a.zip", {
      type: "application/zip",
    });
    fireEvent.change(zipInputA, { target: { files: [dummyZip] } });
    expect((screen.getByTestId("bot-skill-import-submit") as HTMLButtonElement).disabled).toBe(
      false,
    );

    rerender(
      <BotWorkspace
        bots={bots}
        selectedBotId="bot-b"
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        focusBotTrigger={2}
        onDispatchTicket={() => {}}
      />,
    );

    await screen.findByTestId("bot-pinned-skill-bot-b-only");
    expect((screen.getByTestId("bot-skill-id-input") as HTMLInputElement).value).toBe("");
    expect((screen.getByTestId("bot-skill-import-submit") as HTMLButtonElement).disabled).toBe(
      true,
    );

    deferredBotA.resolve?.(
      new Response(
        JSON.stringify({
          botId: "bot-a",
          skills: [
            makePinnedSkill({ botId: "bot-a", skillId: "bot-a-stale", name: "bot-a-stale" }),
          ],
        }),
        { status: 200, headers: { "content-type": "application/json" } },
      ),
    );
    await new Promise((resolve) => setTimeout(resolve, 30));

    expect(screen.getByTestId("bot-pinned-skill-bot-b-only")).toBeTruthy();
    expect(screen.queryByTestId("bot-pinned-skill-bot-a-stale")).toBeNull();
    expect(mutationRequests).toHaveLength(0);
  });

  it("clears stale activeBot.skills from both Inspector and /skills panel when server returns empty pinned list", async () => {
    vi.spyOn(globalThis, "fetch").mockImplementation((input) => {
      const url = typeof input === "string" ? input : input.toString();
      if (url.includes("/api/bots/bot-unpinned/skills")) {
        return Promise.resolve(
          new Response(JSON.stringify({ botId: "bot-unpinned", skills: [] }), {
            status: 200,
            headers: { "content-type": "application/json" },
          }),
        );
      }
      return Promise.resolve(
        new Response(JSON.stringify({ connectors: [] }), {
          status: 200,
          headers: { "content-type": "application/json" },
        }),
      );
    });

    renderWithClient(
      <BotWorkspace
        bots={[
          makeBotRoster({
            botId: "bot-unpinned",
            name: "Bot Unpinned",
            skills: [
              {
                skillId: "stale-remote-skill",
                name: "stale-remote-skill",
                description: "Removed on another device",
              },
            ],
          }),
        ]}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        focusBotTrigger={1}
        onDispatchTicket={() => {}}
      />,
      createMockClient(),
    );

    fireEvent.click(screen.getByTestId("toggle-inspector-btn"));
    const skillsDisclosure = screen.getByTestId("inspector-disclosure-skills");
    fireEvent.click(within(skillsDisclosure).getByText("고정 스킬"));

    await waitFor(() => {
      expect(screen.getByTestId("bot-pinned-skills-list").textContent).toContain(
        "고정된 스킬이 없습니다",
      );
    });
    expect(screen.queryByTestId("bot-pinned-skill-stale-remote-skill")).toBeNull();

    const promptInput = screen.getByTestId("bot-run-prompt-input") as HTMLTextAreaElement;
    fireEvent.change(promptInput, { target: { value: "/skills" } });
    fireEvent.submit(screen.getByTestId("bot-run-form"));

    const cmdPanel = await screen.findByTestId("bot-skills-panel");
    expect(cmdPanel.textContent).not.toContain("stale-remote-skill");
    expect(within(cmdPanel).queryAllByTestId("bot-skills-panel-pinned-badge")).toHaveLength(0);
  });

  it("drops in-flight Bot A ZIP import completion after unmount so Bot B fetch is never aborted or stuck loading", async () => {
    const deferredImportA: { resolve: ((res: Response) => void) | null } = { resolve: null };
    const deferredSkillsB: { resolve: ((res: Response) => void) | null } = { resolve: null };
    let botBSkillsAborted = false;
    let botBSkillsFetchCount = 0;
    const onRefreshWorkspace = vi.fn();

    vi.spyOn(globalThis, "fetch").mockImplementation((input, init) => {
      const url = typeof input === "string" ? input : input.toString();
      const method = init?.method ?? "GET";
      if (url.includes("/api/bots/bot-a/skills/import") && method === "POST") {
        return new Promise<Response>((resolve) => {
          deferredImportA.resolve = resolve;
        });
      }
      if (url.includes("/api/bots/bot-a/skills") && method === "GET") {
        return Promise.resolve(
          new Response(JSON.stringify({ botId: "bot-a", skills: [] }), {
            status: 200,
            headers: { "content-type": "application/json" },
          }),
        );
      }
      if (url.includes("/api/bots/bot-b/skills") && method === "GET") {
        botBSkillsFetchCount += 1;
        init?.signal?.addEventListener("abort", () => {
          botBSkillsAborted = true;
        });
        return new Promise<Response>((resolve) => {
          deferredSkillsB.resolve = resolve;
        });
      }
      return Promise.resolve(
        new Response(JSON.stringify({ connectors: [] }), {
          status: 200,
          headers: { "content-type": "application/json" },
        }),
      );
    });

    const bots = [
      makeBotRoster({ botId: "bot-a", name: "Bot Alpha" }),
      makeBotRoster({ botId: "bot-b", name: "Bot Beta", isPrimary: false }),
    ];
    const client = createMockClient();
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const wrapper = ({ children }: { children: ReactNode }) => (
      <ClientProvider client={client}>
        <QueryClientProvider client={queryClient}>
          <TooltipProvider>{children}</TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>
    );

    const { rerender } = render(
      <BotWorkspace
        bots={bots}
        selectedBotId="bot-a"
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        focusBotTrigger={1}
        onDispatchTicket={() => {}}
        onRefreshWorkspace={onRefreshWorkspace}
      />,
      { wrapper },
    );

    fireEvent.click(screen.getByTestId("toggle-inspector-btn"));
    fireEvent.click(
      within(screen.getByTestId("inspector-disclosure-skills")).getByText("고정 스킬"),
    );

    const zipInputA = screen.getByTestId("bot-skill-zip-input") as HTMLInputElement;
    const dummyZip = new File([new Uint8Array([0x50, 0x4b, 0x05, 0x06])], "bot-a.zip", {
      type: "application/zip",
    });
    Object.defineProperty(dummyZip, "arrayBuffer", {
      value: () => Promise.resolve(new Uint8Array([0x50, 0x4b, 0x05, 0x06]).buffer),
    });
    fireEvent.change(zipInputA, { target: { files: [dummyZip] } });
    fireEvent.submit(screen.getByTestId("bot-skill-import-form"));

    await waitFor(() => {
      expect(deferredImportA.resolve).not.toBeNull();
    });

    rerender(
      <BotWorkspace
        bots={bots}
        selectedBotId="bot-b"
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        focusBotTrigger={2}
        onDispatchTicket={() => {}}
        onRefreshWorkspace={onRefreshWorkspace}
      />,
    );

    await waitFor(() => {
      expect(deferredSkillsB.resolve).not.toBeNull();
    });

    deferredImportA.resolve?.(
      new Response(
        JSON.stringify({
          ok: true,
          skill: makePinnedSkill({ botId: "bot-a", skillId: "late-a", name: "late-a" }),
        }),
        { status: 201, headers: { "content-type": "application/json" } },
      ),
    );
    await new Promise((resolve) => setTimeout(resolve, 30));

    expect(botBSkillsAborted).toBe(false);
    expect(botBSkillsFetchCount).toBe(1);
    expect(onRefreshWorkspace).toHaveBeenCalledTimes(0);

    deferredSkillsB.resolve?.(
      new Response(
        JSON.stringify({
          botId: "bot-b",
          skills: [
            makePinnedSkill({ botId: "bot-b", skillId: "bot-b-skill", name: "bot-b-skill" }),
          ],
        }),
        { status: 200, headers: { "content-type": "application/json" } },
      ),
    );

    await screen.findByTestId("bot-pinned-skill-bot-b-skill");
    expect((screen.getByTestId("bot-skills-refresh-btn") as HTMLButtonElement).disabled).toBe(
      false,
    );
  });

  it("does not synthesize owner pinned skills on server error and removes partially unpinned skills from slash autocomplete", async () => {
    let failNextSkillsFetch = true;
    vi.spyOn(globalThis, "fetch").mockImplementation((input) => {
      const url = typeof input === "string" ? input : input.toString();
      if (url.includes("/api/bots/bot-partial/skills")) {
        if (failNextSkillsFetch) {
          return Promise.resolve(
            new Response(JSON.stringify({ code: "db_error", message: "skills lookup failed" }), {
              status: 500,
              headers: { "content-type": "application/json" },
            }),
          );
        }
        return Promise.resolve(
          new Response(
            JSON.stringify({
              botId: "bot-partial",
              skills: [
                makePinnedSkill({
                  botId: "bot-partial",
                  skillId: "skill-two",
                  name: "skill-two",
                  description: "Still pinned on server",
                }),
              ],
            }),
            { status: 200, headers: { "content-type": "application/json" } },
          ),
        );
      }
      return Promise.resolve(
        new Response(JSON.stringify({ connectors: [] }), {
          status: 200,
          headers: { "content-type": "application/json" },
        }),
      );
    });

    renderWithClient(
      <BotWorkspace
        bots={[
          makeBotRoster({
            botId: "bot-partial",
            name: "Bot Partial",
            skills: [
              { skillId: "skill-one", name: "skill-one", description: "Unpinned remotely" },
              { skillId: "skill-two", name: "skill-two", description: "Still pinned" },
            ],
          }),
        ]}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        focusBotTrigger={1}
        onDispatchTicket={() => {}}
      />,
      createMockClient(),
    );

    fireEvent.click(screen.getByTestId("toggle-inspector-btn"));
    fireEvent.click(
      within(screen.getByTestId("inspector-disclosure-skills")).getByText("고정 스킬"),
    );

    expect((await screen.findByTestId("bot-skills-load-error")).textContent).toContain(
      "skills lookup failed",
    );
    expect(screen.queryByTestId("bot-pinned-skill-skill-one")).toBeNull();
    expect(screen.queryByTestId("bot-pinned-skill-skill-two")).toBeNull();

    failNextSkillsFetch = false;
    fireEvent.click(screen.getByTestId("bot-skills-refresh-btn"));
    await screen.findByTestId("bot-pinned-skill-skill-two");
    expect(screen.queryByTestId("bot-pinned-skill-skill-one")).toBeNull();

    fireEvent.click(screen.getByTestId("bot-run-slash-trigger-btn"));
    const listbox = await screen.findByRole("listbox", { name: "명령어 및 스킬" });
    expect(within(listbox).getByText("/skill:skill-two")).toBeTruthy();
    expect(within(listbox).queryByText("/skill:skill-one")).toBeNull();
  });
});
