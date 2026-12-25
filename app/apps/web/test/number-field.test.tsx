import { describe, expect, it } from "vitest";
import { parseNumber } from "@/components/common/number-field";

/** A labelled number field over React state, reporting each value it passes on. */

describe("parseNumber", () => {
  it("reads whole numbers, decimals and leading zeros, and rejects the rest", () => {
    expect(parseNumber("")).toEqual({ kind: "empty" });
    expect(parseNumber("  ")).toEqual({ kind: "empty" });
    expect(parseNumber("05")).toEqual({ kind: "number", value: 5 });
    expect(parseNumber(" 12 ")).toEqual({ kind: "number", value: 12 });
    expect(parseNumber("-3")).toEqual({ kind: "number", value: -3 });
    expect(parseNumber("-0")).toEqual({ kind: "number", value: 0 });
    for (const bad of ["1.5", "1,5", "abc", "1e3", "1 000", "-", "+2"]) {
      expect(parseNumber(bad)).toEqual({ kind: "invalid" });
    }
    expect(parseNumber("1.5", true)).toEqual({ kind: "number", value: 1.5 });
    expect(parseNumber("1,5", true)).toEqual({ kind: "number", value: 1.5 });
    expect(parseNumber(".5", true)).toEqual({ kind: "number", value: 0.5 });
    expect(parseNumber("2.", true)).toEqual({ kind: "number", value: 2 });
    for (const bad of ["1.2.3", "1,000.5", ",", "1e3"]) {
      expect(parseNumber(bad, true)).toEqual({ kind: "invalid" });
    }
  });
});
