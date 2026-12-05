import { createMemoryHistory, RouterProvider } from "@tanstack/react-router";
import { render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createClient } from "@/lib/api";
import { createAppRouter } from "@/router";
import { useConnectionStore } from "@/stores/connection";

describe("a 401 sign_in_required from the server", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    useConnectionStore.getState().setAuth("unknown");
  });

  it("locks the app instead of asking for a password", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(
        async () =>
          new Response(
            JSON.stringify({ error: { code: "sign_in_required", message: "Sign in first." } }),
            { status: 401, headers: { "content-type": "application/json" } },
          ),
      ),
    );
    const client = createClient();
    await expect(client.network.status()).rejects.toThrow();
    expect(useConnectionStore.getState().auth).toBe("unauthorized");

    const router = createAppRouter(createMemoryHistory({ initialEntries: ["/setup"] }));
    render(<RouterProvider router={router} />);
    expect(await screen.findByTestId("unauthorized")).toBeTruthy();
    expect(screen.queryByLabelText("Password")).toBeNull();
  });
});
