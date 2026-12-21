import { ApiRequestError, type Fetcher } from "./http";
import {
  type ImportableStudioRecipe,
  MAX_BACKUP_HTTP_BODY_BYTES,
  type StudioBackupBundleResponse,
  StudioBackupBundleSchema,
  type StudioBackupManifest,
  StudioBackupManifestSchema,
  type StudioBackupVerificationResponse,
  StudioBackupVerificationSchema,
  type StudioBotCommandRequest,
  StudioBotCommandRequestSchema,
  type StudioBotCommandResponse,
  StudioBotCommandResponseSchema,
  type StudioListResponse,
  StudioListSchema,
  type StudioRecipeImportResponse,
  StudioRecipeImportResponseSchema,
  StudioRecipeImportSchema,
  type StudioRecipeListResponse,
  StudioRecipeListSchema,
  utf8ByteLength,
} from "./studios-wire";

export interface StudioBackupVerificationResult {
  readonly httpStatus: 200 | 422;
  readonly verification: StudioBackupVerificationResponse["verification"];
}

export interface StudiosApi {
  listStudios(signal?: AbortSignal): Promise<StudioListResponse>;
  listStudioRecipes(signal?: AbortSignal): Promise<StudioRecipeListResponse>;
  getStudioBackupManifest(signal?: AbortSignal): Promise<StudioBackupBundleResponse>;
  verifyStudioBackup(
    input: StudioBackupManifest,
    signal?: AbortSignal,
  ): Promise<StudioBackupVerificationResult>;
  executeStudioBotCommand(
    input: StudioBotCommandRequest,
    signal?: AbortSignal,
  ): Promise<StudioBotCommandResponse>;
  importStudioRecipe(
    input: ImportableStudioRecipe,
    signal?: AbortSignal,
  ): Promise<StudioRecipeImportResponse>;
}

export function httpStudiosApi(http: Fetcher): StudiosApi {
  return {
    listStudios: (signal) =>
      http.get("/studios", StudioListSchema.parse, signal ? { signal } : undefined),

    listStudioRecipes: (signal) =>
      http.get("/studios/recipes", StudioRecipeListSchema.parse, signal ? { signal } : undefined),

    getStudioBackupManifest: (signal) =>
      http.get(
        "/studios/backup/manifest",
        StudioBackupBundleSchema.parse,
        signal ? { signal } : undefined,
      ),

    async verifyStudioBackup(input, signal) {
      const parsedInput = StudioBackupManifestSchema.parse(input);
      const serialized = JSON.stringify(parsedInput);
      if (utf8ByteLength(serialized) > MAX_BACKUP_HTTP_BODY_BYTES) {
        throw new ApiRequestError(
          413,
          "payload_too_large",
          "Backup payload exceeds the 1 MiB request limit",
        );
      }
      const res = await http.raw("POST", "/studios/backup/verify", {
        body: serialized,
        contentType: "application/json",
        acceptUnprocessable: true,
        ...(signal ? { signal } : {}),
      });
      const json: unknown = await res.json();
      const parsed = StudioBackupVerificationSchema.parse(json);
      if (res.status === 200 && !parsed.verification.valid) {
        throw new Error("Backup verification returned 200 with valid=false");
      }
      if (res.status === 422 && parsed.verification.valid) {
        throw new Error("Backup verification returned 422 with valid=true");
      }
      const httpStatus: 200 | 422 = res.status === 422 ? 422 : 200;
      return {
        httpStatus,
        verification: parsed.verification,
      };
    },

    executeStudioBotCommand: (input, signal) => {
      const parsedInput = StudioBotCommandRequestSchema.parse(input);
      return http.post(
        "/studios/bot/command",
        parsedInput,
        (value) => StudioBotCommandResponseSchema.parse(value) as StudioBotCommandResponse,
        signal ? { signal } : undefined,
      );
    },

    importStudioRecipe: (input, signal) => {
      const parsedRecipe = StudioRecipeImportSchema.parse(input);
      return http.post(
        "/studios/recipes/import",
        { recipe: parsedRecipe },
        StudioRecipeImportResponseSchema.parse,
        signal ? { signal } : undefined,
      );
    },
  };
}

export function mockStudiosApi(): StudiosApi {
  const unavailable = () =>
    Promise.reject(
      new ApiRequestError(501, "not_implemented", "Studios API is unavailable in mock mode"),
    );
  return {
    listStudios: async () => ({ studios: [] }),
    listStudioRecipes: async () => ({ recipes: [], totalCount: 0 }),
    getStudioBackupManifest: async () => ({
      bundle: { studios: [], generatedAt: new Date().toISOString() },
    }),
    verifyStudioBackup: unavailable,
    executeStudioBotCommand: unavailable,
    importStudioRecipe: unavailable,
  };
}
