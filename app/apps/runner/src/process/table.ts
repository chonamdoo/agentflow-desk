import { execFile, execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { readdir, readFile, readlink } from "node:fs/promises";
import type { ProcessRow } from "./inside";

/** Run a command for its output. With `partial`, a non-zero exit still returns what it printed. */
function run(file: string, args: string[], timeoutMs = 30_000, partial = false): Promise<string> {
  return new Promise((resolve, reject) => {
    execFile(
      file,
      args,
      {
        windowsHide: true,
        timeout: timeoutMs,
        maxBuffer: 64 * 1024 * 1024,
        env: { ...process.env, LC_ALL: "C" },
      },
      (error, stdout) => {
        if (!error || (partial && stdout)) resolve(stdout);
        else reject(error);
      },
    );
  });
}

/** PowerShell: every process with its parent, executable, command line and start time. */
const WINDOWS_QUERY = [
  "[Console]::OutputEncoding = [Text.Encoding]::UTF8",
  "@(Get-CimInstance Win32_Process | ForEach-Object { [pscustomobject]@{ p = $_.ProcessId; pp = $_.ParentProcessId; e = $_.ExecutablePath; c = $_.CommandLine; t = if ($_.CreationDate) { $_.CreationDate.ToUniversalTime().ToString('o') } else { $null } } }) | ConvertTo-Json -Compress",
].join("; ");

const text = (v: unknown) => (typeof v === "string" && v ? v : null);
const time = (v: unknown) => {
  const ms = typeof v === "string" ? Date.parse(v) : Number.NaN;
  return Number.isFinite(ms) ? ms : null;
};

/** Parse the JSON `WINDOWS_QUERY` prints (an array, or one object for a single process). */
export function parseWindowsTable(json: string): ProcessRow[] {
  const trimmed = json.trim();
  if (!trimmed) return [];
  const parsed = JSON.parse(trimmed) as unknown;
  const list = Array.isArray(parsed) ? parsed : [parsed];
  return list.flatMap((raw) => {
    const r = raw as { p?: unknown; pp?: unknown; e?: unknown; c?: unknown; t?: unknown };
    if (typeof r.p !== "number") return [];
    return [
      {
        pid: r.p,
        ppid: typeof r.pp === "number" ? r.pp : 0,
        exe: text(r.e),
        commandLine: text(r.c),
        cwd: null,
        startedAt: time(r.t),
      },
    ];
  });
}

/**
 * PowerShell: `pid<TAB>cwd` for every process whose working directory can be read. Windows
 * doesn't report it, so it is read from the process's own parameters block (64-bit and 32-bit
 * processes of the same user; others are skipped).
 */
const WINDOWS_CWDS = `[Console]::OutputEncoding = [Text.Encoding]::UTF8
Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;
public static class CodedenCwd {
  [StructLayout(LayoutKind.Sequential)]
  struct Basic { public IntPtr Exit; public IntPtr Peb; public IntPtr Mask; public IntPtr Priority; public IntPtr Id; public IntPtr Parent; }
  [DllImport("ntdll.dll")] static extern int NtQueryInformationProcess(IntPtr h, int c, ref Basic b, int l, out int r);
  [DllImport("ntdll.dll")] static extern int NtQueryInformationProcess(IntPtr h, int c, out IntPtr w, int l, out int r);
  [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(int a, bool i, int p);
  [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
  [DllImport("kernel32.dll")] static extern bool ReadProcessMemory(IntPtr h, IntPtr a, byte[] b, IntPtr n, out IntPtr r);
  static byte[] Read(IntPtr h, long at, int n) {
    byte[] b = new byte[n]; IntPtr r;
    return ReadProcessMemory(h, new IntPtr(at), b, new IntPtr(n), out r) && r.ToInt64() == n ? b : null;
  }
  static string Cwd(int pid) {
    IntPtr h = OpenProcess(0x1010, false, pid);
    if (h == IntPtr.Zero) return null;
    try {
      IntPtr wow; int r; int len; long buf;
      if (NtQueryInformationProcess(h, 26, out wow, IntPtr.Size, out r) != 0) return null;
      if (wow != IntPtr.Zero) {
        byte[] p = Read(h, wow.ToInt64() + 0x10, 4); if (p == null) return null;
        byte[] s = Read(h, BitConverter.ToUInt32(p, 0) + 0x24L, 8); if (s == null) return null;
        len = BitConverter.ToUInt16(s, 0); buf = BitConverter.ToUInt32(s, 4);
      } else {
        Basic b = new Basic();
        if (NtQueryInformationProcess(h, 0, ref b, Marshal.SizeOf(b), out r) != 0) return null;
        byte[] p = Read(h, b.Peb.ToInt64() + 0x20, 8); if (p == null) return null;
        byte[] s = Read(h, BitConverter.ToInt64(p, 0) + 0x38, 16); if (s == null) return null;
        len = BitConverter.ToUInt16(s, 0); buf = BitConverter.ToInt64(s, 8);
      }
      if (len == 0 || len % 2 != 0) return null;
      byte[] t = Read(h, buf, len);
      return t == null ? null : Encoding.Unicode.GetString(t);
    } finally { CloseHandle(h); }
  }
  public static string[] All() {
    List<string> o = new List<string>();
    if (IntPtr.Size != 8) return o.ToArray();
    foreach (Process p in Process.GetProcesses()) {
      try { string d = Cwd(p.Id); if (d != null) o.Add(p.Id + "\\t" + d); } catch { } finally { p.Dispose(); }
    }
    return o.ToArray();
  }
}
'@
[CodedenCwd]::All()`;

/** Parse the `pid<TAB>cwd` lines `WINDOWS_CWDS` prints into pid -> cwd. */
export function parseWindowsCwds(output: string): Map<number, string> {
  const cwds = new Map<number, string>();
  for (const line of output.split(/\r?\n/)) {
    const tab = line.indexOf("\t");
    const pid = Number(line.slice(0, tab));
    const cwd = line.slice(tab + 1);
    if (tab > 0 && Number.isInteger(pid) && cwd) cwds.set(pid, cwd);
  }
  return cwds;
}

/** PowerShell arguments that run `script` as is (no quoting to get wrong). */
function powershell(script: string): string[] {
  const encoded = Buffer.from(script, "utf16le").toString("base64");
  return ["-NoProfile", "-NonInteractive", "-EncodedCommand", encoded];
}

async function windowsTable(pid?: number): Promise<ProcessRow[]> {
  const query =
    pid === undefined
      ? WINDOWS_QUERY
      : WINDOWS_QUERY.replace("Win32_Process |", `Win32_Process -Filter "ProcessId = ${pid}" |`);
  const args = ["-NoProfile", "-NonInteractive", "-Command", query];
  if (pid !== undefined) return run("powershell.exe", args).then(parseWindowsTable);
  const [rows, cwds] = await Promise.all([
    run("powershell.exe", args).then(parseWindowsTable),
    // Best effort, like lsof: without them processes are still matched by executable and
    // command line.
    run("powershell.exe", powershell(WINDOWS_CWDS))
      .then(parseWindowsCwds)
      .catch(() => new Map<number, string>()),
  ]);
  return rows.map((r) => ({ ...r, cwd: cwds.get(r.pid) ?? null }));
}

type ProcessIdentity = Pick<ProcessRow, "pid" | "ppid" | "startedAt"> & {
  pgid?: number | null;
  sessionId?: string | null;
  sessionLeader?: boolean;
  observedAt?: number;
};

function linuxBootSeconds(stat: string): number {
  return Number(/^btime (\d+)$/m.exec(stat)?.[1] ?? Number.NaN);
}

function parseLinuxIdentity(
  pid: number,
  line: string,
  bootSeconds: number,
): ProcessIdentity | null {
  const fields = line.slice(line.lastIndexOf(")") + 2).split(" ");
  const ppid = Number(fields[1]);
  if (!line || !Number.isFinite(ppid)) return null;
  const pgid = Number(fields[2]);
  const sid = Number(fields[3]);
  const ticks = Number(fields[19]);
  return {
    pid,
    ppid,
    pgid: Number.isFinite(pgid) ? pgid : null,
    sessionId: sid > 0 ? String(sid) : null,
    sessionLeader: sid === pid,
    startedAt: Number.isFinite(bootSeconds + ticks) ? (bootSeconds + ticks / 100) * 1000 : null,
  };
}

export async function linuxProcessIdentity(
  pid: number,
  bootSeconds?: number,
): Promise<ProcessIdentity | null> {
  const observedAt = Date.now();
  const line = await readFile(`/proc/${pid}/stat`, "utf8").catch(() => "");
  const boot =
    bootSeconds ?? linuxBootSeconds(await readFile("/proc/stat", "utf8").catch(() => ""));
  const identity = parseLinuxIdentity(pid, line, boot);
  return identity && { ...identity, observedAt };
}

/** Read the PID before the caller yields and libuv can reap its child. */
export function linuxProcessIdentityAtSpawn(pid: number): ProcessIdentity | null {
  try {
    const line = readFileSync(`/proc/${pid}/stat`, "utf8");
    return parseLinuxIdentity(pid, line, linuxBootSeconds(readFileSync("/proc/stat", "utf8")));
  } catch {
    return null;
  }
}

export async function linuxProcessIdentities(): Promise<ProcessIdentity[]> {
  const bootSeconds = linuxBootSeconds(await readFile("/proc/stat", "utf8").catch(() => ""));
  const pids = (await readdir("/proc")).filter((name) => /^\d+$/.test(name));
  const rows = await Promise.all(
    pids.map((name) => linuxProcessIdentity(Number(name), bootSeconds)),
  );
  return rows.filter((row): row is ProcessIdentity => row !== null);
}

const DARWIN_IDENTITY_QUERY = `
ObjC.import("Foundation");
ObjC.bindFunction("proc_listpids", ["int", ["uint32_t", "uint32_t", "void *", "int"]]);
ObjC.bindFunction("proc_pidinfo", ["int", ["int", "int", "uint64_t", "void *", "int"]]);
ObjC.bindFunction("getsid", ["int", ["int"]]);

const PROC_ALL_PIDS = 1;
const PROC_PGRP_ONLY = 2;
const PROC_PIDTBSDINFO = 3;
const SZOMB = 5;
const BSDINFO = { size: 136, status: 4, pid: 12, ppid: 16, pgid: 100, seconds: 120, micros: 128 };
const info = $.NSMutableData.dataWithLength(BSDINFO.size);

function uint32(bytes, offset) {
  return (bytes[offset] | bytes[offset + 1] << 8 | bytes[offset + 2] << 16 |
    bytes[offset + 3] << 24) >>> 0;
}

function uint64(bytes, offset) {
  return uint32(bytes, offset) + uint32(bytes, offset + 4) * 0x100000000;
}

function listPids(kind, id) {
  const size = $.proc_listpids(kind, id, null, 0) * 2;
  if (size <= 0) throw new Error("Could not size the process list");
  const data = $.NSMutableData.dataWithLength(size);
  const length = $.proc_listpids(kind, id, data.mutableBytes, size);
  if (length < 0 || length >= size) throw new Error("Incomplete process list");
  const bytes = data.bytes;
  const pids = [];
  for (let offset = 0; offset < length; offset += 4) {
    const pid = uint32(bytes, offset);
    if (pid > 0) pids.push(pid);
  }
  return pids;
}

function snapshot(pid, includeZombie) {
  const length = $.proc_pidinfo(pid, PROC_PIDTBSDINFO, Number(includeZombie), info.mutableBytes, BSDINFO.size);
  if (length !== BSDINFO.size) return null;
  const bytes = info.bytes;
  const ppid = uint32(bytes, BSDINFO.ppid);
  const pgid = uint32(bytes, BSDINFO.pgid);
  const seconds = uint64(bytes, BSDINFO.seconds);
  const micros = uint64(bytes, BSDINFO.micros);
  if (uint32(bytes, BSDINFO.pid) !== pid || seconds === 0 || micros >= 1000000) return null;
  return { pid, ppid, pgid, seconds, micros, zombie: uint32(bytes, BSDINFO.status) === SZOMB };
}

function identity(pid, includeZombie) {
  const observedAt = Date.now();
  const before = snapshot(pid, includeZombie);
  if (!before) return null;
  let sid = $.getsid(pid);
  if (sid <= 0 && includeZombie && before.zombie && before.pgid === pid) {
    if (listPids(PROC_PGRP_ONLY, pid).some(member => member !== pid && $.getsid(member) === pid)) {
      sid = pid;
    }
  }
  const after = snapshot(pid, includeZombie);
  if (!after || before.seconds !== after.seconds || before.micros !== after.micros ||
      before.ppid !== after.ppid || before.pgid !== after.pgid) return null;
  return { pid, ppid: after.ppid, pgid: after.pgid, sessionId: sid > 0 ? String(sid) : null,
    sessionLeader: sid === pid, startedAt: after.seconds * 1000 + after.micros / 1000, observedAt };
}

function run(argv) {
  const atSpawn = argv[1] === "spawn";
  const pids = atSpawn ? [Number(argv[0])] : argv.length ? argv.map(Number) : listPids(PROC_ALL_PIDS, 0);
  return JSON.stringify(pids.map(pid => identity(pid, atSpawn)).filter(row => row !== null));
}
`;

const DARWIN_IDENTITY_COMMAND = "/usr/bin/osascript";
const DARWIN_IDENTITY_ARGS = ["-l", "JavaScript", "-e", DARWIN_IDENTITY_QUERY, "--"];

export async function darwinProcessIdentities(
  pids?: number | readonly number[],
): Promise<ProcessIdentity[]> {
  const selection = typeof pids === "number" ? [pids] : pids;
  const args = selection
    ? [...DARWIN_IDENTITY_ARGS, ...selection.map(String)]
    : DARWIN_IDENTITY_ARGS;
  return JSON.parse(await run(DARWIN_IDENTITY_COMMAND, args, 15_000));
}

export function darwinProcessIdentityAtSpawn(pid: number): ProcessIdentity | undefined {
  const output = execFileSync(
    DARWIN_IDENTITY_COMMAND,
    [...DARWIN_IDENTITY_ARGS, String(pid), "spawn"],
    {
      encoding: "utf8",
      timeout: 1_000,
    },
  );
  return (JSON.parse(output) as ProcessIdentity[])[0];
}

/** Linux: everything from /proc (entries of other users' processes may be unreadable). */
async function linuxTable(pid?: number): Promise<ProcessRow[]> {
  const target = pid === undefined ? null : await linuxProcessIdentity(pid);
  const rows = pid === undefined ? await linuxProcessIdentities() : target ? [target] : [];
  return Promise.all(
    rows.map(async (row) => {
      const dir = `/proc/${row.pid}`;
      const cmdline = await readFile(`${dir}/cmdline`, "utf8").catch(() => "");
      const trimmed = cmdline.replace(/\0$/, "");
      const argv = cmdline ? trimmed.split("\0") : null;
      return {
        ...row,
        exe: await readlink(`${dir}/exe`).catch(() => null),
        commandLine: argv ? argv.join(" ") : null,
        cwd: pid === undefined ? await readlink(`${dir}/cwd`).catch(() => null) : null,
        argv,
      };
    }),
  );
}

/** Parse `ps -A -ww -o pid=,ppid=,lstart=,command=` output (`lstart`: `Tue Nov 10 17:00:00 2026`). */
export function parsePsTable(
  output: string,
  darwin?: { before: ProcessIdentity[]; after: ProcessIdentity[] },
): ProcessRow[] {
  const first = new Map(darwin?.before.map(({ pid, startedAt }) => [pid, startedAt]));
  const last = new Map(darwin?.after.map(({ pid, startedAt }) => [pid, startedAt]));
  return output.split(/\r?\n/).flatMap((line) => {
    const match = /^\s*(\d+)\s+(\d+)\s+(\w{3}\s+\w{3}\s+\d+\s+[\d:]+\s+\d{4})\s*(.*)$/.exec(line);
    if (!match) return [];
    const pid = Number(match[1]);
    let startedAt = time(match[3]);
    if (darwin) {
      const start = first.get(pid);
      const verified =
        start != null && start === last.get(pid) && Math.floor(start / 1_000) * 1_000 === startedAt;
      startedAt = verified ? start : null;
    }
    return [
      {
        pid,
        ppid: Number(match[2]),
        exe: null,
        commandLine: match[4] || null,
        cwd: null,
        startedAt,
      },
    ];
  });
}

/** Parse `lsof -nP -d cwd -Fpn` output (`p<pid>` then `n<path>` lines) into pid -> cwd. */
export function parseLsofCwds(output: string): Map<number, string> {
  const cwds = new Map<number, string>();
  let pid: number | undefined;
  for (const line of output.split(/\r?\n/)) {
    if (line.startsWith("p")) pid = Number(line.slice(1));
    else if (line.startsWith("n") && pid !== undefined) cwds.set(pid, line.slice(1));
  }
  return cwds;
}

/** macOS and other POSIX systems: `ps` for command lines, `lsof` (best effort) for cwds. */
async function psTable(pid?: number): Promise<ProcessRow[]> {
  const identities = () => darwinProcessIdentities(pid).catch(() => []);
  const darwin = process.platform === "darwin";
  const before = darwin ? await identities() : [];
  const selection = pid === undefined ? ["-A"] : ["-p", String(pid)];
  const output = await run("/bin/ps", [...selection, "-ww", "-o", "pid=,ppid=,lstart=,command="]);
  const after = darwin ? await identities() : [];
  const rows = parsePsTable(output, darwin ? { before, after } : undefined);
  if (pid !== undefined) return rows;
  // lsof exits non-zero when it can't read some processes; what it could read still counts.
  const cwds = await run("lsof", ["-nP", "-d", "cwd", "-Fpn"], 20_000, true)
    .then(parseLsofCwds)
    .catch(() => new Map<number, string>());
  return rows.map((row) => ({ ...row, cwd: cwds.get(row.pid) ?? null }));
}

/** The system process table with executables, command lines, start times and (POSIX) cwds. */
export function processTable(pid?: number): Promise<ProcessRow[]> {
  if (process.platform === "win32") return windowsTable(pid);
  if (process.platform === "linux") return linuxTable(pid);
  return psTable(pid);
}
