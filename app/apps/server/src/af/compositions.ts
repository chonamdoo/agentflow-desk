import { createHash, randomBytes } from "node:crypto";
import { realpathSync } from "node:fs";
import { lstat, mkdir, mkdtemp, readdir, readFile, rename, rm, unlink, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, sep } from "node:path";
import {
  AF_BUILTIN_COMPOSITION_SEEDS,
  AF_COMPOSITION_MAX_BYTES,
  type AfCheckCompositionResponse,
  type AfCompositionDetailResponse,
  type AfCompositionDisposition,
  type AfCompositionExpandedEdge,
  type AfCompositionExpandedNode,
  AfCompositionFinding,
  AfCompositionIdParam,
  type AfCompositionItem,
  type AfCompositionKitStatus,
  type AfCompositionListResponse,
  type AfCompositionNodeSummary,
  AfCustomCompositionId,
  type AfDeleteCompositionResponse,
  type AfSaveCompositionResponse,
  isBuiltinAfCompositionId,
  utf8ByteLength,
} from "@codeden/contracts";
import { z } from "zod";
import { badRequest, notFound, ServiceError } from "../services/errors";
import type { AfBoardKit } from "./projection-types";
import type { AfInvokeFn, AfResult, ProjectedRun } from "./routes-table";

const AF_DECL_CHECK_TIMEOUT_MS = 10_000;
const AF_BOARD_STATUS_TIMEOUT_MS = 10_000;
const CUSTOM_WORKFLOW_CAPABILITY = "afdesk/5";

export class CompositionConflictError extends ServiceError {
  readonly currentSha256: string | null;

  constructor(message: string, currentSha256: string | null) {
    super(409, "composition_conflict", message);
    this.currentSha256 = currentSha256;
  }
}

function sha256Hex(content: string): string {
  return createHash("sha256").update(content, "utf8").digest("hex");
}

function summarizeNodes(nodes: readonly AfCompositionExpandedNode[] | undefined): AfCompositionNodeSummary[] | undefined {
  if (!nodes || nodes.length === 0) return undefined;
  return nodes.map((node) => ({
    name: node.name,
    kind: node.kind,
    collector: node.collector,
  }));
}

const BUILTIN_COMPOSITION_ITEMS: readonly AfCompositionItem[] = AF_BUILTIN_COMPOSITION_SEEDS.map((seed) => ({
  id: seed.id,
  selector: seed.id,
  source: "builtin",
  readOnly: true,
  cloneable: seed.cloneable,
  label: seed.label,
  summary: seed.summary,
  disposition: seed.disposition,
  relPath: null,
  yaml: seed.yaml,
  sha256: sha256Hex(seed.yaml),
  valid: true,
  errors: [],
  nodes: [...seed.nodes],
  edges: [...seed.edges],
  nodesSummary: summarizeNodes(seed.nodes),
}));

const BUILTIN_ITEM_BY_ID: ReadonlyMap<string, AfCompositionItem> = new Map(
  BUILTIN_COMPOSITION_ITEMS.map((item) => [item.id, item]),
);

function isErrno(error: unknown, code: string): boolean {
  return (
    typeof error === "object" &&
    error !== null &&
    "code" in error &&
    (error as { code?: unknown }).code === code
  );
}

function parseJsonObject(text: string): Record<string, unknown> | null {
  const trimmed = text.trim();
  if (!trimmed.startsWith("{")) return null;
  try {
    const parsed: unknown = JSON.parse(trimmed);
    return parsed && typeof parsed === "object" && !Array.isArray(parsed)
      ? (parsed as Record<string, unknown>)
      : null;
  } catch {
    return null;
  }
}

function sanitizeDeclMessage(raw: string, redactPath: string): string {
  const replaced = redactPath.length > 0 ? raw.replaceAll(redactPath, "composition.yaml") : raw;
  const lines = replaced
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line.length > 0 && !line.startsWith("af: warning:"));
  const first = lines[0] ?? replaced.trim();
  return first.length > 0 ? first : "Invalid v2 YAML composition";
}

function parseExpandedNodes(raw: unknown): AfCompositionExpandedNode[] | undefined {
  if (!Array.isArray(raw)) return undefined;
  const nodes: AfCompositionExpandedNode[] = [];
  for (const item of raw) {
    if (!item || typeof item !== "object" || Array.isArray(item)) continue;
    const rec = item as Record<string, unknown>;
    if (typeof rec.name !== "string" || rec.name.length === 0) continue;
    if (typeof rec.kind !== "string" || rec.kind.length === 0) continue;
    const rawRounds = rec.rounds_max;
    const roundsMax =
      typeof rawRounds === "number" && Number.isInteger(rawRounds) && rawRounds > 0
        ? rawRounds
        : typeof rawRounds === "string" && rawRounds.length > 0
          ? rawRounds
          : null;
    const params =
      rec.params && typeof rec.params === "object" && !Array.isArray(rec.params)
        ? (rec.params as Record<string, unknown>)
        : {};
    nodes.push({
      name: rec.name,
      kind: rec.kind,
      phase: typeof rec.phase === "string" ? rec.phase : null,
      scope: typeof rec.scope === "string" ? rec.scope : null,
      collector: rec.collector === true,
      roundsMax,
      params,
    });
  }
  return nodes;
}

function parseExpandedEdges(raw: unknown): AfCompositionExpandedEdge[] | undefined {
  if (!Array.isArray(raw)) return undefined;
  const edges: AfCompositionExpandedEdge[] = [];
  for (const item of raw) {
    if (!item || typeof item !== "object" || Array.isArray(item)) continue;
    const rec = item as Record<string, unknown>;
    if (
      typeof rec.from !== "string" ||
      rec.from.length === 0 ||
      typeof rec.key !== "string" ||
      rec.key.length === 0 ||
      typeof rec.to !== "string" ||
      rec.to.length === 0
    ) {
      continue;
    }
    const edgeClass =
      typeof rec.class === "string" && rec.class.length > 0
        ? rec.class
        : typeof rec.edgeClass === "string" && rec.edgeClass.length > 0
          ? rec.edgeClass
          : "forward";
    edges.push({
      from: rec.from,
      key: rec.key,
      to: rec.to,
      edgeClass,
      collector: typeof rec.collector === "string" ? rec.collector : null,
      generated: rec.generated === true,
    });
  }
  return edges;
}

function inferDisposition(
  nodes: readonly AfCompositionExpandedNode[] | undefined,
): AfCompositionDisposition | undefined {
  if (!nodes) return undefined;
  const doneNode = nodes.find((node) => node.kind === "done");
  const raw = doneNode?.params?.disposition;
  return raw === "pr" || raw === "report" ? raw : undefined;
}

function parseDeclCheckResult(
  result: AfResult,
  fallbackDigest: string,
  redactPath: string,
): AfCheckCompositionResponse {
  if (result.timedOut) {
    throw new ServiceError(504, "af_check_timeout", "Composition validation timed out");
  }
  const payload = parseJsonObject(result.stdout);
  if (payload) {
    const findingsResult = z.array(AfCompositionFinding).safeParse(payload.errors ?? []);
    const errors = findingsResult.success
      ? findingsResult.data.map((finding) => ({
          ...finding,
          message: sanitizeDeclMessage(finding.message, redactPath),
        }))
      : [];
    const expanded =
      payload.expanded && typeof payload.expanded === "object" && !Array.isArray(payload.expanded)
        ? (payload.expanded as Record<string, unknown>)
        : null;
    const nodes = parseExpandedNodes(expanded?.nodes);
    const edges = parseExpandedEdges(expanded?.edges);
    const disposition = inferDisposition(nodes);
    const ok = payload.ok === true && result.code === 0 && errors.length === 0;
    const digest =
      typeof payload.digest === "string" && /^[0-9a-f]{64}$/.test(payload.digest)
        ? payload.digest
        : fallbackDigest;
    return {
      ok,
      digest,
      ...(typeof payload.digest_expanded === "string" && payload.digest_expanded.length > 0
        ? { digestExpanded: payload.digest_expanded }
        : {}),
      ...(typeof payload.fuel_bound === "number" &&
      Number.isInteger(payload.fuel_bound) &&
      payload.fuel_bound >= 0
        ? { fuelBound: payload.fuel_bound }
        : {}),
      ...(typeof expanded?.entry === "string" && expanded.entry.length > 0
        ? { entry: expanded.entry }
        : {}),
      ...(typeof expanded?.id === "string" && expanded.id.length > 0 ? { graphId: expanded.id } : {}),
      ...(typeof expanded?.version === "number" &&
      Number.isInteger(expanded.version) &&
      expanded.version > 0
        ? { version: expanded.version }
        : {}),
      ...(disposition ? { disposition } : {}),
      errors,
      ...(nodes ? { nodes } : {}),
      ...(edges ? { edges } : {}),
    };
  }
  if (result.code === 2) {
    return {
      ok: false,
      digest: fallbackDigest,
      errors: [
        {
          code: "V01",
          message: sanitizeDeclMessage(result.stderr || result.stdout, redactPath),
        },
      ],
    };
  }
  throw new ServiceError(
    502,
    "af_check_failed",
    sanitizeDeclMessage(
      result.stderr || result.stdout || `af decl check failed with exit code ${result.code}`,
      redactPath,
    ),
  );
}

async function runDeclCheckOnRegularFile(
  invoke: AfInvokeFn,
  projectRoot: string,
  filePath: string,
  fallbackDigest: string,
  redactPath: string,
): Promise<AfCheckCompositionResponse> {
  const result = await invoke({
    argv: ["decl", "check", "composition", filePath],
    cwd: projectRoot,
    kind: "read",
    timeoutMs: AF_DECL_CHECK_TIMEOUT_MS,
    human: false,
  });
  return parseDeclCheckResult(result, fallbackDigest, redactPath);
}

function assertCustomIdWritable(id: string): void {
  if (isBuiltinAfCompositionId(id)) {
    throw new ServiceError(
      403,
      "builtin_composition_readonly",
      `Built-in composition "${id}" is read-only`,
    );
  }
  if (!AfCustomCompositionId.safeParse(id).success) {
    throw badRequest(`Invalid custom composition ID: ${id}`, "invalid_composition_id");
  }
}

function assertYamlValidPayload(yaml: string): void {
  if (utf8ByteLength(yaml) > AF_COMPOSITION_MAX_BYTES) {
    throw new ServiceError(
      413,
      "composition_too_large",
      `Composition YAML exceeds maximum size of ${AF_COMPOSITION_MAX_BYTES} bytes`,
    );
  }
  if (yaml.trim().length === 0 || yaml.includes("\0")) {
    throw badRequest("Composition YAML content is required", "invalid_composition_yaml");
  }
}

function resolveRealProjectRoot(projectRoot: string): string {
  try {
    return realpathSync(projectRoot);
  } catch {
    throw notFound(`Project directory does not exist: ${projectRoot}`, "project_not_found");
  }
}

async function assertDirNotSymlink(dirPath: string): Promise<"exists" | "missing"> {
  try {
    const stat = await lstat(dirPath);
    if (stat.isSymbolicLink() || !stat.isDirectory()) {
      throw badRequest(
        "Symbolic link or non-directory component under .agent-flow/compositions is not allowed",
        "symlink_rejected",
      );
    }
    return "exists";
  } catch (error) {
    if (isErrno(error, "ENOENT")) return "missing";
    throw error;
  }
}

function assertContainedDir(realProjectRoot: string, dirPath: string): void {
  const resolved = realpathSync(dirPath);
  const expected = join(realProjectRoot, ".agent-flow", "compositions");
  if (resolved !== expected || !resolved.startsWith(`${realProjectRoot}${sep}`)) {
    throw badRequest(
      "Composition path resolves outside the project repository",
      "symlink_rejected",
    );
  }
}

function isLiveRunRecord(run: ProjectedRun): boolean {
  if (typeof run.desired === "string") {
    return run.desired !== "done" && run.desired !== "aborted";
  }
  if (typeof run.card_state === "string") {
    return (
      run.card_state !== "DONE" &&
      run.card_state !== "MERGED" &&
      run.card_state !== "CANCELLED"
    );
  }
  return false;
}

function toKitStatus(kit: AfBoardKit | null | undefined): AfCompositionKitStatus {
  const capabilities = Array.isArray(kit?.capabilities)
    ? kit.capabilities.filter((cap): cap is string => typeof cap === "string")
    : [];
  return {
    version: typeof kit?.version === "string" ? kit.version : null,
    capabilities,
    supportsCustomWorkflows: capabilities.includes(CUSTOM_WORKFLOW_CAPABILITY),
    differsFromMachine:
      typeof kit?.differs_from_machine === "boolean" ? kit.differs_from_machine : null,
  };
}

export interface ProjectCompositionContext {
  readonly projectId: string;
  readonly projectRoot: string;
  readonly projectedKit?: AfBoardKit | null;
  readonly projectedRuns?: readonly ProjectedRun[] | null;
  readonly invoke: AfInvokeFn;
}

async function resolveProjectKitAndRuns(ctx: ProjectCompositionContext): Promise<{
  readonly kit: AfCompositionKitStatus;
  readonly hasLiveRuns: boolean;
  readonly activeRunCount: number;
}> {
  let kitSource: AfBoardKit | null | undefined = ctx.projectedKit;
  let runsSource: readonly ProjectedRun[] | null | undefined = ctx.projectedRuns;

  if (kitSource === undefined || kitSource === null || runsSource === undefined || runsSource === null) {
    try {
      const boardRes = await ctx.invoke({
        argv: ["status", "--board"],
        cwd: ctx.projectRoot,
        kind: "read",
        timeoutMs: AF_BOARD_STATUS_TIMEOUT_MS,
        human: false,
      });
      if (!boardRes.timedOut && boardRes.code === 0) {
        const parsed = parseJsonObject(boardRes.stdout);
        if (parsed) {
          if (kitSource === undefined || kitSource === null) {
            const rawKit = parsed.kit;
            if (rawKit && typeof rawKit === "object" && !Array.isArray(rawKit)) {
              const kitRec = rawKit as Record<string, unknown>;
              kitSource = {
                version: typeof kitRec.version === "string" ? kitRec.version : null,
                digest: typeof kitRec.digest === "string" ? kitRec.digest : null,
                capabilities: Array.isArray(kitRec.capabilities)
                  ? kitRec.capabilities.filter((c): c is string => typeof c === "string")
                  : [],
                differs_from_machine:
                  typeof kitRec.differs_from_machine === "boolean"
                    ? kitRec.differs_from_machine
                    : null,
              };
            }
          }
          if (runsSource === undefined || runsSource === null) {
            if (Array.isArray(parsed.runs)) {
              runsSource = parsed.runs as ProjectedRun[];
            }
          }
        }
      }
    } catch {
      kitSource = kitSource ?? null;
      runsSource = runsSource ?? [];
    }
  }

  const activeRunCount = (runsSource ?? []).filter(isLiveRunRecord).length;
  return {
    kit: toKitStatus(kitSource),
    hasLiveRuns: activeRunCount > 0,
    activeRunCount,
  };
}

function buildCustomSummary(
  nodes: readonly AfCompositionExpandedNode[] | undefined,
  disposition: AfCompositionDisposition | undefined,
): string {
  if (!nodes || nodes.length === 0) {
    return "이 저장소에 저장된 사용자 정의 작업 흐름";
  }
  const suffix = disposition === "report" ? "보고서 완료" : "PR 완료";
  return `${nodes.length}단계 사용자 정의 작업 흐름 (${suffix})`;
}

async function readAndCheckCustomFile(
  invoke: AfInvokeFn,
  realProjectRoot: string,
  id: string,
  hasLiveRuns: boolean,
): Promise<AfCompositionItem> {
  const relPath = `.agent-flow/compositions/${id}.yaml`;
  const absPath = join(realProjectRoot, ".agent-flow", "compositions", `${id}.yaml`);
  const stat = await lstat(absPath);
  if (stat.isSymbolicLink() || !stat.isFile()) {
    return {
      id,
      selector: relPath,
      source: "custom",
      readOnly: false,
      cloneable: false,
      label: id,
      summary: "유효하지 않은 작업 흐름 파일",
      relPath,
      yaml: null,
      sha256: null,
      valid: false,
      errors: [
        {
          code: "V01",
          message: "Symbolic links and non-regular files are not supported",
        },
      ],
      hasActiveRun: hasLiveRuns,
    };
  }
  if (stat.size > AF_COMPOSITION_MAX_BYTES) {
    return {
      id,
      selector: relPath,
      source: "custom",
      readOnly: false,
      cloneable: false,
      label: id,
      summary: "크기 제한을 초과한 작업 흐름 파일",
      relPath,
      yaml: null,
      sha256: null,
      valid: false,
      errors: [
        {
          code: "V01",
          message: `Composition file exceeds maximum size of ${AF_COMPOSITION_MAX_BYTES} bytes`,
        },
      ],
      hasActiveRun: hasLiveRuns,
    };
  }
  const yaml = await readFile(absPath, "utf8");
  const digest = sha256Hex(yaml);
  const check = await runDeclCheckOnRegularFile(invoke, realProjectRoot, absPath, digest, absPath);
  return {
    id,
    selector: relPath,
    source: "custom",
    readOnly: false,
    cloneable: check.ok,
    label: id,
    summary: buildCustomSummary(check.nodes, check.disposition),
    ...(check.disposition ? { disposition: check.disposition } : {}),
    relPath,
    yaml,
    sha256: digest,
    valid: check.ok,
    ...(check.digestExpanded ? { digestExpanded: check.digestExpanded } : {}),
    ...(check.fuelBound !== undefined ? { fuelBound: check.fuelBound } : {}),
    errors: check.errors,
    ...(check.nodes ? { nodes: check.nodes } : {}),
    ...(check.edges ? { edges: check.edges } : {}),
    ...(check.nodes ? { nodesSummary: summarizeNodes(check.nodes) } : {}),
    hasActiveRun: hasLiveRuns,
  };
}

/** Lists the 7 built-in workflows and all valid/invalid custom `.agent-flow/compositions/*.yaml` files for a project. */
export async function listProjectCompositions(
  ctx: ProjectCompositionContext,
): Promise<AfCompositionListResponse> {
  const realProjectRoot = resolveRealProjectRoot(ctx.projectRoot);
  const status = await resolveProjectKitAndRuns(ctx);
  const builtins = BUILTIN_COMPOSITION_ITEMS.map((item) => ({
    ...item,
    hasActiveRun: status.hasLiveRuns,
  }));

  const afDir = join(realProjectRoot, ".agent-flow");
  const listCompositionsDir = join(realProjectRoot, ".agent-flow", "compositions");
  const customs: AfCompositionItem[] = [];

  try {
    const afDirStat = await lstat(afDir);
    if (!afDirStat.isSymbolicLink() && afDirStat.isDirectory()) {
      const compDirStat = await lstat(listCompositionsDir);
      if (!compDirStat.isSymbolicLink() && compDirStat.isDirectory()) {
        const entries = await readdir(listCompositionsDir);
        const ids = entries
          .filter((name) => !name.startsWith(".") && name.endsWith(".yaml"))
          .map((name) => name.slice(0, -".yaml".length))
          .filter((id) => AfCustomCompositionId.safeParse(id).success)
          .sort((a, b) => a.localeCompare(b));
        for (const id of ids) {
          customs.push(await readAndCheckCustomFile(ctx.invoke, realProjectRoot, id, status.hasLiveRuns));
        }
      }
    }
  } catch (error) {
    if (!isErrno(error, "ENOENT")) throw error;
  }

  return {
    project: ctx.projectId,
    kit: status.kit,
    hasLiveRuns: status.hasLiveRuns,
    activeRunCount: status.activeRunCount,
    builtins,
    customs,
  };
}

/** Reads a single built-in or repository custom composition by slug ID. */
export async function getProjectComposition(
  ctx: ProjectCompositionContext,
  id: string,
): Promise<AfCompositionDetailResponse> {
  if (!AfCompositionIdParam.safeParse(id).success) {
    throw badRequest(`Invalid composition ID: ${id}`, "invalid_composition_id");
  }
  const realProjectRoot = resolveRealProjectRoot(ctx.projectRoot);
  const status = await resolveProjectKitAndRuns(ctx);
  const builtin = BUILTIN_ITEM_BY_ID.get(id);
  if (builtin) {
    return {
      project: ctx.projectId,
      kit: status.kit,
      hasLiveRuns: status.hasLiveRuns,
      activeRunCount: status.activeRunCount,
      item: { ...builtin, hasActiveRun: status.hasLiveRuns },
    };
  }
  const afDirState = await assertDirNotSymlink(join(realProjectRoot, ".agent-flow"));
  const compDirState =
    afDirState === "exists"
      ? await assertDirNotSymlink(join(realProjectRoot, ".agent-flow", "compositions"))
      : "missing";
  if (compDirState === "missing") {
    throw notFound(`Composition not found: ${id}`, "composition_not_found");
  }
  try {
    const item = await readAndCheckCustomFile(ctx.invoke, realProjectRoot, id, status.hasLiveRuns);
    return {
      project: ctx.projectId,
      kit: status.kit,
      hasLiveRuns: status.hasLiveRuns,
      activeRunCount: status.activeRunCount,
      item,
    };
  } catch (error) {
    if (isErrno(error, "ENOENT")) {
      throw notFound(`Composition not found: ${id}`, "composition_not_found");
    }
    throw error;
  }
}

/** Validates unsaved YAML bytes via a cleaned-up temporary regular file passed to `af decl check composition`. */
export async function checkCompositionDraft(args: {
  readonly projectRoot: string;
  readonly yaml: string;
  readonly invoke: AfInvokeFn;
}): Promise<AfCheckCompositionResponse> {
  assertYamlValidPayload(args.yaml);
  const realProjectRoot = resolveRealProjectRoot(args.projectRoot);
  const digest = sha256Hex(args.yaml);
  const realTmpBase = realpathSync(tmpdir());
  const draftTempDir = await mkdtemp(join(realTmpBase, "af-comp-check-"));
  const draftTempFile = join(draftTempDir, "draft.yaml");
  try {
    await writeFile(draftTempFile, args.yaml, { encoding: "utf8", mode: 0o600, flag: "wx" });
    return await runDeclCheckOnRegularFile(
      args.invoke,
      realProjectRoot,
      draftTempFile,
      digest,
      draftTempFile,
    );
  } finally {
    await rm(draftTempDir, { recursive: true, force: true });
  }
}

/** Atomically saves a custom v2 YAML composition under `<projectRoot>/.agent-flow/compositions/<id>.yaml` and validates it via `af`. */
export async function saveCustomComposition(args: {
  readonly projectRoot: string;
  readonly id: string;
  readonly yaml: string;
  readonly expectedSha256?: string | null;
  readonly invoke: AfInvokeFn;
}): Promise<AfSaveCompositionResponse> {
  assertCustomIdWritable(args.id);
  assertYamlValidPayload(args.yaml);
  const realProjectRoot = resolveRealProjectRoot(args.projectRoot);
  await assertDirNotSymlink(join(realProjectRoot, ".agent-flow"));
  const saveCompositionsDir = join(realProjectRoot, ".agent-flow", "compositions");
  const compDirState = await assertDirNotSymlink(saveCompositionsDir);

  const saveTargetPath = join(saveCompositionsDir, `${args.id}.yaml`);
  let currentSha256: string | null = null;
  if (compDirState === "exists") {
    assertContainedDir(realProjectRoot, saveCompositionsDir);
    try {
      const existingStat = await lstat(saveTargetPath);
      if (existingStat.isSymbolicLink() || !existingStat.isFile()) {
        throw badRequest(
          "Target composition path is a symbolic link or non-regular file",
          "symlink_rejected",
        );
      }
      const existingContent = await readFile(saveTargetPath, "utf8");
      currentSha256 = sha256Hex(existingContent);
    } catch (error) {
      if (!isErrno(error, "ENOENT")) throw error;
    }
  }

  if (args.expectedSha256 !== undefined) {
    if (args.expectedSha256 === null && currentSha256 !== null) {
      throw new CompositionConflictError(
        `Composition "${args.id}" already exists on disk`,
        currentSha256,
      );
    }
    if (typeof args.expectedSha256 === "string" && currentSha256 !== args.expectedSha256) {
      throw new CompositionConflictError(
        `Composition "${args.id}" was modified externally on disk`,
        currentSha256,
      );
    }
  }

  await mkdir(saveCompositionsDir, { recursive: true });
  assertContainedDir(realProjectRoot, saveCompositionsDir);

  const saveTmpPath = join(
    saveCompositionsDir,
    `.${args.id}.${randomBytes(8).toString("hex")}.tmp`,
  );
  try {
    await writeFile(saveTmpPath, args.yaml, { encoding: "utf8", mode: 0o644, flag: "wx" });
    try {
      const preRenameStat = await lstat(saveTargetPath);
      if (preRenameStat.isSymbolicLink() || !preRenameStat.isFile()) {
        throw badRequest(
          "Target composition path is a symbolic link or non-regular file",
          "symlink_rejected",
        );
      }
    } catch (error) {
      if (!isErrno(error, "ENOENT")) throw error;
    }
    await rename(saveTmpPath, saveTargetPath);
  } catch (error) {
    await unlink(saveTmpPath).catch(() => undefined);
    throw error;
  }

  const newSha256 = sha256Hex(args.yaml);
  const check = await runDeclCheckOnRegularFile(
    args.invoke,
    realProjectRoot,
    saveTargetPath,
    newSha256,
    saveTargetPath,
  );
  const relPath = `.agent-flow/compositions/${args.id}.yaml`;
  return {
    id: args.id,
    selector: relPath,
    relPath,
    sha256: newSha256,
    check,
  };
}

/** Deletes a custom v2 YAML composition under `<projectRoot>/.agent-flow/compositions/<id>.yaml`. */
export async function deleteCustomComposition(args: {
  readonly projectRoot: string;
  readonly id: string;
}): Promise<AfDeleteCompositionResponse> {
  assertCustomIdWritable(args.id);
  const realProjectRoot = resolveRealProjectRoot(args.projectRoot);
  const afDirState = await assertDirNotSymlink(join(realProjectRoot, ".agent-flow"));
  const deleteCompositionsDir = join(realProjectRoot, ".agent-flow", "compositions");
  const compDirState =
    afDirState === "exists" ? await assertDirNotSymlink(deleteCompositionsDir) : "missing";
  if (compDirState === "missing") {
    throw notFound(`Composition not found: ${args.id}`, "composition_not_found");
  }
  assertContainedDir(realProjectRoot, deleteCompositionsDir);
  const deleteTargetPath = join(deleteCompositionsDir, `${args.id}.yaml`);
  try {
    const stat = await lstat(deleteTargetPath);
    if (stat.isSymbolicLink() || !stat.isFile()) {
      throw badRequest(
        "Target composition path is a symbolic link or non-regular file",
        "symlink_rejected",
      );
    }
  } catch (error) {
    if (isErrno(error, "ENOENT")) {
      throw notFound(`Composition not found: ${args.id}`, "composition_not_found");
    }
    throw error;
  }
  await unlink(deleteTargetPath);
  return {
    deleted: true,
    id: args.id,
    relPath: `.agent-flow/compositions/${args.id}.yaml`,
  };
}
