import { existsSync, realpathSync, statSync, writeFileSync } from 'node:fs'
import { join, resolve, sep } from 'node:path'
import { isDeepStrictEqual } from 'node:util'

const TOKENS = /"(?:\\.|[^"\\])*"?|[{}[\],:]|[^{}[\],:"]+/gs
const SPLITTERS = [
  text => text.split(/(?<=,)/),
  text => text.match(TOKENS) ?? [],
  text => [...text]
]

class ProbeStop extends Error {
  constructor(verdict, reason, cause) {
    super(reason, { cause })
    this.verdict = verdict
  }
}

const blocked = (reason, cause) => new ProbeStop('blocked', reason, cause)
const rejected = reason => new ProbeStop('request-changes', reason)
const isRecord = value => value !== null && typeof value === 'object' && !Array.isArray(value)
const isName = value => typeof value === 'string' && value.length > 0
const detail = error => error.cause ? String(error.cause.message ?? error.cause) : undefined

function requireInput(condition, reason) {
  if (!condition) throw new TypeError(reason)
}

function plain(value) {
  const text = JSON.stringify(value)
  const copy = text === undefined ? undefined : JSON.parse(text)
  if (copy === undefined || !isDeepStrictEqual(copy, value)) throw new TypeError('not_plain_data')
  return copy
}

async function bounded(call, milliseconds, parentSignal) {
  if (!Number.isFinite(milliseconds) || milliseconds <= 0) throw blocked('invalid_timeout')
  if (parentSignal?.aborted) throw blocked('cancelled')
  const controller = new AbortController()
  const started = performance.now()
  let timer, onAbort
  const expiry = new Promise((_, reject) => {
    timer = setTimeout(() => {
      controller.abort()
      reject(blocked('timeout'))
    }, milliseconds)
    if (parentSignal) {
      onAbort = () => {
        controller.abort()
        reject(blocked('cancelled'))
      }
      parentSignal.addEventListener('abort', onAbort, { once: true })
    }
  })
  try {
    const value = await Promise.race([Promise.resolve().then(() => call(controller.signal)), expiry])
    if (parentSignal?.aborted) throw blocked('cancelled')
    if (performance.now() - started > milliseconds) throw blocked('timeout')
    return value
  } catch (error) {
    throw error instanceof ProbeStop ? error : blocked('callback_failed', error)
  } finally {
    clearTimeout(timer)
    if (parentSignal && onAbort) parentSignal.removeEventListener('abort', onAbort)
  }
}

export function signature(failures) {
  requireInput(Array.isArray(failures), 'failures_must_be_an_array')
  const prints = failures.map(failure => {
    requireInput(isRecord(failure) && isName(failure.rule) && isName(failure.kind), 'failure_needs_rule_and_kind')
    return JSON.stringify([failure.rule, failure.subject ?? '', failure.kind])
  })
  return [...new Set(prints)].sort().join('\n')
}

function failuresOf(value) {
  try {
    const failures = plain(value)
    signature(failures)
    return failures
  } catch (error) {
    throw blocked('malformed_failures', error)
  }
}

function observationOf(value, fields) {
  let observation
  try {
    observation = plain(value)
  } catch (error) {
    throw blocked('incomplete_observation', error)
  }
  if (!isRecord(observation) || !isDeepStrictEqual(Object.keys(observation).sort(), fields))
    throw blocked('incomplete_observation')
  return observation
}

function sampleOf(sample) {
  requireInput(isRecord(sample) && isRecord(sample.expected), 'sample_needs_input_and_expected')
  const copy = { input: plain(sample.input), expected: plain(sample.expected) }
  requireInput(Object.keys(copy.expected).length > 0, 'empty_oracle')
  return copy
}

function mismatch(expected, observed) {
  const fields = Object.keys(expected).sort().filter(field => !isDeepStrictEqual(expected[field], observed[field]))
  return fields.length && JSON.stringify(Object.fromEntries(fields.map(field => [field, [expected[field], observed[field]]])))
}

export async function observePair({ rule, subjects, positive, negative, timeoutMs = 10_000, signal }) {
  requireInput(isName(rule) && isRecord(subjects) && Object.keys(subjects).length > 0, 'rule_and_subjects_required')
  const allowed = sampleOf(positive), denied = sampleOf(negative)
  const fields = Object.keys(allowed.expected).sort()
  requireInput(isDeepStrictEqual(fields, Object.keys(denied.expected).sort()), 'oracle_fields_differ')
  requireInput(!isDeepStrictEqual(allowed.expected, denied.expected), 'indistinct_oracles')
  const failures = [], gaps = [], observations = []
  for (const [subject, observe] of Object.entries(subjects)) {
    for (const [phase, sample] of [['positive', allowed], ['negative', denied], ['positive-again', allowed]]) {
      try {
        const raw = await bounded(probeSignal => observe(structuredClone(sample.input), probeSignal, phase), timeoutMs, signal)
        const observed = observationOf(raw, fields)
        observations.push({ subject, phase, observed })
        const difference = mismatch(sample.expected, observed)
        if (difference) failures.push({ rule, subject, kind: `${phase}:${difference}` })
        if (difference && phase === 'positive') break
      } catch (error) {
        if (!(error instanceof ProbeStop)) throw error
        gaps.push({ subject, phase, reason: error.message, detail: detail(error) })
        break
      }
    }
  }
  const verdict = failures.length ? 'request-changes' : gaps.length ? 'blocked' : 'green'
  return { verdict, rule, failures, gaps, observations }
}

const pack = event => {
  requireInput(typeof event === 'string' || event instanceof Uint8Array, 'event_must_be_string_or_bytes')
  return typeof event === 'string'
    ? { text: event, bytes: false }
    : { text: Buffer.from(event).toString('latin1'), bytes: true }
}
const unpack = ({ text, bytes }) => bytes ? Buffer.from(text, 'latin1') : text
const stored = ({ text, bytes }) => bytes ? { base64: Buffer.from(text, 'latin1').toString('base64') } : { text }

async function reduceUnits(units, accepts) {
  let current = units, size = Math.ceil(units.length / 2), changed = false
  while (size > 0 && current.length) {
    let removed = false
    for (let start = 0; start < current.length;) {
      const candidate = [...current.slice(0, start), ...current.slice(start + size)]
      if (await accepts(candidate)) {
        current = candidate
        removed = changed = true
      } else start += size
    }
    if (size === 1 && !removed) break
    size = Math.max(1, Math.floor(size / 2))
  }
  return changed
}

async function reduceEvents(state, accepts) {
  let changed = await reduceUnits(state.events, accepts)
  for (const split of SPLITTERS) {
    for (let index = 0; index < state.events.length; index++) {
      const event = state.events[index]
      const withText = units => state.events.map((other, at) => at === index ? { ...event, text: units.join('') } : other)
      changed = await reduceUnits(split(event.text), units => accepts(withText(units))) || changed
    }
  }
  return changed
}

export async function shrinkFailure({ events, failures, replay, check, save, maxAttempts = 100, maxMs = 5_000, signal }) {
  requireInput(Array.isArray(events) && events.length > 0, 'events_required')
  const target = signature(failures)
  requireInput(target !== '', 'shrink_requires_a_failure')
  requireInput(isRecord(replay) && ['seed', 'command', 'initial'].every(key => replay[key] !== undefined), 'replay_needs_seed_command_initial')
  requireInput(Number.isInteger(maxAttempts) && maxAttempts > 1 && maxMs > 0, 'invalid_budget')
  const original = events.map(pack), state = { events: original }
  const evidence = { failures: plain(failures), replay: plain(replay) }
  const result = { verdict: 'request-changes', status: 'blocked', events: original.map(unpack), attempts: 0, infra: 0, confirmed: false }
  try {
    await save({ stage: 'original', ...evidence, events: original.map(stored) })
  } catch (error) {
    return { ...result, reason: 'original_not_saved', detail: String(error.message ?? error) }
  }
  const deadline = performance.now() + maxMs
  const exhausted = new Error('budget_exhausted')
  const evaluate = async (candidate, limit) => {
    const remaining = deadline - performance.now()
    if (result.attempts >= limit || remaining <= 0) throw exhausted
    result.attempts++
    const value = await bounded(probeSignal => check(candidate.map(unpack), probeSignal), remaining, signal)
    return signature(failuresOf(value))
  }
  const seen = new Set()
  const accepts = async candidate => {
    const key = JSON.stringify(candidate)
    if (seen.has(key)) return false
    seen.add(key)
    try {
      if (await evaluate(candidate, maxAttempts - 1) !== target) return false
    } catch (error) {
      if (!(error instanceof ProbeStop)) throw error
      result.infra++
      return false
    }
    state.events = candidate
    return true
  }
  const finish = async (status, reason) => {
    Object.assign(result, { status, reason, events: state.events.map(unpack) })
    const { attempts, infra, confirmed } = result
    try {
      await save({ stage: 'shrunk', status, reason, attempts, infra, confirmed, ...evidence, events: state.events.map(stored) })
    } catch (error) {
      Object.assign(result, { status: 'blocked', reason: 'shrunk_not_saved', detail: String(error.message ?? error) })
    }
    return result
  }
  try {
    const first = await evaluate(original, maxAttempts)
    if (first !== target) return await finish('not-reproduced', first === '' ? 'original_passed' : 'different_failure')
  } catch (error) {
    return await finish('blocked', error.message)
  }
  let reason
  try {
    while (await reduceEvents(state, accepts));
  } catch (error) {
    if (error !== exhausted) throw error
    reason = exhausted.message
  }
  try {
    result.confirmed = await evaluate(state.events, maxAttempts) === target
    if (!result.confirmed) reason = 'shrunk_not_reproduced'
  } catch (error) {
    reason ??= error.message
  }
  if (result.infra) reason ??= 'infra_errors'
  return finish(reason ? 'incomplete' : 'complete', reason)
}

export function fileStore(directory) {
  return record => writeFileSync(join(directory, `${record.stage}.json`), JSON.stringify(record, null, 2) + '\n', { flag: 'wx', mode: 0o600, flush: true })
}

function checkReportConsistency(report, totalChecks, passing, expectedHead) {
  if (report.head !== undefined && (typeof report.head !== 'string' || (expectedHead && report.head !== expectedHead)))
    throw blocked('stale_report')
  if (report.build !== undefined && (typeof report.build !== 'string' || (expectedHead && report.build !== expectedHead)))
    throw blocked('stale_report')
  if (report.verdict !== undefined && report.verdict !== (passing ? 'green' : 'request-changes'))
    throw blocked('conflicting_report')
  if (report.ok !== undefined && (typeof report.ok !== 'boolean' || report.ok !== passing))
    throw blocked('conflicting_report')
  if (report.exit !== undefined && (!Number.isInteger(report.exit) || (report.exit === 0) !== passing))
    throw blocked('conflicting_report')
  if (report.status !== undefined) {
    const allowed = passing ? ['passed', 'green', 'ok'] : ['failed', 'request-changes']
    if (typeof report.status !== 'string' || !allowed.includes(report.status))
      throw blocked('conflicting_report')
  }
  if (report.executed !== undefined && (!Number.isSafeInteger(report.executed) || report.executed <= 0 || report.executed !== totalChecks))
    throw blocked('conflicting_report')
}

function reportOf(value, required, { expectedHead } = {}) {
  let report
  try {
    report = plain(value)
  } catch (error) {
    throw blocked('malformed_report', error)
  }
  if (!isRecord(report) || !isRecord(report.checks)) throw blocked('malformed_report')
  if (!Object.values(report.checks).every(count => Number.isInteger(count) && count >= 0)) throw blocked('malformed_report')
  const count = rule => Object.hasOwn(report.checks, rule) ? report.checks[rule] : 0
  const failures = failuresOf(report.failures)
  for (const { rule } of failures) if (!count(rule)) throw blocked('failure_without_execution')
  const totalChecks = Object.values(report.checks).reduce((sum, countValue) => sum + countValue, 0)
  const missing = required.filter(rule => !count(rule))
  checkReportConsistency(report, totalChecks, failures.length === 0 && missing.length === 0, expectedHead)
  if (missing.length) throw rejected(`check_missing:${missing[0]}`)
  return report
}

async function controlCycle(intended, reports, run) {
  reports.normal = await run('normal')
  if (reports.normal.failures.length) throw rejected('normal_failed')
  reports.defect = await run('defect')
  if (!reports.defect.failures.length) throw rejected('defect_survived')
  if (signature(reports.defect.failures) !== signature(intended)) throw rejected('unrelated_failure')
  reports.pristine = await run('pristine')
  if (reports.pristine.failures.length) throw rejected('pristine_failed')
}

async function settle(intended, execute) {
  const reports = {}
  const result = { verdict: 'green', intended: plain(intended), reports }
  try {
    await execute(reports)
  } catch (error) {
    if (!(error instanceof ProbeStop)) throw error
    Object.assign(result, { verdict: error.verdict, reason: error.message, detail: detail(error) })
  }
  return result
}

const intendedRules = intended => {
  requireInput(signature(intended) !== '', 'intended_failure_required')
  return [...new Set(intended.map(failure => failure.rule))]
}

function canonicalTarget(target) {
  if (typeof target !== 'string' || !target) return null
  const resolved = resolve(target)
  try {
    return existsSync(resolved) ? realpathSync(resolved) : resolved
  } catch {
    return resolved
  }
}

function sameFilesystemTarget(copy, source) {
  if (copy === source) return true
  const ca = canonicalTarget(copy), cb = canonicalTarget(source)
  if (!ca || !cb) return false
  if (ca === cb || (ca + sep).startsWith(cb + sep) || (cb + sep).startsWith(ca + sep)) return true
  try {
    const sa = statSync(ca), sb = statSync(cb)
    return sa.dev === sb.dev && sa.ino === sb.ino
  } catch {
    return false
  }
}

export async function verifyMutation({ intended, source, create, digest, mutate, restore, run, dispose, timeoutMs = 600_000, expectedHead, signal }) {
  const rules = intendedRules(intended)
  const invoke = (callback, ...args) => bounded(probeSignal => callback(...args, probeSignal), timeoutMs, signal)
  const digestOf = async target => {
    const value = await invoke(digest, target)
    if (!isName(value)) throw blocked('invalid_digest')
    return value
  }
  const requireDigest = async (target, expected, reason) => {
    if (await digestOf(target) !== expected) throw blocked(reason)
  }
  const requireSource = () => requireDigest(source, origin, 'source_changed')
  const problems = []
  let origin, workspace
  const result = await settle(intended, async reports => {
    origin = await digestOf(source)
    const copy = await invoke(create, source)
    if (copy === undefined || sameFilesystemTarget(copy, source)) throw blocked('not_isolated')
    workspace = { copy, mutated: false }
    await requireDigest(copy, origin, 'copy_mismatch')
    await controlCycle(intended, reports, async phase => {
      let expected = origin
      if (phase === 'defect') {
        workspace.mutated = true
        await invoke(mutate, copy)
        expected = await digestOf(copy)
        if (expected === origin) throw blocked('mutation_not_applied')
      }
      if (phase === 'pristine') {
        await invoke(restore, copy)
        await requireDigest(copy, origin, 'restore_mismatch')
        workspace.mutated = false
      }
      await requireSource()
      const raw = await invoke(run, copy)
      await requireDigest(copy, expected, 'run_changed_source')
      await requireSource()
      return reportOf(raw, rules, { expectedHead })
    })
  })
  const attempt = async (reason, action) => {
    try {
      await action()
    } catch (error) {
      problems.push({ reason, detail: detail(error) ?? error.message })
    }
  }
  if (workspace?.mutated) await attempt('restore_failed', () => invoke(restore, workspace.copy))
  if (workspace) await attempt('dispose_failed', () => invoke(dispose, workspace.copy))
  if (origin) await attempt('source_changed', requireSource)
  if (problems.length && result.verdict === 'green') Object.assign(result, { verdict: 'blocked', reason: problems[0].reason })
  return { ...result, problems }
}

export async function verifyModel({ intended, normal, defect, rules, run, timeoutMs = 600_000, expectedHead, signal }) {
  const targets = intendedRules(intended)
  const { safety, recovery } = rules ?? {}
  requireInput([safety, recovery].every(list => Array.isArray(list) && list.length > 0 && list.every(isName)), 'safety_and_recovery_rules_required')
  const good = plain(normal), bad = plain(defect)
  requireInput(!isDeepStrictEqual(good, bad), 'indistinct_models')
  let bounds
  return settle(intended, reports => controlCycle(intended, reports, async phase => {
    const isDefect = phase === 'defect'
    const raw = await bounded(probeSignal => run(structuredClone(isDefect ? bad : good), probeSignal), timeoutMs, signal)
    const report = reportOf(raw, isDefect ? targets : [...safety, ...recovery, ...targets], { expectedHead })
    if (!Number.isInteger(report.states) || report.states < 1) throw blocked('no_states_explored')
    if (!isRecord(report.bounds) || !Object.keys(report.bounds).length) throw blocked('bounds_missing')
    bounds ??= report.bounds
    if (!isDeepStrictEqual(bounds, report.bounds)) throw blocked('bounds_changed')
    if (!report.failures.length && report.complete !== true) throw blocked('search_incomplete')
    if (!report.failures.every(({ trace }) => Array.isArray(trace) && trace.length > 0)) throw blocked('counterexample_missing')
    return report
  }))
}
