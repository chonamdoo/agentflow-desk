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
  it("never exposes a new global stop button when global E-Stop is inactive", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => Response.json({ estop: false, runDriverRunning: true })),
    );
    useUiStore.setState({ stopAllOpen: true });
    renderWithClient(<StopAllDialog live />);

    const dialog = await screen.findByTestId("ambient-estop-dialog");
    await waitFor(() => {
      expect(dialog.textContent).toContain("Global E-Stop is off");
    });
    expect(within(dialog).queryByTestId("ambient-estop-confirm")).toBeNull();
    expect(within(dialog).queryByTestId("ambient-estop-step1")).toBeNull();
  });

  it("still reports a release failure that arrives after the dialog was closed", async () => {
    let fail = () => {};
    const held = new Promise<void>((resolve) => {
      fail = resolve;
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/bots/status")) return Response.json({ estop: true });
        if (!url.endsWith("/api/bots/estop")) return Response.json({ bots: [] });
        await held;
        return Response.json({ error: "boom" }, { status: 500 });
      }),
    );
    const reported = vi.spyOn(toast, "error");
    useUiStore.setState({ stopAllOpen: true });
    renderWithClient(<StopAllDialog live />);

    fireEvent.click(await screen.findByTestId("ambient-estop-step1"));
    fireEvent.click(await screen.findByTestId("ambient-estop-step2"));
    fireEvent.keyDown(screen.getByTestId("ambient-estop-dialog"), { key: "Escape" });
    await waitFor(() => expect(screen.queryByTestId("ambient-estop-dialog")).toBeNull());
    fail();

    await waitFor(() => expect(reported).toHaveBeenCalledWith(expect.stringContaining("boom")));
  });

  it("stays open with the reason when releasing fails and releases on the next press", async () => {
    let fail = true;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/bots/status")) return Response.json({ estop: true });
        if (!url.endsWith("/api/bots/estop")) return Response.json({ bots: [] });
        return fail
          ? Response.json({ error: "estop_boom" }, { status: 500 })
          : Response.json({ estop: false });
      }),
    );
    useUiStore.setState({ stopAllOpen: true });
    renderWithClient(<StopAllDialog live />);

    const dialog = await screen.findByTestId("ambient-estop-dialog");
    fireEvent.click(await within(dialog).findByTestId("ambient-estop-step1"));
    fireEvent.click(await within(dialog).findByTestId("ambient-estop-step2"));
    expect((await within(dialog).findByRole("alert")).textContent).toContain("estop_boom");
    fail = false;
    fireEvent.click(within(dialog).getByTestId("ambient-estop-step2"));
    await waitFor(() => expect(screen.queryByTestId("ambient-estop-dialog")).toBeNull());
  });

  it("says the state could not be read and reads it again on request without exposing engage", async () => {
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
    expect(within(dialog).queryByTestId("ambient-estop-confirm")).toBeNull();
    down = false;
    fireEvent.click(retry);
    expect(await within(dialog).findByTestId("ambient-estop-step1")).toBeTruthy();
  });
});
