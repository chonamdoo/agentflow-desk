import { afterEach, describe, expect, it } from "vitest";
import { captureRange, fenceFor, formatReviewMessage, type ReviewEntry } from "@/lib/diff-review";
import {
  hasUnsavedEdit,
  type ReviewComment,
  savedComments,
  sessionComments,
  useDiffReviewStore,
} from "@/stores/diff-review";

// Old file lines 10-16, new file lines 10-17; two hunks.
const patch = [
  "diff --git a/src/cart.ts b/src/cart.ts",
  "index 1111111..2222222 100644",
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
  "\\ No newline at end of file",
  "",
].join("\n");

describe("captureRange", () => {
  it("quotes a range on the old side, context included", () => {
    const { range, quote } = captureRange(patch, {
      start: 10,
      side: "deletions",
      end: 11,
      endSide: "deletions",
    });
    expect(range).toEqual({ start: 10, side: "deletions", end: 11, endSide: "deletions" });
    expect(quote).toEqual(["   const latest = useRef(0);", "-  const id = next();"]);
  });

  it("quotes a range from a deleted line to an added line", () => {
    const { range, quote } = captureRange(patch, {
      start: 11,
      side: "deletions",
      end: 12,
      endSide: "additions",
    });
    expect(range).toEqual({ start: 11, side: "deletions", end: 12, endSide: "additions" });
    expect(quote).toEqual([
      "-  const id = next();",
      "+  const requestId = next();",
      "+  latest.current = requestId;",
    ]);
  });
});

describe("formatReviewMessage", () => {
  const entry = (path: string, start: number, body: string, quote = [`+line ${start}`]) =>
    ({
      path,
      range: { start, side: "additions", end: start, endSide: "additions" },
      quote,
      body,
    }) satisfies ReviewEntry;

  it("uses a fence the quoted code cannot close", () => {
    expect(fenceFor(["+const s = `x`;"])).toBe("```");
    expect(fenceFor(["+```ts", "+ ````"])).toBe("`````");
    const text = formatReviewMessage([entry("README.md", 1, "Close the block.", ["+```ts"])]);
    expect(text).toContain("````diff\n+```ts\n````\nClose the block.");
    expect(text.startsWith("1 review comment on your changes. Please address it.")).toBe(true);
  });
});

describe("diff review drafts", () => {
  const sid = "s1";
  const base: Omit<ReviewComment, "id" | "body" | "draft"> = {
    path: "src/a.ts",
    scopeKey: "session",
    range: { start: 1, side: "additions", end: 1, endSide: "additions" },
    quote: ["+x"],
  };
  const list = () => sessionComments(useDiffReviewStore.getState(), sid);
  afterEach(() => useDiffReviewStore.getState().clear(sid));

  it("starts with the editor open and counts a comment only once it is saved", () => {
    const store = useDiffReviewStore.getState();
    store.start(sid, base);
    const id = list()[0]?.id ?? "";
    expect(list()[0]).toMatchObject({ body: "", draft: "" });
    expect(savedComments(list())).toHaveLength(0);
    store.setDraft(sid, id, "  Use a map.  ");
    expect(hasUnsavedEdit(list())).toBe(true);
    store.save(sid, id);
    expect(list()[0]).toMatchObject({ body: "Use a map.", draft: undefined });
    expect(savedComments(list())).toHaveLength(1);
    expect(hasUnsavedEdit(list())).toBe(false);
  });

  it("drops a never-saved comment on cancel or an empty save, and keeps a saved one", () => {
    const store = useDiffReviewStore.getState();
    store.start(sid, base);
    store.cancel(sid, list()[0]?.id ?? "");
    expect(list()).toHaveLength(0);
    store.start(sid, base);
    store.save(sid, list()[0]?.id ?? "");
    expect(list()).toHaveLength(0);

    store.start(sid, base);
    const id = list()[0]?.id ?? "";
    store.setDraft(sid, id, "Keep me");
    store.save(sid, id);
    store.edit(sid, id);
    store.setDraft(sid, id, "Changed my mind");
    store.cancel(sid, id);
    expect(list()[0]).toMatchObject({ body: "Keep me", draft: undefined });
  });

  it("keeps drafts per session and removes only the given comments", () => {
    const store = useDiffReviewStore.getState();
    store.start(sid, base);
    store.start(sid, { ...base, path: "src/b.ts" });
    store.start("s2", base);
    const [first] = list();
    store.remove(sid, [first?.id ?? ""]);
    expect(list().map((c) => c.path)).toEqual(["src/b.ts"]);
    expect(sessionComments(useDiffReviewStore.getState(), "s2")).toHaveLength(1);
    store.clear("s2");
  });
});
