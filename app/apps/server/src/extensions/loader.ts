import { existsSync, lstatSync, readFileSync, realpathSync } from "node:fs";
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
    updateTask(
      serverId: unknown,
      taskId: unknown,
      inputResponses: unknown,
      request?: Record<string, unknown>,
    ): Promise<unknown>;
    cancelTask(serverId: unknown, taskId: unknown): Promise<unknown>;
    listTasks?(serverId?: unknown): Promise<unknown[]>;
  };
  readonly skillGate?: {
    listSkills?(serverId: unknown, request?: Record<string, unknown>): Promise<unknown>;
    stageSkillManifest?(input: Record<string, unknown>): Promise<unknown>;
    readSkillResource(input: Record<string, unknown>): Promise<unknown>;
    listTools?(serverId: unknown): Promise<unknown>;
    callTool?(input: Record<string, unknown>): Promise<unknown>;
    listResources?(serverId: unknown): Promise<unknown>;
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

function isPackagedDistLayout(moduleDir: string): boolean {
  if (/(?:^|[\\/])dist(?:[\\/]|$)/.test(moduleDir)) {
    return true;
  }
  return (
    existsSync(resolve(moduleDir, "bin")) ||
    existsSync(resolve(moduleDir, "../bin")) ||
    existsSync(resolve(moduleDir, "drizzle")) ||
    existsSync(resolve(moduleDir, "../drizzle"))
  );
}

function isPackagedRuntime(
  env: Readonly<Record<string, string | undefined>> = process.env,
  moduleDir: string = import.meta.dirname,
  resourcesPath: unknown = (process as { resourcesPath?: unknown }).resourcesPath,
): boolean {
  if (env.AFDESK_PACKAGED === "1") return true;
  if (typeof resourcesPath === "string" && resourcesPath.trim().length > 0) return true;
  return isPackagedDistLayout(moduleDir);
}

function isValidRealDirectory(candidate: string): boolean {
  try {
    const st = lstatSync(candidate);
    return !st.isSymbolicLink() && st.isDirectory();
  } catch {
    return false;
  }
}

export function resolveBuiltinExtensionsDir(
  explicit?: string,
  env: Readonly<Record<string, string | undefined>> = process.env,
  opts?: { readonly moduleDir?: string; readonly resourcesPath?: unknown },
): string | null {
  if (explicit !== undefined) {
    return isValidRealDirectory(explicit) ? realpathSync(explicit) : null;
  }
  const here = opts?.moduleDir ?? import.meta.dirname;
  const resourcesPath =
    opts && "resourcesPath" in opts
      ? opts.resourcesPath
      : (process as { resourcesPath?: unknown }).resourcesPath;
  if (isPackagedRuntime(env, here, resourcesPath)) {
    const packagedCandidates: string[] = [];
    if (typeof resourcesPath === "string" && resourcesPath.trim().length > 0) {
      packagedCandidates.push(resolve(resourcesPath, "extensions"));
      packagedCandidates.push(resolve(resourcesPath, "app/dist/extensions"));
    }
    packagedCandidates.push(resolve(here, "extensions"));
    if (
      isValidRealDirectory(resolve(here, "../bin")) ||
      isValidRealDirectory(resolve(here, "../drizzle")) ||
      /[\\/]dist[\\/][^\\/]+$/.test(here)
    ) {
      packagedCandidates.push(resolve(here, "../extensions"));
    }
    const matchedPackaged = packagedCandidates.find(
      (candidate) =>
        candidate !== here && isValidRealDirectory(candidate) && hasAnyBuiltinExtension(candidate),
    );
    return matchedPackaged ? realpathSync(matchedPackaged) : null;
  }
  const isDevMode =
    env.AFDESK_DEV === "1" ||
    env.NODE_ENV === "development" ||
    env.VITEST === "true" ||
    /[\\/]src[\\/]extensions$/.test(here);
  if (!isDevMode) {
    return null;
  }
  const candidates = [
    resolve(here, "extensions"),
    resolve(here, "../extensions"),
    resolve(here, "../../extensions"),
    resolve(here, "../../../../../extensions"),
  ];
  const matched = candidates.find(
    (candidate) =>
      candidate !== here && isValidRealDirectory(candidate) && hasAnyBuiltinExtension(candidate),
  );
  return matched ? realpathSync(matched) : null;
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
  if (
    isAbsolute(manifest.entry) ||
    manifest.entry.includes("..") ||
    manifest.entry.includes("\\") ||
    /[\0\r\n]/.test(manifest.entry)
  ) {
    throw new ExtensionLoadError(
      "invalid_envelope",
      `Extension entry must remain relative within extension root: ${manifest.entry}`,
    );
  }
  return { taint: 0, authorityCeiling: 1 };
}

function assertNoSymlinkDir(dirPath: string, parentReal: string): string {
  let st: ReturnType<typeof lstatSync>;
  try {
    st = lstatSync(dirPath);
  } catch {
    throw new ExtensionLoadError("missing_extension_dir", "Extension directory missing");
  }
  if (st.isSymbolicLink()) {
    throw new ExtensionLoadError("symlink_forbidden", "Extension directory symlink forbidden");
  }
  if (!st.isDirectory()) {
    throw new ExtensionLoadError("invalid_extension_dir", "Extension path is not a directory");
  }
  const dirReal = realpathSync(dirPath);
  if (!dirReal.startsWith(`${parentReal}${sep}`)) {
    throw new ExtensionLoadError("path_escape", "Extension directory escaped extensions root");
  }
  return dirReal;
}

function assertNoSymlinkFile(filePath: string, extRootReal: string): string {
  let st: ReturnType<typeof lstatSync>;
  try {
    st = lstatSync(filePath);
  } catch {
    throw new ExtensionLoadError("missing_manifest", "Extension manifest missing");
  }
  if (st.isSymbolicLink()) {
    throw new ExtensionLoadError("symlink_forbidden", "Extension file symlink forbidden");
  }
  if (!st.isFile()) {
    throw new ExtensionLoadError("invalid_manifest", "Extension manifest is not a regular file");
  }
  const fileReal = realpathSync(filePath);
  if (!fileReal.startsWith(`${extRootReal}${sep}`)) {
    throw new ExtensionLoadError("path_escape", "Extension manifest escaped extension root");
  }
  return fileReal;
}

function resolveContainedEntry(extRootReal: string, entry: string): string {
  const normalizedEntry = entry.replace(/^(?:\.\/)+/, "");
  const segments = normalizedEntry.split("/").filter((s) => s.length > 0);
  if (segments.length === 0) {
    throw new ExtensionLoadError("invalid_envelope", "Extension entry path is empty");
  }
  let cursor = extRootReal;
  for (let i = 0; i < segments.length; i += 1) {
    const seg = segments[i];
    if (!seg || seg === "." || seg === "..") {
      throw new ExtensionLoadError("path_escape", `Unsafe entry segment: ${entry}`);
    }
    cursor = join(cursor, seg);
    let st: ReturnType<typeof lstatSync>;
    try {
      st = lstatSync(cursor);
    } catch {
      throw new ExtensionLoadError("missing_entry", `Extension entry missing: ${entry}`);
    }
    if (st.isSymbolicLink()) {
      throw new ExtensionLoadError(
        "symlink_forbidden",
        `Extension entry symlink forbidden: ${entry}`,
      );
    }
    if (i < segments.length - 1 && !st.isDirectory()) {
      throw new ExtensionLoadError(
        "invalid_entry",
        `Extension entry parent is not a directory: ${entry}`,
      );
    }
    if (i === segments.length - 1 && !st.isFile()) {
      throw new ExtensionLoadError("invalid_entry", `Extension entry is not a file: ${entry}`);
    }
  }
  const entryReal = realpathSync(cursor);
  if (!entryReal.startsWith(`${extRootReal}${sep}`)) {
    throw new ExtensionLoadError("path_escape", `Extension entry escaped root: ${entry}`);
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

  const extensionsDir = resolveBuiltinExtensionsDir(opts.extensionsDir, env);
  if (!extensionsDir) {
    return { extensions, extensionsDir: null, bOff: false, errors };
  }

  for (const dirId of ALLOWED_BUILTIN_EXTENSION_IDS) {
    const extRoot = join(extensionsDir, dirId);
    const manifestPath = join(extRoot, "extension.json");
    if (!existsSync(extRoot) && !existsSync(manifestPath)) {
      continue;
    }

    let extRootReal: string;
    let manifestReal: string;
    try {
      extRootReal = assertNoSymlinkDir(extRoot, extensionsDir);
      manifestReal = assertNoSymlinkFile(manifestPath, extRootReal);
    } catch (error) {
      const code = error instanceof ExtensionLoadError ? error.code : "extension_load_failed";
      errors.push({ extensionId: dirId, code });
      continue;
    }

    let rawManifest: unknown;
    try {
      rawManifest = JSON.parse(readFileSync(manifestReal, "utf8"));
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
      const entryReal = resolveContainedEntry(extRootReal, manifest.entry);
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
        rootDir: extRootReal,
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
