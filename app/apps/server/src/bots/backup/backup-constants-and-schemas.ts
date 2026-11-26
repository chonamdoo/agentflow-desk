import { z } from "zod";

export const ENCRYPTED_BACKUP_SCHEMA_ID = "agentflow.encrypted-backup/1" as const;
export const BOT_RUNTIME_STATE_FILENAME = "bot-runtime-state.json" as const;
export const DESK_SQLITE_FILENAME = "desk.db" as const;
export const CODEDEN_SQLITE_FILENAME = "codeden.db" as const;
export const AGENTFLOW_SQLITE_FILENAME = "agentflow.db" as const;
export const SERVER_LOCK_FILENAME = "server.json" as const;
export const DESK_SERVER_LOCK_FILENAME = "desk.server.lock" as const;
export const MIN_BACKUP_PASSPHRASE_LENGTH = 12;
export const DEFAULT_ENCRYPTED_CHUNK_BYTES = 1024 * 1024;
export const MIN_ENCRYPTED_CHUNK_BYTES = 1024;
export const MAX_ENCRYPTED_CHUNK_BYTES = 16 * 1024 * 1024;
export const MAX_ENCRYPTED_BACKUP_FILES = 4096;
export const MAX_ENCRYPTED_BACKUP_PLAINTEXT_BYTES = 128 * 1024 * 1024;

export const MAGIC_HEADER = Buffer.from("AFBK01\n", "utf8");
export const SQLITE_HEADER_MAGIC = Buffer.from("SQLite format 3\0", "utf8");
export const STREAM_READ_BYTES = 64 * 1024;
export const SCRYPT_N = 32_768;
export const SCRYPT_R = 8;
export const SCRYPT_P = 1;
export const KEY_BYTES = 32;
export const BUNDLE_ID_BYTES = 8;
export const GCM_TAG_BYTES = 16;

export const ROOT_SQLITE_FILENAMES = new Set<string>([
  DESK_SQLITE_FILENAME,
  CODEDEN_SQLITE_FILENAME,
  AGENTFLOW_SQLITE_FILENAME,
]);

export const ALLOWED_BACKUP_ROOT_FILES = new Set([
  DESK_SQLITE_FILENAME,
  CODEDEN_SQLITE_FILENAME,
  AGENTFLOW_SQLITE_FILENAME,
  BOT_RUNTIME_STATE_FILENAME,
  "settings.json",
  "config.json",
]);

export const ALLOWED_BACKUP_ROOT_DIRS = new Set([
  "bots",
  "studios",
  "recipes",
  "deliverables",
  "templates",
  "workspaces",
]);

export const FORBIDDEN_BACKUP_SEGMENTS = new Set([
  ".agent-flow",
  ".git",
  "cookies",
  "cookies-journal",
  "login data",
  "login data for account",
  "web data",
  "local storage",
  "session storage",
  "session_storage",
  "indexeddb",
  "service worker",
  "code cache",
  "gpucache",
  "chromium",
  "browser-profile",
  "browser-profiles",
  "bot-profiles",
  "bot-browser-artifacts",
  "provider-profiles",
  ".host-master.key",
]);

export const SQLITE_SIDECAR_RE = /\.(?:db|sqlite|sqlite3)-(?:wal|shm|journal)$/i;

export const WrappedKeySlotSchema = z
  .object({
    slot: z.enum(["passphrase", "keychain"]),
    ivHex: z.string().regex(/^[0-9a-f]{24}$/),
    tagHex: z.string().regex(/^[0-9a-f]{32}$/),
    ciphertextHex: z.string().regex(/^[0-9a-f]{64}$/),
  })
  .strict();

export const EncryptedBackupHeaderSchema = z
  .object({
    schema: z.literal(ENCRYPTED_BACKUP_SCHEMA_ID),
    bundleId: z.string().regex(/^[0-9a-f]{16}$/),
    chunkSizeBytes: z.number().int().min(MIN_ENCRYPTED_CHUNK_BYTES).max(MAX_ENCRYPTED_CHUNK_BYTES),
    chunkCount: z.number().int().positive().max(1_000_000),
    plaintextBytes: z.number().int().nonnegative().max(MAX_ENCRYPTED_BACKUP_PLAINTEXT_BYTES),
    manifestSha256: z.string().regex(/^[0-9a-f]{64}$/),
    createdAt: z.string().datetime(),
    vaultIncluded: z.boolean(),
    kdf: z
      .object({
        algorithm: z.literal("scrypt"),
        saltHex: z.string().regex(/^[0-9a-f]{32}$/),
        N: z.literal(SCRYPT_N),
        r: z.literal(SCRYPT_R),
        p: z.literal(SCRYPT_P),
      })
      .strict(),
    wrappedKeys: z.array(WrappedKeySlotSchema).min(1).max(2),
  })
  .strict();

export type EncryptedBackupHeader = z.infer<typeof EncryptedBackupHeaderSchema>;

export const InnerManifestEntrySchema = z
  .object({
    relativePath: z.string().min(1).max(260),
    sizeBytes: z.number().int().nonnegative(),
    sha256: z.string().regex(/^[0-9a-f]{64}$/),
  })
  .strict();

export const InnerBackupManifestSchema = z
  .object({
    schema: z.literal(1),
    files: z.array(InnerManifestEntrySchema).max(MAX_ENCRYPTED_BACKUP_FILES),
  })
  .strict();

export type InnerBackupManifest = z.infer<typeof InnerBackupManifestSchema>;

export const RestoreSafetySnapshotSchema = z
  .object({
    bots: z.array(
      z
        .object({
          botId: z.string().min(1),
          policyEpoch: z.number().int().nonnegative(),
        })
        .strict(),
    ),
    approvals: z.array(
      z
        .object({
          approvalId: z.string().min(1),
          status: z.enum(["pending", "consumed", "void"]),
        })
        .strict(),
    ),
    tickets: z.array(
      z
        .object({
          ticketId: z.string().min(1),
          status: z.enum(["pending", "consumed", "void"]),
        })
        .strict(),
    ),
    vaultUses: z.array(
      z
        .object({
          useId: z.string().min(1),
          status: z.enum(["pending", "claimed", "committed", "uncertain", "failed"]),
        })
        .strict(),
    ),
    routines: z.array(
      z
        .object({
          routineId: z.string().min(1),
          status: z.enum(["active", "paused"]),
        })
        .strict(),
    ),
  })
  .strict();

export type RestoreSafetySnapshot = z.infer<typeof RestoreSafetySnapshotSchema>;

export interface CreateEncryptedBackupOptions {
  sourceDir: string;
  outputFilePath: string;
  passphrase: string;
  keychainKey?: Buffer;
  includeVault?: boolean;
  chunkSizeBytes?: number;
  now?: () => Date;
}

export interface CreateEncryptedBackupResult {
  header: EncryptedBackupHeader;
  manifest: InnerBackupManifest;
  bundleBytes: number;
  excludedPaths: readonly string[];
}

export interface SqliteRestoreSanitizationReport {
  sanitizedDeskDb: boolean;
  bumpedBotEpochs: Record<string, number>;
  bumpedRoomEpochs: Record<string, number>;
  voidedApprovals: number;
  voidedTickets: number;
  uncertainVaultUses: number;
  pausedRoutines: number;
  estoppedRuns: number;
  uncertainRunSteps: number;
  cancelledDelegations: number;
  estoppedRooms: number;
  haltedRoomChains: number;
  saturatedGuardLedgers: number;
}

export interface LiveServerLockProof {
  readonly lockPath: string;
}

export interface LiveSafetyStateSnapshot {
  readonly epochs: ReadonlyMap<string, number>;
  readonly estopActive: boolean;
  readonly estopEpoch: number;
}

export interface RestoreEncryptedBackupOptions {
  bundleFilePath: string;
  targetDir: string;
  liveHomeDir?: string;
  liveServerLock?: LiveServerLockProof;
  liveSafetyStateReader?: () => LiveSafetyStateSnapshot;
  passphrase?: string;
  keychainKey?: Buffer;
  livePolicyEpochs?: Readonly<Record<string, number>>;
  liveEstopActive?: boolean;
  liveEstopEpoch?: number;
  postRestoreState?: RestoreSafetySnapshot;
}

export interface RestoreEncryptedBackupResult {
  header: EncryptedBackupHeader;
  manifest: InnerBackupManifest;
  restoredFileCount: number;
  postRestoreState?: RestoreSafetySnapshot;
  sqliteSanitization?: SqliteRestoreSanitizationReport;
}
