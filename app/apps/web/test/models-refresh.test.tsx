import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ModelVisibilitySettings } from "@/components/settings/model-visibility";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const live = {
  id: "claude",
  models: [{ id: "claude-fable-5-2", label: "Fable 5.2", efforts: ["high"], source: "live" }],
  status: "live",
  error: null,
  fetchedAt: "2026-12-23T00:00:00Z",
};

beforeEach(() => act(() => useLocaleStore.getState().setLanguage("ko")));
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("refreshing a provider's models", () => {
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

  it("asks only the pressed provider, and says when it is done", async () => {
    const client = createMockClient();
    let finish = () => {};
    const ask = vi.spyOn(client, "refreshModels").mockImplementation(
      () =>
        new Promise((resolve) => {
          finish = () => resolve(live as never);
        }),
    );
    const done = vi.spyOn(toast, "success");
    renderWithClient(<ModelVisibilitySettings />, client);
    const button = await screen.findByRole("button", {
      name: "Claude Code 모델 다시 불러오기",
    });
    fireEvent.click(button);
    fireEvent.click(button);
    await waitFor(() => expect(button.getAttribute("aria-busy")).toBe("true"));
    expect(ask.mock.calls).toEqual([["claude"]]);
    expect(done).not.toHaveBeenCalled();
    finish();
    await waitFor(() =>
      expect(done).toHaveBeenCalledWith("Claude Code 모델 목록을 다시 불러왔어요."),
    );
    expect(button.getAttribute("aria-busy")).toBe("false");
  });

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
