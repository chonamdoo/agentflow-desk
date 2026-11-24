import { chmodSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { resolveExecutable } from "../src/util/exec";
import {
  mergeShellPath,
  parseMarkedPath,
  resolvePosixShell,
  sanitizePosixPath,
} from "../src/util/login-shell-path";

const tempDirs: string[] = [];

afterEach(() => {
  for (const d of tempDirs.splice(0)) {
    rmSync(d, { recursive: true, force: true });
  }
});

describe("POSIX PATH hygiene", () => {
  it("drops empty, relative, dot, and control-char entries and normalizes duplicates", () => {
    const dirty =
      ".:./bin:../bin:node_modules/.bin::/opt/homebrew//bin/:/opt/homebrew/bin:/usr/local/../bin:/usr/bin:/bad\x00/bin:/bad\n/bin";
    expect(sanitizePosixPath(dirty)).toBe("/opt/homebrew/bin:/usr/bin");

    const merged = mergeShellPath(
      ".:./local:/app/bin:/usr/bin",
      "/opt/homebrew//bin:/usr/local/../bin:/bin:.:../evil",
    );
    expect(merged).toBe("/app/bin:/opt/homebrew/bin:/usr/bin:/bin");
  });

  it("extracts clean POSIX PATH from ANSI-decorated marked output and rejects NUL or relative-only values", () => {
    const mark = "_M_";
    expect(
      parseMarkedPath(
        `banner\n${mark}\n\x1b[32m/opt/homebrew/bin:/usr/bin\x1b[0m\n${mark}\n`,
        mark,
      ),
    ).toBe("/opt/homebrew/bin:/usr/bin");
    expect(parseMarkedPath(`${mark}\n.:./bin\n${mark}`, mark)).toBeNull();
    expect(parseMarkedPath(`${mark}\n/usr/bin\0/evil\n${mark}`, mark)).toBeNull();
  });

  it("validates POSIX SHELL against relative paths and control characters", () => {
    expect(resolvePosixShell("/bin/zsh")).toBe("/bin/zsh");
    expect(resolvePosixShell("zsh", "/bin/sh")).toBe("/bin/sh");
    expect(resolvePosixShell("/bin/zsh\n/evil", "/bin/sh")).toBe("/bin/sh");
    expect(resolvePosixShell("/bin/zsh\0", "/bin/zsh")).toBe("/bin/zsh");
  });

  it.runIf(process.platform !== "win32")(
    "never resolves bare commands from relative PATH entries on POSIX",
    () => {
      const root = mkdtempSync(path.join(tmpdir(), "codeden-path-hygiene-"));
      tempDirs.push(root);
      const safeDir = path.join(root, "safe-bin");
      const decoyDir = path.join(root, "decoy");
      mkdirSync(safeDir, { recursive: true });
      mkdirSync(decoyDir, { recursive: true });

      const decoyTool = path.join(decoyDir, "af-hygiene-probe");
      const safeTool = path.join(safeDir, "af-hygiene-probe");
      writeFileSync(decoyTool, "#!/bin/sh\necho decoy\n");
      writeFileSync(safeTool, "#!/bin/sh\necho safe\n");
      chmodSync(decoyTool, 0o755);
      chmodSync(safeTool, 0o755);

      const originalCwd = process.cwd();
      try {
        process.chdir(decoyDir);
        const found = resolveExecutable("af-hygiene-probe", {
          pathEnv: `.:./:${safeDir}`,
          platform: "darwin",
        });
        expect(found).toEqual({ kind: "native", path: safeTool });

        const onlyRelative = resolveExecutable("af-hygiene-probe", {
          pathEnv: ".:./:decoy",
          platform: "linux",
        });
        expect(onlyRelative).toBeUndefined();
      } finally {
        process.chdir(originalCwd);
      }
    },
  );
});
