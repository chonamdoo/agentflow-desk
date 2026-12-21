import { existsSync, readFileSync, readdirSync } from 'node:fs'
import { join } from 'node:path'
import { isHistoryPayload as defaultIsHistoryPayload, normalizeHistory as defaultNormalizeHistory, summarizeHistory as defaultSummarizeHistory } from './verify.mjs'

const reasons = new Set(['approval', 'redirect', 'choice', 'recovery'])
const isAction = value => reasons.has(value)
const isIncident = value => typeof value === 'string' && /^[\w.-]{1,128}\/[\w.-]{1,128}$/.test(value)
const manifestRe = /^[0-9a-f]{64}$/
const read = path => JSON.parse(readFileSync(path, 'utf8'))

function list(raw, valid) {
  if (raw === 'unknown') return null
  if (raw === 'none') return []
  const values = raw.split(',')
  if (values.some(x => !valid(x))) throw new Error('invalid_observation')
  return [...new Set(values)]
}

export function observation(actions, incidents) {
  return {
    actions: list(actions, isAction),
    incidents: list(incidents, isIncident)
  }
}

function ratio(count, denominator) {
  return { count, denominator, rate: denominator ? count / denominator : null }
}

function matchesObservation(last, label) {
  if (!label) return false
  if (label.head !== last.head || label.round !== last.round) return false
  if (last.generation !== undefined && label.generation !== undefined && label.generation !== last.generation) return false
  if (last.manifest !== undefined && label.manifest !== undefined && label.manifest !== last.manifest) return false
  return true
}

function describe(number, last, label) {
  const current = matchesObservation(last, label)
  const actions = current ? label.actions : null
  const incidents = current ? label.incidents : null
  return {
    pr: number, head: last.head, round: last.round,
    observation: !label ? 'missing' : current ? 'current' : 'stale',
    actions: actions && Object.fromEntries([...reasons].map(reason => [reason, actions.includes(reason)])),
    incidents: incidents && [...new Set(incidents)].sort()
  }
}

function recommend(tasks, cases) {
  const observed = tasks.filter(task => task.actions !== null)
  const classified = tasks.filter(task => task.incidents !== null)
  const incidents = [...cases].filter(([, prs]) => prs.size > 1).map(([pair, prs]) => {
    const group = observed.filter(task => prs.has(task.pr))
    const intervened = group.filter(task => task.actions.redirect || task.actions.recovery)
    return {
      kind: 'recurring_incident', action: 'review_shared_cause', pair, prs: [...prs],
      frequency: ratio(prs.size, classified.length), intervention: ratio(intervened.length, group.length)
    }
  }).sort((a, b) => b.frequency.count - a.frequency.count ||
    b.intervention.count - a.intervention.count || (a.pair < b.pair ? -1 : 1))
  const interventions = [
    ['recovery', 'remove_recovery_cause'], ['redirect', 'clarify_task_context']
  ].map(([reason, action]) => {
    const prs = observed.filter(task => task.actions[reason]).map(task => task.pr)
    return { kind: 'repeated_' + reason, action, prs, frequency: ratio(prs.length, observed.length) }
  }).filter(item => item.prs.length > 1).sort((a, b) => b.prs.length - a.prs.length)
  return [...incidents, ...interventions].map((item, index) => ({ priority: index + 1, ...item }))
}

export function summarize(records, helpers = {}) {
  const reduce = helpers.summarizeHistory ?? defaultSummarizeHistory
  const agg = reduce(records)
  const byNumber = new Map(records.map(record => [record.number, record]))
  const cases = new Map()
  const recurred = new Set()
  const tasks = []
  let observed = 0, redirected = 0, recovered = 0, approval = 0, human = 0, classified = 0

  for (const view of agg.views) {
    const number = view.number
    const label = byNumber.get(number)?.observation
    const task = describe(number, view.last, label)
    tasks.push(task)
    if (task.actions !== null) {
      observed++
      if (Object.values(task.actions).includes(true)) human++
      if (task.actions.redirect) redirected++
      if (task.actions.recovery) recovered++
      if (task.actions.approval) approval++
    }
    if (task.incidents === null) continue
    classified++
    for (const pair of task.incidents) {
      if (!cases.has(pair)) cases.set(pair, new Set())
      if (cases.get(pair).size) recurred.add(number)
      cases.get(pair).add(number)
    }
  }

  const repeated = new Set()
  const candidates = []
  for (const [pair, prs] of cases) {
    if (prs.size < 2) continue
    for (const pr of prs) repeated.add(pr)
    candidates.push({ pair, distinctPRs: prs.size })
  }

  return {
    prs: agg.prs,
    completedRounds: agg.completedRounds,
    reviewedAgain: ratio(agg.reruns, agg.prs),
    verified: ratio(agg.passed, agg.prs),
    escalated: agg.escalated,
    convergenceEscalated: agg.convergenceEscalated,
    infraEscalated: agg.infraEscalated,
    unverified: agg.unverified,
    executionAttempts: agg.executionAttempts,
    executionFailures: agg.executionFailures,
    executionRetries: agg.executionRetries,
    executionFailuresByReason: agg.executionFailuresByReason,
    legacyIncompleteRecords: agg.legacyIncompleteRecords,
    humanIntervention: ratio(human, observed),
    redirection: ratio(redirected, observed),
    recovery: ratio(recovered, observed),
    requiredApproval: ratio(approval, observed),
    unknownActions: agg.prs - observed,
    recurrence: ratio(recurred.size, classified),
    inRecurringGroup: ratio(repeated.size, classified),
    unknownIncidents: agg.prs - classified,
    candidates: candidates.sort((a, b) => a.pair.localeCompare(b.pair)),
    tasks,
    recommendations: recommend(tasks, cases)
  }
}

export function metrics(dir, key, args, helpers) {
  const { authentic, save, seal } = helpers
  const isHistoryPayload = helpers.isHistoryPayload ?? defaultIsHistoryPayload
  const normalizeHistory = helpers.normalizeHistory ?? defaultNormalizeHistory
  const summarizeHistory = helpers.summarizeHistory ?? defaultSummarizeHistory

  function signed(path, number, kind) {
    const envelope = read(path)
    if (!authentic(envelope, key)) throw new Error('invalid_history_signature')
    const data = JSON.parse(envelope.payload)
    let valid = false
    if (kind === 'history') {
      if (isHistoryPayload(data) && data.number === number) {
        try {
          normalizeHistory(data, key)
          valid = true
        } catch {
          valid = false
        }
      }
    } else {
      valid = data?.attempts === undefined &&
        data?.rounds === undefined &&
        data?.schema === undefined &&
        Number.isInteger(data?.round) &&
        typeof data.head === 'string' &&
        (data.generation === undefined || (Number.isSafeInteger(data.generation) && data.generation > 0)) &&
        (data.manifest === undefined || manifestRe.test(data.manifest)) &&
        [[data.actions, isAction], [data.incidents, isIncident]].every(([value, allowed]) =>
          value === null || Array.isArray(value) && value.every(allowed)) &&
        data.number === number
    }
    if (!valid) throw new Error('wrong_history')
    return data
  }

  const records = []
  for (const name of readdirSync(dir)) {
    const match = /^pr-([1-9]\d*)\.json$/.exec(name)
    if (!match) continue
    const number = Number(match[1])
    const data = signed(join(dir, name), number, 'history')
    const file = join(dir, 'observation-' + number + '.json')
    if (existsSync(file)) data.observation = signed(file, number, 'observation')
    records.push(data)
  }
  if (args.length) {
    const [cmd, pr, actions, incidents] = args
    const data = records.find(record => String(record.number) === pr)
    if (args.length !== 4 || cmd !== 'record' || !data) throw new Error('expected_record_pr_actions_incidents')
    const view = normalizeHistory(data, key)
    const { head, round, generation, manifest } = view.last
    data.observation = {
      number: data.number,
      head,
      round,
      ...(generation !== undefined ? { generation } : {}),
      ...(manifest !== undefined ? { manifest } : {}),
      ...observation(actions, incidents)
    }
    const envelope = seal(data.observation, readFileSync(join(dir, 'signing.pem')))
    if (!authentic(envelope, key)) throw new Error('key_mismatch')
    save(join(dir, 'observation-' + pr + '.json'), envelope)
  }
  return summarize(records, { summarizeHistory })
}
