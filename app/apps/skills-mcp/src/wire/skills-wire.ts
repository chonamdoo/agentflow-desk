import { ProtocolError, ProtocolErrorCode } from "@modelcontextprotocol/server";
import {
  type GetSkillResult,
  type ListSkillsResult,
  SKILLS_EXTENSION_ID,
  type SkillCacheScope,
  type SkillsCapability,
} from "@modelcontextprotocol/server/ext/skills";
import type { AllowlistRegistry, PublishedSkillEntry } from "./allowlist";

export interface SkillsWireOptions {
  readonly pageSize?: number;
  readonly ttlMs?: number;
  readonly cacheScope?: SkillCacheScope;
}

export interface SkillsWireHandlers {
  getCapabilities(): {
    readonly resources: { readonly listChanged: false };
    readonly extensions: { readonly [SKILLS_EXTENSION_ID]: SkillsCapability };
  };
  skillsList(
    params: Record<string, unknown>,
  ): ListSkillsResult & { readonly resultType: "complete" };
  skillsGet(params: Record<string, unknown>): GetSkillResult & { readonly resultType: "complete" };
  resourcesList(params: Record<string, unknown>): {
    readonly resources: PublishedSkillEntry["wireResource"][];
    readonly nextCursor?: string;
  };
  resourcesTemplatesList(params: Record<string, unknown>): {
    readonly resourceTemplates: never[];
  };
  resourcesRead(params: Record<string, unknown>): {
    readonly contents: Array<{
      readonly uri: string;
      readonly mimeType: "text/markdown";
      readonly text: string;
    }>;
  };
}

const CURSOR_PREFIX = "after:";
const DEFAULT_PAGE_SIZE = 50;

function encodeCursor(uri: string): string {
  return Buffer.from(`${CURSOR_PREFIX}${uri}`, "utf8").toString("base64url");
}

function decodeCursor(cursor: string): string | undefined {
  if (cursor.length === 0 || !/^[A-Za-z0-9_-]+$/.test(cursor)) return undefined;
  try {
    const decoded = Buffer.from(cursor, "base64url").toString("utf8");
    if (!decoded.startsWith(CURSOR_PREFIX)) return undefined;
    const roundTrip = Buffer.from(decoded, "utf8").toString("base64url");
    if (roundTrip !== cursor) return undefined;
    return decoded.slice(CURSOR_PREFIX.length);
  } catch (err) {
    void err;
    return undefined;
  }
}

function assertAllowedKeys(
  params: Record<string, unknown>,
  allowedKeys: ReadonlySet<string>,
  method: string,
): void {
  for (const key of Object.keys(params)) {
    if (!allowedKeys.has(key)) {
      throw new ProtocolError(
        ProtocolErrorCode.InvalidParams,
        `Unexpected parameter '${key}' for ${method}`,
      );
    }
  }
}

function readOptionalCursor(params: Record<string, unknown>, method: string): string | undefined {
  assertAllowedKeys(params, new Set(["cursor"]), method);
  if (params.cursor === undefined) return undefined;
  if (typeof params.cursor !== "string") {
    throw new ProtocolError(ProtocolErrorCode.InvalidParams, `Invalid cursor for ${method}`);
  }
  return params.cursor;
}

function readRequiredExactUri(params: Record<string, unknown>, method: string): string {
  assertAllowedKeys(params, new Set(["uri"]), method);
  if (typeof params.uri !== "string" || params.uri.length === 0) {
    throw new ProtocolError(
      ProtocolErrorCode.InvalidParams,
      `Parameter 'uri' must be a non-empty string for ${method}`,
    );
  }
  return params.uri;
}

function paginate<T>(
  items: readonly T[],
  cursor: string | undefined,
  pageSize: number,
  keyOf: (item: T) => string,
): { readonly items: T[]; readonly nextCursor?: string } {
  let start = 0;
  if (cursor !== undefined) {
    const after = decodeCursor(cursor);
    if (after === undefined) {
      throw new ProtocolError(ProtocolErrorCode.InvalidParams, "Invalid cursor");
    }
    start = items.findIndex((item) => keyOf(item) > after);
    if (start === -1) start = items.length;
  }
  const end = Math.min(items.length, start + pageSize);
  const page = items.slice(start, end);
  const last = page.at(-1);
  if (end < items.length && last !== undefined) {
    return { items: page, nextCursor: encodeCursor(keyOf(last)) };
  }
  return { items: page };
}

export function createSkillsWire(
  registry: AllowlistRegistry,
  options: SkillsWireOptions = {},
): SkillsWireHandlers {
  const pageSize = options.pageSize ?? DEFAULT_PAGE_SIZE;
  if (!Number.isSafeInteger(pageSize) || pageSize <= 0) {
    throw new RangeError(`pageSize must be a positive safe integer (got ${String(pageSize)})`);
  }
  const ttlMs = options.ttlMs ?? 0;
  const cacheScope: SkillCacheScope = options.cacheScope ?? "private";

  return {
    getCapabilities() {
      return {
        resources: { listChanged: false },
        extensions: {
          [SKILLS_EXTENSION_ID]: {},
        },
      };
    },

    skillsList(params) {
      const cursor = readOptionalCursor(params, "skills/list");
      const page = paginate(registry.entries, cursor, pageSize, (entry) => entry.skillMdUri);
      return {
        resultType: "complete",
        ttlMs,
        cacheScope,
        skills: page.items.map((entry) => entry.wireSkill),
        ...(page.nextCursor !== undefined ? { nextCursor: page.nextCursor } : {}),
      };
    },

    skillsGet(params) {
      const uri = readRequiredExactUri(params, "skills/get");
      const entry = registry.byUri.get(uri);
      if (!entry) {
        throw new ProtocolError(
          ProtocolErrorCode.InvalidParams,
          `Unknown or unapproved skill URI: ${uri}`,
          { uri },
        );
      }
      return {
        resultType: "complete",
        ttlMs,
        cacheScope,
        skill: entry.wireSkill,
      };
    },

    resourcesList(params) {
      const cursor = readOptionalCursor(params, "resources/list");
      const page = paginate(registry.entries, cursor, pageSize, (entry) => entry.skillMdUri);
      return {
        resources: page.items.map((entry) => entry.wireResource),
        ...(page.nextCursor !== undefined ? { nextCursor: page.nextCursor } : {}),
      };
    },

    resourcesTemplatesList(params) {
      readOptionalCursor(params, "resources/templates/list");
      return { resourceTemplates: [] };
    },

    resourcesRead(params) {
      const uri = readRequiredExactUri(params, "resources/read");
      const entry = registry.byUri.get(uri);
      if (!entry) {
        throw new ProtocolError(ProtocolErrorCode.InvalidParams, `Resource not found: ${uri}`, {
          uri,
        });
      }
      return {
        contents: [
          {
            uri: entry.skillMdUri,
            mimeType: "text/markdown",
            text: entry.rawBytes.toString("utf8"),
          },
        ],
      };
    },
  };
}
