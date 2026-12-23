import type { NetworkAddress, NetworkStatus } from "@codeden/contracts";
import { act, fireEvent, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { NetworkSettings } from "@/components/settings/sections-network";
import { createMockClient } from "@/lib/api/mock";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const address = (kind: NetworkAddress["kind"], url: string): NetworkAddress => ({
  kind,
  label: kind,
  interfaceName: null,
  host: new URL(url).hostname,
  url,
});
const local = address("local", "http://127.0.0.1:4318");
const lan = address("lan", "http://192.0.2.10:4318");
const tailscale = address("vpn", "https://desk.example-tailnet.ts.net");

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

const disabled = (el: Element) => (el as HTMLButtonElement).disabled;
const urls = () => screen.queryAllByTestId("network-address").map((card) => card.textContent ?? "");

afterEach(() => act(() => useLocaleStore.getState().setLanguage("en")));

describe("password access turned off", () => {
  it.each([
    ["no password", { passwordSet: false, enabled: false }, false],
    ["a saved password", { passwordSet: true, enabled: false }, true],
    ["a saved password that was switched on", { passwordSet: true, enabled: true }, true],
  ])("shows the switch off and unusable with %s", async (_name, status, saved) => {
    const { toggle } = await open(status);
    expect(toggle.getAttribute("data-state")).toBe("unchecked");
    expect(disabled(toggle)).toBe(true);
    expect(disabled(screen.getByTestId("network-password-input"))).toBe(true);
    expect(screen.getAllByText(/Password access is turned off/).length).toBeGreaterThan(0);
    expect(screen.queryByText("A password is saved, but it isn't used right now.") !== null).toBe(
      saved,
    );
  });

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

  it("keeps the Tailscale address and its QR code usable while the switch is off", async () => {
    await open({ enabled: false, addresses: [local, tailscale], candidates: [local, tailscale] });
    expect(urls().join(" ")).toContain(tailscale.url);
    expect(screen.getAllByTestId("qr-code").map((c) => c.getAttribute("data-value"))).toEqual([
      tailscale.url,
    ]);
    expect(screen.getByText(/Open the Tailscale address on your phone/)).toBeTruthy();
    expect(
      screen.getByText(/appears here when you turn on Tailscale mobile ingress\./),
    ).toBeTruthy();
  });

  it("does not offer a Wi-Fi address even when the stored switch is on", async () => {
    await open({ enabled: true, addresses: [local, lan], candidates: [local, lan] });
    expect(urls()).toHaveLength(1);
    expect(urls()[0]).toContain(local.url);
    expect(screen.getByText(/Right now only this computer/)).toBeTruthy();
    expect(screen.queryByTestId("qr-code")).toBeNull();
  });

  it("says the same on a screen opened from another device", async () => {
    const { toggle } = await open({ remote: true, passwordSet: true, enabled: true });
    expect(disabled(toggle)).toBe(true);
    expect(toggle.getAttribute("data-state")).toBe("unchecked");
    expect(
      screen.getByText("Password access is turned off. Connect your phone over Tailscale."),
    ).toBeTruthy();
    expect(screen.queryByTestId("network-password-input")).toBeNull();
  });

  it("speaks Korean", async () => {
    act(() => useLocaleStore.getState().setLanguage("ko"));
    await open({ passwordSet: true, enabled: true });
    expect(
      screen.getByText("비밀번호 접속은 꺼 두었어요. 휴대폰은 Tailscale로 연결하세요."),
    ).toBeTruthy();
    expect(screen.getByText("저장된 비밀번호가 있지만 지금은 쓰이지 않아요.")).toBeTruthy();
    expect(
      screen.getByText(/Tailscale 모바일 인그레스를 켜면 Tailscale 주소가 여기에 표시돼요\./),
    ).toBeTruthy();
    expect(document.body.textContent).not.toMatch(/Wi-Fi|비밀번호로 로그인|한 번만 로그인/);
  });
});
