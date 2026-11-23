import { randomUUID } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import type { AfDiagnosticDraft } from "@codeden/contracts";

export const MAX_DIAGNOSTIC_DRAFTS = 200;

export interface DiagnosticDraftSink {
  list(): AfDiagnosticDraft[];
  record(draft: AfDiagnosticDraft): { draft: AfDiagnosticDraft; created: boolean };
  clear(): void;
}

export function upsertDiagnosticDraft(
  list: AfDiagnosticDraft[],
  candidate: AfDiagnosticDraft,
  maxDrafts = MAX_DIAGNOSTIC_DRAFTS,
): { draft: AfDiagnosticDraft; created: boolean } {
  const existingIdx = list.findIndex((item) => item.fingerprint === candidate.fingerprint);
  if (existingIdx >= 0) {
    const existing = list[existingIdx];
    if (existing) {
      const updated: AfDiagnosticDraft = {
        ...existing,
        count: existing.count + 1,
        elapsedSinceBoardMs: Math.max(existing.elapsedSinceBoardMs, candidate.elapsedSinceBoardMs),
        uiCardState: candidate.uiCardState,
        coreCardState: candidate.coreCardState,
        coreStage: candidate.coreStage,
      };
      list.splice(existingIdx, 1);
      list.push(updated);
      return { draft: { ...updated }, created: false };
    }
  }
  const stored: AfDiagnosticDraft = { ...candidate };
  list.push(stored);
  while (list.length > maxDrafts) {
    list.shift();
  }
  return { draft: { ...stored }, created: true };
}

export class MemoryDiagnosticDraftStore implements DiagnosticDraftSink {
  private readonly drafts: AfDiagnosticDraft[] = [];

  constructor(private readonly maxDrafts = MAX_DIAGNOSTIC_DRAFTS) {}

  list(): AfDiagnosticDraft[] {
    return this.drafts.map((d) => ({ ...d }));
  }

  record(draft: AfDiagnosticDraft): { draft: AfDiagnosticDraft; created: boolean } {
    return upsertDiagnosticDraft(this.drafts, draft, this.maxDrafts);
  }

  clear(): void {
    this.drafts.length = 0;
  }
}

export class FileDiagnosticDraftStore implements DiagnosticDraftSink {
  private readonly filePath: string;
  private drafts: AfDiagnosticDraft[] | null = null;

  constructor(
    homeDir: string,
    private readonly maxDrafts = MAX_DIAGNOSTIC_DRAFTS,
  ) {
    this.filePath = join(homeDir, "af-diagnostic-drafts.json");
  }

  private ensureLoaded(): AfDiagnosticDraft[] {
    if (this.drafts !== null) return this.drafts;
    if (!existsSync(this.filePath)) {
      this.drafts = [];
      return this.drafts;
    }
    try {
      const parsed = JSON.parse(readFileSync(this.filePath, "utf8")) as unknown;
      this.drafts = Array.isArray(parsed)
        ? (parsed as AfDiagnosticDraft[]).slice(-this.maxDrafts)
        : [];
    } catch {
      this.drafts = [];
    }
    return this.drafts;
  }

  private flush(): void {
    const list = this.ensureLoaded();
    const dir = dirname(this.filePath);
    mkdirSync(dir, { recursive: true });
    const tmp = `${this.filePath}.${process.pid}.${randomUUID().slice(0, 8)}.tmp`;
    writeFileSync(tmp, JSON.stringify(list, null, 2), "utf8");
    renameSync(tmp, this.filePath);
  }

  list(): AfDiagnosticDraft[] {
    return this.ensureLoaded().map((d) => ({ ...d }));
  }

  record(draft: AfDiagnosticDraft): { draft: AfDiagnosticDraft; created: boolean } {
    const list = this.ensureLoaded();
    const result = upsertDiagnosticDraft(list, draft, this.maxDrafts);
    this.flush();
    return result;
  }

  clear(): void {
    this.drafts = [];
    if (existsSync(this.filePath)) {
      this.flush();
    }
  }
}
