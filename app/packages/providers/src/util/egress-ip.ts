export type EgressIpErrorCode = "private_ipv4" | "private_ipv6" | "scoped_ipv6" | "invalid_ip";

export const MAX_EGRESS_IP_BYTES = 128;

export class EgressIpError extends Error {
  readonly code: EgressIpErrorCode;

  constructor(code: EgressIpErrorCode, message: string) {
    super(message);
    this.name = "EgressIpError";
    this.code = code;
  }
}

export interface EgressIpResult {
  readonly ok: true;
  readonly allowed: true;
  readonly address: string;
  readonly family: 4 | 6;
}

function parseIpv4Part(part: string): number | null {
  if (part.length === 0 || part.length > 12) return null;
  if (/^0[xX][0-9a-fA-F]+$/.test(part)) {
    const val = Number.parseInt(part.slice(2), 16);
    return Number.isSafeInteger(val) && val >= 0 && val <= 0xffffffff ? val : null;
  }
  if (/^0[0-7]+$/.test(part)) {
    const val = Number.parseInt(part, 8);
    return Number.isSafeInteger(val) && val >= 0 && val <= 0xffffffff ? val : null;
  }
  if (/^(?:0|[1-9][0-9]*)$/.test(part)) {
    const val = Number.parseInt(part, 10);
    return Number.isSafeInteger(val) && val >= 0 && val <= 0xffffffff ? val : null;
  }
  return null;
}

export function parseIpv4Aton(raw: string): number | null {
  if (raw.length === 0 || raw.includes(":")) return null;
  const parts = raw.split(".");
  if (parts.length < 1 || parts.length > 4) return null;
  const nums: number[] = [];
  for (const part of parts) {
    const parsed = parseIpv4Part(part);
    if (parsed === null) return null;
    nums.push(parsed);
  }
  if (nums.length === 1) {
    const n0 = nums[0];
    return n0 !== undefined && n0 <= 0xffffffff ? n0 >>> 0 : null;
  }
  if (nums.length === 2) {
    const [a, b] = nums as [number, number];
    if (a > 0xff || b > 0xffffff) return null;
    return ((a << 24) | b) >>> 0;
  }
  if (nums.length === 3) {
    const [a, b, c] = nums as [number, number, number];
    if (a > 0xff || b > 0xff || c > 0xffff) return null;
    return ((a << 24) | (b << 16) | c) >>> 0;
  }
  const [a, b, c, d] = nums as [number, number, number, number];
  if (a > 0xff || b > 0xff || c > 0xff || d > 0xff) return null;
  return ((a << 24) | (b << 16) | (c << 8) | d) >>> 0;
}

export function ipv4IntToString(value: number): string {
  return `${(value >>> 24) & 0xff}.${(value >>> 16) & 0xff}.${(value >>> 8) & 0xff}.${value & 0xff}`;
}

export function isLoopbackIpv4Int(ip: number): boolean {
  return ((ip >>> 24) & 0xff) === 127;
}

export function isBlockedIpv4Int(ip: number): boolean {
  const u = ip >>> 0;
  const a = (u >>> 24) & 0xff;
  const b = (u >>> 16) & 0xff;
  const c = (u >>> 8) & 0xff;
  return (
    a === 0 ||
    a === 10 ||
    (a === 100 && b >= 64 && b <= 127) ||
    a === 127 ||
    (a === 169 && b === 254) ||
    (a === 172 && b >= 16 && b <= 31) ||
    (a === 192 && b === 0 && (c === 0 || c === 2)) ||
    (a === 192 && b === 88 && c === 99) ||
    (a === 192 && b === 168) ||
    (a === 198 && (b === 18 || b === 19)) ||
    (a === 198 && b === 51 && c === 100) ||
    (a === 203 && b === 0 && c === 113) ||
    a >= 224
  );
}

export function parseIpv6Bytes(raw: string): Uint8Array | null {
  if (raw.length === 0 || raw.includes("%")) return null;
  const stripped = raw.startsWith("[") && raw.endsWith("]") ? raw.slice(1, -1) : raw;
  if (!stripped.includes(":")) return null;
  const doubleColonParts = stripped.split("::");
  if (doubleColonParts.length > 2) return null;

  const parseSegmentList = (segment: string, allowTrailingIpv4: boolean): number[] | null => {
    if (segment === "") return [];
    const tokens = segment.split(":");
    const words: number[] = [];
    for (let i = 0; i < tokens.length; i += 1) {
      const token = tokens[i];
      if (token === undefined) return null;
      if (allowTrailingIpv4 && i === tokens.length - 1 && token.includes(".")) {
        const ipv4 = parseIpv4Aton(token);
        if (ipv4 === null) return null;
        words.push((ipv4 >>> 16) & 0xffff, ipv4 & 0xffff);
        continue;
      }
      if (!/^[0-9a-fA-F]{1,4}$/.test(token)) return null;
      words.push(Number.parseInt(token, 16));
    }
    return words;
  };

  let words: number[];
  if (doubleColonParts.length === 1) {
    const parsed = parseSegmentList(doubleColonParts[0] ?? "", true);
    if (parsed?.length !== 8) return null;
    words = parsed;
  } else {
    const left = parseSegmentList(doubleColonParts[0] ?? "", false);
    const right = parseSegmentList(doubleColonParts[1] ?? "", true);
    if (!left || !right) return null;
    const missing = 8 - (left.length + right.length);
    if (missing < 1) return null;
    words = [...left, ...new Array<number>(missing).fill(0), ...right];
  }

  const out = new Uint8Array(16);
  for (let i = 0; i < 8; i += 1) {
    const w = words[i] ?? 0;
    out[i * 2] = (w >>> 8) & 0xff;
    out[i * 2 + 1] = w & 0xff;
  }
  return out;
}

function readU32(bytes: Uint8Array, offset: number): number {
  const b0 = bytes[offset] ?? 0;
  const b1 = bytes[offset + 1] ?? 0;
  const b2 = bytes[offset + 2] ?? 0;
  const b3 = bytes[offset + 3] ?? 0;
  return ((b0 << 24) | (b1 << 16) | (b2 << 8) | b3) >>> 0;
}

function bytesPrefixZero(bytes: Uint8Array, count: number): boolean {
  for (let i = 0; i < count; i += 1) {
    if (bytes[i] !== 0) return false;
  }
  return true;
}

export function isLoopbackIpv6Bytes(bytes: Uint8Array): boolean {
  if (bytes.length !== 16) return false;
  if (bytesPrefixZero(bytes, 15) && bytes[15] === 1) return true;
  if (bytesPrefixZero(bytes, 10) && bytes[10] === 0xff && bytes[11] === 0xff) {
    return isLoopbackIpv4Int(readU32(bytes, 12));
  }
  return false;
}

export function isBlockedIpv6Bytes(bytes: Uint8Array): boolean {
  if (bytes.length !== 16) return true;
  const b0 = bytes[0] ?? 0;
  const b1 = bytes[1] ?? 0;
  const b2 = bytes[2] ?? 0;
  const b3 = bytes[3] ?? 0;
  if (bytesPrefixZero(bytes, 12)) return true;
  if (bytesPrefixZero(bytes, 10) && bytes[10] === 0xff && bytes[11] === 0xff) {
    return isBlockedIpv4Int(readU32(bytes, 12));
  }
  if (
    bytesPrefixZero(bytes, 8) &&
    bytes[8] === 0xff &&
    bytes[9] === 0xff &&
    bytes[10] === 0 &&
    bytes[11] === 0
  ) {
    return isBlockedIpv4Int(readU32(bytes, 12));
  }
  return (
    (b0 === 0x00 && b1 === 0x64 && b2 === 0xff && b3 === 0x9b) ||
    (b0 === 0x01 &&
      b1 === 0x00 &&
      bytes.slice(2, 7).every((v) => v === 0) &&
      (bytes[7] === 0x00 || bytes[7] === 0x01)) ||
    (b0 === 0x20 && b1 === 0x01 && b2 === 0x0d && b3 === 0xb8) ||
    (b0 === 0x20 && b1 === 0x01 && b2 === 0x00 && b3 === 0x00) ||
    (b0 === 0x20 &&
      b1 === 0x01 &&
      b2 === 0x00 &&
      b3 === 0x02 &&
      bytes[4] === 0x00 &&
      bytes[5] === 0x00) ||
    (b0 === 0x20 && b1 === 0x01 && b2 === 0x00 && (b3 & 0xf0) === 0x10) ||
    (b0 === 0x20 && b1 === 0x01 && b2 === 0x00 && (b3 & 0xf0) === 0x20) ||
    (b0 === 0x20 && b1 === 0x02) ||
    (b0 === 0x3f && b1 === 0xff && (b2 & 0xf0) === 0x00) ||
    (b0 === 0x5f && b1 === 0x00) ||
    (b0 & 0xfe) === 0xfc ||
    (b0 === 0xfe && (b1 & 0xc0) === 0x80) ||
    (b0 === 0xfe && (b1 & 0xc0) === 0xc0) ||
    b0 === 0xff
  );
}

function trimAscii(raw: string): string {
  return raw.replace(/^[ \t\n\r\f]+|[ \t\n\r\f]+$/g, "");
}

export function checkEgressIp(rawIp: string, allowLoopback = false): EgressIpResult {
  const trimmed = trimAscii(rawIp);
  if (trimmed.length === 0 || Buffer.byteLength(trimmed, "utf8") > MAX_EGRESS_IP_BYTES) {
    throw new EgressIpError("invalid_ip", "invalid egress ip address");
  }
  if (trimmed.includes("%")) {
    throw new EgressIpError("scoped_ipv6", "scoped ipv6 address is blocked");
  }
  if (trimmed.includes(":")) {
    const unbracketed =
      trimmed.startsWith("[") && trimmed.endsWith("]") ? trimmed.slice(1, -1) : trimmed;
    const v6 = parseIpv6Bytes(trimmed);
    if (v6 === null) {
      throw new EgressIpError("invalid_ip", "invalid ipv6 address");
    }
    if (isBlockedIpv6Bytes(v6) && !(allowLoopback && isLoopbackIpv6Bytes(v6))) {
      throw new EgressIpError("private_ipv6", "destination ipv6 blocked by egress policy");
    }
    return {
      ok: true,
      allowed: true,
      address: unbracketed.toLowerCase(),
      family: 6,
    };
  }
  if (trimmed.startsWith("[") || trimmed.endsWith("]")) {
    throw new EgressIpError("invalid_ip", "invalid ipv4 address");
  }
  const v4 = parseIpv4Aton(trimmed);
  if (v4 === null) {
    throw new EgressIpError("invalid_ip", "invalid ipv4 address");
  }
  if (isBlockedIpv4Int(v4) && !(allowLoopback && isLoopbackIpv4Int(v4))) {
    throw new EgressIpError("private_ipv4", "destination ipv4 blocked by egress policy");
  }
  return {
    ok: true,
    allowed: true,
    address: ipv4IntToString(v4),
    family: 4,
  };
}
