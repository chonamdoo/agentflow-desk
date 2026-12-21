import { afterEach, describe, expect, it, vi } from "vitest";
import { adaptStudiosData } from "@/components/studios/studio-adapters";
import { ApiRequestError, createFetcher } from "@/lib/api/http";
import { httpStudiosApi } from "@/lib/api/studios-api";
import {
  isSafeBackupRelativePath,
  MAX_BACKUP_HTTP_BODY_BYTES,
  pickImportableRecipeFields,
  type StudioBackupManifest,
  StudioListSchema,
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

  it("calls the actual /api/studios/backup/manifest path and parses the bundle", async () => {
    const fetchMock = vi.fn<typeof fetch>().mockResolvedValueOnce(
      jsonResponse({
        bundle: {
          studios: [{ id: "studio-1", name: "Demo" }],
          generatedAt: "2026-12-21T12:00:00.000Z",
        },
      }),
    );
    vi.stubGlobal("fetch", fetchMock);

    const api = httpStudiosApi(createFetcher("http://localhost:4318"));
    const result = await api.getStudioBackupManifest();

    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(fetchMock.mock.calls[0]?.[0]).toBe("http://localhost:4318/api/studios/backup/manifest");
    expect(result.bundle.studios).toHaveLength(1);
    expect(result.bundle.generatedAt).toBe("2026-12-21T12:00:00.000Z");
  });

  it("handles both 200 valid and 422 structured invalid responses on POST /api/studios/backup/verify", async () => {
    const fetchMock = vi
      .fn<typeof fetch>()
      .mockResolvedValueOnce(
        jsonResponse({
          verification: {
            valid: true,
            errors: [],
            verifiedFileCount: 1,
            totalBytes: 2,
            manifestSha256: "b".repeat(64),
          },
        }),
      )
      .mockResolvedValueOnce(
        jsonResponse(
          {
            verification: {
              valid: false,
              errors: [
                {
                  code: "manifest_sha256_mismatch",
                  relativePath: "catalog.json",
                  message: "Digest mismatch",
                },
              ],
              verifiedFileCount: 0,
              totalBytes: 2,
              manifestSha256: "b".repeat(64),
            },
          },
          422,
        ),
      );
    vi.stubGlobal("fetch", fetchMock);

    const api = httpStudiosApi(createFetcher("http://localhost:4318"));
    const okResult = await api.verifyStudioBackup(makeManifest());
    expect(fetchMock.mock.calls[0]?.[0]).toBe("http://localhost:4318/api/studios/backup/verify");
    expect(okResult.httpStatus).toBe(200);
    expect(okResult.verification.valid).toBe(true);

    const invalidResult = await api.verifyStudioBackup(makeManifest());
    expect(invalidResult.httpStatus).toBe(422);
    expect(invalidResult.verification.valid).toBe(false);
    expect(invalidResult.verification.errors[0]?.code).toBe("manifest_sha256_mismatch");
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

  it("calls POST /api/studios/bot/command and validates discriminated union responses", async () => {
    const fetchMock = vi
      .fn<typeof fetch>()
      .mockResolvedValueOnce(
        jsonResponse(
          {
            verb: "create",
            mutating: true,
            recipeId: "youtube-shorts-factory",
            studio: {
              id: "studio-1234",
              name: "Demo Studio",
              category: "youtube",
              description: "Test",
              channelCount: 1,
              tags: ["youtube"],
              sessions: [],
              deliverables: [],
              createdAt: "2026-12-21T12:00:00.000Z",
              updatedAt: "2026-12-21T12:00:00.000Z",
            },
            locales: ["ko"],
            platforms: ["youtube_shorts"],
          },
          201,
        ),
      )
      .mockResolvedValueOnce(
        jsonResponse(
          {
            error: {
              code: "capability_unavailable",
              message: "Disabled",
              capability: "studios.bot_command",
              reason: "disabled",
            },
          },
          503,
        ),
      );
    vi.stubGlobal("fetch", fetchMock);

    const api = httpStudiosApi(createFetcher("http://localhost:4318"));
    const created = await api.executeStudioBotCommand({
      command: "/bot create youtube-shorts-factory Demo Studio",
    });
    expect(fetchMock.mock.calls[0]?.[0]).toBe("http://localhost:4318/api/studios/bot/command");
    expect(created.verb).toBe("create");
    if (created.verb === "create") {
      expect(created.studio.id).toBe("studio-1234");
    }

    await expect(api.executeStudioBotCommand({ command: "/bot status" })).rejects.toBeInstanceOf(
      ApiRequestError,
    );
  });

  it("calls POST /api/studios/recipes/import with { recipe } and unwraps export bundles", async () => {
    const fetchMock = vi.fn<typeof fetch>().mockResolvedValueOnce(
      jsonResponse(
        {
          recipe: {
            recipeId: "imported-shorts",
            name: "Imported Shorts",
            category: "youtube",
            description: "Imported pipeline",
            targetPlatforms: ["youtube_shorts"],
            locales: ["ko"],
            pipelineStages: ["Scout", "Draft"],
            updatedAt: "2026-12-21T12:00:00.000Z",
          },
        },
        201,
      ),
    );
    vi.stubGlobal("fetch", fetchMock);

    const normalized = pickImportableRecipeFields({
      bundle: {
        version: 1,
        exportedAt: "2026-12-21T11:00:00.000Z",
        recipe: {
          recipeId: "imported-shorts",
          name: "Imported Shorts",
          category: "youtube",
          description: "Imported pipeline",
          targetPlatforms: ["youtube_shorts"],
          locales: ["ko"],
          pipelineStages: ["Scout", "Draft"],
          extraServerField: "ignored",
        },
      },
    });

    const api = httpStudiosApi(createFetcher("http://localhost:4318"));
    const res = await api.importStudioRecipe(normalized);
    expect(fetchMock.mock.calls[0]?.[0]).toBe("http://localhost:4318/api/studios/recipes/import");
    expect(res.recipe.recipeId).toBe("imported-shorts");
  });

  it("matches server backup relative path safety checks for control chars and dot-dot segments", () => {
    expect(isSafeBackupRelativePath("catalog.json")).toBe(true);
    expect(isSafeBackupRelativePath("studio-1/artifacts/report.md")).toBe(true);
    expect(isSafeBackupRelativePath("studio-1/a..b/report.md")).toBe(false);
    expect(isSafeBackupRelativePath("studio-1/bad\nname.md")).toBe(false);
    expect(isSafeBackupRelativePath("studio-1/bad\x7fname.md")).toBe(false);
  });

  it("parses Mac GPUI deliverables and skips malformed entries without crashing GET /api/studios", () => {
    const parsed = StudioListSchema.parse({
      studios: [
        {
          id: "studio-gpui",
          name: "GPUI Studio",
          category: "youtube",
          deliverables: [
            {
              id: "deliv-gpui-1",
              artifactId: "deliv-gpui-1",
              studioId: "studio-gpui",
              title: "GPUI Draft",
              filename: "draft.md",
              kind: "script",
              verificationStatus: "signed_off",
              signOff: {
                signedOff: true,
                reviewer: "owner",
                note: "Signed off on desktop",
                signedOffAt: "2026-12-21T12:00:00.000Z",
              },
              createdAt: "2026-12-21T11:00:00.000Z",
              updatedAt: "2026-12-21T12:00:00.000Z",
            },
            {
              id: "deliv-gpui-2",
              title: "Unsigned GPUI Artifact",
              filename: "notes.md",
              kind: "notes",
            },
            {
              malformed: true,
            },
          ],
        },
        { brokenStudioWithoutId: true },
      ],
    });

    expect(parsed.studios).toHaveLength(1);
    expect(parsed.studios[0]?.deliverables).toHaveLength(2);

    const adapted = adaptStudiosData(parsed.studios);
    expect(adapted.deliverables).toHaveLength(2);
    expect(adapted.deliverables[0]?.deliverable.verified).toBe(true);
    expect(adapted.deliverables[0]?.deliverable.verificationStatus).toBe("verified");
    expect(adapted.deliverables[0]?.deliverable.signOffHistory[0]?.reviewer).toBe("owner");
    expect(adapted.deliverables[1]?.deliverable.verified).toBe(false);
    expect(adapted.deliverables[1]?.deliverable.sha256).toBe("");
  });
});
