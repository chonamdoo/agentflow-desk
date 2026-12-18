import { lstatSync, mkdirSync, mkdtempSync, rmSync } from 'node:fs'
import { isAbsolute, join } from 'node:path'

const directories = {
  TMPDIR: 't',
  CARGO_TARGET_DIR: 'target',
  XDG_CACHE_HOME: 'cache',
  XDG_STATE_HOME: 'state',
  AFDESK_HOME: 'home',
  CODEDEN_HOME: 'home',
  AFDESK_LOCK_HOME: 'lock',
  AFDESK_DATA_DIR: 'data'
}
const ports = { AFDESK_ATTACH_PORT: '0', AFDESK_SSH_ATTACH_PORT: '0' }
const foreign = [
  'AFDESK_SERVER_BIN', 'AF_DESK_SERVER_BIN', 'AFDESK_MIGRATIONS_DIR', 'AFDESK_WEB_DIR',
  'AFDESK_LEGACY_HOME', 'AFDESK_HOST_MODE_FILE', 'AFDESK_TOKEN', 'AFDESK_VISION_PORT',
  'AFDESK_QA_SERVER_URL', 'AFDESK_QA_SURFACE_TOKEN', 'AFDESK_QA_SESSION_ID', 'CARGO_BUILD_BUILD_DIR'
]

function assertPrivate(base) {
  const stat = typeof base === 'string' && isAbsolute(base) && lstatSync(base, { throwIfNoEntry: false })
  if (!stat || !stat.isDirectory() || stat.uid !== process.getuid() || stat.mode & 0o077)
    throw new Error('unsafe_isolation_base')
}

export function createIsolation(base) {
  assertPrivate(base)
  const root = mkdtempSync(join(base, 'i-'))
  const cleanup = () => rmSync(root, { recursive: true, force: true, maxRetries: 3, retryDelay: 100 })
  try {
    const scoped = {}
    for (const [name, folder] of Object.entries(directories)) {
      scoped[name] = join(root, folder)
      mkdirSync(scoped[name], { recursive: true, mode: 0o700 })
    }
    const dropped = Object.fromEntries(foreign.map(name => [name, undefined]))
    return { env: { ...process.env, ...dropped, ...scoped, ...ports }, cleanup }
  } catch (error) {
    cleanup()
    throw error
  }
}
