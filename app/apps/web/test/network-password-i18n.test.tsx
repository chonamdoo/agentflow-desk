import { PASSWORD_RULE_TEXT, passwordProblem } from "@codeden/contracts";
import { act, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { NetworkPassword } from "@/components/settings/network-password";
import { translate } from "@/lib/i18n";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const REFUSED = [
  "short",
  "a1B2c3D4e5".repeat(30),
  "aaaaaaaaaaaaaaaaaaaa",
  "abcdefghijklmnopqrst",
  "password password monkey",
];

const korean = () => act(() => useLocaleStore.getState().setLanguage("ko"));

afterEach(() => act(() => useLocaleStore.getState().setLanguage("en")));

describe("network password in the screen language", () => {
  it("keeps the English rule identical to the contract text", () => {
    expect(translate("en", "settings.network.pw.rule", { min: 15 })).toBe(PASSWORD_RULE_TEXT);
  });

  it.each(REFUSED)("explains in Korean why %s is refused", async (password) => {
    const user = userEvent.setup();
    korean();
    renderWithClient(<NetworkPassword passwordSet={false} />);
    await user.click(screen.getByTestId("network-password-input"));
    await user.paste(password);
    expect(passwordProblem(password)).not.toBeNull();
    expect(screen.getByRole("alert").textContent).toMatch(/[가-힣]/);
    expect(screen.getByRole("alert").textContent).not.toMatch(/Use at|That /);
  });

  it("shows the English sentence from the rules on an English screen", async () => {
    const user = userEvent.setup();
    renderWithClient(<NetworkPassword passwordSet={false} />);
    for (const password of REFUSED) {
      await user.clear(screen.getByTestId("network-password-input"));
      await user.paste(password);
      expect(screen.getByRole("alert").textContent).toBe(passwordProblem(password));
    }
  });

  it("labels the field, the buttons and the generated password in Korean", async () => {
    const user = userEvent.setup();
    korean();
    renderWithClient(<NetworkPassword passwordSet />);
    const input = screen.getByLabelText("네트워크 접근 비밀번호");
    expect(input.getAttribute("placeholder")).toBe("새 비밀번호");
    expect(screen.getByRole("button", { name: "바꾸기" })).toBeTruthy();
    expect(screen.getByText(/15자 이상으로 정하세요/).textContent).toContain("로그아웃됩니다");
    await user.click(screen.getByRole("button", { name: "자동 만들기" }));
    const box = await screen.findByTestId("generated-password");
    expect(box.textContent).toContain("새 비밀번호(한 번만 보여 줍니다)");
    expect(within(box).getByRole("button", { name: "복사" })).toBeTruthy();
    expect(within(box).getByRole("button", { name: "저장했어요" })).toBeTruthy();
    expect(box.textContent).not.toMatch(/Copy|saved|password manager/);
  });
});
