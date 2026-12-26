import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, describe, expect, it, vi } from "vitest";
import { StopAllDialog } from "@/components/shell/stop-all-dialog";
import { useUiStore } from "@/stores/ui";
import { renderWithClient } from "./utils";

afterEach(() => {
  useUiStore.setState({ stopAllOpen: false });
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("stop all dialog", () => {
  it("still reports a failure that arrives after the dialog was closed", async () => {
    let fail = () => {};
    const held = new Promise<void>((resolve) => {
      fail = resolve;
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (!url.endsWith("/api/bots/estop")) return Response.json({ bots: [] });
        await held;
        return Response.json({ error: "boom" }, { status: 500 });
      }),
    );
    const reported = vi.spyOn(toast, "error");
    useUiStore.setState({ stopAllOpen: true });
    renderWithClient(<StopAllDialog live={false} />);

    fireEvent.click(await screen.findByTestId("ambient-estop-confirm"));
    fireEvent.keyDown(screen.getByTestId("ambient-estop-dialog"), { key: "Escape" });
    await waitFor(() => expect(screen.queryByTestId("ambient-estop-dialog")).toBeNull());
    fail();

    await waitFor(() => expect(reported).toHaveBeenCalledWith(expect.stringContaining("boom")));
  });

  it("stays open with the reason when stopping fails and stops on the next press", async () => {
    let fail = true;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (!url.endsWith("/api/bots/estop")) return Response.json({ bots: [] });
        return fail
          ? Response.json({ error: "estop_boom" }, { status: 500 })
          : Response.json({ estop: true });
      }),
    );
    useUiStore.setState({ stopAllOpen: true });
    renderWithClient(<StopAllDialog live={false} />);

    fireEvent.click(await screen.findByTestId("ambient-estop-confirm"));
    const dialog = screen.getByTestId("ambient-estop-dialog");
    expect((await within(dialog).findByRole("alert")).textContent).toContain("estop_boom");
    fail = false;
    fireEvent.click(within(dialog).getByTestId("ambient-estop-confirm"));
    await waitFor(() => expect(screen.queryByTestId("ambient-estop-dialog")).toBeNull());
  });

  it("says the state could not be read and reads it again on request", async () => {
    let down = true;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (!url.endsWith("/api/bots/status")) return Response.json({ bots: [] });
        return down
          ? Response.json({ error: "down" }, { status: 500 })
          : Response.json({ estop: true });
      }),
    );
    useUiStore.setState({ stopAllOpen: true });
    renderWithClient(<StopAllDialog live />);

    const dialog = await screen.findByTestId("ambient-estop-dialog");
    const retry = await within(dialog).findByRole("button", { name: "Try again" });
    expect(within(dialog).getByTestId("ambient-estop-confirm")).toBeTruthy();
    down = false;
    fireEvent.click(retry);
    expect(await within(dialog).findByTestId("ambient-estop-step1")).toBeTruthy();
  });
});
