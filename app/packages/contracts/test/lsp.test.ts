import { describe, expect, it } from "vitest";
import {
  LspErrorBodySchema,
  LspManagerStatusSchema,
  LspReadRequestSchema,
  LspReadResponseSchema,
  lspLanguageForPath,
} from "../src/lsp";

const range = {
  startLine: 2,
  startCharacter: 4,
  endLine: 2,
  endCharacter: 9,
  encoding: "utf-8",
};

describe("lsp contract", () => {
  it("maps file extensions to the server's snake_case language ids", () => {
    expect(lspLanguageForPath("src/main.rs")).toBe("rust");
    expect(lspLanguageForPath("web/App.TSX")).toBe("type_script");
    expect(lspLanguageForPath("a/b.mjs")).toBe("type_script");
    expect(lspLanguageForPath("build.gradle.kts")).toBe("kotlin");
    expect(lspLanguageForPath("Sources/App.swift")).toBe("swift");
    expect(lspLanguageForPath("README.md")).toBeNull();
    expect(lspLanguageForPath("Makefile")).toBeNull();
  });

  it("accepts only read-only query operations", () => {
    const ok = LspReadRequestSchema.safeParse({
      language: "rust",
      worktreeRoot: "/w",
      operation: "definition",
      path: "src/lib.rs",
      line: 0,
      character: 3,
    });
    expect(ok.success).toBe(true);
    const write = LspReadRequestSchema.safeParse({
      language: "rust",
      worktreeRoot: "/w",
      operation: "rename",
    });
    expect(write.success).toBe(false);
    const unknownKey = LspReadRequestSchema.safeParse({
      language: "rust",
      worktreeRoot: "/w",
      operation: "hover",
      rawMethod: "workspace/applyEdit",
    });
    expect(unknownKey.success).toBe(false);
  });

  it("parses a read response with locations and diagnostics", () => {
    const parsed = LspReadResponseSchema.parse({
      source: "lsp",
      language: "rust",
      worktreeRoot: "/w",
      operation: "diagnostics",
      supported: true,
      advertisedCapabilities: {
        definition: true,
        references: true,
        hover: true,
        documentSymbols: true,
        workspaceSymbols: true,
        diagnostics: true,
      },
      positionEncoding: "utf-16",
      pid: 42,
      locations: [{ path: "src/lib.rs", range }],
      symbols: [{ name: "main", kind: 12, path: "src/main.rs", range, containerName: null }],
      diagnostics: [
        {
          path: "src/lib.rs",
          severity: 1,
          code: "E0308",
          source: "rustc",
          message: "mismatched types",
          range,
          generation: 3,
          documentVersion: 1,
        },
      ],
      diagnosticsGeneration: 3,
      documentVersion: 1,
    });
    expect(parsed.diagnostics[0]?.code).toBe("E0308");
    expect(parsed.locations[0]?.range.startCharacter).toBe(4);
    expect(parsed.hover).toBeNull();
  });

  it("parses the status snapshot including install discovery", () => {
    const parsed = LspManagerStatusSchema.parse({
      enabled: true,
      disabledReason: null,
      policyDisabled: false,
      activeInstances: 0,
      instances: [],
      servers: [
        {
          language: "type_script",
          serverName: "typescript-language-server",
          installed: false,
          binaryPath: null,
          origin: null,
          compatibility: "not_installed",
          compatibilityReason: null,
          detectedVersion: null,
          requiredRuntime: "node",
          runtimeAvailable: true,
          directInstallSupported: false,
          manualGuide: {
            officialUrl: "https://example.invalid/ts",
            recommendedCommand: "npm i -g typescript-language-server",
            reason: "manual",
            rediscoverEndpoint: "/api/lsp/rediscover",
          },
          installState: "not_installed",
          lastInstallError: null,
          extraFromServer: 1,
        },
      ],
      totalSpawns: 3,
    });
    expect(parsed.servers[0]?.compatibility).toBe("not_installed");
    expect(parsed.servers[0]?.manualGuide.recommendedCommand).toContain("typescript");
  });

  it("reads nested and flat error bodies with fallback", () => {
    expect(
      LspErrorBodySchema.parse({
        error: { code: "lsp_disabled", message: "off", fallback: "Read/Grep/Glob" },
      }),
    ).toEqual({ code: "lsp_disabled", message: "off", fallback: "Read/Grep/Glob" });
    expect(LspErrorBodySchema.parse({ error: "lsp_owner_required", message: "no" })).toEqual({
      code: "lsp_owner_required",
      message: "no",
      fallback: null,
    });
  });
});
