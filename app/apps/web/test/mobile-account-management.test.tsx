import { screen, waitFor } from "@testing-library/react";
import { act } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { MobileAccountManagementRow } from "@/components/settings/mobile-account-management-row";
import { ApiRequestError } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { startRealtime } from "@/lib/realtime";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { liveClient } from "./support/realtime";
import { renderWithClient } from "./utils";

beforeEach(() => {
  useLocaleStore.getState().setLanguage("ko");
});

afterEach(() => {
  useConnectionStore.setState({ disconnected: false });
});

type Api = ReturnType<typeof createMockClient>["mobileAccess"];

function render(api: Partial<Api>) {
  const base = createMockClient();
  const client = { ...base, mobileAccess: { ...base.mobileAccess, ...api } };
  return renderWithClient(<MobileAccountManagementRow />, client);
}

const toggle = () => screen.getByTestId("mobile-account-management-toggle") as HTMLButtonElement;
const ready = () => waitFor(() => expect(toggle().disabled).toBe(false));

it("locks the switch and says why when the caller is not the owner", async () => {
  render({
    setAccountManagement: async () => {
      throw new ApiRequestError(403, "owner_required", "owner only");
    },
  });
  await ready();
  act(() => toggle().click());
  await waitFor(() =>
    expect(screen.queryByText("이 컴퓨터의 소유자만 바꿀 수 있어요.")).not.toBeNull(),
  );
  expect(toggle().disabled).toBe(true);
});

it("shows the server value again after a failed save", async () => {
  let stored = false;
  render({
    getAccountManagement: async () => stored,
    setAccountManagement: async () => {
      stored = true;
      throw new ApiRequestError(0, "network", "lost the reply");
    },
  });
  await ready();
  act(() => toggle().click());
  await waitFor(() => expect(toggle().getAttribute("aria-checked")).toBe("true"));
});

it("cannot be changed while disconnected", async () => {
  render({});
  await ready();
  act(() => useConnectionStore.setState({ disconnected: true }));
  expect(toggle().disabled).toBe(true);
});

it("cancels a read that started before the save so it cannot undo it", async () => {
  let stored = false;
  let reads = 0;
  let late: AbortSignal | undefined;
  let answerLate: (value: boolean) => void = () => {};
  const view = render({
    getAccountManagement: (signal) => {
      reads += 1;
      if (reads !== 2) return Promise.resolve(stored);
      late = signal;
      return new Promise<boolean>((resolve) => {
        answerLate = resolve;
      });
    },
    setAccountManagement: async (enabled) => {
      stored = enabled;
      return enabled;
    },
  });
  await ready();
  act(() => {
    void view.queryClient.invalidateQueries();
  });
  await waitFor(() => expect(late).toBeDefined());
  act(() => toggle().click());
  await waitFor(() => expect(late?.aborted).toBe(true));
  await act(async () => answerLate(false));
  await waitFor(() => expect(toggle().getAttribute("aria-checked")).toBe("true"));
});

it.each(["settings change", "reconnect"])(
  "replaces a first read that is still running on a %s",
  async (trigger) => {
    const realtime = await liveClient();
    let connection: (state: "open" | "closed") => void = () => {};
    let first: AbortSignal | undefined;
    let answerFirst: () => void = () => {};
    const read = vi.fn(async (_?: AbortSignal) => true);
    read.mockImplementationOnce(
      (signal) =>
        new Promise<boolean>((resolve) => {
          first = signal;
          answerFirst = () => resolve(false);
        }),
    );
    const base = createMockClient();
    const client = {
      ...base,
      ...realtime.client,
      onConnectionChange: (listener: typeof connection) => {
        connection = listener;
        return () => {};
      },
      mobileAccess: { ...base.mobileAccess, getAccountManagement: read },
    };
    const view = renderWithClient(<MobileAccountManagementRow />, client);
    const stop = startRealtime(client, view.queryClient);
    await waitFor(() => expect(read).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(view.queryClient.getQueryData(["snapshot"])).toBeDefined());

    act(() => {
      if (trigger === "reconnect") {
        for (const state of ["open", "closed", "open"] as const) connection(state);
        return;
      }
      realtime.push({
        type: "events",
        events: [
          {
            type: "settings.updated",
            seq: realtime.snapshot.seq + 1,
            sessionId: null,
            ts: realtime.snapshot.generatedAt,
            payload: { settings: realtime.snapshot.settings },
          },
        ],
      });
    });
    await waitFor(() => expect(toggle().getAttribute("aria-checked")).toBe("true"));
    await act(async () => answerFirst());

    expect(first?.aborted).toBe(true);
    expect(toggle().getAttribute("aria-checked")).toBe("true");
    stop();
  },
);
