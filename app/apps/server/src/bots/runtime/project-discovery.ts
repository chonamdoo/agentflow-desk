import { lstatSync, readFileSync, realpathSync } from "node:fs";
import { isAbsolute, join, relative, resolve } from "node:path";
import type { DatabaseSync } from "node:sqlite";
import type { RegisteredTool } from "@codeden/contracts/bots";
import { readActiveVitestFaults } from "../core/vitest-fault-harness";

export interface RegisteredProjectCatalogItem {
  readonly id: string;
  readonly name: string;
}

export interface RegisteredProjectRootInfo {
  readonly id: string;
  readonly name: string;
  readonly rootPath: string;
}

export interface RegisteredProjectStatusSnapshot {
  readonly id: string;
  readonly name: string;
  readonly active: boolean;
  readonly cardCounts: Readonly<Record<string, number>>;
  readonly totalCards: number;
  readonly activeRuns: number;
  readonly waitingHuman: number;
  readonly held: boolean;
  readonly holdMode: string | null;
}

export interface ProjectCatalogPort {
  isProjectionInitialized(): boolean;
  listRegisteredProjects(): readonly RegisteredProjectCatalogItem[];
  getProjectStatus(projectId: string): RegisteredProjectStatusSnapshot | null;
  resolveProjectRoot(projectId: string): RegisteredProjectRootInfo | null;
}

export interface ProjectDiscoveryToolSchema {
  readonly name: "list_registered_projects" | "inspect_project_status" | "read_project_file";
  readonly description: string;
  readonly actionClass: "read_local";
  readonly parameters: Readonly<Record<string, unknown>>;
}

export const PROJECT_DISCOVERY_TOOL_SCHEMAS: readonly ProjectDiscoveryToolSchema[] = Object.freeze([
  {
    name: "list_registered_projects",
    description:
      "List currently registered projects (ID and display name only) fresh from the host catalog.",
    actionClass: "read_local",
    parameters: { type: "object", properties: {}, additionalProperties: false },
  },
  {
    name: "inspect_project_status",
    description: "Inspect read-only summary status of a registered project by projectId.",
    actionClass: "read_local",
    parameters: {
      type: "object",
      properties: { projectId: { type: "string" } },
      required: ["projectId"],
      additionalProperties: false,
    },
  },
  {
    name: "read_project_file",
    description:
      "Read a text file inside a registered project root when project read permission is granted.",
    actionClass: "read_local",
    parameters: {
      type: "object",
      properties: {
        projectId: { type: "string" },
        relativePath: { type: "string" },
      },
      required: ["projectId", "relativePath"],
      additionalProperties: false,
    },
  },
]);

export const PROJECT_DISCOVERY_REGISTERED_TOOLS: readonly RegisteredTool[] = Object.freeze([
  { tool: "list_registered_projects", class: "read_local", reversible: true },
  { tool: "inspect_project_status", class: "read_local", reversible: true },
  { tool: "read_project_file", class: "read_local", reversible: true },
]);

export type ProjectDiscoveryToolResult =
  | {
      readonly ok: true;
      readonly tool: "list_registered_projects";
      readonly initialized: boolean;
      readonly projects: readonly RegisteredProjectCatalogItem[];
      readonly duplicateNames: readonly string[];
    }
  | {
      readonly ok: true;
      readonly tool: "inspect_project_status";
      readonly status: RegisteredProjectStatusSnapshot;
    }
  | {
      readonly ok: true;
      readonly tool: "read_project_file";
      readonly projectId: string;
      readonly relativePath: string;
      readonly provenance: "project_file";
      readonly tainted: true;
      readonly content: string;
      readonly truncated: boolean;
      readonly bytesRead: number;
    }
  | {
      readonly ok: false;
      readonly tool: string;
      readonly code: string;
      readonly message: string;
    };

const DEFAULT_MAX_READ_BYTES = 128 * 1024;
const AF_WORKTREE_SEGMENT_RE = /^int-[a-z0-9_-]+$/i;
const SECRET_BASENAME_PATTERNS: readonly RegExp[] = [
  /^\.env(?:\..+)?$/i,
  /\.pem$/i,
  /\.key$/i,
  /\.p12$/i,
  /\.pfx$/i,
  /\.jks$/i,
  /\.keystore$/i,
  /^id_rsa(?:\..+)?$/i,
  /^id_ed25519(?:\..+)?$/i,
  /^id_ecdsa(?:\..+)?$/i,
  /^\.npmrc$/i,
  /^\.netrc$/i,
  /^\.pypirc$/i,
  /^credentials(?:\.[^/]+)?$/i,
  /^secrets?(?:\.[^/]+)?$/i,
  /^\..*(?:secret|token|cred|key).*$/i,
];

function hasTable(db: DatabaseSync, tableName: string): boolean {
  return Boolean(
    db
      .prepare("SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = ?")
      .get(tableName),
  );
}

function hasBotProjectReadPermission(db: DatabaseSync, botId: string, projectId: string): boolean {
  if (!hasTable(db, "bot_capabilities")) return false;
  const rows = db
    .prepare(
      `SELECT capability, scope_json
         FROM bot_capabilities
        WHERE bot_id = ? AND capability IN ('project.read', 'fs.read_project')`,
    )
    .all(botId) as Array<{ readonly capability: string; readonly scope_json: string }>;
  for (const row of rows) {
    try {
      const parsed = JSON.parse(row.scope_json) as Record<string, unknown>;
      if (parsed.allRegistered === true) return true;
      if (typeof parsed.projectId === "string" && parsed.projectId === projectId) return true;
      if (
        Array.isArray(parsed.projectIds) &&
        parsed.projectIds.some((id) => typeof id === "string" && id === projectId)
      ) {
        return true;
      }
    } catch (err) {
      console.error("project-discovery: invalid capability scope_json", err);
    }
  }
  return false;
}

export function executeListRegisteredProjects(
  port: ProjectCatalogPort,
): Extract<ProjectDiscoveryToolResult, { ok: true; tool: "list_registered_projects" }> {
  const initialized = port.isProjectionInitialized();
  const rawProjects = port.listRegisteredProjects();
  const projects = rawProjects.map((entry) => ({
    id: entry.id,
    name: entry.name,
  }));
  const nameCounts = new Map<string, number>();
  for (const project of projects) {
    const key = project.name.trim().toLowerCase();
    nameCounts.set(key, (nameCounts.get(key) ?? 0) + 1);
  }
  const duplicateNames: string[] = [];
  for (const [name, count] of nameCounts.entries()) {
    if (count > 1) duplicateNames.push(name);
  }
  return {
    ok: true,
    tool: "list_registered_projects",
    initialized,
    projects,
    duplicateNames: duplicateNames.sort(),
  };
}

export function executeInspectProjectStatus(
  port: ProjectCatalogPort,
  projectId: string,
): ProjectDiscoveryToolResult {
  const trimmed = projectId.trim();
  if (!trimmed) {
    return {
      ok: false,
      tool: "inspect_project_status",
      code: "invalid_project_id",
      message: "projectId must be non-empty",
    };
  }
  const status = port.getProjectStatus(trimmed);
  if (!status) {
    return {
      ok: false,
      tool: "inspect_project_status",
      code: "project_not_registered",
      message: `Project '${trimmed}' is not currently registered`,
    };
  }
  return {
    ok: true,
    tool: "inspect_project_status",
    status,
  };
}

function validateRelativeProjectPath(
  rawRelativePath: string,
):
  | { readonly ok: true; readonly segments: readonly string[]; readonly normalized: string }
  | { readonly ok: false; readonly code: string; readonly message: string } {
  if (
    typeof rawRelativePath !== "string" ||
    rawRelativePath.length === 0 ||
    rawRelativePath.includes("\0") ||
    rawRelativePath.includes("\\")
  ) {
    return {
      ok: false,
      code: "invalid_relative_path",
      message: "File path must be a clean relative POSIX path",
    };
  }
  if (isAbsolute(rawRelativePath) || rawRelativePath.startsWith("/")) {
    return {
      ok: false,
      code: "absolute_path_forbidden",
      message: "Absolute paths are not permitted for project file reads",
    };
  }
  const stripped = rawRelativePath.startsWith("./") ? rawRelativePath.slice(2) : rawRelativePath;
  const segments = stripped.split("/");
  if (segments.length === 0) {
    return {
      ok: false,
      code: "invalid_relative_path",
      message: "File path must not be empty",
    };
  }
  for (const seg of segments) {
    if (seg === "" || seg === "." || seg === "..") {
      return {
        ok: false,
        code: "path_traversal_forbidden",
        message: "Parent directory traversal and empty path segments are forbidden",
      };
    }
    const lower = seg.toLowerCase();
    if (lower === ".git") {
      return {
        ok: false,
        code: "git_metadata_forbidden",
        message: "Reading .git metadata is forbidden",
      };
    }
    if (lower === ".agent-flow") {
      return {
        ok: false,
        code: "ledger_metadata_forbidden",
        message: "Reading internal ledger directories is forbidden",
      };
    }
    if (AF_WORKTREE_SEGMENT_RE.test(seg)) {
      return {
        ok: false,
        code: "worktree_path_forbidden",
        message: "Reading worktree directories (int-*) is forbidden",
      };
    }
  }
  const baseName = segments[segments.length - 1] ?? "";
  for (const pattern of SECRET_BASENAME_PATTERNS) {
    if (pattern.test(baseName)) {
      return {
        ok: false,
        code: "secret_file_forbidden",
        message: "Reading secret or credential files is forbidden",
      };
    }
  }
  return { ok: true, segments, normalized: segments.join("/") };
}

export function executeReadProjectFile(input: {
  readonly db: DatabaseSync;
  readonly port: ProjectCatalogPort;
  readonly botId: string;
  readonly projectId: string;
  readonly relativePath: string;
  readonly maxBytes?: number;
}): ProjectDiscoveryToolResult {
  const projectId = input.projectId.trim();
  if (!projectId) {
    return {
      ok: false,
      tool: "read_project_file",
      code: "invalid_project_id",
      message: "projectId must be non-empty",
    };
  }

  if (
    readActiveVitestFaults()?.disableProjectReadPermissionCheck !== true &&
    !hasBotProjectReadPermission(input.db, input.botId, projectId)
  ) {
    return {
      ok: false,
      tool: "read_project_file",
      code: "project_read_not_permitted",
      message: `Bot '${input.botId}' does not have file read permission for project '${projectId}'`,
    };
  }

  const pathCheck = validateRelativeProjectPath(input.relativePath);
  if (!pathCheck.ok) {
    return {
      ok: false,
      tool: "read_project_file",
      code: pathCheck.code,
      message: pathCheck.message,
    };
  }

  const rootInfo = input.port.resolveProjectRoot(projectId);
  if (!rootInfo) {
    return {
      ok: false,
      tool: "read_project_file",
      code: "project_not_registered",
      message: `Project '${projectId}' is not currently registered`,
    };
  }

  let realRoot: string;
  try {
    realRoot = realpathSync(resolve(rootInfo.rootPath));
  } catch (err) {
    const detail = err instanceof Error ? err.message : "unresolvable root";
    return {
      ok: false,
      tool: "read_project_file",
      code: "project_root_unavailable",
      message: `Registered project root is unavailable: ${detail}`,
    };
  }

  let cursor = realRoot;
  for (const segment of pathCheck.segments) {
    cursor = join(cursor, segment);
    let stat: ReturnType<typeof lstatSync>;
    try {
      stat = lstatSync(cursor);
    } catch (err) {
      const code =
        typeof err === "object" && err !== null && "code" in err
          ? String((err as { code?: unknown }).code)
          : "ENOENT";
      return {
        ok: false,
        tool: "read_project_file",
        code: code === "ENOENT" ? "file_not_found" : "file_read_failed",
        message: `Cannot inspect '${pathCheck.normalized}' (${code})`,
      };
    }
    if (stat.isSymbolicLink()) {
      let resolvedLink: string;
      try {
        resolvedLink = realpathSync(cursor);
      } catch {
        return {
          ok: false,
          tool: "read_project_file",
          code: "symlink_escape_forbidden",
          message: "Broken or escaping symlink is forbidden",
        };
      }
      const rel = relative(realRoot, resolvedLink);
      if (rel === "" || rel.startsWith("..") || isAbsolute(rel)) {
        return {
          ok: false,
          tool: "read_project_file",
          code: "symlink_escape_forbidden",
          message: "Symlink pointing outside registered project root is forbidden",
        };
      }
    }
  }

  let realTarget: string;
  try {
    realTarget = realpathSync(cursor);
  } catch (err) {
    const detail = err instanceof Error ? err.message : "unresolvable target";
    return {
      ok: false,
      tool: "read_project_file",
      code: "file_not_found",
      message: `Cannot resolve target file: ${detail}`,
    };
  }
  const relToRoot = relative(realRoot, realTarget);
  if (relToRoot === "" || relToRoot.startsWith("..") || isAbsolute(relToRoot)) {
    return {
      ok: false,
      tool: "read_project_file",
      code: "symlink_escape_forbidden",
      message: "Resolved target escapes registered project root",
    };
  }
  const resolvedCheck = validateRelativeProjectPath(relToRoot.replaceAll("\\", "/"));
  if (!resolvedCheck.ok) {
    return {
      ok: false,
      tool: "read_project_file",
      code: resolvedCheck.code,
      message: resolvedCheck.message,
    };
  }

  let stat: ReturnType<typeof lstatSync>;
  try {
    stat = lstatSync(realTarget);
  } catch {
    return {
      ok: false,
      tool: "read_project_file",
      code: "file_not_found",
      message: `File '${pathCheck.normalized}' does not exist`,
    };
  }
  if (!stat.isFile()) {
    return {
      ok: false,
      tool: "read_project_file",
      code: "not_a_regular_file",
      message: `'${pathCheck.normalized}' is not a regular file`,
    };
  }

  const maxBytes = Math.max(1, input.maxBytes ?? DEFAULT_MAX_READ_BYTES);
  const rawBuf = readFileSync(realTarget);
  const truncated = rawBuf.byteLength > maxBytes;
  const slice = truncated ? rawBuf.subarray(0, maxBytes) : rawBuf;
  return {
    ok: true,
    tool: "read_project_file",
    projectId,
    relativePath: pathCheck.normalized,
    provenance: "project_file",
    tainted: true,
    content: slice.toString("utf8"),
    truncated,
    bytesRead: slice.byteLength,
  };
}
