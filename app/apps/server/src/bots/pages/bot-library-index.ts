import { resolve } from "node:path";
import type { DatabaseSync } from "node:sqlite";
import {
  type BotLibraryEntry,
  BotLibraryEntrySchema,
  type LibraryCategory,
  type LibraryIntegrityStatus,
  MAX_RENDERED_LIBRARY_ROWS,
  type PageVisibility,
  SHA256_HEX_RE,
} from "@codeden/contracts/bots";
import { readRegularFileNoFollow, verifyBundleMatchesRecord } from "./page-store";
import { sha256Hex, verifyCompiledPageBundle } from "./sandboxed-page-compiler";

export interface BotLibraryQuery {
  botId?: string;
  category?: LibraryCategory;
  integrity?: LibraryIntegrityStatus;
  search?: string;
  limit?: number;
}

interface TableNameRow {
  name: string;
}

interface PageIndexRow {
  page_id: string;
  bot_id: string;
  title: string;
  visibility: string;
  current_version: number;
  approved_version: number | null;
  bundle_path: string;
  compiled_sha256: string;
  source_sha256: string;
  data_snapshot_sha256: string;
  assets_sha256: string;
  style_sha256: string;
  compiler_version: string;
  updated_at: number;
}

interface DeliverableIndexRow {
  deliverable_id: string;
  bot_id: string;
  type: string;
  receipt_state: string;
  artifact_sha256: string | null;
  vault_ref: string | null;
  bytes: number | null;
  sealed_at: number | null;
}

interface WorkflowIndexRow {
  workflow_run_id: string;
  workflow_id: string;
  bot_id: string;
  status: string;
  definition_sha256: string | null;
  updated_at: number;
}

interface PlaybookIndexRow {
  playbook_id: string;
  bot_id: string;
  title: string;
  status: string;
  definition_sha256: string | null;
  updated_at: number;
}

type CandidateItem =
  | { kind: "page"; id: string; title: string; updatedAt: number; row: PageIndexRow }
  | { kind: "deliverable"; id: string; title: string; updatedAt: number; row: DeliverableIndexRow }
  | { kind: "workflow"; id: string; title: string; updatedAt: number; row: WorkflowIndexRow }
  | { kind: "playbook"; id: string; title: string; updatedAt: number; row: PlaybookIndexRow };

export class BotLibraryIndex {
  private readonly db: DatabaseSync;
  private readonly homeDir: string;

  constructor(db: DatabaseSync, homeDir: string) {
    this.db = db;
    this.homeDir = resolve(homeDir);
  }

  private hasTable(tableName: string): boolean {
    const row = this.db
      .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?")
      .get(tableName) as TableNameRow | undefined;
    return row !== undefined;
  }

  private inspectPageEntry(row: PageIndexRow): BotLibraryEntry {
    let integrity: LibraryIntegrityStatus =
      row.approved_version !== null && row.approved_version === row.current_version
        ? "SEALED"
        : "DRAFT";
    let observedSha256: string | null = null;
    let byteLength: number | undefined;
    let tamperReason: string | undefined;

    try {
      const allowedRoot = resolve(this.homeDir, "bots");
      const rawBytes = readRegularFileNoFollow(row.bundle_path, allowedRoot);
      byteLength = rawBytes.byteLength;
      const parsed = JSON.parse(rawBytes.toString("utf8")) as unknown;
      const verified = verifyCompiledPageBundle(parsed);
      if (!verified.ok) {
        integrity = "TAMPERED";
        tamperReason = verified.reason;
      } else {
        observedSha256 = verified.bundle.compiledSha256;
        const match = verifyBundleMatchesRecord(verified.bundle, {
          compiledSha256: row.compiled_sha256,
          sourceSha256: row.source_sha256,
          dataSnapshotSha256: row.data_snapshot_sha256,
          assetsSha256: row.assets_sha256,
          styleSha256: row.style_sha256,
          compilerVersion: row.compiler_version,
        });
        if (!match.ok) {
          integrity = "TAMPERED";
          tamperReason = match.reason;
        }
      }
    } catch (err) {
      integrity = "TAMPERED";
      const msg = err instanceof Error ? err.message : "bundle_missing_or_unreadable";
      tamperReason =
        msg === "path_outside_root" ||
        msg === "symlink_segment_forbidden" ||
        msg === "not_a_regular_file"
          ? msg
          : "bundle_missing_or_unreadable";
    }

    return BotLibraryEntrySchema.parse({
      id: row.page_id,
      botId: row.bot_id,
      category: "pages",
      subtype: "bot_page",
      title: row.title,
      integrity,
      expectedSha256: row.compiled_sha256,
      observedSha256,
      visibility: row.visibility as PageVisibility,
      version: row.current_version,
      byteLength,
      updatedAt: row.updated_at,
      tamperReason,
    });
  }

  private resolveVaultRefPath(vaultRef: string): string {
    const trimmed = vaultRef.trim();
    if (trimmed.startsWith("sha256:")) {
      const hex = trimmed.slice("sha256:".length).toLowerCase();
      if (SHA256_HEX_RE.test(hex)) {
        return resolve(this.homeDir, "deliverables", "sha256", hex);
      }
    }
    return trimmed;
  }

  private inspectDeliverableEntry(row: DeliverableIndexRow): BotLibraryEntry {
    const isSealed = row.receipt_state === "SEALED";
    let integrity: LibraryIntegrityStatus = isSealed ? "SEALED" : "DRAFT";
    let observedSha256: string | null = null;
    let byteLength = row.bytes ?? undefined;
    let tamperReason: string | undefined;

    if (row.vault_ref && row.artifact_sha256) {
      try {
        const targetPath = this.resolveVaultRefPath(row.vault_ref);
        const bytes = readRegularFileNoFollow(targetPath, this.homeDir);
        byteLength = bytes.byteLength;
        observedSha256 = sha256Hex(bytes);
        if (observedSha256 !== row.artifact_sha256) {
          integrity = "TAMPERED";
          tamperReason = "deliverable_sha256_mismatch";
        }
      } catch (err) {
        integrity = "TAMPERED";
        const msg = err instanceof Error ? err.message : "deliverable_missing_or_unreadable";
        tamperReason =
          msg === "path_outside_root" ||
          msg === "symlink_segment_forbidden" ||
          msg === "not_a_regular_file"
            ? msg
            : "deliverable_missing_or_unreadable";
      }
    } else if (isSealed) {
      integrity = "TAMPERED";
      tamperReason = "sealed_deliverable_missing_hash";
    }

    const title = `${row.type}:${row.deliverable_id}`.slice(0, 200);
    return BotLibraryEntrySchema.parse({
      id: row.deliverable_id,
      botId: row.bot_id,
      category: "files",
      subtype: "deliverable",
      title,
      integrity,
      expectedSha256: row.artifact_sha256,
      observedSha256,
      byteLength,
      updatedAt: row.sealed_at ?? 0,
      tamperReason,
    });
  }

  private inspectAppEntry(
    subtype: "workflow" | "playbook",
    id: string,
    botId: string,
    title: string,
    status: string,
    definitionSha256: string | null,
    updatedAt: number,
  ): BotLibraryEntry {
    const hasValidDigest = definitionSha256 !== null && SHA256_HEX_RE.test(definitionSha256);
    const isApproved =
      subtype === "workflow" ? status === "SUCCEEDED" : status === "owner_approved";
    const integrity: LibraryIntegrityStatus = isApproved
      ? hasValidDigest
        ? "SEALED"
        : "TAMPERED"
      : "DRAFT";
    return BotLibraryEntrySchema.parse({
      id,
      botId,
      category: "apps",
      subtype,
      title,
      integrity,
      expectedSha256: hasValidDigest ? definitionSha256 : null,
      observedSha256: null,
      updatedAt,
      tamperReason: isApproved && !hasValidDigest ? "approved_app_missing_valid_digest" : undefined,
    });
  }

  query(params: BotLibraryQuery = {}): BotLibraryEntry[] {
    const candidates: CandidateItem[] = [];

    if ((!params.category || params.category === "pages") && this.hasTable("bot_pages")) {
      const rows = (params.botId
        ? this.db
            .prepare(
              "SELECT page_id, bot_id, title, visibility, current_version, approved_version, bundle_path, compiled_sha256, source_sha256, data_snapshot_sha256, assets_sha256, style_sha256, compiler_version, updated_at FROM bot_pages WHERE bot_id = ?",
            )
            .all(params.botId)
        : this.db
            .prepare(
              "SELECT page_id, bot_id, title, visibility, current_version, approved_version, bundle_path, compiled_sha256, source_sha256, data_snapshot_sha256, assets_sha256, style_sha256, compiler_version, updated_at FROM bot_pages",
            )
            .all()) as unknown as PageIndexRow[];
      for (const row of rows) {
        candidates.push({
          kind: "page",
          id: row.page_id,
          title: row.title,
          updatedAt: row.updated_at,
          row,
        });
      }
    }

    if ((!params.category || params.category === "files") && this.hasTable("bot_deliverables")) {
      const rows = (params.botId
        ? this.db
            .prepare(
              "SELECT deliverable_id, bot_id, type, receipt_state, artifact_sha256, vault_ref, bytes, sealed_at FROM bot_deliverables WHERE bot_id = ?",
            )
            .all(params.botId)
        : this.db
            .prepare(
              "SELECT deliverable_id, bot_id, type, receipt_state, artifact_sha256, vault_ref, bytes, sealed_at FROM bot_deliverables",
            )
            .all()) as unknown as DeliverableIndexRow[];
      for (const row of rows) {
        candidates.push({
          kind: "deliverable",
          id: row.deliverable_id,
          title: `${row.type}:${row.deliverable_id}`.slice(0, 200),
          updatedAt: row.sealed_at ?? 0,
          row,
        });
      }
    }

    if (!params.category || params.category === "apps") {
      if (this.hasTable("workflow_runs")) {
        const rows = (params.botId
          ? this.db
              .prepare(
                "SELECT workflow_run_id, workflow_id, bot_id, status, definition_sha256, updated_at FROM workflow_runs WHERE bot_id = ?",
              )
              .all(params.botId)
          : this.db
              .prepare(
                "SELECT workflow_run_id, workflow_id, bot_id, status, definition_sha256, updated_at FROM workflow_runs",
              )
              .all()) as unknown as WorkflowIndexRow[];
        for (const row of rows) {
          candidates.push({
            kind: "workflow",
            id: row.workflow_run_id,
            title: `${row.workflow_id} (${row.status})`.slice(0, 200),
            updatedAt: row.updated_at,
            row,
          });
        }
      }
      if (this.hasTable("bot_playbooks")) {
        const rows = (params.botId
          ? this.db
              .prepare(
                "SELECT playbook_id, bot_id, name AS title, status, playbook_sha256 AS definition_sha256, updated_at FROM bot_playbooks WHERE bot_id = ?",
              )
              .all(params.botId)
          : this.db
              .prepare(
                "SELECT playbook_id, bot_id, name AS title, status, playbook_sha256 AS definition_sha256, updated_at FROM bot_playbooks",
              )
              .all()) as unknown as PlaybookIndexRow[];
        for (const row of rows) {
          candidates.push({
            kind: "playbook",
            id: row.playbook_id,
            title: row.title,
            updatedAt: row.updated_at,
            row,
          });
        }
      }
    }

    const needle = params.search?.trim().toLowerCase() ?? "";
    const filteredCandidates = candidates.filter((item) => {
      if (
        needle.length > 0 &&
        !item.title.toLowerCase().includes(needle) &&
        !item.id.toLowerCase().includes(needle)
      ) {
        return false;
      }
      return true;
    });

    filteredCandidates.sort((a, b) =>
      b.updatedAt !== a.updatedAt
        ? b.updatedAt - a.updatedAt
        : a.id < b.id
          ? -1
          : a.id > b.id
            ? 1
            : 0,
    );

    const boundedLimit = Math.max(
      1,
      Math.min(MAX_RENDERED_LIBRARY_ROWS, params.limit ?? MAX_RENDERED_LIBRARY_ROWS),
    );
    const out: BotLibraryEntry[] = [];
    for (const candidate of filteredCandidates) {
      if (out.length >= boundedLimit) break;
      let entry: BotLibraryEntry;
      switch (candidate.kind) {
        case "page":
          entry = this.inspectPageEntry(candidate.row);
          break;
        case "deliverable":
          entry = this.inspectDeliverableEntry(candidate.row);
          break;
        case "workflow":
          entry = this.inspectAppEntry(
            "workflow",
            candidate.row.workflow_run_id,
            candidate.row.bot_id,
            `${candidate.row.workflow_id} (${candidate.row.status})`.slice(0, 200),
            candidate.row.status,
            candidate.row.definition_sha256,
            candidate.row.updated_at,
          );
          break;
        case "playbook":
          entry = this.inspectAppEntry(
            "playbook",
            candidate.row.playbook_id,
            candidate.row.bot_id,
            candidate.row.title,
            candidate.row.status,
            candidate.row.definition_sha256,
            candidate.row.updated_at,
          );
          break;
      }
      if (params.integrity && entry.integrity !== params.integrity) {
        continue;
      }
      out.push(entry);
    }
    return out;
  }
}
