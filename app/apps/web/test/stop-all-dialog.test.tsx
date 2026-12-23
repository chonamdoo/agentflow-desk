import { isFactoryMode } from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, describe, expect, it, vi } from "vitest";
import { StopAllDialog } from "@/components/shell/stop-all-dialog";
import { createMockClient } from "@/lib/api/mock";
import { useUiStore } from "@/stores/ui";
import { renderWithClient } from "./utils";

afterEach(() => {
  useUiStore.setState({ stopAllOpen: false });
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

async function factoryClient(factory: { enabled: boolean; killSwitch: boolean }) {
  const client = createMockClient();
  const snapshot = await client.getSnapshot();
  client.getSnapshot = async () => ({
    ...snapshot,
    projects: snapshot.projects.map((project) => ({
      ...project,
      autonomyMode: "software_factory" as const,
      killSwitch: false,
      archivedAt: null,
    })),
    settings: { ...snapshot.settings, factory: { ...snapshot.settings.factory, ...factory } },
  });
  expect(isFactoryMode("software_factory")).toBe(true);
  return client;
}

describe("stop all dialog", () => {
  it.each([
    { enabled: true, killSwitch: false, shown: true },
    { enabled: false, killSwitch: false, shown: false },
    { enabled: true, killSwitch: true, shown: false },
  ])("lists factories only while they can run: %o", async ({ shown, ...factory }) => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => Response.json({ estop: false, bots: [] })),
    );
    useUiStore.setState({ stopAllOpen: true });
    renderWithClient(<StopAllDialog live={false} />, await factoryClient(factory));

    const dialog = await screen.findByTestId("ambient-estop-dialog");
    await within(dialog).findByText("Schedules");
    await waitFor(() => expect(within(dialog).queryByText("Factories") !== null).toBe(shown));
  });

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
