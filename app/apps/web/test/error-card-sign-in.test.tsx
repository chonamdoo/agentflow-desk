import type { ItemOf, SetupCheck } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen } from "@testing-library/react";
import type { ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import * as setupFix from "@/components/setup/fix-dialog";
import { ErrorCard } from "@/components/thread/cards/simple-cards";

const Host =
  ((setupFix as Record<string, unknown>).SetupFixDialogHost as (() => ReactNode) | undefined) ??
  (() => null);

const live = vi.hoisted(() => ({
  setupCalls: 0,
  killed: 0,
  check: null as unknown,
  loginCommand: vi.fn(),
  recheck: vi.fn(),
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
  useClient: () => ({ sendMessage: vi.fn(), loginCommand: live.loginCommand }),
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
  useSession: () => ({ id: "s1", provider: "claude" }),
  useSetupStatus: () => {
    live.setupCalls += 1;
    return { data: { checks: [live.check] } };
  },
  useRecheckSetup: () => ({ mutate: live.recheck }),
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
      {showCard && <ErrorCard item={errorItem(code, retryable)} sessionId="s1" />}
      <Host />
    </QueryClientProvider>
  );
}

function renderCard(code: string, retryable: boolean) {
  live.setupCalls = 0;
  return render(<Harness client={new QueryClient()} code={code} retryable={retryable} />);
}

describe("error card sign-in (#672 A3)", () => {
  it("offers the provider sign-in only when the turn failed with auth_required", () => {
    live.check = claudeCheck({});
    const other = renderCard("cli_error", true);
    expect(screen.queryByRole("button", { name: "Sign in" })).toBeNull();
    expect(screen.getByRole("button", { name: "Retry" })).toBeTruthy();
    expect(live.setupCalls).toBe(0);
    other.unmount();

    renderCard("auth_required", false);
    expect(screen.getByRole("button", { name: "Sign in" })).toBeTruthy();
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
      fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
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

    fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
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
