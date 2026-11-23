export const DARWIN_IDENTITY_QUERY = `
ObjC.import("Foundation");
ObjC.bindFunction("proc_listpids", ["int", ["uint32_t", "uint32_t", "void *", "int"]]);
ObjC.bindFunction("proc_pidinfo", ["int", ["int", "int", "uint64_t", "void *", "int"]]);
ObjC.bindFunction("getsid", ["int", ["int"]]);

const PROC_ALL_PIDS = 1;
const PROC_PGRP_ONLY = 2;
const PROC_PIDTBSDINFO = 3;
const PROC_PIDT_BSDINFOWITHUNIQID = 18;
const SZOMB = 5;
const BSDINFO = { size: 136, status: 4, pid: 12, ppid: 16, pgid: 100, seconds: 120, micros: 128 };
const UNIQUEINFO = { size: 192, process: 152, parent: 160 };
const info = $.NSMutableData.dataWithLength(UNIQUEINFO.size);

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

function snapshot(pid, includeZombie, bootSession) {
  const zombieFlag = Number(includeZombie);
  const unique = bootSession && $.proc_pidinfo(pid, PROC_PIDT_BSDINFOWITHUNIQID, zombieFlag,
    info.mutableBytes, UNIQUEINFO.size) === UNIQUEINFO.size;
  if (!unique && $.proc_pidinfo(pid, PROC_PIDTBSDINFO, zombieFlag,
    info.mutableBytes, BSDINFO.size) !== BSDINFO.size) return null;
  const bytes = info.bytes;
  const ppid = uint32(bytes, BSDINFO.ppid);
  const pgid = uint32(bytes, BSDINFO.pgid);
  const seconds = uint64(bytes, BSDINFO.seconds);
  const micros = uint64(bytes, BSDINFO.micros);
  if (uint32(bytes, BSDINFO.pid) !== pid || seconds === 0 || micros >= 1000000) return null;
  const instance = (offset) => {
    const low = uint32(bytes, offset);
    const high = uint32(bytes, offset + 4);
    return low || high ? bootSession + ":" + high + ":" + low : undefined;
  };
  return { pid, ppid, pgid, seconds, micros, zombie: uint32(bytes, BSDINFO.status) === SZOMB,
    processInstance: unique ? instance(UNIQUEINFO.process) : undefined,
    parentInstance: unique ? instance(UNIQUEINFO.parent) : undefined };
}

function identity(pid, includeZombie, bootSession) {
  const observedAt = Date.now();
  const before = snapshot(pid, includeZombie, bootSession);
  if (!before) return null;
  let sid = $.getsid(pid);
  if (sid <= 0 && includeZombie && before.zombie && before.pgid === pid) {
    if (listPids(PROC_PGRP_ONLY, pid).some(member => member !== pid && $.getsid(member) === pid)) {
      sid = pid;
    }
  }
  const after = snapshot(pid, includeZombie, bootSession);
  if (!after || before.seconds !== after.seconds || before.micros !== after.micros ||
      before.ppid !== after.ppid || before.pgid !== after.pgid ||
      before.processInstance !== after.processInstance || before.parentInstance !== after.parentInstance) return null;
  return { pid, ppid: after.ppid, pgid: after.pgid, sessionId: sid > 0 ? String(sid) : null,
    sessionLeader: sid === pid, processInstance: after.processInstance, parentInstance: after.parentInstance,
    startedAt: after.seconds * 1000 + after.micros / 1000, observedAt };
}

function run(argv) {
  const bootSession = argv.shift();
  const atSpawn = argv[1] === "spawn";
  const pids = atSpawn ? [Number(argv[0])] : argv.length ? argv.map(Number) : listPids(PROC_ALL_PIDS, 0);
  return JSON.stringify(pids.map(pid => identity(pid, atSpawn, bootSession)).filter(row => row !== null));
}
`;
