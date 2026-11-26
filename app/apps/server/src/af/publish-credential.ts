import { existsSync, lstatSync, readFileSync, realpathSync, statSync } from "node:fs";
import {
  basename,
  dirname,
  isAbsolute,
  join,
  relative,
  resolve as resolvePath,
  sep,
} from "node:path";
import { canonicalPath } from "./legacy-guard";

export const CODEDEN_GIT_CREDENTIAL_FILE_ENV = "CODEDEN_GIT_CREDENTIAL_FILE";
export const AFDESK_DATA_VOLUME_ROOT_ENV = "AFDESK_DATA_VOLUME_ROOT";
export const DEFAULT_DATA_VOLUME_ROOT = "/data";
export const DEFAULT_PUBLISH_GIT_SCOPE = "https://github.com";
export const DEFAULT_PUBLISH_GIT_USERNAME = "x-access-token";
export const PUBLISH_GIT_USERNAME_ENV = "AF_PUBLISH_GIT_USERNAME";
export const PUBLISH_GIT_PASSWORD_ENV = "AF_PUBLISH_GIT_PASSWORD";
export const PUBLISH_CREDENTIAL_REDACTION = "[REDACTED]";

const INLINE_CREDENTIAL_HELPER = `!f() { test "$1" = get || exit 0; printf 'username=%s\\npassword=%s\\n' "$${PUBLISH_GIT_USERNAME_ENV}" "$${PUBLISH_GIT_PASSWORD_ENV}"; }; f`;

export type PublishCredentialErrorCode =
  | "publish_credential_invalid_path"
  | "publish_credential_unreadable"
  | "publish_credential_permissions_too_open"
  | "publish_credential_forbidden_path"
  | "publish_credential_invalid_content";

export class PublishCredentialError extends Error {
  constructor(
    readonly code: PublishCredentialErrorCode,
    message: string,
    options?: ErrorOptions,
  ) {
    super(message, options);
    this.name = "PublishCredentialError";
  }
}

export interface PublishCredentialConfig {
  readonly file?: string;
  readonly dataVolumeRoot?: string;
  readonly forbiddenRoots?: readonly string[];
  readonly scope?: string;
  readonly username?: string;
  readonly env?: Readonly<Record<string, string | undefined>>;
  readonly platform?: NodeJS.Platform;
  readonly skipPermissionCheck?: boolean;
  readonly checkGitAncestor?: boolean;
}

export type LoadPublishCredentialOptions = PublishCredentialConfig;

export interface ValidatedPublishCredentialPath {
  readonly configuredPath: string;
  readonly lexicalPath: string;
  readonly resolvedPath: string;
}

export interface PublishCredentialHandle {
  readonly sourcePath: string;
  readonly scope: string;
  applyToPublishEnv(baseEnv: NodeJS.ProcessEnv): NodeJS.ProcessEnv;
  redact(text: string): string;
  assertPathAllowed(forbiddenRoots: readonly string[]): void;
  toJSON(): { readonly configured: true; readonly sourcePath: string; readonly scope: string };
  toString(): string;
}

export function resolvePublishCredentialFilePath(
  explicit?: string,
  env: Readonly<Record<string, string | undefined>> = process.env,
): string | undefined {
  const fromExplicit = explicit?.trim();
  if (fromExplicit) return fromExplicit;
  const fromEnv = env[CODEDEN_GIT_CREDENTIAL_FILE_ENV]?.trim();
  return fromEnv || undefined;
}

function lexicalCanonicalPath(filePath: string): string {
  const normalized = resolvePath(filePath);
  const parent = canonicalPath(dirname(normalized));
  const name = basename(normalized);
  const joined = name ? join(parent, name) : parent;
  return process.platform === "win32" ? joined.toLowerCase() : joined;
}

function hasGitAncestor(startDir: string): string | null {
  let current = canonicalPath(startDir);
  for (;;) {
    if (existsSync(join(current, ".git"))) {
      return current;
    }
    const parent = dirname(current);
    if (parent === current) return null;
    current = parent;
  }
}

function isWithinNormalizedRoot(root: string, candidate: string): boolean {
  const rel = relative(root, candidate);
  return (
    rel === "" ||
    (rel !== ".." && !rel.startsWith(`..${sep}`) && !rel.startsWith("../") && !isAbsolute(rel))
  );
}

function assertPathsNotForbidden(
  configuredPath: string,
  lexicalPath: string,
  resolvedPath: string,
  forbiddenRoots: readonly string[],
): void {
  const rawConfigured =
    process.platform === "win32"
      ? resolvePath(configuredPath).toLowerCase()
      : resolvePath(configuredPath);
  const canonicalResolved =
    process.platform === "win32" ? resolvedPath.toLowerCase() : resolvedPath;
  for (const rawRoot of forbiddenRoots) {
    const trimmedRoot = rawRoot.trim();
    if (!trimmedRoot) continue;
    const normalizedRoot =
      process.platform === "win32"
        ? resolvePath(trimmedRoot).toLowerCase()
        : resolvePath(trimmedRoot);
    const canonRoot = canonicalPath(trimmedRoot);
    if (
      isWithinNormalizedRoot(normalizedRoot, rawConfigured) ||
      isWithinNormalizedRoot(canonRoot, lexicalPath) ||
      isWithinNormalizedRoot(canonRoot, canonicalResolved)
    ) {
      throw new PublishCredentialError(
        "publish_credential_forbidden_path",
        `Refusing publish credential file "${resolvedPath}" because it resolves inside forbidden root "${trimmedRoot}".`,
      );
    }
  }
}

export function validatePublishCredentialPath(
  filePath: string,
  opts: {
    readonly forbiddenRoots?: readonly string[];
    readonly dataVolumeRoot?: string;
    readonly env?: Readonly<Record<string, string | undefined>>;
    readonly checkGitAncestor?: boolean;
  } = {},
): ValidatedPublishCredentialPath {
  const trimmed = filePath.trim();
  if (!trimmed || !isAbsolute(trimmed)) {
    throw new PublishCredentialError(
      "publish_credential_invalid_path",
      `Publish credential file path must be an absolute path: "${filePath}".`,
    );
  }

  try {
    lstatSync(trimmed);
  } catch (error) {
    throw new PublishCredentialError(
      "publish_credential_unreadable",
      `Publish credential file "${trimmed}" is not accessible: ${error instanceof Error ? error.message : String(error)}`,
      { cause: error },
    );
  }

  let resolvedPath: string;
  try {
    resolvedPath = realpathSync.native(trimmed);
  } catch (error) {
    throw new PublishCredentialError(
      "publish_credential_unreadable",
      `Failed to resolve publish credential file "${trimmed}": ${error instanceof Error ? error.message : String(error)}`,
      { cause: error },
    );
  }

  let stat: ReturnType<typeof statSync>;
  try {
    stat = statSync(resolvedPath);
  } catch (error) {
    throw new PublishCredentialError(
      "publish_credential_unreadable",
      `Failed to stat publish credential file "${resolvedPath}": ${error instanceof Error ? error.message : String(error)}`,
      { cause: error },
    );
  }

  if (!stat.isFile()) {
    throw new PublishCredentialError(
      "publish_credential_unreadable",
      `Publish credential path "${resolvedPath}" must be a regular file.`,
    );
  }

  const lexicalPath = lexicalCanonicalPath(trimmed);
  const env = opts.env ?? process.env;
  const allForbiddenRoots: string[] = [DEFAULT_DATA_VOLUME_ROOT];
  if (opts.dataVolumeRoot?.trim()) allForbiddenRoots.push(opts.dataVolumeRoot.trim());
  const envDataVolume = env[AFDESK_DATA_VOLUME_ROOT_ENV]?.trim();
  if (envDataVolume) allForbiddenRoots.push(envDataVolume);
  const envStateRoot = env.AGENT_FLOW_STATE_ROOT?.trim();
  if (envStateRoot) allForbiddenRoots.push(envStateRoot);
  if (opts.forbiddenRoots) {
    for (const root of opts.forbiddenRoots) {
      if (root.trim()) allForbiddenRoots.push(root.trim());
    }
  }

  assertPathsNotForbidden(trimmed, lexicalPath, resolvedPath, allForbiddenRoots);

  if (opts.checkGitAncestor !== false) {
    const lexicalGit = hasGitAncestor(dirname(lexicalPath));
    if (lexicalGit) {
      throw new PublishCredentialError(
        "publish_credential_forbidden_path",
        `Refusing publish credential file "${trimmed}" inside git repository "${lexicalGit}".`,
      );
    }
    const resolvedGit = hasGitAncestor(dirname(resolvedPath));
    if (resolvedGit) {
      throw new PublishCredentialError(
        "publish_credential_forbidden_path",
        `Refusing publish credential file "${resolvedPath}" inside git repository "${resolvedGit}".`,
      );
    }
  }

  return {
    configuredPath: trimmed,
    lexicalPath,
    resolvedPath,
  };
}

function appendGitConfigOverrides(
  env: NodeJS.ProcessEnv,
  entries: ReadonlyArray<readonly [string, string]>,
): void {
  const rawCount = Number.parseInt(env.GIT_CONFIG_COUNT ?? "", 10);
  let idx = Number.isInteger(rawCount) && rawCount > 0 ? rawCount : 0;
  for (const [key, value] of entries) {
    env[`GIT_CONFIG_KEY_${idx}`] = key;
    env[`GIT_CONFIG_VALUE_${idx}`] = value;
    idx += 1;
  }
  env.GIT_CONFIG_COUNT = String(idx);
}

function createPublishCredentialHandle(params: {
  readonly token: string;
  readonly configuredPath: string;
  readonly lexicalPath: string;
  readonly resolvedPath: string;
  readonly scope: string;
  readonly username: string;
}): PublishCredentialHandle {
  const secretToken = params.token;
  const encodedToken = encodeURIComponent(secretToken);
  const { configuredPath, lexicalPath, resolvedPath, scope, username } = params;

  return {
    sourcePath: resolvedPath,
    scope,
    applyToPublishEnv(baseEnv: NodeJS.ProcessEnv): NodeJS.ProcessEnv {
      const nextEnv: NodeJS.ProcessEnv = { ...baseEnv };
      delete nextEnv[CODEDEN_GIT_CREDENTIAL_FILE_ENV];
      nextEnv.GH_TOKEN = secretToken;
      nextEnv.GIT_TERMINAL_PROMPT = "0";
      nextEnv[PUBLISH_GIT_USERNAME_ENV] = username;
      nextEnv[PUBLISH_GIT_PASSWORD_ENV] = secretToken;
      appendGitConfigOverrides(nextEnv, [
        ["credential.helper", ""],
        [`credential.${scope}.helper`, INLINE_CREDENTIAL_HELPER],
      ]);
      return nextEnv;
    },
    redact(text: string): string {
      if (!text) return text;
      let out = text.split(secretToken).join(PUBLISH_CREDENTIAL_REDACTION);
      if (encodedToken !== secretToken && encodedToken.length > 0) {
        out = out.split(encodedToken).join(PUBLISH_CREDENTIAL_REDACTION);
      }
      return out;
    },
    assertPathAllowed(forbiddenRoots: readonly string[]): void {
      assertPathsNotForbidden(configuredPath, lexicalPath, resolvedPath, forbiddenRoots);
    },
    toJSON() {
      return { configured: true as const, sourcePath: resolvedPath, scope };
    },
    toString() {
      return "[PublishCredentialHandle]";
    },
  };
}

export function loadPublishCredential(
  opts: LoadPublishCredentialOptions = {},
): PublishCredentialHandle | undefined {
  const env = opts.env ?? process.env;
  const filePath = resolvePublishCredentialFilePath(opts.file, env);
  if (!filePath) return undefined;

  const validated = validatePublishCredentialPath(filePath, {
    forbiddenRoots: opts.forbiddenRoots,
    dataVolumeRoot: opts.dataVolumeRoot,
    env,
    checkGitAncestor: opts.checkGitAncestor,
  });

  const platform = opts.platform ?? process.platform;
  if (platform !== "win32" && !opts.skipPermissionCheck) {
    const mode = statSync(validated.resolvedPath).mode & 0o777;
    if ((mode & 0o077) !== 0) {
      throw new PublishCredentialError(
        "publish_credential_permissions_too_open",
        `Publish credential file "${validated.resolvedPath}" has mode 0${mode.toString(8)}; group/world access is forbidden (expected 0400 or 0600).`,
      );
    }
  }

  let raw: string;
  try {
    raw = readFileSync(validated.resolvedPath, "utf8");
  } catch (error) {
    throw new PublishCredentialError(
      "publish_credential_unreadable",
      `Failed to read publish credential file "${validated.resolvedPath}": ${error instanceof Error ? error.message : String(error)}`,
      { cause: error },
    );
  }

  const token = raw.replace(/\r?\n$/, "");
  if (!token || /[\s\0]/.test(token)) {
    throw new PublishCredentialError(
      "publish_credential_invalid_content",
      `Publish credential file "${validated.resolvedPath}" must contain a single non-empty token without whitespace.`,
    );
  }

  return createPublishCredentialHandle({
    token,
    configuredPath: validated.configuredPath,
    lexicalPath: validated.lexicalPath,
    resolvedPath: validated.resolvedPath,
    scope: opts.scope?.trim() || DEFAULT_PUBLISH_GIT_SCOPE,
    username: opts.username?.trim() || DEFAULT_PUBLISH_GIT_USERNAME,
  });
}
