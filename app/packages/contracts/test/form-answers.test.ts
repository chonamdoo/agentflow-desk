import { describe, expect, it } from "vitest";
import { answerFormatName, MAX_NUMBER_CHARS, parseNumberAnswer, parseYesNo } from "../src";

describe("form answers", () => {
  it("reads numbers as people write them, and nothing else", () => {
    expect(parseNumberAnswer("2.5", "number")).toBe(2.5);
    expect(parseNumberAnswer(".5", "number")).toBe(0.5);
    expect(parseNumberAnswer("+3", "integer")).toBe(3);
    expect(parseNumberAnswer("1e3", "integer")).toBe(1000);
    expect(parseNumberAnswer("1,000", "integer")).toBe(1000);
    expect(parseNumberAnswer("-1,234,567.25", "number")).toBe(-1234567.25);
    expect(parseNumberAnswer("1 000", "number")).toBe(1000);
    expect(parseNumberAnswer("1_000", "number")).toBe(1000);
    // A comma that may be a decimal point, mixed separators, words, units, hex: not guessed.
    for (const text of ["1,5", "1,000 000", "1.000,5", "five", "10 items", "0x10", "", "1e999"]) {
      expect(parseNumberAnswer(text, "number")).toBeUndefined();
    }
    expect(parseNumberAnswer("2.5", "integer")).toBeUndefined();
    expect(parseNumberAnswer("9007199254740993", "integer")).toBeUndefined();
    // Non-breaking spaces, as some keyboards and pasted text group thousands.
    expect(parseNumberAnswer("1\u00a0000", "number")).toBe(1000);
    expect(parseNumberAnswer("1\u202f000\u202f000", "integer")).toBe(1000000);
  });

  it("turns down text too long to be a typed number before any pattern runs", () => {
    const longest = `0.${"5".repeat(MAX_NUMBER_CHARS - 2)}`;
    expect(parseNumberAnswer(longest, "number")).toBe(0.5555555555555556);
    expect(parseNumberAnswer(`${longest}5`, "number")).toBeUndefined();
    // A long digit run with a stray character at the end: once slow to reject, now refused.
    expect(parseNumberAnswer(`${"1".repeat(30_000)}x`, "number")).toBeUndefined();
    expect(parseNumberAnswer(`${"1".repeat(MAX_NUMBER_CHARS - 1)}x`, "number")).toBeUndefined();
  });

  it("reads yes and no", () => {
    expect(["Yes", "y", "TRUE", "on", "1"].map(parseYesNo)).toEqual([true, true, true, true, true]);
    expect(["No", "n", "false", "off", "0"].map(parseYesNo)).toEqual([
      false,
      false,
      false,
      false,
      false,
    ]);
    expect(parseYesNo("maybe")).toBeUndefined();
    expect(answerFormatName("integer")).toBe("a whole number");
  });
});
