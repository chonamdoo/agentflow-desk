import { randomUUID } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import { type BotExecHost, BotExecHostSchema } from "@codeden/contracts";
import { bootstrapBotSchemaIfMissing } from "../core/ddl-bootstrap";

export const DEFAULT_LOCAL_EXEC_HOST: BotExecHost = Object.freeze({
  hostId: "local",
  kind: "local",
  label: "로컬 Mac (macOS)",
  address: null,
  state: "ready",
  selectable: true,
});

function hasExecHostsTable(db: DatabaseSync): boolean {
  return Boolean(
    db
      .prepare(
        "SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = 'bot_exec_hosts'",
      )
      .get(),
  );
}

export function ensureBotExecHostsSchema(db: DatabaseSync): void {
  bootstrapBotSchemaIfMissing(db, ["bot_exec_hosts"], (database) => {
    database.exec(`
      CREATE TABLE IF NOT EXISTS bot_exec_hosts (
        host_id TEXT PRIMARY KEY,
        kind TEXT NOT NULL CHECK (kind IN ('local', 'ssh', 'remote_agentflow')),
        label TEXT NOT NULL,
        address TEXT,
        state TEXT NOT NULL CHECK (state IN ('ready', 'server_required', 'unreachable')),
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL
      );
    `);
  });
}

export function listExecHosts(db?: DatabaseSync): BotExecHost[] {
  const hosts: BotExecHost[] = [DEFAULT_LOCAL_EXEC_HOST];
  if (!db || !hasExecHostsTable(db)) {
    return hosts;
  }
  const rows = db
    .prepare(
      "SELECT host_id, kind, label, address, state FROM bot_exec_hosts ORDER BY created_at ASC, host_id ASC LIMIT 64",
    )
    .all() as Array<{
    readonly host_id: string;
    readonly kind: "local" | "ssh" | "remote_agentflow";
    readonly label: string;
    readonly address: string | null;
    readonly state: "ready" | "server_required" | "unreachable";
  }>;
  for (const row of rows) {
    if (row.host_id === "local") continue;
    hosts.push(
      BotExecHostSchema.parse({
        hostId: row.host_id,
        kind: row.kind,
        label: row.label,
        address: row.address,
        state: row.state,
        selectable: row.kind === "local" && row.state === "ready",
      }),
    );
  }
  return hosts;
}

export function registerRemoteExecHost(
  db: DatabaseSync,
  input: {
    readonly kind: "ssh" | "remote_agentflow";
    readonly label: string;
    readonly address: string;
    readonly nowMs?: number;
  },
): BotExecHost {
  if (!hasExecHostsTable(db)) {
    ensureBotExecHostsSchema(db);
  }
  const nowMs = input.nowMs ?? Date.now();
  const hostId = `host_${randomUUID().replaceAll("-", "").slice(0, 12)}`;
  const sanitizedAddress = input.address.trim().slice(0, 512);
  const sanitizedLabel = input.label.trim().slice(0, 120);
  db.prepare(
    `INSERT INTO bot_exec_hosts (host_id, kind, label, address, state, created_at, updated_at)
     VALUES (?, ?, ?, ?, 'server_required', ?, ?)`,
  ).run(hostId, input.kind, sanitizedLabel, sanitizedAddress, nowMs, nowMs);

  return BotExecHostSchema.parse({
    hostId,
    kind: input.kind,
    label: sanitizedLabel,
    address: sanitizedAddress,
    state: "server_required",
    selectable: false,
  });
}

export function validateSelectableExecHost(
  db: DatabaseSync | undefined,
  hostId: string,
):
  | { readonly ok: true; readonly host: BotExecHost }
  | { readonly ok: false; readonly code: "host_unavailable" } {
  const normalized = hostId.trim();
  if (normalized === "local" || normalized === "local-mac") {
    return { ok: true, host: DEFAULT_LOCAL_EXEC_HOST };
  }
  const hosts = listExecHosts(db);
  const match = hosts.find((h) => h.hostId === normalized);
  if (!match?.selectable) {
    return { ok: false, code: "host_unavailable" };
  }
  return { ok: true, host: match };
}
