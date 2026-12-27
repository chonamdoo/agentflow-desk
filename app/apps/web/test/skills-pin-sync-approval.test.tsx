import { CAPABILITIES_SCHEMA, type CapabilityState, type Snapshot } from "@codeden/contracts";
import { EditorView } from "@codemirror/view";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { type ReactNode, StrictMode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SkillsView } from "@/components/agents/memory-editor";
import {
  fetchSkillsSyncProposals,
  installBotSkillRelease,
  runSkillsSyncNow,
} from "@/components/agents/skill-sync-api";
import { SkillSyncPanel } from "@/components/agents/skill-sync-panel";
import { BotPinnedSkillsSection } from "@/components/bots/bot-pinned-skills-section";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey } from "@/lib/queries";
import { VIEW_ONLY_CHANGE_REASON } from "@/lib/view-only";
import { useConnectionStore } from "@/stores/connection";

function makeQueryClient(snapshot?: Snapshot) {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  if (snapshot) {
    queryClient.setQueryData(snapshotKey, snapshot);
  }
  return queryClient;
}

function makeQueryWrapper(
  client = createMockClient(),
  snapshot?: Snapshot,
  queryClient = makeQueryClient(snapshot),
) {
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

const SKILLS_SYNC_CAPABILITY = "skills.sync";
const SKILLS_SYNC_AVAILABLE: CapabilityState = { state: "available" };
const SKILLS_SYNC_DISABLED: CapabilityState = { state: "unavailable", reason: "disabled" };

function loadMockSnapshot(): Promise<Snapshot> {
  return createMockClient().getSnapshot();
}

function withSkillsSync(
  base: Snapshot,
  entry: CapabilityState | undefined,
  schema: number = CAPABILITIES_SCHEMA,
): Snapshot {
  const items = base.capabilities?.items ?? {};
  const others = Object.fromEntries(
    Object.entries(items).filter(([id]) => id !== SKILLS_SYNC_CAPABILITY),
  );
  return {
    ...base,
    capabilities: {
      schema,
      items: entry ? { ...others, [SKILLS_SYNC_CAPABILITY]: entry } : others,
    },
  };
}

async function availableSkillsSyncSnapshot(): Promise<Snapshot> {
  return withSkillsSync(await loadMockSnapshot(), SKILLS_SYNC_AVAILABLE);
}

function toUrl(input: RequestInfo | URL): string {
  return typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
}

function isSkillsSyncUrl(url: string): boolean {
  return url.includes("/api/skills/sync");
}

function stubFetch(handler: (url: string) => Promise<Response> | Response) {
  const spy = vi.spyOn(globalThis, "fetch");
  spy.mockImplementation(async (input) => handler(toUrl(input)));
  return () => spy.mock.calls.map(([input]) => toUrl(input)).filter(isSkillsSyncUrl);
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

async function settle(turns = 5): Promise<void> {
  await act(async () => {
    await new Promise<void>((done) => {
      setTimeout(done, 0);
    });
  });
  if (turns > 1) {
    await settle(turns - 1);
  }
}

function expectSkillsSyncHidden() {
  expect(screen.queryByTestId("skills-sync-panel")).toBeNull();
  expect(screen.queryByTestId("skills-sync-refresh-btn")).toBeNull();
  expect(screen.queryByTestId("skills-sync-run-btn")).toBeNull();
  expect(screen.queryByTestId("skills-sync-feedback")).toBeNull();
  expect(screen.queryByText("스킬 동기화")).toBeNull();
}

const READY_SYNC_STATUS = {
  enabled: true,
  server: null,
  channel: "stable",
  lastAcceptedRevision: 20,
  lastSigner: "key-1",
  lastSyncAt: "2026-12-13T06:00:00Z",
  state: "ok",
  reason: null,
  lastError: null,
  ttlMs: 60000,
  trustedKeys: ["key-1"],
  applied: [],
  removed: [],
  rejected: [],
};

const EMPTY_PROPOSALS = { channel: "stable", lastAcceptedRevision: 20, proposals: [] };

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("C32 counterexample 1: error state strictly separated from empty 0-count", () => {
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

    const Wrapper = makeQueryWrapper(undefined, await availableSkillsSyncSnapshot());
    render(
      <Wrapper>
        <SkillSyncPanel />
      </Wrapper>,
    );

    const errBox = await screen.findByTestId("skills-sync-proposals-error");
    expect(errBox.textContent).toContain("invalid_proposals_payload");
    expect(screen.queryByTestId("skills-sync-proposals-empty")).toBeNull();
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

    const Wrapper = makeQueryWrapper(undefined, await availableSkillsSyncSnapshot());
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

    const Wrapper = makeQueryWrapper(client, await availableSkillsSyncSnapshot());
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

describe("CL-10 skills.sync capability gate (#2351)", () => {
  it("drops late status and proposals responses when skills.sync switches off mid-flight", async () => {
    const statusDeferred = deferred<Response>();
    const proposalsDeferred = deferred<Response>();
    const onSynced = vi.fn();

    const getSyncRequests = stubFetch((url) => {
      if (url.includes("/api/skills/sync/status")) return statusDeferred.promise;
      if (url.includes("/api/skills/sync/proposals")) return proposalsDeferred.promise;
      return jsonResponse({}, 404);
    });

    const base = await loadMockSnapshot();
    const queryClient = makeQueryClient(withSkillsSync(base, SKILLS_SYNC_AVAILABLE));
    const Wrapper = makeQueryWrapper(createMockClient(), undefined, queryClient);
    render(
      <Wrapper>
        <SkillSyncPanel onSynced={onSynced} />
      </Wrapper>,
    );

    await waitFor(() => {
      const urls = getSyncRequests();
      expect(urls.some((url) => url.includes("/api/skills/sync/status"))).toBe(true);
      expect(urls.some((url) => url.includes("/api/skills/sync/proposals"))).toBe(true);
    });
    const requestsBeforeDisable = getSyncRequests().length;

    act(() => {
      queryClient.setQueryData(snapshotKey, withSkillsSync(base, SKILLS_SYNC_DISABLED));
    });
    await waitFor(expectSkillsSyncHidden);

    statusDeferred.resolve(jsonResponse(READY_SYNC_STATUS));
    proposalsDeferred.resolve(jsonResponse(EMPTY_PROPOSALS));
    await settle();

    expectSkillsSyncHidden();
    expect(screen.queryByTestId("skills-sync-state")).toBeNull();
    expect(screen.queryByTestId("skills-sync-proposals-empty")).toBeNull();
    expect(getSyncRequests()).toHaveLength(requestsBeforeDisable);
    expect(onSynced).not.toHaveBeenCalled();
  });

  it("latches viewOnly and shows refusal reason on 403 readonly_forbidden skill import", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValueOnce(
      jsonResponse(
        {
          error: {
            code: "readonly_forbidden",
            message: "Read-only mobile session",
          },
        },
        403,
      ),
    );
    useConnectionStore.setState({ viewOnly: false });
    try {
      render(
        <BotPinnedSkillsSection
          botId="bot-ro"
          skillsState={{ kind: "ready", botId: "bot-ro", skills: [] }}
          estopActive={false}
          onRefreshSkills={vi.fn()}
        />,
      );
      const fileInput = screen.getByTestId("bot-skill-zip-input") as HTMLInputElement;
      const file = new File([new Uint8Array([0x50, 0x4b, 0x05, 0x06])], "ro.zip", {
        type: "application/zip",
      });
      fireEvent.change(fileInput, { target: { files: [file] } });
      fireEvent.click(screen.getByTestId("bot-skill-import-btn"));

      await waitFor(() => {
        expect(screen.getByTestId("bot-skills-feedback").textContent).toContain(
          VIEW_ONLY_CHANGE_REASON,
        );
      });
      expect(useConnectionStore.getState().viewOnly).toBe(true);
      expect((screen.getByTestId("bot-skill-import-btn") as HTMLButtonElement).disabled).toBe(true);
    } finally {
      useConnectionStore.getState().resetHostConnection();
    }
  });

  it("installs a verified skill release with normalized SHA-256 and refreshes pinned skills", async () => {
    const validSha = "a".repeat(64);
    const fetchMock = vi.spyOn(globalThis, "fetch").mockResolvedValueOnce(
      jsonResponse(
        {
          ok: true,
          botId: "bot-rel",
          skillId: "qa-summary",
          version: "1.0.0",
          treeSha256: validSha,
        },
        201,
      ),
    );
    const onRefreshSkills = vi.fn(async () => {});
    const onMutationCompleted = vi.fn();

    render(
      <BotPinnedSkillsSection
        botId="bot-rel"
        skillsState={{ kind: "ready", botId: "bot-rel", skills: [] }}
        estopActive={false}
        onRefreshSkills={onRefreshSkills}
        onMutationCompleted={onMutationCompleted}
      />,
      { wrapper: makeQueryWrapper() },
    );

    fireEvent.change(screen.getByTestId("bot-skill-release-id-input"), {
      target: { value: "qa-summary" },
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
      target: { value: validSha.toUpperCase() },
    });
    fireEvent.click(screen.getByTestId("bot-skill-release-install-btn"));
    await waitFor(() => expect(onRefreshSkills).toHaveBeenCalledWith("bot-rel"));
    expect(onMutationCompleted).toHaveBeenCalledWith("bot-rel");
    expect(fetchMock).toHaveBeenCalledWith(
      expect.stringContaining("/api/bots/bot-rel/skills/install-release"),
      expect.objectContaining({
        method: "POST",
        body: JSON.stringify({
          id: "qa-summary",
          version: "1.0.0",
          expectedTreeSha256: validSha,
        }),
      }),
    );
  });

  it("fails closed on malformed 2xx release payloads, surfaces 409 refusals, and locks when viewOnly", async () => {
    const validSha = "b".repeat(64);
    vi.spyOn(globalThis, "fetch")
      .mockResolvedValueOnce(jsonResponse({ ok: false, botId: "bot-rel" }, 201))
      .mockResolvedValueOnce(jsonResponse({}, 201))
      .mockResolvedValueOnce(jsonResponse({ skillId: 123 }, 200))
      .mockResolvedValueOnce(new Response("not-json", { status: 200 }))
      .mockResolvedValueOnce(
        jsonResponse({ error: { code: "tree_sha256_mismatch", message: "Digest mismatch" } }, 409),
      );

    await expect(
      installBotSkillRelease("bot-rel", {
        id: "qa-summary",
        version: "1.0.0",
        expectedTreeSha256: validSha,
      }),
    ).resolves.toEqual({
      ok: false,
      status: 201,
      code: "invalid_release_response",
      message: "Invalid verified skill release response from server.",
    });

    await expect(
      installBotSkillRelease("bot-rel", {
        id: "qa-summary",
        version: "1.0.0",
        expectedTreeSha256: validSha,
      }),
    ).resolves.toEqual({
      ok: false,
      status: 201,
      code: "invalid_release_response",
      message: "Invalid verified skill release response from server.",
    });

    await expect(
      installBotSkillRelease("bot-rel", {
        id: "qa-summary",
        version: "1.0.0",
        expectedTreeSha256: validSha,
      }),
    ).resolves.toEqual({
      ok: false,
      status: 200,
      code: "invalid_release_response",
      message: "Invalid verified skill release response from server.",
    });

    await expect(
      installBotSkillRelease("bot-rel", {
        id: "qa-summary",
        version: "1.0.0",
        expectedTreeSha256: validSha,
      }),
    ).resolves.toEqual({
      ok: false,
      status: 200,
      code: "invalid_release_response",
      message: "Invalid verified skill release response from server.",
    });

    await expect(
      installBotSkillRelease("bot-rel", {
        id: "qa-summary",
        version: "1.0.0",
        expectedTreeSha256: validSha,
      }),
    ).resolves.toEqual({
      ok: false,
      status: 409,
      code: "tree_sha256_mismatch",
      message: "Digest mismatch",
    });

    useConnectionStore.setState({ viewOnly: true });
    try {
      render(
        <BotPinnedSkillsSection
          botId="bot-rel"
          skillsState={{ kind: "ready", botId: "bot-rel", skills: [] }}
          estopActive={false}
          onRefreshSkills={vi.fn()}
        />,
        { wrapper: makeQueryWrapper() },
      );
      expect(screen.getByTestId("bot-skill-release-id-input").hasAttribute("disabled")).toBe(true);
      expect(screen.getByTestId("bot-skill-release-install-btn").hasAttribute("disabled")).toBe(
        true,
      );
    } finally {
      useConnectionStore.getState().resetHostConnection();
    }
  });
});
