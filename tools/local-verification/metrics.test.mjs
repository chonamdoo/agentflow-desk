import test from 'node:test'
import { execFileSync } from 'node:child_process'
import { copyFileSync, mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { createHash, generateKeyPairSync } from 'node:crypto'
import assert from 'node:assert/strict'
import { authentic, save, seal } from './verify.mjs'
import { metrics, observation, summarize } from './metrics.mjs'

function record(number,actions,incidents) {
  const head='a'.repeat(40)
  return {
    number,attempts:[{head,round:1,reviewed:true,outcome:'passed'}],
    observation:{head,round:1,...observation(actions,incidents)}
  }
}

test('unobserved actions and incidents have no denominator',()=>{
  const stats=summarize([record(1,'unknown','unknown')])
  assert.deepEqual(stats.redirection,{count:0,denominator:0,rate:null})
  assert.equal(stats.inRecurringGroup.rate,null)
  assert.equal(stats.unknownActions,1)
  assert.equal(stats.unknownIncidents,1)
  assert.equal(summarize([]).verified.rate,null)
})

test('approval, redirection and retries use different units',()=>{
  const one=record(1,'approval','none')
  const two=record(2,'redirect,redirect,choice','unknown')
  two.attempts.unshift({round:1,reviewed:true,outcome:'changes_requested'})
  two.attempts[1].round=two.observation.round=2
  const stale=record(3,'redirect','none')
  stale.attempts.push({head:'b'.repeat(40),round:2,reviewed:true,outcome:'changes_requested'},{head:'c'.repeat(40),round:3,reviewed:true,outcome:'needs_human'})
  const stats=summarize([one,two,stale])
  assert.equal(stats.completedRounds,6)
  assert.equal(stats.reviewedAgain.count,2)
  assert.equal(stats.escalated,1)
  assert.equal(stats.unknownActions,1)
  assert.equal(stats.requiredApproval.rate,0.5)
  assert.equal(stats.redirection.rate,0.5)
  assert.equal(stats.humanIntervention.rate,1)
  assert.throws(()=>summarize([one,one]))
  assert.throws(()=>observation('invalid','none'))
})

test('only identical confirmed issue and regression pairs across distinct PRs qualify',()=>{
  const first=record(1,'none','123/r10,123/r10,123/r11')
  const other=record(2,'none','124/r10')
  assert.deepEqual(summarize([first,other]).candidates,[])
  const stats=summarize([first,other,record(3,'none','123/r10,123/r11'),record(4,'unknown','unknown')])
  assert.deepEqual(stats.candidates,[{pair:'123/r10',distinctPRs:2},{pair:'123/r11',distinctPRs:2}])
  assert.deepEqual(stats.recurrence,{count:1,denominator:3,rate:1/3})
  assert.deepEqual(stats.inRecurringGroup,{count:2,denominator:3,rate:2/3})
})

test('installed command loads metrics with an empty history',t=>{
  const home=realpathSync(mkdtempSync(join(tmpdir(),'af-metrics-')))
  t.after(()=>rmSync(home,{recursive:true,force:true}))
  const options={cwd:home,encoding:'utf8',env:{HOME:home,PATH:process.env.PATH},timeout:10000}
  execFileSync('git',['init','-q'],options)
  execFileSync('git',['remote','add','origin','https://github.com/example/project.git'],options)
  for (const file of ['verify.mjs','metrics.mjs'])
    copyFileSync(new URL(file,import.meta.url),join(home,file))
  const project='fixture'
  const dir=join(home,'.agentflow-desk','verified-projects',createHash('sha256').update(project).digest('hex'))
  mkdirSync(dir,{recursive:true})
  writeFileSync(join(dir,'policy.json'),JSON.stringify({key:'unused'}))
  writeFileSync(join(home,'config.json'),JSON.stringify({project,common:join(home,'.git'),repo:'example/project'}))
  const raw=execFileSync(process.execPath,['verify.mjs','metrics'],options)
  assert.deepEqual(JSON.parse(raw),summarize([]))
})

test('repeated raw labels on one PR are not a recurrence',()=>{
  const one=record(1,'none','123/r10')
  one.observation.incidents.push('123/r10')
  assert.equal(summarize([one]).recurrence.count,0)
})

test('signed history and labels cannot replace each other',t=>{
  const dir=mkdtempSync(join(tmpdir(),'af-labels-'))
  t.after(()=>rmSync(dir,{recursive:true,force:true}))
  const {privateKey,publicKey}=generateKeyPairSync('ec',{namedCurve:'prime256v1'})
  const key=publicKey.export({format:'der',type:'spki'}).toString('base64')
  const query=()=>metrics(dir,key,[],{authentic,save,seal})
  const history=join(dir,'pr-1.json')
  const label=join(dir,'observation-1.json')
  const {observation,...data}=record(1,'approval','none')
  const signedHistory=seal(data,privateKey)
  const signedLabel=seal({number:1,...observation},privateKey)
  save(history,signedLabel)
  assert.throws(query,/wrong_history/)
  save(history,signedHistory)
  save(label,signedHistory)
  assert.throws(query,/wrong_history/)
  save(label,signedLabel)
  assert.equal(query().requiredApproval.count,1)
})
