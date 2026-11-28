import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import {
  type AfPresetSummary,
  AfPresetSummarySchema,
  AutonomyLevel,
  normalizeAfModelValue,
  ReasoningEffort,
} from "@codeden/contracts";
import { SCOPE_TIER_BY_PROVIDER, scopeTierForProvider } from "@codeden/providers";
import { z } from "zod";
import { badRequest } from "../services/errors";

export type ResolvedProviderId = "claude" | "codex";

export interface ResolvedProviderPreset {
  readonly provider: ResolvedProviderId;
  readonly execArgs: readonly string[];
}

const RESERVED_PROVIDERS = new Set<string>(Object.keys(SCOPE_TIER_BY_PROVIDER));

function isScopedAfProvider(provider: string): provider is ResolvedProviderId {
  return (
    (provider === "claude" || provider === "codex") && scopeTierForProvider(provider) === "scoped"
  );
}

function rejectUnsupportedAfProvider(provider: string): never {
  const tier = scopeTierForProvider(provider);
  throw badRequest(
    `Provider "${provider}" (tier: ${tier}) does not support afScope; only scoped providers (claude, codex) are allowed for af start`,
    "unsupported",
  );
}

const SafeModelSchema = z
  .string()
  .refine((v) => v.length > 0 && !v.startsWith("-") && !/[\0\p{Cc}]/u.test(v));

const SafeExecArgSchema = z.string().refine((v) => v.length > 0 && !/[\0\r\n]/u.test(v));

const PresetNameSchema = z
  .string()
  .refine(
    (v) =>
      v.length > 0 && !v.startsWith("-") && !RESERVED_PROVIDERS.has(v) && !/[\s\0\p{Cc}]/u.test(v),
  );

const PresetEntrySchema = z
  .object({
    provider: z
      .enum(["claude", "codex"])
      .refine((provider) => scopeTierForProvider(provider) === "scoped", {
        message: "Preset provider must be a scoped af provider",
      }),
    model: SafeModelSchema.transform((v) => normalizeAfModelValue(v) ?? undefined).optional(),
    effort: ReasoningEffort.optional(),
    autonomy: AutonomyLevel.optional(),
    exec_args: z.array(SafeExecArgSchema).optional(),
  })
  .strict();

type PresetEntry = z.infer<typeof PresetEntrySchema>;

const PresetsRecordSchema = z.record(PresetNameSchema, PresetEntrySchema);

const WrappedPresetsSchema = z
  .object({
    presets: PresetsRecordSchema,
  })
  .strict();

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function validateModelForProvider(provider: ResolvedProviderId, model: string): void {
  const slashIdx = model.indexOf("/");
  if (slashIdx > 0) {
    const prefix = model.slice(0, slashIdx).toLowerCase();
    if (
      (provider === "claude" && prefix !== "claude" && prefix !== "anthropic") ||
      (provider === "codex" && prefix !== "codex" && prefix !== "openai")
    ) {
      throw badRequest(`Model "${model}" does not belong to provider "${provider}"`);
    }
  }
  const lower = model.toLowerCase();
  if (provider === "claude" && /^(gpt-|o[134]($|-)|codex$)/.test(lower)) {
    throw badRequest(`Model "${model}" does not belong to provider "claude"`);
  }
  if (provider === "codex" && /^claude(-|\[|$)/.test(lower)) {
    throw badRequest(`Model "${model}" does not belong to provider "codex"`);
  }
}

function expandPresetToExecArgs(entry: PresetEntry): string[] {
  const args: string[] = [];
  const custom = entry.exec_args ?? [];
  const hasFlag = (flags: readonly string[]) =>
    custom.some((arg) => flags.includes(arg) || flags.some((f) => arg.startsWith(`${f}=`)));

  const hasConfigKey = (key: string) =>
    custom.some((arg) => {
      const normalized = arg.startsWith("--config=")
        ? arg.slice("--config=".length)
        : arg.startsWith("-c=")
          ? arg.slice("-c=".length)
          : arg;
      const eq = normalized.indexOf("=");
      return eq > 0 && normalized.slice(0, eq).trim() === key;
    });

  if (entry.model !== undefined) {
    validateModelForProvider(entry.provider, entry.model);
    if (!hasFlag(["--model", "-m"])) {
      args.push("--model", entry.model);
    }
  }

  if (entry.provider === "claude") {
    if (entry.effort !== undefined && !hasFlag(["--effort"])) {
      args.push("--effort", entry.effort === "minimal" ? "low" : entry.effort);
    }
    if (entry.autonomy !== undefined && !hasFlag(["--permission-mode"])) {
      const modeMap: Record<z.infer<typeof AutonomyLevel>, string> = {
        read_only: "default",
        supervised: "default",
        auto: "acceptEdits",
        full: "bypassPermissions",
      };
      args.push("--permission-mode", modeMap[entry.autonomy]);
      if (entry.autonomy === "full" && !custom.includes("--dangerously-skip-permissions")) {
        args.push("--dangerously-skip-permissions");
      }
    }
  } else if (entry.provider === "codex") {
    if (entry.effort !== undefined && !hasConfigKey("model_reasoning_effort")) {
      args.push("-c", `model_reasoning_effort="${entry.effort}"`);
    }
    if (entry.autonomy !== undefined && !hasFlag(["--ask-for-approval", "-a", "--sandbox", "-s"])) {
      const approval =
        entry.autonomy === "read_only"
          ? "never"
          : entry.autonomy === "supervised"
            ? "untrusted"
            : "on-request";
      const sandbox = entry.autonomy === "read_only" ? "read-only" : "workspace-write";
      args.push("--ask-for-approval", approval, "--sandbox", sandbox);
      if (entry.autonomy === "full" && !hasConfigKey("sandbox_workspace_write.network_access")) {
        args.push("-c", "sandbox_workspace_write.network_access=true");
      }
    }
  }

  args.push(...custom);
  return args;
}

export function loadPresetsFile(homeDir: string): Record<string, PresetEntry> {
  const filePath = join(homeDir, "presets.json");
  if (!existsSync(filePath)) return {};

  let raw: unknown;
  try {
    raw = JSON.parse(readFileSync(filePath, "utf8"));
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    throw badRequest(`Invalid presets.json: ${msg}`);
  }

  if (isRecord(raw) && "presets" in raw && isRecord(raw.presets) && !("provider" in raw.presets)) {
    const parsed = WrappedPresetsSchema.safeParse(raw);
    if (!parsed.success) {
      throw badRequest(`Malformed presets.json: ${z.prettifyError(parsed.error)}`);
    }
    return parsed.data.presets;
  }

  const parsed = PresetsRecordSchema.safeParse(raw);
  if (!parsed.success) {
    throw badRequest(`Malformed presets.json: ${z.prettifyError(parsed.error)}`);
  }
  return parsed.data;
}

export function resolveStartProvider(
  providerInput: string,
  homeDir?: string,
): ResolvedProviderPreset {
  if (isScopedAfProvider(providerInput)) {
    return { provider: providerInput, execArgs: [] };
  }
  if (RESERVED_PROVIDERS.has(providerInput)) {
    rejectUnsupportedAfProvider(providerInput);
  }
  if (!homeDir) {
    throw badRequest(`Unknown provider or preset: ${providerInput}`);
  }
  const presets = loadPresetsFile(homeDir);
  if (!Object.hasOwn(presets, providerInput)) {
    throw badRequest(`Unknown provider or preset: ${providerInput}`);
  }
  const entry = presets[providerInput];
  if (!entry) {
    throw badRequest(`Unknown provider or preset: ${providerInput}`);
  }
  if (!isScopedAfProvider(entry.provider)) {
    rejectUnsupportedAfProvider(entry.provider);
  }
  return {
    provider: entry.provider,
    execArgs: expandPresetToExecArgs(entry),
  };
}

export function listPresetSummaries(homeDir?: string): AfPresetSummary[] {
  if (!homeDir) return [];
  try {
    const entries = loadPresetsFile(homeDir);
    const summaries: AfPresetSummary[] = [];
    for (const [name, entry] of Object.entries(entries).sort(([a], [b]) => a.localeCompare(b))) {
      if (!isScopedAfProvider(entry.provider)) continue;
      const parsed = AfPresetSummarySchema.safeParse({
        name,
        provider: entry.provider,
        ...(entry.model !== undefined ? { model: entry.model } : {}),
        ...(entry.effort !== undefined ? { effort: entry.effort } : {}),
        ...(entry.autonomy !== undefined ? { autonomy: entry.autonomy } : {}),
      });
      if (parsed.success) summaries.push(parsed.data);
    }
    return summaries;
  } catch {
    return [];
  }
}
