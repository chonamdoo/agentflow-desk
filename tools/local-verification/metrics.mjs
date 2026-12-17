import { existsSync, readFileSync, readdirSync } from 'node:fs'
import { join } from 'node:path'

const reasons = new Set(['approval','redirect','choice','recovery'])
const read = path => JSON.parse(readFileSync(path,'utf8'))
function list(raw, valid) {
  if (raw === 'unknown') return null
  if (raw === 'none') return []
  const values = raw.split(',')
  if (values.some(x => !valid(x))) throw new Error('invalid_observation')
  return [...new Set(values)]
}
export function observation(actions, incidents) {
  return {
    actions:list(actions,value=>reasons.has(value)),
    incidents:list(incidents,value=>/^[\w.-]{1,128}\/[\w.-]{1,128}$/.test(value))
  }
}
function ratio(count,denominator) {
  return {count,denominator,rate:denominator?count/denominator:null}
}
export function summarize(records) {
  const cases = new Map()
  const seen = new Set()
  const recurred = new Set()
  let rounds=0, reruns=0, passed=0, escalated=0, observed=0, redirected=0, approval=0, human=0, classified=0
  for (const record of [...records].sort((a,b)=>a.number-b.number)) {
    const {number, attempts, observation:label}=record
    if (seen.has(number) || !attempts.length) throw new Error('ambiguous_history')
    seen.add(number)
    const last=attempts.at(-1)
    const completed=attempts.filter(a=>a.reviewed).length
    rounds+=completed
    if (completed>1) reruns++
    if (last.outcome==='passed') passed++
    if (last.outcome==='needs_human') escalated++
    if (!label || label.head!==last.head || label.round!==last.round) continue
    if (label.actions!==null) {
      observed++
      if (label.actions.length) human++
      if (label.actions.includes('redirect')) redirected++
      if (label.actions.includes('approval')) approval++
    }
    if (label.incidents===null) continue
    classified++
    for (const pair of new Set(label.incidents)) {
      if (!cases.has(pair)) cases.set(pair,new Set())
      if (cases.get(pair).size) recurred.add(number)
      cases.get(pair).add(number)
    }
  }
  const repeated=new Set()
  const candidates=[]
  for (const [pair,prs] of cases) {
    if (prs.size<2) continue
    for (const pr of prs) repeated.add(pr)
    candidates.push({pair,distinctPRs:prs.size})
  }
  return {
    prs:seen.size,completedRounds:rounds,reviewedAgain:ratio(reruns,seen.size),
    verified:ratio(passed,seen.size),escalated,unverified:seen.size-passed,
    humanIntervention:ratio(human,observed),redirection:ratio(redirected,observed),
    requiredApproval:ratio(approval,observed),unknownActions:seen.size-observed,
    recurrence:ratio(recurred.size,classified),
    inRecurringGroup:ratio(repeated.size,classified),unknownIncidents:seen.size-classified,
    candidates:candidates.sort((a,b)=>a.pair.localeCompare(b.pair))
  }
}

export function metrics(dir,key,args,{authentic,save,seal}) {
  function signed(path,number,kind) {
    const envelope=read(path)
    if (!authentic(envelope,key)) throw new Error('invalid_history_signature')
    const data=JSON.parse(envelope.payload)
    const valid=kind==='history'
      ? Array.isArray(data?.attempts) && data.attempts.length>0
      : data?.attempts===undefined && Number.isInteger(data?.round) && typeof data.head==='string' &&
        [data.actions,data.incidents].every(value=>value===null || Array.isArray(value))
    if (!valid || data.number!==number) throw new Error('wrong_history')
    return data
  }
  const records=[]
  for (const name of readdirSync(dir)) {
    const match=/^pr-([1-9]\d*)\.json$/.exec(name)
    if (!match) continue
    const number=Number(match[1])
    const data=signed(join(dir,name),number,'history')
    const file=join(dir,'observation-'+number+'.json')
    if (existsSync(file)) data.observation=signed(file,number,'observation')
    records.push(data)
  }
  if (args.length) {
    const [cmd,pr,actions,incidents]=args
    const data=records.find(record=>String(record.number)===pr)
    if (args.length!==4 || cmd!=='record' || !data) throw new Error('expected_record_pr_actions_incidents')
    const {head,round}=data.attempts.at(-1)
    data.observation={number:data.number,head,round,...observation(actions,incidents)}
    const envelope=seal(data.observation,readFileSync(join(dir,'signing.pem')))
    if (!authentic(envelope,key)) throw new Error('key_mismatch')
    save(join(dir,'observation-'+pr+'.json'),envelope)
  }
  return summarize(records)
}
