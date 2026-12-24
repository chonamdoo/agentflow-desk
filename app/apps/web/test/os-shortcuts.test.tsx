import { describe, expect, it } from "vitest";
import { matchesCombo } from "@/lib/shortcuts";

describe("OS-aware keyboard shortcuts", () => {
  it.each([true, false])("rejects mixed and composing key events on mac=%s", (mac) => {
    const event = {
      key: "ㅏ",
      code: "KeyK",
      metaKey: mac,
      ctrlKey: !mac,
      altKey: false,
      shiftKey: false,
    };
    expect(matchesCombo(event, "mod+k", { mac })).toBe(true);
    expect(matchesCombo({ ...event, metaKey: true, ctrlKey: true }, "mod+k", { mac })).toBe(false);
    expect(matchesCombo({ ...event, isComposing: true }, "mod+k", { mac })).toBe(false);
    expect(matchesCombo({ ...event, keyCode: 229 }, "mod+k", { mac })).toBe(false);
    expect(
      matchesCombo({ ...event, key: ".", code: "Period", shiftKey: true }, "mod+.", { mac }),
    ).toBe(false);
    expect(matchesCombo({ ...event, key: "Enter", code: "Enter" }, "mod+enter", { mac })).toBe(
      true,
    );
    expect(
      matchesCombo(
        { ...event, key: "Enter", code: "Enter", metaKey: !mac, ctrlKey: mac },
        "mod+enter",
        { mac },
      ),
    ).toBe(false);
  });
});
