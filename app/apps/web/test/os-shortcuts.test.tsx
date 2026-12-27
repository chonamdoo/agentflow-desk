import { describe, expect, it } from "vitest";
import { isTyping, matchesCombo } from "@/lib/shortcuts";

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

describe("isTyping", () => {
  it.each([
    ['<input type="radio">', false],
    ['<input type="RADIO">', false],
    ['<input type="text">', true],
    ['<input type="search">', true],
    ["<input>", true],
    ["<textarea></textarea>", true],
  ])("reports %s as typing=%s", (html, typing) => {
    const host = document.createElement("div");
    host.innerHTML = html;
    expect(isTyping(host.firstElementChild)).toBe(typing);
  });
});
