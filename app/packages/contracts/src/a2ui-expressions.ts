import { z } from "zod";

export const A2UI_MAX_EXPR_DEPTH = 8 as const;

export const A2UI_ALLOWED_EXPRESSION_FUNCTIONS =
  "formatString formatNumber formatCurrency formatDate upper lower trim pluralize required length regex email numeric and or not eq neq gt gte lt lte if".split(
    " ",
  ) as unknown as readonly [string, ...string[]];

export type A2UiExpressionFunctionName = string;
export type A2UiExpressionErrorCode =
  | "unregistered_function"
  | "invalid_args"
  | "unsafe_path"
  | "depth_exceeded"
  | "size_limit_exceeded"
  | "invalid_expression";
export type A2UiExpressionResult =
  | { readonly ok: true; readonly value: unknown }
  | { readonly ok: false; readonly code: A2UiExpressionErrorCode; readonly message: string };
export type A2UiCallExpression = {
  readonly "@call": A2UiExpressionFunctionName;
  readonly args?: Readonly<Record<string, unknown>>;
};
export type A2UiCheckRule = { readonly condition: unknown; readonly message: unknown };
export type A2UiCheckFailure = { readonly message: string };
export type A2UiChecksEvaluationResult =
  | { readonly ok: true; readonly valid: boolean; readonly failures: readonly A2UiCheckFailure[] }
  | { readonly ok: false; readonly code: A2UiExpressionErrorCode; readonly message: string };

class ExprErr extends Error {
  constructor(
    readonly code: A2UiExpressionErrorCode,
    msg: string = code,
  ) {
    super(msg);
  }
}

const ALLOWED = new Set<string>(A2UI_ALLOWED_EXPRESSION_FUNCTIONS);
const UNSAFE = new Set(["__proto__", "constructor", "prototype"]);
const VALUE_ONLY = new Set(["upper", "lower", "trim", "required", "email", "not"]);
const DATE_RE =
  /^(\d{4})-(\d{2})-(\d{2})(?:[T ](\d{2}):(\d{2})(?::(\d{2})(?:\.\d{1,9})?)?(Z|z|[+-]\d{2}:\d{2})?)?$/;
const EMAIL_RE =
  /^[A-Za-z0-9.!#$%&'*+/=?^_`{|}~-]{1,64}@[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?(?:\.[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?)*\.[A-Za-z]{2,}$/;
const FN_KEYS: Record<string, string> = {
  formatNumber: "value decimals grouping",
  formatCurrency: "value currency decimals grouping",
  formatDate: "value format",
  pluralize: "count zero one other",
  length: "value min max",
  regex: "value pattern",
  numeric: "value min max integer",
  and: "values",
  or: "values",
  if: "condition then else",
};
const CUR_PRE: Record<string, string> = { USD: "$", KRW: "₩", EUR: "€", GBP: "£", JPY: "¥" };
const D_ISO = "yyyy-MM-dd";
const D_DT = "yyyy-MM-dd HH:mm";
const DATE_FMT: Record<string, string> = {
  date: D_ISO,
  short: D_ISO,
  datetime: D_DT,
  medium: D_DT,
  iso: "yyyy-MM-ddTHH:mm:ssZ",
  time: "HH:mm",
};

const isObj = (v: unknown): v is Record<string, unknown> =>
  typeof v === "object" && v !== null && !Array.isArray(v);
const hasUnsafe = (r: Record<string, unknown>) => Object.keys(r).some((k) => UNSAFE.has(k));
const cLen = (s: string) => Array.from(s).length;
function req(c: unknown, code: A2UiExpressionErrorCode = "invalid_args"): asserts c {
  if (!c) throw new ExprErr(code);
}
function asBool(v: unknown): boolean {
  req(typeof v === "boolean");
  return v;
}
function toNum(v: unknown): number | undefined {
  if (typeof v === "number") return Number.isFinite(v) ? (Object.is(v, -0) ? 0 : v) : undefined;
  const s = typeof v === "string" ? v.trim() : "";
  const n = /^[+-]?(?:\d+(?:\.\d+)?|\.\d+)(?:[eE][+-]?\d+)?$/.test(s) ? Number(s) : Number.NaN;
  return Number.isFinite(n) ? (Object.is(n, -0) ? 0 : n) : undefined;
}
function asNum(v: unknown): number {
  const n = toNum(v);
  req(n !== undefined);
  return n;
}
function optInt(raw: Record<string, unknown>, ev: Record<string, unknown>, k: string, max: number) {
  if (!Object.hasOwn(raw, k)) return undefined;
  const v = ev[k];
  req(typeof v === "number" && Number.isInteger(v) && v >= 0 && v <= max);
  return v;
}

function decodePtr(p: string): string[] | null {
  if (p.length > 256 || !/^(?:\/(?:[^~/]|~[01])*)*$/.test(p)) return null;
  if (!p) return [];
  const segs = p
    .slice(1)
    .split("/")
    .map((s) => s.replace(/~1/g, "/").replace(/~0/g, "~"));
  return segs.some((s) => UNSAFE.has(s)) ? null : segs;
}
function resolvePtr(dm: unknown, p: string): unknown {
  return decodePtr(p)?.reduce<unknown>((cur, s) => {
    if (cur === null || typeof cur !== "object") return undefined;
    if (Array.isArray(cur)) return /^(?:0|[1-9][0-9]*)$/.test(s) ? cur[Number(s)] : undefined;
    return Object.hasOwn(cur, s) ? (cur as Record<string, unknown>)[s] : undefined;
  }, dm);
}
export function isA2UiCallExpression(v: unknown): v is A2UiCallExpression {
  return isObj(v) && Object.hasOwn(v, "@call") && validateA2UiExpressionAst(v, 0).ok;
}
export const A2UiCallExpressionSchema: z.ZodType<A2UiCallExpression> = z.lazy(() =>
  z
    .object({
      "@call": z.enum(A2UI_ALLOWED_EXPRESSION_FUNCTIONS),
      args: z.record(z.string(), z.unknown()).optional(),
    })
    .strict()
    .superRefine((val, ctx) => {
      const r = validateA2UiExpressionAst(val, 0);
      if (!r.ok) ctx.addIssue({ code: "custom", message: r.message });
    }),
);
export function canonicalNumberString(n: number): string {
  if (!Number.isFinite(n)) return "";
  if (Object.is(n, -0) || n === 0) return "0";
  if (Number.isInteger(n) && Math.abs(n) < 9007199254740992) return String(Math.trunc(n));
  const raw = String(n);
  return raw.includes("e-") && Math.abs(n) >= 1e-18 ? n.toFixed(20).replace(/\.?0+$/, "") : raw;
}
function canonJson(v: unknown): unknown {
  if (v === null || v === undefined) return null;
  if (typeof v === "boolean" || typeof v === "string") return v;
  if (typeof v === "number") return Number.isFinite(v) ? (Object.is(v, -0) ? 0 : v) : null;
  if (Array.isArray(v)) return v.map(canonJson);
  if (!isObj(v)) return null;
  const out: Record<string, unknown> = {};
  for (const k of Object.keys(v).sort()) if (v[k] !== undefined) out[k] = canonJson(v[k]);
  return out;
}
export function coerceA2UiString(v: unknown): string {
  if (v === null || v === undefined) return "";
  if (typeof v === "string") return v;
  if (typeof v === "number") return canonicalNumberString(v);
  if (typeof v === "boolean") return v ? "true" : "false";
  return JSON.stringify(canonJson(v));
}
function formatDecimal(val: number, dec: number | undefined, grp: boolean): string {
  const raw =
    dec !== undefined
      ? BigInt(Math.floor(Math.abs(val) * 10 ** dec + 0.5))
          .toString()
          .padStart(dec + 1, "0")
      : canonicalNumberString(Math.abs(val));
  const cut = dec !== undefined ? raw.length - dec : raw.indexOf(".");
  const ip = cut < 0 ? raw : raw.slice(0, cut);
  const fp = cut < 0 ? "" : raw.slice(dec !== undefined ? cut : cut + 1);
  const zero = /^0+$/.test(ip) && (!fp || /^0+$/.test(fp));
  const gi = grp && ip.length > 3 ? ip.replace(/\B(?=(\d{3})+(?!\d))/g, ",") : ip;
  return `${val < 0 && !zero ? "-" : ""}${fp ? `${gi}.${fp}` : gi}`;
}
function parseUtcDate(v: unknown): Date | null {
  if (typeof v === "number") {
    return Number.isFinite(v) && v >= -62135596800000 && v <= 253402300799999
      ? new Date(Math.floor(v / 1000) * 1000)
      : null;
  }
  const s = typeof v === "string" ? v.trim() : "";
  const m = s.length > 0 && s.length <= 64 ? DATE_RE.exec(s) : null;
  if (!m) return null;
  const [y, mo, da, h, mi, sc] = [
    Number(m[1]),
    Number(m[2]),
    Number(m[3]),
    +(m[4] ?? 0),
    +(m[5] ?? 0),
    +(m[6] ?? 0),
  ];
  if (y < 1 || y > 9999 || mo < 1 || mo > 12 || h > 23 || mi > 59 || sc > 59) return null;
  const d = new Date(0);
  d.setUTCFullYear(y, mo - 1, da);
  d.setUTCHours(h, mi, sc, 0);
  const ms = d.getTime();
  if (d.getUTCFullYear() !== y || d.getUTCMonth() !== mo - 1 || d.getUTCDate() !== da) return null;
  const tz = m[7];
  if (!tz || tz === "Z" || tz === "z") return d;
  const [th, tm] = [Number(tz.slice(1, 3)), Number(tz.slice(4, 6))];
  const sh =
    th <= 23 && tm <= 59
      ? new Date(ms - (tz[0] === "-" ? -1 : 1) * (th * 3600 + tm * 60) * 1000)
      : null;
  return sh && sh.getUTCFullYear() >= 1 && sh.getUTCFullYear() <= 9999 ? sh : null;
}
function safeRegexOk(pat: string): boolean {
  let ok = true;
  let norm = pat.replace(
    /\\(.)|\[(\^?)((?:\\.|[^\]\\])*)\]/g,
    (_, e?: string, _n?: string, c?: string) => {
      if (e !== undefined ? e >= "1" && e <= "9" : !c || /(?:^|[^\\])(?:\\\\)*\\[1-9]/.test(c))
        ok = false;
      return "a";
    },
  );
  if (!ok || norm.includes("\\") || norm.includes("[") || /\(\?(?!:)/.test(norm)) return false;
  norm = norm
    .replace(/\(\?:/g, "(")
    .replace(/\{(\d+)(?:,(\d*))?\}/g, (_, a: string, b?: string) => {
      const lo = Number(a);
      const hi = b === undefined ? lo : b === "" ? null : Number(b);
      if (lo > 64 || (hi !== null && (hi > 64 || hi < lo))) ok = false;
      return hi === null || hi > 1 ? "*" : "?";
    });
  if (!ok || norm.includes("{") || /(?:^|[(|^$?*+])[?*+]/.test(norm)) return false;
  const gq = [false];
  let risk = false;
  for (const ch of norm) {
    if (ch === "(") {
      gq.push(false);
      risk = false;
    } else if (ch === ")") {
      if (gq.length <= 1) return false;
      risk = gq.pop() === true;
      if (risk) gq[gq.length - 1] = true;
    } else if (ch === "*" || ch === "+") {
      if (risk) return false;
      gq[gq.length - 1] = true;
      risk = false;
    } else {
      if (ch === "|" || ch === "?") gq[gq.length - 1] = true;
      risk = false;
    }
  }
  return gq.length === 1;
}
function scanFmt(tpl: string, resolveVar?: (e: string) => string): string {
  req(cLen(tpl) <= 4096, "size_limit_exceeded");
  let cnt = 0;
  const out = tpl.replace(/\\\$\{|\$\{([^}]*)\}|\$\{/g, (m, raw?: string) => {
    if (m === "\\${") return "${";
    req(raw !== undefined);
    req(++cnt <= 64, "size_limit_exceeded");
    const expr = raw.trim();
    req(expr.length > 0);
    if (expr.startsWith("/")) req(decodePtr(expr) !== null, "unsafe_path");
    else if (/^[A-Za-z_][A-Za-z0-9_]*$/.test(expr)) req(!UNSAFE.has(expr), "unsafe_path");
    else req(false);
    return resolveVar ? resolveVar(expr) : "";
  });
  req(!resolveVar || cLen(out) <= 4096, "size_limit_exceeded");
  return out;
}
function checkAst(v: unknown, d: number, cd: number): void {
  req(d <= A2UI_MAX_EXPR_DEPTH && cd <= 32, "depth_exceeded");
  if (v === null || v === undefined || typeof v === "boolean" || typeof v === "string") return;
  if (typeof v === "number") {
    req(Number.isFinite(v));
    return;
  }
  if (Array.isArray(v)) {
    req(v.length <= 32, "size_limit_exceeded");
    for (const it of v) checkAst(it, d, cd + 1);
    return;
  }
  req(isObj(v), "invalid_expression");
  req(!hasUnsafe(v), "unsafe_path");
  const [hp, hc] = [Object.hasOwn(v, "@path"), Object.hasOwn(v, "@call")];
  req(!(hp && hc), "invalid_expression");
  if (hp) {
    req(Object.keys(v).length === 1, "invalid_expression");
    req(typeof v["@path"] === "string" && decodePtr(v["@path"]) !== null, "unsafe_path");
    return;
  }
  if (!hc) {
    for (const k of Object.keys(v)) checkAst(v[k], d, cd + 1);
    return;
  }
  req(d < A2UI_MAX_EXPR_DEPTH, "depth_exceeded");
  req(Object.keys(v).every((k) => k === "@call" || k === "args"));
  const fn = v["@call"];
  req(typeof fn === "string" && ALLOWED.has(fn), "unregistered_function");
  if (!Object.hasOwn(v, "args")) return;
  req(isObj(v.args));
  req(!hasUnsafe(v.args), "unsafe_path");
  const ks = Object.keys(v.args);
  req(ks.length <= 32, "size_limit_exceeded");
  if (fn === "formatString" && typeof v.args.value === "string") scanFmt(v.args.value);
  for (const k of ks) checkAst(v.args[k], d + 1, cd + 1);
}
function evalNode(node: unknown, dm: Readonly<Record<string, unknown>>, d: number): unknown {
  req(d <= A2UI_MAX_EXPR_DEPTH, "depth_exceeded");
  if (typeof node === "number") {
    req(Number.isFinite(node));
    return Object.is(node, -0) ? 0 : node;
  }
  if (!isObj(node)) return node;
  if (Object.hasOwn(node, "@path")) return resolvePtr(dm, node["@path"] as string);
  if (!Object.hasOwn(node, "@call")) return node;
  const fn = node["@call"] as string;
  const raw = (node.args ?? {}) as Record<string, unknown>;
  const nxt = d + 1;
  const allow = VALUE_ONLY.has(fn) ? ["value"] : FN_KEYS[fn]?.split(" ");
  req(!allow || Object.keys(raw).every((k) => allow.includes(k)));
  if (fn === "if") {
    req(Object.hasOwn(raw, "condition") && Object.hasOwn(raw, "then"));
    return asBool(evalNode(raw.condition, dm, nxt))
      ? evalNode(raw.then, dm, nxt)
      : Object.hasOwn(raw, "else")
        ? evalNode(raw.else, dm, nxt)
        : null;
  }
  if (fn === "and" || fn === "or") {
    req(Array.isArray(raw.values) && raw.values.length > 0);
    let acc = fn === "and";
    for (const it of raw.values) {
      const b = asBool(evalNode(it, dm, nxt));
      acc = fn === "and" ? acc && b : acc || b;
    }
    return acc;
  }
  if (fn === "not") {
    req(Object.hasOwn(raw, "value"));
    return !asBool(evalNode(raw.value, dm, nxt));
  }
  if (fn === "eq" || fn === "neq" || fn === "gt" || fn === "gte" || fn === "lt" || fn === "lte") {
    const ks = Object.keys(raw);
    const pair =
      ks.length === 2 && Object.hasOwn(raw, "a") && Object.hasOwn(raw, "b")
        ? [raw.a, raw.b]
        : ks.length === 2 && Object.hasOwn(raw, "left") && Object.hasOwn(raw, "right")
          ? [raw.left, raw.right]
          : null;
    req(pair !== null);
    const [av, bv] = [evalNode(pair[0], dm, nxt), evalNode(pair[1], dm, nxt)];
    if (fn === "eq" || fn === "neq")
      return (fn === "eq") === (JSON.stringify(canonJson(av)) === JSON.stringify(canonJson(bv)));
    const [an, bn] = [asNum(av), asNum(bv)];
    return fn === "gt" ? an > bn : fn === "gte" ? an >= bn : fn === "lt" ? an < bn : an <= bn;
  }
  const ev: Record<string, unknown> = {};
  for (const k of Object.keys(raw)) ev[k] = evalNode(raw[k], dm, nxt);
  switch (fn) {
    case "formatString":
      req(Object.hasOwn(raw, "value"));
      return scanFmt(coerceA2UiString(ev.value), (e) =>
        e.startsWith("/")
          ? coerceA2UiString(resolvePtr(dm, e))
          : e !== "value" && Object.hasOwn(ev, e)
            ? coerceA2UiString(ev[e])
            : "",
      );
    case "formatNumber":
    case "formatCurrency": {
      const num = asNum(ev.value);
      req(Math.abs(num) <= 1e15, "size_limit_exceeded");
      const grp = Object.hasOwn(raw, "grouping") ? asBool(ev.grouping) : true;
      if (fn === "formatNumber") return formatDecimal(num, optInt(raw, ev, "decimals", 10), grp);
      req(typeof ev.currency === "string" && /^[A-Z]{3}$/.test(ev.currency));
      const dec =
        optInt(raw, ev, "decimals", 6) ?? (ev.currency === "KRW" || ev.currency === "JPY" ? 0 : 2);
      const fmt = formatDecimal(num, dec, grp);
      const pre = CUR_PRE[ev.currency] ?? `${ev.currency} `;
      return fmt.startsWith("-") ? `-${pre}${fmt.slice(1)}` : `${pre}${fmt}`;
    }
    case "formatDate": {
      const dt = parseUtcDate(ev.value);
      req(dt !== null);
      const fmt = Object.hasOwn(raw, "format") ? ev.format : "yyyy-MM-dd";
      req(typeof fmt === "string");
      req(cLen(fmt) <= 64, "size_limit_exceeded");
      const p = (n: number, w = 2) => String(n).padStart(w, "0");
      const tk: Record<string, string> = {
        yyyy: p(dt.getUTCFullYear(), 4),
        MM: p(dt.getUTCMonth() + 1),
        dd: p(dt.getUTCDate()),
        HH: p(dt.getUTCHours()),
        mm: p(dt.getUTCMinutes()),
        ss: p(dt.getUTCSeconds()),
      };
      return (DATE_FMT[fmt] ?? fmt).replace(/yyyy|MM|dd|HH|mm|ss/g, (t) => tk[t] ?? t);
    }
    case "upper":
    case "lower":
    case "trim": {
      req(Object.hasOwn(raw, "value"));
      const s = coerceA2UiString(ev.value);
      req(cLen(s) <= 4096, "size_limit_exceeded");
      return fn === "upper" ? s.toUpperCase() : fn === "lower" ? s.toLowerCase() : s.trim();
    }
    case "pluralize": {
      const count = asNum(ev.count);
      const okOpt = (k: string) => !Object.hasOwn(raw, k) || typeof ev[k] === "string";
      req(typeof ev.other === "string" && okOpt("zero") && okOpt("one"));
      const sel =
        count === 0 && typeof ev.zero === "string"
          ? ev.zero
          : count === 1 && typeof ev.one === "string"
            ? ev.one
            : ev.other;
      const out = sel.replaceAll("{count}", canonicalNumberString(count));
      req(cLen(out) <= 4096, "size_limit_exceeded");
      return out;
    }
    case "required": {
      req(Object.hasOwn(raw, "value"));
      const v = ev.value;
      if (typeof v === "string") return v.trim().length > 0;
      if (typeof v === "boolean") return v;
      if (typeof v === "number") return Number.isFinite(v);
      return Array.isArray(v) ? v.length > 0 : isObj(v) && Object.keys(v).length > 0;
    }
    case "length": {
      req(Object.hasOwn(raw, "value"));
      const min = optInt(raw, ev, "min", Number.MAX_SAFE_INTEGER);
      const max = optInt(raw, ev, "max", Number.MAX_SAFE_INTEGER);
      req(
        (min !== undefined || max !== undefined) &&
          (min === undefined || max === undefined || min <= max),
      );
      const v = ev.value;
      const len =
        v === null || v === undefined
          ? 0
          : typeof v === "string"
            ? cLen(v)
            : Array.isArray(v)
              ? v.length
              : -1;
      req(len >= 0);
      return (min === undefined || len >= min) && (max === undefined || len <= max);
    }
    case "regex": {
      req(Object.hasOwn(raw, "value") && typeof ev.pattern === "string");
      const [input, pLen] = [coerceA2UiString(ev.value), cLen(ev.pattern)];
      req(pLen > 0);
      req(pLen <= 128 && cLen(input) <= 512, "size_limit_exceeded");
      req(safeRegexOk(ev.pattern));
      try {
        return new RegExp(ev.pattern).test(input);
      } catch {
        throw new ExprErr("invalid_args");
      }
    }
    case "email": {
      req(Object.hasOwn(raw, "value"));
      const rawS = coerceA2UiString(ev.value);
      req(cLen(rawS) <= 4096, "size_limit_exceeded");
      const s = rawS.trim();
      const loc = s.slice(0, Math.max(0, s.indexOf("@")));
      return (
        s.length <= 254 &&
        EMAIL_RE.test(s) &&
        !loc.startsWith(".") &&
        !loc.endsWith(".") &&
        !loc.includes("..")
      );
    }
    case "numeric": {
      req(Object.hasOwn(raw, "value"));
      const min = Object.hasOwn(raw, "min") ? ev.min : undefined;
      const max = Object.hasOwn(raw, "max") ? ev.max : undefined;
      const okF = (x: unknown): x is number | undefined =>
        x === undefined || (typeof x === "number" && Number.isFinite(x));
      req(okF(min) && okF(max) && (min === undefined || max === undefined || min <= max));
      const reqInt = Object.hasOwn(raw, "integer") ? asBool(ev.integer) : false;
      const num = toNum(ev.value);
      return (
        num !== undefined &&
        (!reqInt || Number.isInteger(num)) &&
        (min === undefined || num >= min) &&
        (max === undefined || num <= max)
      );
    }
    default:
      throw new ExprErr("unregistered_function");
  }
}
function runExpr<T>(
  fn: () => T,
): { ok: true; value: T } | { ok: false; code: A2UiExpressionErrorCode; message: string } {
  try {
    return { ok: true, value: fn() };
  } catch (e) {
    return e instanceof ExprErr
      ? { ok: false, code: e.code, message: e.message }
      : { ok: false, code: "invalid_expression", message: String(e) };
  }
}
const runChecked = (v: unknown, dm?: Readonly<Record<string, unknown>>, d = 0, cd = 0) =>
  runExpr(() => {
    checkAst(v, d, cd);
    return dm ? evalNode(v, dm, 0) : true;
  });
export const validateA2UiExpressionAst = (v: unknown, d = 0, cd = 0) =>
  runChecked(v, undefined, d, cd);
export const evaluateA2UiExpression = (bound: unknown, dm: Readonly<Record<string, unknown>>) =>
  runChecked(bound, dm);
export function evaluateA2UiChecks(
  rawChecks: unknown,
  dm: Readonly<Record<string, unknown>>,
  sanitize?: (raw: string) => string,
): A2UiChecksEvaluationResult {
  const res = runExpr(() => {
    if (rawChecks === undefined) return [] as A2UiCheckFailure[];
    req(Array.isArray(rawChecks));
    req(rawChecks.length <= 32, "size_limit_exceeded");
    const out: A2UiCheckFailure[] = [];
    for (const e of rawChecks) {
      req(isObj(e));
      req(!hasUnsafe(e), "unsafe_path");
      req(
        Object.hasOwn(e, "condition") && Object.hasOwn(e, "message") && Object.keys(e).length === 2,
      );
      checkAst(e.condition, 0, 0);
      const cond = asBool(evalNode(e.condition, dm, 0));
      checkAst(e.message, 0, 0);
      const text = coerceA2UiString(evalNode(e.message, dm, 0));
      req(cLen(text) <= 4096, "size_limit_exceeded");
      if (!cond)
        out.push({
          message: (sanitize ? sanitize(text) : text.trim()) || "입력값을 확인해 주세요.",
        });
    }
    return out;
  });
  return res.ok ? { ok: true, valid: res.value.length === 0, failures: res.value } : res;
}
export function validateA2UiComponentPropsExpressions(
  props: Readonly<Record<string, unknown>>,
  dm: Readonly<Record<string, unknown>>,
): A2UiExpressionResult {
  const walk = (v: unknown, d: number): void => {
    req(d <= A2UI_MAX_EXPR_DEPTH, "depth_exceeded");
    if (Array.isArray(v)) for (const it of v) walk(it, d + 1);
    else if (isObj(v)) {
      req(!hasUnsafe(v), "unsafe_path");
      if (Object.hasOwn(v, "@path") || Object.hasOwn(v, "@call")) {
        checkAst(v, 0, 0);
        evalNode(v, dm, 0);
      } else for (const k of Object.keys(v)) walk(v[k], d + 1);
    }
  };
  return runExpr(() => {
    req(!hasUnsafe(props), "unsafe_path");
    for (const [k, v] of Object.entries(props)) {
      if (k === "@checks") {
        const c = evaluateA2UiChecks(v, dm);
        if (!c.ok) throw new ExprErr(c.code, c.message);
      } else walk(v, 0);
    }
    return true;
  });
}
