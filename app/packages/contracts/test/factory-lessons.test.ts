import { describe, expect, it } from "vitest";
import { cleanLessons, isRetiredLesson, LESSON_MAX } from "../src";

/** The factory's lessons (§10.1, #326): what reviewers record and later briefs carry. */

describe("factory lessons", () => {
  it("clean submitted lessons: trimmed, masked, cut, deduped, at most three", () => {
    expect(
      cleanLessons([
        "  Add a changelog\n fragment.  ",
        "",
        "   ",
        "add a changelog fragment",
        "x".repeat(LESSON_MAX + 100),
        "Pass token=abc123secretvalue to the CLI",
        "A fourth lesson",
      ]),
    ).toEqual([
      "Add a changelog fragment.",
      `${"x".repeat(LESSON_MAX - 1)}…`,
      "Pass token=*** to the CLI",
    ]);
    expect(cleanLessons([])).toEqual([]);
    for (const text of cleanLessons(["y".repeat(5_000)])) {
      expect(text.length).toBeLessThanOrEqual(LESSON_MAX);
    }
  });

  it("retire advice to clear CodeDen's internal variables before tests (#422)", () => {
    const retired = [
      "Unset CODEDEN_HOME and CODEDEN_DEPS_INSTALLER before running tests.",
      "Run the suite with env -u CODEDEN_DEPS_INSTALLER -u CODEDEN_HOME pnpm test.",
      "On Windows, Remove-Item Env:CODEDEN_* before pnpm test.",
      "Agent sessions inherit CODEDEN_DEPS_INSTALLER; unset it before running provider tests.",
      "Clear the inherited CODEDEN* variables so vitest uses its temp homes.",
    ];
    for (const text of retired) expect(isRetiredLesson(text), text).toBe(true);
    for (const text of [
      "Don't remove the CODEDEN_* filter in agentEnv().",
      "Run the focused test file before the whole suite.",
      "Unset NODE_OPTIONS before running tests.",
      "Tests that need CODEDEN_HOME set it themselves.",
    ]) {
      expect(isRetiredLesson(text), text).toBe(false);
    }
    expect(cleanLessons([retired[0] as string, "Add a changelog fragment."])).toEqual([
      "Add a changelog fragment.",
    ]);
  });
});
