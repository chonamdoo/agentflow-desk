import { act, cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { useEffect, useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BotModelPicker } from "@/components/bots/bot-model-picker";
import type { BotModelSelection } from "@/components/bots/bots-api";
import { renderWithClient } from "./utils";

const TWO_ACCOUNT_MODELS = {
  models: [
    {
      provider: "claude",
      accountId: "acct-personal",
      model: "claude-xyz",
      label: "Personal · claude-xyz",
      efforts: [],
    },
    {
      provider: "claude",
      accountId: "acct-work",
      model: "claude-xyz",
      label: "Work · claude-xyz",
      efforts: [],
    },
  ],
};

interface PickerHarnessControl {
  setBotId: (nextBotId: string) => void;
}

function ControlledBotModelPicker({
  initialBotId,
  defaultLabel = "claude-default",
  onChangeSpy,
  onReady,
}: {
  initialBotId: string;
  defaultLabel?: string;
  onChangeSpy: (next: BotModelSelection | null) => void;
  onReady?: (control: PickerHarnessControl) => void;
}) {
  const [botId, setBotId] = useState(initialBotId);
  const [value, setValue] = useState<BotModelSelection | null>(null);

  useEffect(() => {
    onReady?.({ setBotId });
  }, [onReady]);

  return (
    <BotModelPicker
      botId={botId}
      defaultLabel={defaultLabel}
      value={value}
      disabled={false}
      onChange={(next) => {
        onChangeSpy(next);
        setValue(next);
      }}
    />
  );
}

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

function requestUrl(input: string | URL | Request): string {
  if (typeof input === "string") return input;
  if (input instanceof URL) return input.toString();
  return input.url;
}

afterEach(() => {
  vi.restoreAllMocks();
  cleanup();
});

describe("BotModelPicker account display", () => {
  it("retains selected account after reopen and failed GET without stale choices and clears on default reset", async () => {
    let attempts = 0;
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = requestUrl(input);
      if (!url.endsWith("/api/bots/bot-1/chat-models")) {
        return jsonResponse({ error: "Unexpected request" }, 404);
      }
      attempts += 1;
      if (attempts === 1) {
        return jsonResponse(TWO_ACCOUNT_MODELS, 200);
      }
      return jsonResponse({ error: "Chat models unavailable" }, 500);
    });
    const onChange = vi.fn<(next: BotModelSelection | null) => void>();

    renderWithClient(<ControlledBotModelPicker initialBotId="bot-1" onChangeSpy={onChange} />);

    const trigger = screen.getByRole("button");
    expect(trigger.textContent).toContain("claude-default");
    expect(trigger.textContent).not.toContain("Work");

    fireEvent.keyDown(trigger, { key: "ArrowDown" });

    expect(await screen.findByRole("menuitem", { name: "Personal · claude-xyz" })).toBeTruthy();
    const workItem = await screen.findByRole("menuitem", { name: "Work · claude-xyz" });
    fireEvent.click(workItem);

    expect(onChange).toHaveBeenCalledTimes(1);
    expect(onChange).toHaveBeenLastCalledWith({
      provider: "claude",
      accountId: "acct-work",
      model: "claude-xyz",
    });
    await waitFor(() => {
      expect(screen.queryByTestId("bot-model-picker-menu")).toBeNull();
    });

    expect(trigger.textContent).toContain("claude-xyz");
    expect(trigger.textContent).toContain("Work");
    expect(trigger.getAttribute("title")).toBe("claude-xyz, Work");

    fireEvent.keyDown(trigger, { key: "ArrowDown" });

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("Chat models unavailable");
    expect(screen.queryByRole("menuitem", { name: "Personal · claude-xyz" })).toBeNull();
    expect(screen.queryByRole("menuitem", { name: "Work · claude-xyz" })).toBeNull();

    expect(trigger.textContent).toContain("claude-xyz");
    expect(trigger.textContent).toContain("Work");
    expect(trigger.getAttribute("title")).toBe("claude-xyz, Work");

    fireEvent.keyDown(screen.getByTestId("bot-model-picker-menu"), { key: "Escape" });
    await waitFor(() => {
      expect(screen.queryByTestId("bot-model-picker-menu")).toBeNull();
    });
    expect(trigger.textContent).toContain("claude-xyz");
    expect(trigger.textContent).toContain("Work");
    expect(trigger.getAttribute("title")).toBe("claude-xyz, Work");

    fireEvent.keyDown(trigger, { key: "ArrowDown" });
    await screen.findByRole("alert");
    const defaultItem = screen.getByRole("menuitem", { name: /Bot default|봇 기본값/ });
    fireEvent.click(defaultItem);

    expect(onChange).toHaveBeenCalledTimes(2);
    expect(onChange).toHaveBeenLastCalledWith(null);
    await waitFor(() => {
      expect(screen.queryByTestId("bot-model-picker-menu")).toBeNull();
    });

    expect(trigger.textContent).toContain("claude-default");
    expect(trigger.textContent).not.toContain("Work");
    expect(trigger.getAttribute("title")).toBe("claude-default");
    expect(fetchSpy).toHaveBeenCalledTimes(3);
  });

  it("does not leak selected account display or menu choices to another bot", async () => {
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = requestUrl(input);
      if (url.endsWith("/api/bots/bot-1/chat-models")) {
        return jsonResponse(TWO_ACCOUNT_MODELS, 200);
      }
      if (url.endsWith("/api/bots/bot-2/chat-models")) {
        return jsonResponse({ error: "Bot 2 models unavailable" }, 500);
      }
      return jsonResponse({ error: "Unexpected request" }, 404);
    });
    const onChange = vi.fn<(next: BotModelSelection | null) => void>();
    let control: PickerHarnessControl | null = null;

    renderWithClient(
      <ControlledBotModelPicker
        initialBotId="bot-1"
        onChangeSpy={onChange}
        onReady={(nextControl) => {
          control = nextControl;
        }}
      />,
    );

    const trigger = screen.getByRole("button");
    fireEvent.keyDown(trigger, { key: "ArrowDown" });
    const workItem = await screen.findByRole("menuitem", { name: "Work · claude-xyz" });
    fireEvent.click(workItem);

    await waitFor(() => {
      expect(screen.queryByTestId("bot-model-picker-menu")).toBeNull();
    });
    expect(trigger.textContent).toContain("Work");
    expect(trigger.getAttribute("title")).toBe("claude-xyz, Work");

    expect(control).not.toBeNull();
    act(() => {
      control?.setBotId("bot-2");
    });

    expect(trigger.textContent).toContain("claude-xyz");
    expect(trigger.textContent).not.toContain("Work");
    expect(trigger.getAttribute("title")).toBe("claude-xyz");

    fireEvent.keyDown(trigger, { key: "ArrowDown" });
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("Bot 2 models unavailable");
    expect(screen.queryByRole("menuitem", { name: "Personal · claude-xyz" })).toBeNull();
    expect(screen.queryByRole("menuitem", { name: "Work · claude-xyz" })).toBeNull();
    expect(trigger.textContent).not.toContain("Work");
    expect(trigger.getAttribute("title")).toBe("claude-xyz");

    const defaultItem = screen.getByRole("menuitem", { name: /Bot default|봇 기본값/ });
    fireEvent.click(defaultItem);

    expect(onChange).toHaveBeenLastCalledWith(null);
    await waitFor(() => {
      expect(screen.queryByTestId("bot-model-picker-menu")).toBeNull();
    });
    expect(trigger.textContent).toContain("claude-default");
    expect(trigger.textContent).not.toContain("Work");
    expect(fetchSpy).toHaveBeenCalledTimes(2);
  });

  it("focuses the first menuitem on open and supports ArrowDown/ArrowUp/Home/End navigation", async () => {
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      if (requestUrl(input).endsWith("/api/bots/bot-1/chat-models")) {
        return jsonResponse(TWO_ACCOUNT_MODELS, 200);
      }
      return jsonResponse({ error: "Unexpected request" }, 404);
    });
    const onChange = vi.fn<(next: BotModelSelection | null) => void>();

    renderWithClient(<ControlledBotModelPicker initialBotId="bot-1" onChangeSpy={onChange} />);

    const trigger = screen.getByRole("button");
    fireEvent.keyDown(trigger, { key: "ArrowDown" });

    const menu = await screen.findByRole("menu");
    const defaultItem = screen.getByRole("menuitem", { name: /Bot default|봇 기본값/ });
    const personalItem = await screen.findByRole("menuitem", { name: "Personal · claude-xyz" });
    const workItem = await screen.findByRole("menuitem", { name: "Work · claude-xyz" });

    await waitFor(() => {
      expect(document.activeElement).toBe(defaultItem);
    });

    fireEvent.keyDown(menu, { key: "ArrowDown" });
    expect(document.activeElement).toBe(personalItem);

    fireEvent.keyDown(menu, { key: "End" });
    expect(document.activeElement).toBe(workItem);

    fireEvent.keyDown(menu, { key: "ArrowDown" });
    expect(document.activeElement).toBe(defaultItem);

    fireEvent.keyDown(menu, { key: "ArrowUp" });
    expect(document.activeElement).toBe(workItem);

    fireEvent.keyDown(menu, { key: "Home" });
    expect(document.activeElement).toBe(defaultItem);
  });

  it("focuses the menu container while loading with allowDefault=false and moves to items once loaded", async () => {
    const deferred: { resolve: ((res: Response) => void) | null } = { resolve: null };
    vi.spyOn(globalThis, "fetch").mockImplementation(
      () =>
        new Promise<Response>((resolve) => {
          deferred.resolve = resolve;
        }),
    );

    renderWithClient(
      <BotModelPicker
        botId="bot-1"
        value={null}
        onChange={() => undefined}
        defaultLabel="봇 기본값"
        disabled={false}
        allowDefault={false}
      />,
    );

    const trigger = screen.getByRole("button");
    fireEvent.keyDown(trigger, { key: "ArrowDown" });

    const menu = await screen.findByRole("menu");
    await waitFor(() => {
      expect(document.activeElement).toBe(menu);
    });

    deferred.resolve?.(jsonResponse(TWO_ACCOUNT_MODELS, 200));
    const personalItem = await screen.findByRole("menuitem", { name: "Personal · claude-xyz" });

    fireEvent.keyDown(menu, { key: "ArrowDown" });
    expect(document.activeElement).toBe(personalItem);
  });
});
