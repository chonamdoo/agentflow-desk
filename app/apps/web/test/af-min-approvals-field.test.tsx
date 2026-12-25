import { act, render, screen } from "@testing-library/react";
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

  it("keeps showing a stored value outside the two choices", () => {
    const { select, options } = show(5);
    expect(select.value).toBe("5");
    expect(options).toEqual(["2", "3", "5"]);
  });
});
