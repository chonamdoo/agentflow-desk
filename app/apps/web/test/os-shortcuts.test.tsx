import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { SettingsShortcuts } from "@/components/settings/shortcuts-section";
import { GlobalHaltControl } from "@/components/ui/halt";
import {
  formatCombo,
  formatComboParts,
  GLOBAL_HALT_COMBO,
  isMacPlatform,
  matchesCombo,
} from "@/lib/shortcuts";
import { renderWithClient } from "./utils";

describe("OS-aware keyboard shortcuts", () => {
  it("detects macOS vs Windows/Linux from userAgentData, platform, and userAgent", () => {
    expect(isMacPlatform({ userAgentData: { platform: "macOS" }, platform: "Win32" })).toBe(true);
    expect(isMacPlatform({ userAgentData: { platform: "Windows" }, platform: "MacIntel" })).toBe(
      false,
    );
    expect(isMacPlatform({ platform: "MacIntel" })).toBe(true);
    expect(isMacPlatform({ platform: "Win32" })).toBe(false);
    expect(isMacPlatform({ platform: "Linux x86_64" })).toBe(false);
    expect(isMacPlatform({ userAgent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)" })).toBe(
      true,
    );
    expect(isMacPlatform({ userAgent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64)" })).toBe(false);
    expect(isMacPlatform(null)).toBe(false);
  });

  it("formats combos with macOS symbols and Windows/Linux keycap labels", () => {
    expect(formatCombo("mod+k", { mac: true })).toBe("⌘K");
    expect(formatCombo("mod+k", { mac: false })).toBe("Ctrl+K");

    expect(formatCombo("mod+shift+l", { mac: true })).toBe("⌘⇧L");
    expect(formatCombo("mod+shift+l", { mac: false })).toBe("Ctrl+Shift+L");

    expect(formatCombo("alt+1", { mac: true })).toBe("⌥1");
    expect(formatCombo("alt+1", { mac: false })).toBe("Alt+1");

    expect(formatCombo("mod+\\", { mac: true })).toBe("⌘\\");
    expect(formatCombo("mod+\\", { mac: false })).toBe("Ctrl+\\");

    expect(formatCombo("mod", { mac: true })).toBe("⌘");
    expect(formatCombo("mod", { mac: false })).toBe("Ctrl");
    expect(formatCombo("alt", { mac: true })).toBe("⌥");
    expect(formatCombo("alt", { mac: false })).toBe("Alt");
    expect(formatCombo("ctrl", { mac: true })).toBe("⌃");
    expect(formatCombo("ctrl", { mac: false })).toBe("Ctrl");
    expect(formatCombo("shift", { mac: true })).toBe("⇧");
    expect(formatCombo("shift", { mac: false })).toBe("Shift");

    expect(formatCombo(GLOBAL_HALT_COMBO, { mac: true })).toBe("⌃⌥⌘.");
    expect(formatCombo(GLOBAL_HALT_COMBO, { mac: false })).toBe("Ctrl+Alt+.");

    expect(formatComboParts("mod+shift+m", { mac: true })).toEqual(["⌘", "⇧", "M"]);
    expect(formatComboParts("mod+shift+m", { mac: false })).toEqual(["Ctrl", "Shift", "M"]);
    expect(formatComboParts(GLOBAL_HALT_COMBO, { mac: true })).toEqual(["⌃", "⌥", "⌘", "."]);
    expect(formatComboParts(GLOBAL_HALT_COMBO, { mac: false })).toEqual(["Ctrl", "Alt", "."]);
  });

  it("matches metaKey on macOS and ctrlKey on Windows/Linux", () => {
    const key = (k: Partial<KeyboardEvent>) => ({
      key: "",
      code: "",
      ctrlKey: false,
      metaKey: false,
      shiftKey: false,
      altKey: false,
      ...k,
    });

    const cmdK = key({ key: "k", code: "KeyK", metaKey: true });
    const ctrlK = key({ key: "k", code: "KeyK", ctrlKey: true });
    expect(matchesCombo(cmdK, "mod+k", { mac: true })).toBe(true);
    expect(matchesCombo(ctrlK, "mod+k", { mac: true })).toBe(false);
    expect(matchesCombo(ctrlK, "mod+k", { mac: false })).toBe(true);
    expect(matchesCombo(cmdK, "mod+k", { mac: false })).toBe(false);

    const macHalt = key({ key: ".", code: "Period", ctrlKey: true, altKey: true, metaKey: true });
    const winHalt = key({ key: ".", code: "Period", ctrlKey: true, altKey: true });
    expect(matchesCombo(macHalt, GLOBAL_HALT_COMBO, { mac: true })).toBe(true);
    expect(matchesCombo(winHalt, GLOBAL_HALT_COMBO, { mac: true })).toBe(false);
    expect(matchesCombo(winHalt, GLOBAL_HALT_COMBO, { mac: false })).toBe(true);

    expect(matchesCombo(key({ key: "/", ctrlKey: true }), "/", { mac: false })).toBe(false);
    expect(matchesCombo(key({ key: "/", metaKey: true }), "/", { mac: true })).toBe(false);
    expect(matchesCombo(key({ key: "/" }), "/", { mac: true })).toBe(true);
    expect(matchesCombo(key({ key: "/" }), "/", { mac: false })).toBe(true);
  });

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
  it("recognizes Option characters and skips AltGraph", () => {
    const event = {
      key: "µ",
      code: "KeyM",
      ctrlKey: false,
      metaKey: false,
      altKey: true,
      shiftKey: false,
    };
    expect(matchesCombo(event, "alt+m", { mac: true })).toBe(true);
    expect(matchesCombo({ ...event, key: "Dead", code: "KeyI" }, "alt+i", { mac: true })).toBe(
      true,
    );
    expect(
      matchesCombo(
        { ...event, key: ".", code: "Period", ctrlKey: true, getModifierState: () => true },
        GLOBAL_HALT_COMBO,
        { mac: false },
      ),
    ).toBe(false);
  });
  it("respects printed symbols and layout-specific letters", () => {
    const e = {
      key: "v",
      code: "Period",
      metaKey: true,
      ctrlKey: false,
      altKey: false,
      shiftKey: false,
    };
    expect(matchesCombo(e, "mod+.", { mac: true })).toBe(false);
    expect(matchesCombo({ ...e, key: "w", code: "Comma" }, "mod+,", { mac: true })).toBe(false);
    expect(
      matchesCombo({ ...e, key: "/", code: "Digit7", shiftKey: true }, "mod+/", { mac: true }),
    ).toBe(true);
    expect(
      matchesCombo({ ...e, key: "+", code: "Equal", shiftKey: true }, "mod++", { mac: true }),
    ).toBe(true);
  });
  it("renders SettingsShortcuts with active OS indicator and macOS/Windows toggle", () => {
    renderWithClient(<SettingsShortcuts />);

    const activeOs = screen.getByTestId("shortcuts-active-os");
    expect(activeOs.textContent).toContain("Windows · Linux");
    expect(screen.queryByTestId("shortcuts-preview-notice")).toBeNull();

    const macBtn = screen.getByTestId("shortcuts-os-mac");
    const otherBtn = screen.getByTestId("shortcuts-os-other");
    expect(otherBtn.getAttribute("aria-pressed")).toBe("true");
    expect(macBtn.getAttribute("aria-pressed")).toBe("false");

    fireEvent.click(macBtn);
    expect(macBtn.getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByTestId("shortcuts-preview-notice").textContent).toContain("macOS");
    expect(screen.getAllByText("⌘").length).toBeGreaterThan(0);

    fireEvent.click(otherBtn);
    expect(screen.queryByTestId("shortcuts-preview-notice")).toBeNull();
    expect(screen.getAllByText("Ctrl").length).toBeGreaterThan(0);
  });

  it("renders OS-aware default halt shortcut in GlobalHaltControl", () => {
    render(<GlobalHaltControl active={false} />);
    expect(screen.getByText(formatCombo(GLOBAL_HALT_COMBO))).toBeTruthy();
  });
});
