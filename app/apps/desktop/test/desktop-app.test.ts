import { dialog } from "electron";
import { afterEach, expect, it, vi } from "vitest";
import { type Connection, connect } from "../src/main/connection";
import { DesktopApp } from "../src/main/desktop-app";
import { mayReconnect, serverHealthy } from "../src/main/server-plan";

vi.mock("electron", () => ({ dialog: { showMessageBox: vi.fn() } }));
vi.mock("../src/main/connection", () => ({ connect: vi.fn() }));
vi.mock("../src/main/server-plan", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../src/main/server-plan")>()),
  serverHealthy: vi.fn(),
  mayReconnect: vi.fn(),
}));
vi.mock("../src/main/system", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../src/main/system")>()),
  fileLogger: () => vi.fn(),
}));

afterEach(() => vi.resetAllMocks());

function desktop() {
  return new DesktopApp({ home: "/unused", port: null, hidden: true, fake: true, deepLink: null });
}

const attached: Connection = {
  url: "http://127.0.0.1:4317",
  token: "test",
  version: "test",
  server: null,
};

type DesktopAppInternals = {
  conn: Connection | undefined;
  window: { showRecovery: ReturnType<typeof vi.fn> };
  onServerExit(code: number | null): Promise<void>;
  open(): Promise<void>;
  loadUi(): Promise<void>;
  menu(): ReturnType<typeof import("../src/main/menu").appMenuTemplate>;
};

function internals(instance: DesktopApp): DesktopAppInternals {
  return instance as unknown as DesktopAppInternals;
}

it("keeps the server started by Retry while the crash dialog is open", async () => {
  const instance = desktop();
  const appInternals = internals(instance);
  const answer = Promise.withResolvers<{ response: number; checkboxChecked: boolean }>();
  vi.mocked(dialog.showMessageBox).mockReturnValueOnce(answer.promise);
  vi.mocked(dialog.showMessageBox).mockResolvedValue({ response: 0, checkboxChecked: false });
  const exited = appInternals.onServerExit(1);
  const replacement = { ...attached, server: {} as NonNullable<Connection["server"]> };
  appInternals.conn = replacement;
  appInternals.window = { showRecovery: vi.fn() };
  vi.mocked(connect).mockRejectedValue(new Error("unexpected reconnect"));

  answer.resolve({ response: 0, checkboxChecked: false });
  await exited;

  expect(connect).not.toHaveBeenCalled();
  expect(appInternals.conn).toBe(replacement);
});

it.each([
  { healthy: true, gone: true, reconnects: false },
  { healthy: false, gone: true, reconnects: true },
  { healthy: false, gone: false, reconnects: false },
])(
  "retries an attached server (healthy $healthy, gone $gone)",
  async ({ healthy, gone, reconnects }) => {
    const instance = desktop();
    const appInternals = internals(instance);
    appInternals.conn = attached;
    vi.mocked(serverHealthy).mockResolvedValue(healthy);
    vi.mocked(mayReconnect).mockResolvedValue(gone);
    const open = vi.spyOn(appInternals, "open").mockResolvedValue();
    const load = vi.spyOn(appInternals, "loadUi").mockResolvedValue();

    const help = appInternals.menu().find((item) => item.role === "help")?.submenu;
    const retry = Array.isArray(help)
      ? help.find((item) => item.label === "Retry Loading AgentFlow")
      : undefined;
    if (!retry?.click) throw new Error("Retry menu item missing");
    Reflect.apply(retry.click, undefined, []);
    await vi.waitFor(() => expect(open.mock.calls.length + load.mock.calls.length).toBe(1));

    expect(serverHealthy).toHaveBeenCalledWith(attached.url);
    if (!healthy) expect(mayReconnect).toHaveBeenCalledWith("/unused");
    else expect(mayReconnect).not.toHaveBeenCalled();
    expect(appInternals.conn).toBe(reconnects ? undefined : attached);
    expect(open).toHaveBeenCalledTimes(reconnects ? 1 : 0);
    expect(load).toHaveBeenCalledTimes(reconnects ? 0 : 1);
  },
);
