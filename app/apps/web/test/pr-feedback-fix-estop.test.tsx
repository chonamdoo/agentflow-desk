import { screen, waitFor } from "@testing-library/react";
import { act } from "react";
import { afterEach, expect, it, vi } from "vitest";
import { PrFeedbackFixButton } from "@/components/work-assist/pr-feedback-fix-button";
import { ApiRequestError } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { startRealtime } from "@/lib/realtime";
import { liveClient } from "./support/realtime";
import { renderWithClient } from "./utils";

vi.mock("@/components/shell/bots-status", async (original) => ({
  ...(await original<typeof import("@/components/shell/bots-status")>()),
  LIVE_BOTS_STATUS: true,
}));

afterEach(() => {
  vi.unstubAllGlobals();
});

it("stays locked when a status read from before the refusal answers late", async () => {
  let answerFirst: () => void = () => {};
  const fetchStatus = vi.fn(() => new Promise<Response>(() => {}));
  fetchStatus.mockImplementationOnce(
    () =>
      new Promise<Response>((resolve) => {
        answerFirst = () => resolve(Response.json({ estop: false }));
      }),
  );
  vi.stubGlobal("fetch", fetchStatus);
  const base = createMockClient();
  const item = (await base.getSnapshot()).inbox.find((entry) => entry.kind === "pr_review");
  if (!item) throw new Error("Expected a PR review item");
  const start = vi.fn(async () => {
    throw new ApiRequestError(403, "estop_active", "stopped");
  });
  renderWithClient(<PrFeedbackFixButton item={item} />, { ...base, prFeedbackFix: { start } });
  const fix = (await screen.findByTestId("inbox-pr-feedback-fix")) as HTMLButtonElement;
  await waitFor(() => expect(fetchStatus).toHaveBeenCalledTimes(1));

  act(() => fix.click());
  await waitFor(() => expect(fetchStatus).toHaveBeenCalledTimes(2));
  await act(async () => answerFirst());

  expect(fix.disabled).toBe(true);
  expect(screen.getByRole("status")).not.toBeNull();
});

it("rereads the status when the stop event arrives during the first read", async () => {
  let answerFirst: () => void = () => {};
  const fetchStatus = vi.fn(async () => Response.json({ estop: true }));
  fetchStatus.mockImplementationOnce(
    () =>
      new Promise<Response>((resolve) => {
        answerFirst = () => resolve(Response.json({ estop: false }));
      }),
  );
  vi.stubGlobal("fetch", fetchStatus);
  const realtime = await liveClient();
  const item = realtime.snapshot.inbox.find((entry) => entry.kind === "pr_review");
  if (!item) throw new Error("Expected a PR review item");
  const client = { ...createMockClient(), ...realtime.client };
  const view = renderWithClient(<PrFeedbackFixButton item={item} />, client);
  const stop = startRealtime(client, view.queryClient);
  const fix = (await screen.findByTestId("inbox-pr-feedback-fix")) as HTMLButtonElement;
  await waitFor(() => expect(view.queryClient.getQueryData(["snapshot"])).toBeDefined());

  act(() =>
    realtime.push({
      type: "events",
      events: [
        {
          type: "bots.estop.updated",
          seq: realtime.snapshot.seq + 1,
          sessionId: null,
          ts: realtime.snapshot.generatedAt,
          payload: { estop: true },
        },
      ],
    } as unknown as Parameters<typeof realtime.push>[0]),
  );
  await waitFor(() => expect(fix.disabled).toBe(true));
  await act(async () => answerFirst());

  expect(fix.disabled).toBe(true);
  stop();
});
