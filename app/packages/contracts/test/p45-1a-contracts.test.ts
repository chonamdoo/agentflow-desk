import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import {
  CommitInstallRequestSchema,
  ImportFormatSchema,
  isPublicHttpsUrl,
  isValidPinnedEndpointIp,
  P45_SCENARIO_LIMITS,
  P45ActionClassSchema,
  P45BotRunDomainSchema,
  PinnedLanEndpointSchema,
  ProposedHttpToolSpecV1Schema,
  ScenarioPackV1Schema,
  ScenarioSkillPinSchema,
} from "../src/p45-scenarios";
import {
  P45_SKILL_LIMITS,
  PROGRESSIVE_SKILL_META_TOOLS,
  SkillFrontmatterMetadataSchema,
  SkillStage1DiscoveryViewSchema,
  SkillStage2ActivateResultSchema,
  SkillStage3ReferenceResultSchema,
  SkillStage3ScriptResultSchema,
} from "../src/p45-skills";

const contractsSrcDir = resolve(fileURLToPath(new URL("../src", import.meta.url)));

describe("P4.5-1A Contracts (Scenarios, 12 ActionClass, PinnedLanEndpoint & Progressive Skills)", () => {
  it("keeps p45-scenarios.ts and p45-skills.ts 100% browser-safe with zero node:* imports", () => {
    for (const file of ["p45-scenarios.ts", "p45-skills.ts"]) {
      const source = readFileSync(resolve(contractsSrcDir, file), "utf8");
      expect(source, file).not.toMatch(/from\s+["']node:/);
      expect(source, file).not.toMatch(/\bBuffer\b/);
    }
  });

  it("enforces exact 12 canonical CONTRACTS.md §26 ActionClass literals and non-coding Desk domains", () => {
    const canonical12 = [
      "read_local",
      "read_remote_verified",
      "read_remote",
      "draft_local",
      "write_scoped",
      "write_external",
      "send",
      "financial",
      "destructive",
      "bot_contact",
      "credential_fill",
      "af_delegate",
    ];
    expect(P45ActionClassSchema.options).toEqual(canonical12);
    expect(P45ActionClassSchema.safeParse("draft_create").success).toBe(false);
    expect(P45ActionClassSchema.safeParse("other").success).toBe(false);

    expect(P45BotRunDomainSchema.safeParse("coding").success).toBe(false);
    expect(P45BotRunDomainSchema.safeParse("af_coding").success).toBe(false);
    expect(P45BotRunDomainSchema.safeParse("custom").success).toBe(true);
    expect(ImportFormatSchema.options).toEqual([
      "native_recipe_v2",
      "botmrr_markdown",
      "grok_bot_prompt_json_v1",
      "agent_skill_dir",
      "agent_plugin_manifest",
      "openbot_yaml_v1",
      "bot_markdown_v1",
      "bot_pack_zip_v1",
    ]);
  });

  it("enforces PinnedLanEndpointSchema (C-13) and ProposedHttpToolSpecV1Schema security constraints", () => {
    expect(
      PinnedLanEndpointSchema.safeParse({
        endpointId: "printer-lab",
        protocol: "http_pinned_lan",
        ip: "192.168.1.42",
        port: 8080,
        pathPrefix: "/api/v1",
        capabilityId: "hardware.endpoint.printer_lab",
        requiredActionClass: "write_external",
        requireZeroTaint: true,
      }).success,
    ).toBe(true);

    expect(
      PinnedLanEndpointSchema.safeParse({
        endpointId: "meta-bad",
        protocol: "http_pinned_lan",
        ip: "169.254.169.254",
        port: 80,
        pathPrefix: "/latest",
        capabilityId: "hardware.endpoint.meta",
        requiredActionClass: "write_external",
        requireZeroTaint: true,
      }).success,
    ).toBe(false);

    expect(
      PinnedLanEndpointSchema.safeParse({
        endpointId: "loop-bad",
        protocol: "https",
        ip: "127.0.0.1",
        port: 443,
        pathPrefix: "/api",
        capabilityId: "hardware.endpoint.loop",
        requiredActionClass: "write_external",
        requireZeroTaint: true,
      }).success,
    ).toBe(false);

    expect(
      PinnedLanEndpointSchema.safeParse({
        endpointId: "taint-bad",
        protocol: "http_pinned_lan",
        ip: "10.0.0.5",
        port: 8080,
        pathPrefix: "/cmd",
        capabilityId: "hardware.endpoint.taint",
        requiredActionClass: "write_external",
        requireZeroTaint: false,
      }).success,
    ).toBe(false);

    expect(isPublicHttpsUrl("https://api.example.com/v1")).toBe(true);
    expect(isPublicHttpsUrl("http://api.example.com/v1")).toBe(false);
    expect(isPublicHttpsUrl("https://127.0.0.1/v1")).toBe(false);
    expect(isPublicHttpsUrl("https://localhost./v1")).toBe(false);
    expect(isPublicHttpsUrl("https://foo.local./v1")).toBe(false);
    expect(isPublicHttpsUrl("https://127.0.0.1.nip.io/v1")).toBe(false);
    expect(isPublicHttpsUrl("https://10.0.0.1.sslip.io/v1")).toBe(false);
    expect(isPublicHttpsUrl("https://[::ffff:7f00:1]/v1")).toBe(false);
    expect(isPublicHttpsUrl("https://[ff02::1]/v1")).toBe(false);
    expect(isPublicHttpsUrl("https://[64:ff9b::1.2.3.4]/v1")).toBe(false);
    expect(isPublicHttpsUrl("https://[2002:7f00:1::1]/v1")).toBe(false);
    expect(isPublicHttpsUrl("https://[2001::1]/v1")).toBe(false);
    expect(isPublicHttpsUrl("https://user:pass@api.example.com/v1")).toBe(false);

    expect(isValidPinnedEndpointIp("192.168.1.10", "http_pinned_lan")).toBe(true);
    expect(isValidPinnedEndpointIp("fd12:3456:789a::1", "http_pinned_lan")).toBe(true);
    expect(isValidPinnedEndpointIp("::ffff:7f00:1", "https")).toBe(false);
    expect(isValidPinnedEndpointIp("::ffff:127.0.0.1", "https")).toBe(false);
    expect(isValidPinnedEndpointIp("ff02::1", "https")).toBe(false);
    expect(isValidPinnedEndpointIp("224.0.0.1", "https")).toBe(false);
    expect(isValidPinnedEndpointIp("203.0.113.10", "https")).toBe(true);
    expect(isValidPinnedEndpointIp("2606:4700:4700::1111", "https")).toBe(true);

    expect(
      ScenarioSkillPinSchema.safeParse({
        skillId: "unpinned-meta",
        name: "Unpinned",
        description: "Metadata only reference",
        triggers: [],
        gitCommit: "a".repeat(40),
        treeSha256: null,
        instructionsBytes: 1,
        files: [],
        scriptsInert: true,
      }).success,
    ).toBe(true);
    expect(
      ScenarioSkillPinSchema.safeParse({
        skillId: "bad-unpinned",
        name: "Bad",
        description: "Has files without tree hash",
        triggers: [],
        gitCommit: "a".repeat(40),
        treeSha256: null,
        instructionsBytes: 10,
        files: [
          {
            relPath: "SKILL.md",
            role: "skill_md",
            sha256: "b".repeat(64),
            bytes: 10,
            inert: false,
          },
        ],
        scriptsInert: true,
      }).success,
    ).toBe(false);

    expect(
      ProposedHttpToolSpecV1Schema.safeParse({
        schema: "afdesk.proposed-http-tool/1",
        toolId: "invoice.lookup",
        httpsOrigin: "https://api.example.com",
        method: "GET",
        pathTemplate: "/v1/invoices",
        credentialSlot: "billing_api",
        inputSchema: { type: "object" },
        outputSchema: { type: "object" },
        minimumActionClass: "read_remote",
        manifestSha256: "a".repeat(64),
        inertUntilOwnerSignoff: true,
      }).success,
    ).toBe(true);

    expect(
      ProposedHttpToolSpecV1Schema.safeParse({
        schema: "afdesk.proposed-http-tool/1",
        toolId: "bad.origin",
        httpsOrigin: "https://api.example.com/with/path",
        method: "GET",
        pathTemplate: "/v1",
        credentialSlot: null,
        inputSchema: {},
        outputSchema: {},
        minimumActionClass: "read_remote",
        manifestSha256: "a".repeat(64),
        inertUntilOwnerSignoff: true,
      }).success,
    ).toBe(false);
  });

  it("enforces ScenarioPackV1Schema invariants (L0, unbound provider, >=1 required deliverable, read_and_draft, af_delegate_only)", () => {
    const validBase = {
      schema: "afdesk.scenario-pack" as const,
      version: 1 as const,
      packId: "demo-pack",
      packVersion: 1,
      title: "Demo Pack",
      summary: "Deterministic test pack",
      category: "custom" as const,
      domain: "custom" as const,
      executionProfile: "standard" as const,
      instructionsMd: "Follow rules.",
      setupNoteMd: "",
      sampleOutputMd: "",
      skills: [],
      routines: [],
      connectorSlots: [],
      requestedCapabilities: [],
      deliverables: [
        {
          deliverableId: "out-report",
          type: "research_report" as const,
          required: true,
          signoffRequired: false,
        },
      ],
      pinnedLanEndpoints: [],
      autonomyLevel: 0 as const,
      providerBinding: null,
      enabledCapabilities: [] as [],
      execTier: 1 as const,
    };

    expect(ScenarioPackV1Schema.safeParse(validBase).success).toBe(true);
    expect(ScenarioPackV1Schema.safeParse({ ...validBase, autonomyLevel: 1 }).success).toBe(false);
    expect(
      ScenarioPackV1Schema.safeParse({ ...validBase, providerBinding: "owner_default" }).success,
    ).toBe(false);
    expect(
      ScenarioPackV1Schema.safeParse({
        ...validBase,
        deliverables: [
          { deliverableId: "opt", type: "csv", required: false, signoffRequired: false },
        ],
      }).success,
    ).toBe(false);
    expect(
      ScenarioPackV1Schema.safeParse({
        ...validBase,
        executionProfile: "read_and_draft",
        connectorSlots: [{ slot: "mail", connectorKind: "mail", access: "write", required: true }],
      }).success,
    ).toBe(false);
    expect(
      ScenarioPackV1Schema.safeParse({
        ...validBase,
        domain: "research",
        executionProfile: "af_delegate_only",
        deliverables: [
          { deliverableId: "af", type: "af_run", required: true, signoffRequired: false },
        ],
      }).success,
    ).toBe(false);
    expect(
      ScenarioPackV1Schema.safeParse({
        ...validBase,
        routines: [
          {
            routineId: "dup-rt",
            title: "One",
            triggerKind: "cron",
            promptMd: "A",
            paused: true,
            authorityCeiling: 0,
          },
          {
            routineId: "dup-rt",
            title: "Two",
            triggerKind: "cron",
            promptMd: "B",
            paused: true,
            authorityCeiling: 0,
          },
        ],
      }).success,
    ).toBe(false);

    expect(P45_SCENARIO_LIMITS.maxSkillsPerPack).toBe(256);
    expect(P45_SKILL_LIMITS.maxCatalogSkillsPerBot).toBe(256);
    expect(P45_SKILL_LIMITS.maxDiscoveryIndexBytes).toBe(32_768);
    expect(PROGRESSIVE_SKILL_META_TOOLS).toEqual([
      "skill_search",
      "skill_activate",
      "skill_read_reference",
      "skill_run_script",
    ]);

    expect(
      SkillFrontmatterMetadataSchema.safeParse({
        name: "invoice-audit",
        description: "Audit invoices deterministically",
        triggers: ["invoice", "audit"],
      }).success,
    ).toBe(true);
    expect(
      SkillStage1DiscoveryViewSchema.safeParse({
        totalPinnedSkills: 150,
        includedCount: 150,
        truncated: false,
        indexBytes: 12_000,
        indexSha256: "b".repeat(64),
        formattedIndex: "<skill_catalog_index></skill_catalog_index>",
        entries: [],
      }).success,
    ).toBe(true);
    expect(
      SkillStage2ActivateResultSchema.safeParse({ status: "refused", code: "E_SKILL_PIN_MISMATCH" })
        .success,
    ).toBe(true);
    expect(
      SkillStage3ReferenceResultSchema.safeParse({
        status: "refused",
        code: "E_SKILL_NOT_ACTIVATED",
      }).success,
    ).toBe(true);
    expect(
      SkillStage3ScriptResultSchema.safeParse({
        status: "refused",
        code: "E_SCRIPT_INERT_UNAPPROVED",
      }).success,
    ).toBe(true);
    expect(
      CommitInstallRequestSchema.safeParse({
        intentId: "intent_1",
        ownerId: "owner-1",
        previewSha256: "c".repeat(64),
        approvalId: "appr-1",
        policyEpoch: 1,
        files: [{ relPath: "SKILL.md", contentUtf8: "x" }],
      }).success,
    ).toBe(true);
  });
});
