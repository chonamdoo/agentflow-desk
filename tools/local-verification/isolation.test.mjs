import test from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync, spawn } from 'node:child_process'
import { once } from 'node:events'
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, symlinkSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:net'
import { tmpdir } from 'node:os'
import { join, sep } from 'node:path'
import { createIsolation } from './isolation.mjs'

const scopedNames = ['TMPDIR', 'CARGO_TARGET_DIR', 'XDG_CACHE_HOME', 'XDG_STATE_HOME',
  'AFDESK_HOME', 'CODEDEN_HOME', 'AFDESK_LOCK_HOME', 'AFDESK_DATA_DIR']
const text = (...path) => readFileSync(join(...path), 'utf8')
const childEnv = env => JSON.parse(execFileSync(process.execPath, ['-p', 'JSON.stringify(process.env)'], { env }))

function privateBase(t) {
  const base = realpathSync(mkdtempSync(join(tmpdir(), 'af-isolation-')))
  t.after(() => rmSync(base, { recursive: true, force: true }))
  return base
}

function isolate(t, inherited = {}) {
  const prior = { ...process.env }
  const base = privateBase(t)
  Object.assign(process.env, inherited)
  t.after(() => {
    for (const name of Object.keys(inherited)) delete process.env[name]
    Object.assign(process.env, prior)
  })
  return { base, ...createIsolation(base) }
}

const writer = `
const { mkdtempSync, writeFileSync } = require('node:fs')
const tmp = require('node:os').tmpdir()
const [label, ...names] = process.argv.slice(1)
for (const name of names) writeFileSync(process.env[name] + '/shared-name', label)
writeFileSync(mkdtempSync(tmp + '/run-') + '/result', label)
const server = require('node:net').createServer().listen(Number(process.env.AFDESK_ATTACH_PORT), '127.0.0.1', () =>
  console.log(JSON.stringify({ port: server.address().port, tmp })))
process.stdin.resume().on('end', () => server.close())
`

async function startWriter(t, label, env) {
  const child = spawn(process.execPath, ['-e', writer, label, ...scopedNames], { env, stdio: ['pipe', 'pipe', 'inherit'] })
  t.after(() => child.kill())
  const exited = once(child, 'exit')
  const [line] = await Promise.race([once(child.stdout, 'data'), exited])
  assert.equal(child.exitCode, null, 'writer exited early')
  const stop = async () => {
    child.stdin.end()
    assert.deepEqual(await exited, [0, null])
  }
  return { child, stop, ...JSON.parse(line) }
}

test('every scoped path is a private directory inside one new root', t => {
  const { base, env } = isolate(t)
  const [name, ...extra] = readdirSync(base)
  assert.deepEqual(extra, [])
  for (const key of scopedNames) assert.ok(env[key].startsWith(join(base, name) + sep) && existsSync(env[key]), key)
  for (const key of ['AFDESK_LOCK_HOME', 'AFDESK_DATA_DIR']) assert.notEqual(env.AFDESK_HOME, env[key])
})

test('inherited targets of another task never reach a child, even when the caller merges environments', t => {
  const dropped = {
    CARGO_BUILD_BUILD_DIR: '/other/build', AFDESK_SERVER_BIN: '/other/af-desk-server',
    AFDESK_QA_SERVER_URL: 'http://127.0.0.1:1', AFDESK_TOKEN: 'synthetic-token'
  }
  const { base, env } = isolate(t, {
    ...dropped, AFDESK_ATTACH_PORT: '4327', AFDESK_SSH_ATTACH_PORT: '4327',
    AFDESK_HOME: '/other/home', CARGO_TARGET_DIR: '/other/target'
  })
  for (const seen of [env, { ...process.env, ...env }].map(childEnv)) {
    for (const name of ['AFDESK_ATTACH_PORT', 'AFDESK_SSH_ATTACH_PORT']) assert.equal(seen[name], '0')
    for (const name of ['AFDESK_HOME', 'CARGO_TARGET_DIR']) assert.ok(seen[name].startsWith(base + sep), name)
    for (const name of Object.keys(dropped)) assert.equal(name in seen, false, name)
  }
  assert.equal(process.env.AFDESK_ATTACH_PORT, '4327')
})

test('provider logins and offline package sources keep their location and nothing is copied', t => {
  const login = privateBase(t)
  writeFileSync(join(login, 'credentials'), 'synthetic-login-marker', { mode: 0o600 })
  const names = ['HOME', 'CLAUDE_CONFIG_DIR', 'CODEX_HOME', 'XDG_CONFIG_HOME', 'CARGO_HOME']
  const { base, env, cleanup } = isolate(t, Object.fromEntries(names.map(name => [name, login])))
  const seen = childEnv(env)
  for (const name of names) assert.equal(seen[name], login, name)
  const entries = readdirSync(base, { recursive: true, withFileTypes: true })
  assert.deepEqual(entries.filter(entry => !entry.isDirectory()), [])
  cleanup()
  assert.equal(text(login, 'credentials'), 'synthetic-login-marker')
})

test('parallel children write the same names without collision and cleanup leaves the other task running', { timeout: 30000 }, async t => {
  const base = privateBase(t)
  const tasks = await Promise.all(['first', 'second', 'third'].map(async label => {
    const isolation = createIsolation(base)
    return { label, ...isolation, ...await startWriter(t, label, isolation.env) }
  }))
  for (const key of ['port', 'tmp']) assert.equal(new Set(tasks.map(task => task[key])).size, 3, key)
  for (const { label, env } of tasks)
    for (const name of scopedNames) assert.equal(text(env[name], 'shared-name'), label)

  const [first, ...others] = tasks
  await first.stop()
  first.cleanup()
  first.cleanup()
  assert.equal(existsSync(first.env.TMPDIR), false)
  assert.equal(readdirSync(base).length, 2)
  for (const { label, env, child, stop, cleanup } of others) {
    assert.deepEqual([child.exitCode, child.signalCode], [null, null])
    assert.equal(text(env.AFDESK_DATA_DIR, 'shared-name'), label)
    await stop()
    cleanup()
  }
  assert.deepEqual(readdirSync(base), [])
})

test('an isolated listener starts while another process owns the inherited port', { timeout: 30000 }, async t => {
  const occupied = createServer().listen(0, '127.0.0.1')
  await once(occupied, 'listening')
  t.after(() => occupied.close())
  const { port } = occupied.address()
  const { env } = isolate(t, { AFDESK_ATTACH_PORT: String(port), AFDESK_SSH_ATTACH_PORT: String(port) })
  const isolated = await startWriter(t, 'isolated', env)
  assert.notEqual(isolated.port, port)
  assert.equal(occupied.listening, true)
  await isolated.stop()
})

test('cleanup removes a planted link but not the directory it points to', t => {
  const outside = privateBase(t)
  writeFileSync(join(outside, 'keep'), 'kept')
  const { base, env, cleanup } = isolate(t)
  symlinkSync(outside, join(env.XDG_CACHE_HOME, 'link'))
  cleanup()
  assert.deepEqual(readdirSync(base), [])
  assert.equal(text(outside, 'keep'), 'kept')
})

test('an unsafe base is rejected without creating anything', t => {
  const base = privateBase(t)
  const [open, target, link, file, missing] = ['open', 'target', 'link', 'file', 'missing'].map(name => join(base, name))
  mkdirSync(open)
  chmodSync(open, 0o755)
  mkdirSync(target, { mode: 0o700 })
  symlinkSync(target, link)
  writeFileSync(file, '', { mode: 0o600 })
  for (const unsafe of [undefined, '', 'relative', missing, open, link, file])
    assert.throws(() => createIsolation(unsafe), /^Error: unsafe_isolation_base$/)
  for (const directory of [open, target]) assert.deepEqual(readdirSync(directory), [])
})
