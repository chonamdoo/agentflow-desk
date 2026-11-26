import { McpCatalogEntrySchema } from "@codeden/contracts";
import { describe, expect, it } from "vitest";
import { CURATED_MCP_CATALOG, findCuratedCatalogEntry } from "./curated-catalog";

describe("CURATED_MCP_CATALOG", () => {
  it("contains at least 12 verified entries with strictly pinned versions and valid schemas", () => {
    expect(CURATED_MCP_CATALOG.length).toBeGreaterThanOrEqual(12);
    const ids = new Set<string>();
    for (const entry of CURATED_MCP_CATALOG) {
      expect(McpCatalogEntrySchema.parse(entry)).toEqual(entry);
      expect(ids.has(entry.id)).toBe(false);
      ids.add(entry.id);
      if (entry.pinnedPackage) {
        expect(entry.pinnedPackage.exactVersion).not.toMatch(/^(?:latest|\^|~|\*)/);
      }
      if (entry.urlTemplate) {
        expect(entry.urlTemplate.startsWith("https://")).toBe(true);
      }
    }
  });

  it("covers all 6 marketplace categories and finds entries by id", () => {
    const categories = new Set(CURATED_MCP_CATALOG.map((e) => e.category));
    expect([...categories].sort()).toEqual([
      "browser_qa",
      "cloud_infra",
      "collab_messenger",
      "data_db",
      "dev_code",
      "docs_knowledge",
    ]);
    expect(findCuratedCatalogEntry("github")?.publisher).toBe("GitHub");
    expect(findCuratedCatalogEntry("playwright")?.hostCompat).toBe("local_mac");
    expect(findCuratedCatalogEntry("nonexistent")).toBeUndefined();
  });
});
