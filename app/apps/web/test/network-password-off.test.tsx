import type { NetworkStatus } from "@codeden/contracts";
import { act, fireEvent, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { NetworkSettings } from "@/components/settings/sections-network";
import { createMockClient } from "@/lib/api/mock";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

async function open(override: Partial<NetworkStatus>) {
  const client = createMockClient();
  const base = await client.network.status();
  vi.spyOn(client.network, "status").mockResolvedValue({ ...base, ...override });
  const setPassword = vi.spyOn(client.network, "setPassword");
  const setEnabled = vi.spyOn(client.network, "setEnabled");
  renderWithClient(<NetworkSettings />, client);
  const toggle = await screen.findByTestId("network-toggle");
  return { toggle, setPassword, setEnabled };
}

afterEach(() => act(() => useLocaleStore.getState().setLanguage("en")));

describe("password access turned off", () => {
  it("sends nothing from the switch, the field or the two buttons", async () => {
    const user = userEvent.setup();
    const { toggle, setPassword, setEnabled } = await open({ passwordSet: true, enabled: true });
    const input = screen.getByTestId("network-password-input");
    await user.click(toggle);
    await user.click(screen.getByRole("button", { name: /Change/ }));
    await user.click(screen.getByRole("button", { name: /Generate/ }));
    fireEvent.change(input, { target: { value: "maple river quiet orbit candle" } });
    fireEvent.submit(input.closest("form") as HTMLFormElement);
    await act(async () => {});
    expect(setPassword).not.toHaveBeenCalled();
    expect(setEnabled).not.toHaveBeenCalled();
  });
});
