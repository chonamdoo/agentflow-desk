import { randomBytes } from "node:crypto";
import {
  chmodSync,
  closeSync,
  constants,
  fchmodSync,
  fsyncSync,
  lstatSync,
  mkdirSync,
  openSync,
  readFileSync,
  renameSync,
  statSync,
  unlinkSync,
  writeFileSync,
} from "node:fs";
import { dirname } from "node:path";
import { z } from "zod";
import {
  ChannelGatewayError,
  ChannelProviderSchema,
  ChannelScopeSchema,
  type PairedChannelRecord,
  PROJECT_ID_RE,
  SENDER_ID_RE,
} from "./channel-types";

interface StoredPairingFile {
  readonly version: 1;
  readonly records: readonly PairedChannelRecord[];
}

const FiniteIsoTimestampSchema = z
  .string()
  .min(1)
  .refine((value) => Number.isFinite(Date.parse(value)), {
    message: "Invalid ISO timestamp",
  });

const SafeProjectIdSchema = z
  .string()
  .regex(PROJECT_ID_RE)
  .refine((value) => !value.includes(".."), {
    message: "Project identifier must not contain path traversal segments",
  });

const StoredRecordSchema = z
  .object({
    id: z.string().min(1),
    provider: ChannelProviderSchema,
    senderId: z.string().regex(SENDER_ID_RE),
    displayName: z.string().min(1).max(128),
    provenance: z.string().startsWith("channel:"),
    scopes: z.array(ChannelScopeSchema).min(1),
    allowedProjects: z.array(SafeProjectIdSchema).min(1).optional(),
    isOwner: z.boolean().optional().default(false),
    tokenHash: z.string().regex(/^[0-9a-f]{64}$/),
    createdAt: FiniteIsoTimestampSchema,
    expiresAt: FiniteIsoTimestampSchema,
    revokedAt: FiniteIsoTimestampSchema.nullable(),
  })
  .refine((item) => item.provenance === `channel:${item.provider}`, {
    message: "Stored channel provenance does not match provider",
  });

const StoredFileSchema = z.object({
  version: z.literal(1),
  records: z.array(StoredRecordSchema),
});

function tightenDirectoryModeIfOwned(dirPath: string): void {
  if (typeof process.getuid !== "function") return;
  const info = statSync(dirPath);
  if (info.uid === process.getuid() && (info.mode & 0o077) !== 0) {
    chmodSync(dirPath, 0o700);
  }
}

function fsyncDirectoryBestEffort(dirPath: string): void {
  let dirFd: number | null = null;
  try {
    dirFd = openSync(dirPath, constants.O_RDONLY);
    fsyncSync(dirFd);
  } catch (err) {
    const code = (err as NodeJS.ErrnoException).code;
    if (code !== "EINVAL" && code !== "EBADF" && code !== "EISDIR" && code !== "EPERM") {
      throw err;
    }
  } finally {
    if (dirFd !== null) {
      closeSync(dirFd);
    }
  }
}

export function loadPairingRecordsFromDisk(path: string): readonly PairedChannelRecord[] {
  let info: ReturnType<typeof lstatSync>;
  try {
    info = lstatSync(path);
  } catch (err) {
    if ((err as NodeJS.ErrnoException).code === "ENOENT") return [];
    throw err;
  }
  if (info.isSymbolicLink() || !info.isFile()) {
    throw new ChannelGatewayError(
      403,
      "insecure_pairing_store",
      "Channel pairing store path must be a regular non-symlink file",
    );
  }
  if (typeof process.getuid === "function" && info.uid !== process.getuid()) {
    throw new ChannelGatewayError(
      403,
      "insecure_pairing_store",
      "Channel pairing store file must be owned by the current user",
    );
  }
  if ((info.mode & 0o077) !== 0) {
    throw new ChannelGatewayError(
      403,
      "insecure_pairing_store",
      "Channel pairing store file permissions must not allow group or world access",
    );
  }

  const raw = readFileSync(path, "utf8");
  const parsed = StoredFileSchema.parse(JSON.parse(raw));
  return parsed.records.map((item) =>
    Object.freeze({
      ...item,
      provenance: `channel:${item.provider}`,
      scopes: Object.freeze([...item.scopes]),
      ...(item.allowedProjects
        ? { allowedProjects: Object.freeze([...item.allowedProjects]) }
        : {}),
    }),
  );
}

export function persistPairingRecordsToDisk(
  filePath: string,
  records: readonly PairedChannelRecord[],
): void {
  const parentDir = dirname(filePath);
  mkdirSync(parentDir, { recursive: true, mode: 0o700 });
  tightenDirectoryModeIfOwned(parentDir);
  const payload: StoredPairingFile = {
    version: 1,
    records,
  };
  const tmpPath = `${filePath}.tmp.${process.pid}.${randomBytes(8).toString("hex")}`;
  const openFlags =
    constants.O_WRONLY | constants.O_CREAT | constants.O_EXCL | (constants.O_NOFOLLOW ?? 0);
  let fd: number | null = null;
  try {
    fd = openSync(tmpPath, openFlags, 0o600);
    fchmodSync(fd, 0o600);
    writeFileSync(fd, `${JSON.stringify(payload, null, 2)}\n`, "utf8");
    fsyncSync(fd);
    closeSync(fd);
    fd = null;
    renameSync(tmpPath, filePath);
    fsyncDirectoryBestEffort(parentDir);
  } catch (err) {
    if (fd !== null) {
      try {
        closeSync(fd);
      } catch (closeErr) {
        if ((closeErr as NodeJS.ErrnoException).code !== "EBADF") throw closeErr;
      }
    }
    try {
      unlinkSync(tmpPath);
    } catch (unlinkErr) {
      if ((unlinkErr as NodeJS.ErrnoException).code !== "ENOENT") throw unlinkErr;
    }
    throw err;
  }
}
