import { lstatSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import type { DatabaseSync } from "node:sqlite";
import {
  type BotLibraryEntry,
  BotLibraryEntrySchema,
  type LibraryCategory,
  type LibraryIntegrityStatus,
  MAX_RENDERED_LIBRARY_ROWS,
  type PageVisibility,
} from "../../../../../packages/contracts/src/p45-pages";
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
  updated_at: number;
}

interface DeliverableIndexRow {
  deliverable_id: string;
  bot_id: string;
  title: string;
  state: string;
  artifact_sha256: string | null;
  vault_path: string | null;
  byte_length: number | null;
  updated_at: number;
}

interface WorkflowIndexRow {
  workflow_id: string;
  bot_id: string;
  title: string;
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
      const resolved = resolve(row.bundle_path);
      const allowedRoot = resolve(this.homeDir, "bots");
      if (!resolved.startsWith(`${allowedRoot}/`)) {
        integrity = "TAMPERED";
        tamperReason = "bundle_path_outside_home";
      } else {
        const st = lstatSync(resolved);
        if (st.isSymbolicLink() || !st.isFile()) {
          integrity = "TAMPERED";
          tamperReason = "bundle_not_regular_file";
        } else {
          const rawBytes = readFileSync(resolved);
          byteLength = rawBytes.byteLength;
          const parsed = JSON.parse(rawBytes.toString("utf8")) as unknown;
          const verified = verifyCompiledPageBundle(parsed);
          if (!verified.ok) {
            integrity = "TAMPERED";
            tamperReason = verified.reason;
          } else {
            observedSha256 = verified.bundle.compiledSha256;
            if (observedSha256 !== row.compiled_sha256) {
              integrity = "TAMPERED";
              tamperReason = "compiled_sha256_mismatch";
            }
          }
        }
      }
    } catch {
      integrity = "TAMPERED";
      tamperReason = "bundle_missing_or_unreadable";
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

  private inspectDeliverableEntry(row: DeliverableIndexRow): BotLibraryEntry {
    const isSealed = row.state === "SEALED" || row.state === "SIGNED_OFF";
    let integrity: LibraryIntegrityStatus = isSealed ? "SEALED" : "DRAFT";
    let observedSha256: string | null = null;
    let byteLength = row.byte_length ?? undefined;
    let tamperReason: string | undefined;

    if (row.vault_path && row.artifact_sha256) {
      try {
        const resolved = resolve(row.vault_path);
        const st = lstatSync(resolved);
        if (st.isSymbolicLink() || !st.isFile()) {
          integrity = "TAMPERED";
          tamperReason = "deliverable_not_regular_file";
        } else {
          const bytes = readFileSync(resolved);
          byteLength = bytes.byteLength;
          observedSha256 = sha256Hex(bytes);
          if (observedSha256 !== row.artifact_sha256) {
            integrity = "TAMPERED";
            tamperReason = "deliverable_sha256_mismatch";
          }
        }
      } catch {
        integrity = "TAMPERED";
        tamperReason = "deliverable_missing_or_unreadable";
      }
    } else if (isSealed) {
      integrity = "TAMPERED";
      tamperReason = "sealed_deliverable_missing_hash";
    }

    return BotLibraryEntrySchema.parse({
      id: row.deliverable_id,
      botId: row.bot_id,
      category: "files",
      subtype: "deliverable",
      title: row.title,
      integrity,
      expectedSha256: row.artifact_sha256,
      observedSha256,
      byteLength,
      updatedAt: row.updated_at,
      tamperReason,
    });
  }

  query(params: BotLibraryQuery = {}): BotLibraryEntry[] {
    const entries: BotLibraryEntry[] = [];

    if ((!params.category || params.category === "pages") && this.hasTable("bot_pages")) {
      const rows = (params.botId
        ? this.db
            .prepare(
              "SELECT page_id, bot_id, title, visibility, current_version, approved_version, bundle_path, compiled_sha256, updated_at FROM bot_pages WHERE bot_id = ?",
            )
            .all(params.botId)
        : this.db
            .prepare(
              "SELECT page_id, bot_id, title, visibility, current_version, approved_version, bundle_path, compiled_sha256, updated_at FROM bot_pages",
            )
            .all()) as unknown as PageIndexRow[];
      for (const row of rows) {
        entries.push(this.inspectPageEntry(row));
      }
    }

    if ((!params.category || params.category === "files") && this.hasTable("bot_deliverables")) {
      const rows = (params.botId
        ? this.db
            .prepare(
              "SELECT deliverable_id, bot_id, title, state, artifact_sha256, vault_path, byte_length, updated_at FROM bot_deliverables WHERE bot_id = ?",
            )
            .all(params.botId)
        : this.db
            .prepare(
              "SELECT deliverable_id, bot_id, title, state, artifact_sha256, vault_path, byte_length, updated_at FROM bot_deliverables",
            )
            .all()) as unknown as DeliverableIndexRow[];
      for (const row of rows) {
        entries.push(this.inspectDeliverableEntry(row));
      }
    }

    if (!params.category || params.category === "apps") {
      if (this.hasTable("bot_workflows")) {
        const rows = (params.botId
          ? this.db
              .prepare(
                "SELECT workflow_id, bot_id, title, status, definition_sha256, updated_at FROM bot_workflows WHERE bot_id = ?",
              )
              .all(params.botId)
          : this.db
              .prepare(
                "SELECT workflow_id, bot_id, title, status, definition_sha256, updated_at FROM bot_workflows",
              )
              .all()) as unknown as WorkflowIndexRow[];
        for (const row of rows) {
          entries.push(
            BotLibraryEntrySchema.parse({
              id: row.workflow_id,
              botId: row.bot_id,
              category: "apps",
              subtype: "workflow",
              title: row.title,
              integrity: row.status === "owner_approved" ? "SEALED" : "DRAFT",
              expectedSha256: row.definition_sha256,
              observedSha256: row.definition_sha256,
              updatedAt: row.updated_at,
            }),
          );
        }
      }
      if (this.hasTable("bot_playbooks")) {
        const rows = (params.botId
          ? this.db
              .prepare(
                "SELECT playbook_id, bot_id, title, status, definition_sha256, updated_at FROM bot_playbooks WHERE bot_id = ?",
              )
              .all(params.botId)
          : this.db
              .prepare(
                "SELECT playbook_id, bot_id, title, status, definition_sha256, updated_at FROM bot_playbooks",
              )
              .all()) as unknown as PlaybookIndexRow[];
        for (const row of rows) {
          entries.push(
            BotLibraryEntrySchema.parse({
              id: row.playbook_id,
              botId: row.bot_id,
              category: "apps",
              subtype: "playbook",
              title: row.title,
              integrity: row.status === "owner_approved" ? "SEALED" : "DRAFT",
              expectedSha256: row.definition_sha256,
              observedSha256: row.definition_sha256,
              updatedAt: row.updated_at,
            }),
          );
        }
      }
    }

    const needle = params.search?.trim().toLowerCase() ?? "";
    const filtered = entries.filter((entry) => {
      if (params.integrity && entry.integrity !== params.integrity) return false;
      if (
        needle.length > 0 &&
        !entry.title.toLowerCase().includes(needle) &&
        !entry.id.toLowerCase().includes(needle)
      ) {
        return false;
      }
      return true;
    });

    filtered.sort((a, b) =>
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
    return filtered.slice(0, boundedLimit);
  }
}
