import { mkdirSync, mkdtempSync, renameSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import {
  BUILD_STAMP_FILENAME,
  checkWebBuildStamp,
  computeWebBuildHash,
  ensureWebDistBuilt,
  FORCE_BUILD_ENV,
} from "../e2e/support/build-stamp";
import { resolvePlaywrightWorkers } from "../e2e/support/playwright-workers";

function seedFixture(root: string) {
  const srcDir = join(root, "src");
  const webRoot = join(root, "web");
  const distDir = join(webRoot, "dist");
  const externalDir = join(root, "external");
  mkdirSync(srcDir, { recursive: true });
  mkdirSync(webRoot, { recursive: true });
  mkdirSync(externalDir, { recursive: true });
  writeFileSync(join(srcDir, "index.ts"), "export const a = 1;\n", "utf8");
  writeFileSync(join(externalDir, "tokens.json"), '{"color":"blue"}\n', "utf8");
  return {
    srcDir,
    webRoot,
    distDir,
    externalDir,
    stampPath: join(webRoot, BUILD_STAMP_FILENAME),
    inputPaths: ["src", "external"],
    optionalInputPaths: ["web/.env.local", "node_modules/.pnpm/lock.yaml"],
  };
}

function writeDist(distDir: string) {
  rmSync(distDir, { recursive: true, force: true });
  mkdirSync(join(distDir, "assets"), { recursive: true });
  writeFileSync(join(distDir, "assets", "app.js"), "console.log('ok');\n", "utf8");
  writeFileSync(
    join(distDir, "index.html"),
    '<!doctype html><html><head><script type="module" src="/assets/app.js"></script></head><body><a href="/">home</a></body></html>',
    "utf8",
  );
}

describe("resolvePlaywrightWorkers", () => {
  it("defaults to 1 when unset or blank", () => {
    expect(resolvePlaywrightWorkers(undefined)).toBe(1);
    expect(resolvePlaywrightWorkers("")).toBe(1);
    expect(resolvePlaywrightWorkers("   ")).toBe(1);
  });

  it("parses valid positive integers", () => {
    expect(resolvePlaywrightWorkers("1")).toBe(1);
    expect(resolvePlaywrightWorkers("4")).toBe(4);
    expect(resolvePlaywrightWorkers(" 8 ")).toBe(8);
  });

  it.each(["0", "-2", "1.5", "abc", "01", "99999999999999999999"])(
    "rejects invalid worker count %s",
    (raw) => {
      expect(() => resolvePlaywrightWorkers(raw)).toThrow("PLAYWRIGHT_WORKERS");
    },
  );
});

describe("build stamp hashing and caching", () => {
  let root = "";

  beforeEach(() => {
    root = mkdtempSync(join(tmpdir(), "af-build-stamp-"));
  });

  afterEach(() => {
    rmSync(root, { recursive: true, force: true });
  });

  it("is deterministic and sensitive to content, additions, deletions, renames, and env", () => {
    const fx = seedFixture(root);
    const hashOpts = {
      inputPaths: fx.inputPaths,
      optionalInputPaths: fx.optionalInputPaths,
      env: {},
    };
    const base = computeWebBuildHash(root, hashOpts);
    expect(computeWebBuildHash(root, hashOpts)).toBe(base);

    writeFileSync(join(fx.srcDir, "index.ts"), "export const a = 2;\n", "utf8");
    const edited = computeWebBuildHash(root, hashOpts);
    expect(edited).not.toBe(base);

    writeFileSync(join(fx.srcDir, "extra.ts"), "export const b = 1;\n", "utf8");
    const added = computeWebBuildHash(root, hashOpts);
    expect(added).not.toBe(edited);

    renameSync(join(fx.srcDir, "extra.ts"), join(fx.srcDir, "renamed.ts"));
    const renamed = computeWebBuildHash(root, hashOpts);
    expect(renamed).not.toBe(added);

    rmSync(join(fx.srcDir, "renamed.ts"));
    expect(computeWebBuildHash(root, hashOpts)).toBe(edited);

    expect(
      computeWebBuildHash(root, {
        ...hashOpts,
        env: { VITE_API_BASE: "https://example.test" },
      }),
    ).not.toBe(edited);
    expect(computeWebBuildHash(root, { ...hashOpts, env: { NODE_ENV: "production" } })).toBe(
      edited,
    );
    expect(computeWebBuildHash(root, { ...hashOpts, env: { NODE_ENV: "development" } })).not.toBe(
      edited,
    );
    expect(computeWebBuildHash(root, { ...hashOpts, env: { UNRELATED_VAR: "1" } })).toBe(edited);
  });

  it("invalidates when optional .env.local or pnpm lockfile changes", () => {
    const fx = seedFixture(root);
    const envLocalPath = join(fx.webRoot, ".env.local");
    const lockDir = join(root, "node_modules", ".pnpm");
    const lockPath = join(lockDir, "lock.yaml");
    let builds = 0;
    const runBuild = () => {
      builds += 1;
      writeDist(fx.distDir);
    };
    const ensure = () =>
      ensureWebDistBuilt({
        repoRoot: root,
        webRoot: fx.webRoot,
        inputPaths: fx.inputPaths,
        optionalInputPaths: fx.optionalInputPaths,
        env: {},
        runBuild,
      });

    expect(ensure()).toMatchObject({ built: true, reason: "missing-dist" });
    expect(ensure()).toMatchObject({ built: false, reason: "hash-match" });

    writeFileSync(envLocalPath, "VITE_FLAG=1\n", "utf8");
    expect(ensure()).toMatchObject({ built: true, reason: "hash-mismatch" });

    writeFileSync(envLocalPath, "VITE_FLAG=2\n", "utf8");
    expect(ensure()).toMatchObject({ built: true, reason: "hash-mismatch" });

    rmSync(envLocalPath);
    expect(ensure()).toMatchObject({ built: true, reason: "hash-mismatch" });

    mkdirSync(lockDir, { recursive: true });
    writeFileSync(lockPath, "lockfileVersion: '9.0'\n", "utf8");
    expect(ensure()).toMatchObject({ built: true, reason: "hash-mismatch" });

    writeFileSync(lockPath, "lockfileVersion: '9.1'\n", "utf8");
    expect(ensure()).toMatchObject({ built: true, reason: "hash-mismatch" });

    expect(ensure()).toMatchObject({ built: false, reason: "hash-match" });
    expect(builds).toBe(6);
  });

  it("follows symlinked input directories and fails closed on missing or empty inputs", () => {
    seedFixture(root);
    const targetDir = mkdtempSync(join(tmpdir(), "af-build-stamp-link-"));
    try {
      writeFileSync(join(targetDir, "asset.svg"), "<svg/>", "utf8");
      symlinkSync(targetDir, join(root, "linked"));
      const hash = computeWebBuildHash(root, {
        inputPaths: ["src", "linked"],
        optionalInputPaths: [],
        env: {},
      });
      expect(hash).toMatch(/^[0-9a-f]{64}$/);
    } finally {
      rmSync(targetDir, { recursive: true, force: true });
    }

    expect(() =>
      computeWebBuildHash(root, {
        inputPaths: ["src", "linked"],
        optionalInputPaths: [],
        env: {},
      }),
    ).toThrow();
    expect(() =>
      computeWebBuildHash(root, {
        inputPaths: ["does-not-exist"],
        optionalInputPaths: [],
        env: {},
      }),
    ).toThrow();
    mkdirSync(join(root, "empty-dir"));
    expect(() =>
      computeWebBuildHash(root, {
        inputPaths: ["empty-dir"],
        optionalInputPaths: [],
        env: {},
      }),
    ).toThrow("empty");
  });

  it("builds once, skips unchanged runs, and rebuilds on change, asset loss, force flag, or bad stamp", () => {
    const fx = seedFixture(root);
    let builds = 0;
    const runBuild = () => {
      builds += 1;
      writeDist(fx.distDir);
    };

    const first = ensureWebDistBuilt({
      repoRoot: root,
      webRoot: fx.webRoot,
      inputPaths: fx.inputPaths,
      optionalInputPaths: fx.optionalInputPaths,
      env: {},
      runBuild,
    });
    expect(first).toMatchObject({ built: true, reason: "missing-dist" });
    expect(builds).toBe(1);

    const second = ensureWebDistBuilt({
      repoRoot: root,
      webRoot: fx.webRoot,
      inputPaths: fx.inputPaths,
      optionalInputPaths: fx.optionalInputPaths,
      env: {},
      runBuild,
    });
    expect(second).toMatchObject({ built: false, reason: "hash-match", hash: first.hash });
    expect(builds).toBe(1);

    rmSync(join(fx.distDir, "assets"), { recursive: true, force: true });
    const missingAsset = ensureWebDistBuilt({
      repoRoot: root,
      webRoot: fx.webRoot,
      inputPaths: fx.inputPaths,
      optionalInputPaths: fx.optionalInputPaths,
      env: {},
      runBuild,
    });
    expect(missingAsset).toMatchObject({ built: true, reason: "missing-asset" });
    expect(builds).toBe(2);

    const forced = ensureWebDistBuilt({
      repoRoot: root,
      webRoot: fx.webRoot,
      inputPaths: fx.inputPaths,
      optionalInputPaths: fx.optionalInputPaths,
      env: { [FORCE_BUILD_ENV]: "1" },
      runBuild,
    });
    expect(forced).toMatchObject({ built: true, reason: "force-build" });
    expect(builds).toBe(3);

    writeFileSync(fx.stampPath, "{broken", "utf8");
    expect(
      checkWebBuildStamp(root, {
        distDir: fx.distDir,
        inputPaths: fx.inputPaths,
        optionalInputPaths: fx.optionalInputPaths,
        env: {},
      }),
    ).toMatchObject({ status: "stale", reason: "invalid-stamp" });

    writeFileSync(
      fx.stampPath,
      JSON.stringify({ schema: 99, hash: first.hash, builtAt: "2026-01-01T00:00:00.000Z" }),
      "utf8",
    );
    expect(
      checkWebBuildStamp(root, {
        distDir: fx.distDir,
        inputPaths: fx.inputPaths,
        optionalInputPaths: fx.optionalInputPaths,
        env: {},
      }),
    ).toMatchObject({ status: "stale", reason: "invalid-stamp" });

    const repaired = ensureWebDistBuilt({
      repoRoot: root,
      webRoot: fx.webRoot,
      inputPaths: fx.inputPaths,
      optionalInputPaths: fx.optionalInputPaths,
      env: {},
      runBuild,
    });
    expect(repaired).toMatchObject({ built: true, reason: "invalid-stamp" });
    expect(builds).toBe(4);

    writeFileSync(join(fx.externalDir, "tokens.json"), '{"color":"green"}\n', "utf8");
    const changed = ensureWebDistBuilt({
      repoRoot: root,
      webRoot: fx.webRoot,
      inputPaths: fx.inputPaths,
      optionalInputPaths: fx.optionalInputPaths,
      env: {},
      runBuild,
    });
    expect(changed).toMatchObject({ built: true, reason: "hash-mismatch" });
    expect(builds).toBe(5);
  });

  it("does not write a stamp when build fails or omits dist/index.html or referenced assets", () => {
    const fx = seedFixture(root);
    expect(() =>
      ensureWebDistBuilt({
        repoRoot: root,
        webRoot: fx.webRoot,
        inputPaths: fx.inputPaths,
        optionalInputPaths: fx.optionalInputPaths,
        env: {},
        runBuild: () => {
          throw new Error("boom");
        },
      }),
    ).toThrow("boom");

    expect(() =>
      ensureWebDistBuilt({
        repoRoot: root,
        webRoot: fx.webRoot,
        inputPaths: fx.inputPaths,
        optionalInputPaths: fx.optionalInputPaths,
        env: {},
        runBuild: () => {
          mkdirSync(fx.distDir, { recursive: true });
        },
      }),
    ).toThrow("index.html");

    expect(() =>
      ensureWebDistBuilt({
        repoRoot: root,
        webRoot: fx.webRoot,
        inputPaths: fx.inputPaths,
        optionalInputPaths: fx.optionalInputPaths,
        env: {},
        runBuild: () => {
          mkdirSync(fx.distDir, { recursive: true });
          writeFileSync(
            join(fx.distDir, "index.html"),
            '<script type="module" src="/assets/missing.js"></script>',
            "utf8",
          );
        },
      }),
    ).toThrow("missing referenced asset");

    expect(
      checkWebBuildStamp(root, {
        distDir: fx.distDir,
        inputPaths: fx.inputPaths,
        optionalInputPaths: fx.optionalInputPaths,
        env: {},
      }),
    ).toMatchObject({ status: "stale", reason: "missing-asset" });
  });
});
