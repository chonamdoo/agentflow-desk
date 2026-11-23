import { execFile } from "node:child_process";
import { uptime } from "node:os";
import type { ProcessEntry } from "./tree-inventory";

const UNIX_EPOCH_FILETIME = 116_444_736_000_000_000n;
export const WINDOWS_TREE_TIMEOUT_MS = 5_000;

export function windowsUptimeMs(): number {
  return Math.round(uptime() * 1_000);
}

function powershell(script: string, deadline: number): Promise<string> {
  const encoded = Buffer.from(`$ErrorActionPreference = 'Stop'; ${script}`, "utf16le").toString(
    "base64",
  );
  return new Promise((resolve, reject) => {
    const remaining = deadline - windowsUptimeMs();
    const expired = new Error("Windows process operation timed out");
    if (remaining <= 0) return reject(expired);
    const controller = new AbortController();
    const timer = setTimeout(() => {
      reject(expired);
      controller.abort();
    }, remaining);
    execFile(
      "powershell.exe",
      ["-NoProfile", "-NonInteractive", "-EncodedCommand", encoded],
      { windowsHide: true, signal: controller.signal, maxBuffer: 16 * 1024 * 1024 },
      (error, stdout) => {
        clearTimeout(timer);
        if (windowsUptimeMs() >= deadline) reject(expired);
        else if (error) reject(error);
        else resolve(stdout.trim());
      },
    );
  });
}

function windowsTimestamp(filetime: string): number {
  return Number(BigInt(filetime) - UNIX_EPOCH_FILETIME) / 10_000;
}

export function windowsCreationMicroseconds(filetime: string): bigint {
  return BigInt(filetime) / 10n;
}

export function windowsStartTime(row: ProcessEntry): number | null {
  return row.windowsCreationTime ? windowsTimestamp(row.windowsCreationTime) : row.startedAt;
}

export function windowsAncestryRows(rows: readonly ProcessEntry[]): ProcessEntry[] {
  return rows.map((row) => ({ ...row, startedAt: windowsStartTime(row) }));
}

export async function windowsProcessRows(
  pid?: number,
  deadline = windowsUptimeMs() + 15_000,
  recheckPid?: number,
): Promise<ProcessEntry[]> {
  if (pid !== undefined && (!Number.isSafeInteger(pid) || pid <= 1)) return [];
  const filter = pid === undefined ? "" : `-Filter "ProcessId = ${pid}"`;
  const recheck =
    recheckPid !== undefined && Number.isSafeInteger(recheckPid) && recheckPid > 1
      ? `
$observedAt = [DateTime]::UtcNow.ToFileTimeUtc()
$root = Get-CimInstance Win32_Process -Filter "ProcessId = ${recheckPid}" -Property CreationDate
if ($root.CreationDate) { "root $($root.CreationDate.ToFileTimeUtc()) $observedAt" }
`
      : "";
  const output = await powershell(
    `
Get-CimInstance Win32_Process ${filter} -Property ProcessId,ParentProcessId,CreationDate |
  ForEach-Object { "$($_.ProcessId) $($_.ParentProcessId) $(if ($_.CreationDate) { $_.CreationDate.ToFileTimeUtc() } else { '-' })" }
${recheck}
`,
    deadline,
  );
  if (!output && pid !== undefined) return [];
  const seen = new Set<number>();
  const lines = output.split(/\r?\n/);
  const root = /^root (\d{17,19}) (\d{17,19})$/.exec(lines.at(-1) ?? "");
  if (root) lines.pop();
  return lines.map((line) => {
    const match = /^(\d+) (\d+) (\d{17,19}|-)$/.exec(line.trim());
    const creation = match?.[3];
    if (!match || creation === undefined) throw new Error("Incomplete Windows process inventory");
    const id = Number(match[1]);
    if (seen.has(id)) throw new Error("Duplicate Windows process inventory entry");
    seen.add(id);
    return {
      pid: id,
      ppid: Number(match[2]),
      startedAt: creation === "-" ? null : Math.floor(windowsTimestamp(creation)),
      ...(creation === "-" ? {} : { windowsCreationTime: creation }),
      ...(id === recheckPid && root?.[1] === creation && root[2]
        ? { observedAt: windowsTimestamp(root[2]) }
        : {}),
    };
  });
}

const TERMINATE_WINDOWS_PROCESS = `
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class CodedenProcess {
  [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(uint access, bool inherit, int pid);
  [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);
  [DllImport("kernel32.dll")] static extern bool GetProcessTimes(IntPtr handle, out long created, out long exited, out long kernel, out long user);
  [DllImport("kernel32.dll")] static extern bool TerminateProcess(IntPtr handle, uint exitCode);
  [DllImport("kernel32.dll")] static extern uint WaitForSingleObject(IntPtr handle, uint milliseconds);
  [DllImport("kernel32.dll")] static extern ulong GetTickCount64();
  static long Remaining(long deadline) {
    return deadline - (long)GetTickCount64();
  }
  public static long ExitTime(int pid, long expectedCreation, long deadline, bool terminate) {
    if (Remaining(deadline) <= 0) return 0;
    IntPtr handle = OpenProcess(terminate ? 0x00101001u : 0x00101000u, false, pid);
    if (handle == IntPtr.Zero) return 0;
    try {
      long created, exited, kernel, user;
      if (!GetProcessTimes(handle, out created, out exited, out kernel, out user) ||
          created / 10 != expectedCreation / 10) return 0;
      if (WaitForSingleObject(handle, 0) == 0)
        return GetProcessTimes(handle, out created, out exited, out kernel, out user) ? exited : 0;
      if (!terminate || Remaining(deadline) <= 0 || !TerminateProcess(handle, 1)) return 0;
      long remaining = Remaining(deadline);
      if (remaining <= 0 || WaitForSingleObject(handle, (uint)Math.Min(2000, remaining)) != 0 ||
          !GetProcessTimes(handle, out created, out exited, out kernel, out user)) return 0;
      return exited;
    } finally { CloseHandle(handle); }
  }
}
'@
`;

function exitTimeCall(row: ProcessEntry, deadline: number, terminate: boolean): string {
  const creation = row.windowsCreationTime;
  if (!creation || !/^\d{17,19}$/.test(creation) || !Number.isSafeInteger(row.pid) || row.pid <= 1)
    return "0";
  return `[CodedenProcess]::ExitTime(${row.pid}, [long]'${creation}', [long]'${deadline}', $${terminate})`;
}

async function windowsExitTimes(
  rows: readonly ProcessEntry[],
  deadline: number,
  terminate: boolean,
): Promise<(number | null)[]> {
  const exits: (number | null)[] = [];
  for (let index = 0; index < rows.length; index += 64) {
    const batch = rows
      .slice(index, index + 64)
      .map((row) => exitTimeCall(row, deadline, terminate));
    const output = await powershell(`${TERMINATE_WINDOWS_PROCESS}\n${batch.join("\n")}`, deadline);
    const filetimes = output.split(/\r?\n/);
    if (filetimes.length !== batch.length)
      throw new Error("Incomplete Windows termination results");
    exits.push(
      ...filetimes.map((filetime) =>
        /^\d{17,19}$/.test(filetime) ? windowsTimestamp(filetime) : null,
      ),
    );
  }
  return exits;
}

export function terminateWindowsProcesses(
  rows: readonly ProcessEntry[],
  deadline: number,
): Promise<(number | null)[]> {
  return windowsExitTimes(rows, deadline, true);
}

export async function terminateWindowsProcess(
  row: ProcessEntry,
  deadline: number,
): Promise<number | null> {
  const [exitedAt] = await terminateWindowsProcesses([row], deadline);
  return exitedAt ?? null;
}

export async function windowsProcessExitTime(
  row: ProcessEntry,
  deadline: number,
): Promise<number | null> {
  const [exitedAt] = await windowsExitTimes([row], deadline, false);
  return exitedAt ?? null;
}
