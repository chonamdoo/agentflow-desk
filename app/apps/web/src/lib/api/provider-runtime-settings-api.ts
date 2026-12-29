import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { z } from "zod";
import { serverOrigin } from "@/lib/api";
import { createFetcher } from "./http";

export const providerRuntimeSettingsKey = (projectId: string | null) =>
  ["providers", "runtime-settings", projectId ?? "__global__"] as const;

export const RuntimeHostInfoSchema = z.object({
  hostKind: z.string(),
  hostId: z.string(),
  supportsLocalPaths: z.boolean(),
});
export type RuntimeHostInfo = z.infer<typeof RuntimeHostInfoSchema>;

export const RuntimeProjectInfoSchema = z.object({
  projectId: z.string(),
  name: z.string(),
});
export type RuntimeProjectInfo = z.infer<typeof RuntimeProjectInfoSchema>;

export const ProviderRuntimeCapabilitiesSchema = z.object({
  commandSupported: z.boolean(),
  configDirSupported: z.boolean(),
  profileDirSupported: z.boolean(),
  profileDirEnv: z.string().nullable().optional(),
  exactProfileDirRequired: z.boolean(),
  argsSupported: z.boolean(),
  envVarsSupported: z.boolean(),
});
export type ProviderRuntimeCapabilities = z.infer<typeof ProviderRuntimeCapabilitiesSchema>;

export const ProviderRuntimeConfigSchema = z.object({
  command: z.string().nullable().optional(),
  configDir: z.string().nullable().optional(),
  args: z.array(z.string()).default([]),
  env: z.record(z.string(), z.string()).default({}),
  unsetEnv: z.array(z.string()).default([]),
});
export type ProviderRuntimeConfig = z.infer<typeof ProviderRuntimeConfigSchema>;

export const RuntimeAccountEntrySchema = z.object({
  id: z.string(),
  displayName: z.string(),
  profileIsolation: z.string(),
  profileDir: z.string().nullable().optional(),
  defaultProfileDir: z.string(),
  effectiveProfileDir: z.string(),
  exactProfileDirRequired: z.boolean(),
});
export type RuntimeAccountEntry = z.infer<typeof RuntimeAccountEntrySchema>;

export const RuntimeProviderEntrySchema = z.object({
  providerId: z.string(),
  displayName: z.string(),
  defaultBinaryName: z.string(),
  defaultConfigDir: z.string().nullable().optional(),
  configDirNote: z.string().nullable().optional(),
  argsNote: z.string().nullable().optional(),
  capabilities: ProviderRuntimeCapabilitiesSchema,
  reservedEnvVars: z.array(z.string()).default([]),
  global: ProviderRuntimeConfigSchema,
  projectOverride: ProviderRuntimeConfigSchema.nullable().optional(),
  effective: ProviderRuntimeConfigSchema,
  accounts: z.array(RuntimeAccountEntrySchema).default([]),
});
export type RuntimeProviderEntry = z.infer<typeof RuntimeProviderEntrySchema>;

export const ProviderRuntimeSettingsResponseSchema = z.object({
  host: RuntimeHostInfoSchema,
  project: RuntimeProjectInfoSchema.nullable().optional(),
  reservedEnvPrefixes: z.array(z.string()).default([]),
  providers: z.array(RuntimeProviderEntrySchema),
});
export type ProviderRuntimeSettingsResponse = z.infer<typeof ProviderRuntimeSettingsResponseSchema>;

export const RuntimeValidationIssueSchema = z.object({
  field: z.string(),
  code: z.string(),
  message: z.string(),
  key: z.string().nullable().optional(),
  accountId: z.string().nullable().optional(),
  conflictingAccountId: z.string().nullable().optional(),
});
export type RuntimeValidationIssue = z.infer<typeof RuntimeValidationIssueSchema>;

export const RuntimeValidateResponseSchema = z.object({
  valid: z.boolean(),
  issues: z.array(RuntimeValidationIssueSchema),
  host: RuntimeHostInfoSchema,
  project: RuntimeProjectInfoSchema.nullable().optional(),
});
export type RuntimeValidateResponse = z.infer<typeof RuntimeValidateResponseSchema>;

export const RuntimeSaveResponseSchema = z.object({
  saved: z.boolean(),
  host: RuntimeHostInfoSchema,
  project: RuntimeProjectInfoSchema.nullable().optional(),
  provider: RuntimeProviderEntrySchema,
});
export type RuntimeSaveResponse = z.infer<typeof RuntimeSaveResponseSchema>;

export const RuntimeResetResponseSchema = z.object({
  reset: z.boolean(),
  host: RuntimeHostInfoSchema,
  project: RuntimeProjectInfoSchema.nullable().optional(),
  provider: RuntimeProviderEntrySchema,
});
export type RuntimeResetResponse = z.infer<typeof RuntimeResetResponseSchema>;

export interface RuntimeSettingsMutationPayload {
  providerId: string;
  projectId: string | null;
  hostKind: string;
  hostId: string;
  command: string | null;
  configDir: string | null;
  args: string[];
  env: Record<string, string>;
  unsetEnv: string[];
  accountDirs: Record<string, string>;
}

export interface RuntimeSettingsResetInput {
  providerId: string;
  projectId: string | null;
  hostKind: string;
  hostId: string;
}

export function createHttpProviderRuntimeSettingsApi(origin: string) {
  const http = createFetcher(origin);
  return {
    get: (projectId: string | null) => {
      const qs = projectId ? `?projectId=${encodeURIComponent(projectId)}` : "";
      return http.get(`/providers/runtime-settings${qs}`, (v) =>
        ProviderRuntimeSettingsResponseSchema.parse(v),
      );
    },
    validate: (payload: RuntimeSettingsMutationPayload) =>
      http.post("/providers/runtime-settings/validate", payload, (v) =>
        RuntimeValidateResponseSchema.parse(v),
      ),
    save: (payload: RuntimeSettingsMutationPayload) =>
      http.call("PUT", "/providers/runtime-settings", payload, (v) =>
        RuntimeSaveResponseSchema.parse(v),
      ),
    reset: (input: RuntimeSettingsResetInput) => {
      const params = new URLSearchParams({
        providerId: input.providerId,
        hostKind: input.hostKind,
        hostId: input.hostId,
      });
      if (input.projectId) params.set("projectId", input.projectId);
      return http.call(
        "DELETE",
        `/providers/runtime-settings?${params.toString()}`,
        undefined,
        (v) => RuntimeResetResponseSchema.parse(v),
      );
    },
  };
}

export function useProviderRuntimeSettings(
  projectId: string | null,
  opts: { enabled?: boolean } = {},
) {
  return useQuery({
    queryKey: providerRuntimeSettingsKey(projectId),
    queryFn: () => createHttpProviderRuntimeSettingsApi(serverOrigin).get(projectId),
    enabled: opts.enabled ?? true,
    retry: false,
  });
}

export function useSaveProviderRuntimeSettings() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (payload: RuntimeSettingsMutationPayload) =>
      createHttpProviderRuntimeSettingsApi(serverOrigin).save(payload),
    onSuccess: async (_data, variables) => {
      await queryClient.invalidateQueries({
        queryKey: providerRuntimeSettingsKey(variables.projectId),
      });
    },
  });
}

export function useResetProviderRuntimeSettings() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (input: RuntimeSettingsResetInput) =>
      createHttpProviderRuntimeSettingsApi(serverOrigin).reset(input),
    onSuccess: async (_data, variables) => {
      await queryClient.invalidateQueries({
        queryKey: providerRuntimeSettingsKey(variables.projectId),
      });
    },
  });
}

export function useValidateProviderRuntimeSettings() {
  return useMutation({
    mutationFn: (payload: RuntimeSettingsMutationPayload) =>
      createHttpProviderRuntimeSettingsApi(serverOrigin).validate(payload),
  });
}
