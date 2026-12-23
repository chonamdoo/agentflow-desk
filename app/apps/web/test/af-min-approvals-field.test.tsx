import { act, fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { AfMinApprovalsField } from "@/components/af/af-min-approvals-field";
import { useLocaleStore } from "@/stores/locale";

function show(value: number | null, disabled = false) {
  const onChange = vi.fn();
  const view = render(
    <AfMinApprovalsField value={value} disabled={disabled} onChange={onChange} />,
  );
  const select = screen.getByTestId<HTMLSelectElement>("af-inspector-min-approvals");
  return { select, onChange, view, options: [...select.options].map((option) => option.value) };
}

describe("AfMinApprovalsField", () => {
  beforeEach(() => {
    act(() => useLocaleStore.getState().setLanguage("ko"));
  });

  it("shows 2 for a file without the value and reports only what the person picks", () => {
    const { select, onChange, options } = show(null);
    expect(select.value).toBe("2");
    expect(options).toEqual(["2", "3"]);
    expect(onChange).not.toHaveBeenCalled();
    fireEvent.change(select, { target: { value: "3" } });
    expect(onChange.mock.calls).toEqual([[3]]);
  });

  it("keeps showing a stored value outside the two choices", () => {
    const { select, options } = show(5);
    expect(select.value).toBe("5");
    expect(options).toEqual(["2", "3", "5"]);
  });

  it("cannot be changed in a read-only flow", () => {
    expect(show(2, true).select.disabled).toBe(true);
  });

  it("says that missing reviewers stop the review only when more than two are needed", () => {
    const { view } = show(3);
    expect(screen.getByRole("status").textContent).toContain("3명");
    view.unmount();
    show(2);
    expect(screen.queryByRole("status")).toBeNull();
  });
});
