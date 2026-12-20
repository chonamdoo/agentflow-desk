import test from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { appendFileSync, cpSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { verifyAdditional } from './managed-qa.mjs'

const source = fileURLToPath(new URL('../../', import.meta.url))
const tools = 'tools/local-verification'

async function setup(t, corruptReport = false) {
  const root = realpathSync(mkdtempSync(join(tmpdir(), 'af-managed-qa-')))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const cwd = join(root, 'repo'), evidence = join(root, 'evidence')
  mkdirSync(evidence)
  for (const path of [tools, 'tools/skill-eval-loop/qa-behavior.mjs', 'tools/skill-eval-loop/qa-behavior-replay.mjs', 'skills/skills.lock.json']) {
    cpSync(join(source, path), join(cwd, path), { recursive: true })
  }
  const git = (...args) => execFileSync('git', args, { cwd, encoding: 'utf8', env: { HOME: root, PATH: process.env.PATH } }).trim()
  const commit = path => {
    mkdirSync(dirname(join(cwd, path)), { recursive: true })
    appendFileSync(join(cwd, path), '\n')
    git('add', '-A')
    git('-c', 'user.name=Test', '-c', 'user.email=test@example.invalid', 'commit', '-qm', 'fixture')
    return git('rev-parse', 'HEAD')
  }
  if (corruptReport) {
    const file = join(cwd, tools, 'qa-execute.mjs')
    const text = readFileSync(file, 'utf8')
    const marker = '  return {...result,reasons:result.reasons.slice(0,10)'
    assert.ok(text.includes(marker))
    writeFileSync(file, text.replace(marker, "  writeFileSync(result.report.path, '{}')\n" + marker))
  }
  git('init', '-q')
  const base = commit('README.md')
  const { verifyAdditional: check } = await import(pathToFileURL(join(cwd, tools, 'managed-qa.mjs')))
  const item = (head, provider = 'codex') => ({
    task: 'run-1', provider, pr: 3, complete: true,
    evidence: { state: 'accepted', base, head, repo: 'example/project' },
    runDone: { state: 'confirmed', head }
  })
  const run = value => check({ item: value, cwd, evidence })
  return { cwd, evidence, commit, item, run }
}

test('unconfirmed completion, missing base and conflicting run never start extra QA', async t => {
  const { evidence, commit, item, run } = await setup(t)
  const valid = item(commit('README.md'))
  for (const change of [{ complete: false }, { evidence: null }, { runDone: null },
    { evidence: { ...valid.evidence, base: undefined } }, { runDone: { state: 'confirmed', head: valid.evidence.base } }]) {
    const outcome = await run({ ...valid, ...change })
    assert.equal(outcome.passed, false)
    assert.equal(outcome.state, 'held')
  }
  assert.deepEqual(readdirSync(evidence), [])
  assert.equal((await verifyAdditional()).state, 'held')
})

test('plain documents can omit additional checks, but only for a current clean checkout', async t => {
  const { cwd, evidence, commit, item, run } = await setup(t)
  const valid = item(commit('README.md'), 'claude')
  const result = await run(valid)
  assert.deepEqual([result.passed, result.state, result.metrics.started, result.authoritative], [true, 'not_needed', 0, false])
  assert.equal(result.requiredChecks.status, 'not_executed_here')
  writeFileSync(join(cwd, 'new-file'), 'untracked')
  assert.equal((await run(valid)).state, 'held')
  rmSync(join(cwd, 'new-file'))
  commit('README.md')
  assert.equal((await run(valid)).state, 'held')
  const current = item(commit('README.md'))
  assert.equal((await run(current)).state, 'not_needed')
  rmSync(evidence, { recursive: true })
  assert.equal((await run(current)).state, 'held')
})

test('a covered edit executes all five checks and requires saved evidence', async t => {
  const { commit, item, run } = await setup(t)
  const result = await run(item(commit(tools + '/qa-scope.test.mjs'), 'agy'))
  assert.equal(result.state, 'passed', JSON.stringify(result))
  assert.equal(result.passed, true)
  assert.deepEqual(result.selected, ['focused', 'pair', 'property', 'mutation', 'model'])
  assert.equal(result.metrics.passed, 5)
  assert.equal(result.metrics.modelCalls, 0)
  assert.equal(result.requiredChecks.status, 'not_executed_here')
})

test('unsupported paths and a failing focused test keep the managed task on hold', async t => {
  const { cwd, commit, item, run } = await setup(t)
  const path = tools + '/qa-scope.test.mjs'
  appendFileSync(join(cwd, path), "\ntest('broken input', () => { throw new Error('control') })\n")
  const failed = await run(item(commit(path)))
  assert.equal(failed.state, 'held')
  assert.ok(failed.reasons.includes('failed:focused'))
  const missing = await run(item(commit('app/apps/web/src/unsupported.ts')))
  assert.equal(missing.state, 'held')
  assert.equal(missing.metrics.started, 0)
  assert.ok(missing.reasons.some(reason => reason.startsWith('uncovered:')))
})

test('a corrupted report cannot satisfy even a document-only request', async t => {
  const { commit, item, run } = await setup(t, true)
  const result = await run(item(commit('README.md')))
  assert.equal(result.passed, false)
  assert.equal(result.state, 'held')
  assert.deepEqual(result.reasons, ['qa_digest_mismatch'])
})
