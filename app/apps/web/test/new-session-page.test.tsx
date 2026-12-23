import type { StartSessionResponse } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ApiRequestError, ClientProvider } from "@/lib/api";
import type { CodeDenClient } from "@/lib/api/client";
import { classifyStartSessionError } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { NewSessionPage } from "@/routes/new-session";
import { getDraft, newSessionDraftKey, useComposerStore } from "@/stores/composer";
import { useNewSessionStore } from "@/stores/new-session";
import { renderWithClient } from "./utils";

const PROJECT = "p-storefront";
const KEY = newSessionDraftKey(PROJECT);
const PNG_B64 =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
const pastedImage = {
  type: "image",
  mediaType: "image/png",
  name: "image.png",
  source: { type: "base64", data: PNG_B64 },
};

function pasteImage(target: HTMLElement) {
  const bytes = Uint8Array.from(atob(PNG_B64), (c) => c.charCodeAt(0));
  const file = new File([bytes], "image.png", { type: "image/png" });
  fireEvent.paste(target, { clipboardData: { files: [file] } });
}

type Start = CodeDenClient["startSession"];

/** A start that matched running work with the same key (not persisted: no `conflictId`). */
const conflict: StartSessionResponse = {
  status: "conflict",
  existing: [
    {
      kind: "session",
      id: "s-old",
      sessionId: "s-old",
      projectId: PROJECT,
      startedBy: { kind: "user" },
      purpose: "Hold the work key",
      workKey: "issue:9",
      scope: { projectId: PROJECT },
      progress: null,
      status: "running",
      startedAt: "2026-11-12T10:00:00.000Z",
    },
  ],
};

function clientWith(startSession: Start): CodeDenClient {
  return { ...createMockClient(), startSession };
}

async function openDraft(client: CodeDenClient) {
  renderWithClient(<NewSessionPage projectId={PROJECT} />, client, { withRouter: true });
  await screen.findByTestId("new-session");
  return screen.getByRole("combobox", { name: "Message" }) as HTMLTextAreaElement;
}

beforeEach(() => {
  localStorage.clear();
  useComposerStore.setState({ drafts: {} });
  useNewSessionStore.setState({ drafts: {}, firstMessages: {} });
});

describe("the New session draft", () => {
  it("starts the session with the text, a pasted image and the work key, then becomes it", async () => {
    const start = vi.fn<Start>(async () => ({ status: "started", sessionId: "s-new" }));
    useNewSessionStore.getState().setWorkKey(PROJECT, "  issue:9 ");
    const box = await openDraft(clientWith(start));
    expect(screen.getByRole("button", { name: "Attach files" })).toBeTruthy();
    expect(screen.getByTestId("work-key-chip").textContent).toBe("issue:9");

    fireEvent.change(box, { target: { value: "Add a README section" } });
    pasteImage(box);
    await screen.findByRole("button", { name: "Remove image.png" });
    // Typing creates nothing: the session starts with the first send.
    expect(start).not.toHaveBeenCalled();

    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(start).toHaveBeenCalledTimes(1));
    const request = start.mock.calls[0]?.[0];
    expect(request).toMatchObject({
      projectId: PROJECT,
      input: { text: "Add a README section", attachments: [pastedImage] },
      workKey: "issue:9",
    });
    expect(request?.provider).toEqual(expect.any(String));

    // The first message waits for the session view; the draft is gone.
    await waitFor(() =>
      expect(useNewSessionStore.getState().firstMessages["s-new"]).toEqual(request?.input),
    );
    expect(getDraft(useComposerStore.getState(), KEY)).toEqual({ text: "", attachments: [] });
    expect(useNewSessionStore.getState().drafts[PROJECT]).toBeUndefined();
  });

  it("shows a duplicate-work conflict above the composer and keeps the draft", async () => {
    const box = await openDraft(clientWith(vi.fn<Start>(async () => conflict)));
    fireEvent.change(box, { target: { value: "Do the same thing again" } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));

    const card = await screen.findByTestId("conflict-card");
    expect(card.textContent).toContain("Hold the work key");
    expect(card.textContent).toContain("Do the same thing again");
    expect(box.value).toBe("Do the same thing again");
    expect(useNewSessionStore.getState().firstMessages).toEqual({});
  });

  it("keeps the text and the attachments when the start fails", async () => {
    const start = vi.fn<Start>(async () => {
      throw new Error("Runner offline");
    });
    const box = await openDraft(clientWith(start));
    fireEvent.change(box, { target: { value: "Fix the flaky test" } });
    pasteImage(box);
    await screen.findByRole("button", { name: "Remove image.png" });

    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(start).toHaveBeenCalledTimes(1));
    await waitFor(() =>
      expect((screen.getByRole("button", { name: "Send" }) as HTMLButtonElement).disabled).toBe(
        false,
      ),
    );
    expect(box.value).toBe("Fix the flaky test");
    expect(getDraft(useComposerStore.getState(), KEY).attachments).toHaveLength(1);
  });

  it("distinguishes 409 headroom_changed, 400 invalid_headroom_selection, and 409 account_selection_required while preserving draft, attachments, and work key", async () => {
    expect(classifyStartSessionError(new ApiRequestError(409, "headroom_changed", "changed"))).toBe(
      "headroom_changed",
    );
    expect(
      classifyStartSessionError(new ApiRequestError(400, "invalid_headroom_selection", "invalid")),
    ).toBe("invalid_headroom_selection");
    expect(
      classifyStartSessionError(new ApiRequestError(409, "account_selection_required", "select")),
    ).toBe("account_selection_required");
    expect(
      classifyStartSessionError(new ApiRequestError(409, "other_conflict", "other")),
    ).toBeNull();

    const start = vi.fn<Start>(async () => {
      throw new ApiRequestError(
        409,
        "account_selection_required",
        "Multiple accounts are configured",
      );
    });
    useNewSessionStore.getState().setWorkKey(PROJECT, "issue:2417");
    const box = await openDraft(clientWith(start));
    fireEvent.change(box, { target: { value: "Keep task after 409 account selection" } });
    pasteImage(box);
    await screen.findByRole("button", { name: "Remove image.png" });

    fireEvent.keyDown(box, { key: "Enter" });
    const notice = await screen.findByTestId("new-session-start-notice");
    expect(notice.getAttribute("data-notice-kind")).toBe("account_selection_required");
    expect(screen.queryByTestId("conflict-card")).toBeNull();
    expect(box.value).toBe("Keep task after 409 account selection");
    expect(getDraft(useComposerStore.getState(), KEY).attachments).toHaveLength(1);
    expect(useNewSessionStore.getState().drafts[PROJECT]?.workKey).toBe("issue:2417");
  });

  it("clears applied headroomSelection when clicking a policy alternative button", async () => {
    const nowIso = new Date().toISOString();
    const measuredIso = new Date(Date.now() - 10_000).toISOString();
    const resetIso = new Date(Date.now() + 72 * 3_600_000).toISOString();
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockResolvedValue(
      new Response(
        JSON.stringify({
          windows: [],
          warnPercent: 85,
          billing: { claude: "subscription", codex: "subscription" },
          headroom: {
            state: "recommended",
            evaluatedAt: nowIso,
            recommendedProvider: "codex",
            candidates: [
              {
                provider: "codex",
                eligibility: "eligible",
                reason: null,
                limitingWindowId: "weekly",
                limitingRemainingPercent: 75,
                limitingResetsAt: resetIso,
                limitingUsedPercentAt: measuredIso,
                earliestResetsAt: resetIso,
                authGeneration: 1,
                validity: "fresh",
              },
              {
                provider: "claude",
                eligibility: "eligible",
                reason: null,
                limitingWindowId: "5h",
                limitingRemainingPercent: 25,
                limitingResetsAt: resetIso,
                limitingUsedPercentAt: measuredIso,
                earliestResetsAt: resetIso,
                authGeneration: 1,
                validity: "fresh",
              },
            ],
          },
        }),
        { status: 200 },
      ),
    );
    try {
      const start = vi.fn<Start>(async () => ({ status: "started", sessionId: "s-policy" }));
      const base = createMockClient();
      const client: CodeDenClient = {
        ...base,
        kind: "http",
        startSession: start,
        sessionPolicy: {
          evaluate: vi.fn(async (req) =>
            req.provider === "codex"
              ? {
                  allowed: false,
                  code: "model_not_allowed",
                  reason: "Not allowed",
                  effectiveAutonomy: null,
                }
              : { allowed: true, code: null, reason: null, effectiveAutonomy: null },
          ),
          candidates: vi.fn(async () => [
            { provider: "claude", model: "claude-sonnet-5-5", account: "default" },
          ]),
        },
      };
      const box = await openDraft(client);
      fireEvent.click(screen.getByTestId("compare-headroom-btn"));
      fireEvent.click(await screen.findByTestId("headroom-apply-btn"));
      expect(screen.getByTestId("headroom-applied-badge")).toBeTruthy();

      const policyBanner = await screen.findByTestId("draft-policy");
      const candidateBtn = await within(policyBanner).findByRole("button", {
        name: /claude · claude-sonnet-5-5 · default/,
      });
      fireEvent.click(candidateBtn);

      await waitFor(() => expect(screen.queryByTestId("headroom-applied-badge")).toBeNull());
      await waitFor(() => expect(screen.queryByTestId("draft-policy")).toBeNull());
      fireEvent.change(box, { target: { value: "Start after policy alternative" } });
      fireEvent.keyDown(box, { key: "Enter" });
      await waitFor(() => expect(start).toHaveBeenCalledTimes(1));
      expect(start.mock.calls[0]?.[0]?.provider).toBe("claude");
      expect(start.mock.calls[0]?.[0]?.headroomSelection).toBeUndefined();
    } finally {
      fetchSpy.mockRestore();
    }
  });

  it("runs in the project folder of a project that isn't a git repository (#408)", async () => {
    const start = vi.fn<Start>(async () => ({ status: "started", sessionId: "s-new" }));
    const base = clientWith(start);
    const box = await openDraft({
      ...base,
      getSnapshot: async () => {
        const snapshot = await base.getSnapshot();
        const projects = snapshot.projects.map((p) =>
          p.id === PROJECT ? { ...p, isGitRepo: false } : p,
        );
        return { ...snapshot, projects };
      },
    });
    const trigger = await screen.findByRole("button", { name: "Workspace" });
    expect(trigger.textContent).toBe("Project folder");
    expect(screen.getByTestId("new-session").textContent).toContain("isn't a git repository");

    fireEvent.keyDown(trigger, { key: "Enter" });
    const folder = await screen.findByRole("menuitem", { name: /Project folder/ });
    expect(screen.queryByRole("menuitem", { name: /New worktree/ })).toBeNull();
    expect(folder.textContent).toContain("C:\\Code\\storefront");
    fireEvent.keyDown(folder, { key: "Escape" });

    fireEvent.change(box, { target: { value: "Hey" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(start).toHaveBeenCalledTimes(1));
    expect(start.mock.calls[0]?.[0]).toMatchObject({ workspace: { mode: "repo_root" } });
  });

  it("defaults a git project to the local project folder without exposing a dead worktree option", async () => {
    const start = vi.fn<Start>(async () => ({ status: "started", sessionId: "s-new" }));
    const box = await openDraft(clientWith(start));
    const trigger = await screen.findByRole("button", { name: "Workspace" });
    expect(trigger.textContent).toBe("Project folder");
    expect(screen.getByTestId("new-session").textContent).toContain(
      "directly in the project folder",
    );
    fireEvent.change(box, { target: { value: "Hey" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(start).toHaveBeenCalledTimes(1));
    expect(start.mock.calls[0]?.[0]).toMatchObject({ workspace: { mode: "repo_root" } });
  });

  it("lists the project's `/` commands for the draft's provider before the session exists", async () => {
    const base = createMockClient();
    const list = vi.fn<CodeDenClient["listProjectSlashCommands"]>(async () => [
      { name: "release", description: "Cut a release", kind: "command" },
    ]);
    const box = await openDraft({ ...base, listProjectSlashCommands: list });
    fireEvent.change(box, { target: { value: "/rel" } });
    expect(await screen.findByText("/release")).toBeTruthy();
    expect(list).toHaveBeenCalledWith(PROJECT, expect.any(String));
  });

  it("displays all five pre-flight dimensions before sending", async () => {
    await openDraft(createMockClient());
    const preflight = await screen.findByTestId("new-session-preflight");
    expect(preflight.querySelector('[data-preflight="location"]')?.textContent).toContain(
      "Project folder",
    );
    expect(preflight.querySelector('[data-preflight="model"]')).not.toBeNull();
    expect(preflight.querySelector('[data-preflight="permission"]')).not.toBeNull();
    expect(preflight.querySelector('[data-preflight="plan"]')).not.toBeNull();
    expect(preflight.querySelector('[data-preflight="checks"]')).not.toBeNull();
  });
});

/**
 * The draft inside a router with the project page behind it, as when New session is clicked on
 * project home: the draft becomes the session in place, so Back leads to the project page.
 */
function withCompletionChecks(client: CodeDenClient): CodeDenClient {
  return {
    ...client,
    getSnapshot: async () => ({
      ...(await client.getSnapshot()),
      capabilities: {
        schema: 1,
        items: { "sessions.completion_checks": { state: "available" } },
      },
    }),
  };
}

function answerSettings(status: number, body: unknown) {
  vi.stubGlobal(
    "fetch",
    vi.fn(
      async () =>
        new Response(JSON.stringify(body), {
          status,
          headers: { "content-type": "application/json" },
        }),
    ),
  );
}

const approvedChecks = {
  schema: 1,
  projectId: PROJECT,
  enabled: true,
  approval: { state: "approved", approvedHash: "a".repeat(64), approvedAt: null },
  current: {
    source: ".codeden/project.json",
    hash: "a".repeat(64),
    checks: [{ index: 0, command: "acme-verify --all", timeoutSec: 45 }],
  },
  unavailableReason: null,
  maxReturns: 3,
  duplicateHookNotice: false,
};

describe("the checks switch of the New session draft", () => {
  afterEach(() => vi.unstubAllGlobals());
  const toggle = () => screen.findByRole("button", { name: "Keep going until checks pass" });
  const chip = () => screen.getByTestId("new-session").querySelector('[data-preflight="checks"]');

  async function send(box: HTMLTextAreaElement, start: ReturnType<typeof vi.fn<Start>>) {
    fireEvent.change(box, { target: { value: "Go" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(start).toHaveBeenCalledTimes(1));
    return start.mock.calls[0]?.[0];
  }

  it("shows the server default and sends neither field while nothing is chosen", async () => {
    answerSettings(200, approvedChecks);
    const start = vi.fn<Start>(async () => ({ status: "started", sessionId: "s-new" }));
    const box = await openDraft(withCompletionChecks(clientWith(start)));
    expect((await toggle()).getAttribute("aria-pressed")).toBe("true");
    expect((await toggle()).textContent).toContain("×3");
    expect(chip()?.hasAttribute("data-active")).toBe(true);
    const request = await send(box, start);
    expect(request).not.toHaveProperty("untilChecksPass");
    expect(request).not.toHaveProperty("checkRounds");
  });

  it("says nothing about checks to someone who cannot read the approval", async () => {
    answerSettings(403, { error: { code: "owner_required", message: "owner_required" } });
    const start = vi.fn<Start>(async () => ({ status: "started", sessionId: "s-new" }));
    const box = await openDraft(withCompletionChecks(clientWith(start)));
    await waitFor(() => expect(chip()).toBeNull());
    expect(screen.queryByRole("button", { name: "Keep going until checks pass" })).toBeNull();
    expect(await send(box, start)).not.toHaveProperty("untilChecksPass");
  });
});

async function openDraftInHistory(client: CodeDenClient) {
  const root = createRootRoute({ component: Outlet });
  const project = createRoute({
    getParentRoute: () => root,
    path: "/projects/$projectId",
    component: () => <p>Project home</p>,
  });
  const draft = createRoute({
    getParentRoute: () => root,
    path: "/projects/$projectId/new",
    component: () => <NewSessionPage projectId={PROJECT} />,
  });
  const session = createRoute({
    getParentRoute: () => root,
    path: "/sessions/$sessionId",
    component: () => <p>Session view</p>,
  });
  const router = createRouter({
    routeTree: root.addChildren([project, draft, session]),
    history: createMemoryHistory({
      initialEntries: [`/projects/${PROJECT}`, `/projects/${PROJECT}/new`],
    }),
  });
  render(
    <ClientProvider client={client}>
      <QueryClientProvider client={new QueryClient()}>
        <TooltipProvider>
          <RouterProvider router={router} />
        </TooltipProvider>
      </QueryClientProvider>
    </ClientProvider>,
  );
  await screen.findByTestId("new-session");
  const box = screen.getByRole("combobox", { name: "Message" }) as HTMLTextAreaElement;
  return { router, box };
}

describe("the draft becoming its session (history)", () => {
  const pathname = (router: { state: { location: { pathname: string } } }) =>
    router.state.location.pathname;

  it("replaces the draft with the session on a direct start", async () => {
    const start = vi.fn<Start>(async () => ({ status: "started", sessionId: "s-new" }));
    const { router, box } = await openDraftInHistory(clientWith(start));
    fireEvent.change(box, { target: { value: "Write the docs" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(pathname(router)).toBe("/sessions/s-new"));

    act(() => router.history.back());
    await waitFor(() => expect(pathname(router)).toBe(`/projects/${PROJECT}`));
  });

  it("restores a late conflict and keeps a rewritten draft when Wait finishes after returning", async () => {
    const first = Promise.withResolvers<StartSessionResponse>();
    const wait = Promise.withResolvers<StartSessionResponse>();
    const start = vi.fn<Start>((req) => (req.conflict ? wait.promise : first.promise));
    const { router, box } = await openDraftInHistory(clientWith(start));
    const awayAndBack = async () => {
      act(() => router.history.back());
      await screen.findByText("Project home");
      act(() => router.history.forward());
      await screen.findByTestId("new-session");
      return screen.getByRole("combobox", { name: "Message" }) as HTMLTextAreaElement;
    };
    fireEvent.change(box, { target: { value: "Hold the work key" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(start).toHaveBeenCalledTimes(1));
    await awayAndBack();
    first.resolve(conflict);
    const card = await screen.findByTestId("conflict-card");
    fireEvent.click(within(card).getByRole("button", { name: "Wait" }));
    await waitFor(() => expect(start).toHaveBeenCalledTimes(2));
    const returned = await awayAndBack();
    const skip = within(await screen.findByTestId("conflict-card")).getByRole("button", {
      name: "Skip",
    });
    expect(skip.hasAttribute("disabled")).toBe(true);
    fireEvent.change(returned, { target: { value: "Another task" } });
    wait.resolve({ status: "queued", sessionId: "s-late", behind: ["s-old"] });
    await waitFor(() => expect(screen.queryByTestId("conflict-card")).toBeNull());
    expect(returned.value).toBe("Another task");
    expect(pathname(router)).toBe(`/projects/${PROJECT}/new`);
    expect(useNewSessionStore.getState().firstMessages["s-late"]?.text).toBe("Hold the work key");
    expect(start).toHaveBeenCalledTimes(2);
  });

  it("replaces the draft with the session when a conflict is resolved with Wait", async () => {
    const start = vi.fn<Start>(async (req) =>
      req.conflict ? { status: "queued", sessionId: "s-queued", behind: ["s-old"] } : conflict,
    );
    const { router, box } = await openDraftInHistory(clientWith(start));
    fireEvent.change(box, { target: { value: "Do the same thing again" } });
    fireEvent.keyDown(box, { key: "Enter" });

    const card = await screen.findByTestId("conflict-card");
    fireEvent.click(within(card).getByRole("button", { name: "Wait" }));
    await waitFor(() => expect(pathname(router)).toBe("/sessions/s-queued"));
    expect(start).toHaveBeenLastCalledWith(
      expect.objectContaining({ conflict: expect.objectContaining({ resolution: "wait" }) }),
    );
    // The draft is now that session: its first message waits for the view, the draft is gone.
    expect(useNewSessionStore.getState().firstMessages["s-queued"]).toMatchObject({
      text: "Do the same thing again",
    });
    expect(getDraft(useComposerStore.getState(), KEY).text).toBe("");

    // Back leads to where New session was opened, not to an emptied draft.
    act(() => router.history.back());
    await waitFor(() => expect(pathname(router)).toBe(`/projects/${PROJECT}`));
    expect(await screen.findByText("Project home")).toBeTruthy();
  });
});
