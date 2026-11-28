import type { DatabaseSync } from "node:sqlite";
import { GetQaRequestInputSchema, type QaRequestSummary } from "@codeden/contracts";
import type { ActionClass } from "@codeden/contracts/bots";
import {
  deskBodyDigest,
  getReviewedRelease,
  type ReviewedRelease,
  sha256Hex,
} from "@codeden/skill-bundle";
import type { QaSummaryReadPort } from "../../qa/service";
import { hasSqliteTable } from "./bot-run-shared";
import type { ProjectCatalogPort } from "./project-discovery";

export interface HostReservedToolSpec {
  readonly class: ActionClass;
  readonly reversible: boolean;
  readonly requiresBinding: string;
  readonly requiresCapability: string;
  readonly parkable: false;
  readonly executor: "host";
}

export const HOST_RESERVED_TOOLS: Readonly<Record<string, HostReservedToolSpec>> = Object.freeze({
  get_qa_request: Object.freeze({
    class: "read_local",
    reversible: true,
    requiresBinding: "desk/qa-summary",
    requiresCapability: "qa.read",
    parkable: false,
    executor: "host",
  }),
});

export function getHostReservedTool(name: string): HostReservedToolSpec | null {
  if (!Object.hasOwn(HOST_RESERVED_TOOLS, name)) return null;
  return HOST_RESERVED_TOOLS[name] ?? null;
}

export function isHostReservedTool(name: string): boolean {
  return getHostReservedTool(name) !== null;
}

export function resolveBotQaReadableProjectIds(
  db: DatabaseSync,
  botId: string,
  projectCatalog: ProjectCatalogPort,
): string[] {
  if (!hasSqliteTable(db, "bot_capabilities")) return [];
  const rows = db
    .prepare(
      `SELECT scope_json
         FROM bot_capabilities
        WHERE bot_id = ? AND capability = 'qa.read'`,
    )
    .all(botId) as Array<{ readonly scope_json: string }>;
  if (rows.length === 0) return [];

  const registeredIds = new Set(
    projectCatalog.listRegisteredProjects().map((project) => project.id),
  );
  if (registeredIds.size === 0) return [];

  const readableIds = new Set<string>();
  for (const row of rows) {
    let parsed: unknown = null;
    try {
      parsed = JSON.parse(row.scope_json);
    } catch (err) {
      console.error("qa-summary-tool: invalid qa.read scope_json", err);
      continue;
    }
    if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
      continue;
    }
    const scope = parsed as Record<string, unknown>;
    if (scope.allRegistered === true) {
      for (const id of registeredIds) readableIds.add(id);
    }
    if (typeof scope.projectId === "string" && registeredIds.has(scope.projectId)) {
      readableIds.add(scope.projectId);
    }
    if (Array.isArray(scope.projectIds)) {
      for (const id of scope.projectIds) {
        if (typeof id === "string" && registeredIds.has(id)) {
          readableIds.add(id);
        }
      }
    }
  }

  return [...readableIds];
}

export interface VerifyDeskReleaseBindingInput {
  readonly skillId: string;
  readonly version: string | null | undefined;
  readonly treeSha256: string;
  readonly skillMdBytes: Buffer | Uint8Array;
  readonly instructionsMd: string;
  readonly allowedTools: readonly string[];
}

export interface SkillReleaseBinding {
  readonly releaseId: string;
  readonly version: string;
  readonly treeSha256: string;
  readonly toolPolicy: readonly string[];
}

export function haveSameToolSet(a: readonly string[], b: readonly string[]): boolean {
  const setA = new Set(a);
  const setB = new Set(b);
  if (setA.size !== setB.size) return false;
  for (const item of setA) {
    if (!setB.has(item)) return false;
  }
  return true;
}

export function verifyDeskReleaseBinding(
  input: VerifyDeskReleaseBindingInput,
  options?: { readonly getRelease?: (id: string, version: string) => ReviewedRelease | null },
): SkillReleaseBinding | null {
  if (!input.version || typeof input.version !== "string") return null;

  const lookup = options?.getRelease ?? getReviewedRelease;
  const release = lookup(input.skillId, input.version);
  if (!release || release.revoked) return null;
  if (release.tier !== "desk") return null;
  if (release.id !== input.skillId || release.version !== input.version) return null;
  if (release.tree.algo !== "desk-tree-v1" || release.tree.sha256 !== input.treeSha256) {
    return null;
  }

  const skillMdEntry = release.files.find((file) => file.relPath === "SKILL.md");
  if (!skillMdEntry) return null;
  const rawBytes = Buffer.isBuffer(input.skillMdBytes)
    ? input.skillMdBytes
    : Buffer.from(input.skillMdBytes);
  if (sha256Hex(rawBytes) !== skillMdEntry.sha256 || rawBytes.byteLength !== skillMdEntry.bytes) {
    return null;
  }

  if (input.instructionsMd.trim().length === 0) return null;
  let actualBody: ReturnType<typeof deskBodyDigest>;
  try {
    actualBody = deskBodyDigest(input.instructionsMd);
  } catch (err) {
    console.error("qa-summary-tool: invalid skill instructions body", err);
    return null;
  }
  if (
    actualBody.algo !== release.body.algo ||
    actualBody.sha256 !== release.body.sha256 ||
    actualBody.bytes !== release.body.bytes
  ) {
    return null;
  }

  if (!haveSameToolSet(input.allowedTools, release.toolPolicy)) {
    return null;
  }

  return {
    releaseId: `desk/${release.id}`,
    version: release.version,
    treeSha256: release.tree.sha256,
    toolPolicy: [...release.toolPolicy],
  };
}

export interface ExecuteGetQaRequestInput {
  readonly db: DatabaseSync;
  readonly qaReadPort: QaSummaryReadPort;
  readonly projectCatalog: ProjectCatalogPort;
  readonly botId: string;
  readonly args: unknown;
}

export type ExecuteGetQaRequestResult =
  | { readonly ok: true; readonly summary: QaRequestSummary }
  | {
      readonly ok: false;
      readonly code: "invalid_args" | "invalid_request_id" | "qa_request_unavailable";
      readonly message: string;
    };

function isInvalidRequestIdError(err: unknown): boolean {
  return (
    typeof err === "object" &&
    err !== null &&
    "code" in err &&
    (err as { code?: unknown }).code === "invalid_request_id"
  );
}

export function executeGetQaRequest(input: ExecuteGetQaRequestInput): ExecuteGetQaRequestResult {
  const parsed = GetQaRequestInputSchema.safeParse(input.args);
  if (!parsed.success) {
    return {
      ok: false,
      code: "invalid_args",
      message: "get_qa_request requires exactly { requestId }",
    };
  }

  const readableProjectIds = resolveBotQaReadableProjectIds(
    input.db,
    input.botId,
    input.projectCatalog,
  );

  let summary: QaRequestSummary | null;
  try {
    summary = input.qaReadPort.getScopedRequestSummary({
      requestId: parsed.data.requestId,
      readableProjectIds,
    });
  } catch (err) {
    if (isInvalidRequestIdError(err)) {
      return {
        ok: false,
        code: "invalid_request_id",
        message: "Invalid requestId",
      };
    }
    throw err;
  }

  if (!summary) {
    return {
      ok: false,
      code: "qa_request_unavailable",
      message: "QA request is unavailable",
    };
  }

  return { ok: true, summary };
}

export type QaSummaryRenderOutcome =
  | { readonly kind: "summary"; readonly summary: QaRequestSummary }
  | { readonly kind: "unavailable"; readonly code?: "qa_request_unavailable" }
  | { readonly kind: "no_tool_call" }
  | { readonly kind: "denied"; readonly code: string };

const SAFE_RENDER_CODE_RE = /^[A-Za-z0-9_.:-]{1,64}$/;
const KO_NOT_AF_RUN_DONE = "이 결과는 `af` `run.done`이 아니에요";
const EN_NOT_AF_RUN_DONE = "This result is not `af` `run.done`";

export function renderQaSummary(outcome: QaSummaryRenderOutcome, language?: string): string {
  const isEn = language === "en";
  const footer = isEn ? EN_NOT_AF_RUN_DONE : KO_NOT_AF_RUN_DONE;

  if (outcome.kind === "unavailable") {
    const headline = isEn
      ? "Undetermined — QA request is unavailable"
      : "미확정 — QA 요청을 조회할 수 없어요";
    return `${headline}\n${footer}`;
  }

  if (outcome.kind === "no_tool_call") {
    const headline = isEn
      ? "Undetermined — QA lookup was not performed"
      : "미확정 — QA 조회가 수행되지 않았어요";
    return `${headline}\n${footer}`;
  }

  if (outcome.kind === "denied") {
    const safeCode = SAFE_RENDER_CODE_RE.test(outcome.code) ? outcome.code : "denied";
    const headline = isEn
      ? `Undetermined — QA lookup could not be performed (${safeCode})`
      : `미확정 — QA 조회를 수행할 수 없어요 (${safeCode})`;
    return `${headline}\n${footer}`;
  }

  const { summary } = outcome;
  if (summary.requestState === "draft") {
    const undetermined = summary.overall.undeterminedPlatforms.join(", ");
    const body = isEn
      ? `Draft before approval. No QA has been executed.\nOverall: undetermined${undetermined ? ` (${undetermined})` : ""}`
      : `승인 전 초안이에요. 실행된 QA가 없어요.\n전체: 미확정${undetermined ? ` (${undetermined})` : ""}`;
    return `${body}\n${footer}`;
  }

  const platformParts = summary.platforms.map((entry) => {
    const verdictLabel =
      entry.integrity === "state_result_conflict"
        ? isEn
          ? "integrity_error"
          : "판정 불가"
        : entry.verdict !== null
          ? entry.verdict
          : isEn
            ? "no verdict"
            : "판정 없음";
    const attemptLabel =
      entry.state === "none" || entry.attempt === null
        ? isEn
          ? "none"
          : "시도 없음"
        : isEn
          ? `${entry.state}, attempt ${entry.attempt}`
          : `${entry.state}, 시도 ${entry.attempt}`;
    return `${entry.platform}: ${verdictLabel} (${attemptLabel})`;
  });

  let overallLabel: string;
  if (summary.overall.verdict === "integrity_error") {
    overallLabel = isEn
      ? "Overall: integrity_error — state and result conflict"
      : "전체: 판정 불가 — 상태와 결과가 맞지 않아요";
  } else if (
    summary.overall.verdict === "PASS" ||
    summary.overall.verdict === "FAIL" ||
    summary.overall.verdict === "BLOCKED"
  ) {
    overallLabel = isEn
      ? `Overall: ${summary.overall.verdict}`
      : `전체: ${summary.overall.verdict}`;
  } else {
    const undetermined = summary.overall.undeterminedPlatforms.join(", ");
    overallLabel = isEn
      ? `Overall: undetermined${undetermined ? ` (${undetermined})` : ""}`
      : `전체: 미확정${undetermined ? ` (${undetermined})` : ""}`;
  }

  const closedPrefix =
    summary.requestState === "closed" ? (isEn ? "[Closed request] " : "[닫힌 요청] ") : "";

  return `${closedPrefix}${platformParts.join(" · ")} · ${overallLabel}\n${footer}`;
}
