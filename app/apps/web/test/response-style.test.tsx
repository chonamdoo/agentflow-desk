import { RESPONSE_STYLE_MAX_CUSTOM_CHARS } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { GeneralSettings } from "@/components/settings/sections-core";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey } from "@/lib/queries";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

afterEach(() => {
  act(() => useLocaleStore.getState().setLanguage("en"));
});

describe("ResponseStyleSettingsSection", () => {
  it("patches non-custom presets immediately, defers empty custom PATCH until apply, trims saved customText, and enforces 4000-char limit", async () => {
    act(() => useLocaleStore.getState().setLanguage("ko"));
    const base = createMockClient();
    const updateSettings = vi.fn(base.updateSettings.bind(base));
    const client = { ...base, updateSettings };

    const { queryClient } = renderWithClient(<GeneralSettings />, client, { withRouter: true });
    await waitFor(() => expect(queryClient.getQueryData(snapshotKey)).toBeDefined());

    const section = await screen.findByTestId("response-style-section");
    expect(within(section).getByRole("heading", { name: "응답 말투" })).toBeTruthy();

    const selector = within(section).getByTestId("response-style-preset-selector");
    const defaultBtn = within(selector).getByRole("button", { name: "쉬운 설명 · 간결체" });
    const conciseBtn = within(selector).getByRole("button", { name: "실용 · 핵심형" });
    const friendlyBtn = within(selector).getByRole("button", { name: "친근 · 협업형" });
    const customBtn = within(selector).getByRole("button", { name: "직접 입력" });
    const noneBtn = within(selector).getByRole("button", { name: "사용 안 함" });

    expect(defaultBtn.getAttribute("aria-pressed")).toBe("true");
    expect(within(section).getByTestId("response-style-preset-description").textContent).toBe(
      "기본 · 쉬운 말(ELI5)과 간결한 문장(ASD-STE100)으로 답변합니다.",
    );
    expect(within(section).queryByTestId("response-style-custom-textarea")).toBeNull();

    const example = () => within(section).queryByTestId("response-style-example")?.textContent;
    const inUse = () => within(section).queryByTestId("response-style-in-use")?.textContent;
    expect(example()).toBe("신청 화면에 모집 기간을 넣었어요. 검사 4개도 모두 통과했어요.");
    expect(inUse()).toBe("지금 이 말투를 쓰고 있어요.");

    fireEvent.click(conciseBtn);
    await waitFor(() => {
      expect(updateSettings).toHaveBeenCalledWith({ responseStyle: { preset: "concise" } });
      expect(conciseBtn.getAttribute("aria-pressed")).toBe("true");
      expect(within(section).getByTestId("response-style-preset-description").textContent).toBe(
        "결론·근거·다음 행동만 군더더기 없이 짧게 답변합니다.",
      );
    });

    fireEvent.click(friendlyBtn);
    await waitFor(() => {
      expect(updateSettings).toHaveBeenCalledWith({ responseStyle: { preset: "friendly" } });
      expect(within(section).getByTestId("response-style-preset-description").textContent).toBe(
        "부드럽고 협력적인 말투로 맥락과 선택지를 함께 안내합니다.",
      );
      expect(example()).toContain("이어서 안내 글도 고칠까요?");
    });

    fireEvent.click(noneBtn);
    await waitFor(() => {
      expect(updateSettings).toHaveBeenCalledWith({ responseStyle: { preset: "none" } });
      expect(within(section).getByTestId("response-style-preset-description").textContent).toBe(
        "별도 말투 지침 없이 모델 기본 말투와 공통 지침만 사용합니다.",
      );
      expect(example()).toBeUndefined();
      expect(inUse()).toBeUndefined();
    });

    const callsBeforeEmptyCustom = updateSettings.mock.calls.length;
    fireEvent.click(customBtn);
    expect(updateSettings.mock.calls.length).toBe(callsBeforeEmptyCustom);
    expect(customBtn.getAttribute("aria-pressed")).toBe("true");
    expect(within(section).getByTestId("response-style-preset-description").textContent).toBe(
      "직접 적은 말투 규칙을 Claude · Codex · Antigravity에 공통 적용합니다.",
    );

    const textarea = (await within(section).findByTestId(
      "response-style-custom-textarea",
    )) as HTMLTextAreaElement;
    const saveBtn = within(section).getByTestId("response-style-save-button") as HTMLButtonElement;
    expect(saveBtn.disabled).toBe(true);
    expect(example()).toBeUndefined();
    expect(inUse()).toBeUndefined();

    fireEvent.change(textarea, {
      target: { value: "  핵심 3줄 요약 후 변경 파일만 목록으로 알려줘.  " },
    });
    await waitFor(() => expect(saveBtn.disabled).toBe(false));

    fireEvent.click(saveBtn);
    await waitFor(() => {
      expect(updateSettings).toHaveBeenCalledWith({
        responseStyle: {
          preset: "custom",
          customText: "핵심 3줄 요약 후 변경 파일만 목록으로 알려줘.",
        },
      });
      expect(saveBtn.disabled).toBe(true);
      expect(inUse()).toBe("지금 이 말투를 쓰고 있어요.");
    });

    fireEvent.change(textarea, { target: { value: "   " } });
    expect(saveBtn.disabled).toBe(true);
    expect(inUse()).toBeUndefined();

    fireEvent.change(textarea, {
      target: { value: "가".repeat(RESPONSE_STYLE_MAX_CUSTOM_CHARS + 1) },
    });
    expect(saveBtn.disabled).toBe(true);
    expect(within(section).getByTestId("response-style-char-count").textContent).toContain("4000");

    fireEvent.click(defaultBtn);
    await waitFor(() => {
      expect(within(section).queryByTestId("response-style-custom-textarea")).toBeNull();
    });

    fireEvent.click(customBtn);
    await waitFor(() => {
      expect(updateSettings).toHaveBeenLastCalledWith({ responseStyle: { preset: "custom" } });
      expect(within(section).getByTestId("response-style-custom-textarea")).toBeTruthy();
    });
  });
});
