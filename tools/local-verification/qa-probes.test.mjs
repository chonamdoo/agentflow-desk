import test from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { chmodSync, cpSync, existsSync, linkSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { fileStore, observePair, shrinkFailure, signature, verifyModel, verifyMutation } from './qa-probes.mjs'

const repository = fileURLToPath(new URL('../../', import.meta.url))
const A = '{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{},"meta":1 2,"botId"'
const A_VALUE = '{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","botId":"bot-a","content":{"title":"\\"botId\\"","options":[{"id":"a"}]}}'
const B = '{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{"meta":{"messageId":"genui:other"}}'
const B_NOTE = B.replace('"meta":{"messageId"', '"meta":{"note"')
const B_VALID = '{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{"title":"saved","options":[{"id":"a"}],"meta":{"messageId":"genui:other"}}}'
const C_MIXED = '{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{"botId":"bot-a","botId":null},"timestamp":1}'
const C_NEXT = '{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","botId":"bot-b","messageId":"genui:saved","content":{"kind":"choice_list","title":"t","options":[{"id":"a","title":"A"}]},"timestamp":3}'
const SAVED = 'genui:saved'
const OPEN = { [SAVED]: { open: true, owner: 'bot-a', title: 'saved', options: ['a'] } }

function outline(raw) {
  const tokens = raw.match(/"(?:\\.|[^"\\])*"|[{}[\],:]|[^\s{}[\],:"]+|"/g) ?? []
  const keys = { messageId: [], botId: [] }
  let depth = 0, dangling = null
  tokens.forEach((token, index) => {
    if ('{['.includes(token)) depth++
    if ('}]'.includes(token)) depth--
    const name = token.slice(1, -1)
    if (depth !== 1 || !'{,'.includes(tokens[index - 1]) || !Object.hasOwn(keys, name)) return
    if (tokens[index + 1] === ':' && tokens[index + 2]) keys[name].push(tokens[index + 2])
    else dangling = name
  })
  return { keys, dangling }
}

function parsed(raw) {
  try {
    return JSON.parse(raw)
  } catch {
    return null
  }
}

const strict = {
  damaged(state, raw) {
    const { keys, dangling } = outline(raw)
    if (dangling || keys.messageId.length !== 1) return
    const card = state.cards[keys.messageId[0].slice(1, -1)]
    if (card) card.open = false
  },
  mixed() {}
}
const rescan = {
  damaged(state, raw) {
    const ids = new Set([...raw.matchAll(/"messageId"\s*:\s*"([^"]*)"/g)].map(match => match[1]))
    const card = ids.size === 1 && state.cards[[...ids][0]]
    if (card) card.open = false
  },
  mixed(state, raw, id) {
    state.owners.set(id, raw.match(/"botId"\s*:\s*"([^"]*)"/)?.[1])
  }
}

function replay(reader, cards, events, restored = false) {
  let state = { cards: structuredClone(cards), owners: new Map() }
  for (const raw of events) {
    const event = parsed(raw)
    if (!event) reader.damaged(state, raw)
    else if ((raw.match(/"botId"\s*:/g) ?? []).length > 1) reader.mixed(state, raw, event.messageId)
    else {
      const bound = state.owners.get(event.messageId)
      if (!bound || !event.botId || bound === event.botId) {
        const { title, options = [] } = event.content ?? {}
        state.cards[event.messageId] = { open: true, owner: event.botId ?? state.cards[event.messageId]?.owner ?? null, title, options: options.map(option => option.id) }
      }
    }
    if (restored) state = { cards: JSON.parse(JSON.stringify(state.cards)), owners: new Map() }
  }
  return state.cards
}

const card = reader => ({ cards, events }) => {
  const { open, owner, title } = replay(reader, cards, events)[SAVED]
  return { open, owner, title }
}
const choices = (reader, restored) => ({ cards, events }) => ({ options: replay(reader, cards, events, restored)[SAVED]?.options ?? [] })
const both = reader => ({ android: card(reader), swift: card(reader) })
const routes = reader => ({ direct: choices(reader, false), restored: choices(reader, true) })
const kept = { open: true, owner: 'bot-a', title: 'saved' }
const shut = { ...kept, open: false }
const pairs = {
  A: { positive: { input: { cards: OPEN, events: [A_VALUE] }, expected: { ...kept, title: '"botId"' } }, negative: { input: { cards: OPEN, events: [A] }, expected: kept } },
  B: { positive: { input: { cards: OPEN, events: [B_VALID] }, expected: kept }, negative: { input: { cards: OPEN, events: [B] }, expected: shut } },
  note: { positive: { input: { cards: OPEN, events: [B_VALID] }, expected: kept }, negative: { input: { cards: OPEN, events: [B_NOTE] }, expected: shut } }
}
const recovery = next => ({
  positive: { input: { cards: {}, events: [C_MIXED, next] }, expected: { options: ['a'] } },
  negative: { input: { cards: {}, events: [C_MIXED] }, expected: { options: [] } }
})
const kinds = result => result.failures.map(({ subject, kind }) => [subject, kind])

test('the recorded inputs keep their exact truncation and duplicate keys', () => {
  assert.ok([A, B, B_NOTE].every(raw => parsed(raw) === null))
  assert.ok([A_VALUE, B_VALID, C_MIXED, C_NEXT].every(parsed))
  assert.ok(A.endsWith(',"botId"') && B.endsWith('"genui:other"}}'))
  assert.equal(C_MIXED.match(/"botId":/g).length, 2)
})

test('A and B fail when both platforms agree on the same wrong card', async () => {
  for (const [rule, changed] of [['A', [true, false]], ['B', [false, true]]]) {
    const good = await observePair({ rule, subjects: both(strict), ...pairs[rule] })
    assert.deepEqual([good.verdict, good.observations.length], ['green', 6])
    const bad = await observePair({ rule, subjects: both(rescan), ...pairs[rule] })
    const [android, swift] = ['android', 'swift'].map(name => bad.observations.filter(entry => entry.subject === name).map(entry => entry.observed))
    assert.deepEqual(android, swift)
    assert.equal(bad.verdict, 'request-changes')
    const kind = `negative:${JSON.stringify({ open: changed })}`
    assert.deepEqual(kinds(bad), [['android', kind], ['swift', kind]])
  }
  for (const reader of [strict, rescan]) assert.equal((await observePair({ rule: 'note', subjects: both(reader), ...pairs.note })).verdict, 'green')
})

test('C separates the direct and restored routes for every later owner', async () => {
  const later = { 'bot-a': C_NEXT.replace('bot-b', 'bot-a'), 'bot-b': C_NEXT, omitted: C_NEXT.replace('"botId":"bot-b",', '') }
  for (const [owner, next] of Object.entries(later)) {
    assert.equal((await observePair({ rule: 'C', subjects: routes(strict), ...recovery(next) })).verdict, 'green')
    const bad = await observePair({ rule: 'C', subjects: routes(rescan), ...recovery(next) })
    assert.deepEqual(kinds(bad), owner === 'bot-b' ? [['direct', 'positive:{"options":[["a"],[]]}']] : [])
  }
})

test('a blocked product, a constant observer and an empty observer cannot pass', async () => {
  const write = (subject, options) => observePair({ rule: 'write', subjects: { subject }, positive: { input: 'standard', expected: { writes: 1 } }, negative: { input: 'read-only', expected: { writes: 0 } }, ...options })
  const good = input => ({ writes: input === 'standard' ? 1 : 0 })
  assert.equal((await write(good)).verdict, 'green')
  for (const writes of [0, 1, 2]) assert.equal((await write(() => ({ writes }))).verdict, 'request-changes')
  let calls = 0
  const died = await write(input => ++calls > 1 ? { writes: 0 } : good(input))
  assert.deepEqual(kinds(died), [['subject', 'positive-again:{"writes":[1,0]}']])
  const empty = [() => undefined, () => null, () => '', () => ({}), () => ({ writes: undefined }), () => ({ writes: 1, other: 2 }), () => { throw new Error('offline') }]
  for (const observe of empty) assert.equal((await write(observe)).verdict, 'blocked')
  const slow = await write((_, signal) => new Promise(resolve => signal.addEventListener('abort', resolve)), { timeoutMs: 5 })
  assert.deepEqual([slow.verdict, slow.gaps[0].reason], ['blocked', 'timeout'])
  await assert.rejects(write(good, { negative: { input: 'x', expected: { writes: 1 } } }), /indistinct_oracles/)
  await assert.rejects(write(good, { negative: { input: 'x', expected: { requests: 0 } } }), /oracle_fields_differ/)
  await assert.rejects(write(good, { subjects: {} }), /rule_and_subjects_required/)
})

const history = { seed: null, command: 'node --test tools/local-verification/qa-probes.test.mjs', initial: OPEN }
function cardCheck(rule) {
  return events => {
    const expected = replay(strict, OPEN, events)[SAVED], observed = replay(rescan, OPEN, events)[SAVED]
    if (expected.open === observed.open) return []
    const causes = events.filter(raw => !parsed(raw)).map(raw => outline(raw).dangling ?? 'nested-key')
    return [{ rule, kind: JSON.stringify({ open: [expected.open, observed.open], causes: [...new Set(causes)] }) }]
  }
}
function routeCheck(events) {
  const [direct, restored] = [false, true].map(mode => replay(rescan, {}, events, mode)[SAVED]?.options ?? [])
  return direct.length === restored.length ? [] : [{ rule: 'C', kind: JSON.stringify([direct, restored]) }]
}

test('A, B and C shrink under the same rule without losing their raw defect', async () => {
  const noise = '{"type":"PING"}'
  const cases = [['A', [noise, A, noise], cardCheck('A')], ['B', [noise, B, noise], cardCheck('B')], ['C', [noise, C_MIXED, noise, C_NEXT], routeCheck]]
  for (const [rule, events, check] of cases) {
    const failures = check(events), records = []
    assert.equal(failures.length, 1)
    const guarded = candidate => {
      assert.equal(records[0]?.stage, 'original')
      return check(candidate)
    }
    const result = await shrinkFailure({ events, failures, replay: history, check: guarded, save: record => { records.push(record) }, maxAttempts: 20_000, maxMs: 60_000 })
    assert.deepEqual([result.verdict, result.status, result.confirmed, result.infra], ['request-changes', 'complete', true, 0])
    assert.equal(signature(check(result.events)), signature(failures))
    assert.ok(result.events.join('').length < events.join('').length)
    assert.equal(result.events.length, rule === 'C' ? 2 : 1)
    assert.deepEqual(records.map(record => record.stage), ['original', 'shrunk'])
    assert.deepEqual(records[0].events, events.map(text => ({ text })))
    assert.deepEqual([records[0].replay, records[0].failures], [history, failures])
    if (rule === 'A') assert.match(result.events[0], /"botId"$/)
    if (rule === 'B') assert.equal(result.events[0].match(/"messageId"/g).length, 2)
    if (rule === 'C') assert.equal(result.events[0].match(/"botId"/g).length, 2)
  }
})

test('a shrunk input with the same symptom but another cause is refused', () => {
  const check = cardCheck('A'), symptom = '"messageId":"genui:saved"'
  assert.deepEqual(check([A]), [{ rule: 'A', kind: '{"open":[true,false],"causes":["botId"]}' }])
  assert.equal(check([symptom]).length, 1)
  assert.notEqual(signature(check([symptom])), signature(check([A])))
})

test('the default budget keeps the failure and marks the reduction incomplete', async () => {
  const check = cardCheck('A'), sequence = [C_MIXED, C_NEXT]
  const result = await shrinkFailure({ events: sequence, failures: routeCheck(sequence), replay: history, check: routeCheck, save() {} })
  assert.deepEqual([result.status, result.reason, result.attempts, result.confirmed], ['incomplete', 'budget_exhausted', 100, true])
  assert.equal(signature(routeCheck(result.events)), signature(routeCheck(sequence)))
  const never = await shrinkFailure({ events: [A], failures: check([A]), replay: history, check: () => new Promise(() => {}), save() {}, maxMs: 10 })
  assert.deepEqual([never.verdict, never.status, never.reason, never.events], ['request-changes', 'blocked', 'timeout', [A]])
})

test('unsaved, vanished, different and broken failures are never reported as reduced', async () => {
  const failures = [{ rule: 'r', kind: 'k' }]
  const shrink = options => shrinkFailure({ events: ['abcd'], failures, replay: history, check: () => failures, save() {}, ...options })
  let checked = 0
  const unsaved = await shrink({ check: () => { checked++; return failures }, save: () => { throw new Error('disk') } })
  assert.deepEqual([unsaved.status, unsaved.reason, checked], ['blocked', 'original_not_saved', 0])
  for (const [answer, reason] of [[[], 'original_passed'], [[{ rule: 'r', kind: 'other' }], 'different_failure'], [[...failures, { rule: 'x', kind: 'k' }], 'different_failure']]) {
    const result = await shrink({ check: () => answer })
    assert.deepEqual([result.verdict, result.status, result.reason, result.events], ['request-changes', 'not-reproduced', reason, ['abcd']])
  }
  assert.equal((await shrink({ check: () => undefined })).status, 'blocked')
  const other = await shrink({ check: ([event]) => event?.includes('c') ? failures : [{ rule: 'r', kind: 'other' }] })
  assert.deepEqual([other.status, other.events], ['complete', ['c']])
  const infra = await shrink({ check: ([event]) => { if (!event?.includes('c')) throw new Error('offline'); return failures } })
  assert.deepEqual([infra.status, infra.reason, infra.events], ['incomplete', 'infra_errors', ['c']])
  let calls = 0
  const flaky = await shrink({ check: ([event]) => ++calls < 3 && event ? failures : [] })
  assert.deepEqual([flaky.status, flaky.confirmed, flaky.reason], ['incomplete', false, 'shrunk_not_reproduced'])
  await assert.rejects(shrink({ failures: [] }), /shrink_requires_a_failure/)
  await assert.rejects(shrink({ replay: { command: 'x', initial: {} } }), /replay_needs_seed_command_initial/)
})

test('bytes survive reduction and stored evidence is never overwritten', async t => {
  const directory = mkdtempSync(join(tmpdir(), 'af-probes-'))
  t.after(() => rmSync(directory, { recursive: true, force: true }))
  const failures = [{ rule: 'utf8', kind: 'invalid' }]
  const check = ([event]) => event?.includes(0xff) ? failures : []
  const input = { events: [Uint8Array.from([0x22, 0xe2, 0x84, 0xaa, 0xff, 0x22])], failures, replay: history, check, save: fileStore(directory) }
  const result = await shrinkFailure(input)
  assert.deepEqual([result.status, [...result.events[0]]], ['complete', [0xff]])
  const path = join(directory, 'original.json'), before = readFileSync(path, 'utf8')
  assert.deepEqual([...Buffer.from(JSON.parse(before).events[0].base64, 'base64')], [...input.events[0]])
  assert.equal((await shrinkFailure(input)).reason, 'original_not_saved')
  assert.equal(readFileSync(path, 'utf8'), before)
})

const intended = [{ rule: 'A', kind: 'closed' }]
async function guardRun(workspace) {
  const { pick } = await import(`${pathToFileURL(workspace)}?${createHash('sha256').update(readFileSync(workspace)).digest('hex')}`)
  const open = replay(pick({ strict, rescan }), OPEN, [A])[SAVED].open
  return { checks: { A: 1 }, failures: open ? [] : intended }
}

function mutationCase(t, overrides = {}) {
  const directory = mkdtempSync(join(tmpdir(), 'af-mutation-'))
  t.after(() => rmSync(directory, { recursive: true, force: true }))
  const source = join(directory, 'source.mjs'), copy = join(directory, 'copy.mjs')
  const text = 'export const pick = readers => readers.strict\n'
  writeFileSync(source, text)
  const disposed = []
  return { source, text, disposed, options: {
    intended, source, run: guardRun,
    create: from => { cpSync(from, copy); return copy },
    digest: path => createHash('sha256').update(readFileSync(path)).digest('hex'),
    mutate: path => writeFileSync(path, text.replace('readers.strict', 'readers.rescan')),
    restore: path => writeFileSync(path, text),
    dispose: path => { disposed.push(path); rmSync(path) },
    ...overrides
  } }
}

test('a mutation counts only as normal, the exact intended failure, then pristine', async t => {
  const { options, source, text, disposed } = mutationCase(t)
  const result = await verifyMutation(options)
  assert.equal(result.verdict, 'green')
  assert.deepEqual(Object.values(result.reports).map(report => report.failures), [[], intended, []])
  assert.deepEqual([readFileSync(source, 'utf8'), disposed.length, result.problems], [text, 1, []])
})

test('mutation shortcuts and infrastructure faults have distinct reasons', async t => {
  const report = (failures = [], checks = { A: 1 }) => ({ checks, failures })
  const inOrder = (...reports) => { let at = 0; return () => { const next = reports[at++]; if (next instanceof Error) throw next; return next } }
  const other = [{ rule: 'A', kind: 'crashed' }], compile = new Error('compile')
  const cases = [
    ['request-changes', 'normal_failed', { run: inOrder(report(intended)) }],
    ['request-changes', 'defect_survived', { run: inOrder(report(), report()) }],
    ['request-changes', 'unrelated_failure', { run: inOrder(report(), report(other)) }],
    ['request-changes', 'unrelated_failure', { run: inOrder(report(), report([...intended, ...other])) }],
    ['request-changes', 'pristine_failed', { run: inOrder(report(), report(intended), report(intended)) }],
    ['request-changes', 'check_missing:A', { run: inOrder(report([], {})) }],
    ['request-changes', 'check_missing:A', { run: inOrder(report(), report(intended), report([], { A: 0 })) }],
    ['blocked', 'callback_failed', { run: inOrder(report(), compile) }],
    ['blocked', 'malformed_report', { run: inOrder(undefined) }],
    ['blocked', 'failure_without_execution', { run: inOrder(report(), report(intended, {})) }],
    ['blocked', 'timeout', { run: () => new Promise(() => {}), timeoutMs: 50 }],
    ['blocked', 'mutation_not_applied', { mutate() {} }],
    ['blocked', 'restore_mismatch', { restore() {} }],
    ['blocked', 'not_isolated', { create: source => source }],
    ['blocked', 'copy_mismatch', { create(source) { writeFileSync(`${source}.old`, 'stale'); return `${source}.old` } }],
    ['blocked', 'run_changed_source', { run(path) { writeFileSync(path, 'changed'); return report() } }],
    ['blocked', 'dispose_failed', { dispose() { throw new Error('busy') } }]
  ]
  for (const [verdict, reason, overrides] of cases) {
    const { options } = mutationCase(t, overrides)
    const result = await verifyMutation(options)
    assert.deepEqual([result.verdict, result.reason], [verdict, reason])
  }
  const leaky = mutationCase(t)
  const { mutate } = leaky.options
  leaky.options.mutate = path => { mutate(path); writeFileSync(leaky.source, 'changed') }
  assert.equal((await verifyMutation(leaky.options)).reason, 'source_changed')
  await assert.rejects(verifyMutation({ ...leaky.options, intended: [] }), /intended_failure_required/)
})

test('an alias of the source is refused before mutation or disposal', async t => {
  const aliases = {
    symlink: from => { symlinkSync(from, `${from}.alias.mjs`); return `${from}.alias.mjs` },
    hardlink: from => { linkSync(from, `${from}.alias.mjs`); return `${from}.alias.mjs` },
    spelling: from => `${dirname(from)}/./source.mjs`
  }
  for (const [name, create] of Object.entries(aliases)) {
    const phases = []
    let mutated = 0, disposed = 0
    const run = path => { phases.push(path); return guardRun(path) }
    const { options, source, text } = mutationCase(t, {
      create,
      run,
      mutate: path => { mutated++; writeFileSync(path, 'corrupted') },
      dispose: path => { disposed++; rmSync(path, { force: true }) }
    })
    const result = await verifyMutation(options)
    assert.deepEqual([name, result.verdict, result.reason, phases.length, mutated, disposed, result.problems],
      [name, 'blocked', 'not_isolated', 0, 0, 0, []])
    assert.equal(readFileSync(source, 'utf8'), text)
  }
})

test('a source changed at any step is refused even when dispose hides it', async t => {
  for (const step of ['create', 'mutate', 'run', 'restore']) {
    const { options, source, text } = mutationCase(t)
    const { [step]: original, dispose } = options
    options[step] = async (...args) => { const value = await original(...args); writeFileSync(source, 'changed'); return value }
    options.dispose = path => { dispose(path); writeFileSync(source, text) }
    const result = await verifyMutation(options)
    assert.deepEqual([step, result.verdict, result.reason, result.problems], [step, 'blocked', 'source_changed', []])
  }
  const { options } = mutationCase(t, { mutate() { throw new Error('half applied') }, restore() { throw new Error('stuck') } })
  const stuck = await verifyMutation(options)
  assert.deepEqual([stuck.verdict, stuck.reason, stuck.problems], ['blocked', 'callback_failed', [{ reason: 'restore_failed', detail: 'stuck' }]])
})

function explore({ freshness, lockAll }) {
  const bounds = { bots: 2, sessions: 2, generations: 2 }
  const targets = [0, 1].flatMap(bot => [0, 1].map(session => ({ bot, session })))
  const start = { latest: 0, seen: 0, open: true, writes: 0 }
  const steps = (state, mine) => [
    ['lose', { ...state, open: false }],
    state.latest < bounds.generations - 1 && ['advance', { ...state, latest: state.latest + 1, open: false }],
    ...[0, 1].filter(generation => generation <= state.latest).map(generation => [`reply-${generation}`,
      mine && !lockAll && !state.writes && (!freshness || generation === state.latest) ? { ...state, seen: generation, open: true } : state]),
    state.open && !state.writes && ['submit', { ...state, open: false, writes: state.writes + 1 }]
  ].filter(Boolean)
  let states = 0
  const failures = []
  const fail = (rule, kind, trace) => { if (!failures.some(failure => failure.rule === rule)) failures.push({ rule, kind, trace }) }
  for (const target of targets) {
    const mine = targets.indexOf(target) === 0
    const queue = [[start, ['start']]], visited = new Set([JSON.stringify(start)])
    while (queue.length) {
      const [state, trace] = queue.shift()
      states++
      if (state.open && state.seen < state.latest) fail('stale', 'reopened', trace)
      if (state.writes > 1) fail('duplicate', 'written', trace)
      const recovers = state.writes || steps(state, true).some(([, next]) => next.open && next.seen === next.latest)
      if (!recovers) fail('recovery', 'locked', trace)
      for (const [name, next] of steps(state, mine)) {
        const key = JSON.stringify(next)
        if (!visited.has(key)) { visited.add(key); queue.push([next, [...trace, name]]) }
      }
    }
  }
  return { states, bounds, complete: true, failures, checks: { stale: states, duplicate: states, recovery: states } }
}

const withoutTrace = model => {
  const report = explore(model)
  return { ...report, failures: report.failures.map(({ rule, kind, trace }) => ({ rule, kind, trace })) }
}

test('the finite model rejects stale replies and a design that locks everything', async () => {
  const normal = { freshness: true, lockAll: false }, rules = { safety: ['stale', 'duplicate'], recovery: ['recovery'] }
  const verify = options => verifyModel({ normal, rules, run: withoutTrace, defect: { ...normal, freshness: false }, intended: [{ rule: 'stale', kind: 'reopened' }], ...options })
  const stale = await verify()
  assert.deepEqual([stale.verdict, stale.reports.defect.failures[0].trace], ['green', ['start', 'advance', 'reply-0']])
  assert.deepEqual(stale.reports.normal, stale.reports.pristine)
  const locked = { defect: { ...normal, lockAll: true }, intended: [{ rule: 'recovery', kind: 'locked' }] }
  assert.equal((await verify(locked)).verdict, 'green')
  assert.equal((await verify({ ...locked, intended: [{ rule: 'stale', kind: 'reopened' }] })).reason, 'unrelated_failure')
  assert.equal((await verify({ run: () => explore(normal) })).reason, 'defect_survived')
  const altered = change => ({ run: model => ({ ...withoutTrace(model), ...change(model) }) })
  for (const [reason, change] of [
    ['search_incomplete', () => ({ complete: false })],
    ['no_states_explored', () => ({ states: 0 })],
    ['bounds_missing', () => ({ bounds: {} })],
    ['bounds_changed', model => ({ bounds: { bots: model.freshness ? 2 : 1 } })],
    ['counterexample_missing', model => model.freshness ? {} : { failures: [{ rule: 'stale', kind: 'reopened' }] }],
    ['check_missing:recovery', () => ({ checks: { stale: 1, duplicate: 1 } })]
  ]) assert.equal((await verify(altered(change))).reason, reason)
  await assert.rejects(verify({ rules: { safety: ['stale'], recovery: [] } }), /safety_and_recovery_rules_required/)
  await assert.rejects(verify({ defect: normal }), /indistinct_models/)
})

const CARGO = `#!/bin/sh
for name in "$@"; do case "$name" in *p[01][0-9]_*) test_name=$name ;; esac; done
number=$(printf '%s' "$test_name" | sed 's/.*p\\([01][0-9]\\)_.*/\\1/')
echo "$test_name" >> "$CALLS"
if [ "$MODE" = stuck ] && [ "$(grep -c "$test_name" "$CALLS")" -ge 3 ]; then echo "test $test_name ... FAILED"; exit 101; fi
if [ "$MODE" = survive ] || git diff --quiet HEAD; then echo "test $test_name ... ok"; exit 0; fi
if [ "$MODE" = compile ]; then echo 'could not compile'; exit 101; fi
echo "P-$number SEED=0x754 original=x smallest=y"
echo "test $test_name ... FAILED"
exit 101
`

test('mutation selection keeps the full default and rechecks restored targets', t => {
  const home = realpathSync(mkdtempSync(join(tmpdir(), 'af-selection-')))
  t.after(() => rmSync(home, { recursive: true, force: true }))
  const cwd = join(home, 'repo'), calls = join(home, 'calls'), script = join(repository, 'tools/verify-property-mutations.sh')
  const source = readFileSync(script, 'utf8')
  const variables = Object.fromEntries([...source.matchAll(/^(\w+)=((?:server-rs|experiments)\/\S+)$/gm)].map(match => match.slice(1)))
  for (const [, path] of source.matchAll(/^mutation M\d+ "([^"]+)"/gm)) {
    const name = path.replace(/^\$(\w+)/, (_, key) => variables[key])
    mkdirSync(dirname(join(cwd, name)), { recursive: true })
    cpSync(join(repository, name), join(cwd, name))
  }
  writeFileSync(join(home, 'cargo'), CARGO)
  chmodSync(join(home, 'cargo'), 0o700)
  const env = { HOME: home, TMPDIR: home, CALLS: calls, PATH: `${home}:${process.env.PATH}`, GIT_CONFIG_NOSYSTEM: '1' }
  const git = (...args) => execFileSync('git', args, { cwd, env, encoding: 'utf8' })
  git('init', '-q')
  git('add', '.')
  git('-c', 'user.name=Test', '-c', 'user.email=test@example.invalid', 'commit', '-qm', 'fixture')
  const run = (args, MODE = '') => {
    writeFileSync(calls, '')
    const result = spawnSync('/bin/sh', [script, ...args], { cwd, env: { ...env, MODE }, encoding: 'utf8' })
    return { ...result, last: result.stdout.trim().split('\n').at(-1), calls: readFileSync(calls, 'utf8').trim().split('\n').filter(Boolean) }
  }
  const all = run([])
  assert.deepEqual([all.status, all.last, all.calls.length], [0, '10/10 KILLED (0 SURVIVORS)', 24], all.stderr)
  const some = run(['M04', 'M03', 'M04'])
  assert.deepEqual([some.status, some.last, some.calls.length], [0, '2/2 KILLED (0 SURVIVORS)', 12], some.stderr)
  assert.ok(some.calls.every(name => /p0[34]_/.test(name)))
  assert.equal(some.stdout.match(/negative control/g).length, 2)
  for (const value of ['M11', 'M1', '', 'M01 M02', '*']) {
    const bad = run([value])
    assert.deepEqual([bad.status, bad.calls], [2, []])
  }
  const survived = run(['M04'], 'survive')
  assert.deepEqual([survived.status, survived.last], [1, '0/1 KILLED (1 SURVIVORS)'])
  assert.match(run(['M04'], 'compile').stderr, /failed without a property counterexample/)
  const stuck = run(['M04'], 'stuck')
  assert.equal(stuck.status, 1)
  assert.match(stuck.stderr, /M04 restored original failed/)
  assert.equal(git('worktree', 'list').trim().split('\n').length, 1)
  assert.equal(git('status', '--short'), '')
  assert.ok(!existsSync(join(cwd, 'target')))
})

test('stale or conflicting probe reports, invalid timeouts and cancelled signals never pass', async t => {
  const head = 'a'.repeat(40), stale = 'b'.repeat(40)
  for (const [reason, extra] of [
    ['stale_report', { head: stale }],
    ['stale_report', { build: stale }],
    ['conflicting_report', { verdict: 'blocked' }],
    ['conflicting_report', { ok: false }],
    ['conflicting_report', { exit: 1 }],
    ['conflicting_report', { status: 'failed' }],
    ['conflicting_report', { executed: 0 }]
  ]) {
    const { options } = mutationCase(t, {
      expectedHead: head,
      run: async path => ({ ...(await guardRun(path)), ...extra })
    })
    const res = await verifyMutation(options)
    assert.deepEqual([res.verdict, res.reason], ['blocked', reason], JSON.stringify(extra))
  }
  const normal = { freshness: true, lockAll: false }, rules = { safety: ['stale', 'duplicate'], recovery: ['recovery'] }
  const conflictModel = await verifyModel({
    normal, defect: { ...normal, freshness: false }, rules, expectedHead: head,
    intended: [{ rule: 'stale', kind: 'reopened' }],
    run: model => ({ ...withoutTrace(model), head: stale })
  })
  assert.deepEqual([conflictModel.verdict, conflictModel.reason], ['blocked', 'stale_report'])
  const controller = new AbortController()
  controller.abort()
  const phases = []
  const cancelledPair = await observePair({
    rule: 'cancel',
    subjects: { s: (_input, _sig, phase) => { phases.push(phase); return { ok: true } } },
    positive: { input: 1, expected: { ok: true } },
    negative: { input: 0, expected: { ok: false } },
    signal: controller.signal
  })
  assert.deepEqual([cancelledPair.verdict, cancelledPair.gaps[0].reason, phases], ['blocked', 'cancelled', []])
  const badTimeout = await observePair({
    rule: 'timeout',
    subjects: { s: input => ({ ok: input === 1 }) },
    positive: { input: 1, expected: { ok: true } },
    negative: { input: 0, expected: { ok: false } },
    timeoutMs: 0
  })
  assert.deepEqual([badTimeout.verdict, badTimeout.gaps[0].reason], ['blocked', 'invalid_timeout'])
  const seenPhases = []
  const goodPair = await observePair({
    rule: 'phase',
    subjects: { s: (input, _sig, phase) => { seenPhases.push(phase); return { ok: input === 1 } } },
    positive: { input: 1, expected: { ok: true } },
    negative: { input: 0, expected: { ok: false } }
  })
  assert.deepEqual([goodPair.verdict, seenPhases], ['green', ['positive', 'negative', 'positive-again']])
})
