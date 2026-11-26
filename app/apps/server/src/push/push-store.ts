import type { DatabaseSync } from "node:sqlite";

export type PushPlatform = "apns" | "fcm";

export interface PushRegistration {
  readonly deviceId: string;
  readonly platform: PushPlatform;
  readonly token: string;
}

const TABLE_SQL = `CREATE TABLE IF NOT EXISTS mobile_push_tokens (
  device_id TEXT PRIMARY KEY,
  platform TEXT NOT NULL CHECK (platform IN ('apns','fcm')),
  token TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
)`;

/** One push token per paired mobile session. The token is a routing handle, not a credential. */
export class PushTokenStore {
  constructor(
    private readonly db: DatabaseSync,
    private readonly now: () => number = Date.now,
  ) {
    this.db.exec(TABLE_SQL);
  }

  upsert(registration: PushRegistration): void {
    const nowMs = this.now();
    this.db
      .prepare(
        `INSERT INTO mobile_push_tokens (device_id, platform, token, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?)
         ON CONFLICT(device_id) DO UPDATE SET
           platform = excluded.platform, token = excluded.token, updated_at = excluded.updated_at`,
      )
      .run(registration.deviceId, registration.platform, registration.token, nowMs, nowMs);
    this.db
      .prepare("DELETE FROM mobile_push_tokens WHERE token = ? AND device_id != ?")
      .run(registration.token, registration.deviceId);
  }

  remove(deviceId: string): boolean {
    return (
      Number(
        this.db.prepare("DELETE FROM mobile_push_tokens WHERE device_id = ?").run(deviceId).changes,
      ) > 0
    );
  }

  removeToken(token: string): void {
    this.db.prepare("DELETE FROM mobile_push_tokens WHERE token = ?").run(token);
  }

  get(deviceId: string): PushRegistration | null {
    const row = this.db
      .prepare("SELECT device_id, platform, token FROM mobile_push_tokens WHERE device_id = ?")
      .get(deviceId) as { device_id: string; platform: PushPlatform; token: string } | undefined;
    return row ? { deviceId: row.device_id, platform: row.platform, token: row.token } : null;
  }

  list(): PushRegistration[] {
    const rows = this.db
      .prepare("SELECT device_id, platform, token FROM mobile_push_tokens ORDER BY created_at")
      .all() as unknown as ReadonlyArray<{
      device_id: string;
      platform: PushPlatform;
      token: string;
    }>;
    return rows.map((row) => ({
      deviceId: row.device_id,
      platform: row.platform,
      token: row.token,
    }));
  }
}
