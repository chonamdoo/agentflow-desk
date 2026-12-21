import test from 'node:test'
import assert from 'node:assert/strict'
import { generateKeyPairSync, createHash } from 'node:crypto'
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import {
  HISTORY_SCHEMA,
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
  assert.throws(() => nextReview(reload().record, '9'.repeat(40), base, manifest3), err => err.code === 'infra_human_review_required')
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
  assert.throws(() => nextReview(legacyNeedsHuman, '9'.repeat(40), base), /human_review_required/)
  const legacyThreeConsumed = [
    { round: 1, head, mergeBase: base, reviewed: true, outcome: 'changes_requested' },
    { round: 2, head: head2, mergeBase: base, reviewed: true, outcome: 'changes_requested' },
    { round: 3, head: 'e'.repeat(40), mergeBase: base, reviewed: true, outcome: 'changes_requested' }
  ]
  assert.throws(() => nextReview(legacyThreeConsumed, '9'.repeat(40), base), /human_review_required/)
})

test('legacy incomplete records retain their execution charges', () => {
  const oneIncomplete = [
    { round: 1, head, mergeBase: base, reviewed: true, outcome: 'changes_requested' },
    { head: head2, outcome: 'incomplete' }
  ]
  assert.deepEqual(nextReview(oneIncomplete, head2, base), { round: 2, from: head, legacyReserved: 1 })
  const twoIncomplete = [
    { round: 1, head, mergeBase: base, reviewed: true, outcome: 'changes_requested' },
    { head: head2, outcome: 'incomplete' },
    { head: head2, outcome: 'incomplete' }
  ]
  assert.throws(() => nextReview(twoIncomplete, head2, base), err => err.code === 'infra_human_review_required')
  const view = normalizeHistory({ number: 9, attempts: twoIncomplete })
  assert.equal(view.legacyIncompleteRecords, 2)
  assert.equal(view.executionFailures, 0)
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
  round.reviewers[1].attempts.push({
    attempt: 1, session: 's2', generation: 1, head, mergeBase: base, manifest: manifest1, started: 1, finished: 2, state: 'failed', reason: 'timeout'
  })
  persist()
  writeFileSync(stateFile, oldEnvelope)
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
    }]
  ]
  for (const [name, mutate] of mutations) {
    const h = makeBase()
    mutate(h)
    assert.throws(() => validateHistory(h, { number: 9, ...cfg }, keys.publicKey), name)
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
  assert.equal(digest('a').length, 64)
  assert.equal(MAX_EXECUTION_ATTEMPTS, 2)
  assert.equal(HISTORY_SCHEMA, 'af-local-review-history/2')
})
