import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { TokenSaverSettingsSection } from "@/components/settings/token-saver";
import { createMockClient } from "@/lib/api/mock";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

describe("TokenSaverSettingsSection", () => {
  afterEach(() => {
    vi.restoreAllMocks();
    useLocaleStore.setState({ language: "en" });
  });

  it("saves only the shown levels and keeps the stored orchestrator level", async () => {
    useLocaleStore.setState({ language: "en" });
    const client = createMockClient();
    await client.updateSettings({
      tokenSaver: { roles: { orchestrator: "ultra", pm: "lite", agent: "off" } },
    });
    const save = vi.spyOn(client, "updateSettings");
    renderWithClient(<TokenSaverSettingsSection />, client);

    const button = (name: string, row: number) =>
      screen.getAllByRole("button", { name })[row] as HTMLElement;
    await waitFor(() => expect(button("Lite", 1).getAttribute("aria-pressed")).toBe("true"));
    expect(screen.getAllByRole("button", { name: "Full" })).toHaveLength(3);
    expect(screen.getByText("Project chat")).toBeTruthy();
    expect(screen.getByText("Agent sessions")).toBeTruthy();

    fireEvent.click(button("Lite", 0));
    fireEvent.click(button("Full", 1));
    fireEvent.click(button("Default", 1));

    await waitFor(() => expect(save).toHaveBeenCalledTimes(3));
    expect(save.mock.calls.map(([patch]) => patch)).toEqual([
      { tokenSaver: { default: "lite" } },
      { tokenSaver: { roles: { pm: "full" } } },
      { tokenSaver: { roles: { agent: null } } },
    ]);
    await Promise.all(save.mock.results.map((result) => result.value));
    expect((await client.getSnapshot()).settings.tokenSaver.roles).toEqual({
      orchestrator: "ultra",
      pm: "full",
      agent: null,
    });
  });
});
