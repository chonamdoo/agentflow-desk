import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AfGlobalHoldButton, AfHoldBanner } from "@/components/af/af-hold-banner";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { useLayoutStore } from "@/stores/layout";
import { renderWithClient } from "./utils";

const cliSuccess = { code: 0, stdout: "", stderr: "", timedOut: false };

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  useLayoutStore.setState({ expandedProjects: {} });
});

describe("M3 C22 UI: 3-tier tree, per-project INBOX badges, global hold, and unregistered scopes", () => {
  it("global hold defaults to pause, requires confirmation for cancel, and clears global hold", async () => {
    const base = await createMockClient().getSnapshot();
    let currentHold: { gen: number; mode: "pause" | "cancel"; scope: "global" } | null = null;
    const opCalls: Array<{ url: string; body: unknown }> = [];

    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init?: RequestInit) => {
        if (url.endsWith("/api/snapshot")) {
          return Response.json({
            ...base,
            af: {
              hold: currentHold,
              projects: [],
              cards: [],
              runs: [],
            },
          });
        }
        if (url.includes("/api/af/hold-global")) {
          const parsed = JSON.parse(String(init?.body ?? "{}")) as {
            mode: "pause" | "cancel" | "clear";
          };
          opCalls.push({ url, body: parsed });
          currentHold =
            parsed.mode === "clear" ? null : { gen: 1, mode: parsed.mode, scope: "global" };
          return Response.json(cliSuccess);
        }
        return Response.json(cliSuccess);
      }),
    );

    renderWithClient(
      <>
        <AfHoldBanner globalOnly />
        <AfHoldBanner projectId="proj-a" />
        <AfGlobalHoldButton />
      </>,
      createHttpClient("http://desk"),
    );

    const pauseBtn = await screen.findByTestId("af-global-hold-pause");
    fireEvent.click(pauseBtn);
    await waitFor(() => {
      expect(opCalls).toContainEqual(expect.objectContaining({ body: { mode: "pause" } }));
    });
    expect(await screen.findByTestId("af-global-hold-banner")).toBeTruthy();
    expect(screen.queryByTestId("af-hold-banner")).toBeNull();
    expect(screen.getAllByTestId("af-global-hold-clear")).toHaveLength(1);

    fireEvent.click(screen.getByTestId("af-global-hold-cancel-trigger"));
    const dialog = await screen.findByTestId("af-global-cancel-hold-dialog");
    expect(opCalls).toHaveLength(1);
    fireEvent.click(within(dialog).getByTestId("af-global-cancel-hold-confirm"));
    await waitFor(() => {
      expect(opCalls).toContainEqual(expect.objectContaining({ body: { mode: "cancel" } }));
    });

    const clearBtn = await screen.findByTestId("af-global-hold-clear");
    fireEvent.click(clearBtn);
    await waitFor(() => {
      expect(opCalls).toContainEqual(expect.objectContaining({ body: { mode: "clear" } }));
    });
  });
});
