import { describe, expect, it } from "vitest";
import { PreviewBlobLru } from "@/components/bots/p45-pages/BotPagesViewer";

function makeFakeBlob(byteLength: number): Blob {
  return { size: byteLength, type: "image/png" } as unknown as Blob;
}

describe("PreviewBlobLru (12 entries / 64 MiB + revokeObjectURL)", () => {
  it("evicts least-recently-used entries at entry cap and revokes every evicted URL", () => {
    let seq = 0;
    const revoked: string[] = [];
    const lru = new PreviewBlobLru({
      maxEntries: 12,
      maxBytes: 64 * 1024 * 1024,
      api: {
        createObjectURL: () => `blob:mem/${++seq}`,
        revokeObjectURL: (u) => revoked.push(u),
      },
    });

    for (let i = 1; i <= 12; i += 1) {
      expect(lru.put(`k${i}`, makeFakeBlob(1024))).toBe(`blob:mem/${i}`);
    }
    expect(lru.size).toBe(12);
    expect(revoked).toEqual([]);

    expect(lru.get("k1")).toBe("blob:mem/1");
    expect(lru.put("k13", makeFakeBlob(1024))).toBe("blob:mem/13");
    expect(lru.size).toBe(12);
    expect(lru.get("k2")).toBeNull();
    expect(lru.get("k1")).toBe("blob:mem/1");
    expect(revoked).toEqual(["blob:mem/2"]);

    lru.clear();
    expect(lru.size).toBe(0);
    expect(lru.bytes).toBe(0);
    expect(revoked).toHaveLength(13);
  });

  it("enforces 64 MiB byte cap and rejects oversized single blobs without evicting existing entries", () => {
    let seq = 0;
    const revoked: string[] = [];
    const mb = 1024 * 1024;
    const lru = new PreviewBlobLru({
      maxEntries: 12,
      maxBytes: 64 * mb,
      api: {
        createObjectURL: () => `blob:mem/${++seq}`,
        revokeObjectURL: (u) => revoked.push(u),
      },
    });

    lru.put("a", makeFakeBlob(30 * mb));
    lru.put("b", makeFakeBlob(30 * mb));
    expect(lru.bytes).toBe(60 * mb);
    expect(revoked).toEqual([]);

    expect(lru.put("huge", makeFakeBlob(65 * mb))).toBeNull();
    expect(lru.size).toBe(2);
    expect(revoked).toEqual([]);

    lru.put("c", makeFakeBlob(10 * mb));
    expect(lru.size).toBe(2);
    expect(lru.bytes).toBe(40 * mb);
    expect(lru.get("a")).toBeNull();
    expect(revoked).toEqual(["blob:mem/1"]);
  });
});
