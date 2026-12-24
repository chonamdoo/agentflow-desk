import { describe, expect, it } from "vitest";
import { describeUnpushedWork, hasUnpushedWork } from "../src";

// Remote runners phase 4a (#309): a project's agent sessions can run in Docker containers.
describe("execution backends", () => {
  // #337: a container's clone is the only copy of what it hasn't pushed.

  it("describes unpushed work in a few words", () => {
    const none = { current: "main", uncommitted: 0, branches: [], stashes: 0 };
    expect(hasUnpushedWork(none)).toBe(false);
    expect(describeUnpushedWork(none)).toBe("");
    const one = { ...none, branches: [{ name: "codeden/fix", commits: 1 }] };
    expect(hasUnpushedWork(one)).toBe(true);
    expect(describeUnpushedWork(one)).toBe("1 unpushed commit on codeden/fix");
    expect(
      describeUnpushedWork({
        current: null,
        uncommitted: 3,
        branches: [
          { name: "codeden/fix", commits: 2 },
          { name: "HEAD", commits: 1 },
        ],
        stashes: 2,
      }),
    ).toBe(
      "2 unpushed commits on codeden/fix, 1 unpushed commit on a detached HEAD, uncommitted changes in 3 files and 2 stashes",
    );
    expect(describeUnpushedWork({ ...none, stashes: 1 })).toBe("1 stash");
  });
});
