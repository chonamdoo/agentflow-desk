import { execFile } from "node:child_process";
import { promisify } from "node:util";
import type { ProcessEntry } from "./tree-inventory";

const run = promisify(execFile);
const UNIX_EPOCH_FILETIME = 116_444_736_000_000_000n;

function powershell(script: string) {
  return run(
    "powershell.exe",
    [
      "-NoProfile",
      "-NonInteractive",
      "-EncodedCommand",
      Buffer.from(`$ErrorActionPreference = 'Stop'; ${script}`, "utf16le").toString("base64"),
    ],
    { windowsHide: true, timeout: 15_000, maxBuffer: 16 * 1024 * 1024 },
  ).then(({ stdout }) => stdout.trim());
}

function windowsTimestamp(filetime: string): number {
  return Number(BigInt(filetime) - UNIX_EPOCH_FILETIME) / 10_000;
}

export function windowsStartTime(row: ProcessEntry): number | null {
  return row.windowsCreationTime ? windowsTimestamp(row.windowsCreationTime) : row.startedAt;
}

export function windowsAncestryRows(rows: readonly ProcessEntry[]): ProcessEntry[] {
  return rows.map((row) => ({ ...row, startedAt: windowsStartTime(row) }));
}

export async function windowsProcessRows(pid?: number): Promise<ProcessEntry[]> {
  if (pid !== undefined && (!Number.isSafeInteger(pid) || pid <= 1)) return [];
  const filter = pid === undefined ? "" : `-Filter "ProcessId = ${pid}"`;
  const output = await powershell(`
Get-CimInstance Win32_Process ${filter} -Property ProcessId,ParentProcessId,CreationDate |
  ForEach-Object { "$($_.ProcessId) $($_.ParentProcessId) $(if ($_.CreationDate) { $_.CreationDate.ToFileTimeUtc() } else { '-' })" }
`);
  if (!output && pid !== undefined) return [];
  const seen = new Set<number>();
  return output.split(/\r?\n/).map((line) => {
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
  public static long End(int pid, long expectedCreation) {
    IntPtr handle = OpenProcess(0x00101001, false, pid);
    if (handle == IntPtr.Zero) return 0;
    try {
      long created, exited, kernel, user;
      if (!GetProcessTimes(handle, out created, out exited, out kernel, out user) ||
          created / 10 != expectedCreation / 10) return 0;
      if (WaitForSingleObject(handle, 0) != 0 && !TerminateProcess(handle, 1)) return 0;
      if (WaitForSingleObject(handle, 2000) != 0 ||
          !GetProcessTimes(handle, out created, out exited, out kernel, out user)) return 0;
      return exited;
    } finally { CloseHandle(handle); }
  }
}
'@
`;

function terminationCall(row: ProcessEntry): string {
  const creation = row.windowsCreationTime;
  if (!creation || !/^\d{17,19}$/.test(creation) || !Number.isSafeInteger(row.pid) || row.pid <= 1)
    return "0";
  return `[CodedenProcess]::End(${row.pid}, [long]'${creation}')`;
}

export async function terminateWindowsProcesses(
  rows: readonly ProcessEntry[],
): Promise<(number | null)[]> {
  const exits: (number | null)[] = [];
  for (let index = 0; index < rows.length; index += 64) {
    const batch = rows.slice(index, index + 64).map(terminationCall);
    const output = await powershell(`${TERMINATE_WINDOWS_PROCESS}\n${batch.join("\n")}`);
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

export async function terminateWindowsProcess(row: ProcessEntry): Promise<number | null> {
  const [exitedAt] = await terminateWindowsProcesses([row]);
  return exitedAt ?? null;
}
