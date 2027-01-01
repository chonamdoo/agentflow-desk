import type { ItemOf, SetupCheck } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { toast } from "sonner";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { SetupFixDialogHost as Host } from "@/components/setup/fix-dialog";
import { ErrorCard } from "@/components/thread/cards/simple-cards";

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
  serverOrigin: "",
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
    await waitFor(() =>
      expect(live.sent).toHaveBeenCalledWith("s1", input, "send", {
        clientMessageId: expect.any(String),
      }),
    );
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
    await waitFor(() =>
      expect(live.sent).toHaveBeenCalledWith("s1", input, "send", {
        clientMessageId: expect.any(String),
      }),
    );
  });
});
