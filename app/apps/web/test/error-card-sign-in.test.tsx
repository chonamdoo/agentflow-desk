import type { ItemOf, SetupCheck } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { toast } from "sonner";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { SetupFixDialogHost as Host } from "@/components/setup/fix-dialog";
import { ErrorCard } from "@/components/thread/cards/simple-cards";
import { TimelineRowView } from "@/components/thread/timeline-row";
import { applyAgentEvent, emptyTranscript } from "@/lib/transcript/reducer";
import { buildTimeline } from "@/lib/transcript/timeline";

const live = vi.hoisted(() => ({
  setupCalls: 0,
  killed: 0,
  check: null as unknown,
  loginCommand: vi.fn(),
  recheck: vi.fn(),
  sent: vi.fn(),
  snapshot: vi.fn(),
  workspace: vi.fn(),
  probe: vi.fn(),
  accountId: null as string | null,
}));

const claudeCheck = (overrides: Partial<SetupCheck>): SetupCheck =>
  ({
    id: "claude",
    label: "Claude Code",
    state: "missing",
    installed: true,
    version: "2.1.300",
    executablePath: "/bin/claude",
    loggedIn: false,
    authMethod: null,
    account: null,
    loginExpiresAt: null,
    message: "Claude Code 로그인이 필요합니다",
    fix: { kind: "login", command: "claude login" },
    durationMs: 1,
    ...overrides,
  }) as SetupCheck;

vi.mock("@/lib/api", () => ({
  isMockMode: false,
  useClient: () => ({
    sendMessage: live.sent,
    loginCommand: live.loginCommand,
    getSessionSnapshot: live.snapshot,
    getSnapshot: live.workspace,
    providerAccounts: { probe: live.probe },
  }),
}));
vi.mock("@/components/on-demand", async () => {
  const { useEffect } = await import("react");
  return {
    TerminalView: ({ command }: { command?: string }) => {
      useEffect(
        () => () => {
          live.killed += 1;
        },
        [],
      );
      return <div data-testid="terminal-command">{command}</div>;
    },
  };
});
vi.mock("@/lib/queries", () => ({
  useProjectArchived: () => false,
  useSession: () => ({
    id: "s1",
    provider: "claude",
    role: "agent",
    projectId: "p1",
    accountId: live.accountId,
  }),
  useSetupStatus: () => {
    live.setupCalls += 1;
    return { data: { checks: [live.check] } };
  },
  useRecheckSetup: () => ({ mutate: live.recheck }),
  useSnapshotData: (_select: unknown, fallback: unknown) => fallback,
}));

const errorItem = (code: string, retryable: boolean): ItemOf<"error"> =>
  ({
    id: `e-${code}`,
    kind: "error",
    error: { code, message: `failed: ${code}`, retryable },
  }) as ItemOf<"error">;

function Harness({
  client,
  code,
  retryable,
  showCard = true,
}: {
  client: QueryClient;
  code: string;
  retryable: boolean;
  showCard?: boolean;
}) {
  return (
    <QueryClientProvider client={client}>
      {showCard && <ErrorCard item={errorItem(code, retryable)} sessionId="s1" retryTurnId="t1" />}
      <Host />
    </QueryClientProvider>
  );
}

function renderCard(code: string, retryable: boolean) {
  live.setupCalls = 0;
  return render(<Harness client={new QueryClient()} code={code} retryable={retryable} />);
}

vi.mock("@/components/usage/session-cost", () => ({ useTurnCostText: () => null }));
vi.mock("sonner", () => ({ toast: { error: vi.fn() } }));

const input = { text: "recover", attachments: [{ type: "file", path: "work.txt" }] };
const failedTurn = {
  id: "t1",
  threadId: "r",
  status: "failed",
  startedAt: 42,
  error: { code: "auth_required" },
};
function original() {
  return {
    session: {
      id: "s1",
      role: "agent",
      provider: "claude",
      projectId: "p1",
      rootThreadId: "r",
      accountId: live.accountId,
    },
    turns: [failedTurn],
    items: [{ turnId: "t1", item: { kind: "user_message", input } }],
  };
}
const retryButton = { name: "Retry only this request" };
function finishLogin(loggedIn: boolean) {
  fireEvent.click(screen.getByRole("button", { name: "Sign in again" }));
  fireEvent.click(screen.getByRole("button", { name: "Done, re-check" }));
  act(() =>
    live.recheck.mock.calls
      .at(-1)?.[1]
      .onSuccess({ checks: [claudeCheck({ state: "ok", loggedIn })] }),
  );
}
beforeEach(() => {
  vi.clearAllMocks();
  live.accountId = null;
  live.check = claudeCheck({ state: "ok", loggedIn: true });
  live.workspace.mockResolvedValue({ projects: [{ id: "p1" }] });
  live.snapshot.mockResolvedValue(original());
});

describe("original request recovery", () => {
  it("does not let a stale successful check unlock a failed login", () => {
    renderCard("auth_required", true);
    finishLogin(false);
    expect(screen.queryByRole("button", retryButton)).toBeNull();
    expect(live.sent).not.toHaveBeenCalled();
  });

  it("ignores the earlier dialog when its recheck resolves last", () => {
    renderCard("auth_required", true);
    fireEvent.click(screen.getByRole("button", { name: "Sign in again" }));
    fireEvent.click(screen.getByRole("button", { name: "Done, re-check" }));
    finishLogin(false);
    act(() => live.recheck.mock.calls[0]?.[1].onSuccess({ checks: [live.check] }));
    expect(screen.queryByRole("button", retryButton)).toBeNull();
  });

  it("requires an explicit click and sends the original attachment once even on double click", async () => {
    const snap = original();
    snap.turns.unshift({ ...failedTurn, id: "old" });
    live.snapshot.mockResolvedValue(snap);
    renderCard("auth_required", true);
    finishLogin(true);
    const retry = screen.getByRole("button", retryButton);
    expect(live.sent).not.toHaveBeenCalled();
    act(() => {
      retry.click();
      retry.click();
    });
    await waitFor(() => expect(live.sent).toHaveBeenCalledWith("s1", input, "send"));
    expect(live.sent).toHaveBeenCalledTimes(1);
  });

  it.each([
    ["session", { id: "s2" }],
    ["project", { projectId: "p2" }],
    ["role", { role: "pm" }],
    ["account", { accountId: "other" }],
    ["provider", { provider: "codex" }],
    ["archived session", { archivedAt: "now" }],
    ["non-root turn", { rootThreadId: "different" }],
    ["archived project", {}],
    ["newer turn", {}],
    ["no input", {}],
    ["multiple inputs", {}],
    ["relayed", {}, { relayedForUser: true }],
    ["checks", {}, { checksRound: 0 }],
    ["PM", {}, { from: "pm" }],
    ["legacy", {}, { text: "Message from the orchestrator:\nhello" }],
  ] as const)("rejects a changed or unsafe request: %s", async (...[reason, session, fields]) => {
    const snap = original();
    if (reason === "archived project") live.workspace.mockResolvedValue({ projects: [] });
    if (reason === "newer turn") snap.turns.push({ ...failedTurn, id: "new" });
    if (reason === "no input") snap.items = [];
    if (reason === "multiple inputs") snap.items.push(...snap.items);
    live.snapshot.mockResolvedValue({
      ...snap,
      session: { ...snap.session, ...session },
      items: snap.items.map((row) => ({
        ...row,
        item: { ...row.item, input: { ...input, ...fields } },
      })),
    });
    renderCard("auth_required", true);
    finishLogin(true);
    fireEvent.click(screen.getByRole("button", retryButton));
    await waitFor(() =>
      expect(toast.error).toHaveBeenCalledWith(expect.any(String), {
        description: expect.stringContaining("original request"),
      }),
    );
    expect(live.sent).not.toHaveBeenCalled();
  });

  it("accepts only the ready account bound to the session, never the global login", async () => {
    live.accountId = "bound";
    live.snapshot.mockResolvedValue(original());
    const account = { id: "bound", providerKind: "claude", enabled: true };
    live.probe
      .mockResolvedValueOnce({ account, status: { accountId: "wrong", authState: "ready" } })
      .mockResolvedValueOnce({ account, status: { accountId: "bound", authState: "ready" } });
    renderCard("auth_required", true);
    expect(screen.getByRole("link", { name: "Sign in again" }).getAttribute("href")).toBe(
      "/settings/providers",
    );
    const recheck = screen.getByRole("button", { name: "Re-check" });
    fireEvent.click(recheck);
    await waitFor(() => expect(toast.error).toHaveBeenCalled());
    expect(screen.queryByRole("button", retryButton)).toBeNull();
    await waitFor(() => expect(recheck.hasAttribute("disabled")).toBe(false));
    fireEvent.click(recheck);
    const retry = await screen.findByRole("button", retryButton);
    expect(live.sent).not.toHaveBeenCalled();
    fireEvent.click(retry);
    await waitFor(() => expect(live.sent).toHaveBeenCalledWith("s1", input, "send"));
  });

  it.each(["auth_required", "other"])(
    "collapses login duplicates without masking a different failure (%s)",
    (code) => {
      const ids = { threadId: "r", turnId: "t1" };
      let state = applyAgentEvent(emptyTranscript("s1"), {
        type: "thread.started",
        thread: { id: "r" },
      });
      state = applyAgentEvent(state, { type: "turn.started", ...ids });
      for (const id of ["a", "b"]) {
        state = applyAgentEvent(state, {
          type: "item.completed",
          ...ids,
          item: { ...errorItem("auth_required", true), id, status: "failed" },
        });
      }
      state = applyAgentEvent(state, {
        type: "turn.failed",
        ...ids,
        error: { code, message: "failure" },
      });
      render(
        <QueryClientProvider client={new QueryClient()}>
          {buildTimeline(state, "r").map((row) => (
            <TimelineRowView key={row.key} row={row} sessionId="s1" />
          ))}
        </QueryClientProvider>,
      );
      expect(screen.getAllByText("failed: auth_required")).toHaveLength(1);
      expect(screen.queryAllByText(/Turn failed/)).toHaveLength(code === "auth_required" ? 0 : 1);
    },
  );
});

describe("error card sign-in (#672 A3)", () => {
  it("offers the provider sign-in only when the turn failed with auth_required", () => {
    live.check = claudeCheck({});
    const other = renderCard("cli_error", true);
    expect(screen.queryByRole("button", { name: "Sign in again" })).toBeNull();
    expect(screen.getByRole("button", { name: "Retry" })).toBeTruthy();
    expect(live.setupCalls).toBe(0);
    other.unmount();

    renderCard("auth_required", false);
    expect(screen.getByRole("button", { name: "Sign in again" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
  });

  it("signs in with the provider's login command while setup still reports a login, then re-checks", async () => {
    live.check = claudeCheck({ state: "ok", loggedIn: true, message: "ok", fix: null });
    live.loginCommand.mockReset();
    live.loginCommand.mockResolvedValue({
      tool: "claude",
      command: "claude login",
      args: ["login"],
    });
    live.recheck.mockReset();
    renderCard("auth_required", false);

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Sign in again" }));
    });
    expect(live.loginCommand).toHaveBeenCalledWith("claude");
    const dialog = await screen.findByRole("dialog");
    expect(dialog.textContent).toContain("Sign in · Claude Code");
    expect(screen.getByTestId("terminal-command").textContent).toBe("claude login");

    fireEvent.click(screen.getByRole("button", { name: "Done, re-check" }));
    expect(live.recheck).toHaveBeenCalledTimes(1);
  });

  it("keeps the sign-in terminal running when the error card row unmounts", async () => {
    live.check = claudeCheck({});
    live.killed = 0;
    live.recheck.mockReset();
    const client = new QueryClient();
    const view = render(<Harness client={client} code="auth_required" retryable={false} />);

    fireEvent.click(screen.getByRole("button", { name: "Sign in again" }));
    await screen.findByRole("dialog");
    view.rerender(
      <Harness client={client} code="auth_required" retryable={false} showCard={false} />,
    );
    expect(screen.queryByRole("dialog")).not.toBeNull();
    expect(live.killed).toBe(0);

    fireEvent.click(screen.getByRole("button", { name: "Done, re-check" }));
    expect(live.recheck).toHaveBeenCalledTimes(1);
    expect(live.killed).toBe(1);
  });
});
