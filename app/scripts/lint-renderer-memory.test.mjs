import { execFileSync, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it } from "vitest";
import {
  analyzeRendererSource,
  DEFAULT_MAX_INLINE_DATA_URI_CHARS,
  matchGlob,
  scanRendererMemory,
} from "./lint-renderer-memory.mjs";

const tempDirs = [];
const wsUrlExpr = '["wss:", "", "example.com"].join("/")';

afterEach(() => {
  for (const dir of tempDirs.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
});

function createTempApp(files) {
  const root = mkdtempSync(join(tmpdir(), "renderer-mem-lint-test-"));
  tempDirs.push(root);
  for (const [rel, content] of Object.entries(files)) {
    const full = join(root, rel);
    mkdirSync(join(full, ".."), { recursive: true });
    writeFileSync(full, content, "utf8");
  }
  return root;
}

describe("lint-renderer-memory AST static guard", () => {
  it("flags uncleaned effect resources including fake cleanups, nested IIFEs, early returns, and multi-registrations while allowing valid teardowns", () => {
    const badSource = [
      'import { useEffect, useLayoutEffect } from "react";',
      "export function LeakyPanel({ skip }: { skip: boolean }) {",
      "  useEffect(() => {",
      "    setInterval(() => {}, 1000);",
      '    return () => { console.log("not a cleanup"); };',
      "  }, []);",
      "  useEffect(() => {",
      "    const n = 5;",
      "    setInterval(() => {}, 1000);",
      "    return n as unknown as void;",
      "  }, []);",
      "  useLayoutEffect(() => {",
      "    const ro = new ResizeObserver(() => {});",
      "    ro.observe(document.body);",
      "    return () => {};",
      "  }, []);",
      "  useEffect(() => {",
      "    const mo = new MutationObserver(() => {});",
      "    if (skip) return;",
      "    return () => mo.disconnect();",
      "  }, [skip]);",
      "  useEffect(() => {",
      "    const id1 = setInterval(() => {}, 1000);",
      "    const id2 = setInterval(() => {}, 2000);",
      "    return () => clearInterval(id1);",
      "  }, []);",
      "  useEffect(() => {",
      "    (async () => {",
      `      new WebSocket(${wsUrlExpr});`,
      "    })();",
      "  }, []);",
      "  useEffect(() => {",
      "    const controller = new AbortController();",
      "    const { signal } = controller;",
      '    window.addEventListener("resize", () => {}, { signal });',
      "  }, []);",
      "  useEffect(() => {",
      "    const other = new AbortController();",
      '    window.addEventListener("scroll", () => {});',
      "    return () => other.abort();",
      "  }, []);",
      "  useEffect(() => {",
      "    setInterval(() => {}, 1000);",
      '    return console.log("x") as unknown as void;',
      "  }, []);",
      "  return <div />;",
      "}",
    ].join("\n");

    const badViolations = analyzeRendererSource(badSource, "apps/web/src/leaky.tsx");
    expect(badViolations.map((v) => v.ruleId)).toEqual([
      "uncleaned-effect-resource",
      "uncleaned-effect-resource",
      "uncleaned-effect-resource",
      "uncleaned-effect-resource",
      "uncleaned-effect-resource",
      "uncleaned-effect-resource",
      "uncleaned-effect-resource",
      "uncleaned-effect-resource",
      "uncleaned-effect-resource",
    ]);

    const cleanSource = [
      'import { useEffect, useLayoutEffect } from "react";',
      "export function CleanPanel({ signal }: { signal: AbortSignal }) {",
      "  useEffect(() => {",
      "    const id = setInterval(() => {}, 1000);",
      "    return () => clearInterval(id);",
      "  }, []);",
      "  useLayoutEffect(() => {",
      "    const ro = new ResizeObserver(() => {});",
      "    return () => ro.disconnect();",
      "  }, []);",
      "  useEffect(() => {",
      "    const mo = new MutationObserver(() => {});",
      "    const io = new IntersectionObserver(() => {});",
      "    return () => { mo.disconnect(); io.disconnect(); };",
      "  }, []);",
      "  useEffect(() => {",
      '    window.addEventListener("resize", () => {}, { signal });',
      "  }, [signal]);",
      "  useEffect(() => {",
      `    const ws = new WebSocket(${wsUrlExpr});`,
      '    ws.addEventListener("message", () => {});',
      "    return () => ws.close();",
      "  }, []);",
      "  return <div />;",
      "}",
    ].join("\n");

    expect(analyzeRendererSource(cleanSource, "apps/web/src/clean.tsx")).toEqual([]);
  });

  it("flags unrevoked URL.createObjectURL in export-default memo, bound aliases, and nested components without duplicates", () => {
    const leakyDefault = [
      'import { memo } from "react";',
      "const makeUrl = URL.createObjectURL.bind(URL);",
      "export default memo(function PreviewA({ blob }: { blob: Blob }) {",
      "  function NestedChild() {",
      "    const url = makeUrl(blob);",
      "    return <img src={url} />;",
      "  }",
      "  return <NestedChild />;",
      "});",
      "export function UnrelatedCleanup({ url }: { url: string }) {",
      "  URL.revokeObjectURL(url);",
      "  return <div />;",
      "}",
    ].join("\n");

    const compViolations = analyzeRendererSource(leakyDefault, "apps/web/src/preview.tsx");
    expect(compViolations.map((v) => v.ruleId)).toEqual(["unrevoked-object-url"]);

    const cleanComponent = [
      'import { useEffect, useState } from "react";',
      "export function SafePreview({ blob }: { blob: Blob }) {",
      "  const [src, setSrc] = useState<string | null>(null);",
      "  useEffect(() => {",
      "    const url = URL.createObjectURL(blob);",
      "    setSrc(url);",
      "    return () => URL.revokeObjectURL(url);",
      "  }, [blob]);",
      "  return src ? <img src={src} /> : null;",
      "}",
    ].join("\n");

    expect(analyzeRendererSource(cleanComponent, "apps/web/src/safe-preview.tsx")).toEqual([]);
  });

  it("flags concatenated large inline data URIs, FileReader.readAsDataURL state storage, variable indirection, and functional state updaters", () => {
    const half = "A".repeat(DEFAULT_MAX_INLINE_DATA_URI_CHARS / 2 + 128);
    const smallSvg = "PHN2Zz48L3N2Zz4=";
    const source = [
      'import { useState } from "react";',
      `const TINY_ICON = "data:image/svg+xml;base64,${smallSvg}";`,
      `const CONCAT_IMG = "data:image/png;base64," + "${half}" + "${half}";`,
      "export function StudioFrame({ file, canvas }: { file: File; canvas: HTMLCanvasElement }) {",
      "  const [frame, setFrame] = useState<string>('');",
      "  const onCapture = () => {",
      "    const snap = canvas.toDataURL('image/png');",
      "    setFrame(snap);",
      "    setFrame(() => canvas.toDataURL('image/jpeg'));",
      "    const reader = new FileReader();",
      "    reader.onload = () => setFrame(String(reader.result));",
      "    reader.readAsDataURL(file);",
      "  };",
      "  return <button onClick={onCapture}>{TINY_ICON}{CONCAT_IMG}{frame}</button>;",
      "}",
    ].join("\n");

    const violations = analyzeRendererSource(source, "apps/web/src/studio-frame.tsx");
    expect(violations.map((v) => v.ruleId)).toEqual([
      "large-inline-data-uri",
      "large-inline-data-uri",
      "large-inline-data-uri",
      "large-inline-data-uri",
    ]);

    const cleanTextReader = [
      'import { useState } from "react";',
      "export function TextLoader({ file }: { file: File }) {",
      "  const [text, setText] = useState<string>('');",
      "  const onRead = () => {",
      "    const reader = new FileReader();",
      "    reader.onload = () => setText(String(reader.result));",
      "    reader.readAsText(file);",
      "  };",
      "  return <button onClick={onRead}>{text}</button>;",
      "}",
    ].join("\n");
    expect(analyzeRendererSource(cleanTextReader, "apps/web/src/text-loader.tsx")).toEqual([]);
  });

  it("flags busy loops including while(1), render-path JSON, and global listeners while allowing frame-budget chunk loops and non-exported helper functions", () => {
    const badSource = [
      'window.addEventListener("message", () => {});',
      'self.addEventListener("message", () => {});',
      'document.body.addEventListener("click", () => {});',
      "namespace RuntimeNs {",
      '  window.addEventListener("hashchange", () => {});',
      "}",
      "export function HeavyView({ raw }: { raw: string }) {",
      "  while (1) {}",
      "  const start = Date.now();",
      "  while (Date.now() - start < 50) {}",
      "  const data = JSON.parse(raw);",
      '  document.addEventListener("keydown", () => {});',
      "  return <div>{JSON.stringify(data)}</div>;",
      "}",
    ].join("\n");

    const violations = analyzeRendererSource(badSource, "apps/web/src/heavy.tsx");
    expect(violations.map((v) => v.ruleId)).toEqual([
      "unguarded-global-listener",
      "unguarded-global-listener",
      "unguarded-global-listener",
      "unguarded-global-listener",
      "render-sync-busy-loop",
      "render-sync-busy-loop",
      "render-heavy-json",
      "unguarded-global-listener",
      "render-heavy-json",
    ]);

    const cleanFrameBudget = [
      'import { useMemo } from "react";',
      "function attachLater() {",
      '  window.addEventListener("resize", () => {});',
      "}",
      "export function LightView({ raw, queue }: { raw: string; queue: string[] }) {",
      "  const parsed = useMemo(() => JSON.parse(raw), [raw]);",
      "  const drain = () => {",
      "    const deadline = performance.now() + 8;",
      "    while (queue.length > 0 && performance.now() < deadline) {",
      "      queue.shift();",
      "    }",
      "  };",
      "  return <button onClick={() => { drain(); attachLater(); }}>{String(parsed)}</button>;",
      "}",
    ].join("\n");

    expect(analyzeRendererSource(cleanFrameBudget, "apps/web/src/light.tsx")).toEqual([]);
  });

  it("supports --diff via symlinked root, untracked files, symlinked CLI entry, and --forbid-raw-use-effect", () => {
    const scriptPath = fileURLToPath(new URL("./lint-renderer-memory.mjs", import.meta.url));
    const repoRoot = createTempApp({
      "apps/web/src/legacy/old-bad.tsx": [
        'import { useEffect } from "react";',
        "export function OldBad() {",
        "  useEffect(() => { setInterval(() => {}, 1000); }, []);",
        "  return <div />;",
        "}",
      ].join("\n"),
      "apps/web/src/features/new-clean.tsx": [
        'import { useEffect } from "react";',
        "export function NewClean() {",
        "  useEffect(() => {",
        "    const id = setInterval(() => {}, 1000);",
        "    return () => clearInterval(id);",
        "  }, []);",
        "  return <div />;",
        "}",
      ].join("\n"),
    });

    execFileSync("git", ["-C", repoRoot, "init", "-q"]);
    execFileSync("git", ["-C", repoRoot, "config", "user.email", "test@example.com"]);
    execFileSync("git", ["-C", repoRoot, "config", "user.name", "Test"]);
    execFileSync("git", ["-C", repoRoot, "add", "."]);
    execFileSync("git", [
      "-C",
      repoRoot,
      "-c",
      "commit.gpgsign=false",
      "-c",
      "core.hooksPath=/dev/null",
      "commit",
      "-q",
      "-m",
      "base",
    ]);

    writeFileSync(
      join(repoRoot, "apps/web/src/features/new-clean.tsx"),
      [
        'import { useEffect } from "react";',
        "export function NewClean() {",
        "  useEffect(() => {",
        "    const id = setInterval(() => {}, 2000);",
        "    return () => clearInterval(id);",
        "  }, []);",
        "  return <section />;",
        "}",
      ].join("\n"),
      "utf8",
    );
    writeFileSync(
      join(repoRoot, "apps/web/src/features/untracked-bad.tsx"),
      [
        'import { useEffect } from "react";',
        "export function UntrackedBad() {",
        "  useEffect(() => { setInterval(() => {}, 500); }, []);",
        "  return <div />;",
        "}",
      ].join("\n"),
      "utf8",
    );

    const symlinkParent = mkdtempSync(join(tmpdir(), "renderer-mem-symlink-"));
    tempDirs.push(symlinkParent);
    const outsideFile = join(symlinkParent, "outside-bad.tsx");
    writeFileSync(outsideFile, 'window.addEventListener("message", () => {});', "utf8");
    symlinkSync(outsideFile, join(repoRoot, "apps/web/src/features/symlink-escape.tsx"));
    const linkedRoot = join(symlinkParent, "linked-app");
    const linkedScript = join(symlinkParent, "linked-lint.mjs");
    symlinkSync(repoRoot, linkedRoot);
    symlinkSync(scriptPath, linkedScript);

    const diffWithUntracked = scanRendererMemory(linkedRoot, { diffBase: "HEAD" });
    expect(diffWithUntracked.scannedFiles).toBe(2);
    expect(diffWithUntracked.violations.map((v) => v.file)).toEqual([
      "apps/web/src/features/untracked-bad.tsx",
    ]);

    const cliSymlinkFail = spawnSync(
      process.execPath,
      [
        linkedScript,
        "--root",
        linkedRoot,
        "--diff",
        "HEAD",
        "--forbid-raw-use-effect",
        "apps/web/src/features/**",
        "--json",
      ],
      { encoding: "utf8", timeout: 15_000 },
    );
    expect(cliSymlinkFail.status).toBe(1);
    const parsedFail = JSON.parse(cliSymlinkFail.stdout);
    expect(parsedFail.violationCount).toBe(3);

    const cliBadBase = spawnSync(
      process.execPath,
      [linkedScript, "--root", linkedRoot, "--diff", "--evil"],
      { encoding: "utf8", timeout: 15_000 },
    );
    expect(cliBadBase.status).toBe(2);
    expect(() => scanRendererMemory(linkedRoot, { diffBase: "" })).toThrow();

    expect(matchGlob("features/**/*.tsx", "features/a/b/c.tsx")).toBe(true);
    expect(matchGlob("features/*.tsx", "features/a/b.tsx")).toBe(false);
  });

  it("audits existing apps/web/src non-mutatingly with deterministic findings", () => {
    const appRoot = resolve(fileURLToPath(new URL("..", import.meta.url)));
    const first = scanRendererMemory(appRoot);
    const second = scanRendererMemory(appRoot);
    expect(first.schema).toBe("afdesk-renderer-memory-lint/1");
    expect(first.scannedFiles).toBeGreaterThan(500);
    expect(first.violationCount).toBeGreaterThanOrEqual(3);
    expect(first.summaryByRule["render-heavy-json"]).toBeGreaterThanOrEqual(3);
    expect(JSON.stringify(first)).toBe(JSON.stringify(second));
  });
});
