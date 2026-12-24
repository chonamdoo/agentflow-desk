import { describe, expect, it } from "vitest";
import { pickedRange, pickerLines } from "@/lib/diff-line-picker";
import { captureRange } from "@/lib/diff-review";

// Two hunks: old lines 10-13 and 30-31, new lines 10-14 and 31-32.
const patch = [
  "diff --git a/src/cart.ts b/src/cart.ts",
  "--- a/src/cart.ts",
  "+++ b/src/cart.ts",
  "@@ -10,4 +10,5 @@ export function useCart() {",
  "   const latest = useRef(0);",
  "-  const id = next();",
  "+  const requestId = next();",
  "+  latest.current = requestId;",
  "   load(id);",
  "",
  "@@ -30,2 +31,2 @@",
  "-  return items;",
  "+  return items ?? [];",
  " }",
].join("\n");

describe("pickedRange", () => {
  const lines = pickerLines(patch);

  it("is the range the diff view's own selection of those rows makes", () => {
    for (const [a, b] of [
      [0, 0],
      [1, 3],
      [4, 1],
      [5, 8],
      [6, 6],
    ] as const) {
      const range = pickedRange(lines, a, b);
      expect(range && captureRange(patch, range).range).toEqual(range);
    }
  });
});
