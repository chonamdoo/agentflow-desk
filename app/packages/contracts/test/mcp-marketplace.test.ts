import { describe, expect, it } from "vitest";
import {
  McpCatalogDisplayActionClass,
  McpCatalogEntrySchema,
  McpMarketplaceCatalogResponse,
} from "../src";
import { ActionClassSchema } from "../src/bots/schemas";

const RUST_BUILTIN_CATALOG_PAYLOAD = {
  source: "builtin",
  currentHostKind: "local_mac",
  remoteUpdatedAt: null,
  entries: [
    {
      id: "filesystem",
      name: "filesystem",
      titleKo: "파일시스템",
      summaryKo: "지정한 로컬 작업 폴더의 파일을 읽고 쓰며 검색합니다.",
      publisher: "Model Context Protocol",
      trustTier: "verified_official",
      category: "dev_code",
      transport: "stdio",
      hostCompat: "local_mac",
      riskTier: "mutating_requires_approval",
      defaultActionClasses: ["read_local", "write_scoped"],
      pinnedPackage: {
        registry: "npm",
        name: "@modelcontextprotocol/server-filesystem",
        exactVersion: "2025.3.28",
        integritySha256: null,
      },
      commandTemplate: {
        command: "npx",
        args: ["-y", "@modelcontextprotocol/server-filesystem@2025.3.28", "{{rootDir}}"],
        env: null,
      },
      urlTemplate: null,
      requiredSecrets: [],
      configFields: [
        {
          key: "rootDir",
          labelKo: "허용 폴더 경로",
          placeholder: "/Users/me/workspace",
          defaultValue: null,
          required: true,
          kind: "path",
        },
      ],
      expectedToolsPreview: ["read_file", "write_file"],
      tags: ["files", "local", "official"],
    },
    {
      id: "github",
      name: "github",
      titleKo: "GitHub",
      summaryKo: "GitHub 저장소, 이슈, Pull Request와 코드 검색을 연결합니다.",
      publisher: "GitHub",
      trustTier: "verified_official",
      category: "dev_code",
      transport: "streamable-http",
      hostCompat: "both",
      riskTier: "mutating_requires_approval",
      defaultActionClasses: ["read_remote_verified", "write_external"],
      pinnedPackage: {
        registry: "remote",
        name: "github-mcp",
        exactVersion: "1.0.0",
        integritySha256: null,
      },
      commandTemplate: null,
      urlTemplate: "https://api.githubcopilot.com/mcp/",
      requiredSecrets: [
        {
          envOrHeader: "Authorization",
          labelKo: "GitHub Personal Access Token",
          kind: "header",
          headerName: "Authorization",
          required: true,
          helpUrl: "https://github.com/settings/tokens",
        },
      ],
      configFields: [],
      expectedToolsPreview: ["list_issues", "get_pull_request", "search_code"],
      tags: ["git", "pr", "issues", "official"],
    },
    {
      id: "notion",
      name: "notion",
      titleKo: "Notion",
      summaryKo: "Notion 페이지와 데이터베이스를 검색하고 문서를 정리합니다.",
      publisher: "Notion",
      trustTier: "verified_official",
      category: "docs_knowledge",
      transport: "streamable-http",
      hostCompat: "both",
      riskTier: "mutating_requires_approval",
      defaultActionClasses: ["read_remote_verified", "write_external"],
      pinnedPackage: {
        registry: "remote",
        name: "notion-mcp",
        exactVersion: "1.0.0",
        integritySha256: null,
      },
      commandTemplate: null,
      urlTemplate: "https://mcp.notion.com/mcp",
      requiredSecrets: [
        {
          envOrHeader: "Authorization",
          labelKo: "Notion Integration Token",
          kind: "header",
          headerName: "Authorization",
          required: true,
          helpUrl: "https://www.notion.so/my-integrations",
        },
      ],
      configFields: [],
      expectedToolsPreview: ["search_pages", "get_page", "query_database"],
      tags: ["docs", "wiki", "official"],
    },
    {
      id: "slack",
      name: "slack",
      titleKo: "Slack",
      summaryKo: "Slack 채널 메시지를 조회하고 팀 알림을 안전하게 보냅니다.",
      publisher: "Slack",
      trustTier: "verified_partner",
      category: "collab_messenger",
      transport: "stdio",
      hostCompat: "both",
      riskTier: "mutating_requires_approval",
      defaultActionClasses: ["read_remote_verified", "send_message"],
      pinnedPackage: {
        registry: "npm",
        name: "@modelcontextprotocol/server-slack",
        exactVersion: "2025.4.25",
        integritySha256: null,
      },
      commandTemplate: {
        command: "npx",
        args: ["-y", "@modelcontextprotocol/server-slack@2025.4.25"],
        env: { SLACK_TEAM_ID: "{{teamId}}" },
      },
      urlTemplate: null,
      requiredSecrets: [
        {
          envOrHeader: "SLACK_BOT_TOKEN",
          labelKo: "Slack Bot User OAuth Token",
          kind: "env",
          headerName: null,
          required: true,
          helpUrl: "https://api.slack.com/apps",
        },
      ],
      configFields: [
        {
          key: "teamId",
          labelKo: "Slack Team ID",
          placeholder: "T01234567",
          defaultValue: null,
          required: true,
          kind: "text",
        },
      ],
      expectedToolsPreview: ["list_channels", "get_channel_history", "post_message"],
      tags: ["chat", "messenger", "alerts"],
    },
    {
      id: "postgres",
      name: "postgres",
      titleKo: "PostgreSQL",
      summaryKo: "PostgreSQL 스키마 조회 및 읽기 전용 SQL 질의를 실행합니다.",
      publisher: "Model Context Protocol",
      trustTier: "verified_official",
      category: "data_db",
      transport: "stdio",
      hostCompat: "both",
      riskTier: "read_only",
      defaultActionClasses: ["read_remote_verified"],
      pinnedPackage: {
        registry: "npm",
        name: "@modelcontextprotocol/server-postgres",
        exactVersion: "2025.1.14",
        integritySha256: null,
      },
      commandTemplate: {
        command: "npx",
        args: ["-y", "@modelcontextprotocol/server-postgres@2025.1.14", "{{connectionUrl}}"],
        env: null,
      },
      urlTemplate: null,
      requiredSecrets: [
        {
          envOrHeader: "DATABASE_URL",
          labelKo: "PostgreSQL 연결 문자열",
          kind: "env",
          headerName: null,
          required: true,
          helpUrl: null,
        },
      ],
      configFields: [],
      expectedToolsPreview: ["query", "list_tables", "describe_table"],
      tags: ["sql", "database", "readonly"],
    },
    {
      id: "playwright",
      name: "playwright",
      titleKo: "Playwright 브라우저 QA",
      summaryKo: "실제 브라우저에서 화면을 탐색하고 UI 회귀를 검증합니다.",
      publisher: "Microsoft",
      trustTier: "verified_official",
      category: "browser_qa",
      transport: "stdio",
      hostCompat: "both",
      riskTier: "mutating_requires_approval",
      defaultActionClasses: ["browser_read", "browser_interact"],
      pinnedPackage: {
        registry: "npm",
        name: "@playwright/mcp",
        exactVersion: "0.0.28",
        integritySha256: null,
      },
      commandTemplate: {
        command: "npx",
        args: ["-y", "@playwright/mcp@0.0.28"],
        env: null,
      },
      urlTemplate: null,
      requiredSecrets: [],
      configFields: [],
      expectedToolsPreview: ["browser_navigate", "browser_snapshot", "browser_click"],
      tags: ["browser", "qa", "e2e", "official"],
    },
  ],
};

describe("MCP marketplace catalog contract boundaries (#840 / #1292)", () => {
  it("keeps the readable entries and counts the ones it can't read", () => {
    const [first, second] = RUST_BUILTIN_CATALOG_PAYLOAD.entries;
    const parsed = McpMarketplaceCatalogResponse.parse({
      ...RUST_BUILTIN_CATALOG_PAYLOAD,
      entries: [first, { ...second, summaryKo: undefined }, null],
    });
    expect(parsed.entries.map((entry) => entry.id)).toEqual(["filesystem"]);
    expect(parsed.hiddenEntries).toBe(2);
  });

  it("parses the full Rust builtin catalog payload without widening bot ActionClassSchema", () => {
    const parsed = McpMarketplaceCatalogResponse.parse(RUST_BUILTIN_CATALOG_PAYLOAD);
    expect(parsed.entries).toHaveLength(6);
    expect(parsed.hiddenEntries).toBe(0);
    expect(parsed.entries.map((e) => e.id)).toEqual([
      "filesystem",
      "github",
      "notion",
      "slack",
      "postgres",
      "playwright",
    ]);

    expect(McpCatalogDisplayActionClass.safeParse("send_message").success).toBe(true);
    expect(McpCatalogDisplayActionClass.safeParse("browser_read").success).toBe(true);
    expect(McpCatalogDisplayActionClass.safeParse("browser_interact").success).toBe(true);

    expect(ActionClassSchema.safeParse("send_message").success).toBe(false);
    expect(ActionClassSchema.safeParse("browser_read").success).toBe(false);
    expect(ActionClassSchema.safeParse("browser_interact").success).toBe(false);
  });

  it("rejects stdio remote registry, null required transport templates, null required fields, and unknown action classes", () => {
    const [stdioEntry, httpEntry] = RUST_BUILTIN_CATALOG_PAYLOAD.entries;
    expect(stdioEntry).toBeDefined();
    expect(httpEntry).toBeDefined();
    if (!stdioEntry || !httpEntry) return;

    expect(
      McpCatalogEntrySchema.safeParse({
        ...stdioEntry,
        pinnedPackage: { ...stdioEntry.pinnedPackage, registry: "remote" },
      }).success,
    ).toBe(false);

    expect(
      McpCatalogEntrySchema.safeParse({
        ...stdioEntry,
        commandTemplate: null,
      }).success,
    ).toBe(false);

    expect(
      McpCatalogEntrySchema.safeParse({
        ...httpEntry,
        urlTemplate: null,
      }).success,
    ).toBe(false);

    expect(
      McpCatalogEntrySchema.safeParse({
        ...stdioEntry,
        titleKo: null,
      }).success,
    ).toBe(false);

    expect(
      McpCatalogEntrySchema.safeParse({
        ...stdioEntry,
        defaultActionClasses: ["arbitrary_unlisted_action"],
      }).success,
    ).toBe(false);
  });
});
