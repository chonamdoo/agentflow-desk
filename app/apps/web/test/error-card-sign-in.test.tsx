import type { ItemOf, SetupCheck } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ErrorCard } from "@/components/thread/cards/simple-cards";

const setupCalls = vi.hoisted(() => ({ count: 0 }));

const claudeCheck = {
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
} as SetupCheck;

vi.mock("@/lib/api", () => ({ useClient: () => ({ sendMessage: vi.fn() }) }));
vi.mock("@/lib/queries", () => ({
  useSession: () => ({ id: "s1", provider: "claude" }),
  useSetupStatus: () => {
    setupCalls.count += 1;
    return { data: { checks: [claudeCheck] } };
  },
  useRecheckSetup: () => ({ mutate: vi.fn() }),
}));

const errorItem = (code: string, retryable: boolean): ItemOf<"error"> =>
  ({
    id: `e-${code}`,
    kind: "error",
    error: { code, message: `failed: ${code}`, retryable },
  }) as ItemOf<"error">;

function renderCard(code: string, retryable: boolean) {
  setupCalls.count = 0;
  return render(
    <QueryClientProvider client={new QueryClient()}>
      <ErrorCard item={errorItem(code, retryable)} sessionId="s1" />
    </QueryClientProvider>,
  );
}

describe("error card sign-in (#672 A3)", () => {
  it("offers the provider sign-in only when the turn failed with auth_required", () => {
    const other = renderCard("cli_error", true);
    expect(screen.queryByRole("button", { name: "Sign in" })).toBeNull();
    expect(screen.getByRole("button", { name: "Retry" })).toBeTruthy();
    expect(setupCalls.count).toBe(0);
    other.unmount();

    renderCard("auth_required", false);
    expect(screen.getByRole("button", { name: "Sign in" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
  });
});
