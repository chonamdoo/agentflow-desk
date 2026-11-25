import { existsSync, readFileSync, realpathSync, statSync } from "node:fs";
import { isAbsolute, join, resolve, sep } from "node:path";
import { pathToFileURL } from "node:url";
import {
  type ExtensionCapability,
  type ExtensionManifest,
  ExtensionManifestSchema,
} from "@codeden/contracts";
import type { LoadedExtensionDescriptor } from "./capability-gate";
import { type McpLogRedactedRecord, redactMcpTarget } from "./redact";

export const ALLOWED_BUILTIN_EXTENSION_IDS = Object.freeze([
  "ext-mcp-tasks",
  "ext-mcp-skills",
  "ext-mcp-files",
] as const);

export type BuiltinExtensionId = (typeof ALLOWED_BUILTIN_EXTENSION_IDS)[number];

const ALLOWED_EXTENSION_ID_SET = new Set<string>(ALLOWED_BUILTIN_EXTENSION_IDS);

export interface ExtensionScopedPorts {
  readonly taskLedger?: {
    createTask(input: Record<string, unknown>): Promise<unknown>;
    getTask(serverId: unknown, taskId: unknown): Promise<unknown>;
    updateTask(serverId: unknown, taskId: unknown, inputResponses: unknown): Promise<unknown>;
    cancelTask(serverId: unknown, taskId: unknown): Promise<unknown>;
  };
  readonly skillGate?: {
    listSkills(serverId: unknown): Promise<unknown>;
    stageSkillManifest(input: Record<string, unknown>): Promise<unknown>;
    readSkillResource(input: Record<string, unknown>): Promise<unknown>;
  };
  readonly fileBridge?: {
    handleUpload(input: Record<string, unknown>): Promise<Record<string, unknown>>;
    handleDownload(input: Record<string, unknown>): Promise<Record<string, unknown>>;
  };
}

export interface ExtensionHostContext {
  readonly metadata: Record<string, unknown>;
  readonly shim: (shimId: string) => void;
  readonly log: (record: Record<string, unknown>) => void;
  readonly ports: ExtensionScopedPorts;
}

interface ExtensionModuleShape {
  createExtension?: (host: ExtensionHostContext) => {
    readonly id?: unknown;
    readonly capability?: unknown;
    readonly shims?: unknown;
    readonly metadata?: unknown;
    readonly invoke?: (request: Record<string, unknown>) => Promise<Record<string, unknown>>;
  };
}

export class ExtensionLoadError extends Error {
  readonly code: string;

  constructor(code: string, message: string) {
    super(message);
    this.name = "ExtensionLoadError";
    this.code = code;
  }
}

function hasAnyBuiltinExtension(dir: string): boolean {
  return ALLOWED_BUILTIN_EXTENSION_IDS.some((id) => existsSync(join(dir, id, "extension.json")));
}

export function resolveBuiltinExtensionsDir(explicit?: string): string | null {
  if (explicit !== undefined) {
    return existsSync(explicit) ? explicit : null;
  }
  const here = import.meta.dirname;
  const candidates = [
    resolve(here, "extensions"),
    resolve(here, "../extensions"),
    resolve(here, "../../extensions"),
    resolve(here, "../../../../../extensions"),
  ];
  return (
    candidates.find((candidate) => candidate !== here && hasAnyBuiltinExtension(candidate)) ?? null
  );
}

export function isClassBExtensionsDisabled(
  env: Readonly<Record<string, string | undefined>> = process.env,
): boolean {
  return env.AFDESK_B_OFF === "1";
}

export function assertUntrustedImportBlocked(sourceKind: string): never {
  throw new ExtensionLoadError(
    "untrusted_dynamic_import_forbidden",
    `Dynamic ESM import is forbidden for ${sourceKind}; external links and imported skills are data-only.`,
  );
}

export function validateExtensionEnvelope(manifest: ExtensionManifest): {
  readonly taint: 0;
  readonly authorityCeiling: 1;
} {
  if (manifest.schema !== 1 || !ALLOWED_EXTENSION_ID_SET.has(manifest.id)) {
    throw new ExtensionLoadError("invalid_envelope", `Invalid extension id: ${manifest.id}`);
  }
  if (isAbsolute(manifest.entry) || manifest.entry.includes("..")) {
    throw new ExtensionLoadError(
      "invalid_envelope",
      `Extension entry must remain relative within extension root: ${manifest.entry}`,
    );
  }
  return { taint: 0, authorityCeiling: 1 };
}

function resolveContainedEntry(extDir: string, entry: string): string {
  const rootReal = realpathSync(extDir);
  const candidate = resolve(rootReal, entry);
  if (!existsSync(candidate)) {
    throw new ExtensionLoadError("missing_entry", `Extension entry missing: ${entry}`);
  }
  const entryReal = realpathSync(candidate);
  if (entryReal !== rootReal && !entryReal.startsWith(`${rootReal}${sep}`)) {
    throw new ExtensionLoadError("path_escape", `Extension entry escaped root: ${entry}`);
  }
  const st = statSync(entryReal);
  if (!st.isFile()) {
    throw new ExtensionLoadError("invalid_entry", `Extension entry is not a file: ${entry}`);
  }
  return entryReal;
}

export interface LoadExtensionsOptions {
  readonly extensionsDir?: string;
  readonly classBEnabled?: boolean;
  readonly env?: Readonly<Record<string, string | undefined>>;
  readonly ports?: ExtensionScopedPorts;
  readonly onShimInvoked?: (shimId: string, manifest: ExtensionManifest) => void;
  readonly onLog?: (record: McpLogRedactedRecord) => void;
}

export interface LoadExtensionsResult {
  readonly extensions: Map<ExtensionCapability, LoadedExtensionDescriptor>;
  readonly extensionsDir: string | null;
  readonly bOff: boolean;
  readonly errors: ReadonlyArray<{ readonly extensionId: string; readonly code: string }>;
}

export async function loadBuiltinExtensions(
  opts: LoadExtensionsOptions = {},
): Promise<LoadExtensionsResult> {
  const env = opts.env ?? process.env;
  const bOff = opts.classBEnabled === false || isClassBExtensionsDisabled(env);
  const extensions = new Map<ExtensionCapability, LoadedExtensionDescriptor>();
  const errors: Array<{ extensionId: string; code: string }> = [];

  if (bOff) {
    return { extensions, extensionsDir: null, bOff: true, errors };
  }

  const extensionsDir = resolveBuiltinExtensionsDir(opts.extensionsDir);
  if (!extensionsDir) {
    return { extensions, extensionsDir: null, bOff: false, errors };
  }

  for (const dirId of ALLOWED_BUILTIN_EXTENSION_IDS) {
    const extRoot = join(extensionsDir, dirId);
    const manifestPath = join(extRoot, "extension.json");
    if (!existsSync(extRoot) || !existsSync(manifestPath)) {
      continue;
    }

    let rawManifest: unknown;
    try {
      rawManifest = JSON.parse(readFileSync(manifestPath, "utf8"));
    } catch {
      errors.push({ extensionId: dirId, code: "invalid_manifest" });
      continue;
    }

    const parsed = ExtensionManifestSchema.safeParse(rawManifest);
    if (!parsed.success || parsed.data.id !== dirId) {
      errors.push({ extensionId: dirId, code: "invalid_manifest" });
      continue;
    }

    try {
      const manifest = parsed.data;
      validateExtensionEnvelope(manifest);
      const entryReal = resolveContainedEntry(extRoot, manifest.entry);
      const primaryShimId = manifest.shims[0];
      if (!primaryShimId) {
        errors.push({ extensionId: dirId, code: "invalid_manifest" });
        continue;
      }

      const mod = (await import(pathToFileURL(entryReal).href)) as ExtensionModuleShape;
      if (typeof mod.createExtension !== "function") {
        errors.push({ extensionId: dirId, code: "invalid_module_export" });
        continue;
      }

      const opaqueMetadata = manifest.metadata;
      const scopedHost: ExtensionHostContext = {
        metadata: opaqueMetadata,
        shim: (shimId: string) => {
          if (!manifest.shims.includes(shimId)) {
            throw new ExtensionLoadError("unregistered_shim", `Shim ${shimId} not declared`);
          }
          opts.onShimInvoked?.(shimId, manifest);
        },
        log: (record: Record<string, unknown>) => {
          opts.onLog?.(redactMcpTarget(record));
        },
        ports: opts.ports ?? {},
      };

      const instance = mod.createExtension(scopedHost);
      if (
        !instance ||
        instance.id !== manifest.id ||
        instance.capability !== manifest.capability ||
        typeof instance.invoke !== "function"
      ) {
        errors.push({ extensionId: dirId, code: "invalid_extension_instance" });
        continue;
      }

      extensions.set(manifest.capability, {
        manifest,
        rootDir: extRoot,
        entryPath: entryReal,
        shimId: primaryShimId,
        metadata: opaqueMetadata,
        invoke: instance.invoke,
      });
    } catch (error) {
      const code = error instanceof ExtensionLoadError ? error.code : "extension_load_failed";
      errors.push({ extensionId: dirId, code });
    }
  }

  return { extensions, extensionsDir, bOff: false, errors };
}
