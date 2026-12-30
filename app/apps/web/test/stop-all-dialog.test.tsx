import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { toast } from "sonner";
import { afterEach, describe, expect, it, vi } from "vitest";
import { GeneralSettings } from "@/components/settings/sections-core";
import { BOTS_STATUS_KEY } from "@/components/shell/bots-status";
import { StopAllDialog } from "@/components/shell/stop-all-dialog";
import { createMockClient } from "@/lib/api/mock";
import { useUiStore } from "@/stores/ui";
import { renderWithClient } from "./utils";

afterEach(() => {
  cleanup();
  useUiStore.setState({ stopAllOpen: false });
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

function SettingsFocusHarness({ onBindHide }: { onBindHide: (hide: () => void) => void }) {
  const [showOpener, setShowOpener] = useState(true);
  onBindHide(() => setShowOpener(false));
  return (
    <>
      <h1 tabIndex={-1} data-testid="settings-section-heading">
        General
      </h1>
      {showOpener ? (
        <button type="button" data-testid="recovery-opener">
          Release E-Stop
        </button>
      ) : null}
      <StopAllDialog live={false} />
    </>
  );
}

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
    expect(dialog.textContent).toContain("Global E-Stop");
    expect(dialog.textContent).not.toContain("Global E-Stop is off");
    expect(dialog.textContent).not.toContain("Starting a new global stop");
    expect(dialog.textContent).toContain("Can't confirm whether global E-Stop is on right now.");
    expect(within(dialog).queryByTestId("ambient-estop-confirm")).toBeNull();
    down = false;
    fireEvent.click(retry);
    expect(await within(dialog).findByTestId("ambient-estop-step1")).toBeTruthy();
  });

  it("shows neutral title and retry when refetch fails over stale inactive or active status", async () => {
    let mode: "off" | "fail" | "on" = "off";
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (!url.endsWith("/api/bots/status")) return Response.json({ bots: [] });
        if (mode === "fail") return Response.json({ error: "down" }, { status: 500 });
        return Response.json({ estop: mode === "on" });
      }),
    );

    const view = renderWithClient(<StopAllDialog live />);
    act(() => {
      useUiStore.setState({ stopAllOpen: true });
    });
    const dialog = await screen.findByTestId("ambient-estop-dialog");
    await waitFor(() => expect(dialog.textContent).toContain("Global E-Stop is off"));

    act(() => {
      useUiStore.setState({ stopAllOpen: false });
    });
    await waitFor(() => expect(screen.queryByTestId("ambient-estop-dialog")).toBeNull());

    mode = "fail";
    act(() => {
      useUiStore.setState({ stopAllOpen: true });
    });
    const staleOffDialog = await screen.findByTestId("ambient-estop-dialog");
    const retryFromOff = await within(staleOffDialog).findByRole("button", { name: "Try again" });
    expect(staleOffDialog.textContent).not.toContain("Global E-Stop is off");
    expect(staleOffDialog.textContent).not.toContain("Starting a new global stop");
    expect(within(staleOffDialog).queryByTestId("ambient-estop-step1")).toBeNull();

    mode = "on";
    fireEvent.click(retryFromOff);
    expect(await within(staleOffDialog).findByTestId("ambient-estop-step1")).toBeTruthy();

    act(() => {
      useUiStore.setState({ stopAllOpen: false });
    });
    await waitFor(() => expect(screen.queryByTestId("ambient-estop-dialog")).toBeNull());

    mode = "fail";
    act(() => {
      useUiStore.setState({ stopAllOpen: true });
    });
    const staleOnDialog = await screen.findByTestId("ambient-estop-dialog");
    expect(await within(staleOnDialog).findByRole("button", { name: "Try again" })).toBeTruthy();
    expect(within(staleOnDialog).getByTestId("ambient-estop-step1")).toBeTruthy();
    view.unmount();
  });

  it("shows status-failed help in GeneralSettings instead of inactive copy when status fails", async () => {
    const { queryClient } = renderWithClient(<GeneralSettings />, createMockClient(), {
      withRouter: true,
    });
    await screen.findByText("Follow-up prompts");
    act(() => {
      const query = queryClient.getQueryCache().find({ queryKey: BOTS_STATUS_KEY });
      if (!query) throw new Error("Expected bots status query to be mounted");
      query.setState({
        data: { estop: false, runDriverRunning: true, classBEnabled: true },
        status: "error",
        error: new Error("down"),
        errorUpdatedAt: Date.now(),
        fetchStatus: "idle",
      });
    });
    expect(await screen.findByText("Couldn't read whether everything is stopped")).toBeTruthy();
    expect(
      screen.getByText(
        "Can't confirm whether global E-Stop is on right now. Try reading the status again.",
      ),
    ).toBeTruthy();
    expect(screen.queryByText(/Starting a new global stop/)).toBeNull();
    expect(screen.getByRole("button", { name: "Try again" })).toBeTruthy();

    act(() => {
      const query = queryClient.getQueryCache().find({ queryKey: BOTS_STATUS_KEY });
      query?.setState({
        data: { estop: true, runDriverRunning: false, classBEnabled: true },
        status: "error",
        error: new Error("down"),
        errorUpdatedAt: Date.now(),
        fetchStatus: "idle",
      });
    });
    expect(await screen.findByText("Global E-Stop is on")).toBeTruthy();
    expect(
      screen.getByText(
        "Can't confirm whether global E-Stop is on right now. Try reading the status again.",
      ),
    ).toBeTruthy();
    expect(screen.getByRole("button", { name: "Release E-Stop" })).toBeTruthy();
  });

  it("returns focus to settings heading when recovery row disappears and skips hidden palette trigger", async () => {
    let hideOpener = () => {};
    const { unmount } = renderWithClient(
      <SettingsFocusHarness
        onBindHide={(hide) => {
          hideOpener = hide;
        }}
      />,
    );

    const opener = screen.getByTestId("recovery-opener");
    opener.focus();
    act(() => {
      useUiStore.setState({ stopAllOpen: true });
    });
    const dialog = await screen.findByTestId("ambient-estop-dialog");

    act(() => {
      hideOpener();
    });
    fireEvent.keyDown(dialog, { key: "Escape" });
    await waitFor(() => expect(screen.queryByTestId("ambient-estop-dialog")).toBeNull());
    expect(document.activeElement).toBe(screen.getByTestId("settings-section-heading"));
    unmount();

    renderWithClient(
      <>
        <button type="button" data-testid="ambient-palette-trigger" style={{ display: "none" }}>
          Search
        </button>
        <button type="button" data-testid="ambient-actions">
          More
        </button>
        <StopAllDialog live={false} />
      </>,
    );
    act(() => {
      useUiStore.setState({ stopAllOpen: true });
    });
    const secondDialog = await screen.findByTestId("ambient-estop-dialog");
    fireEvent.keyDown(secondDialog, { key: "Escape" });
    await waitFor(() => expect(screen.queryByTestId("ambient-estop-dialog")).toBeNull());
    expect(document.activeElement).toBe(screen.getByTestId("ambient-actions"));
  });
});
