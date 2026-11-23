import { execFile, execFileSync } from "node:child_process";
import { closeSync, fstatSync, openSync, readFileSync } from "node:fs";
import { open, readdir, readFile, readlink } from "node:fs/promises";
import { DARWIN_IDENTITY_QUERY } from "./darwin-identity-query";
import type { ProcessRow } from "./inside";
import { windowsCreationMicroseconds } from "./windows-process";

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
  "@(Get-CimInstance Win32_Process -ErrorAction Stop | ForEach-Object { [pscustomobject]@{ p = $_.ProcessId; pp = $_.ParentProcessId; e = $_.ExecutablePath; c = $_.CommandLine; t = if ($_.CreationDate) { $_.CreationDate.ToUniversalTime().ToString('o') } else { $null }; k = if ($_.CreationDate) { $_.CreationDate.ToFileTimeUtc().ToString() } else { $null } } }) | ConvertTo-Json -Compress",
].join("; ");

const text = (v: unknown) => (typeof v === "string" && v ? v : null);
const time = (v: unknown) => {
  const ms = typeof v === "string" ? Date.parse(v) : Number.NaN;
  return Number.isFinite(ms) ? ms : null;
};

type WindowsCwd = { creationTime: string; cwd: string };

/** Parse the JSON `WINDOWS_QUERY` prints (an array, or one object for a single process). */
export function parseWindowsTable(
  json: string,
  cwds?: ReadonlyMap<number, WindowsCwd>,
): ProcessRow[] {
  const trimmed = json.trim();
  if (!trimmed) return [];
  const parsed = JSON.parse(trimmed) as unknown;
  const list = Array.isArray(parsed) ? parsed : [parsed];
  return list.flatMap((raw) => {
    const r = raw as {
      p?: unknown;
      pp?: unknown;
      e?: unknown;
      c?: unknown;
      t?: unknown;
      k?: unknown;
    };
    if (typeof r.p !== "number") return [];
    const creationTime = typeof r.k === "string" && /^\d{17,19}$/.test(r.k) ? r.k : undefined;
    const observed = cwds?.get(r.p);
    const sameGeneration =
      creationTime &&
      observed &&
      windowsCreationMicroseconds(creationTime) ===
        windowsCreationMicroseconds(observed.creationTime);
    return [
      {
        pid: r.p,
        ppid: typeof r.pp === "number" ? r.pp : 0,
        exe: text(r.e),
        commandLine: text(r.c),
        cwd: sameGeneration ? observed.cwd : null,
        startedAt: time(r.t),
        ...(creationTime ? { windowsCreationTime: creationTime } : {}),
      },
    ];
  });
}

/**
 * The working directory is read from the process's own parameters block (64-bit and 32-bit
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
  [DllImport("kernel32.dll")] static extern bool GetProcessTimes(IntPtr h, out long created, out long exited, out long kernel, out long user);
  [DllImport("kernel32.dll")] static extern bool ReadProcessMemory(IntPtr h, IntPtr a, byte[] b, IntPtr n, out IntPtr r);
  static byte[] Read(IntPtr h, long at, int n) {
    byte[] b = new byte[n]; IntPtr r;
    return ReadProcessMemory(h, new IntPtr(at), b, new IntPtr(n), out r) && r.ToInt64() == n ? b : null;
  }
  static string Cwd(int pid) {
    IntPtr h = OpenProcess(0x1010, false, pid);
    if (h == IntPtr.Zero) return null;
    try {
      long created, exited, kernel, user;
      if (!GetProcessTimes(h, out created, out exited, out kernel, out user)) return null;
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
      return t == null ? null : pid + "\\t" + created + "\\t" + Encoding.Unicode.GetString(t);
    } finally { CloseHandle(h); }
  }
  public static string[] All() {
    List<string> o = new List<string>();
    if (IntPtr.Size != 8) return o.ToArray();
    foreach (Process p in Process.GetProcesses()) {
      try { string d = Cwd(p.Id); if (d != null) o.Add(d); } catch { } finally { p.Dispose(); }
    }
    return o.ToArray();
  }
}
'@
[CodedenCwd]::All()`;

export function parseWindowsCwds(output: string): Map<number, WindowsCwd> {
  const cwds = new Map<number, WindowsCwd>();
  for (const line of output.split(/\r?\n/)) {
    const [, rawPid, creationTime, cwd] = /^(\d+)\t(\d{17,19})\t(.+)$/.exec(line) ?? [];
    const pid = Number(rawPid);
    if (Number.isSafeInteger(pid) && creationTime && cwd) cwds.set(pid, { creationTime, cwd });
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
      : WINDOWS_QUERY.replace("Win32_Process", `Win32_Process -Filter "ProcessId = ${pid}"`);
  const args = ["-NoProfile", "-NonInteractive", "-Command", query];
  if (pid !== undefined) return run("powershell.exe", args).then(parseWindowsTable);
  const [json, cwds] = await Promise.all([
    run("powershell.exe", args),
    // Best effort, like lsof: without them processes are still matched by executable and
    // command line.
    run("powershell.exe", powershell(WINDOWS_CWDS))
      .then(parseWindowsCwds)
      .catch(() => undefined),
  ]);
  return parseWindowsTable(json, cwds);
}

type ProcessIdentity = Pick<ProcessRow, "pid" | "ppid" | "startedAt"> & {
  pgid?: number | null;
  sessionId?: string | null;
  sessionLeader?: boolean;
  observedAt?: number;
  processInstance?: string;
  parentInstance?: string;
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

async function linuxClock() {
  const [stat, uptime, bootId] = await Promise.all([
    readFile("/proc/stat", "utf8"),
    readFile("/proc/uptime", "utf8"),
    readFile("/proc/sys/kernel/random/boot_id", "utf8"),
  ]);
  const bootSeconds = linuxBootSeconds(stat);
  const elapsed = Number(uptime.split(" ", 1)[0]);
  if (!Number.isFinite(bootSeconds) || !Number.isFinite(elapsed) || !bootId.trim()) {
    throw new Error("Could not read the Linux process clock");
  }
  return { bootSeconds, bootId: bootId.trim(), observedAt: (bootSeconds + elapsed) * 1000 - 1 };
}

async function readLinuxProcessIdentity(
  pid: number,
  sample: Awaited<ReturnType<typeof linuxClock>>,
): Promise<ProcessIdentity | null> {
  try {
    const stat = await open(`/proc/${pid}/stat`, "r");
    try {
      const line = await stat.readFile("utf8");
      const row = parseLinuxIdentity(pid, line, sample.bootSeconds);
      if (!row) return null;
      const { dev, ino } = await stat.stat({ bigint: true });
      return {
        ...row,
        observedAt: sample.observedAt,
        processInstance: `${sample.bootId}:${dev}:${ino}`,
      };
    } finally {
      await stat.close();
    }
  } catch (error) {
    const code = (error as NodeJS.ErrnoException).code;
    if (code === "ENOENT" || code === "ESRCH") return null;
    throw error;
  }
}

export async function linuxProcessIdentity(pid: number): Promise<ProcessIdentity | null> {
  return linuxClock()
    .then((clock) => readLinuxProcessIdentity(pid, clock))
    .catch(() => null);
}

/** Read the PID before the caller yields and libuv can reap its child. */
export function linuxProcessIdentityAtSpawn(pid: number): ProcessIdentity | null {
  try {
    const bootSeconds = linuxBootSeconds(readFileSync("/proc/stat", "utf8"));
    const bootId = readFileSync("/proc/sys/kernel/random/boot_id", "utf8").trim();
    const stat = openSync(`/proc/${pid}/stat`, "r");
    try {
      const row = parseLinuxIdentity(pid, readFileSync(stat, "utf8"), bootSeconds);
      if (!row || !bootId) return row;
      const { dev, ino } = fstatSync(stat, { bigint: true });
      return { ...row, processInstance: `${bootId}:${dev}:${ino}` };
    } finally {
      closeSync(stat);
    }
  } catch {
    return null;
  }
}

export async function linuxProcessIdentities(pids?: readonly number[]): Promise<ProcessIdentity[]> {
  const clock = await linuxClock();
  const ids = pids ?? (await readdir("/proc")).filter((name) => /^\d+$/.test(name)).map(Number);
  const rows = await Promise.all(ids.map((pid) => readLinuxProcessIdentity(pid, clock)));
  return rows.filter((row): row is ProcessIdentity => row !== null);
}

const DARWIN_IDENTITY_COMMAND = "/usr/bin/osascript";
const DARWIN_IDENTITY_ARGS = ["-l", "JavaScript", "-e", DARWIN_IDENTITY_QUERY, "--"];
let darwinBootSession: string | undefined;

function darwinIdentityArgs(): string[] {
  if (darwinBootSession === undefined) {
    try {
      darwinBootSession = execFileSync("/usr/sbin/sysctl", ["-n", "kern.bootsessionuuid"], {
        encoding: "utf8",
        timeout: 1_000,
        stdio: ["ignore", "pipe", "ignore"],
      }).trim();
    } catch {
      darwinBootSession = "";
    }
  }
  return [...DARWIN_IDENTITY_ARGS, darwinBootSession];
}

export async function darwinProcessIdentities(
  pids?: number | readonly number[],
): Promise<ProcessIdentity[]> {
  const selection = typeof pids === "number" ? [pids] : pids;
  const args = darwinIdentityArgs();
  if (selection) args.push(...selection.map(String));
  return JSON.parse(await run(DARWIN_IDENTITY_COMMAND, args, 15_000));
}

export function darwinProcessIdentityAtSpawn(pid: number): ProcessIdentity | undefined {
  const output = execFileSync(
    DARWIN_IDENTITY_COMMAND,
    [...darwinIdentityArgs(), String(pid), "spawn"],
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
  const first = new Map(darwin?.before.map((row) => [row.pid, row]));
  const last = new Map(darwin?.after.map((row) => [row.pid, row]));
  return output.split(/\r?\n/).flatMap((line) => {
    const match = /^\s*(\d+)\s+(\d+)\s+(\w{3}\s+\w{3}\s+\d+\s+[\d:]+\s+\d{4})\s*(.*)$/.exec(line);
    if (!match) return [];
    const pid = Number(match[1]);
    let startedAt = time(match[3]);
    let processInstance: string | undefined;
    if (darwin) {
      const before = first.get(pid);
      const after = last.get(pid);
      const start = before?.startedAt;
      const verified =
        start != null &&
        start === after?.startedAt &&
        before?.processInstance === after?.processInstance &&
        Math.floor(start / 1_000) * 1_000 === startedAt;
      startedAt = verified ? start : null;
      if (verified) processInstance = before?.processInstance;
    }
    return [
      {
        pid,
        ppid: Number(match[2]),
        exe: null,
        commandLine: match[4] || null,
        cwd: null,
        startedAt,
        ...(processInstance ? { processInstance } : {}),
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
