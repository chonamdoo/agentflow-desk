import { execFileSync, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it } from "vitest";
import {
  analyzeRendererSource,
  DEFAULT_MAX_INLINE_DATA_URI_BYTES,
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
  it("flags all 6 uncleaned resource registrations inside useEffect and useLayoutEffect while allowing cleaned effects", () => {
    const badSource = [
      'import { useEffect, useLayoutEffect } from "react";',
      "export function LeakyPanel() {",
      "  useEffect(() => {",
      "    setInterval(() => {}, 1000);",
      "  }, []);",
      "  useLayoutEffect(() => {",
      "    const ro = new ResizeObserver(() => {});",
      "    ro.observe(document.body);",
      "    return () => {};",
      "  }, []);",
      "  useEffect(() => {",
      "    const mo = new MutationObserver(() => {});",
      "    mo.observe(document.body, { childList: true });",
      "    return 123 as unknown as void;",
      "  }, []);",
      "  useEffect(() => {",
      "    const io = new IntersectionObserver(() => {});",
      "    io.observe(document.body);",
      "  }, []);",
      "  useEffect(() => {",
      '    window.addEventListener("resize", () => {});',
      "    let cancelled = false;",
      "    return () => { cancelled = true; };",
      "  }, []);",
      "  useEffect(async () => {",
      `    new WebSocket(${wsUrlExpr});`,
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
    ]);

    const cleanSource = [
      'import { useEffect, useLayoutEffect } from "react";',
      "export function CleanPanel() {",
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
      "    const ctrl = new AbortController();",
      '    window.addEventListener("resize", () => {}, { signal: ctrl.signal });',
      "    return () => ctrl.abort();",
      "  }, []);",
      "  useEffect(() => {",
      '    window.addEventListener("load", () => {}, { once: true });',
      "  }, []);",
      "  useEffect(() => {",
      `    const ws = new WebSocket(${wsUrlExpr});`,
      "    return () => ws.close();",
      "  }, []);",
      "  return <div />;",
      "}",
    ].join("\n");

    expect(analyzeRendererSource(cleanSource, "apps/web/src/clean.tsx")).toEqual([]);
  });

  it("flags URL.createObjectURL without matching URL.revokeObjectURL in component, React.memo, or module scope", () => {
    const leakyComponent = [
      'import { memo } from "react";',
      "export const PreviewA = memo(function PreviewA({ blob }: { blob: Blob }) {",
      "  const url = URL.createObjectURL(blob);",
      "  return <img src={url} />;",
      "});",
      "export function PreviewB({ url }: { url: string }) {",
      "  URL.revokeObjectURL(url);",
      "  return <div />;",
      "}",
    ].join("\n");

    const compViolations = analyzeRendererSource(leakyComponent, "apps/web/src/preview.tsx");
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

  it("flags large inline media base64 literals and dynamic base64 state storage while allowing small SVG icons", () => {
    const hugeBase64 = "A".repeat(DEFAULT_MAX_INLINE_DATA_URI_BYTES + 128);
    const smallSvg = "PHN2Zz48L3N2Zz4=";
    const placeholder = `$${"{b64}"}`;
    const source = [
      'import { useState } from "react";',
      `const TINY_ICON = "data:image/svg+xml;base64,${smallSvg}";`,
      `const HUGE_IMG = "data:image/png;base64,${hugeBase64}";`,
      `const HUGE_VID = "data:video/mp4;base64,${hugeBase64}";`,
      "export function StudioFrame({ b64, canvas }: { b64: string; canvas: HTMLCanvasElement }) {",
      "  const [frame, setFrame] = useState<string>('');",
      "  const onCapture = () => {",
      `    setFrame(\`data:image/jpeg;base64,${placeholder}\`);`,
      "    setFrame(canvas.toDataURL('image/png'));",
      "  };",
      "  return <button onClick={onCapture}>{TINY_ICON}{HUGE_IMG}{HUGE_VID}{frame}</button>;",
      "}",
    ].join("\n");

    const violations = analyzeRendererSource(source, "apps/web/src/studio-frame.tsx");
    expect(violations.map((v) => v.ruleId)).toEqual([
      "large-inline-data-uri",
      "large-inline-data-uri",
      "large-inline-data-uri",
      "large-inline-data-uri",
    ]);
  });

  it("flags synchronous busy loops, render-path JSON.parse/stringify, and unguarded global listeners", () => {
    const badSource = [
      'import { memo } from "react";',
      'window.addEventListener("message", () => {});',
      "export const HeavyView = memo(({ raw }: { raw: string }) => {",
      "  const start = Date.now();",
      "  while (Date.now() - start < 50) {}",
      "  do {} while (performance.now() < 10);",
      "  const data = JSON.parse(raw);",
      '  document.addEventListener("keydown", () => {});',
      "  return <div>{JSON.stringify(data)}</div>;",
      "});",
    ].join("\n");

    const violations = analyzeRendererSource(badSource, "apps/web/src/heavy.tsx");
    expect(violations.map((v) => v.ruleId)).toEqual([
      "unguarded-global-listener",
      "render-sync-busy-loop",
      "render-sync-busy-loop",
      "render-heavy-json",
      "unguarded-global-listener",
      "render-heavy-json",
    ]);

    const cleanMemoized = [
      'import { useMemo } from "react";',
      "export function LightView({ raw }: { raw: string }) {",
      "  const parsed = useMemo(() => JSON.parse(raw), [raw]);",
      "  const onCopy = () => navigator.clipboard.writeText(JSON.stringify(parsed));",
      "  return <button onClick={onCopy}>Copy</button>;",
      "}",
    ].join("\n");

    expect(analyzeRendererSource(cleanMemoized, "apps/web/src/light.tsx")).toEqual([]);
  });

  it("supports --diff incremental mode, --forbid-raw-use-effect glob mode, and CLI exit codes (disable-to-fail)", () => {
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
    execFileSync("git", ["-C", repoRoot, "commit", "-q", "-m", "base"]);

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

    const diffOnly = scanRendererMemory(repoRoot, { diffBase: "HEAD" });
    expect(diffOnly.scannedFiles).toBe(1);
    expect(diffOnly.violationCount).toBe(0);

    const withForbid = scanRendererMemory(repoRoot, {
      diffBase: "HEAD",
      forbidRawUseEffectGlobs: ["apps/web/src/features/**"],
    });
    expect(withForbid.violationCount).toBe(1);
    expect(withForbid.violations[0]?.ruleId).toBe("forbid-raw-use-effect");

    const cliPass = spawnSync(
      process.execPath,
      [scriptPath, "--root", repoRoot, "--diff", "HEAD", "--json"],
      { encoding: "utf8" },
    );
    expect(cliPass.status).toBe(0);

    const cliFail = spawnSync(
      process.execPath,
      [
        scriptPath,
        "--root",
        repoRoot,
        "--diff",
        "HEAD",
        "--forbid-raw-use-effect",
        "apps/web/src/features/**",
        "--json",
      ],
      { encoding: "utf8" },
    );
    expect(cliFail.status).toBe(1);
    const parsedFail = JSON.parse(cliFail.stdout);
    expect(parsedFail.violationCount).toBe(1);

    const cliBadRef = spawnSync(
      process.execPath,
      [scriptPath, "--root", repoRoot, "--diff", "--evil-flag"],
      { encoding: "utf8" },
    );
    expect(cliBadRef.status).toBe(2);

    expect(matchGlob("features/**/*.tsx", "features/a/b/c.tsx")).toBe(true);
    expect(matchGlob("features/*.tsx", "features/a/b.tsx")).toBe(false);
  });

  it("audits existing apps/web/src non-mutatingly with deterministic output", () => {
    const appRoot = resolve(fileURLToPath(new URL("..", import.meta.url)));
    const first = scanRendererMemory(appRoot);
    const second = scanRendererMemory(appRoot);
    expect(first.schema).toBe("afdesk-renderer-memory-lint/1");
    expect(first.scannedFiles).toBeGreaterThan(100);
    expect(JSON.stringify(first)).toBe(JSON.stringify(second));
  });
});
