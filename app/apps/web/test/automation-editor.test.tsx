import { fireEvent, screen, within } from "@testing-library/react";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { AutomationForm } from "@/components/automations/automation-form";
import { type AutomationDraft, blankDraft } from "@/components/automations/draft";
import { PermissionsField } from "@/components/automations/permissions-field";
import { renderWithClient } from "./utils";

const toast = vi.hoisted(() =>
  Object.assign(vi.fn(), { success: vi.fn(), error: vi.fn(), warning: vi.fn(), info: vi.fn() }),
);
vi.mock("sonner", () => ({ toast }));

function Harness({ onDraft }: { onDraft: (d: AutomationDraft) => void }) {
  const [draft, setDraft] = useState(blankDraft("auto"));
  return (
    <AutomationForm
      draft={draft}
      onChange={(d) => {
        setDraft(d);
        onDraft(d);
      }}
      projectTimezone="UTC"
      defaultAutonomy="auto"
      docKey="test"
      defaultWorkKey="automation:<name>"
    />
  );
}

describe("the automation editor", () => {
  it("sets permissions and warns about Full", () => {
    const onDraft = vi.fn();
    renderWithClient(<Harness onDraft={onDraft} />);
    const field = screen.getByTestId("permissions-field");
    fireEvent.click(within(field).getByRole("button", { name: /Read-only/ }));
    expect(onDraft.mock.lastCall?.[0].action.autonomy).toBe("read_only");
    fireEvent.click(within(field).getByRole("button", { name: /Full/ }));
    expect(screen.getByText(/even while nobody is watching/)).toBeTruthy();
    expect(within(field).getByRole("button", { name: /Supervised/ }).textContent).toMatch(
      /does not ask/,
    );
  });

  it("disables Read-only for a provider that can't enforce it", () => {
    renderWithClient(
      <PermissionsField value="auto" onChange={() => {}} readOnlySupported={false} />,
    );
    const readOnly = screen.getByRole("button", { name: /Read-only/ }) as HTMLButtonElement;
    expect(readOnly.disabled).toBe(true);
    expect(readOnly.textContent).toMatch(/can't enforce/);
  });
});
