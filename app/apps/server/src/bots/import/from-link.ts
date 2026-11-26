import { createHash } from "node:crypto";
import type { IncomingMessage } from "node:http";
import { request as httpsRequest } from "node:https";
import { isIP } from "node:net";
import type { DatabaseSync } from "node:sqlite";
import {
  type FromALinkErrorCode,
  type FromALinkPreviewResult,
  FromALinkPreviewResultSchema,
} from "@codeden/contracts";
import {
  type ImportBundleFile,
  type ImportFormat,
  type InstallIntentPreview,
  isPublicHttpsUrl,
  P45_SCENARIO_LIMITS,
  ScenarioPackV1Schema,
} from "@codeden/contracts/bots";
import {
  assertDestinationAllowed,
  createSafeEgressGuard,
  type SafeEgressGuard,
  SsrfBlockedError,
  type SsrfPolicyOptions,
  type ValidatedDestination,
} from "../../security/ssrf-policy";
import { IMPORT_KEY_MAPS, type ScenarioImporter } from "../scenarios/scenario-importer";
import { buildSkillManifestFromBuffers } from "../scenarios/skill-tree-verify";

const MAX_LINK_BYTES = P45_SCENARIO_LIMITS.maxImportManifestBytes;
const LINK_FETCH_TIMEOUT_MS = 10_000;
const GIT_COMMIT_RE = /^[0-9a-f]{40}$/;
const SHA256_RE = /^[0-9a-f]{64}$/;

const ERROR_MESSAGES_KO: Readonly<Record<FromALinkErrorCode, string>> = {
  scheme_not_allowed: "https:// 주소만 불러올 수 있습니다.",
  non_public_host: "로컬 또는 사설 네트워크 주소는 보안상 불러올 수 없습니다.",
  redirect_blocked: "리다이렉트가 포함된 링크는 보안상 차단되었습니다.",
  manifest_too_large: "링크 파일 크기가 허용 한도(512 KiB)를 초과했습니다.",
  sha256_mismatch: "무결성 해시(SHA-256)가 일치하지 않습니다.",
  unverified_digest: "커밋 SHA로 고정되지 않았거나 무결성 정보가 누락된 링크입니다.",
  invalid_pack: "올바른 봇 템플릿 형식이 아니거나 보안 검사에서 차단되었습니다.",
};

export interface LinkFetchResponse {
  readonly status: number;
  readonly ok: boolean;
  readonly redirected?: boolean;
  readonly headers?: { get(name: string): string | null };
  readonly body?: ReadableStream<Uint8Array> | null;
  arrayBuffer(): Promise<ArrayBuffer>;
}

export type LinkFetchFn = (
  url: string,
  init: {
    readonly method: "GET";
    readonly redirect: "manual";
    readonly signal: AbortSignal;
    readonly headers: Readonly<Record<string, string>>;
  },
) => Promise<LinkFetchResponse>;

export interface PreviewFromLinkInput {
  readonly url: string;
  readonly expectedSha256?: string;
  readonly selectedAgentSlug?: string;
  readonly ownerId: string;
  readonly policyEpoch?: number;
  readonly importer: ScenarioImporter;
  readonly db?: DatabaseSync;
  readonly fetchFn?: LinkFetchFn;
  readonly ssrfOptions?: SsrfPolicyOptions;
  readonly timeoutMs?: number;
  readonly assertGuard?: boolean;
}

export type PreviewFromLinkOutcome =
  | {
      readonly ok: true;
      readonly result: Extract<FromALinkPreviewResult, { ok: true }>;
      readonly installPreview: InstallIntentPreview;
      readonly files: ImportBundleFile[];
    }
  | {
      readonly ok: false;
      readonly result: Extract<FromALinkPreviewResult, { ok: false }>;
      readonly installPreview?: InstallIntentPreview;
    };

function failLink(
  code: FromALinkErrorCode,
  options?: {
    readonly blockers?: readonly string[];
    readonly installPreview?: InstallIntentPreview;
  },
): PreviewFromLinkOutcome {
  return {
    ok: false,
    result: FromALinkPreviewResultSchema.parse({
      ok: false,
      code,
      messageKo: ERROR_MESSAGES_KO[code],
      ...(options?.blockers && options.blockers.length > 0
        ? { blockers: [...options.blockers] }
        : {}),
    }) as Extract<FromALinkPreviewResult, { ok: false }>,
    ...(options?.installPreview ? { installPreview: options.installPreview } : {}),
  };
}

function normalizeGitHubCommitUrl(rawUrl: string):
  | {
      readonly ok: true;
      readonly fetchUrl: string;
      readonly gitCommit?: string;
      readonly pathHint: string;
    }
  | {
      readonly ok: false;
      readonly code: FromALinkErrorCode;
      readonly blockers: readonly string[];
    } {
  let parsed: URL;
  try {
    parsed = new URL(rawUrl.trim());
  } catch {
    return { ok: false, code: "non_public_host", blockers: [] };
  }
  const host = parsed.hostname.toLowerCase();
  if (host === "github.com") {
    const parts = parsed.pathname.split("/").filter(Boolean);
    if (parts.length >= 5 && parts[2] === "blob") {
      const [owner, repo, , ref, ...restPath] = parts;
      if (!ref || !GIT_COMMIT_RE.test(ref)) {
        return {
          ok: false,
          code: "unverified_digest",
          blockers: ["unpinned_branch_url_blocked: url"],
        };
      }
      const commitSha = ref.toLowerCase();
      const rel = restPath.join("/");
      return {
        ok: true,
        fetchUrl: `https://raw.githubusercontent.com/${owner}/${repo}/${commitSha}/${rel}`,
        gitCommit: commitSha,
        pathHint: rel,
      };
    }
  }
  if (host === "raw.githubusercontent.com") {
    const parts = parsed.pathname.split("/").filter(Boolean);
    if (parts.length >= 4) {
      const ref = parts[2] ?? "";
      if (!GIT_COMMIT_RE.test(ref)) {
        return {
          ok: false,
          code: "unverified_digest",
          blockers: ["unpinned_branch_url_blocked: url"],
        };
      }
      return {
        ok: true,
        fetchUrl: parsed.toString(),
        gitCommit: ref.toLowerCase(),
        pathHint: parts.slice(3).join("/"),
      };
    }
  }
  return {
    ok: true,
    fetchUrl: parsed.toString(),
    pathHint: parsed.pathname,
  };
}

function classifyUrlPreFlight(rawUrl: string): FromALinkErrorCode | null {
  const trimmed = rawUrl.trim();
  if (!trimmed || /[\0\r\n]/.test(trimmed)) {
    return "scheme_not_allowed";
  }
  const schemeMatch = /^([a-zA-Z][a-zA-Z0-9+.-]*):/.exec(trimmed);
  if (schemeMatch?.[1]?.toLowerCase() !== "https") {
    return "scheme_not_allowed";
  }
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    return "non_public_host";
  }
  if (parsed.protocol !== "https:") {
    return "scheme_not_allowed";
  }
  if (parsed.username !== "" || parsed.password !== "") {
    return "non_public_host";
  }
  const port = parsed.port ? Number(parsed.port) : 443;
  if (port !== 443) {
    return "non_public_host";
  }
  if (!isPublicHttpsUrl(trimmed)) {
    return "non_public_host";
  }
  return null;
}

function raceWithAbort<T>(promise: Promise<T>, signal?: AbortSignal): Promise<T> {
  if (!signal) return promise;
  if (signal.aborted) {
    return Promise.reject(new Error("Aborted"));
  }
  return new Promise<T>((resolvePromise, rejectPromise) => {
    const onAbort = () => {
      rejectPromise(new Error("Aborted"));
    };
    signal.addEventListener("abort", onAbort, { once: true });
    promise.then(
      (value) => {
        signal.removeEventListener("abort", onAbort);
        resolvePromise(value);
      },
      (err) => {
        signal.removeEventListener("abort", onAbort);
        rejectPromise(err);
      },
    );
  });
}

async function readBoundedBytes(
  res: LinkFetchResponse,
  maxBytes: number,
  signal?: AbortSignal,
): Promise<
  | { readonly ok: true; readonly bytes: Buffer }
  | { readonly ok: false; readonly code: FromALinkErrorCode }
> {
  if (signal?.aborted) {
    return { ok: false, code: "invalid_pack" };
  }
  const contentLengthHeader = res.headers?.get("content-length");
  if (contentLengthHeader) {
    const declared = Number.parseInt(contentLengthHeader, 10);
    if (Number.isFinite(declared) && declared > maxBytes) {
      await res.body?.cancel().catch(() => undefined);
      return { ok: false, code: "manifest_too_large" };
    }
  }
  if (res.body && typeof res.body.getReader === "function") {
    const reader = res.body.getReader();
    const chunks: Uint8Array[] = [];
    let total = 0;
    const onAbort = () => {
      void reader.cancel().catch(() => undefined);
    };
    signal?.addEventListener("abort", onAbort, { once: true });
    try {
      while (true) {
        if (signal?.aborted) {
          await reader.cancel().catch(() => undefined);
          return { ok: false, code: "invalid_pack" };
        }
        const next = await raceWithAbort(reader.read(), signal);
        if (next.done) break;
        const value = next.value;
        if (!value) continue;
        total += value.byteLength;
        if (total > maxBytes) {
          await reader.cancel().catch(() => undefined);
          return { ok: false, code: "manifest_too_large" };
        }
        chunks.push(value);
      }
    } catch {
      await reader.cancel().catch(() => undefined);
      return { ok: false, code: "invalid_pack" };
    } finally {
      signal?.removeEventListener("abort", onAbort);
    }
    return { ok: true, bytes: Buffer.concat(chunks, total) };
  }
  let ab: ArrayBuffer;
  try {
    ab = await raceWithAbort(res.arrayBuffer(), signal);
  } catch {
    return { ok: false, code: "invalid_pack" };
  }
  if (signal?.aborted) {
    return { ok: false, code: "invalid_pack" };
  }
  if (ab.byteLength > maxBytes) {
    return { ok: false, code: "manifest_too_large" };
  }
  return { ok: true, bytes: Buffer.from(ab) };
}

function fetchPinnedHttpsBytes(
  validatedDest: ValidatedDestination,
  guard: SafeEgressGuard,
  maxBytes: number,
  signal: AbortSignal,
): Promise<
  | { readonly ok: true; readonly bytes: Buffer }
  | { readonly ok: false; readonly code: FromALinkErrorCode }
> {
  return new Promise((resolvePromise) => {
    let settled = false;
    let activeRes: IncomingMessage | null = null;
    const finish = (
      result:
        | { readonly ok: true; readonly bytes: Buffer }
        | { readonly ok: false; readonly code: FromALinkErrorCode },
    ) => {
      if (settled) return;
      settled = true;
      signal.removeEventListener("abort", onAbort);
      resolvePromise(result);
    };
    const destroyStreams = (abortErr?: Error) => {
      if (activeRes && !activeRes.destroyed) {
        activeRes.destroy();
      }
      if (!req.destroyed) {
        req.destroy(abortErr);
      }
    };
    const onAbort = () => {
      destroyStreams(new Error("Link fetch deadline exceeded"));
      finish({ ok: false, code: "invalid_pack" });
    };
    if (signal.aborted) {
      resolvePromise({ ok: false, code: "invalid_pack" });
      return;
    }

    const req = httpsRequest(
      validatedDest.url,
      {
        method: "GET",
        agent: false,
        lookup: guard.lookup,
        servername: isIP(validatedDest.hostname) ? undefined : validatedDest.hostname,
        headers: {
          accept: "application/json",
        },
        signal,
      },
      (res) => {
        activeRes = res;
        if (settled || signal.aborted) {
          destroyStreams();
          finish({ ok: false, code: "invalid_pack" });
          return;
        }
        const status = res.statusCode ?? 0;
        const locationHeader = res.headers.location;
        if (
          (status >= 300 && status < 400) ||
          (typeof locationHeader === "string" && locationHeader.length > 0)
        ) {
          destroyStreams();
          finish({ ok: false, code: "redirect_blocked" });
          return;
        }
        if (status < 200 || status >= 300) {
          destroyStreams();
          finish({ ok: false, code: "invalid_pack" });
          return;
        }
        const contentLengthHeader = res.headers["content-length"];
        if (typeof contentLengthHeader === "string") {
          const declared = Number.parseInt(contentLengthHeader, 10);
          if (Number.isFinite(declared) && declared > maxBytes) {
            destroyStreams();
            finish({ ok: false, code: "manifest_too_large" });
            return;
          }
        }
        const chunks: Buffer[] = [];
        let total = 0;
        res.on("data", (chunk: Buffer) => {
          if (settled || signal.aborted) {
            destroyStreams();
            return;
          }
          total += chunk.length;
          if (total > maxBytes) {
            destroyStreams();
            finish({ ok: false, code: "manifest_too_large" });
            return;
          }
          chunks.push(chunk);
        });
        res.on("error", () => {
          destroyStreams();
          finish({ ok: false, code: "invalid_pack" });
        });
        res.on("end", () => {
          if (settled) return;
          finish({ ok: true, bytes: Buffer.concat(chunks, total) });
        });
      },
    );

    signal.addEventListener("abort", onAbort, { once: true });
    req.on("error", (err) => {
      destroyStreams();
      if (err instanceof SsrfBlockedError) {
        finish({
          ok: false,
          code:
            err.reason === "unsupported_protocol" || err.reason === "invalid_url"
              ? "scheme_not_allowed"
              : "non_public_host",
        });
        return;
      }
      finish({ ok: false, code: "invalid_pack" });
    });
    req.end();
  });
}

function verifySkillsInRecipe(rawSkills: unknown): FromALinkErrorCode | null {
  if (rawSkills === undefined) return null;
  if (!Array.isArray(rawSkills)) return "invalid_pack";
  for (const entry of rawSkills) {
    if (typeof entry !== "object" || entry === null || Array.isArray(entry)) {
      return "invalid_pack";
    }
    const obj = entry as Record<string, unknown>;
    const hasFiles = Array.isArray(obj.files) && obj.files.length > 0;
    const gitCommit = typeof obj.gitCommit === "string" ? obj.gitCommit : null;
    const treeSha256 = typeof obj.treeSha256 === "string" ? obj.treeSha256 : null;
    if (
      hasFiles &&
      (!gitCommit || !GIT_COMMIT_RE.test(gitCommit) || !treeSha256 || !SHA256_RE.test(treeSha256))
    ) {
      return "unverified_digest";
    }
    if (gitCommit !== null && !GIT_COMMIT_RE.test(gitCommit)) {
      return "unverified_digest";
    }
    if (treeSha256 !== null && !SHA256_RE.test(treeSha256)) {
      return "sha256_mismatch";
    }
    if (hasFiles && treeSha256) {
      const fileEntries = obj.files as Array<Record<string, unknown>>;
      const hasRawContents = fileEntries.some(
        (f) => typeof f.contentUtf8 === "string" || typeof f.contentBase64 === "string",
      );
      if (hasRawContents) {
        try {
          const buffers = fileEntries.map((f) => ({
            relPath: String(f.relPath ?? ""),
            bytes:
              typeof f.contentBase64 === "string"
                ? Buffer.from(f.contentBase64, "base64")
                : Buffer.from(String(f.contentUtf8 ?? ""), "utf8"),
          }));
          const built = buildSkillManifestFromBuffers(buffers);
          if (built.treeSha256 !== treeSha256) {
            return "sha256_mismatch";
          }
        } catch {
          return "invalid_pack";
        }
      } else {
        for (const f of fileEntries) {
          if (
            typeof f.relPath !== "string" ||
            typeof f.sha256 !== "string" ||
            !SHA256_RE.test(f.sha256)
          ) {
            return "sha256_mismatch";
          }
        }
      }
    }
  }
  return null;
}

function parseLinkPayload(
  rawBytes: Buffer,
  pathHint = "",
  urlGitCommit?: string,
):
  | {
      readonly ok: true;
      readonly format: ImportFormat;
      readonly files: ImportBundleFile[];
      readonly gitCommit?: string;
    }
  | { readonly ok: false; readonly code: FromALinkErrorCode } {
  if (rawBytes.byteLength === 0 || rawBytes.byteLength > MAX_LINK_BYTES) {
    return {
      ok: false,
      code: rawBytes.byteLength > MAX_LINK_BYTES ? "manifest_too_large" : "invalid_pack",
    };
  }
  const lowerPath = pathHint.toLowerCase();
  const isZipMagic =
    rawBytes.byteLength >= 4 &&
    rawBytes[0] === 0x50 &&
    rawBytes[1] === 0x4b &&
    (rawBytes[2] === 0x03 || rawBytes[2] === 0x05);
  if (isZipMagic || lowerPath.endsWith(".zip")) {
    return {
      ok: true,
      format: "bot_pack_zip_v1",
      files: [{ relPath: "linked-pack.zip", contentBase64: rawBytes.toString("base64") }],
      ...(urlGitCommit ? { gitCommit: urlGitCommit } : {}),
    };
  }
  if (rawBytes.includes(0)) {
    return { ok: false, code: "invalid_pack" };
  }
  let text: string;
  try {
    text = new TextDecoder("utf-8", { fatal: true }).decode(rawBytes);
  } catch {
    return { ok: false, code: "invalid_pack" };
  }

  if (lowerPath.endsWith(".yaml") || lowerPath.endsWith(".yml")) {
    const fileName = lowerPath.split("/").pop() || "agent.yaml";
    return {
      ok: true,
      format: "openbot_yaml_v1",
      files: [{ relPath: fileName, contentUtf8: text }],
      ...(urlGitCommit ? { gitCommit: urlGitCommit } : {}),
    };
  }
  if (lowerPath.endsWith(".md")) {
    const base = lowerPath.split("/").pop() || "BOT.md";
    if (base === "skill.md" && urlGitCommit) {
      return {
        ok: true,
        format: "agent_skill_dir",
        files: [{ relPath: "SKILL.md", contentUtf8: text }],
        gitCommit: urlGitCommit,
      };
    }
    return {
      ok: true,
      format: "bot_markdown_v1",
      files: [{ relPath: base.toUpperCase() === "BOT.MD" ? "BOT.md" : base, contentUtf8: text }],
      ...(urlGitCommit ? { gitCommit: urlGitCommit } : {}),
    };
  }

  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch {
    const trimmed = text.trimStart();
    if (trimmed.startsWith("---") || trimmed.startsWith("#")) {
      return {
        ok: true,
        format: "bot_markdown_v1",
        files: [{ relPath: "BOT.md", contentUtf8: text }],
        ...(urlGitCommit ? { gitCommit: urlGitCommit } : {}),
      };
    }
    if (/^[A-Za-z0-9_-]+\s*:/m.test(trimmed)) {
      return {
        ok: true,
        format: "openbot_yaml_v1",
        files: [{ relPath: "agent.yaml", contentUtf8: text }],
        ...(urlGitCommit ? { gitCommit: urlGitCommit } : {}),
      };
    }
    return { ok: false, code: "invalid_pack" };
  }
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
    return { ok: false, code: "invalid_pack" };
  }
  const obj = parsed as Record<string, unknown>;

  if (obj.schema === "afdesk.scenario-pack") {
    const skillErr = verifySkillsInRecipe(obj.skills);
    if (skillErr) return { ok: false, code: skillErr };
    const validated = ScenarioPackV1Schema.safeParse(obj);
    if (!validated.success) {
      return { ok: false, code: "invalid_pack" };
    }
    const pack = validated.data;
    return {
      ok: true,
      format: "native_recipe_v2",
      files: [{ relPath: `${pack.packId}.pack.json`, contentBase64: rawBytes.toString("base64") }],
    };
  }

  if (obj.format === "native_recipe_v2" && Array.isArray(obj.files)) {
    const allowedEnvelope = new Set(["format", "files", "gitCommit"]);
    for (const k of Object.keys(obj)) {
      if (!allowedEnvelope.has(k)) {
        return { ok: false, code: "invalid_pack" };
      }
    }
    const files: ImportBundleFile[] = [];
    for (const f of obj.files) {
      if (typeof f !== "object" || f === null || Array.isArray(f)) {
        return { ok: false, code: "invalid_pack" };
      }
      const rec = f as Record<string, unknown>;
      if (typeof rec.relPath !== "string") return { ok: false, code: "invalid_pack" };
      if (rec.isSymlink === true) return { ok: false, code: "invalid_pack" };
      files.push({
        relPath: rec.relPath,
        ...(typeof rec.contentUtf8 === "string" ? { contentUtf8: rec.contentUtf8 } : {}),
        ...(typeof rec.contentBase64 === "string" ? { contentBase64: rec.contentBase64 } : {}),
      });
    }
    const skillFiles = files.filter((f) => f.relPath.startsWith("skills/"));
    if (skillFiles.length > 0 && typeof obj.gitCommit !== "string") {
      return { ok: false, code: "unverified_digest" };
    }
    return {
      ok: true,
      format: "native_recipe_v2",
      files,
      ...(typeof obj.gitCommit === "string" ? { gitCommit: obj.gitCommit } : {}),
    };
  }

  if (
    typeof obj.instructions === "string" &&
    typeof obj.title === "string" &&
    obj.schema === undefined
  ) {
    return {
      ok: true,
      format: "grok_bot_prompt_json_v1",
      files: [{ relPath: "grok-bot.json", contentUtf8: text }],
    };
  }

  const allowedRecipeKeys = new Set<string>(IMPORT_KEY_MAPS.native_recipe_v2);
  for (const key of Object.keys(obj)) {
    if (!allowedRecipeKeys.has(key)) {
      return { ok: false, code: "invalid_pack" };
    }
  }
  const skillErr = verifySkillsInRecipe(obj.skills);
  if (skillErr) {
    return { ok: false, code: skillErr };
  }
  if (typeof obj.name !== "string" || obj.name.trim().length === 0) {
    return { ok: false, code: "invalid_pack" };
  }
  return {
    ok: true,
    format: "native_recipe_v2",
    files: [{ relPath: "linked.recipe.json", contentBase64: rawBytes.toString("base64") }],
  };
}

function resolveServerPolicyEpoch(input: PreviewFromLinkInput): number {
  if (
    typeof input.policyEpoch === "number" &&
    Number.isInteger(input.policyEpoch) &&
    input.policyEpoch >= 1
  ) {
    return input.policyEpoch;
  }
  const db = input.db;
  if (db) {
    for (const key of ["policy_epoch", "estop_epoch"]) {
      const row = db.prepare("SELECT value FROM desk_flags WHERE key = ?").get(key) as
        | { value?: string }
        | undefined;
      const parsed = Number.parseInt(row?.value ?? "", 10);
      if (Number.isInteger(parsed) && parsed >= 1) {
        return parsed;
      }
    }
  }
  return input.importer.getCurrentPolicyEpoch();
}

export async function previewFromLink(
  input: PreviewFromLinkInput,
): Promise<PreviewFromLinkOutcome> {
  const preflightErr = classifyUrlPreFlight(input.url);
  if (preflightErr) {
    return failLink(preflightErr);
  }
  const normalizedGh = normalizeGitHubCommitUrl(input.url);
  if (!normalizedGh.ok) {
    return failLink(normalizedGh.code, { blockers: normalizedGh.blockers });
  }
  const fetchUrl = normalizedGh.fetchUrl;

  const timeoutMs = Math.max(50, input.timeoutMs ?? LINK_FETCH_TIMEOUT_MS);
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), timeoutMs);
  timer.unref?.();

  let readRes:
    | { readonly ok: true; readonly bytes: Buffer }
    | { readonly ok: false; readonly code: FromALinkErrorCode };
  try {
    let validatedDest: ValidatedDestination;
    let guard: SafeEgressGuard;
    try {
      validatedDest = await raceWithAbort(
        assertDestinationAllowed(fetchUrl, input.ssrfOptions),
        controller.signal,
      );
      guard = createSafeEgressGuard([validatedDest], input.ssrfOptions);
    } catch (err) {
      if (err instanceof SsrfBlockedError) {
        if (err.reason === "unsupported_protocol" || err.reason === "invalid_url") {
          return failLink("scheme_not_allowed");
        }
        return failLink("non_public_host");
      }
      return failLink(controller.signal.aborted ? "invalid_pack" : "non_public_host");
    }

    if (validatedDest.port !== 443) {
      return failLink("non_public_host");
    }

    if (input.fetchFn) {
      let res: LinkFetchResponse;
      try {
        res = await raceWithAbort(
          input.fetchFn(validatedDest.url.toString(), {
            method: "GET",
            redirect: "manual",
            signal: controller.signal,
            headers: {
              accept: "application/json, text/yaml, text/markdown, text/plain, application/zip",
            },
          }),
          controller.signal,
        );
      } catch {
        return failLink("invalid_pack");
      }
      if (
        res.redirected === true ||
        (res.status >= 300 && res.status < 400) ||
        res.headers?.get("location")
      ) {
        await res.body?.cancel().catch(() => undefined);
        return failLink("redirect_blocked");
      }
      if (!res.ok) {
        await res.body?.cancel().catch(() => undefined);
        return failLink("invalid_pack");
      }
      readRes = await readBoundedBytes(res, MAX_LINK_BYTES, controller.signal);
    } else {
      readRes = await fetchPinnedHttpsBytes(
        validatedDest,
        guard,
        MAX_LINK_BYTES,
        controller.signal,
      );
    }
  } finally {
    clearTimeout(timer);
  }

  if (!readRes.ok) {
    return failLink(readRes.code);
  }

  const rawBytesSha256 = createHash("sha256").update(readRes.bytes).digest("hex");
  if (
    input.expectedSha256 !== undefined &&
    rawBytesSha256 !== input.expectedSha256.trim().toLowerCase()
  ) {
    return failLink("sha256_mismatch");
  }

  const parsedPayload = parseLinkPayload(
    readRes.bytes,
    normalizedGh.pathHint,
    normalizedGh.gitCommit,
  );
  if (!parsedPayload.ok) {
    return failLink(parsedPayload.code);
  }

  const serverPolicyEpoch = resolveServerPolicyEpoch(input);
  const preview = input.importer.previewInstall({
    ownerId: input.ownerId,
    format: parsedPayload.format,
    files: parsedPayload.files,
    gitCommit: parsedPayload.gitCommit,
    policyEpoch: serverPolicyEpoch,
    selectedAgentSlug: input.selectedAgentSlug,
    externalEnvelope: {
      rawBytes: readRes.bytes,
      sha256: rawBytesSha256,
    },
  });

  if (preview.hasBlockers || !preview.pack) {
    const blockerFindings = preview.findings.filter((f) => f.severity === "blocker");
    const blockerCodes = new Set(blockerFindings.map((f) => f.code));
    const blockerLabels = blockerFindings.map((f) => `${f.code}: ${f.locator}`);
    if (blockerCodes.has("missing_git_commit_blocked")) {
      return failLink("unverified_digest", { blockers: blockerLabels, installPreview: preview });
    }
    if (blockerCodes.has("oversize_rejected") || blockerCodes.has("zip_bomb_blocked")) {
      return failLink("manifest_too_large", { blockers: blockerLabels, installPreview: preview });
    }
    return failLink("invalid_pack", { blockers: blockerLabels, installPreview: preview });
  }

  const result = FromALinkPreviewResultSchema.parse({
    ok: true,
    intentId: preview.intentId,
    packId: preview.pack.packId,
    packVersion: preview.pack.packVersion,
    bundleSha256: preview.bundleSha256,
    previewSha256: preview.previewSha256,
    policyEpoch: serverPolicyEpoch,
    titleKo: preview.pack.title,
    summaryKo: preview.pack.summary,
    autonomyLevel: 0,
    routinesPaused: true,
    scriptsInert: true,
    warnings: preview.findings.map((f) => `${f.code}: ${f.locator}`),
  }) as Extract<FromALinkPreviewResult, { ok: true }>;

  return {
    ok: true,
    result,
    installPreview: preview,
    files: parsedPayload.files,
  };
}
