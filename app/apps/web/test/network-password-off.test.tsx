import type { NetworkStatus } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { NetworkSettings } from "@/components/settings/sections-network";
import { ApiRequestError } from "@/lib/api/http";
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

  it("keeps saved password state on delete failure and clears it after confirmed success", async () => {
    act(() => useLocaleStore.getState().setLanguage("ko"));
    const user = userEvent.setup();
    const client = createMockClient();
    const base = await client.network.status();
    let passwordSet = true;
    vi.spyOn(client.network, "status").mockImplementation(async () => ({
      ...base,
      enabled: true,
      passwordSet,
    }));
    let rejectFirst!: (reason?: unknown) => void;
    const firstDelete = new Promise<void>((_, reject) => {
      rejectFirst = reject;
    });
    const deletePassword = vi
      .spyOn(client.network, "deletePassword")
      .mockImplementationOnce(() => firstDelete)
      .mockRejectedValueOnce(new ApiRequestError(405, "method_not_allowed", "Method Not Allowed"))
      .mockRejectedValueOnce(new ApiRequestError(0, "network", "Can't reach the AgentFlow server"))
      .mockImplementationOnce(async () => {
        passwordSet = false;
      });

    renderWithClient(<NetworkSettings />, client);
    const deleteBtn = await screen.findByTestId("network-password-delete-btn");
    expect(screen.getByText("이 비밀번호는 지금 접속을 보호하지 않아요.")).toBeTruthy();

    await user.click(deleteBtn);
    await screen.findByTestId("network-password-delete-dialog");
    expect(deletePassword).not.toHaveBeenCalled();
    await user.click(screen.getByTestId("network-password-delete-cancel"));
    expect(screen.queryByTestId("network-password-delete-dialog")).toBeNull();
    expect(deletePassword).not.toHaveBeenCalled();

    await user.click(deleteBtn);
    const confirmBtn = await screen.findByTestId("network-password-delete-confirm");
    await user.click(confirmBtn);
    await waitFor(() => expect((confirmBtn as HTMLButtonElement).disabled).toBe(true));
    await user.click(confirmBtn);
    expect(deletePassword).toHaveBeenCalledTimes(1);

    await act(async () => {
      rejectFirst(new ApiRequestError(404, "not_found", "Not Found"));
    });
    expect((await screen.findByTestId("network-password-delete-error")).textContent).toBe(
      "이 서버에서는 지울 수 없어요",
    );
    expect(screen.getByText("저장된 비밀번호가 있지만 지금은 쓰이지 않아요.")).toBeTruthy();

    await user.click(screen.getByTestId("network-password-delete-confirm"));
    await waitFor(() => expect(deletePassword).toHaveBeenCalledTimes(2));
    expect((await screen.findByTestId("network-password-delete-error")).textContent).toBe(
      "이 서버에서는 지울 수 없어요",
    );
    expect(screen.getByText("저장된 비밀번호가 있지만 지금은 쓰이지 않아요.")).toBeTruthy();

    await user.click(screen.getByTestId("network-password-delete-confirm"));
    await waitFor(() => expect(deletePassword).toHaveBeenCalledTimes(3));
    expect((await screen.findByTestId("network-password-delete-error")).textContent).toContain(
      "비밀번호를 지우지 못했어요",
    );
    expect(screen.getByText("저장된 비밀번호가 있지만 지금은 쓰이지 않아요.")).toBeTruthy();

    await user.click(screen.getByTestId("network-password-delete-confirm"));
    await waitFor(() => expect(screen.queryByTestId("network-password-delete-btn")).toBeNull());
    expect(screen.queryByTestId("network-password-delete-dialog")).toBeNull();
    expect(screen.queryByText("이 비밀번호는 지금 접속을 보호하지 않아요.")).toBeNull();
    expect(screen.queryByText("저장된 비밀번호가 있지만 지금은 쓰이지 않아요.")).toBeNull();
  });

  it("hides password delete controls on a remote device", async () => {
    const client = createMockClient();
    const base = await client.network.status();
    vi.spyOn(client.network, "status").mockResolvedValue({
      ...base,
      enabled: true,
      passwordSet: true,
      remote: true,
    });
    const deletePassword = vi.spyOn(client.network, "deletePassword");

    renderWithClient(<NetworkSettings />, client);
    await screen.findByTestId("network-toggle");
    expect(screen.queryByTestId("network-password-input")).toBeNull();
    expect(screen.queryByTestId("network-password-delete-btn")).toBeNull();
    expect(screen.queryByTestId("network-password-delete-dialog")).toBeNull();
    expect(deletePassword).not.toHaveBeenCalled();
  });
});
