import { type AfPresetSummary, type AfProjectState, InboxItem } from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AfCardList } from "@/components/af/af-card-list";
import { buildBuiltinCompositionItems } from "@/components/af/af-composition-helpers";
import { AfInboxCard } from "@/components/af/af-inbox-card";
import type { CodeDenClient } from "@/lib/api/client";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { groupInbox, inboxCounts } from "@/lib/inbox";
import { PmPage } from "@/routes/pm";
import { setComposerText } from "./composer-test-helpers";
import { renderWithClient } from "./utils";

const project = "project-1";
const cliSuccess = { code: 0, stdout: "", stderr: "", timedOut: false };

async function snapshotResponse(state: AfProjectState, presets?: AfPresetSummary[]) {
  const snapshot = await createMockClient().getSnapshot();
  return {
    ...snapshot,
    providers: snapshot.runner.providers.map((entry) => ({
      id: entry.id,
      displayName: entry.displayName,
      enabled: true,
      capabilities: {
        afCodingDelegation: entry.id === "claude" || entry.id === "codex",
      },
    })),
    af: {
      projects: [state],
      cards: state.cards,
      runs: state.runs,
      ...(presets ? { presets } : {}),
    },
  };
}

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("M2 C20 UI components", () => {
  it("renders QUEUED and MERGED card states, capacity badge, and unlimited 0 display", async () => {
    const boundedSnapshot = await snapshotResponse({
      id: project,
      path: "/repos/project-1",
      capacity: { max_live_runs: 2, counted: 2 },
      prs: [
        {
          run: "run-merged",
          sha: "abcdef1234567890",
          url: "https://github.com/org/repo/pull/42",
          merged: true,
        },
      ],
      runs: [{ run: "run-merged", project, desired: "done", card_state: "MERGED" }],
      cards: [
        {
          key: "card:queued-1",
          origin: "card:queued-1",
          request_id: "req-q1",
          title: "Queued feature",
          card_state: "QUEUED",
        },
        {
          key: "card:merged-1",
          origin: "card:merged-1",
          run: "run-merged",
          title: "Merged feature",
          card_state: "MERGED",
        },
      ],
    });

    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(boundedSnapshot);
        return Response.json(cliSuccess);
      }),
    );

    const view = renderWithClient(
      <AfCardList projectId={project} />,
      createHttpClient("http://desk"),
    );

    const badge = await screen.findByTestId("af-capacity-badge");
    expect(badge.textContent).toContain("동시 실행: 2 / 2");
    expect(badge.textContent).toContain("대기 1");

    const queuedRow = within(screen.getByTestId("af-card-card:queued-1"));
    expect(queuedRow.getByTestId("af-card-state").textContent).toBe("QUEUED");
    expect(queuedRow.getByTestId("af-card-queued-note").textContent).toContain("2/2");
    expect(queuedRow.getByTestId("af-action-abort")).toBeTruthy();

    const mergedRow = within(screen.getByTestId("af-card-card:merged-1"));
    expect(mergedRow.getByTestId("af-card-state").textContent).toBe("MERGED");
    expect(mergedRow.getByTestId("af-card-pr-link").textContent).toContain("PR 머지됨");
    expect(mergedRow.getByTestId("af-card-pr-link").textContent).toContain("abcdef1");
    expect(mergedRow.getByTestId("af-action-restart")).toBeTruthy();
    expect(mergedRow.queryByTestId("af-action-merge")).toBeNull();

    view.unmount();

    const unlimitedSnapshot = await snapshotResponse({
      id: project,
      path: "/repos/project-1",
      capacity: { max_live_runs: 0, counted: 3 },
      runs: [],
      cards: [],
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => Response.json(unlimitedSnapshot)),
    );
    renderWithClient(<AfCardList projectId={project} />, createHttpClient("http://desk"));
    const unlimitedBadge = await screen.findByTestId("af-capacity-badge");
    expect(unlimitedBadge.textContent).toContain("동시 실행: 3 / 무제한");
  });

  it("sends exact expected sha from projection prs[] when clicking merge button on PR_OPEN", async () => {
    const expectedSha = "0123456789abcdef0123456789abcdef01234567";
    const snapshot = await snapshotResponse({
      id: project,
      path: "/repos/project-1",
      prs: [
        {
          run: "run-pr-open",
          sha: expectedSha,
          url: "https://github.com/org/repo/pull/99",
          merged: false,
        },
      ],
      runs: [
        { run: "run-pr-open", project, desired: "done", card_state: "PR_OPEN" },
        { run: "run-pr-missing", project, desired: "done", card_state: "PR_OPEN" },
      ],
      cards: [
        {
          key: "card:pr-open",
          origin: "card:pr-open",
          run: "run-pr-open",
          title: "Ready PR",
          card_state: "PR_OPEN",
        },
        {
          key: "card:pr-no-sha",
          origin: "card:pr-no-sha",
          run: "run-pr-missing",
          title: "PR without projection row",
          card_state: "PR_OPEN",
        },
      ],
    });

    const ops = vi.fn<(op: string, body: unknown) => void>();
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init: RequestInit) => {
        if (url.endsWith("/api/snapshot")) return Response.json(snapshot);
        if (url.includes("/api/af/compositions")) {
          return Response.json({
            project,
            kit: {
              version: "2.0.0-alpha.2",
              capabilities: ["afdesk/5"],
              supportsCustomWorkflows: true,
              differsFromMachine: false,
            },
            hasLiveRuns: false,
            activeRunCount: 0,
            builtins: buildBuiltinCompositionItems(),
            customs: [],
          });
        }
        const op = url.split("/").at(-1) ?? "";
        ops(op, JSON.parse(String(init.body)));
        return Response.json(cliSuccess);
      }),
    );

    renderWithClient(<AfCardList projectId={project} />, createHttpClient("http://desk"));

    const openRow = within(await screen.findByTestId("af-card-card:pr-open"));
    const mergeBtn = openRow.getByTestId("af-action-merge");
    expect(openRow.getByTestId("af-card-pr-link").getAttribute("href")).toBe(
      "https://github.com/org/repo/pull/99",
    );

    const missingRow = within(screen.getByTestId("af-card-card:pr-no-sha"));
    expect(missingRow.queryByTestId("af-action-merge")).toBeNull();

    fireEvent.click(mergeBtn);
    await waitFor(() => {
      expect(ops).toHaveBeenCalledWith("merge", {
        project,
        run: "run-pr-open",
        expect: expectedSha,
      });
    });
  });

  it.each([
    {
      answer: { code: null, stdout: "", stderr: "Timed out", timedOut: true },
      status: 504,
      unconfirmed: true,
    },
    { answer: { ...cliSuccess, code: 2, stderr: "sha_mismatch" }, status: 200, unconfirmed: false },
  ])("says a merge that ran out of time is unconfirmed: $status", async (reply) => {
    const snapshot = await snapshotResponse({
      id: project,
      path: "/repos/project-1",
      prs: [
        {
          run: "run-1",
          sha: "0123456789abcdef0123456789abcdef01234567",
          url: "https://github.com/org/repo/pull/99",
          merged: false,
        },
      ],
      runs: [{ run: "run-1", project, desired: "done", card_state: "PR_OPEN" }],
      cards: [
        { key: "card:1", origin: "card:1", run: "run-1", title: "PR", card_state: "PR_OPEN" },
      ],
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) =>
        url.endsWith("/api/af/merge")
          ? Response.json(reply.answer, { status: reply.status })
          : Response.json(snapshot),
      ),
    );
    const unconfirmed = vi.spyOn(toast, "warning");
    const failed = vi.spyOn(toast, "error");
    renderWithClient(<AfCardList projectId={project} />, createHttpClient("http://desk"));
    fireEvent.click(await screen.findByTestId("af-action-merge"));
    await waitFor(() =>
      expect(unconfirmed.mock.calls.length + failed.mock.calls.length).toBeGreaterThan(0),
    );
    expect(unconfirmed.mock.calls).toEqual(
      reply.unconfirmed ? [["Could not confirm whether it was merged"]] : [],
    );
    expect(failed).toHaveBeenCalledTimes(reply.unconfirmed ? 0 : 1);
  });

  it("shows presets in AfStartDialog and submits the selected preset name to /api/af/start", async () => {
    const presets: AfPresetSummary[] = [
      { name: "claude-deep", provider: "claude", model: "claude-opus-4-6", effort: "high" },
      { name: "codex-fast", provider: "codex", model: "gpt-5.4-mini", effort: "low" },
    ];
    const snapshot = await snapshotResponse(
      { id: project, path: "/repos/project-1", runs: [], cards: [] },
      presets,
    );
    const ops = vi.fn<(op: string, body: unknown) => void>();
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init: RequestInit) => {
        if (url.endsWith("/api/snapshot")) return Response.json(snapshot);
        if (url.includes("/api/af/compositions")) {
          return Response.json({
            project,
            kit: {
              version: "2.0.0-alpha.2",
              capabilities: ["afdesk/5"],
              supportsCustomWorkflows: true,
              differsFromMachine: false,
            },
            hasLiveRuns: false,
            activeRunCount: 0,
            builtins: buildBuiltinCompositionItems(),
            customs: [],
          });
        }
        const op = url.split("/").at(-1) ?? "";
        ops(op, JSON.parse(String(init.body)));
        return Response.json(cliSuccess);
      }),
    );

    renderWithClient(<AfCardList projectId={project} />, createHttpClient("http://desk"));
    fireEvent.click(await screen.findByTestId("af-action-new-task"));

    const dialog = await screen.findByTestId("af-start-dialog");
    const select = within(dialog).getByTestId<HTMLSelectElement>("af-task-provider-select");
    expect(within(select).getByRole("option", { name: /claude-deep/ })).toBeTruthy();
    expect(within(select).getByRole("option", { name: /codex-fast/ })).toBeTruthy();

    fireEvent.change(within(dialog).getByTestId("af-task-title-input"), {
      target: { value: "Preset task" },
    });
    fireEvent.change(within(dialog).getByTestId("af-task-desc-input"), {
      target: { value: "Implement feature with preset" },
    });
    fireEvent.change(select, { target: { value: "claude-deep" } });
    await waitFor(() =>
      expect(within(dialog).getByTestId<HTMLButtonElement>("af-start-dialog-submit").disabled).toBe(
        false,
      ),
    );
    fireEvent.click(within(dialog).getByTestId("af-start-dialog-submit"));

    await waitFor(() => {
      expect(ops).toHaveBeenCalledWith(
        "start",
        expect.objectContaining({
          project,
          title: "Preset task",
          task: "Implement feature with preset",
          provider: "claude-deep",
        }),
      );
    });
  });

  it("groups conflict inbox items under problems and renders overlapping file paths in AfInboxCard", async () => {
    const conflictItem = InboxItem.parse({
      id: `af:${project}:card-1:conflict`,
      kind: "conflict",
      status: "open",
      title: "Overlapping edits between run-1 and run-2",
      body: "Two live runs modified the same files.",
      projectId: project,
      sessionId: null,
      threadId: null,
      itemId: null,
      requestId: null,
      issue: null,
      pr: null,
      automationRunId: null,
      createdAt: "2026-11-24T00:00:00.000Z",
      updatedAt: "2026-11-24T00:00:00.000Z",
      resolvedAt: null,
      resolution: {
        af: {
          project,
          cardKey: "card-1",
          run: "run-1",
          overlappingRuns: ["run-2"],
          overlappingPaths: ["src/auth/login.ts", "src/routes/api.ts"],
        },
      },
    });

    const allGroups = groupInbox([conflictItem], "all");
    expect(allGroups).toHaveLength(1);
    expect(allGroups[0]?.id).toBe("conflict");
    expect(allGroups[0]?.title).toBe("File conflicts");

    const problemGroups = groupInbox([conflictItem], "problems");
    expect(problemGroups).toHaveLength(1);
    expect(problemGroups[0]?.items[0]?.id).toBe(conflictItem.id);
    expect(inboxCounts([conflictItem], 0).problems).toBe(1);
    expect(inboxCounts([conflictItem], 0).all).toBe(1);

    renderWithClient(<AfInboxCard item={conflictItem} />, createMockClient());
    const card = await screen.findByTestId(`af-inbox-entry-${conflictItem.id}`);
    expect(card.textContent).toContain("File conflict");
    const filesEl = within(card).getByTestId("af-inbox-conflict-files");
    expect(filesEl.textContent).toContain("src/auth/login.ts");
    expect(filesEl.textContent).toContain("src/routes/api.ts");
  });

  it("renders PmPage and sends messages to the project PM role chat", async () => {
    const baseClient = createMockClient();
    const send = vi.fn<CodeDenClient["orchestration"]["send"]>(async () => ({
      sessionId: "s-pm-1",
      status: "sent",
    }));
    const client: CodeDenClient = {
      ...baseClient,
      getSnapshot: async () => {
        const s = await baseClient.getSnapshot();
        return {
          ...s,
          sessions: s.sessions.filter((x) => x.role === "agent"),
          roleSessions: { orchestrator: null, pms: {} },
        };
      },
      orchestration: { ...baseClient.orchestration, send },
    };

    renderWithClient(<PmPage projectId="p-storefront" />, client);
    await screen.findByText("Storefront · Chat");

    const input = screen.getByRole("textbox", { name: "Message" });
    setComposerText(input, "Summarize running cards");
    fireEvent.keyDown(input, { key: "Enter" });

    await waitFor(() => {
      expect(send).toHaveBeenCalledWith(
        "pm",
        "p-storefront",
        {
          text: "Summarize running cards",
          attachments: [],
        },
        "queue",
        { clientMessageId: expect.any(String) },
      );
    });
  });
});
