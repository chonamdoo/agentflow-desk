import { afterEach, describe, expect, it, vi } from "vitest";
import { createFetcher } from "@/lib/api/http";
import { httpStudiosApi } from "@/lib/api/studios-api";
import {
  isSafeBackupRelativePath,
  MAX_BACKUP_HTTP_BODY_BYTES,
  type StudioBackupManifest,
} from "@/lib/api/studios-wire";

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

function makeManifest(): StudioBackupManifest {
  return {
    schema: 1,
    kind: "agentflow.studio.backup_manifest",
    scopeStudioId: "studio-1",
    createdAt: "2026-12-21T12:00:00.000Z",
    fileCount: 1,
    totalBytes: 2,
    files: [
      {
        relativePath: "catalog.json",
        sizeBytes: 2,
        sha256: "a".repeat(64),
        contentBase64: "e30=",
      },
    ],
    manifestSha256: "b".repeat(64),
  };
}

describe("httpStudiosApi contract", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("rejects mismatched verification status/valid combinations and oversized backup payloads", async () => {
    const fetchMock = vi.fn<typeof fetch>().mockResolvedValueOnce(
      jsonResponse({
        verification: {
          valid: false,
          errors: [{ code: "invalid_schema", message: "bad" }],
          verifiedFileCount: 0,
          totalBytes: 0,
          manifestSha256: null,
        },
      }),
    );
    vi.stubGlobal("fetch", fetchMock);

    const api = httpStudiosApi(createFetcher("http://localhost:4318"));
    await expect(api.verifyStudioBackup(makeManifest())).rejects.toThrow(
      "Backup verification returned 200 with valid=false",
    );

    const oversized = makeManifest();
    oversized.files[0] = {
      relativePath: "catalog.json",
      sizeBytes: MAX_BACKUP_HTTP_BODY_BYTES,
      sha256: "a".repeat(64),
      contentBase64: "A".repeat(MAX_BACKUP_HTTP_BODY_BYTES + 16),
    };
    await expect(api.verifyStudioBackup(oversized)).rejects.toMatchObject({
      status: 413,
      code: "payload_too_large",
    });
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it("matches server backup relative path safety checks for control chars and dot-dot segments", () => {
    expect(isSafeBackupRelativePath("catalog.json")).toBe(true);
    expect(isSafeBackupRelativePath("studio-1/artifacts/report.md")).toBe(true);
    expect(isSafeBackupRelativePath("studio-1/a..b/report.md")).toBe(false);
    expect(isSafeBackupRelativePath("studio-1/bad\nname.md")).toBe(false);
    expect(isSafeBackupRelativePath("studio-1/bad\x7fname.md")).toBe(false);
  });
});
