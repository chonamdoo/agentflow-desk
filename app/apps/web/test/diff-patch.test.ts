import { getSingularPatch } from "@pierre/diffs";
import { expect, it } from "vitest";
import { drawablePatch } from "@/lib/diff-patch";

it.each([
  ["new", "--- /dev/null\n+++ b/a.ts\n@@ -0,0 +1 @@\n+a\n"],
  ["deleted", "--- a/a.ts\n+++ /dev/null\n@@ -1 +0,0 @@\n-a\n"],
  ["change", "--- a/a.ts\n+++ b/a.ts\n@@ -1 +1 @@\n-a\n+b\n"],
])("draws a %s file from headers that carry no mode line", (type, body) => {
  const patch = drawablePatch({
    path: "a.ts",
    change: "modify",
    additions: 1,
    deletions: 1,
    binary: false,
    patch: `diff --git a/a.ts b/a.ts\n${body}`,
  });
  expect(getSingularPatch(patch ?? "").type).toBe(type);
});
