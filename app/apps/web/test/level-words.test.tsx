import { AutonomyLevel } from "@codeden/contracts";
import { fireEvent, screen } from "@testing-library/react";
import { expect, it } from "vitest";
import { AutonomyPicker } from "@/components/composer/pickers";
import { createMockClient } from "@/lib/api/mock";
import { enPages } from "@/lib/i18n/messages/en-pages";
import { koPages } from "@/lib/i18n/messages/ko-pages";
import { SettingsPage } from "@/routes/settings";
import { renderWithClient } from "./utils";

it("says the same about each level in settings and in the composer", async () => {
  renderWithClient(
    <>
      <SettingsPage section="autonomy" />
      <AutonomyPicker value="auto" onChange={() => {}} />
    </>,
    createMockClient(),
    { withRouter: true },
  );
  const cards = await screen.findByTestId("autonomy-cards");
  fireEvent.keyDown(screen.getByRole("button", { name: "Permissions" }), { key: "Enter" });
  const items = await screen.findAllByRole("menuitem");
  expect(items).toHaveLength(AutonomyLevel.options.length);
  AutonomyLevel.options.forEach((level, index) => {
    const said = enPages[`composer.levelHint.${level}`];
    expect(cards.querySelector(`[data-autonomy-level="${level}"]`)?.textContent).toContain(said);
    expect(items[index]?.textContent).toContain(said);
  });
});

it("keeps what Auto said before", () => {
  expect(koPages["composer.levelHint.auto"]).toBe(
    "작업 공간 안에서 진행하고 위험한 작업만 승인을 요청해요.",
  );
  expect(enPages["composer.levelHint.auto"]).toBe(
    "Works freely in its worktree and asks only for risky actions.",
  );
});
