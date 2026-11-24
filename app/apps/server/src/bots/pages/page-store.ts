import {
  closeSync,
  constants as fsConstants,
  fstatSync,
  lstatSync,
  mkdirSync,
  openSync,
  readFileSync,
  renameSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import type { DatabaseSync } from "node:sqlite";
import {
  type CompiledPageBundle,
  type PageCompileInput,
  type PageLineDiffHunk,
  type PageRecord,
  PageRecordSchema,
  type PageVisibility,
  SafeEntityIdSchema,
} from "../../../../../packages/contracts/src/p45-pages";
import { authorizePageShare, type PageApprovalConsumePort } from "./page-approval-gate";
import { compileSandboxedPage, verifyCompiledPageBundle } from "./sandboxed-page-compiler";

export const BOT_PAGES_DDL = `
CREATE TABLE IF NOT EXISTS bot_pages (
  page_id TEXT PRIMARY KEY,
  bot_id TEXT NOT NULL,
  owner_id TEXT NOT NULL,
  title TEXT NOT NULL,
  source_kind TEXT NOT NULL CHECK (source_kind IN ('html_subset', 'page_blocks_v1')),
  current_version INTEGER NOT NULL CHECK (current_version >= 1),
  approved_version INTEGER CHECK (approved_version IS NULL OR approved_version >= 1),
  visibility TEXT NOT NULL DEFAULT 'private' CHECK (visibility IN ('private', 'link', 'people')),
  allowed_readers_json TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(allowed_readers_json)),
  share_approval_id TEXT,
  share_approval_digest TEXT,
  bundle_path TEXT NOT NULL,
  compiled_sha256 TEXT NOT NULL,
  source_sha256 TEXT NOT NULL,
  data_snapshot_sha256 TEXT NOT NULL,
  assets_sha256 TEXT NOT NULL,
  style_sha256 TEXT NOT NULL,
  compiler_version TEXT NOT NULL,
  expires_at INTEGER,
  revoked_at INTEGER,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  CHECK (
    visibility = 'private' OR (
      approved_version IS NOT NULL
      AND approved_version = current_version
      AND share_approval_id IS NOT NULL
      AND length(trim(share_approval_id)) > 0
      AND share_approval_digest IS NOT NULL
      AND length(share_approval_digest) = 64
      AND share_approval_digest NOT GLOB '*[^0-9a-f]*'
    )
  ),
  CHECK (
    visibility != 'people' OR json_array_length(allowed_readers_json) >= 1
  )
);
CREATE INDEX IF NOT EXISTS idx_bot_pages_bot_updated ON bot_pages (bot_id, updated_at DESC);
`;

interface RawPageRow {
  page_id: string;
  bot_id: string;
  owner_id: string;
  title: string;
  source_kind: string;
  current_version: number;
  approved_version: number | null;
  visibility: string;
  allowed_readers_json: string;
  share_approval_id: string | null;
  share_approval_digest: string | null;
  bundle_path: string;
  compiled_sha256: string;
  source_sha256: string;
  data_snapshot_sha256: string;
  assets_sha256: string;
  style_sha256: string;
  compiler_version: string;
  expires_at: number | null;
  revoked_at: number | null;
  created_at: number;
  updated_at: number;
}

let savepointSeq = 0;

function runInSavepointTx<T>(db: DatabaseSync, fn: () => T): T {
  const isNested = db.isTransaction;
  const spName = `p45_page_${++savepointSeq}`;
  if (isNested) {
    db.exec(`SAVEPOINT ${spName}`);
  } else {
    db.exec("BEGIN IMMEDIATE");
  }
  try {
    const out = fn();
    if (isNested) {
      db.exec(`RELEASE SAVEPOINT ${spName}`);
    } else {
      db.exec("COMMIT");
    }
    return out;
  } catch (err) {
    if (isNested) {
      db.exec(`ROLLBACK TO SAVEPOINT ${spName}`);
      db.exec(`RELEASE SAVEPOINT ${spName}`);
    } else {
      db.exec("ROLLBACK");
    }
    throw err;
  }
}

export function isPathInsideRoot(candidatePath: string, rootPath: string): boolean {
  const resolvedRoot = resolve(rootPath);
  const resolvedCandidate = resolve(candidatePath);
  const rel = relative(resolvedRoot, resolvedCandidate);
  return rel.length > 0 && !rel.startsWith("..") && !isAbsolute(rel);
}

export function assertNoSymlinkSegments(targetPath: string, rootPath: string): void {
  const resolvedRoot = resolve(rootPath);
  const resolvedTarget = resolve(targetPath);
  if (!isPathInsideRoot(resolvedTarget, resolvedRoot)) {
    throw new Error("path_outside_root");
  }
  const rel = relative(resolvedRoot, resolvedTarget);
  const segments = rel.split(sep).filter((s) => s.length > 0);
  let current = resolvedRoot;
  for (const seg of segments) {
    current = join(current, seg);
    try {
      const st = lstatSync(current);
      if (st.isSymbolicLink()) {
        throw new Error("symlink_segment_forbidden");
      }
    } catch (err) {
      if ((err as NodeJS.ErrnoException).code === "ENOENT") {
        break;
      }
      throw err;
    }
  }
}

export function readRegularFileNoFollow(filePath: string, rootPath: string): Buffer {
  assertNoSymlinkSegments(filePath, rootPath);
  const noFollowFlag = typeof fsConstants.O_NOFOLLOW === "number" ? fsConstants.O_NOFOLLOW : 0;
  const fd = openSync(resolve(filePath), fsConstants.O_RDONLY | noFollowFlag);
  try {
    const st = fstatSync(fd);
    if (!st.isFile()) {
      throw new Error("not_a_regular_file");
    }
    return readFileSync(fd);
  } finally {
    closeSync(fd);
  }
}

export function verifyBundleMatchesRecord(
  bundle: CompiledPageBundle,
  record: Pick<
    PageRecord,
    | "compiledSha256"
    | "sourceSha256"
    | "dataSnapshotSha256"
    | "assetsSha256"
    | "styleSha256"
    | "compilerVersion"
  >,
): { ok: true } | { ok: false; reason: string } {
  if (bundle.compiledSha256 !== record.compiledSha256) {
    return { ok: false, reason: "compiled_sha256_mismatch" };
  }
  if (bundle.sourceSha256 !== record.sourceSha256) {
    return { ok: false, reason: "source_sha256_mismatch" };
  }
  if (bundle.dataSnapshotSha256 !== record.dataSnapshotSha256) {
    return { ok: false, reason: "data_snapshot_sha256_mismatch" };
  }
  if (bundle.assetsSha256 !== record.assetsSha256) {
    return { ok: false, reason: "assets_sha256_mismatch" };
  }
  if (bundle.styleSha256 !== record.styleSha256) {
    return { ok: false, reason: "style_sha256_mismatch" };
  }
  if (bundle.compilerVersion !== record.compilerVersion) {
    return { ok: false, reason: "compiler_version_mismatch" };
  }
  return { ok: true };
}

function rowToPageRecord(row: RawPageRow): PageRecord {
  return PageRecordSchema.parse({
    pageId: row.page_id,
    botId: row.bot_id,
    ownerId: row.owner_id,
    title: row.title,
    sourceKind: row.source_kind,
    currentVersion: row.current_version,
    approvedVersion: row.approved_version,
    visibility: row.visibility,
    allowedReaders: JSON.parse(row.allowed_readers_json) as string[],
    shareApprovalId: row.share_approval_id,
    shareApprovalDigest: row.share_approval_digest,
    bundlePath: row.bundle_path,
    compiledSha256: row.compiled_sha256,
    sourceSha256: row.source_sha256,
    dataSnapshotSha256: row.data_snapshot_sha256,
    assetsSha256: row.assets_sha256,
    styleSha256: row.style_sha256,
    compilerVersion: row.compiler_version,
    expiresAt: row.expires_at,
    revokedAt: row.revoked_at,
    createdAt: row.created_at,
    updatedAt: row.updated_at,
  });
}

export type PageReadResult =
  | { status: 200; ok: true; record: PageRecord; bundle: CompiledPageBundle }
  | { status: 403 | 404 | 409 | 410; ok: false; reason: string };

export type SharePageResult =
  | {
      ok: true;
      record: PageRecord;
      payloadSha256: string;
      lineDiff: PageLineDiffHunk[];
    }
  | { ok: false; reason: string };

export interface PageStoreOptions {
  ensureSchema?: boolean;
}

export class PageStore {
  private readonly db: DatabaseSync;
  private readonly homeDir: string;

  constructor(db: DatabaseSync, homeDir: string, options?: PageStoreOptions) {
    this.db = db;
    this.homeDir = resolve(homeDir);
    if (options?.ensureSchema !== false) {
      this.db.exec(BOT_PAGES_DDL);
    }
  }

  private resolveBundlePath(botId: string, pageId: string, version: number): string {
    SafeEntityIdSchema.parse(botId);
    SafeEntityIdSchema.parse(pageId);
    if (!Number.isInteger(version) || version < 1) {
      throw new Error("invalid_page_version");
    }
    const baseRoot = resolve(this.homeDir, "bots");
    const target = resolve(baseRoot, botId, "pages", pageId, `v${version}.json`);
    if (!isPathInsideRoot(target, baseRoot)) {
      throw new Error("bundle_path_escapes_home");
    }
    return target;
  }

  private writeBundleAtomic(bundlePath: string, bundle: CompiledPageBundle): void {
    const baseRoot = resolve(this.homeDir, "bots");
    const parent = dirname(bundlePath);
    assertNoSymlinkSegments(parent, this.homeDir);
    mkdirSync(parent, { recursive: true });
    assertNoSymlinkSegments(bundlePath, baseRoot);
    const tmpPath = join(
      parent,
      `.tmp-${process.pid}-${Date.now()}-${Math.random().toString(16).slice(2)}.json`,
    );
    writeFileSync(tmpPath, JSON.stringify(bundle), "utf8");
    renameSync(tmpPath, bundlePath);
  }

  private readBundleFile(
    bundlePath: string,
  ): { ok: true; bundle: CompiledPageBundle } | { ok: false; reason: string } {
    try {
      const baseRoot = resolve(this.homeDir, "bots");
      const bytes = readRegularFileNoFollow(bundlePath, baseRoot);
      const raw = JSON.parse(bytes.toString("utf8")) as unknown;
      return verifyCompiledPageBundle(raw);
    } catch (err) {
      const code = (err as NodeJS.ErrnoException)?.code;
      if (code === "ELOOP") {
        return { ok: false, reason: "symlink_segment_forbidden" };
      }
      const msg = err instanceof Error ? err.message : "bundle_read_failed";
      if (
        msg === "path_outside_root" ||
        msg === "symlink_segment_forbidden" ||
        msg === "not_a_regular_file"
      ) {
        return { ok: false, reason: msg };
      }
      return { ok: false, reason: "bundle_read_failed" };
    }
  }

  saveCompiledPage(params: {
    ownerId: string;
    compileInput: Omit<PageCompileInput, "version">;
    nowMs: number;
  }): { record: PageRecord; bundle: CompiledPageBundle } {
    SafeEntityIdSchema.parse(params.ownerId);

    return runInSavepointTx(this.db, () => {
      const existing = this.getRecord(params.compileInput.pageId);
      if (
        existing &&
        (existing.botId !== params.compileInput.botId || existing.ownerId !== params.ownerId)
      ) {
        throw new Error("page_ownership_mismatch");
      }
      const nextVersion = existing ? existing.currentVersion + 1 : 1;
      const bundle = compileSandboxedPage({
        ...params.compileInput,
        version: nextVersion,
      });
      const bundlePath = this.resolveBundlePath(bundle.botId, bundle.pageId, nextVersion);
      this.writeBundleAtomic(bundlePath, bundle);

      try {
        if (!existing) {
          this.db
            .prepare(
              `INSERT INTO bot_pages (
                page_id, bot_id, owner_id, title, source_kind, current_version,
                approved_version, visibility, allowed_readers_json, share_approval_id, share_approval_digest,
                bundle_path, compiled_sha256, source_sha256, data_snapshot_sha256, assets_sha256,
                style_sha256, compiler_version, expires_at, revoked_at, created_at, updated_at
              ) VALUES (?, ?, ?, ?, ?, ?, NULL, 'private', '[]', NULL, NULL, ?, ?, ?, ?, ?, ?, ?, NULL, NULL, ?, ?)`,
            )
            .run(
              bundle.pageId,
              bundle.botId,
              params.ownerId,
              bundle.title,
              bundle.sourceKind,
              nextVersion,
              bundlePath,
              bundle.compiledSha256,
              bundle.sourceSha256,
              bundle.dataSnapshotSha256,
              bundle.assetsSha256,
              bundle.styleSha256,
              bundle.compilerVersion,
              params.nowMs,
              params.nowMs,
            );
        } else {
          this.db
            .prepare(
              `UPDATE bot_pages
               SET title = ?, source_kind = ?, current_version = ?,
                   approved_version = NULL, visibility = 'private', allowed_readers_json = '[]',
                   share_approval_id = NULL, share_approval_digest = NULL,
                   bundle_path = ?, compiled_sha256 = ?, source_sha256 = ?, data_snapshot_sha256 = ?,
                   assets_sha256 = ?, style_sha256 = ?, compiler_version = ?,
                   expires_at = NULL, revoked_at = NULL, updated_at = ?
               WHERE page_id = ?`,
            )
            .run(
              bundle.title,
              bundle.sourceKind,
              nextVersion,
              bundlePath,
              bundle.compiledSha256,
              bundle.sourceSha256,
              bundle.dataSnapshotSha256,
              bundle.assetsSha256,
              bundle.styleSha256,
              bundle.compilerVersion,
              params.nowMs,
              bundle.pageId,
            );
        }
        const saved = this.getRecord(bundle.pageId);
        if (!saved) throw new Error("page_save_failed");
        return { record: saved, bundle };
      } catch (err) {
        rmSync(bundlePath, { force: true });
        throw err;
      }
    });
  }

  getRecord(pageId: string): PageRecord | null {
    const row = this.db.prepare("SELECT * FROM bot_pages WHERE page_id = ?").get(pageId) as
      | RawPageRow
      | undefined;
    return row ? rowToPageRecord(row) : null;
  }

  listPages(botId?: string, limit = 50): PageRecord[] {
    const bounded = Math.max(1, Math.min(50, Math.floor(limit)));
    const rows = (botId
      ? this.db
          .prepare(
            "SELECT * FROM bot_pages WHERE bot_id = ? ORDER BY updated_at DESC, page_id ASC LIMIT ?",
          )
          .all(botId, bounded)
      : this.db
          .prepare("SELECT * FROM bot_pages ORDER BY updated_at DESC, page_id ASC LIMIT ?")
          .all(bounded)) as unknown as RawPageRow[];
    return rows.map(rowToPageRecord);
  }

  sharePage(params: {
    pageId: string;
    ownerId: string;
    visibility: Exclude<PageVisibility, "private">;
    allowedReaders: string[];
    approvalId: string;
    expiresAt: number | null;
    nowMs: number;
    approvalPort: PageApprovalConsumePort;
  }): SharePageResult {
    return runInSavepointTx(this.db, () => {
      if (params.expiresAt !== null && params.expiresAt <= params.nowMs) {
        return { ok: false, reason: "expires_at_must_be_in_future" };
      }
      const record = this.getRecord(params.pageId);
      if (!record) {
        return { ok: false, reason: "page_not_found" };
      }
      if (record.ownerId !== params.ownerId) {
        return { ok: false, reason: "only_owner_can_share_page" };
      }
      const currentBundleRes = this.readBundleFile(record.bundlePath);
      if (!currentBundleRes.ok) {
        return { ok: false, reason: currentBundleRes.reason };
      }
      const recordMatch = verifyBundleMatchesRecord(currentBundleRes.bundle, record);
      if (!recordMatch.ok) {
        return { ok: false, reason: recordMatch.reason };
      }

      let previousCompiledHtml: string | null = "";
      const baseVersion = record.currentVersion === 1 ? 0 : record.currentVersion - 1;
      if (baseVersion > 0) {
        const prevPath = this.resolveBundlePath(record.botId, record.pageId, baseVersion);
        const prevBundle = this.readBundleFile(prevPath);
        if (!prevBundle.ok) {
          return { ok: false, reason: "previous_version_bundle_missing_or_tampered" };
        }
        previousCompiledHtml = prevBundle.bundle.html;
      }

      const auth = authorizePageShare(
        {
          botId: record.botId,
          ownerId: params.ownerId,
          approvalId: params.approvalId,
          approvalInput: {
            pageId: record.pageId,
            version: record.currentVersion,
            baseVersion,
            sourceSha256: record.sourceSha256,
            dataSnapshotSha256: record.dataSnapshotSha256,
            compiledSha256: record.compiledSha256,
            assetsSha256: record.assetsSha256,
            styleSha256: record.styleSha256,
            compilerVersion: record.compilerVersion,
            visibility: params.visibility,
            allowedReaders: params.allowedReaders,
          },
          previousCompiledHtml,
          nextCompiledHtml: currentBundleRes.bundle.html,
          nowMs: params.nowMs,
        },
        params.approvalPort,
      );
      if (!auth.ok) {
        return { ok: false, reason: auth.reason };
      }

      this.db
        .prepare(
          `UPDATE bot_pages
           SET visibility = ?, allowed_readers_json = ?, approved_version = ?,
               share_approval_id = ?, share_approval_digest = ?,
               expires_at = ?, revoked_at = NULL, updated_at = ?
           WHERE page_id = ?`,
        )
        .run(
          params.visibility,
          JSON.stringify(auth.canonicalAllowedReaders),
          record.currentVersion,
          params.approvalId,
          auth.payloadSha256,
          params.expiresAt,
          params.nowMs,
          record.pageId,
        );

      const updated = this.getRecord(record.pageId);
      if (!updated) {
        return { ok: false, reason: "page_update_failed" };
      }
      return {
        ok: true,
        record: updated,
        payloadSha256: auth.payloadSha256,
        lineDiff: auth.lineDiff,
      };
    });
  }

  revokePageShare(params: { pageId: string; ownerId: string; nowMs: number }): PageRecord | null {
    return runInSavepointTx(this.db, () => {
      const record = this.getRecord(params.pageId);
      if (!record || record.ownerId !== params.ownerId) {
        return null;
      }
      this.db
        .prepare(
          `UPDATE bot_pages
           SET visibility = 'private', allowed_readers_json = '[]',
               approved_version = NULL, share_approval_id = NULL, share_approval_digest = NULL,
               revoked_at = ?, updated_at = ?
           WHERE page_id = ?`,
        )
        .run(params.nowMs, params.nowMs, record.pageId);
      return this.getRecord(record.pageId);
    });
  }

  readPageForViewer(params: {
    pageId: string;
    viewerId: string;
    isOwner: boolean;
    nowMs: number;
  }): PageReadResult {
    const record = this.getRecord(params.pageId);
    if (!record) {
      return { status: 404, ok: false, reason: "page_not_found" };
    }
    const viewerIsOwner = params.isOwner && params.viewerId === record.ownerId;
    if (!viewerIsOwner) {
      if (record.revokedAt !== null) {
        return { status: 410, ok: false, reason: "page_share_revoked" };
      }
      if (record.expiresAt !== null && params.nowMs >= record.expiresAt) {
        return { status: 410, ok: false, reason: "page_share_expired" };
      }
      if (record.visibility === "private") {
        return { status: 403, ok: false, reason: "page_private" };
      }
      if (record.approvedVersion === null || record.approvedVersion !== record.currentVersion) {
        return { status: 403, ok: false, reason: "version_unapproved" };
      }
      if (record.visibility === "people" && !record.allowedReaders.includes(params.viewerId)) {
        return { status: 403, ok: false, reason: "reader_not_allowed" };
      }
    }

    const loaded = this.readBundleFile(record.bundlePath);
    if (!loaded.ok) {
      return { status: 409, ok: false, reason: loaded.reason };
    }
    const recordMatch = verifyBundleMatchesRecord(loaded.bundle, record);
    if (!recordMatch.ok) {
      return { status: 409, ok: false, reason: recordMatch.reason };
    }
    return { status: 200, ok: true, record, bundle: loaded.bundle };
  }
}
