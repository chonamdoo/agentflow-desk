import { describe, expect, it } from "vitest";
import { parsePsTable } from "../src/process/table";
import { parseProcessRows, treeIn } from "../src/process/tree";
import { life, row, rows } from "./process-tree-fixtures";

describe("treeIn", () => {
  it("on Windows, follows a parent id only to processes started during the parent's life", () => {
    expect(treeIn(rows, 100, { checkStarts: true, root: life })).toEqual([300, 600, 301]);
  });

  it("takes a running root's start from the table, and finds nothing for an unknown one", () => {
    const running = [row(100, 1, 10_000), ...rows];
    expect(treeIn(running, 100, { checkStarts: true })).toEqual([300, 400, 301]);
    expect(treeIn(rows, 100, { checkStarts: true })).toEqual([]);
  });

  it.each(["POSIX", "CIM"])(
    "bounds every parent edge to its observation in a mixed %s inventory",
    (inventory) => {
      const root = row(100, 1, 10_000);
      const parent = {
        ...row(200, 100, 12_000),
        observedAt: inventory === "POSIX" ? 19_000 : undefined,
      };
      const genuine = row(300, 200, 18_000);
      const fromReusedParent = row(400, 200, 19_500);
      const snapshot = [root, parent, genuine, fromReusedParent];
      expect(
        treeIn(snapshot, root.pid, {
          checkStarts: true,
          root: { startedAt: 10_000, endedAt: 20_000 },
          observedAt: inventory === "POSIX" ? 20_000 : 19_000,
          slackMs: 0,
        }),
      ).toEqual([parent.pid, genuine.pid]);
    },
  );

  it("follows parent ids as they are where orphans get a new parent (POSIX)", () => {
    expect(treeIn(rows, 100, { checkStarts: false })).toEqual([
      200, 300, 400, 500, 600, 201, 301, 302,
    ]);
  });

  it("parses the table with or without start times", () => {
    expect(parseProcessRows("  10   1 1794586311875\r\n11 10\nbad\n")).toEqual([
      row(10, 1, 1794586311875),
      row(11, 10, null),
    ]);
  });

  it("binds Darwin command lines to a stable precise start on both sides of ps", () => {
    const stamp = "Sat Nov 21 10:00:05 2026";
    const first = Date.parse(stamp) + 0.125;
    const before = [row(100, 1, first)];
    const output = `100 1 ${stamp} node runner.js --home /test`;
    expect(parsePsTable(output, { before, after: before })[0]?.startedAt).toBe(first);
    expect(
      parsePsTable(output, { before, after: [row(100, 1, first + 0.25)] })[0]?.startedAt,
    ).toBeNull();
    expect(parsePsTable(output, { before, after: [] })[0]?.startedAt).toBeNull();
  });
});
