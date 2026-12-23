import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TerminalPanel } from "@/components/workbench/terminal-panel";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import type { OpenTerminalOptions, TerminalEvent } from "@/lib/api/types";
import { useLocaleStore } from "@/stores/locale";

const term = vi.hoisted(() => ({ clear: vi.fn() }));
vi.mock("@xterm/xterm", () => ({
  Terminal: class {
    options = {};
    cols = 80;
    rows = 24;
    clear = term.clear;
    loadAddon() {}
    open() {}
    write() {}
    dispose() {}
    onData() {
      return { dispose() {} };
    }
  },
}));
vi.mock("@xterm/addon-fit", () => ({
  FitAddon: class {
    fit = () => {};
  },
}));

let opened: OpenTerminalOptions[];
let emit: (event: TerminalEvent) => void;

async function show(sessionId: string) {
  const client = {
    ...createMockClient(),
    openTerminal: (options: OpenTerminalOptions) => {
      opened.push(options);
      return {
        write() {},
        resize() {},
        close() {},
        kill() {},
        onData: () => () => {},
        onEvent: (listener: (event: TerminalEvent) => void) => {
          emit = listener;
          return () => {};
        },
      };
    },
  };
  const view = render(
    <ClientProvider client={client}>
      <TerminalPanel sessionId={sessionId} folder="/work/reading-club-apply" />
    </ClientProvider>,
  );
  await screen.findByTestId("terminal");
  return view;
}

const send = (event: TerminalEvent) => act(() => emit(event));
const start = (ptyId: string) => send({ type: "opened", ptyId, attached: false });
const clear = () => screen.getByRole<HTMLButtonElement>("button", { name: "비우기" });
const reopen = () => fireEvent.click(screen.getByRole("button", { name: "새로 열기" }));
const stopped = () => screen.queryByTestId("terminal-stopped")?.textContent ?? "";

describe("TerminalPanel", () => {
  beforeEach(() => {
    opened = [];
    term.clear.mockClear();
    act(() => useLocaleStore.getState().setLanguage("ko"));
  });

  afterEach(() => {
    act(() => useLocaleStore.getState().setLanguage("en"));
  });

  it("names the folder, says whose permissions it uses, and clears only a running terminal", async () => {
    await show("clears");
    expect(screen.getByTestId("terminal-panel").textContent).toContain(
      "작업 폴더 · reading-club-apply",
    );
    expect(screen.getByTestId("terminal-panel").textContent).toContain("내 권한으로 바로 실행돼요.");
    expect(clear().disabled).toBe(true);
    start("p1");
    fireEvent.click(clear());
    expect(term.clear).toHaveBeenCalledTimes(1);
    expect(stopped()).toBe("");
  });

  it("starts a new terminal after the old one ended", async () => {
    await show("ends");
    start("p1");
    send({ type: "exited", exitCode: 0 });
    expect(stopped()).toContain("터미널이 끝났어요.");
    reopen();
    expect(stopped()).toBe("");
    expect(opened.map((options) => options.ptyId)).toEqual([undefined, undefined]);
  });

  it("returns to the running terminal after the connection dropped", async () => {
    await show("drops");
    start("p1");
    send({ type: "error", message: "Terminal disconnected" });
    expect(stopped()).toContain("연결이 끊겼어요.");
    reopen();
    expect(opened.map((options) => options.ptyId)).toEqual([undefined, "p1"]);
    send({ type: "error", message: "PTY session 'p1' not found" });
    expect(stopped()).toContain("터미널이 끝났어요.");
    reopen();
    expect(opened.at(-1)?.ptyId).toBeUndefined();
  });

  it("says why a connected device cannot open it", async () => {
    await show("refused");
    send({ type: "error", message: "Terminal unavailable" });
    expect(stopped()).toContain("휴대폰처럼 연결한 기기라면 서버가 있는 컴퓨터에서 열어 주세요.");
    expect(clear().disabled).toBe(true);
  });
});
