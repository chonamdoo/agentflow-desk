import test from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import { generateKeyPairSync, createHash } from 'node:crypto'
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import {
  MAX_EXECUTION_ATTEMPTS,
  MAX_REVIEW_ROUNDS,
  MAX_TOTAL_EXECUTIONS,
  ReviewError,
  authentic,
  collectRound,
  createEmptyV2History,
  decision,
  nextReview,
  normalizeHistory,
  pin,
  readHistoryChecked,
  recoverInterrupted,
  reviewAttempt,
  save,
  scope,
  seal,
  summarizeHistory,
  validateHistory,
  writeHistoryAtomic
} from './verify.mjs'
import { summarize } from './metrics.mjs'

const head = 'a'.repeat(40)
const head2 = 'c'.repeat(40)
const base = 'b'.repeat(40)
const base2 = 'd'.repeat(40)
const manifest1 = '1'.repeat(64)
const manifest2 = '2'.repeat(64)
const manifest3 = '3'.repeat(64)
const rawHash = 'f'.repeat(64)
const cfg = { project: 'desk', repo: 'owner/desk', branch: 'main' }
const pr = {
  number: 9,
  state: 'open',
  base: { repo: { full_name: cfg.repo }, ref: 'main', sha: base },
  head: { repo: { full_name: cfg.repo }, sha: head }
}
const digest = value => createHash('sha256').update(value).digest('hex')

function makeKeys() {
  const { privateKey, publicKey } = generateKeyPairSync('ec', { namedCurve: 'prime256v1' })
  return { privateKey, publicKey: publicKey.export({ type: 'spki', format: 'der' }).toString('base64') }
}

function makePlan(overrides = {}) {
  return {
    head_sha: head,
    base_sha: base,
    manifest_sha256: manifest1,
    round: 1,
    paths: ['source.rs'],
    ...overrides
  }
}

function makeRoundState(plan = makePlan(), overrides = {}) {
  return {
    round: plan.round,
    head: plan.head_sha,
    mergeBase: plan.base_sha,
    manifest: plan.manifest_sha256,
    generation: 1,
    paths: [...plan.paths],
    started: 1800000000,
    outcome: 'incomplete',
    changesSeen: false,
    reviewers: [
      { slot: 0, provider: 'provider-a', model: 'model-a', attempts: [] },
      { slot: 1, provider: 'provider-b', model: 'model-b', attempts: [] }
    ],
    ...overrides
  }
}

function makeResponse(plan, changed, verdict = 'approve', findings = []) {
  return JSON.stringify({
    head_sha: plan.head_sha,
    base_sha: plan.base_sha,
    manifest_sha256: plan.manifest_sha256,
    round: plan.round,
    reviewed: changed,
    verdict,
    findings
  })
}

function tempDir(t, prefix = 'af-verify-test-') {
  const dir = mkdtempSync(join(tmpdir(), prefix))
  chmodSync(dir, 0o700)
  t.after(() => rmSync(dir, { recursive: true, force: true }))
  return dir
}

function makeV2Store(t) {
  const dir = tempDir(t)
  const keys = makeKeys()
  const stateFile = join(dir, 'pr-9.json')
  const checkpointFile = join(dir, 'checkpoints', 'pr-9.json')
  const floorFile = join(dir, 'floors', 'pr-9.json')
  mkdirSync(join(dir, 'checkpoints'), { recursive: true, mode: 0o700 })
  mkdirSync(join(dir, 'floors'), { recursive: true, mode: 0o700 })
  const record = createEmptyV2History(cfg, 9, 0)
  const persist = () => {
    record.revision += 1
    return writeHistoryAtomic({
      stateFile, checkpointFile, floorFile, record,
      privateKey: keys.privateKey, publicKey: keys.publicKey
    })
  }
  const reload = (recoverStaged = false) => readHistoryChecked({
    stateFile, checkpointFile, floorFile, key: keys.publicKey, cfg, number: 9, recoverStaged
  })
  return { dir, keys, stateFile, checkpointFile, floorFile, record, persist, reload }
}

const testModels = [
  ['provider-a', 'model-a', []],
  ['provider-b', 'model-b', []]
]

test('only the open PR in the selected repository and branch can proceed', () => {
  assert.equal(pin(pr, cfg, head, 9), base)
  for (const other of [
    { ...pr, number: 8 },
    { ...pr, state: 'closed' },
    { ...pr, base: { ...pr.base, ref: 'beta' } },
    { ...pr, head: { ...pr.head, sha: base } },
    { ...pr, head: { ...pr.head, repo: { full_name: 'fork/desk' } } }
  ]) {
    assert.throws(() => pin(other, cfg, head, 9))
  }
})

test('responses need explicit current coverage and no major defect', () => {
  const plan = { head_sha: head, base_sha: base, manifest_sha256: 'a'.repeat(64), round: 1 }
  const check = extra => decision(JSON.stringify({ ...plan, reviewed: ['a', 'b'], verdict: 'approve', findings: [], ...extra }), plan, ['b', 'a'])
  assert.equal(check({}).approved, true)
  assert.equal(check({}).verdict, 'approve')
  assert.equal(check({ verdict: 'request_changes' }).approved, false)
  assert.equal(check({ verdict: 'request_changes' }).verdict, 'request_changes')
  assert.equal(check({ findings: [{ severity: 'major', path: 'a', line: 1, message: 'mismatch' }] }).approved, false)
  const cases = [
    [{ reviewed: ['a', 'a'] }, 'incomplete_json'],
    [{ reviewed: ['a'] }, 'incomplete_json'],
    [{ round: 2 }, 'round_mismatch'],
    [{ head_sha: base }, 'head_mismatch'],
    [{ base_sha: head }, 'merge_base_mismatch'],
    [{ manifest_sha256: base }, 'manifest_mismatch'],
    [{ findings: [{}] }, 'invalid_finding'],
    [{ verdict: 'maybe' }, 'invalid_verdict']
  ]
  for (const [bad, code] of cases) {
    assert.throws(() => check(bad), err => err instanceof ReviewError && err.code === code)
  }
  assert.throws(() => decision('not-json', plan, ['a', 'b']), err => err instanceof ReviewError && err.code === 'malformed_json')
  assert.throws(() => decision('[]', plan, ['a', 'b']), err => err instanceof ReviewError && err.code === 'incomplete_json')
})

test('changed scope, duplicate input, bounded follow-ups and build retry', () => {
  const r1 = makeRoundState(makePlan({ round: 1 }), {
    outcome: 'changes_requested',
    changesSeen: true,
    reviewers: [
      { slot: 0, provider: 'provider-a', model: 'model-a', attempts: [{ attempt: 1, session: 's1', generation: 1, head, mergeBase: base, manifest: manifest1, started: 1, finished: 2, state: 'responded', verdict: 'request_changes', raw_sha256: rawHash, findings: [{ severity: 'major', path: 'source.rs', line: 1, message: 'bug' }] }] },
      { slot: 1, provider: 'provider-b', model: 'model-b', attempts: [{ attempt: 1, session: 's2', generation: 1, head, mergeBase: base, manifest: manifest1, started: 1, finished: 2, state: 'responded', verdict: 'approve', raw_sha256: rawHash, findings: [] }] }
    ]
  })
  const h1 = { ...createEmptyV2History(cfg, 9, 1), rounds: [r1] }
  assert.throws(() => nextReview(h1, head, base), /changes_requested/)
  assert.equal(nextReview(h1, head2, base).round, 2)
  assert.equal(nextReview(h1, head2, base).from, head)
  assert.equal(nextReview(h1, head2, base2).round, 2)
  assert.equal(nextReview(h1, head2, base2).from, base2)

  const makeCompletedChanges = (roundNum, sid) => makeRoundState(makePlan({ round: roundNum }), {
    outcome: roundNum === 3 ? 'needs_human' : 'changes_requested',
    changesSeen: true,
    reviewers: [
      { slot: 0, provider: 'provider-a', model: 'model-a', attempts: [{ attempt: 1, session: sid + 'a', generation: 1, head, mergeBase: base, manifest: manifest1, started: 1, finished: 2, state: 'responded', verdict: 'request_changes', raw_sha256: rawHash, findings: [{ severity: 'major', path: 'source.rs', line: 1, message: 'bug' }] }] },
      { slot: 1, provider: 'provider-b', model: 'model-b', attempts: [{ attempt: 1, session: sid + 'b', generation: 1, head, mergeBase: base, manifest: manifest1, started: 1, finished: 2, state: 'responded', verdict: 'approve', raw_sha256: rawHash, findings: [] }] }
    ]
  })
  const three = { ...createEmptyV2History(cfg, 9, 3), rounds: [makeCompletedChanges(1, 'r1'), makeCompletedChanges(2, 'r2'), makeCompletedChanges(3, 'r3')] }
  assert.throws(() => nextReview(three, head2, base), /human_review_required/)

  three.rounds[2] = makeRoundState(makePlan({ round: 3 }), {
    outcome: 'passed',
    changesSeen: false,
    reviewers: [
      { slot: 0, provider: 'provider-a', model: 'model-a', attempts: [{ attempt: 1, session: 'r3a', generation: 1, head, mergeBase: base, manifest: manifest1, started: 1, finished: 2, state: 'responded', verdict: 'approve', raw_sha256: rawHash, findings: [] }] },
      { slot: 1, provider: 'provider-b', model: 'model-b', attempts: [{ attempt: 1, session: 'r3b', generation: 1, head, mergeBase: base, manifest: manifest1, started: 1, finished: 2, state: 'responded', verdict: 'approve', raw_sha256: rawHash, findings: [] }] }
    ]
  })
  assert.equal(nextReview(three, head, base).round, 3)
  assert.equal(nextReview(three, head, base).approvals.length, 2)
  assert.throws(() => nextReview(three, head, base2), /human_review_required/)
})

test('signed evidence rejects modified contents and a different signer', () => {
  const pair = () => generateKeyPairSync('ec', { namedCurve: 'prime256v1' })
  const { privateKey, publicKey } = pair()
  const pub = k => k.export({ type: 'spki', format: 'der' }).toString('base64')
  const envelope = seal({ head, base }, privateKey)
  assert.ok(authentic(envelope, pub(publicKey)))
  assert.ok(!authentic(envelope, pub(pair().publicKey)))
  envelope.payload += ' '
  assert.ok(!authentic(envelope, pub(publicKey)))
})

test('a revert and an unresolved earlier finding survive a partial attempt', () => {
  const previous = { head, mergeBase: base, reviewed: true, paths: ['a', 'b', 'c'], findings: [[{ path: 'a' }], []] }
  const next = nextReview([previous, { head: 'failed' }], 'new', base)
  assert.deepEqual(next, { round: 2, from: head, legacyReserved: 1 })
  const plan = { base_sha: base, paths: ['a', 'c'] }
  assert.deepEqual(scope(plan, next.from, ['b'], previous), { delta: ['b'], unresolved: ['a'] })
  assert.deepEqual(scope(plan, next.from, ['c'], previous), { delta: ['c'], unresolved: ['a'] })
  assert.throws(() => scope(plan, next.from, ['ignored'], previous), /no_reviewable_delta/)
})

test('one failure retries only the missing reviewer in round one', async t => {
  const { dir, keys, stateFile, record, persist, reload } = makeV2Store(t)
  const plan = makePlan({ round: 1 })
  const round = makeRoundState(plan)
  record.rounds.push(round)
  const calls = []
  let bCalls = 0
  const invoke = async ({ provider }) => {
    calls.push(provider)
    if (provider === 'provider-b' && ++bCalls === 1) throw new ReviewError('timeout')
    return makeResponse(plan, ['source.rs'], 'approve', [])
  }
  const result = await collectRound({
    record, round, plan, changed: ['source.rs'], diff: 'diff --git a/source.rs b/source.rs\n+ok',
    folder: dir, priorBySlot: [[], []], env: {}, persist, stateFile, publicKey: keys.publicKey,
    models: testModels, invoke
  })
  assert.equal(result.approved, true)
  assert.equal(round.round, 1)
  assert.equal(round.reviewers[0].attempts.length, 1)
  assert.equal(round.reviewers[1].attempts.length, 2)
  assert.deepEqual(calls.sort(), ['provider-a', 'provider-b', 'provider-b'])
  assert.equal(round.reviewers[1].attempts[0].state, 'failed')
  assert.equal(round.reviewers[1].attempts[0].reason, 'timeout')
  assert.equal(round.reviewers[1].attempts[1].state, 'responded')
  round.outcome = 'passed'
  persist()
  const stats = summarize([reload().record])
  assert.equal(stats.completedRounds, 1)
  assert.equal(stats.executionAttempts, 3)
  assert.equal(stats.executionFailures, 1)
  assert.equal(stats.executionRetries, 1)
  assert.deepEqual(stats.executionFailuresByReason, { timeout: 1 })
  assert.equal(stats.convergenceEscalated, 0)
  assert.equal(stats.infraEscalated, 0)
})

test('a valid request for changes survives a peer failure', async t => {
  const { dir, keys, stateFile, record, persist, reload } = makeV2Store(t)
  const plan = makePlan({ round: 1 })
  const round = makeRoundState(plan)
  record.rounds.push(round)
  const finding = { severity: 'major', path: 'source.rs', line: 8, message: 'empty input loses value' }
  let bCalls = 0
  const invoke = async ({ provider }) => {
    if (provider === 'provider-a') return makeResponse(plan, ['source.rs'], 'request_changes', [finding])
    if (++bCalls === 1) throw new ReviewError('nonzero_exit')
    return makeResponse(plan, ['source.rs'], 'approve', [])
  }
  const result = await collectRound({
    record, round, plan, changed: ['source.rs'], diff: 'diff',
    folder: dir, priorBySlot: [[], []], env: {}, persist, stateFile, publicKey: keys.publicKey,
    models: testModels, invoke
  })
  assert.equal(result.approved, false)
  assert.equal(result.changesSeen, true)
  round.outcome = 'changes_requested'
  persist()
  const loaded = reload().record
  assert.deepEqual(loaded.rounds[0].reviewers[0].attempts[0].findings, [finding])
  assert.equal(loaded.rounds[0].reviewers[0].attempts.length, 1)
  assert.equal(loaded.rounds[0].reviewers[1].attempts.length, 2)
  assert.equal(loaded.rounds[0].changesSeen, true)
  const stats = summarize([loaded])
  assert.equal(stats.completedRounds, 1)
  assert.equal(stats.executionAttempts, 3)
  assert.equal(stats.executionFailures, 1)
})

test('a second execution failure stops automatic review', async t => {
  const { dir, keys, stateFile, record, persist, reload } = makeV2Store(t)
  const plan = makePlan({ round: 1 })
  const round = makeRoundState(plan)
  record.rounds.push(round)
  let bCalls = 0
  const invoke = async ({ provider }) => {
    if (provider === 'provider-a') return makeResponse(plan, ['source.rs'], 'approve', [])
    bCalls++
    throw new ReviewError('malformed_json')
  }
  await assert.rejects(
    () => collectRound({
      record, round, plan, changed: ['source.rs'], diff: 'diff',
      folder: dir, priorBySlot: [[], []], env: {}, persist, stateFile, publicKey: keys.publicKey,
      models: testModels, invoke
    }),
    err => err instanceof ReviewError && err.code === 'infra_human_review_required'
  )
  assert.equal(bCalls, 2)
  assert.equal(round.outcome, 'infra_human_review_required')
  assert.deepEqual(round.infraHold, { slot: 1, attempt: 2, reason: 'malformed_json' })
  assert.throws(() => nextReview(reload().record, head, base), err => err.code === 'infra_human_review_required')
  const stats = summarize([reload().record])
  assert.equal(stats.completedRounds, 0)
  assert.equal(stats.executionAttempts, 3)
  assert.equal(stats.executionFailures, 2)
  assert.equal(stats.infraEscalated, 1)
  assert.equal(stats.convergenceEscalated, 0)
  assert.equal(stats.escalated, 1)
})

test('three completed change requests require human review', async t => {
  const { dir, keys, stateFile, record, persist, reload } = makeV2Store(t)
  const finding = { severity: 'major', path: 'source.rs', line: 3, message: 'defect persists' }
  for (let r = 1; r <= MAX_REVIEW_ROUNDS; r++) {
    const plan = makePlan({ round: r, head_sha: String(r).repeat(40), manifest_sha256: String(r).repeat(64) })
    const round = makeRoundState(plan)
    record.rounds.push(round)
    const result = await collectRound({
      record, round, plan, changed: ['source.rs'], diff: 'diff',
      folder: dir, priorBySlot: [[], []], env: {}, persist, stateFile, publicKey: keys.publicKey,
      models: testModels,
      invoke: async ({ provider }) => makeResponse(plan, ['source.rs'], provider === 'provider-a' ? 'request_changes' : 'approve', provider === 'provider-a' ? [finding] : [])
    })
    assert.equal(result.approved, false)
    round.outcome = r === 3 ? 'needs_human' : 'changes_requested'
    persist()
  }
  assert.throws(() => nextReview(reload().record, '9'.repeat(40), base), err => err.code === 'human_review_required')
  const stats = summarize([reload().record])
  assert.equal(stats.completedRounds, 3)
  assert.equal(stats.executionAttempts, 6)
  assert.equal(stats.executionFailures, 0)
  assert.equal(stats.convergenceEscalated, 1)
  assert.equal(stats.infraEscalated, 0)
})

test('twelve executions are reachable and thirteen are impossible', async t => {
  const { dir, keys, stateFile, record, persist, reload } = makeV2Store(t)
  const finding = { severity: 'major', path: 'source.rs', line: 1, message: 'still broken' }
  let totalLaunches = 0
  for (let r = 1; r <= MAX_REVIEW_ROUNDS; r++) {
    const plan = makePlan({ round: r, head_sha: String(r).repeat(40), manifest_sha256: String(r).repeat(64) })
    const round = makeRoundState(plan)
    record.rounds.push(round)
    const attemptsByProvider = { 'provider-a': 0, 'provider-b': 0 }
    await collectRound({
      record, round, plan, changed: ['source.rs'], diff: 'diff',
      folder: dir, priorBySlot: [[], []], env: {}, persist, stateFile, publicKey: keys.publicKey,
      models: testModels,
      invoke: async ({ provider }) => {
        totalLaunches++
        if (++attemptsByProvider[provider] === 1) throw new ReviewError('timeout')
        return makeResponse(plan, ['source.rs'], provider === 'provider-a' ? 'request_changes' : 'approve', provider === 'provider-a' ? [finding] : [])
      }
    })
    round.outcome = r === 3 ? 'needs_human' : 'changes_requested'
    persist()
  }
  assert.equal(totalLaunches, MAX_TOTAL_EXECUTIONS)
  assert.equal(totalLaunches, 12)
  assert.throws(() => nextReview(reload().record, '9'.repeat(40), base), err => err.code === 'human_review_required')
  const extraRound = makeRoundState(makePlan({ round: 3, head_sha: '3'.repeat(40), manifest_sha256: '3'.repeat(64) }))
  await assert.rejects(
    () => collectRound({
      record: reload().record, round: extraRound, plan: makePlan({ round: 3, head_sha: '3'.repeat(40), manifest_sha256: '3'.repeat(64) }),
      changed: ['source.rs'], diff: 'diff', folder: dir, priorBySlot: [[], []], env: {}, persist,
      stateFile, publicKey: keys.publicKey, models: testModels,
      invoke: async () => {
        totalLaunches++
        return makeResponse(makePlan({ round: 3 }), ['source.rs'], 'approve', [])
      }
    }),
    err => err instanceof ReviewError && err.code === 'infra_human_review_required'
  )
  assert.equal(totalLaunches, 12)
  const stats = summarize([reload().record])
  assert.equal(stats.completedRounds, 3)
  assert.equal(stats.executionAttempts, 12)
  assert.equal(stats.executionFailures, 6)
  assert.equal(stats.executionRetries, 6)
  assert.equal(stats.convergenceEscalated, 1)
  assert.equal(stats.infraEscalated, 0)
})

test('reservation is signed before the reviewer starts', async t => {
  const { dir, keys, stateFile, record, persist } = makeV2Store(t)
  const plan = makePlan({ round: 1 })
  const round = makeRoundState(plan)
  record.rounds.push(round)
  const observed = []
  await collectRound({
    record, round, plan, changed: ['source.rs'], diff: 'diff',
    folder: dir, priorBySlot: [[], []], env: {}, persist, stateFile, publicKey: keys.publicKey,
    models: testModels,
    invoke: async ({ provider, session }) => {
      const envelope = JSON.parse(readFileSync(stateFile, 'utf8'))
      assert.equal(authentic(envelope, keys.publicKey), true)
      const stored = JSON.parse(envelope.payload)
      const slot = provider === 'provider-a' ? 0 : 1
      const entry = stored.rounds[0].reviewers[slot].attempts.find(a => a.session === session)
      assert.ok(entry)
      assert.equal(entry.state, 'reserved')
      observed.push(provider)
      return makeResponse(plan, ['source.rs'], 'approve', [])
    }
  })
  assert.deepEqual(observed.sort(), ['provider-a', 'provider-b'])
})

test('a failed reservation write prevents process creation', async t => {
  const { dir, keys, stateFile, record } = makeV2Store(t)
  const plan = makePlan({ round: 1 })
  const round = makeRoundState(plan)
  record.rounds.push(round)
  let launches = 0
  await assert.rejects(
    () => collectRound({
      record, round, plan, changed: ['source.rs'], diff: 'diff',
      folder: dir, priorBySlot: [[], []], env: {},
      persist: () => { throw new Error('disk_full') },
      stateFile, publicKey: keys.publicKey, models: testModels,
      invoke: async () => {
        launches++
        return makeResponse(plan, ['source.rs'], 'approve', [])
      }
    }),
    /disk_full/
  )
  assert.equal(launches, 0)
  assert.equal(round.reviewers[0].attempts.length, 0)
  assert.equal(round.reviewers[1].attempts.length, 0)
})

test('restart after reservation consumes the reserved attempt', t => {
  const { record, persist, reload } = makeV2Store(t)
  const plan = makePlan({ round: 1 })
  const round = makeRoundState(plan)
  round.reviewers[0].attempts.push({
    attempt: 1, session: 'res-a1', generation: 1, head, mergeBase: base, manifest: manifest1, started: 10, state: 'reserved'
  })
  round.reviewers[1].attempts.push({
    attempt: 1, session: 'res-b1', generation: 1, head, mergeBase: base, manifest: manifest1, started: 10, finished: 11, state: 'responded', verdict: 'approve', raw_sha256: rawHash, findings: []
  })
  record.rounds.push(round)
  persist()

  const loaded = reload().record
  assert.equal(nextReview(loaded, head, base).action, 'recover')
  assert.equal(recoverInterrupted(loaded, 20), true)
  loaded.revision += 1
  assert.equal(loaded.rounds[0].reviewers[0].attempts[0].state, 'failed')
  assert.equal(loaded.rounds[0].reviewers[0].attempts[0].reason, 'interrupted')
  assert.equal(loaded.rounds[0].reviewers[0].attempts.length, 1)
  assert.equal(loaded.rounds[0].reviewers[1].attempts[0].state, 'responded')
  const planNext = nextReview(loaded, head, base)
  assert.deepEqual(planNext.pendingSlots, [0])
  assert.equal(planNext.round, 1)
})

test('restart after process creation cannot restore capacity', t => {
  const { record, persist, reload } = makeV2Store(t)
  const plan = makePlan({ round: 1 })
  const round = makeRoundState(plan)
  round.reviewers[0].attempts.push(
    { attempt: 1, session: 'r1', generation: 1, head, mergeBase: base, manifest: manifest1, started: 10, finished: 12, state: 'failed', reason: 'timeout' },
    { attempt: 2, session: 'r2', generation: 1, head, mergeBase: base, manifest: manifest1, started: 13, state: 'reserved' }
  )
  record.rounds.push(round)
  persist()

  const loaded = reload().record
  assert.equal(recoverInterrupted(loaded, 20), true)
  assert.equal(loaded.rounds[0].outcome, 'infra_human_review_required')
  assert.equal(loaded.rounds[0].reviewers[0].attempts.length, 2)
  assert.throws(() => nextReview(loaded, head, base), err => err.code === 'infra_human_review_required')
})

test('parallel settlements preserve both signed responses', async t => {
  const { dir, keys, stateFile, record, persist, reload } = makeV2Store(t)
  const plan = makePlan({ round: 1 })
  const round = makeRoundState(plan)
  record.rounds.push(round)
  const finding = { severity: 'major', path: 'source.rs', line: 2, message: 'race' }
  let releaseFirst
  const gate = new Promise(resolve => { releaseFirst = resolve })
  const invoke = async ({ provider }) => {
    if (provider === 'provider-a') {
      await gate
      return makeResponse(plan, ['source.rs'], 'request_changes', [finding])
    }
    const resp = makeResponse(plan, ['source.rs'], 'approve', [])
    setImmediate(() => releaseFirst())
    return resp
  }
  const result = await collectRound({
    record, round, plan, changed: ['source.rs'], diff: 'diff',
    folder: dir, priorBySlot: [[], []], env: {}, persist, stateFile, publicKey: keys.publicKey,
    models: testModels, invoke
  })
  assert.equal(result.approved, false)
  round.outcome = 'changes_requested'
  persist()
  const loaded = reload().record
  assert.equal(loaded.rounds[0].reviewers[0].attempts[0].verdict, 'request_changes')
  assert.equal(loaded.rounds[0].reviewers[1].attempts[0].verdict, 'approve')
})

test('scope changes invalidate every partial approval', t => {
  const scenarios = [
    [head2, base, manifest1],
    [head, base2, manifest1],
    [head, base, manifest2]
  ]
  for (const [nextHead, nextBase, nextManifest] of scenarios) {
    const { record, persist, reload } = makeV2Store(t)
    const plan = makePlan({ round: 1 })
    const round = makeRoundState(plan)
    round.reviewers[0].attempts.push({
      attempt: 1, session: 's-a1', generation: 1, head, mergeBase: base, manifest: manifest1, started: 1, finished: 2, state: 'responded', verdict: 'approve', raw_sha256: rawHash, findings: []
    })
    round.reviewers[1].attempts.push({
      attempt: 1, session: 's-b1', generation: 1, head, mergeBase: base, manifest: manifest1, started: 1, finished: 2, state: 'failed', reason: 'timeout'
    })
    record.rounds.push(round)
    persist()
    const next = nextReview(reload().record, nextHead, nextBase, nextManifest)
    assert.equal(next.round, 1)
    assert.equal(next.scopeChanged, true)
    assert.equal(next.generation, 2)
    assert.deepEqual(next.pendingSlots, [0, 1])
  }
})

test('returning to an earlier head cannot revive an approval', async t => {
  const { dir, keys, stateFile, record, persist, reload } = makeV2Store(t)
  const plan0 = makePlan({ round: 1, head_sha: head, manifest_sha256: manifest1 })
  const round = makeRoundState(plan0)
  round.reviewers[0].attempts.push({
    attempt: 1, session: 's-a1', generation: 1, head, mergeBase: base, manifest: manifest1, started: 1, finished: 2, state: 'responded', verdict: 'approve', raw_sha256: rawHash, findings: []
  })
  round.reviewers[1].attempts.push({
    attempt: 1, session: 's-b1', generation: 1, head, mergeBase: base, manifest: manifest1, started: 1, finished: 2, state: 'failed', reason: 'timeout'
  })
  record.rounds.push(round)
  round.generation = 2
  round.head = head2
  round.manifest = manifest2
  persist()
  round.generation = 3
  round.head = head
  round.manifest = manifest1
  persist()
  const next = nextReview(reload().record, head, base, manifest1)
  assert.deepEqual(next.pendingSlots, [0, 1])
  assert.equal(next.round, 1)
  const calls = []
  await collectRound({
    record, round, plan: plan0, changed: ['source.rs'], diff: 'diff',
    folder: dir, priorBySlot: [[], []], env: {}, persist, stateFile, publicKey: keys.publicKey,
    models: testModels,
    invoke: async ({ provider }) => {
      calls.push(provider)
      return makeResponse(plan0, ['source.rs'], 'approve', [])
    }
  })
  assert.deepEqual(calls.sort(), ['provider-a', 'provider-b'])
  assert.equal(round.reviewers[0].attempts.length, 2)
  assert.equal(round.reviewers[1].attempts.length, 2)
})

test('accepted request_changes before scope change persists even if both approve new target', async t => {
  const { dir, keys, stateFile, record, persist } = makeV2Store(t)
  const plan = makePlan({ round: 1, head_sha: head2, manifest_sha256: manifest2 })
  const round = makeRoundState(plan, { generation: 2, changesSeen: true })
  round.reviewers[0].attempts.push({
    attempt: 1, session: 's-a1', generation: 1, head, mergeBase: base, manifest: manifest1, started: 1, finished: 2, state: 'responded', verdict: 'request_changes', raw_sha256: rawHash, findings: [{ severity: 'major', path: 'source.rs', line: 5, message: 'prior defect' }]
  })
  round.reviewers[1].attempts.push({
    attempt: 1, session: 's-b1', generation: 1, head, mergeBase: base, manifest: manifest1, started: 1, finished: 2, state: 'failed', reason: 'timeout'
  })
  record.rounds.push(round)
  persist()
  const result = await collectRound({
    record, round, plan, changed: ['source.rs'], diff: 'diff',
    folder: dir, priorBySlot: [[], []], env: {}, persist, stateFile, publicKey: keys.publicKey,
    models: testModels,
    invoke: async () => makeResponse(plan, ['source.rs'], 'approve', [])
  })
  assert.equal(result.changesSeen, true)
  assert.equal(result.approved, false)
  round.outcome = 'changes_requested'
  persist()
  assert.equal(round.outcome, 'changes_requested')
  assert.throws(() => {
    round.outcome = 'passed'
    validateHistory(record, { number: 9, ...cfg }, keys.publicKey)
  }, /invalid_history/)
})

test('target changes never replenish execution capacity', t => {
  const { record, persist, reload } = makeV2Store(t)
  const round = makeRoundState(makePlan({ round: 1 }))
  round.reviewers[0].attempts.push(
    { attempt: 1, session: 'a1', generation: 1, head, mergeBase: base, manifest: manifest1, started: 1, finished: 2, state: 'responded', verdict: 'approve', raw_sha256: rawHash, findings: [] },
    { attempt: 2, session: 'a2', generation: 2, head: head2, mergeBase: base, manifest: manifest2, started: 3, finished: 4, state: 'failed', reason: 'timeout' }
  )
  round.generation = 2
  round.head = head2
  round.manifest = manifest2
  record.rounds.push(round)
  persist()
  const holdAction = nextReview(reload().record, '9'.repeat(40), base, manifest3)
  assert.equal(holdAction.action, 'infra_hold')
  assert.equal(holdAction.scopeChanged, true)
  assert.equal(holdAction.generation, 3)
  round.generation = holdAction.generation
  round.head = '9'.repeat(40)
  round.manifest = manifest3
  round.outcome = 'infra_human_review_required'
  round.infraHold = holdAction.detail
  persist()
  assert.throws(() => nextReview(reload().record, head2, base, manifest2), err => err instanceof ReviewError && err.code === 'infra_human_review_required')
  assert.equal(summarize([reload().record]).infraEscalated, 1)
})

test('round three infrastructure failure retains its retry', async t => {
  const { dir, keys, stateFile, record, persist, reload } = makeV2Store(t)
  const finding = { severity: 'major', path: 'source.rs', line: 1, message: 'issue' }
  for (let r = 1; r <= 2; r++) {
    const plan = makePlan({ round: r, head_sha: String(r).repeat(40), manifest_sha256: String(r).repeat(64) })
    record.rounds.push(makeRoundState(plan, {
      outcome: 'changes_requested',
      changesSeen: true,
      reviewers: [
        { slot: 0, provider: 'provider-a', model: 'model-a', attempts: [{ attempt: 1, session: 'r' + r + 'a', generation: 1, head: plan.head_sha, mergeBase: base, manifest: plan.manifest_sha256, started: 1, finished: 2, state: 'responded', verdict: 'request_changes', raw_sha256: rawHash, findings: [finding] }] },
        { slot: 1, provider: 'provider-b', model: 'model-b', attempts: [{ attempt: 1, session: 'r' + r + 'b', generation: 1, head: plan.head_sha, mergeBase: base, manifest: plan.manifest_sha256, started: 1, finished: 2, state: 'responded', verdict: 'approve', raw_sha256: rawHash, findings: [] }] }
      ]
    }))
  }
  const plan3 = makePlan({ round: 3, head_sha: '3'.repeat(40), manifest_sha256: '3'.repeat(64) })
  const round3 = makeRoundState(plan3)
  record.rounds.push(round3)
  let bCalls = 0
  const result = await collectRound({
    record, round: round3, plan: plan3, changed: ['source.rs'], diff: 'diff',
    folder: dir, priorBySlot: [[], []], env: {}, persist, stateFile, publicKey: keys.publicKey,
    models: testModels,
    invoke: async ({ provider }) => {
      if (provider === 'provider-b' && ++bCalls === 1) throw new ReviewError('timeout')
      return makeResponse(plan3, ['source.rs'], 'approve', [])
    }
  })
  assert.equal(result.approved, true)
  round3.outcome = 'passed'
  persist()
  assert.equal(reload().record.rounds[2].round, 3)
  assert.equal(reload().record.rounds[2].reviewers[1].attempts.length, 2)
})

test('approved regression retry consumes no reviewer capacity', t => {
  const { record, persist, reload } = makeV2Store(t)
  const plan = makePlan({ round: 3 })
  for (let r = 1; r <= 2; r++) {
    const p = makePlan({ round: r, head_sha: String(r).repeat(40), manifest_sha256: String(r).repeat(64) })
    record.rounds.push(makeRoundState(p, {
      outcome: 'changes_requested',
      changesSeen: true,
      reviewers: [
        { slot: 0, provider: 'provider-a', model: 'model-a', attempts: [{ attempt: 1, session: 'x' + r + 'a', generation: 1, head: p.head_sha, mergeBase: base, manifest: p.manifest_sha256, started: 1, finished: 2, state: 'responded', verdict: 'request_changes', raw_sha256: rawHash, findings: [{ severity: 'major', path: 'source.rs', line: 1, message: 'm' }] }] },
        { slot: 1, provider: 'provider-b', model: 'model-b', attempts: [{ attempt: 1, session: 'x' + r + 'b', generation: 1, head: p.head_sha, mergeBase: base, manifest: p.manifest_sha256, started: 1, finished: 2, state: 'responded', verdict: 'approve', raw_sha256: rawHash, findings: [] }] }
      ]
    }))
  }
  record.rounds.push(makeRoundState(plan, {
    outcome: 'verification_failed',
    reviewers: [
      { slot: 0, provider: 'provider-a', model: 'model-a', attempts: [{ attempt: 1, session: 'x3a', generation: 1, head, mergeBase: base, manifest: manifest1, started: 1, finished: 2, state: 'responded', verdict: 'approve', raw_sha256: rawHash, findings: [] }] },
      { slot: 1, provider: 'provider-b', model: 'model-b', attempts: [{ attempt: 1, session: 'x3b', generation: 1, head, mergeBase: base, manifest: manifest1, started: 1, finished: 2, state: 'responded', verdict: 'approve', raw_sha256: rawHash, findings: [] }] }
    ]
  }))
  persist()
  const next = nextReview(reload().record, head, base, manifest1)
  assert.equal(next.round, 3)
  assert.equal(next.approvals.length, 2)
  assert.equal(next.pendingSlots, undefined)
})

test('legacy terminal history remains terminal', () => {
  const legacyNeedsHuman = [
    { round: 1, head, mergeBase: base, reviewed: true, outcome: 'changes_requested' },
    { round: 2, head: head2, mergeBase: base, reviewed: true, outcome: 'changes_requested' },
    { round: 3, head: 'e'.repeat(40), mergeBase: base, reviewed: true, outcome: 'needs_human' }
  ]
  assert.throws(() => nextReview(legacyNeedsHuman, '9'.repeat(40), base), err => err.code === 'human_review_required')
  const legacyThreeConsumed = [
    { round: 1, head, mergeBase: base, reviewed: true, outcome: 'changes_requested' },
    { round: 2, head: head2, mergeBase: base, reviewed: true, outcome: 'changes_requested' },
    { round: 3, head: 'e'.repeat(40), mergeBase: base, reviewed: true, outcome: 'changes_requested' }
  ]
  assert.throws(() => nextReview(legacyThreeConsumed, '9'.repeat(40), base), err => err.code === 'human_review_required')
  const legacyCrCrIncomplete = [
    { round: 1, head, mergeBase: base, reviewed: true, outcome: 'changes_requested' },
    { round: 2, head: head2, mergeBase: base, reviewed: true, outcome: 'changes_requested' },
    { head: 'e'.repeat(40), outcome: 'incomplete' }
  ]
  assert.throws(() => nextReview(legacyCrCrIncomplete, 'e'.repeat(40), base), err => err.code === 'human_review_required')
  assert.equal(normalizeHistory({ number: 9, attempts: legacyCrCrIncomplete }).convergenceEscalated, 1)
})

test('legacy incomplete records retain their execution charges', () => {
  const oneIncomplete = [
    { round: 1, head, mergeBase: base, reviewed: true, outcome: 'changes_requested' },
    { head: head2, outcome: 'incomplete' }
  ]
  assert.deepEqual(nextReview(oneIncomplete, head2, base), { round: 2, from: head, legacyReserved: 1 })
  const twoIncompleteInfra = [
    { head: head2, outcome: 'incomplete' },
    { head: head2, outcome: 'incomplete' }
  ]
  assert.throws(() => nextReview(twoIncompleteInfra, head2, base), err => err.code === 'infra_human_review_required')
  const viewInfra = normalizeHistory({ number: 9, attempts: twoIncompleteInfra })
  assert.equal(viewInfra.legacyIncompleteRecords, 2)
  assert.equal(viewInfra.executionFailures, 0)
  assert.equal(viewInfra.infraEscalated, 1)

  const threeEntries = [
    { round: 1, head, mergeBase: base, reviewed: true, outcome: 'changes_requested' },
    { head: head2, outcome: 'incomplete' },
    { head: head2, outcome: 'incomplete' }
  ]
  assert.throws(() => nextReview(threeEntries, head2, base), err => err.code === 'human_review_required')
  const viewHold = normalizeHistory({ number: 9, attempts: threeEntries })
  assert.equal(viewHold.legacyIncompleteRecords, 2)
  assert.equal(viewHold.executionFailures, 0)
  assert.equal(viewHold.convergenceEscalated, 1)
})

test('legacy signed approvals retain their original round binding', () => {
  const gapHistory = [
    { head: head2, outcome: 'incomplete' },
    { round: 2, head, mergeBase: base, reviewed: true, outcome: 'changes_requested' }
  ]
  assert.throws(() => nextReview(gapHistory, 'e'.repeat(40), base), /human_review_required/)
})

test('corrupt or ambiguous history cannot initialize an empty budget', t => {
  const dir = tempDir(t)
  const keys = makeKeys()
  const stateFile = join(dir, 'pr-9.json')
  const checkpointFile = join(dir, 'cp-9.json')
  const floorFile = join(dir, 'fl-9.json')
  save(stateFile, { payload: '{}', signature: 'bad' })
  assert.throws(() => readHistoryChecked({ stateFile, checkpointFile, floorFile, key: keys.publicKey, cfg, number: 9 }), /invalid_history_signature/)

  const badV2 = { ...createEmptyV2History(cfg, 9, 1), rounds: [] }
  save(stateFile, seal(badV2, keys.privateKey))
  assert.throws(() => readHistoryChecked({ stateFile, checkpointFile, floorFile, key: keys.publicKey, cfg, number: 9 }), /invalid_history/)
})

test('replayed history fails the current checkpoint', t => {
  const { stateFile, checkpointFile, floorFile, record, persist, reload, keys } = makeV2Store(t)
  const plan = makePlan({ round: 1 })
  const round = makeRoundState(plan)
  round.reviewers[0].attempts.push({
    attempt: 1, session: 's1', generation: 1, head, mergeBase: base, manifest: manifest1, started: 1, finished: 2, state: 'responded', verdict: 'approve', raw_sha256: rawHash, findings: []
  })
  record.rounds.push(round)
  persist()
  const oldEnvelope = readFileSync(stateFile, 'utf8')
  const oldCheckpoint = readFileSync(checkpointFile, 'utf8')
  const oldFloor = readFileSync(floorFile, 'utf8')
  round.reviewers[1].attempts.push({
    attempt: 1, session: 's2', generation: 1, head, mergeBase: base, manifest: manifest1, started: 1, finished: 2, state: 'failed', reason: 'timeout'
  })
  persist()
  const newEnvelope = readFileSync(stateFile, 'utf8')
  writeFileSync(stateFile, oldEnvelope)
  assert.throws(() => reload(), /history_rollback/)
  writeFileSync(stateFile, newEnvelope)
  writeFileSync(checkpointFile, oldCheckpoint)
  assert.throws(() => reload(), /history_rollback/)
  writeFileSync(checkpointFile, oldCheckpoint)
  writeFileSync(floorFile, oldFloor)
  assert.throws(() => reload(), /history_rollback/)
  rmSync(stateFile)
  assert.throws(() => reload(), /history_rollback/)
  assert.throws(() => readHistoryChecked({ stateFile, checkpointFile, floorFile, key: keys.publicKey, cfg, number: 9 }), /history_rollback/)
})

test('failure reasons are independent of process message text', async t => {
  const { dir, keys, stateFile, record, persist } = makeV2Store(t)
  const plan = makePlan({ round: 1 })
  const round = makeRoundState(plan)
  record.rounds.push(round)
  const invoke = async ({ provider }) => {
    if (provider === 'provider-a') throw new ReviewError('timeout')
    throw new Error('stdout mentioned timeout and malformed_json')
  }
  await assert.rejects(() => collectRound({
    record, round, plan, changed: ['source.rs'], diff: 'diff',
    folder: dir, priorBySlot: [[], []], env: {}, persist, stateFile, publicKey: keys.publicKey,
    models: testModels, invoke
  }), err => err.code === 'infra_human_review_required')
  assert.equal(round.reviewers[0].attempts[0].reason, 'timeout')
  assert.equal(round.reviewers[1].attempts[0].reason, 'nonzero_exit')
})

test('an exhausted history cannot issue a receipt', t => {
  const { record, keys } = makeV2Store(t)
  const round = makeRoundState(makePlan({ round: 1 }), {
    outcome: 'passed',
    reviewers: [
      { slot: 0, provider: 'provider-a', model: 'model-a', attempts: [
        { attempt: 1, session: 'a1', generation: 1, head, mergeBase: base, manifest: manifest1, started: 1, finished: 2, state: 'failed', reason: 'timeout' },
        { attempt: 2, session: 'a2', generation: 1, head, mergeBase: base, manifest: manifest1, started: 3, finished: 4, state: 'failed', reason: 'timeout' }
      ] },
      { slot: 1, provider: 'provider-b', model: 'model-b', attempts: [
        { attempt: 1, session: 'b1', generation: 1, head, mergeBase: base, manifest: manifest1, started: 1, finished: 2, state: 'responded', verdict: 'approve', raw_sha256: rawHash, findings: [] }
      ] }
    ]
  })
  record.revision = 1
  record.rounds.push(round)
  assert.throws(() => validateHistory(record, { number: 9, ...cfg }, keys.publicKey), /invalid_history/)
})

test('validator rejects every inverse mutation shape', t => {
  const { keys } = makeV2Store(t)
  const makeBase = () => {
    const r = makeRoundState(makePlan({ round: 1 }), { outcome: 'incomplete' })
    r.reviewers[0].attempts.push({ attempt: 1, session: 's1', generation: 1, head, mergeBase: base, manifest: manifest1, started: 1, finished: 2, state: 'failed', reason: 'timeout' })
    return { ...createEmptyV2History(cfg, 9, 1), rounds: [r] }
  }
  const mutations = [
    ['unlimited_retry', h => {
      h.rounds[0].reviewers[0].attempts.push(
        { attempt: 2, session: 's2', generation: 1, head, mergeBase: base, manifest: manifest1, started: 3, finished: 4, state: 'failed', reason: 'timeout' },
        { attempt: 3, session: 's3', generation: 1, head, mergeBase: base, manifest: manifest1, started: 5, finished: 6, state: 'failed', reason: 'timeout' }
      )
    }],
    ['failure_opens_round', h => {
      h.rounds.push(makeRoundState(makePlan({ round: 2 })))
    }],
    ['duplicate_session', h => {
      h.rounds[0].reviewers[1].attempts.push({ attempt: 1, session: 's1', generation: 1, head, mergeBase: base, manifest: manifest1, started: 1, finished: 2, state: 'responded', verdict: 'approve', raw_sha256: rawHash, findings: [] })
    }],
    ['stale_approval_reused', h => {
      h.rounds[0].generation = 2
      h.rounds[0].outcome = 'passed'
      h.rounds[0].reviewers[0].attempts = [{ attempt: 1, session: 'sa', generation: 1, head, mergeBase: base, manifest: manifest1, started: 1, finished: 2, state: 'responded', verdict: 'approve', raw_sha256: rawHash, findings: [] }]
      h.rounds[0].reviewers[1].attempts = [{ attempt: 1, session: 'sb', generation: 2, head, mergeBase: base, manifest: manifest1, started: 1, finished: 2, state: 'responded', verdict: 'approve', raw_sha256: rawHash, findings: [] }]
    }],
    ['drop_peer_changes', h => {
      h.rounds[0].changesSeen = false
      h.rounds[0].outcome = 'passed'
      h.rounds[0].reviewers[0].attempts = [{ attempt: 1, session: 'sa1', generation: 1, head, mergeBase: base, manifest: manifest1, started: 1, finished: 2, state: 'responded', verdict: 'request_changes', raw_sha256: rawHash, findings: [{ severity: 'major', path: 'source.rs', line: 1, message: 'bug' }] }]
      h.rounds[0].reviewers[1].attempts = [{ attempt: 1, session: 'sb1', generation: 1, head, mergeBase: base, manifest: manifest1, started: 1, finished: 2, state: 'responded', verdict: 'approve', raw_sha256: rawHash, findings: [] }]
    }],
    ['infra_marked_as_convergence', h => {
      h.rounds[0].outcome = 'needs_human'
      h.rounds[0].reviewers[0].attempts.push({ attempt: 2, session: 's2', generation: 1, head, mergeBase: base, manifest: manifest1, started: 3, finished: 4, state: 'failed', reason: 'timeout' })
    }],
    ['unbacked_legacy_approved', h => {
      h.rounds[0].legacyApproved = true
      h.rounds[0].outcome = 'passed'
      h.rounds[0].approvals = [{ reviewer: { provider: 'a', model: 'm', session: 'x' }, raw_sha256: rawHash, findings: [] }, { reviewer: { provider: 'b', model: 'n', session: 'y' }, raw_sha256: rawHash, findings: [] }]
    }],
    ['reserved_in_terminal_round', h => {
      h.rounds[0].outcome = 'infra_human_review_required'
      h.rounds[0].reviewers[0].attempts.push({ attempt: 2, session: 's2', generation: 1, head, mergeBase: base, manifest: manifest1, started: 3, state: 'reserved' })
    }],
    ['bad_legacy_completed_executions', h => {
      const legacyPayload = { number: 9, attempts: [{ round: 1, head, mergeBase: base, reviewed: true, outcome: 'changes_requested' }] }
      h.legacy = { envelope: seal(legacyPayload, keys.privateKey), consumedRounds: 1, incompleteRecords: 0, completedExecutions: 0 }
      h.rounds[0].round = 2
    }],
    ['wrong_first_round_after_legacy', h => {
      const legacyPayload = { number: 9, attempts: [{ round: 1, head, mergeBase: base, reviewed: true, outcome: 'changes_requested' }] }
      h.legacy = { envelope: seal(legacyPayload, keys.privateKey), consumedRounds: 1, incompleteRecords: 0, completedExecutions: 2 }
      h.rounds[0].round = 1
    }]
  ]
  for (const [name, mutate] of mutations) {
    const h = makeBase()
    mutate(h)
    assert.throws(() => validateHistory(h, { number: 9, ...cfg }, keys.publicKey), /invalid_history/, name)
  }
})

test('metrics separates completed rounds, execution failures and human holds', () => {
  const mkResp = (session, verdict = 'approve', findings = []) => ({
    attempt: 1, session, generation: 1, head, mergeBase: base, manifest: manifest1,
    started: 1, finished: 2, state: 'responded', verdict, raw_sha256: rawHash, findings
  })
  const mkFail = (attempt, session, reason = 'timeout') => ({
    attempt, session, generation: 1, head, mergeBase: base, manifest: manifest1,
    started: attempt * 2, finished: attempt * 2 + 1, state: 'failed', reason
  })
  const bothApprove = {
    ...createEmptyV2History(cfg, 1, 1),
    rounds: [makeRoundState(makePlan({ round: 1 }), {
      outcome: 'passed',
      reviewers: [
        { slot: 0, provider: 'provider-a', model: 'model-a', attempts: [mkResp('p1-a1')] },
        { slot: 1, provider: 'provider-b', model: 'model-b', attempts: [mkResp('p1-b1')] }
      ]
    })]
  }
  const regressionFailed = {
    ...createEmptyV2History(cfg, 2, 1),
    rounds: [makeRoundState(makePlan({ round: 1 }), {
      outcome: 'verification_failed',
      reviewers: [
        { slot: 0, provider: 'provider-a', model: 'model-a', attempts: [mkResp('p2-a1')] },
        { slot: 1, provider: 'provider-b', model: 'model-b', attempts: [mkResp('p2-b1')] }
      ]
    })]
  }
  const infraHold = {
    ...createEmptyV2History(cfg, 3, 1),
    rounds: [makeRoundState(makePlan({ round: 1 }), {
      outcome: 'infra_human_review_required',
      reviewers: [
        { slot: 0, provider: 'provider-a', model: 'model-a', attempts: [mkResp('p3-a1')] },
        { slot: 1, provider: 'provider-b', model: 'model-b', attempts: [mkFail(1, 'p3-b1', 'timeout'), mkFail(2, 'p3-b2', 'spawn_failed')] }
      ]
    })]
  }
  const stats = summarize([bothApprove, regressionFailed, infraHold])
  assert.equal(stats.prs, 3)
  assert.equal(stats.completedRounds, 2)
  assert.equal(stats.executionAttempts, 7)
  assert.equal(stats.executionFailures, 2)
  assert.equal(stats.executionRetries, 1)
  assert.deepEqual(stats.executionFailuresByReason, { spawn_failed: 1, timeout: 1 })
  assert.equal(stats.convergenceEscalated, 0)
  assert.equal(stats.infraEscalated, 1)
  assert.equal(stats.escalated, 1)
  assert.equal(stats.verified.count, 1)
  assert.equal(stats.unverified, 2)
  assert.equal(summarizeHistory([bothApprove]).completedRounds, 1)
})

test('migrated legacy approved round is counted once in metrics', t => {
  const { keys } = makeV2Store(t)
  const approvals = [
    { reviewer: { provider: 'agy', model: 'gemini-4-neon-high', session: 'la' }, raw_sha256: rawHash, findings: [] },
    { reviewer: { provider: 'claude', model: 'opus', session: 'lb' }, raw_sha256: rawHash, findings: [] }
  ]
  const legacyEnvelope = seal({
    number: 9,
    attempts: [{ round: 1, head, mergeBase: base, manifest: manifest1, paths: ['source.rs'], reviewed: true, outcome: 'passed', approvals }]
  }, keys.privateKey)
  const migrated = {
    ...createEmptyV2History(cfg, 9, 1),
    legacy: { envelope: legacyEnvelope, consumedRounds: 1, incompleteRecords: 0, completedExecutions: 2 },
    rounds: [makeRoundState(makePlan({ round: 1 }), { outcome: 'passed', legacyApproved: true, approvals })]
  }
  validateHistory(migrated, { number: 9, ...cfg }, keys.publicKey)
  const stats = summarize([migrated])
  assert.equal(stats.completedRounds, 1)
  assert.equal(stats.reviewedAgain.count, 0)
  assert.equal(stats.verified.count, 1)
})

test('dual-slot reservation failure rolls back both slots atomically', async t => {
  const { dir, keys, stateFile, record } = makeV2Store(t)
  const plan = makePlan({ round: 1 })
  const round = makeRoundState(plan)
  record.rounds.push(round)
  await assert.rejects(
    () => collectRound({
      record, round, plan, changed: ['source.rs'], diff: 'diff',
      folder: dir, priorBySlot: [[], []], env: {},
      persist: () => { throw new Error('disk_error') },
      stateFile, publicKey: keys.publicKey, models: testModels,
      invoke: async () => makeResponse(plan, ['source.rs'], 'approve', [])
    }),
    /disk_error/
  )
  assert.equal(round.reviewers[0].attempts.length, 0)
  assert.equal(round.reviewers[1].attempts.length, 0)
})

test('pre-spawn directory error propagates instead of fabricating nonzero_exit', async t => {
  const dir = tempDir(t)
  const badFolder = join(dir, 'blocker')
  writeFileSync(badFolder, 'not-a-dir')
  await assert.rejects(
    () => reviewAttempt({
      modelSpec: testModels[0],
      plan: makePlan({ round: 1 }),
      changed: ['source.rs'],
      prompt: 'p',
      session: 's-bad',
      folder: badFolder,
      env: {},
      invoke: async () => makeResponse(makePlan({ round: 1 }), ['source.rs'], 'approve', [])
    }),
    err => !(err instanceof ReviewError)
  )
})

test('in-flight target change records target_changed instead of leaving reserved attempt', async t => {
  const { dir, keys, stateFile, record, persist } = makeV2Store(t)
  const plan = makePlan({ round: 1 })
  const round = makeRoundState(plan)
  record.rounds.push(round)
  await collectRound({
    record, round, plan, changed: ['source.rs'], diff: 'diff',
    folder: dir, priorBySlot: [[], []], env: {}, persist, stateFile, publicKey: keys.publicKey,
    models: testModels,
    invoke: async ({ provider }) => {
      if (provider === 'provider-a' && round.generation === 1) {
        round.generation = 2
        persist()
      }
      return makeResponse(plan, ['source.rs'], 'approve', [])
    }
  }).catch(() => {})
  const allAttempts = [...round.reviewers[0].attempts, ...round.reviewers[1].attempts]
  assert.ok(allAttempts.some(a => a.state === 'failed' && a.reason === 'target_changed'))
})

function makeCliFixture(t) {
  const home = realpathSync(mkdtempSync(join(tmpdir(), 'af-verify-cli-')))
  t.after(() => rmSync(home, { recursive: true, force: true }))
  const cwd = join(home, 'repo')
  mkdirSync(cwd)
  const env = { HOME: home, PATH: home + ':/usr/bin:/bin', GH_TOKEN: 'secret' }
  const git = (...args) => execFileSync('git', args, { cwd, env, encoding: 'utf8' }).trim()
  git('init', '-q')
  git('remote', 'add', 'origin', 'https://github.com/example/project.git')
  const commit = content => {
    writeFileSync(join(cwd, 'source'), content)
    git('add', 'source')
    git('-c', 'user.name=Test', '-c', 'user.email=test@example.invalid', 'commit', '-qm', content)
    return git('rev-parse', 'HEAD')
  }
  const baseSha = commit('initial')
  const head1 = commit('first')
  const head2Sha = commit('second')
  const repo = { full_name: 'example/project' }
  const statusLog = join(home, 'statuses')
  writeFileSync(statusLog, '')
  const setPr = shaVal => {
    const pull = JSON.stringify({ number: 7, state: 'open', head: { repo, sha: shaVal }, base: { repo, ref: 'main', sha: baseSha } })
    writeFileSync(join(home, 'gh'), `#!/bin/sh
case "$*" in
  "repo view"*) printf example/project ;;
  */pulls/7) printf '%s' '${pull}' ;;
  */branches/main) printf '%s' '${JSON.stringify({ commit: { sha: baseSha } })}' ;;
  */statuses/*) printf '%s\\n' "$*" >> "${statusLog}"; exit 0 ;;
  *) printf '{"default_branch":"main"}' ;;
esac
`, { mode: 0o700 })
  }
  setPr(head1)
  const standIn = String.raw`
const {readFileSync,writeFileSync}=require('node:fs')
const {createHash}=require('node:crypto')
const {AFDESK_FACTORY_EVIDENCE_DIR:folder,BASE:base_sha,HEAD:head_sha,FAIL_ROLE,PLAN_FAIL,PLAN_HUMAN,MANAGED_LOG,TOOL_ERR}=process.env
const [role,...args]=process.argv.slice(2)
const print=value=>console.log(JSON.stringify(value))
const sha=buf=>createHash('sha256').update(buf).digest('hex')
if (role!=='tools') {
  if (FAIL_ROLE===role) process.exit(1)
  print({...JSON.parse(args.at(-1).split('\n').find(line=>line.startsWith('{"head_sha"'))),verdict:'approve'})
} else if (args.includes('--plan')) {
  if (PLAN_HUMAN) { process.stderr.write('verify-change: human_review_required\n'); process.exit(1) }
  if (PLAN_FAIL) process.exit(1)
  print({head_sha,base_sha,manifest_sha256:'a'.repeat(64),round:Number(args[args.indexOf('--round')+1]),paths:['source']})
} else {
  if (!args.includes('--managed')) { process.stderr.write('verify-change: missing_managed_flag\n'); process.exit(1) }
  const managed=JSON.parse(readFileSync(0,'utf8'))
  const round=Number(args[args.indexOf('--round')+1])
  if (managed.schema!=='af-local-review-execution/1' || managed.round!==round || managed.head!==head_sha || managed.mergeBase!==base_sha ||
    !Number.isInteger(managed.generation) || managed.generation<1 ||
    typeof managed.manifest!=='string' || !/^[0-9a-f]{64}$/.test(managed.manifest) ||
    !Array.isArray(managed.reviewers) || managed.reviewers.length!==2) {
    process.stderr.write('verify-change: invalid_managed_execution\n'); process.exit(1)
  }
  const actualHistory=readFileSync(managed.historyPath)
  if (sha(actualHistory)!==managed.historyDigest) {
    process.stderr.write('verify-change: managed_history_mismatch\n'); process.exit(1)
  }
  const pos=args.filter(a=>a!=='--managed' && a!=='--round' && a!==String(round))
  const [project,run,left,right]=pos.slice(2,6)
  const files=[left,right]
  for (const rv of managed.reviewers) {
    if (!Number.isInteger(rv.slot) || (rv.slot!==0 && rv.slot!==1) ||
      !Number.isInteger(rv.attempt) || rv.attempt<1 || rv.attempt>2 ||
      typeof rv.session!=='string' || rv.session.length===0 ||
      typeof rv.submissionDigest!=='string' ||
      sha(readFileSync(files[rv.slot]))!==rv.submissionDigest) {
      process.stderr.write('verify-change: managed_submission_mismatch\n'); process.exit(1)
    }
  }
  if (MANAGED_LOG) writeFileSync(MANAGED_LOG, JSON.stringify({args,managed}))
  if (TOOL_ERR) { process.stderr.write('verify-change: '+TOOL_ERR+'\n'); process.exit(1) }
  const report='d'.repeat(64)
  const name=sha([project,run,head_sha].join('\0'))
  writeFileSync(folder+'/'+name+'.json',JSON.stringify({target:{project,run,head:head_sha},regressions:2,report}))
  print({head_sha,base_sha,regressions:2,report_sha256:report})
}
`
  writeFileSync(join(home, 'stand-in.cjs'), standIn)
  const script = (name, body) => writeFileSync(join(home, name), '#!/bin/sh\n' + body + '\n', { mode: 0o700 })
  for (const [name, role] of [['tools', 'tools'], ['claude', 'claude'], ['agy', 'agy']]) {
    script(name, `exec "${process.execPath}" "${home}/stand-in.cjs" ${role} "$@"`)
  }
  const store = join(home, '.local', 'state', 'agent-flow', 'afdesk', digest('fixture'))
  const trust = join(home, '.agentflow-desk', 'verified-projects', digest('fixture'))
  const installRes = spawnSync(process.execPath, [fileURLToPath(new URL('verify.mjs', import.meta.url)), 'install', 'fixture', join(home, 'tools')], { cwd, env, encoding: 'utf8' })
  assert.equal(installRes.status, 0, installRes.stderr)
  script('git', '[ "$1" = fetch ] && exit 0\nexec /usr/bin/git "$@"')
  const runVerify = (args, extra = {}) => spawnSync(process.execPath, [join(store, 'verify.mjs'), ...args], {
    cwd, env: { ...env, BASE: baseSha, HEAD: head1, ...extra }, encoding: 'utf8'
  })
  const historyPath = join(store, 'pr-7.json')
  const sign = value => seal(value, readFileSync(join(store, 'signing.pem')))
  return { home, cwd, store, trust, baseSha, head1, head2Sha, git, setPr, runVerify, historyPath, statusLog, sign }
}

test('execute persists infra hold across H1 -> H2 -> H1 and never revives approval', t => {
  const { baseSha, head1, head2Sha, git, setPr, runVerify, historyPath, store } = makeCliFixture(t)
  git('checkout', '-q', head1)
  const r1 = runVerify(['7', 't1'], { FAIL_ROLE: 'claude' })
  assert.equal(r1.status, 1)
  assert.match(r1.stderr, /infra_human_review_required/)
  const firstStored = JSON.parse(JSON.parse(readFileSync(historyPath, 'utf8')).payload)
  assert.equal(firstStored.rounds[0].outcome, 'infra_human_review_required')
  assert.equal(firstStored.rounds[0].reviewers[1].attempts.length, 2)

  git('checkout', '-q', head2Sha)
  setPr(head2Sha)
  const r2 = runVerify(['7', 't2'], { HEAD: head2Sha })
  assert.equal(r2.status, 1)
  assert.match(r2.stderr, /infra_human_review_required/)

  git('checkout', '-q', head1)
  setPr(head1)
  const r3 = runVerify(['7', 't3'], { HEAD: head1 })
  assert.equal(r3.status, 1)
  assert.match(r3.stderr, /infra_human_review_required/)

  const metricsRes = spawnSync(process.execPath, [join(store, 'verify.mjs'), 'metrics'], {
    cwd: join(store, '../../../../..', 'repo'),
    env: { HOME: join(store, '../../../../..'), PATH: process.env.PATH },
    encoding: 'utf8'
  })
  assert.equal(metricsRes.status, 0, metricsRes.stderr)
  assert.equal(JSON.parse(metricsRes.stdout).infraEscalated, 1)
  assert.equal(baseSha.length, 40)
})

test('execute persists infra hold on scope change when one reviewer is already exhausted', t => {
  const { baseSha, head1, head2Sha, git, setPr, runVerify, historyPath, store, trust, sign } = makeCliFixture(t)
  git('checkout', '-q', head1)
  const cpPath = join(trust, 'checkpoints', 'pr-7.json')
  const flPath = join(store, 'floors', 'pr-7.json')
  const m1 = 'a'.repeat(64)
  const seeded = {
    schema: 'af-local-review-history/2',
    number: 7,
    project: 'fixture',
    repo: 'example/project',
    branch: 'main',
    revision: 1,
    rounds: [{
      round: 1,
      head: head1,
      mergeBase: baseSha,
      manifest: m1,
      generation: 1,
      paths: ['source'],
      started: 1800000000,
      outcome: 'incomplete',
      changesSeen: false,
      reviewers: [
        { slot: 0, provider: 'agy', model: 'gemini-4-neon-high', attempts: [
          { attempt: 1, session: 's-a1', generation: 1, head: head1, mergeBase: baseSha, manifest: m1, started: 1800000000, finished: 1800000001, state: 'failed', reason: 'timeout' },
          { attempt: 2, session: 's-a2', generation: 1, head: head1, mergeBase: baseSha, manifest: m1, started: 1800000002, finished: 1800000003, state: 'responded', verdict: 'approve', raw_sha256: rawHash, findings: [] }
        ] },
        { slot: 1, provider: 'claude', model: 'opus', attempts: [
          { attempt: 1, session: 's-b1', generation: 1, head: head1, mergeBase: baseSha, manifest: m1, started: 1800000000, finished: 1800000001, state: 'failed', reason: 'timeout' }
        ] }
      ]
    }]
  }
  const env = sign(seeded)
  const hSha = digest(JSON.stringify(env))
  mkdirSync(join(trust, 'checkpoints'), { recursive: true, mode: 0o700 })
  mkdirSync(join(store, 'floors'), { recursive: true, mode: 0o700 })
  save(historyPath, env)
  save(cpPath, sign({ schema: 'af-local-review-checkpoint/1', project: 'fixture', repo: 'example/project', branch: 'main', number: 7, revision: 1, history_sha256: hSha }))
  save(flPath, sign({ schema: 'af-local-review-floor/1', number: 7, revision: 1, history_sha256: hSha }))

  git('checkout', '-q', head2Sha)
  setPr(head2Sha)
  const moveRes = runVerify(['7', 't-move'], { HEAD: head2Sha })
  assert.equal(moveRes.status, 1)
  assert.match(moveRes.stderr, /infra_human_review_required/)
  const afterMove = JSON.parse(JSON.parse(readFileSync(historyPath, 'utf8')).payload)
  assert.equal(afterMove.rounds[0].outcome, 'infra_human_review_required')
  assert.equal(afterMove.rounds[0].generation, 2)
  assert.equal(afterMove.rounds[0].head, head2Sha)

  git('checkout', '-q', head1)
  setPr(head1)
  const backRes = runVerify(['7', 't-back'], { HEAD: head1 })
  assert.equal(backRes.status, 1)
  assert.match(backRes.stderr, /infra_human_review_required/)
})

test('execute retries regression on legacy verification_failed approvals and handles missing manifest safely', t => {
  const { baseSha, head1, git, runVerify, historyPath, store, trust, sign } = makeCliFixture(t)
  git('checkout', '-q', head1)
  const approvals = [
    { reviewer: { provider: 'agy', model: 'gemini-4-neon-high', session: 'la' }, raw_sha256: rawHash, findings: [] },
    { reviewer: { provider: 'claude', model: 'opus', session: 'lb' }, raw_sha256: rawHash, findings: [] }
  ]
  save(historyPath, sign({
    number: 7,
    attempts: [{ round: 1, head: head1, mergeBase: baseSha, manifest: 'a'.repeat(64), paths: ['source'], reviewed: true, outcome: 'verification_failed', approvals }]
  }))
  const retryRes = runVerify(['7', 'legacy-retry'])
  assert.equal(retryRes.status, 0, retryRes.stderr)
  assert.equal(JSON.parse(retryRes.stdout).ready, true)

  rmSync(historyPath)
  rmSync(join(store, 'floors', 'pr-7.json'), { force: true })
  rmSync(join(trust, 'checkpoints', 'pr-7.json'), { force: true })
  const noManifest = sign({
    number: 7,
    attempts: [{ round: 1, head: head1, mergeBase: baseSha, paths: ['source'], reviewed: true, outcome: 'passed', approvals }]
  })
  save(historyPath, noManifest)
  const before = readFileSync(historyPath, 'utf8')
  const noManRes = runVerify(['7', 'legacy-no-manifest'])
  assert.equal(noManRes.status, 1)
  assert.match(noManRes.stderr, /review_scope_changed/)
  assert.equal(readFileSync(historyPath, 'utf8'), before)

  save(historyPath, sign({
    number: 7,
    attempts: [{ round: 1, head: head1, mergeBase: baseSha, manifest: 'a'.repeat(64), paths: ['source'], reviewed: true, outcome: 'passed', approvals }]
  }))
  const planFailRes = runVerify(['7', 'legacy-plan-fail'], { PLAN_FAIL: '1' })
  assert.equal(planFailRes.status, 1)
  const retryAfterFail = runVerify(['7', 'legacy-after-plan-fail'])
  assert.equal(retryAfterFail.status, 0, retryAfterFail.stderr)
  assert.equal(JSON.parse(retryAfterFail.stdout).ready, true)
})

test('execute posts manual review status when tool reports human_review_required', t => {
  const { head1, git, runVerify, statusLog } = makeCliFixture(t)
  git('checkout', '-q', head1)
  const res = runVerify(['7', 'policy-hold'], { PLAN_HUMAN: '1' })
  assert.equal(res.status, 1)
  assert.match(res.stderr, /human_review_required/)
  assert.match(readFileSync(statusLog, 'utf8'), /Manual review required after hold/)
})

test('execute opens round two after approved round when head advances and validator blocks same-target reopen', t => {
  const { baseSha, head1, head2Sha, git, setPr, runVerify, historyPath, store } = makeCliFixture(t)
  const { keys } = makeV2Store(t)
  git('checkout', '-q', head1)
  const r1 = runVerify(['7', 't-r1'])
  assert.equal(r1.status, 0, r1.stderr)
  assert.equal(JSON.parse(r1.stdout).round, 1)

  git('checkout', '-q', head2Sha)
  setPr(head2Sha)
  const r2 = runVerify(['7', 't-r2'], { HEAD: head2Sha })
  assert.equal(r2.status, 0, r2.stderr)
  assert.equal(JSON.parse(r2.stdout).round, 2)

  const stored = JSON.parse(JSON.parse(readFileSync(historyPath, 'utf8')).payload)
  assert.equal(stored.rounds.length, 2)
  assert.equal(stored.rounds[0].outcome, 'passed')
  assert.equal(stored.rounds[1].outcome, 'passed')
  validateHistory(stored, { number: 7, project: 'fixture', repo: 'example/project', branch: 'main' }, undefined)

  const metricsRes = spawnSync(process.execPath, [join(store, 'verify.mjs'), 'metrics'], {
    cwd: join(store, '../../../../..', 'repo'),
    env: { HOME: join(store, '../../../../..'), PATH: process.env.PATH },
    encoding: 'utf8'
  })
  assert.equal(metricsRes.status, 0, metricsRes.stderr)
  const stats = JSON.parse(metricsRes.stdout)
  assert.equal(stats.completedRounds, 2)
  assert.equal(stats.reviewedAgain.count, 1)

  const sameTarget = structuredClone(stored)
  sameTarget.rounds[1].head = head1
  sameTarget.rounds[1].mergeBase = baseSha
  assert.throws(() => validateHistory(sameTarget, { number: 7, project: 'fixture', repo: 'example/project', branch: 'main' }, undefined), /invalid_history/)

  const badLegacy = {
    ...createEmptyV2History(cfg, 9, 1),
    legacy: { envelope: seal({ number: 9, attempts: [{ round: 1, head, mergeBase: base, reviewed: true, outcome: 'changes_requested' }] }, keys.privateKey), consumedRounds: 1, incompleteRecords: 0 },
    rounds: [makeRoundState(makePlan({ round: 2 }))]
  }
  assert.throws(() => validateHistory(badLegacy, { number: 9, ...cfg }, keys.publicKey), /invalid_history/)
  const truthyLegacy = structuredClone(stored)
  truthyLegacy.rounds = [{ ...truthyLegacy.rounds[0], legacyApproved: 1, approvals: [{}, {}] }]
  const nextTruthy = nextReview(truthyLegacy, head1, baseSha)
  assert.equal(nextTruthy.approvals?.length, 2)
  truthyLegacy.rounds[0].reviewers[0].attempts = []
  assert.equal(nextReview(truthyLegacy, head1, baseSha).approvals, undefined)
  const nonFinalLegacyApprove = [
    { round: 1, head, mergeBase: base, reviewed: true, outcome: 'passed', approvals: [{}, {}] },
    { head: head2, outcome: 'incomplete' }
  ]
  assert.equal(nextReview(nonFinalLegacyApprove, head, base).approvals, undefined)
})

test('collectRound marks reserved attempt failed and rethrows pre-spawn local error on attempt one', async t => {
  const { dir, keys, stateFile, record, persist, reload } = makeV2Store(t)
  const badFolder = join(dir, 'not-a-dir')
  writeFileSync(badFolder, 'x')
  const plan = makePlan({ round: 1 })
  const round = makeRoundState(plan)
  record.rounds.push(round)
  await assert.rejects(
    () => collectRound({
      record, round, plan, changed: ['source.rs'], diff: 'diff',
      folder: badFolder, priorBySlot: [[], []], env: {}, persist, stateFile, publicKey: keys.publicKey,
      models: testModels, invoke: async () => makeResponse(plan, ['source.rs'], 'approve', [])
    }),
    err => !(err instanceof ReviewError) && err.code === 'EEXIST' || err.code === 'ENOTDIR' || /unsafe_directory/.test(err.message)
  )
  const stored = reload().record
  assert.equal(stored.rounds[0].reviewers[0].attempts.length, 1)
  assert.equal(stored.rounds[0].reviewers[1].attempts.length, 1)
  assert.equal(stored.rounds[0].reviewers[0].attempts[0].state, 'failed')
  assert.equal(stored.rounds[0].reviewers[0].attempts[0].reason, 'spawn_failed')
  assert.equal(stored.rounds[0].reviewers[1].attempts[0].state, 'failed')
})

test('execute persists legacy_infra_hold for two trailing legacy incomplete records', t => {
  const { head1, git, runVerify, historyPath, store, sign } = makeCliFixture(t)
  git('checkout', '-q', head1)
  save(historyPath, sign({
    number: 7,
    attempts: [{ head: head1, outcome: 'incomplete' }, { head: head1, outcome: 'incomplete' }]
  }))
  const res = runVerify(['7', 'legacy-infra'])
  assert.equal(res.status, 1)
  assert.match(res.stderr, /infra_human_review_required/)
  const stored = JSON.parse(JSON.parse(readFileSync(historyPath, 'utf8')).payload)
  assert.equal(stored.rounds[0].outcome, 'infra_human_review_required')
  const metricsRes = spawnSync(process.execPath, [join(store, 'verify.mjs'), 'metrics'], {
    cwd: join(store, '../../../../..', 'repo'),
    env: { HOME: join(store, '../../../../..'), PATH: process.env.PATH },
    encoding: 'utf8'
  })
  assert.equal(metricsRes.status, 0, metricsRes.stderr)
  assert.equal(JSON.parse(metricsRes.stdout).infraEscalated, 1)
})

test('execute invokes verify-change with --managed binding and propagates invariant rejection', t => {
  const { home, baseSha, head1, git, runVerify, historyPath } = makeCliFixture(t)
  git('checkout', '-q', head1)
  const logPath = join(home, 'managed-call.json')
  const okRes = runVerify(['7', 'm-ok'], { MANAGED_LOG: logPath })
  assert.equal(okRes.status, 0, okRes.stderr)
  const call = JSON.parse(readFileSync(logPath, 'utf8'))
  assert.ok(call.args.includes('--managed'))
  assert.equal(call.managed.schema, 'af-local-review-execution/1')
  assert.equal(call.managed.number, 7)
  assert.equal(call.managed.project, 'fixture')
  assert.equal(call.managed.run, 'm-ok')
  assert.equal(call.managed.round, 1)
  assert.equal(call.managed.head, head1)
  assert.equal(call.managed.mergeBase, baseSha)
  assert.equal(call.managed.historyPath, historyPath)
  assert.ok(Number.isInteger(call.managed.generation) && call.managed.generation >= 1)
  assert.equal(call.managed.manifest, 'a'.repeat(64))
  assert.equal(call.managed.reviewers.length, 2)
  for (const rv of call.managed.reviewers) {
    assert.ok(Number.isInteger(rv.attempt) && rv.attempt >= 1 && rv.attempt <= 2)
    assert.ok(typeof rv.session === 'string' && rv.session.length > 0)
  }
  assert.match(call.managed.historyDigest, /^[0-9a-f]{64}$/)
  const envBytes = readFileSync(historyPath)
  const envPayload = JSON.parse(JSON.parse(envBytes.toString('utf8')).payload)
  assert.equal(envPayload.revision, call.managed.historyRevision + 1)
  assert.equal(envPayload.rounds[0].outcome, 'passed')

  const rejRes = runVerify(['7', 'm-rej'], { TOOL_ERR: 'round_state_invariant_violation' })
  assert.equal(rejRes.status, 1)
  assert.match(rejRes.stderr, /round_state_invariant_violation/)
})
