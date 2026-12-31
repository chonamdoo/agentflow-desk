import type { Session, Snapshot } from "@codeden/contracts";
import { screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { CommandPalette } from "@/components/shell/command-palette";
import { ThreadHeader } from "@/components/thread/thread-header";
import { ApiRequestError, createFetcher } from "@/lib/api/http";
import {
  captureArchiveConnectionGuard,
  hasArchiveAuthContextChanged,
  hasArchiveServerSwitched,
  httpOrchestrationApi,
  httpSessionConflictApi,
  isArchiveServerIdentityCertain,
} from "@/lib/api/http-orchestration";
import { createMockClient } from "@/lib/api/mock";
import { sessions as fixtureSessions } from "@/lib/api/mock/fixtures/sessions";
import { foldDigest, useProjectStatus } from "@/lib/orchestration";
import { activeSessions, isWorkSession } from "@/lib/session-filter";
import { useComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { useUiStore } from "@/stores/ui";
import { renderWithClient } from "./utils";

const digest = [
  '<codeden_status scope="all projects" at="2026-11-07T10:00:00.000Z">',
  "## demo (p1)",
  "Running: none",
  "</codeden_status>",
].join("\n");
/** A PM message notice quoting several paragraphs, as the server renders it. */
const pmUpdates = [
  "Updates since your last turn:",
  '- (pm.message) [demo] Update from the PM of demo · "The picker session asked the user a question in the inbox.',
  "",
  "My recommendation: say yes if the user wants it. It's small and fits the same PR.",
  "",
  "I've told the session to carry on meanwhile, so the question isn't blocking it.\"",
].join("\n");
const userText =
  "In demo, the sidebar cuts off details when it is narrow.\n\nAlso, how does archiving work?";
const tagged = (list: string) => `<codeden_updates>\n${list}\n</codeden_updates>`;

describe("foldDigest", () => {
  it("ends a delimited updates block at its closing tag, whatever the notices contain", () => {
    const folded = foldDigest(`${digest}\n\n${tagged(pmUpdates)}\n\n${userText}`);
    expect(folded.updates).toBe(pmUpdates);
    expect(folded.text).toBe(userText);
    // Quotes and blank lines in the sender's own text do not matter either.
    const quoted = 'Reply "yes"\n\nThen "carry on';
    expect(foldDigest(`${digest}\n\n${tagged(pmUpdates)}\n\n${quoted}`).text).toBe(quoted);
  });
});

describe("http orchestration api", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("calls the orchestration, conflict and session routes", async () => {
    const calls: { url: string; method: string; body: unknown }[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init: RequestInit) => {
        calls.push({
          url,
          method: init.method ?? "GET",
          body: init.body && JSON.parse(String(init.body)),
        });
        const json = url.endsWith("/messages")
          ? { sessionId: "s-orch", status: "sent" }
          : url.includes("/conflicts?")
            ? []
            : {};
        return new Response(JSON.stringify(json), { status: 200 });
      }),
    );
    const http = createFetcher("http://127.0.0.1:1", () => {});
    const orchestration = httpOrchestrationApi(http);
    await orchestration.send("orchestrator", null, { text: "hi" });
    await orchestration.send("pm", "p1", { text: "hey" }, "steer");
    await httpSessionConflictApi(http).listConflicts({ projectId: "p1" });
    await waitFor(() => expect(calls).toHaveLength(3));
    expect(calls.map((c) => [c.method, c.url])).toEqual([
      ["POST", "http://127.0.0.1:1/api/orchestration/orchestrator/messages"],
      ["POST", "http://127.0.0.1:1/api/orchestration/projects/p1/pm/messages"],
      ["GET", "http://127.0.0.1:1/api/conflicts?projectId=p1"],
    ]);
    expect(calls[1]?.body).toEqual({
      input: { text: "hey" },
      whenBusy: "steer",
      clientMessageId: expect.any(String),
    });
  });

  it("normalizes unsupported archive worktree status only when server and session identity match, without exposing Zod JSON", async () => {
    const baseSession = fixtureSessions[0];
    if (!baseSession) throw new Error("expected fixture session");
    const archivedSession: Session = {
      ...baseSession,
      archivedAt: "2026-12-31T01:00:00.000Z",
    };
    const prevConnection = useConnectionStore.getState();
    try {
      useConnectionStore.setState({
        auth: "ok",
        hostInstanceId: "host-a",
        accountScope: "acct-a",
        hostOriginExpired: false,
      });

      vi.stubGlobal(
        "fetch",
        vi.fn(
          async () =>
            new Response(
              JSON.stringify({
                session: archivedSession,
                worktree: { status: "deferred_gc", message: "Cleanup queued" },
              }),
              { status: 200 },
            ),
        ),
      );
      const http = createFetcher("http://127.0.0.1:1", () => {});
      const normalized = await httpSessionConflictApi(http).archiveSession(archivedSession.id);
      expect(normalized.session.id).toBe(archivedSession.id);
      expect(normalized.worktree).toEqual({
        status: "unknown",
        reason: null,
        message: "Cleanup queued",
        unpushed: null,
      });

      vi.stubGlobal(
        "fetch",
        vi.fn(
          async () =>
            new Response(
              JSON.stringify({
                session: { ...archivedSession, id: "different-session" },
                worktree: { status: "deferred_gc", message: null },
              }),
              { status: 200 },
            ),
        ),
      );
      await expect(
        httpSessionConflictApi(http).archiveSession(archivedSession.id),
      ).rejects.toMatchObject({
        code: "archive_response_invalid",
      });

      vi.stubGlobal(
        "fetch",
        vi.fn(
          async () =>
            new Response(
              JSON.stringify({
                session: { ...archivedSession, archivedAt: null },
                worktree: { status: "deferred_gc", message: null },
              }),
              { status: 200 },
            ),
        ),
      );
      let unconfirmedErr: unknown;
      try {
        await httpSessionConflictApi(http).archiveSession(archivedSession.id);
      } catch (err) {
        unconfirmedErr = err;
      }
      expect(unconfirmedErr).toBeInstanceOf(ApiRequestError);
      expect((unconfirmedErr as ApiRequestError).code).toBe("archive_response_invalid");
      expect((unconfirmedErr as ApiRequestError).message).not.toContain("invalid_value");

      vi.stubGlobal(
        "fetch",
        vi.fn(async () => {
          useConnectionStore.setState({ hostInstanceId: "host-b" });
          return new Response(
            JSON.stringify({
              session: archivedSession,
              worktree: { status: "deferred_gc", message: null },
            }),
            { status: 200 },
          );
        }),
      );
      await expect(
        httpSessionConflictApi(http).archiveSession(archivedSession.id),
      ).rejects.toMatchObject({
        code: "archive_server_switched",
      });

      useConnectionStore.setState({
        auth: "ok",
        hostInstanceId: "host-a",
        accountScope: "acct-a",
        hostOriginExpired: false,
      });
      vi.stubGlobal(
        "fetch",
        vi.fn(
          async () =>
            new Response(
              JSON.stringify({ error: { code: "unauthorized", message: "Sign in required" } }),
              { status: 401 },
            ),
        ),
      );
      await expect(
        httpSessionConflictApi(http).archiveSession(archivedSession.id),
      ).rejects.toMatchObject({
        status: 401,
        code: "unauthorized",
      });

      useConnectionStore.setState({
        auth: "ok",
        hostInstanceId: "host-a",
        accountScope: "acct-a",
        hostOriginExpired: false,
      });
      vi.stubGlobal(
        "fetch",
        vi.fn(async () => new Response("{truncated", { status: 200 })),
      );
      await expect(
        httpSessionConflictApi(http).archiveSession(archivedSession.id),
      ).rejects.toMatchObject({
        code: "archive_response_interrupted",
      });
    } finally {
      useConnectionStore.setState({
        auth: prevConnection.auth,
        hostInstanceId: prevConnection.hostInstanceId,
        accountScope: prevConnection.accountScope,
        draftScope: prevConnection.draftScope,
        checkingDrafts: prevConnection.checkingDrafts,
        hostOriginExpired: prevConnection.hostOriginExpired,
        viewOnly: prevConnection.viewOnly,
        viewOnlyPeriod: prevConnection.viewOnlyPeriod,
        connectionPeriod: prevConnection.connectionPeriod,
      });
    }
  });

  it("distinguishes same-server draft verification from real server switches during archive responses", async () => {
    const baseSession = fixtureSessions[0];
    if (!baseSession) throw new Error("expected fixture session");
    const archivedSession: Session = {
      ...baseSession,
      archivedAt: "2026-12-31T01:00:00.000Z",
    };
    const sameScope = {
      origin: "http://127.0.0.1:1",
      hostEnvironmentId: "env-a",
      accountScope: "acct-a",
      deviceId: "dev-a",
    };
    const prevConnection = useConnectionStore.getState();
    const prevEpoch = useComposerDraftAuthEpoch.getState();
    const resetSameServer = () => {
      useComposerDraftAuthEpoch.setState(prevEpoch);
      useConnectionStore.setState({
        auth: "ok",
        hostInstanceId: "host-a",
        accountScope: "acct-a",
        draftScope: sameScope,
        checkingDrafts: false,
        hostOriginExpired: false,
        viewOnly: false,
        viewOnlyPeriod: 0,
        connectionPeriod: 0,
      });
    };
    try {
      const http = createFetcher("http://127.0.0.1:1", () => {});

      resetSameServer();
      const guard = captureArchiveConnectionGuard();
      expect(hasArchiveServerSwitched(guard)).toBe(false);
      expect(isArchiveServerIdentityCertain(guard)).toBe(true);

      useConnectionStore.setState({
        draftScope: null,
        checkingDrafts: true,
        connectionPeriod: 1,
      });
      expect(hasArchiveServerSwitched(guard)).toBe(false);
      expect(isArchiveServerIdentityCertain(guard)).toBe(false);
      expect(hasArchiveAuthContextChanged(guard, 403)).toBe(false);

      useConnectionStore.setState({
        draftScope: sameScope,
        checkingDrafts: false,
      });
      expect(hasArchiveServerSwitched(guard)).toBe(false);
      expect(isArchiveServerIdentityCertain(guard)).toBe(true);

      useConnectionStore.setState({
        draftScope: { ...sameScope, origin: "http://127.0.0.1:2" },
        checkingDrafts: false,
      });
      expect(hasArchiveServerSwitched(guard)).toBe(true);
      expect(isArchiveServerIdentityCertain(guard)).toBe(false);

      resetSameServer();
      const accountGuard = captureArchiveConnectionGuard();
      useConnectionStore.setState({ accountScope: "acct-b" });
      expect(hasArchiveServerSwitched(accountGuard)).toBe(true);
      expect(isArchiveServerIdentityCertain(accountGuard)).toBe(false);

      resetSameServer();
      const epochGuard = captureArchiveConnectionGuard();
      useComposerDraftAuthEpoch.setState(prevEpoch + 1);
      expect(hasArchiveServerSwitched(epochGuard)).toBe(true);
      expect(isArchiveServerIdentityCertain(epochGuard)).toBe(false);

      resetSameServer();
      vi.stubGlobal(
        "fetch",
        vi.fn(async () => {
          useConnectionStore.setState({
            draftScope: null,
            checkingDrafts: true,
            connectionPeriod: 1,
          });
          return new Response(
            JSON.stringify({
              session: archivedSession,
              worktree: { status: "removed", message: null },
            }),
            { status: 200 },
          );
        }),
      );
      await expect(
        httpSessionConflictApi(http).archiveSession(archivedSession.id),
      ).rejects.toMatchObject({
        code: "archive_response_interrupted",
      });

      resetSameServer();
      vi.stubGlobal(
        "fetch",
        vi.fn(async () => {
          useConnectionStore.setState({
            draftScope: null,
            checkingDrafts: true,
            connectionPeriod: 1,
          });
          return new Response(
            JSON.stringify({ error: { code: "unauthorized", message: "Sign in required" } }),
            { status: 401 },
          );
        }),
      );
      await expect(
        httpSessionConflictApi(http).archiveSession(archivedSession.id),
      ).rejects.toMatchObject({
        status: 401,
        code: "unauthorized",
      });

      resetSameServer();
      vi.stubGlobal(
        "fetch",
        vi.fn(async () => {
          useConnectionStore.setState({
            draftScope: null,
            checkingDrafts: true,
            connectionPeriod: 1,
          });
          return new Response(
            JSON.stringify({ error: { code: "readonly_forbidden", message: "View only" } }),
            { status: 403 },
          );
        }),
      );
      await expect(
        httpSessionConflictApi(http).archiveSession(archivedSession.id),
      ).rejects.toMatchObject({
        status: 403,
        code: "readonly_forbidden",
      });

      resetSameServer();
      vi.stubGlobal(
        "fetch",
        vi.fn(async () => {
          useConnectionStore.setState({
            draftScope: { ...sameScope, origin: "http://127.0.0.1:2" },
            checkingDrafts: false,
          });
          return new Response(
            JSON.stringify({ error: { code: "readonly_forbidden", message: "View only" } }),
            { status: 403 },
          );
        }),
      );
      await expect(
        httpSessionConflictApi(http).archiveSession(archivedSession.id),
      ).rejects.toMatchObject({
        code: "archive_server_switched",
      });
    } finally {
      useComposerDraftAuthEpoch.setState(prevEpoch);
      useConnectionStore.setState({
        auth: prevConnection.auth,
        hostInstanceId: prevConnection.hostInstanceId,
        accountScope: prevConnection.accountScope,
        draftScope: prevConnection.draftScope,
        checkingDrafts: prevConnection.checkingDrafts,
        hostOriginExpired: prevConnection.hostOriginExpired,
        viewOnly: prevConnection.viewOnly,
        viewOnlyPeriod: prevConnection.viewOnlyPeriod,
        connectionPeriod: prevConnection.connectionPeriod,
      });
    }
  });
});

function makeSession(overrides: Partial<Session>): Session {
  return {
    id: "s-worker-1",
    projectId: "p1",
    role: "worker",
    status: "running",
    provider: "unknown-local-llm",
    title: "나눠 맡긴 작업 세션",
    purpose: "Implement worker feature",
    workKey: "work:task-1",
    autonomy: "supervised",
    startedBy: { kind: "pm" },
    cwd: "/tmp/demo",
    createdAt: "2026-12-26T00:00:00.000Z",
    updatedAt: "2026-12-26T00:00:00.000Z",
    archivedAt: null,
    ...overrides,
  } as Session;
}

function WorkerProbe({ session }: { session: Session }) {
  const { work } = useProjectStatus("p1");
  return (
    <div>
      <ul data-testid="active-work">
        {work.map((item) => (
          <li key={item.id}>{item.purpose}</li>
        ))}
      </ul>
      <ThreadHeader session={session} running />
      <CommandPalette />
    </div>
  );
}

describe("worker sessions (#2807)", () => {
  afterEach(() => {
    useLocaleStore.getState().setLanguage("en");
    useUiStore.getState().setPaletteOpen(false);
  });

  it("treats worker as a work session while keeping project session lists agent-only", () => {
    const worker = makeSession({ id: "w1", role: "worker" });
    const agent = makeSession({ id: "a1", role: "agent" });
    const pm = makeSession({ id: "pm1", role: "pm" });
    const orch = makeSession({ id: "o1", role: "orchestrator" });
    expect(isWorkSession(worker)).toBe(true);
    expect(isWorkSession(agent)).toBe(true);
    expect(isWorkSession(pm)).toBe(false);
    expect(isWorkSession(orch)).toBe(false);
    expect(activeSessions([worker, agent, pm], "p1").map((s) => s.id)).toEqual(["a1"]);
  });

  it("includes running worker sessions in project status work list, command palette, and shows StatusDot in ThreadHeader", async () => {
    useLocaleStore.getState().setLanguage("ko");
    const worker = makeSession({ id: "w-live", role: "worker", status: "running" });
    const baseClient = createMockClient();
    const baseSnap = await baseClient.getSnapshot();
    const client = {
      ...baseClient,
      getSnapshot: async (): Promise<Snapshot> => ({
        ...baseSnap,
        sessions: [...baseSnap.sessions, worker],
        projects: baseSnap.projects.some((p) => p.id === "p1")
          ? baseSnap.projects
          : [{ ...baseSnap.projects[0], id: "p1", name: "Demo" } as Snapshot["projects"][number]],
      }),
      orchestration: {
        ...baseClient.orchestration,
        projectStatus: async () => ({
          project: baseSnap.projects[0] as Snapshot["projects"][number],
          sessions: [],
        }),
      },
    };

    useUiStore.getState().setPaletteOpen(true);
    renderWithClient(<WorkerProbe session={worker} />, client, { withRouter: true });

    await waitFor(() =>
      expect(screen.getByTestId("active-work").textContent).toContain(worker.purpose),
    );
    expect(document.querySelector('[data-role="worker"]')).toBeNull();
    expect(await screen.findByText(worker.title ?? "", { selector: "span" })).toBeTruthy();
  });
});
