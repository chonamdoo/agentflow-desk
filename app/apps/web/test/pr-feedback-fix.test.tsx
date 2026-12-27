import { screen, waitFor } from "@testing-library/react";
import { act } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { BOTS_STATUS_KEY } from "@/components/shell/bots-status";
import { PrFeedbackFixButton } from "@/components/work-assist/pr-feedback-fix-button";
import { ApiRequestError } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

beforeEach(() => {
  useLocaleStore.getState().setLanguage("ko");
});

afterEach(() => {
  vi.restoreAllMocks();
});

async function setup(start: () => Promise<never>, offered = true) {
  const base = createMockClient();
  const snapshot = await base.getSnapshot();
  const item = snapshot.inbox.find((entry) => entry.kind === "pr_review");
  if (!item?.sessionId || !item.pr || !snapshot.capabilities) {
    throw new Error("Expected a PR review item with a session and capabilities");
  }
  const capabilities = offered
    ? snapshot.capabilities
    : {
        ...snapshot.capabilities,
        items: {
          ...snapshot.capabilities.items,
          "sessions.pr_feedback": { state: "unavailable" as const, reason: "disabled" as const },
        },
      };
  const client = {
    ...base,
    getSnapshot: vi.fn(async () => ({ ...snapshot, capabilities })),
    prFeedbackFix: { start: vi.fn(start) },
  };
  const view = renderWithClient(<PrFeedbackFixButton item={item} />, client);
  return { client, view };
}

const button = () => screen.queryByTestId("inbox-pr-feedback-fix") as HTMLButtonElement | null;
const shown = async () => (await screen.findByTestId("inbox-pr-feedback-fix")) as HTMLButtonElement;

it("sends one request for two clicks in the same tick", async () => {
  const { client } = await setup(() => new Promise<never>(() => {}));
  const fix = await shown();
  act(() => {
    fix.click();
    fix.click();
  });
  await waitFor(() => expect(fix.disabled).toBe(true));
  expect(client.prFeedbackFix.start).toHaveBeenCalledTimes(1);
});

it("is not offered when the server does not list the capability as available", async () => {
  const { client } = await setup(() => new Promise<never>(() => {}), false);
  await waitFor(() => expect(client.getSnapshot).toHaveBeenCalled());
  await act(async () => {});
  expect(button()).toBeNull();
});

it("goes away after the server answers that the feature is off", async () => {
  const { client } = await setup(async () => {
    throw new ApiRequestError(503, "capability_unavailable", "off");
  });
  const fix = await shown();
  act(() => fix.click());
  await waitFor(() => expect(button()).toBeNull());
  expect(client.prFeedbackFix.start).toHaveBeenCalledTimes(1);
});

it("stays blocked after the server refuses for the emergency stop", async () => {
  const { view } = await setup(async () => {
    throw new ApiRequestError(403, "estop_active", "stopped");
  });
  const fix = await shown();
  act(() => {
    view.queryClient.setQueryData(BOTS_STATUS_KEY, { estop: false });
  });
  act(() => fix.click());
  await waitFor(() => expect(screen.getByRole("status").textContent).toContain("긴급 정지"));
  expect(fix.disabled).toBe(true);
});
