import type { ItemOf } from "@codeden/contracts";
import { createMemoryHistory } from "@tanstack/react-router";
import { act, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import { HostLocationRow } from "@/components/shell/host-location-row";
import { ApprovalCard } from "@/components/thread/cards/approval-card";
import { SessionRightStack } from "@/components/workbench/right-panel";
import type { CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { createAppRouter } from "@/router";
import { SessionPage } from "@/routes/session";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

function clientWithMode(mode: string): CodeDenClient {
  const base = createMockClient();
  return {
    ...base,
    diagnostics: {
      ...base.diagnostics,
      getRealtimeAuthContext: async () => ({ mode, remote: mode !== "loopback" }),
    },
  };
}

beforeEach(() => {
  act(() => {
    useLocaleStore.getState().setLanguage("ko");
    useConnectionStore.setState({
      disconnected: false,
      hostResources: null,
      hostServers: [],
      hostServersLoaded: false,
    });
  });
});

it("sends /home to the start route", async () => {
  const router = createAppRouter(createMemoryHistory({ initialEntries: ["/home"] }));
  await router.load();
  expect(router.state.location.pathname).toBe("/");
});

describe("host location row", () => {
  it("shows this computer as local even with no alerts or running servers", async () => {
    renderWithClient(<SessionRightStack sessionId="s-checkout" />, clientWithMode("loopback"), {
      withRouter: true,
    });
    const row = await screen.findByTestId("host-location-row");
    expect(row.textContent).toMatch(/^이 (Mac|컴퓨터)· 로컬$/);
  });

  it.each(["ssh-attach", "tailscale"])("names the other computer in %s mode", async (mode) => {
    renderWithClient(<HostLocationRow />, clientWithMode(mode));
    await waitFor(() =>
      expect(screen.getByTestId("host-location-row").textContent).toBe("원격 호스트· 원격"),
    );
  });
});

it("shows the empty chat copy in Korean", async () => {
  const base = createMockClient();
  const client: CodeDenClient = {
    ...base,
    getSessionSnapshot: async (id) => ({
      ...(await base.getSessionSnapshot(id)),
      items: [],
      turns: [],
    }),
  };
  renderWithClient(<SessionPage sessionId="s-checkout" />, client, { withRouter: true });
  expect(await screen.findByText("아직 메시지가 없어요")).toBeTruthy();
  expect(screen.queryByText("No messages yet")).toBeNull();
});

it("keeps approval details and buttons in separate blocks of one column", async () => {
  const item: ItemOf<"approval_request"> = {
    id: "i-approval",
    kind: "approval_request",
    status: "in_progress",
    requestId: "req-layout",
    action: "command",
    title: "명령 실행",
    command: "pnpm test",
    options: ["allow_once", "deny"],
  };
  renderWithClient(<ApprovalCard item={item} sessionId="s-checkout" />, createMockClient(), {
    withRouter: true,
  });
  const actions = (await screen.findByTestId("approval-allow-once-btn")).parentElement;
  expect(actions?.hasAttribute("data-ask-actions")).toBe(true);
  const column = actions?.parentElement;
  expect(column?.className).toContain("flex-col");
  expect(column?.className).toMatch(/\bgap-/);
  expect(column?.querySelector("pre")?.contains(actions ?? null)).toBe(false);
});
