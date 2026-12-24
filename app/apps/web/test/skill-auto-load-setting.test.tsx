import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SkillAutoLoadSetting } from "@/components/settings/skill-auto-load-setting";
import { createMockClient } from "@/lib/api/mock";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const toggle = () => screen.getByRole("switch", { name: "맞는 스킬 자동으로 넣기" });

describe("SkillAutoLoadSetting", () => {
  beforeEach(() => {
    act(() => useLocaleStore.getState().setLanguage("ko"));
  });
  afterEach(() => vi.restoreAllMocks());

  it("is on until it is turned off, then saves both ways", async () => {
    const client = createMockClient();
    const save = vi.spyOn(client, "updateSettings");
    renderWithClient(<SkillAutoLoadSetting />, client);
    expect(toggle().getAttribute("aria-checked")).toBe("true");

    fireEvent.click(toggle());
    await waitFor(() => expect(toggle().getAttribute("aria-checked")).toBe("false"));
    expect(save).toHaveBeenLastCalledWith({ skills: { autoLoad: false } });
    expect((await client.getSnapshot()).settings.skills?.autoLoad).toBe(false);

    await waitFor(() => expect((toggle() as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(toggle());
    await waitFor(() => expect(toggle().getAttribute("aria-checked")).toBe("true"));
    expect(save).toHaveBeenLastCalledWith({ skills: { autoLoad: true } });
  });

  it("keeps the saved value and says so when saving fails", async () => {
    const client = createMockClient();
    vi.spyOn(client, "updateSettings").mockRejectedValue(new Error("offline"));
    const failed = vi.spyOn(toast, "error");
    renderWithClient(<SkillAutoLoadSetting />, client);
    fireEvent.click(toggle());
    await waitFor(() => expect(failed).toHaveBeenCalledTimes(1));
    expect(toggle().getAttribute("aria-checked")).toBe("true");
  });
});
