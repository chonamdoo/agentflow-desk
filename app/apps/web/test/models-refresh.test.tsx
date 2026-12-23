import type { Snapshot } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ModelVisibilitySettings } from "@/components/settings/model-visibility";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { providers as registered } from "@/lib/api/mock/fixtures/world";
import { snapshotKey } from "@/lib/queries";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const live = {
  id: "claude",
  models: [
    { id: "claude-fable-5-2", label: "Fable 5.2 새 목록", efforts: ["high"], source: "live" },
  ],
  status: "live",
  error: null,
  fetchedAt: "2026-12-23T00:00:00Z",
};

const acme = {
  ...(registered[0] as (typeof registered)[number]),
  id: "acme",
  displayName: "Acme Agent",
  models: [],
};

beforeEach(() => act(() => useLocaleStore.getState().setLanguage("ko")));
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("refreshing a provider's models", () => {
  it("clears the last failure even when the full state can't be read", async () => {
    const client = createMockClient();
    const world = await client.getSnapshot();
    const failing = {
      ...acme,
      capabilities: {
        ...acme.capabilities,
        discoveryStatus: "failed" as const,
        discoveryError: "offline",
      },
    };
    const read = vi.spyOn(client, "getSnapshot").mockResolvedValue({
      ...world,
      runner: { ...world.runner, providers: [failing] },
    });
    vi.spyOn(client, "refreshModels").mockResolvedValue({ ...live, id: "acme" } as never);
    const { queryClient } = renderWithClient(<ModelVisibilitySettings />, client);
    const button = await screen.findByRole("button", { name: "Acme Agent 모델 다시 불러오기" });
    read.mockRejectedValue(new Error("offline"));
    fireEvent.click(button);
    await screen.findByText("Fable 5.2 새 목록");
    expect(
      queryClient.getQueryData<Snapshot>(snapshotKey)?.runner.providers[0]?.capabilities,
    ).toMatchObject({ discoveryStatus: "live", discoveryError: null });
  });

  it("reads the answer the server gives", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => Response.json(live)),
    );
    const client = createHttpClient("http://desk.test");
    expect(await client.refreshModels("claude")).toMatchObject({
      id: "claude",
      status: "live",
      models: [{ id: "claude-fable-5-2" }],
    });
  });

  it.each([...registered, acme])(
    "asks only $displayName, and lists what it answered",
    async ({ id, displayName }) => {
      const client = createMockClient();
      const world = await client.getSnapshot();
      const snapshot = {
        ...world,
        runner: { ...world.runner, providers: [...world.runner.providers, acme] },
      };
      const read = vi.spyOn(client, "getSnapshot").mockResolvedValue(snapshot);
      let finish = () => {};
      const ask = vi.spyOn(client, "refreshModels").mockImplementation(
        () =>
          new Promise((resolve) => {
            finish = () => resolve({ ...live, id } as never);
          }),
      );
      const done = vi.spyOn(toast, "success");
      renderWithClient(<ModelVisibilitySettings />, client);
      const button = await screen.findByRole("button", {
        name: `${displayName} 모델 다시 불러오기`,
      });
      fireEvent.click(button);
      fireEvent.click(button);
      await waitFor(() => expect(button.getAttribute("aria-busy")).toBe("true"));
      expect(ask.mock.calls).toEqual([[id]]);
      expect(done).not.toHaveBeenCalled();
      read.mockRejectedValue(new Error("offline"));
      finish();
      await waitFor(() =>
        expect(done).toHaveBeenCalledWith(`${displayName} 모델 목록을 다시 불러왔어요.`),
      );
      expect(button.getAttribute("aria-busy")).toBe("false");
      for (const p of snapshot.runner.providers) {
        const listed = within(screen.getByTestId(`model-visibility-${p.id}`));
        expect(listed.queryAllByText("Fable 5.2 새 목록")).toHaveLength(p.id === id ? 1 : 0);
      }
    },
  );

  it("says why it could not, instead of claiming it did", async () => {
    const client = createMockClient();
    vi.spyOn(client, "refreshModels").mockResolvedValue({
      id: "claude",
      models: [],
      status: "failed",
      error: "Provider CLI 'claude' is not installed",
      fetchedAt: null,
    });
    const done = vi.spyOn(toast, "success");
    const failed = vi.spyOn(toast, "error");
    renderWithClient(<ModelVisibilitySettings />, client);
    fireEvent.click(await screen.findByRole("button", { name: "Claude Code 모델 다시 불러오기" }));
    await waitFor(() =>
      expect(failed).toHaveBeenCalledWith("Claude Code 모델 목록을 다시 불러오지 못했어요", {
        description: "Provider CLI 'claude' is not installed",
      }),
    );
    expect(done).not.toHaveBeenCalled();
  });
});
