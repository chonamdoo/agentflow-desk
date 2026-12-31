import { createHash } from 'node:crypto'
import { readFileSync, realpathSync } from 'node:fs'
import { isAbsolute, resolve, sep } from 'node:path'
import { isDeepStrictEqual } from 'node:util'
import { executeQa, parseRequest } from './qa-execute.mjs'
import { select } from './qa-shadow.mjs'

const held = reason => ({ passed: false, state: 'held', authoritative: false, reasons: [reason] })

function readProof(folder, proof) {
  const path = realpathSync(resolve(folder, proof.path))
  if (!path.startsWith(folder + sep)) throw new Error('invalid_qa_path')
  const bytes = readFileSync(path)
  if (createHash('sha256').update(bytes).digest('hex') !== proof.sha256) throw new Error('qa_digest_mismatch')
  return JSON.parse(bytes)
}

function verified(result, request, cwd) {
  const { base, head, provider, task } = request
  const folder = realpathSync(request.evidence)
  const plan = select({ base, head }, cwd)
  const ids = plan.selection.extra
  const { evidence, reasonCount, ...summary } = result
  if (reasonCount !== 0 || !isDeepStrictEqual(readProof(folder, evidence), summary) ||
      summary.authoritative !== false || summary.requiredChecks.status !== 'not_executed_here' ||
      summary.task.provider !== provider || summary.task.id !== task || summary.base !== base || summary.head !== head ||
      plan.selection.blocked || summary.record !== plan.id || !isDeepStrictEqual(summary.selected, ids)) return false

  const report = readProof(folder, summary.report)
  if (report.binding.record !== plan.id || report.binding.head !== head || report.binding.base !== base ||
      report.qa.provider !== provider || report.qa.runId !== task || report.checks.length !== ids.length) return false
  if (!ids.length) return summary.state === 'not_needed' && isDeepStrictEqual(report.reasons, ['no_required_checks'])
  if (summary.state !== 'passed' || report.verdict !== 'green' || report.counts.passed !== ids.length) return false
  return ids.every((id, index) => {
    const check = report.checks[index]
    const proof = readProof(folder, check.artifact)
    return check.id === id && check.verdict === 'green' && check.executed > 0 &&
      proof.check === id && proof.verdict === 'green' && proof.executed === check.executed &&
      proof.fingerprint === check.fingerprint && proof.base === base && proof.head === head
  })
}

export async function verifyAdditional({ item, cwd, evidence, screens } = {}) {
  if (item?.complete !== true || item.evidence?.state !== 'accepted' || item.runDone?.state !== 'confirmed' ||
      item.runDone.head !== item.evidence.head) return held('managed_completion_required')
  const { base, head, repo } = item.evidence
  const { task, provider, pr } = item
  if (!Number.isSafeInteger(pr) || pr < 1 || typeof repo !== 'string' || !repo.trim() ||
      ![base, head, task, provider, cwd, evidence].every(value => typeof value === 'string' && value) ||
      !isAbsolute(cwd) || !isAbsolute(evidence)) return held('invalid_qa_context')
  try {
    const argv = ['run', '--base', base, '--head', head, '--evidence', evidence, '--provider', provider, '--task', task]
    if (screens !== undefined) argv.push('--screens', screens)
    const request = parseRequest(argv)
    const result = await executeQa(request, cwd)
    if (result.state === 'held') return { ...result, passed: false }
    if (!verified(result, request, cwd)) return held('qa_evidence_invalid')
    return { ...result, passed: true }
  } catch (error) {
    return held(/^[a-z_]+$/.test(error?.message) ? error.message : 'additional_qa_unavailable')
  }
}
