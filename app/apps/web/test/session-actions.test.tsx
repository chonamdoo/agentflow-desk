import type { ArchiveSessionResponse, Session, Snapshot } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { announceInboxWorktreeRemovalResult } from "@/components/inbox/inbox-actions";
import { ArchivedSessionsList, SessionsList } from "@/components/project/lists";
import { ArchiveSessionDialog } from "@/components/shell/sidebar/archive-open-work-list";
import {
  type RowMenuAction,
  RowMenuButton,
  type RowMenuEntry,
  useRowMenu,
} from "@/components/shell/sidebar/row-menu";
import { sessionMenuEntries } from "@/components/shell/sidebar/session-menu";
import { ForkConfirmDialog } from "@/components/thread/fork-confirm-dialog";
import { forkableTurn } from "@/components/thread/fork-from-here";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider } from "@/lib/api";
import { ApiRequestError } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { sessions as fixtureSessions } from "@/lib/api/mock/fixtures/sessions";
import { compactBlocked, compactSupported } from "@/lib/compact-session";
import { t } from "@/lib/i18n";
import { sessionRecordKey, snapshotKey } from "@/lib/queries";
import {
  announceArchive,
  announceArchiveStatusUnknown,
  canPushFirst,
  canStop,
  forkBlocked,
  forkSupported,
  isDeletingSessionLocally,
  NOT_A_REPO_ACTION_REASON,
  type SessionActions,
  sessionLink,
  useForkSession,
  useSessionActions,
} from "@/lib/session-actions";
import { activeSessions, sessionCounts } from "@/lib/session-filter";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { useUiStore } from "@/stores/ui";
import { renderWithClient } from "./utils";

const toast = vi.hoisted(() =>
  Object.assign(vi.fn(), {
    success: vi.fn(),
    error: vi.fn(),
    warning: vi.fn(),
    loading: vi.fn(() => "loading-1"),
  }),
);
vi.mock("sonner", () => ({ toast }));

const session = (id: string) => {
  const found = fixtureSessions.find((s) => s.id === id);
  if (!found) throw new Error(`no fixture session ${id}`);
  return found;
};

/** Renders the hook and reports its actions. */
function Probe({ target, onActions }: { target: Session; onActions: (a: SessionActions) => void }) {
  onActions(useSessionActions(target));
  return (
    <>
      <span>ready</span>
      <ForkConfirmDialog />
    </>
  );
}

/** Renders `useForkSession` and reports its `fork`. */
function ForkProbe({
  target,
  onFork,
}: {
  target: Session;
  onFork: (fork: (turnId?: string) => void) => void;
}) {
  const actions = useForkSession(target);
  if (!actions.canFork) return null;
  onFork(actions.fork);
  return (
    <>
      <span>ready</span>
      <ForkConfirmDialog />
    </>
  );
}

/** Render `useSessionActions` for a session and hand back the latest actions. */
async function actionsFor(target: Session, client = createMockClient()) {
  let latest: SessionActions | undefined;
  const view = renderWithClient(
    <Probe
      target={target}
      onActions={(a) => {
        latest = a;
      }}
    />,
    client,
    { withRouter: true },
  );
  await screen.findByText("ready");
  if (!latest) throw new Error("not rendered");
  return {
    get actions() {
      if (!latest) throw new Error("not rendered");
      return latest;
    },
    client,
    queryClient: view.queryClient,
    unmount: view.unmount,
  };
}

function SessionMenuHarness({ entries }: { entries: RowMenuEntry[] }) {
  const menu = useRowMenu();
  return <RowMenuButton menu={menu} label="Session actions" entries={entries} />;
}

const labels = (entries: RowMenuEntry[]) => entries.map((e) => (e === "separator" ? "—" : e.label));
const action = (entries: RowMenuEntry[], label: string) =>
  entries.find((e): e is RowMenuAction => e !== "separator" && e.label === label);

describe("useSessionActions", () => {
  it("archives with an Undo that unarchives", async () => {
    toast.success.mockClear();
    const { actions, client } = await actionsFor(session("s-search"));
    const archive = vi.spyOn(client, "archiveSession");
    const unarchive = vi.spyOn(client, "unarchiveSession");
    actions.archive();
    await waitFor(() => expect(toast.success).toHaveBeenCalled());
    expect(archive).toHaveBeenCalledWith("s-search", { force: false });
    const [message, options] = toast.success.mock.calls[0] ?? [];
    expect(message).toBe("Session archived and its worktree removed");
    expect(options.action.label).toBe("Undo");
    options.action.onClick();
    await waitFor(() => expect(unarchive).toHaveBeenCalledWith("s-search"));
  });

  it("says when uncommitted changes were discarded", async () => {
    toast.success.mockClear();
    const client = createMockClient();
    vi.spyOn(client, "archiveSession").mockResolvedValueOnce({
      session: { ...session("s-deps"), archivedAt: new Date().toISOString() },
      worktree: { status: "removed", message: "Its uncommitted changes were discarded" },
    });
    const { actions } = await actionsFor(session("s-deps"), client);
    actions.archive();
    await waitFor(() => expect(toast.success).toHaveBeenCalled());
    const [message, options] = toast.success.mock.calls[0] ?? [];
    expect(message).toBe("Session archived and its worktree removed");
    expect(options.description).toBe("Its uncommitted changes were discarded");
  });

  it("offers Try again and Undo when the worktree couldn't be removed", async () => {
    toast.warning.mockClear();
    const client = createMockClient();
    const detail = `A file in the worktree is in use (${"node_modules/".repeat(20)}x.node).`;
    const failed: ArchiveSessionResponse = {
      session: { ...session("s-deps"), archivedAt: new Date().toISOString() },
      worktree: { status: "failed", message: detail },
    };
    const archive = vi
      .spyOn(client, "archiveSession")
      .mockResolvedValueOnce(failed)
      .mockResolvedValueOnce({ ...failed, worktree: { status: "removed", message: null } });
    const unarchive = vi.spyOn(client, "unarchiveSession");
    const { actions } = await actionsFor(session("s-deps"), client);
    actions.archive();
    await waitFor(() => expect(toast.warning).toHaveBeenCalled());
    const [message, options] = toast.warning.mock.calls[0] ?? [];
    expect(message).toBe("Session archived, but its worktree couldn't be removed yet");
    expect(options.description.length).toBeLessThanOrEqual(160);
    expect(options.description).toMatch(/^A file in the worktree is in use/);
    expect(options.action.label).toBe("Try again");
    expect(options.cancel.label).toBe("Undo");
    options.action.onClick();
    await waitFor(() => expect(archive).toHaveBeenCalledTimes(2));
    expect(archive).toHaveBeenLastCalledWith("s-deps", { force: false });
    options.cancel.onClick();
    await waitFor(() => expect(unarchive).toHaveBeenCalledWith("s-deps"));
  });

  it("offers Review worktree removal and Undo when the worktree had changes without force archive", async () => {
    useLocaleStore.getState().setLanguage("en");
    useUiStore.getState().setWorktreeRemovalSessionId(null);
    toast.mockClear();
    const client = createMockClient();
    const kept: ArchiveSessionResponse = {
      session: { ...session("s-deps"), archivedAt: new Date().toISOString() },
      worktree: { status: "kept_changes", reason: "dirty_files", message: null },
    };
    const archive = vi.spyOn(client, "archiveSession").mockResolvedValueOnce(kept);
    const unarchive = vi.spyOn(client, "unarchiveSession");
    const { actions } = await actionsFor(session("s-deps"), client);
    actions.archive();
    await waitFor(() => expect(toast).toHaveBeenCalled());
    const [, options] = toast.mock.calls[0] ?? [];
    expect(options.action.label).toBe("Review worktree removal");
    expect(options.cancel.label).toBe("Undo");
    options.action.onClick();
    expect(useUiStore.getState().worktreeRemovalSessionId).toBe("s-deps");
    expect(archive).toHaveBeenCalledTimes(1);
    expect(archive).toHaveBeenCalledWith("s-deps", { force: false });
    options.cancel.onClick();
    await waitFor(() => expect(unarchive).toHaveBeenCalledWith("s-deps"));
    useUiStore.getState().setWorktreeRemovalSessionId(null);
  });

  it("announces skipped_external with preservation reason and never offers delete for unapproved repositories", () => {
    useLocaleStore.getState().setLanguage("en");
    toast.mockClear();
    const actions = {
      undo: vi.fn(),
      retry: vi.fn(),
      requestRemoval: vi.fn(),
      forceContainer: vi.fn(),
      push: vi.fn(),
    };
    announceArchive(
      {
        session: { ...session("s-deps"), archivedAt: new Date().toISOString() },
        worktree: {
          status: "skipped_external",
          reason: "external_origin",
          message: "External folder kept",
        },
      },
      actions,
    );
    const [extTitle, extOptions] = toast.mock.calls[0] ?? [];
    expect(extTitle).toBe("The externally registered folder was kept.");
    expect(extOptions.action.label).toBe("Review worktree removal");
    extOptions.action.onClick();
    expect(actions.requestRemoval).toHaveBeenCalledTimes(1);
    expect(actions.forceContainer).not.toHaveBeenCalled();

    toast.mockClear();
    announceArchive(
      {
        session: { ...session("s-deps"), archivedAt: new Date().toISOString() },
        worktree: {
          status: "skipped_external",
          reason: "unknown_origin",
          message: null,
        },
      },
      actions,
    );
    const [unkTitle, unkOptions] = toast.mock.calls[0] ?? [];
    expect(unkTitle).toBe("The folder was kept because its origin is unknown.");
    expect(unkOptions.action.label).toBe("Review worktree removal");

    toast.mockClear();
    announceArchive(
      {
        session: { ...session("s-deps"), archivedAt: new Date().toISOString() },
        worktree: {
          status: "skipped_external",
          reason: "unapproved_repository",
          message: null,
        },
      },
      actions,
    );
    const [safeTitle, safeOptions] = toast.mock.calls[0] ?? [];
    expect(safeTitle).toBe("The worktree folder was kept for safety.");
    expect(safeOptions.action.label).toBe("Undo");
    expect(safeOptions.cancel).toBeUndefined();

    toast.mockClear();
    announceArchive(
      {
        session: { ...session("s-deps"), archivedAt: new Date().toISOString() },
        worktree: {
          status: "kept_changes",
          reason: "open_terminal",
          message: null,
        },
      },
      actions,
    );
    const [termTitle, termOptions] = toast.mock.calls[0] ?? [];
    expect(termTitle).toBe("Close the open terminal and review again.");
    expect(termOptions.action.label).toBe("Review worktree removal");

    for (const nonRemovableReason of [
      "unsafe_worktree",
      "session_unarchived",
      "already_removed",
    ] as const) {
      toast.mockClear();
      announceArchive(
        {
          session: { ...session("s-deps"), archivedAt: new Date().toISOString() },
          worktree: {
            status: "kept_changes",
            reason: nonRemovableReason,
            message: null,
          },
        },
        actions,
      );
      const [, opts] = toast.mock.calls[0] ?? [];
      expect(opts.action.label).toBe("Undo");
      expect(opts.cancel).toBeUndefined();
    }
  });

  it("offers Push the branch first and Delete anyway for a container kept for unpushed commits", async () => {
    toast.warning.mockClear();
    const client = createMockClient();
    const unpushed = {
      current: "codeden/fix",
      uncommitted: 0,
      branches: [{ name: "codeden/fix", commits: 2 }],
      stashes: 0,
    };
    const kept: ArchiveSessionResponse = {
      session: { ...session("s-deps"), archivedAt: new Date().toISOString() },
      worktree: { status: "kept_changes", message: "kept", unpushed },
    };
    const removed = { ...kept, worktree: { status: "removed" as const, message: null } };
    const archive = vi
      .spyOn(client, "archiveSession")
      .mockResolvedValueOnce(kept)
      .mockResolvedValue(removed);
    const push = vi
      .spyOn(client, "gitPush")
      .mockResolvedValue({ remote: "origin", branch: "codeden/fix" });
    const { actions } = await actionsFor(session("s-deps"), client);
    actions.archive();
    await waitFor(() => expect(toast.warning).toHaveBeenCalled());
    const [title, options] = toast.warning.mock.calls[0] ?? [];
    expect(title).toMatch(/container was kept/);
    expect(options.description).toBe(
      "2 unpushed commits on codeden/fix. Delete anyway deletes this work for good.",
    );
    expect(options.action.label).toBe("Push the branch first");
    expect(options.cancel.label).toBe("Delete anyway");
    options.action.onClick();
    await waitFor(() => expect(push).toHaveBeenCalledWith("s-deps", { branch: "codeden/fix" }));
    await waitFor(() => expect(archive).toHaveBeenCalledTimes(2));
    expect(archive).toHaveBeenLastCalledWith("s-deps", { force: false });
    options.cancel.onClick();
    await waitFor(() => expect(archive).toHaveBeenLastCalledWith("s-deps", { force: true }));
  });

  it("offers Delete anyway and Undo when pushing the branch wouldn't save the work", () => {
    toast.warning.mockClear();
    const actions = {
      undo: vi.fn(),
      retry: vi.fn(),
      requestRemoval: vi.fn(),
      forceContainer: vi.fn(),
      push: vi.fn(),
    };
    announceArchive(
      {
        session: { ...session("s-deps"), archivedAt: new Date().toISOString() },
        worktree: {
          status: "kept_changes",
          message: "kept",
          unpushed: { current: "codeden/fix", uncommitted: 0, branches: [], stashes: 1 },
        },
      },
      actions,
    );
    const [, options] = toast.warning.mock.calls[0] ?? [];
    expect(options.description).toBe("1 stash. Delete anyway deletes this work for good.");
    expect(options.action.label).toBe("Delete anyway");
    expect(options.cancel.label).toBe("Undo");
    expect(canPushFirst({ current: null, uncommitted: 0, branches: [], stashes: 0 })).toBe(false);
  });

  it("renames with a trimmed title and ignores blank or unchanged ones", async () => {
    const client = createMockClient();
    const update = vi.spyOn(client, "updateSession");
    const target = session("s-search");
    const { actions } = await actionsFor(target, client);
    actions.rename("   ");
    actions.rename(target.title ?? target.purpose);
    expect(update).not.toHaveBeenCalled();
    actions.rename("  Search v2  ");
    await waitFor(() => expect(update).toHaveBeenCalledWith("s-search", { title: "Search v2" }));
  });

  it("offers Fork only where the provider can fork, and only once nothing is running", () => {
    const idle: Session = {
      ...session("s-search"),
      role: "agent",
      status: "idle",
      resumeToken: "claude-1",
      branch: "codeden/search",
    };
    const caps = (fork: boolean) =>
      ({ id: "claude", displayName: "Claude Code", models: [], capabilities: { fork } }) as never;
    expect(forkSupported(idle, caps(true))).toBe(true);
    expect(forkSupported(idle, caps(false))).toBe(false);
    expect(forkSupported(idle, undefined)).toBe(false);
    expect(forkSupported({ ...idle, role: "pm" }, caps(true))).toBe(false);

    expect(forkBlocked(idle)).toBeNull();
    expect(forkBlocked({ ...idle, status: "stopped" })).toBeNull();
    expect(forkBlocked({ ...idle, status: "running" })).toMatch(/running turn/);
    // Waiting on the user (an approval, a question or a plan to approve).
    expect(forkBlocked({ ...idle, status: "waiting" })).toMatch(/waiting on/);
    expect(forkBlocked({ ...idle, status: "starting" })).toMatch(/hasn't started/);
    expect(forkBlocked({ ...idle, resumeToken: null, branch: null })).toBeNull();
  });

  it("never forks in a project whose folder isn't a git repository, and says so first (#424)", () => {
    const idle: Session = {
      ...session("s-search"),
      role: "agent",
      status: "idle",
      resumeToken: "claude-1",
      branch: "codeden/search",
    };
    const notGit = { isGitRepo: false };
    expect(forkBlocked(idle, notGit)).toBe(NOT_A_REPO_ACTION_REASON);
    // A folder that isn't a repository won't change when the turn ends: that reason comes first.
    expect(forkBlocked({ ...idle, status: "running" }, notGit)).toBe(NOT_A_REPO_ACTION_REASON);
    expect(forkBlocked({ ...idle, status: "waiting" }, notGit)).toBe(NOT_A_REPO_ACTION_REASON);
    expect(forkBlocked({ ...idle, branch: null }, notGit)).toBe(NOT_A_REPO_ACTION_REASON);
    // A git project, or one not loaded yet, is as before.
    expect(forkBlocked(idle, { isGitRepo: true })).toBeNull();
    expect(forkBlocked({ ...idle, status: "running" }, undefined)).toMatch(/running turn/);
  });

  it("lists Fork, Hand off and Review disabled with the reason in a non-git project (#424)", async () => {
    const base = createMockClient();
    const client = {
      ...base,
      getSnapshot: async () => {
        const snapshot = await base.getSnapshot();
        const projects = snapshot.projects.map((p) => ({ ...p, isGitRepo: false }));
        return { ...snapshot, projects };
      },
    };
    // A finished agent session that has a branch: in a git project all three could run.
    const target: Session = { ...session("s-search"), status: "idle", resumeToken: "codex-1" };
    let latest: SessionActions | undefined;
    renderWithClient(
      <Probe
        target={target}
        onActions={(a) => {
          latest = a;
        }}
      />,
      client,
      { withRouter: true },
    );
    await waitFor(() => expect(latest?.handoffBlocked).toBe(NOT_A_REPO_ACTION_REASON));
    expect(latest?.canFork).toBe(true);
    expect(latest?.forkBlocked).toBe(NOT_A_REPO_ACTION_REASON);
    expect(latest?.canHandoff).toBe(true);
    expect(latest?.canReview).toBe(true);
    expect(latest?.reviewBlocked).toBe(NOT_A_REPO_ACTION_REASON);
  });

  it("offers Compact now only where the provider can compact, and only between turns", () => {
    const idle: Session = { ...session("s-search"), status: "idle", resumeToken: "claude-1" };
    const caps = (compact?: boolean) => ({ capabilities: { compact } }) as never;
    expect(compactSupported(idle, caps(true))).toBe(true);
    expect(compactSupported(idle, caps(false))).toBe(false);
    expect(compactSupported(idle, caps())).toBe(false);
    expect(compactSupported(idle, undefined)).toBe(false);
    expect(compactSupported({ ...idle, archivedAt: "2026-11-15T10:00:00Z" }, caps(true))).toBe(
      false,
    );

    expect(compactBlocked(idle)).toBeNull();
    expect(compactBlocked({ ...idle, status: "stopped" })).toBeNull();
    expect(compactBlocked({ ...idle, status: "running" })).toBeNull();
    expect(compactBlocked({ ...idle, status: "queued" })).toBeNull();
    expect(compactBlocked({ ...idle, status: "waiting" })).toMatch(/waiting on/);
    expect(compactBlocked({ ...idle, status: "created" })).toMatch(/hasn't started/);
    expect(compactBlocked({ ...idle, status: "starting" })).toMatch(/hasn't started/);
    expect(compactBlocked({ ...idle, resumeToken: null })).toMatch(/No conversation/);
    expect(compactBlocked(idle, true)).toMatch(/checks to finish/);
  });

  it("forks through the client and opens the new session", async () => {
    toast.success.mockClear();
    const client = createMockClient();
    const fork = vi.spyOn(client, "forkSession");
    const view = await actionsFor(session("s-a11y"), client);
    await waitFor(() => expect(view.actions.canFork).toBe(true));
    view.actions.fork();
    fireEvent.click(await screen.findByText("Fork into new conversation", { selector: "button:enabled" }));
    await waitFor(() => expect(fork).toHaveBeenCalledWith("s-a11y"));
    expect(toast.loading).toHaveBeenCalledWith("Forking the session…");
    // The "Forking…" toast turns into the result.
    await waitFor(() =>
      expect(toast.success).toHaveBeenCalledWith(
        "Forked into a new session",
        expect.objectContaining({ id: "loading-1" }),
      ),
    );
  });

  it("forks from a turn, saying the copy ends with it", async () => {
    toast.success.mockClear();
    const client = createMockClient();
    const fork = vi.spyOn(client, "forkSession");
    let fromTurn: ((turnId?: string) => void) | undefined;
    renderWithClient(
      <ForkProbe
        target={session("s-a11y")}
        onFork={(f) => {
          fromTurn = f;
        }}
      />,
      client,
      { withRouter: true },
    );
    await screen.findByText("ready");
    fromTurn?.("turn-2");
    fireEvent.click(await screen.findByText("Fork into new conversation", { selector: "button:enabled" }));
    await waitFor(() => expect(fork).toHaveBeenCalledWith("s-a11y", { turnId: "turn-2" }));
    await waitFor(() =>
      expect(toast.success).toHaveBeenCalledWith(
        "Forked into a new session",
        expect.objectContaining({ description: expect.stringMatching(/after that turn/) }),
      ),
    );
  });

  it("offers Fork from here on root turns that are the latest or recorded a fork point", () => {
    const s = { ...session("s-search"), rootThreadId: "t-root" };
    const row = (patch: { threadId?: string; forkPoint?: string | null; latest?: boolean }) =>
      ({
        key: "end:u1",
        type: "turn-end",
        filesChanged: 0,
        durationMs: null,
        latest: patch.latest ?? false,
        turn: {
          id: "u1",
          threadId: patch.threadId ?? "t-root",
          status: "completed",
          startedAt: "2026-11-12T10:00:00.000Z",
          completedAt: "2026-11-12T10:01:00.000Z",
          error: null,
          forkPoint: patch.forkPoint ?? null,
        },
      }) as const;
    expect(forkableTurn(s, row({ forkPoint: "fp-1" }))).toBe(true);
    expect(forkableTurn(s, row({ latest: true }))).toBe(true);
    // An earlier turn without a fork point, and a subagent's turn, can't be forked from.
    expect(forkableTurn(s, row({}))).toBe(false);
    expect(forkableTurn(s, row({ threadId: "t-child", forkPoint: "fp-1" }))).toBe(false);
  });

  it("stops only sessions that are working or waiting", () => {
    expect(canStop({ status: "running" })).toBe(true);
    expect(canStop({ status: "waiting" })).toBe(true);
    expect(canStop({ status: "idle" })).toBe(false);
    expect(canStop({ status: "failed" })).toBe(false);
    expect(sessionLink("s 1", "http://127.0.0.1:4318")).toBe(
      "http://127.0.0.1:4318/sessions/s%201",
    );
  });
});

describe("session row menu", () => {
  const fake = (patch: Partial<SessionActions>): SessionActions => ({
    open: vi.fn(),
    rename: vi.fn(),
    copyLink: vi.fn(async () => {}),
    copyMarkdown: vi.fn(),
    downloadMarkdown: vi.fn(),
    copyJson: vi.fn(),
    downloadJson: vi.fn(),
    canMakeAutomation: true,
    makeAutomation: vi.fn(),
    canStop: false,
    stop: vi.fn(),
    archived: false,
    pinned: false,
    canPin: true,
    pinPending: false,
    togglePin: vi.fn(),
    archive: vi.fn(),
    unarchiveBlockedReason: null,
    unarchivePending: false,
    unarchive: vi.fn(),
    canDelete: false,
    deleteBlocked: null,
    deleting: false,
    deleteSession: vi.fn(async () => null),
    reviewWorktreeRemoval: vi.fn(),
    canFork: false,
    forkBlocked: null,
    fork: vi.fn(),
    canHandoff: false,
    handoffBlocked: null,
    handoff: vi.fn(),
    canReview: false,
    reviewBlocked: null,
    review: vi.fn(),
    ...patch,
  });

  it("lists Open, Pin, Rename, Copy link, the Markdown exports, Stop while working, then Archive", () => {
    expect(labels(sessionMenuEntries(fake({ canStop: true }), vi.fn()))).toEqual([
      "Open",
      "Pin",
      "Rename…",
      "—",
      "Copy link",
      "Export",
      "—",
      "Stop",
      "Archive",
    ]);
    expect(labels(sessionMenuEntries(fake({}), vi.fn()))).toEqual([
      "Open",
      "Pin",
      "Rename…",
      "—",
      "Copy link",
      "Export",
      "—",
      "Archive",
    ]);
    expect(labels(sessionMenuEntries(fake({ pinned: true }), vi.fn()))).toEqual([
      "Open",
      "Unpin",
      "Rename…",
      "—",
      "Copy link",
      "Export",
      "—",
      "Archive",
    ]);
  });

  it("copies and downloads the transcript as Markdown and JSON, saying secrets are redacted", () => {
    const actions = fake({});
    const entries = sessionMenuEntries(actions, vi.fn());
    const exportEntry = action(entries, "Export");
    const exportChildren = exportEntry?.children ?? [];
    action(exportChildren, "Copy as Markdown")?.onSelect();
    expect(actions.copyMarkdown).toHaveBeenCalled();
    action(exportChildren, "Download as Markdown")?.onSelect();
    expect(actions.downloadMarkdown).toHaveBeenCalled();
    action(exportChildren, "Copy as JSON")?.onSelect();
    expect(actions.copyJson).toHaveBeenCalled();
    action(exportChildren, "Download as JSON")?.onSelect();
    expect(actions.downloadJson).toHaveBeenCalled();
    expect(exportEntry?.hint).toBe("Secrets redacted");
    expect(action(exportChildren, "Copy as Markdown")?.hint).toBeUndefined();
    expect(action(exportChildren, "Download as Markdown")?.hint).toBeUndefined();
    expect(action(exportChildren, "Copy as JSON")?.hint).toBeUndefined();
    expect(action(exportChildren, "Download as JSON")?.hint).toBeUndefined();
  });

  it("opens the Export submenu with keyboard, selects an item with Enter, and closes with Escape", async () => {
    const actions = fake({});
    const entries = sessionMenuEntries(actions, vi.fn());
    renderWithClient(<SessionMenuHarness entries={entries} />);
    const trigger = screen.getByRole("button", { name: "Session actions" });
    trigger.focus();
    fireEvent.keyDown(trigger, { key: "Enter" });
    const exportItem = await screen.findByRole("menuitem", { name: "Export" });
    exportItem.focus();
    fireEvent.keyDown(exportItem, { key: "ArrowRight" });
    const copyMd = await screen.findByRole("menuitem", { name: "Copy as Markdown" });
    fireEvent.keyDown(copyMd, { key: "Enter" });
    expect(actions.copyMarkdown).toHaveBeenCalledTimes(1);

    fireEvent.keyDown(trigger, { key: "Enter" });
    const reopenedExport = await screen.findByRole("menuitem", { name: "Export" });
    reopenedExport.focus();
    fireEvent.keyDown(reopenedExport, { key: "ArrowRight" });
    const reopenedCopyMd = await screen.findByRole("menuitem", { name: "Copy as Markdown" });
    fireEvent.keyDown(reopenedCopyMd, { key: "Escape" });
    await waitFor(() =>
      expect(screen.queryByRole("menuitem", { name: "Copy as Markdown" })).toBeNull(),
    );
  });

  it("offers Unarchive for archived sessions and keeps focus for Rename", () => {
    const actions = fake({ archived: true });
    const rename = vi.fn();
    const entries = sessionMenuEntries(actions, rename);
    action(entries, "Unarchive")?.onSelect();
    expect(actions.unarchive).toHaveBeenCalled();
    expect(action(entries, "Archive")).toBeUndefined();
    expect(action(entries, "Rename…")?.keepFocus).toBe(true);
    action(entries, "Rename…")?.onSelect();
    expect(rename).toHaveBeenCalled();
  });

  it("adds Delete permanently only when supported and shows block reason when disabled", () => {
    const onDelete = vi.fn();
    const enabled = sessionMenuEntries(fake({ canDelete: true }), vi.fn(), onDelete);
    const deleteAction = action(enabled, "Delete permanently…");
    expect(deleteAction?.disabled).toBe(false);
    deleteAction?.onSelect();
    expect(onDelete).toHaveBeenCalledTimes(1);

    const blocked = sessionMenuEntries(
      fake({ canDelete: true, deleteBlocked: "보기만 권한에서는 변경할 수 없습니다." }),
      vi.fn(),
      onDelete,
    );
    const blockedAction = action(blocked, "Delete permanently…");
    expect(blockedAction?.disabled).toBe(true);
    expect(blockedAction?.hint).toBe("보기만 권한에서는 변경할 수 없습니다.");
  });

  it("shares the in-flight delete promise across rapid double clicks and clears local mark on failure", async () => {
    const client = createMockClient();
    let rejectDelete!: (err: Error) => void;
    const deleteSpy = vi.spyOn(client, "deleteSession").mockImplementation(
      () =>
        new Promise((_resolve, reject) => {
          rejectDelete = reject;
        }),
    );
    const { actions } = await actionsFor({ ...session("s-search"), status: "idle" }, client);
    const first = actions.deleteSession();
    const second = actions.deleteSession();
    expect(second).toBe(first);
    await waitFor(() => expect(deleteSpy).toHaveBeenCalledTimes(1));
    expect(isDeletingSessionLocally("s-search")).toBe(true);

    rejectDelete(new Error("delete refused"));
    const results = await Promise.all([first, second]);
    expect(results).toEqual(["delete refused", "delete refused"]);
    expect(isDeletingSessionLocally("s-search")).toBe(false);
  });

  it("pre-blocks delete for queued, starting, running, and waiting sessions with a busy reason", async () => {
    for (const status of ["queued", "starting", "running", "waiting"] as const) {
      const client = createMockClient();
      const deleteSpy = vi.spyOn(client, "deleteSession");
      const { actions, unmount } = await actionsFor({ ...session("s-search"), status }, client);
      expect(actions.deleteBlocked).toBe(
        "This conversation is still busy. Stop it first before deleting.",
      );
      expect(await actions.deleteSession()).toBe(actions.deleteBlocked);
      expect(deleteSpy).not.toHaveBeenCalled();
      unmount();
    }
    const { actions: idleActions } = await actionsFor({ ...session("s-search"), status: "idle" });
    expect(idleActions.deleteBlocked).toBeNull();
  });
});

describe("archived sessions", () => {
  const archivedAt = "2026-11-08T08:00:00.000Z";
  const list = fixtureSessions.map((s) =>
    s.id === "s-deps" || s.id === "s-a11y" ? { ...s, archivedAt } : s,
  );

  const archived = list.filter((s) => s.archivedAt);

  it("lists a project's active agent sessions and takes the archived count from the server", () => {
    const active = activeSessions(list, "p-storefront");
    expect(active.every((s) => !s.archivedAt && s.role === "agent")).toBe(true);
    expect(active.some((s) => s.id === "s-deps")).toBe(false);
    // The snapshot carries only the recent archived sessions (#323): the count is the server's.
    const counts = { "p-storefront": 40 };
    expect(
      sessionCounts({ sessions: list, archivedSessionCounts: counts }, "p-storefront"),
    ).toEqual({ active: active.length, archived: 40 });
    // Most recently updated first.
    const times = active.map((s) => Date.parse(s.updatedAt));
    expect(times).toEqual([...times].sort((a, b) => b - a));
  });

  it("pages the archived list from the server (#323)", async () => {
    const client = createMockClient();
    const [first, second] = archived;
    if (!first || !second) throw new Error("two archived fixture sessions expected");
    const listArchived = vi
      .spyOn(client, "listArchivedSessions")
      .mockImplementation(async (_projectId, query) =>
        query?.cursor === "c1"
          ? { sessions: [second], nextCursor: null }
          : { sessions: [first], nextCursor: "c1" },
      );
    renderWithClient(<ArchivedSessionsList projectId="p-storefront" />, client, {
      withRouter: true,
    });
    expect(await screen.findAllByRole("button", { name: /^Unarchive / })).toHaveLength(1);
    expect(listArchived).toHaveBeenCalledWith("p-storefront", {});

    fireEvent.click(screen.getByRole("button", { name: "Load more" }));
    await waitFor(() =>
      expect(screen.getAllByRole("button", { name: /^Unarchive / })).toHaveLength(2),
    );
    expect(listArchived).toHaveBeenLastCalledWith("p-storefront", { cursor: "c1" });
    expect(screen.queryByRole("button", { name: "Load more" })).toBeNull();
  });

  it("unarchives from the project's archived list", async () => {
    const client = createMockClient();
    const unarchive = vi.spyOn(client, "unarchiveSession");
    renderWithClient(<SessionsList sessions={archived} />, client, { withRouter: true });
    const buttons = await screen.findAllByRole("button", { name: /^Unarchive / });
    expect(buttons).toHaveLength(2);
    fireEvent.click(screen.getByRole("button", { name: /^Unarchive Dependency updates/ }));
    await waitFor(() => expect(unarchive).toHaveBeenCalledWith("s-deps"));

    const reviewBtn = screen.getByTestId("review-worktree-removal-s-deps");
    fireEvent.click(reviewBtn);
    expect(useUiStore.getState().worktreeRemovalSessionId).toBe("s-deps");
    useUiStore.getState().setWorktreeRemovalSessionId(null);
  });

  it("localizes archived list copy and keeps unarchive hidden on PM and orchestrator rows", async () => {
    useLocaleStore.getState().setLanguage("ko");
    try {
      const client = createMockClient();
      const base = archived[0];
      if (!base) throw new Error("archived fixture expected");
      const agentRow: Session = {
        ...base,
        id: "s-agent-arch",
        role: "agent",
        title: "일반 지난 작업",
      };
      const pmRow: Session = { ...base, id: "s-pm-arch", role: "pm", title: "PM 지난 대화" };
      const orchRow: Session = {
        ...base,
        id: "s-orch-arch",
        role: "orchestrator",
        title: "메인 지난 대화",
      };
      vi.spyOn(client, "listArchivedSessions").mockResolvedValue({
        sessions: [agentRow, pmRow, orchRow],
        nextCursor: null,
      });
      renderWithClient(<ArchivedSessionsList projectId="p-storefront" />, client, {
        withRouter: true,
      });
      expect(await screen.findByRole("link", { name: "열기 일반 지난 작업" })).toBeTruthy();
      expect(screen.getByRole("button", { name: "보관 해제 일반 지난 작업" })).toBeTruthy();
      expect(screen.getByRole("link", { name: "열기 PM 지난 대화" })).toBeTruthy();
      expect(screen.getByRole("link", { name: "열기 메인 지난 대화" })).toBeTruthy();
      expect(screen.queryByRole("button", { name: "보관 해제 PM 지난 대화" })).toBeNull();
      expect(screen.queryByRole("button", { name: "보관 해제 메인 지난 대화" })).toBeNull();
      expect(screen.getAllByText("읽기 전용")).toHaveLength(2);
    } finally {
      useLocaleStore.getState().setLanguage("en");
    }
  });

  it("clarifies that restoring a chat does not restore an already-removed folder and reports delete worktree status", async () => {
    useLocaleStore.getState().setLanguage("ko");
    toast.success.mockClear();
    try {
      const client = createMockClient();
      const removedSession: Session = {
        ...session("s-deps"),
        archivedAt: new Date().toISOString(),
        worktreePath: "/tmp/wt/removed",
        worktreeRemovedAt: new Date().toISOString(),
      };
      vi.spyOn(client, "unarchiveSession").mockResolvedValueOnce({
        ...removedSession,
        archivedAt: null,
      });
      const { actions } = await actionsFor(removedSession, client);
      actions.unarchive();
      await waitFor(() => expect(toast.success).toHaveBeenCalled());
      expect(toast.success).toHaveBeenLastCalledWith("대화를 사이드바에 복구했어요", {
        description: "이미 삭제한 작업 폴더는 복원되지 않아요.",
      });

      toast.success.mockClear();
      vi.spyOn(client, "deleteSession").mockResolvedValueOnce({
        ok: true,
        sessionId: removedSession.id,
        worktree: { removed: false, reason: "kept_on_delete", path: "/tmp/wt/removed" },
      });
      const err = await actions.deleteSession();
      expect(err).toBeNull();
      expect(toast.success).toHaveBeenLastCalledWith("대화를 삭제했어요", undefined);

      toast.success.mockClear();
      const stalePropSession: Session = {
        ...session("s-deps"),
        id: "s-delete-cached-removed",
        status: "idle",
        archivedAt: new Date().toISOString(),
        worktreePath: "/tmp/wt/cached-removed",
        worktreeRemovedAt: null,
      };
      const cachedRemovedClient = createMockClient();
      const cachedBaseSnap = await cachedRemovedClient.getSnapshot();
      const cachedRemovedSnap: Snapshot = {
        ...cachedBaseSnap,
        sessions: [
          ...cachedBaseSnap.sessions,
          { ...stalePropSession, worktreeRemovedAt: "2026-12-31T01:00:00.000Z" },
        ],
      };
      vi.spyOn(cachedRemovedClient, "getSnapshot").mockResolvedValue(cachedRemovedSnap);
      vi.spyOn(cachedRemovedClient, "deleteSession").mockResolvedValueOnce({
        ok: true,
        sessionId: stalePropSession.id,
        worktree: { removed: false, reason: "kept_on_delete", path: "/tmp/wt/cached-removed" },
      });
      const cachedView = await actionsFor(stalePropSession, cachedRemovedClient);
      cachedView.queryClient.setQueryData(snapshotKey, cachedRemovedSnap);
      cachedView.queryClient.setQueryData(sessionRecordKey(stalePropSession.id), {
        ...stalePropSession,
        worktreeRemovedAt: "2026-12-31T01:00:00.000Z",
      });
      expect(await cachedView.actions.deleteSession()).toBeNull();
      expect(toast.success).toHaveBeenLastCalledWith("대화를 삭제했어요", undefined);
      cachedView.unmount();

      toast.success.mockClear();
      const keptSession: Session = {
        ...session("s-deps"),
        id: "s-delete-kept",
        status: "idle",
        archivedAt: new Date().toISOString(),
        worktreePath: "/tmp/wt/kept",
        worktreeRemovedAt: null,
      };
      const keptClient = createMockClient();
      vi.spyOn(keptClient, "deleteSession").mockResolvedValueOnce({
        ok: true,
        sessionId: keptSession.id,
        worktree: { removed: false, reason: "kept_on_delete", path: "/tmp/wt/kept" },
      });
      const keptView = await actionsFor(keptSession, keptClient);
      expect(await keptView.actions.deleteSession()).toBeNull();
      expect(toast.success).toHaveBeenLastCalledWith("대화를 삭제했어요", {
        description: "작업 폴더는 디스크에 그대로 남겼어요.",
      });
      keptView.unmount();

      toast.success.mockClear();
      const removedOnDeleteClient = createMockClient();
      vi.spyOn(removedOnDeleteClient, "deleteSession").mockResolvedValueOnce({
        ok: true,
        sessionId: keptSession.id,
        worktree: { removed: true, reason: null, path: "/tmp/wt/kept" },
      });
      const removedOnDeleteView = await actionsFor(keptSession, removedOnDeleteClient);
      expect(await removedOnDeleteView.actions.deleteSession()).toBeNull();
      expect(toast.success).toHaveBeenLastCalledWith("대화를 삭제했어요", {
        description: "작업 폴더도 함께 정리했어요.",
      });
      removedOnDeleteView.unmount();
    } finally {
      useLocaleStore.getState().setLanguage("en");
    }
  });

  it("recovers already-archived session on response disconnect via re-fetch without resending and handles unknown cleanup outcome", async () => {
    const prevConnection = useConnectionStore.getState();
    useLocaleStore.getState().setLanguage("en");
    toast.mockClear();
    toast.success.mockClear();
    toast.warning.mockClear();
    toast.error.mockClear();
    try {
      useConnectionStore.setState({
        auth: "ok",
        hostInstanceId: "host-a",
        accountScope: "acct-a",
        hostOriginExpired: false,
        disconnected: false,
      });
      const target: Session = {
        ...session("s-deps"),
        archivedAt: null,
        worktreePath: "/tmp/wt/deps",
        worktreeRemovedAt: null,
      };
      const archivedOnServer: Session = {
        ...target,
        archivedAt: "2026-12-31T01:05:00.000Z",
      };
      const client = createMockClient();
      const archiveSpy = vi
        .spyOn(client, "archiveSession")
        .mockRejectedValueOnce(new ApiRequestError(0, "network", "Can't reach the Nara server"));
      const getSessionsSpy = vi
        .spyOn(client, "getSessions")
        .mockResolvedValueOnce([archivedOnServer]);

      const { actions } = await actionsFor(target, client);
      actions.archive();

      await waitFor(() => expect(toast.warning).toHaveBeenCalled());
      expect(archiveSpy).toHaveBeenCalledTimes(1);
      expect(getSessionsSpy).toHaveBeenCalledWith([target.id]);
      expect(toast.error).not.toHaveBeenCalled();
      expect(toast.warning).toHaveBeenLastCalledWith(
        "Session archived, but the work folder cleanup result could not be confirmed.",
        expect.objectContaining({
          action: expect.objectContaining({ label: "Undo" }),
        }),
      );
    } finally {
      useLocaleStore.getState().setLanguage("en");
      useConnectionStore.setState({
        auth: prevConnection.auth,
        hostInstanceId: prevConnection.hostInstanceId,
        accountScope: prevConnection.accountScope,
        hostOriginExpired: prevConnection.hostOriginExpired,
        disconnected: prevConnection.disconnected,
      });
    }
  });

  it("does not assert archived or failed when response and re-fetch both fail, and recovers on Check again without resending", async () => {
    const prevConnection = useConnectionStore.getState();
    useLocaleStore.getState().setLanguage("en");
    toast.mockClear();
    toast.success.mockClear();
    toast.warning.mockClear();
    toast.error.mockClear();
    try {
      useConnectionStore.setState({
        auth: "ok",
        hostInstanceId: "host-a",
        accountScope: "acct-a",
        hostOriginExpired: false,
        disconnected: false,
      });
      const target: Session = {
        ...session("s-deps"),
        archivedAt: null,
        worktreePath: "/tmp/wt/deps",
        worktreeRemovedAt: null,
      };
      const archivedRemoved: Session = {
        ...target,
        archivedAt: "2026-12-31T01:06:00.000Z",
        worktreeRemovedAt: "2026-12-31T01:06:01.000Z",
      };
      const client = createMockClient();
      const zodErr = new Error('[{"code":"invalid_value","path":["worktree","status"]}]');
      zodErr.name = "ZodError";
      const archiveSpy = vi.spyOn(client, "archiveSession").mockRejectedValueOnce(zodErr);
      const getSessionsSpy = vi
        .spyOn(client, "getSessions")
        .mockRejectedValueOnce(new ApiRequestError(0, "network", "offline"))
        .mockResolvedValueOnce([archivedRemoved]);
      const { actions } = await actionsFor(target, client);
      vi.spyOn(client, "getSnapshot").mockRejectedValueOnce(
        new ApiRequestError(0, "network", "offline"),
      );
      actions.archive();

      await waitFor(() => expect(toast.warning).toHaveBeenCalled());
      expect(archiveSpy).toHaveBeenCalledTimes(1);
      expect(toast.error).not.toHaveBeenCalled();
      expect(toast.success).not.toHaveBeenCalled();
      const [title, options] = toast.warning.mock.calls[0] ?? [];
      expect(title).toBe("Couldn't confirm whether the chat was archived");
      expect(options.description).not.toContain("invalid_value");
      expect(options.action.label).toBe("Check again");

      options.action.onClick();
      await waitFor(() => expect(toast.success).toHaveBeenCalled());
      expect(archiveSpy).toHaveBeenCalledTimes(1);
      expect(getSessionsSpy).toHaveBeenCalledTimes(2);
      expect(toast.success).toHaveBeenLastCalledWith(
        "Session archived and its worktree removed",
        expect.objectContaining({
          action: expect.objectContaining({ label: "Undo" }),
        }),
      );
    } finally {
      useLocaleStore.getState().setLanguage("en");
      useConnectionStore.setState({
        auth: prevConnection.auth,
        hostInstanceId: prevConnection.hostInstanceId,
        accountScope: prevConnection.accountScope,
        hostOriginExpired: prevConnection.hostOriginExpired,
        disconnected: prevConnection.disconnected,
      });
    }
  });

  it("distinguishes server switch from actual server rejection during archive", async () => {
    const prevConnection = useConnectionStore.getState();
    useLocaleStore.getState().setLanguage("en");
    toast.mockClear();
    toast.success.mockClear();
    toast.warning.mockClear();
    toast.error.mockClear();
    try {
      useConnectionStore.setState({
        auth: "ok",
        hostInstanceId: "host-a",
        accountScope: "acct-a",
        hostOriginExpired: false,
        disconnected: false,
      });
      const target: Session = { ...session("s-deps"), archivedAt: null };
      const client = createMockClient();
      const getSessionsSpy = vi.spyOn(client, "getSessions");
      const archiveSpy = vi
        .spyOn(client, "archiveSession")
        .mockImplementationOnce(async () => {
          useConnectionStore.setState({ hostInstanceId: "host-b" });
          return {
            session: { ...target, archivedAt: "2026-12-31T01:07:00.000Z" },
            worktree: { status: "unknown" as const, reason: null, message: null, unpushed: null },
          };
        })
        .mockRejectedValueOnce(new ApiRequestError(409, "turn_running", "A turn is running"));

      const { actions } = await actionsFor(target, client);
      actions.archive();

      await waitFor(() => expect(toast.warning).toHaveBeenCalled());
      expect(toast.warning).toHaveBeenLastCalledWith(
        "The connected server changed, so the archive result could not be confirmed.",
      );
      expect(toast.error).not.toHaveBeenCalled();
      expect(toast.success).not.toHaveBeenCalled();
      expect(getSessionsSpy).not.toHaveBeenCalled();

      toast.warning.mockClear();
      actions.archive();
      await waitFor(() => expect(toast.error).toHaveBeenCalled());
      expect(toast.error).toHaveBeenLastCalledWith("A turn is running");
      expect(toast.warning).not.toHaveBeenCalled();
      expect(getSessionsSpy).not.toHaveBeenCalled();
      expect(archiveSpy).toHaveBeenCalledTimes(2);
    } finally {
      useLocaleStore.getState().setLanguage("en");
      useConnectionStore.setState({
        auth: prevConnection.auth,
        hostInstanceId: prevConnection.hostInstanceId,
        accountScope: prevConnection.accountScope,
        hostOriginExpired: prevConnection.hostOriginExpired,
        disconnected: prevConnection.disconnected,
      });
    }
  });

  describe("archive recovery", () => {
    const sameScope = {
      origin: "http://127.0.0.1:4318",
      hostEnvironmentId: "env-a",
      accountScope: "acct-a",
      deviceId: "dev-a",
    };
    const target: Session = {
      ...session("s-deps"),
      archivedAt: null,
      worktreePath: "/tmp/wt/deps",
      worktreeRemovedAt: null,
    };
    const archivedRemoved: Session = {
      ...target,
      archivedAt: "2026-12-31T01:12:00.000Z",
      worktreeRemovedAt: "2026-12-31T01:12:01.000Z",
    };
    const checking = { draftScope: null, checkingDrafts: true, connectionPeriod: 1 };

    beforeEach(() => {
      const connection = useConnectionStore.getState();
      const locale = useLocaleStore.getState();
      useLocaleStore.getState().setLanguage("en");
      toast.mockClear();
      toast.success.mockClear();
      toast.warning.mockClear();
      toast.error.mockClear();
      useConnectionStore.setState({
        auth: "ok",
        hostInstanceId: "host-a",
        accountScope: "acct-a",
        draftScope: sameScope,
        checkingDrafts: false,
        hostOriginExpired: false,
        disconnected: false,
        connectionPeriod: 0,
      });
      return () => {
        useLocaleStore.setState(locale);
        useConnectionStore.setState(connection);
      };
    });

    it.each([true, false])(
      "verifies archive across draft checks when the origin is unchanged (%s)",
      async (sameOrigin) => {
        const client = createMockClient();
        const archive = vi.spyOn(client, "archiveSession").mockImplementationOnce(async () => {
          useConnectionStore.setState(checking);
          if (sameOrigin)
            throw new ApiRequestError(0, "archive_response_interrupted", "interrupted");
          return {
            session: archivedRemoved,
            worktree: { status: "removed" as const, message: null },
          };
        });
        const sessions = vi.spyOn(client, "getSessions").mockResolvedValue([archivedRemoved]);
        const snapshot = vi.spyOn(client, "getSnapshot");
        const { actions, unmount } = await actionsFor(target, client);
        snapshot.mockClear();
        actions.archive();
        for (const count of [1, 2]) {
          await waitFor(() => expect(toast.warning).toHaveBeenCalledTimes(count));
          expect(toast.warning).toHaveBeenLastCalledWith(
            "Couldn't confirm whether the chat was archived",
            expect.objectContaining({ action: expect.objectContaining({ label: "Check again" }) }),
          );
          expect(sessions).not.toHaveBeenCalled();
          expect(snapshot).not.toHaveBeenCalled();
          if (count === 2)
            useConnectionStore.setState({
              draftScope: sameOrigin
                ? sameScope
                : { ...sameScope, origin: "http://127.0.0.1:4319" },
              checkingDrafts: false,
            });
          toast.warning.mock.calls[count - 1]?.[1].action.onClick();
        }
        if (sameOrigin) {
          await waitFor(() => expect(toast.success).toHaveBeenCalledTimes(1));
          expect(toast.success).toHaveBeenLastCalledWith(
            "Session archived and its worktree removed",
            expect.objectContaining({ action: expect.objectContaining({ label: "Undo" }) }),
          );
          expect(sessions).toHaveBeenCalledTimes(1);
        } else {
          await waitFor(() =>
            expect(toast.warning).toHaveBeenLastCalledWith(
              "The connected server changed, so the archive result could not be confirmed.",
            ),
          );
          expect(sessions).not.toHaveBeenCalled();
          expect(toast.success).not.toHaveBeenCalled();
        }
        expect(archive).toHaveBeenCalledTimes(1);
        unmount();
      },
    );

    it.each([408, 500, 501])(
      "rechecks HTTP %i but not an explicit capability rejection",
      async (status) => {
        const client = createMockClient();
        const archiveSpy = vi
          .spyOn(client, "archiveSession")
          .mockRejectedValueOnce(
            new ApiRequestError(status, "internal_error", "Internal server error"),
          )
          .mockRejectedValueOnce(
            new ApiRequestError(503, "capability_unavailable", "Archive unavailable"),
          );
        const getSessionsSpy = vi
          .spyOn(client, "getSessions")
          .mockResolvedValueOnce([archivedRemoved]);

        const { actions, unmount } = await actionsFor(target, client);
        actions.archive();
        await waitFor(() => expect(toast.success).toHaveBeenCalledTimes(1));
        expect(getSessionsSpy).toHaveBeenCalledTimes(1);
        expect(toast.error).not.toHaveBeenCalled();

        actions.archive();
        await waitFor(() => expect(toast.error).toHaveBeenCalledTimes(1));
        expect(toast.error).toHaveBeenLastCalledWith("Archive unavailable");
        expect(getSessionsSpy).toHaveBeenCalledTimes(1);
        expect(archiveSpy).toHaveBeenCalledTimes(2);
        unmount();
      },
    );
    it("keeps the recheck action available while offline", () => {
      useConnectionStore.setState({ disconnected: true, hostOriginExpired: false });
      const onRecheck = vi.fn();
      announceArchiveStatusUnknown(onRecheck);
      expect(toast.warning).toHaveBeenCalledTimes(1);
      const [, options] = toast.warning.mock.calls[0] ?? [];

      const preventDefaultOffline = vi.fn();
      options.action.onClick({ preventDefault: preventDefaultOffline });
      expect(preventDefaultOffline).toHaveBeenCalledTimes(1);
      expect(toast.error).toHaveBeenCalledTimes(1);
      expect(onRecheck).not.toHaveBeenCalled();

      expect(() => options.action.onClick()).not.toThrow();
      expect(toast.error).toHaveBeenCalledTimes(2);
      expect(onRecheck).not.toHaveBeenCalled();

      useConnectionStore.setState({ disconnected: false });
      const preventDefaultOnline = vi.fn();
      options.action.onClick({ preventDefault: preventDefaultOnline });
      expect(preventDefaultOnline).not.toHaveBeenCalled();
      expect(onRecheck).toHaveBeenCalledTimes(1);

      options.action.onClick();
      expect(onRecheck).toHaveBeenCalledTimes(1);
    });
    it.each([true, false])(
      "only redirects if the archived chat is still open (moved %s)",
      async (moved) => {
        const client = createMockClient();
        const baseSnap = await client.getSnapshot();
        const target: Session = {
          ...session("s-deps"),
          id: "s-deferred-nav",
          projectId: "p-storefront",
          status: "idle",
          archivedAt: null,
          worktreePath: "/tmp/wt/deferred-nav",
          worktreeRemovedAt: null,
        };
        const archivedTarget: Session = {
          ...target,
          archivedAt: "2026-12-31T01:20:00.000Z",
          worktreeRemovedAt: "2026-12-31T01:20:01.000Z",
        };
        const snapWithTarget: Snapshot = { ...baseSnap, sessions: [...baseSnap.sessions, target] };
        vi.spyOn(client, "getSessionWorkTasks").mockResolvedValue(null);
        vi.spyOn(client, "archiveSession").mockRejectedValueOnce(
          new ApiRequestError(0, "network", "Can't reach the Nara server"),
        );
        vi.spyOn(client, "getSessions")
          .mockRejectedValueOnce(new ApiRequestError(0, "network", "offline"))
          .mockResolvedValueOnce([archivedTarget]);

        const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
        queryClient.setQueryData(snapshotKey, snapWithTarget);
        const router = createRouter({
          routeTree: createRootRoute({
            component: () => (
              <ArchiveSessionDialog
                sessionId={target.id}
                projectId={target.projectId}
                title={target.title ?? target.purpose}
                session={target}
                active
                open
                onOpenChange={() => undefined}
              />
            ),
          }),
          history: createMemoryHistory({ initialEntries: [`/sessions/${target.id}`] }),
        });
        const view = render(
          <ClientProvider client={client}>
            <QueryClientProvider client={queryClient}>
              <TooltipProvider>
                <RouterProvider router={router} />
              </TooltipProvider>
            </QueryClientProvider>
          </ClientProvider>,
        );

        const confirmBtn = (await screen.findByTestId(
          "confirm-task-delete-btn",
        )) as HTMLButtonElement;
        await waitFor(() => expect(confirmBtn.disabled).toBe(false));
        vi.spyOn(client, "getSnapshot")
          .mockRejectedValueOnce(new ApiRequestError(0, "network", "offline"))
          .mockResolvedValue(snapWithTarget);
        fireEvent.click(confirmBtn);
        await waitFor(() => expect(toast.warning).toHaveBeenCalledTimes(1));

        if (moved) {
          await act(async () => {
            await router.navigate({ to: "/sessions/s-other-chat" as never });
          });
          expect(router.state.location.pathname).toBe("/sessions/s-other-chat");
        }
        toast.warning.mock.calls[0]?.[1].action.onClick();
        await waitFor(() => expect(toast.success).toHaveBeenCalledTimes(1));
        await waitFor(() =>
          expect(router.state.location.pathname).toBe(
            moved ? "/sessions/s-other-chat" : "/projects/p-storefront",
          ),
        );
        view.unmount();
      },
    );
    it("handles inbox worktree cleanup status none as a legitimate outcome instead of outcomeUnknown", () => {
      const baseSession: Session = {
        ...session("s-deps"),
        archivedAt: "2026-12-31T01:25:00.000Z",
      };
      const commonActions = {
        sessionId: baseSession.id,
        translate: t,
        lang: "en" as const,
        onForceDelete: vi.fn(),
        onReviewRemoval: vi.fn(),
      };

      announceInboxWorktreeRemovalResult(
        {
          session: baseSession,
          worktree: { status: "none", reason: "already_removed", message: null, unpushed: null },
        },
        commonActions,
      );
      expect(toast.success).toHaveBeenLastCalledWith("This worktree has already been removed.", {
        description: undefined,
      });
      expect(toast.warning).not.toHaveBeenCalled();

      toast.success.mockClear();
      announceInboxWorktreeRemovalResult(
        {
          session: baseSession,
          worktree: { status: "none", reason: null, message: null, unpushed: null },
        },
        commonActions,
      );
      expect(toast.success).toHaveBeenLastCalledWith("No work folder to remove.", {
        description: undefined,
      });
      expect(toast.warning).not.toHaveBeenCalled();

      announceInboxWorktreeRemovalResult(
        {
          session: baseSession,
          worktree: { status: "unknown", reason: null, message: null, unpushed: null },
        },
        commonActions,
      );
      expect(toast.warning).toHaveBeenLastCalledWith(
        "Session archived, but the work folder cleanup result could not be confirmed.",
        { description: undefined },
      );
    });
  });
});
