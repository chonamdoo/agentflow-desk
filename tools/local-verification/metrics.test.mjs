import test from 'node:test'
import { execFileSync } from 'node:child_process'
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { createHash, generateKeyPairSync } from 'node:crypto'
import assert from 'node:assert/strict'
import { authentic, save, seal } from './verify.mjs'
import { metrics, observation, summarize } from './metrics.mjs'

const digest=value=>createHash('sha256').update(value).digest('hex')

function newKeys() {
  const {privateKey,publicKey}=generateKeyPairSync('ec',{namedCurve:'prime256v1'})
  return {privateKey,key:publicKey.export({format:'der',type:'spki'}).toString('base64')}
}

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
  writeFileSync(join(home,'af-desk-tools'),'')
  const files={'af-desk-tools':digest('')}
  for (const file of ['verify.mjs','isolation.mjs','metrics.mjs']) {
    copyFileSync(new URL(file,import.meta.url),join(home,file))
    files[file]=digest(readFileSync(join(home,file)))
  }
  const project='fixture'
  const dir=join(home,'.agentflow-desk','verified-projects',digest(project))
  mkdirSync(dir,{recursive:true})
  const {privateKey,key}=newKeys()
  const target={repo:'example/project',branch:'main'}
  save(join(dir,'policy.json'),{...target,key})
  save(join(dir,'integrity.json'),seal({project,files},privateKey))
  save(join(home,'config.json'),{...target,project,common:join(home,'.git')})
  const raw=execFileSync(process.execPath,['verify.mjs','metrics'],options)
  assert.deepEqual(JSON.parse(raw),summarize([]))
})

test('repeated raw labels on one PR are not a recurrence',()=>{
  const one=record(1,'none','123/r10')
  one.observation.incidents.push('123/r10')
  assert.equal(summarize([one]).recurrence.count,0)
})

const tasks=(...labels)=>labels.map(([actions,incidents],index)=>record(index+1,actions,incidents))
const later=round=>({head:'b'.repeat(40),round,reviewed:true,outcome:'passed'})

test('each task separates approval, confirmed zero, unknown, stale and missing labels',()=>{
  const records=tasks(['approval','none'],['none','none'],['unknown','unknown'],['redirect,recovery','123/r10'],['none','none'])
  records[3].attempts.push(later(2))
  delete records[4].observation
  const stats=summarize(records.reverse())
  const zero={approval:false,redirect:false,choice:false,recovery:false}
  assert.deepEqual(stats.tasks.map(task=>[task.pr,task.observation,task.actions,task.incidents]),[
    [1,'current',{...zero,approval:true},[]],[2,'current',zero,[]],[3,'current',null,null],[4,'stale',null,null],[5,'missing',null,null]
  ])
  assert.equal(stats.tasks[3].head,'b'.repeat(40))
  assert.deepEqual(stats.recovery,{count:0,denominator:2,rate:0})
  assert.deepEqual([stats.unknownActions,stats.unknownIncidents],[3,3])
})

test('recommendations rank recurring incidents before repeated interventions',()=>{
  const records=tasks(['redirect','9/a,9/b,9/c'],['redirect,recovery','9/a,9/c'],['recovery','9/b'],
    ['none','9/d,9/e'],['approval','9/d,9/e,9/c'],['unknown','unknown'])
  const {recommendations}=summarize(records)
  assert.deepEqual(recommendations.map(item=>[item.priority,item.pair ?? item.kind,item.prs]),[
    [1,'9/c',[1,2,5]],[2,'9/a',[1,2]],[3,'9/b',[1,3]],[4,'9/d',[4,5]],[5,'9/e',[4,5]],
    [6,'repeated_recovery',[2,3]],[7,'repeated_redirect',[1,2]]
  ])
  assert.deepEqual([recommendations[0],recommendations[6]],[{
    priority:1,kind:'recurring_incident',action:'review_shared_cause',pair:'9/c',prs:[1,2,5],
    frequency:{count:3,denominator:5,rate:3/5},intervention:{count:2,denominator:3,rate:2/3}
  },{
    priority:7,kind:'repeated_redirect',action:'clarify_task_context',prs:[1,2],frequency:{count:2,denominator:5,rate:2/5}
  }])
  assert.deepEqual(summarize(records.reverse()).recommendations,recommendations)
})

test('more frequent redirection ranks before recovery',()=>{
  const {recommendations}=summarize(tasks(['redirect,recovery','none'],['redirect,recovery','none'],['redirect','none']))
  assert.deepEqual(recommendations.map(item=>item.kind),['repeated_redirect','repeated_recovery'])
})

test('single, approval-only and unobserved interventions never become recommendations',()=>{
  const records=tasks(['redirect','123/r10'],['redirect','123/r10'],['approval','none'],['approval','none'],['unknown','unknown'])
  records[0].observation.actions.push('redirect')
  records[0].observation.incidents.push('123/r10')
  records[1].attempts[0].head='b'.repeat(40)
  assert.deepEqual(summarize(records).recommendations,[])
})

test('incident intervention stays unknown when its actions were not observed',()=>{
  const {recommendations}=summarize(tasks(['unknown','123/r10'],['unknown','123/r10']))
  assert.deepEqual(recommendations[0].intervention,{count:0,denominator:0,rate:null})
})

function store(t) {
  const dir=mkdtempSync(join(tmpdir(),'af-labels-'))
  t.after(()=>rmSync(dir,{recursive:true,force:true}))
  const {privateKey,key}=newKeys()
  const query=(...args)=>metrics(dir,key,args,{authentic,save,seal})
  const write=(name,data)=>save(join(dir,name+'-1.json'),seal({number:1,...data},privateKey))
  return {dir,privateKey,query,write}
}

test('a recorded label expires after HEAD changes and can be recorded again',t=>{
  const {dir,privateKey,query,write}=store(t)
  writeFileSync(join(dir,'signing.pem'),privateKey.export({format:'pem',type:'pkcs8'}))
  const {attempts}=record(1,'none','none')
  const assertLabel=(stats,state,redirection)=>assert.deepEqual([stats.tasks[0].observation,stats.redirection],[state,redirection])
  const unlabeled={count:0,denominator:0,rate:null}
  write('pr',{attempts})
  assertLabel(query(),'missing',unlabeled)
  assertLabel(query('record','1','redirect','123/r10'),'current',{count:1,denominator:1,rate:1})
  write('pr',{attempts:[...attempts,later(2)]})
  assertLabel(query(),'stale',unlabeled)
  assertLabel(query('record','1','none','none'),'current',{count:0,denominator:1,rate:0})
})

test('free text is rejected or omitted even when signed',t=>{
  const {query,write}=store(t)
  const {observation:valid,attempts}=record(1,'redirect','123/r10')
  const prompt='private prompt text'
  attempts[0].note=prompt
  write('pr',{attempts})
  for (const invalid of [{actions:[prompt]},{incidents:[prompt]},{incidents:[['123/r10']]}]) {
    write('observation',{...valid,...invalid})
    assert.throws(query,{message:'wrong_history'})
  }
  write('observation',{...valid,note:prompt})
  assert.equal(JSON.stringify(query()).includes(prompt),false)
  assert.throws(()=>observation(prompt,'none'),{message:'invalid_observation'})
})

test('signed history and labels cannot replace each other',t=>{
  const {dir,privateKey,query}=store(t)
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

test('v2 observation expires when generation or manifest changes on the same round',t=>{
  const {dir,privateKey,query}=store(t)
  writeFileSync(join(dir,'signing.pem'),privateKey.export({format:'pem',type:'pkcs8'}))
  const head='a'.repeat(40), base='b'.repeat(40), m1='1'.repeat(64), m2='2'.repeat(64), raw='f'.repeat(64)
  const makeV2=(generation,manifest,suffix)=>({
    schema:'af-local-review-history/2',number:1,project:'fixture',repo:'example/project',branch:'main',revision:generation,
    rounds:[{
      round:1,head,mergeBase:base,manifest,generation,paths:['source.rs'],started:1,finished:2,outcome:'passed',changesSeen:false,
      reviewers:[
        {slot:0,provider:'provider-a',model:'model-a',attempts:[{attempt:1,session:'a-'+suffix,generation,head,mergeBase:base,manifest,started:1,finished:2,state:'responded',verdict:'approve',raw_sha256:raw,findings:[]}]},
        {slot:1,provider:'provider-b',model:'model-b',attempts:[{attempt:1,session:'b-'+suffix,generation,head,mergeBase:base,manifest,started:1,finished:2,state:'responded',verdict:'approve',raw_sha256:raw,findings:[]}]}
      ]
    }]
  })
  save(join(dir,'pr-1.json'),seal(makeV2(1,m1,'1'),privateKey))
  const recorded=query('record','1','redirect','123/r10')
  assert.equal(recorded.tasks[0].observation,'current')
  assert.equal(recorded.executionAttempts,2)
  assert.equal(recorded.executionFailures,0)
  save(join(dir,'pr-1.json'),seal(makeV2(2,m1,'2'),privateKey))
  assert.equal(query().tasks[0].observation,'stale')
  save(join(dir,'pr-1.json'),seal(makeV2(1,m2,'3'),privateKey))
  assert.equal(query().tasks[0].observation,'stale')
})
