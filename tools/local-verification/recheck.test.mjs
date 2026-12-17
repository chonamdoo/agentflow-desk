import test from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import { createHash, generateKeyPairSync } from 'node:crypto'
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { save, seal } from './verify.mjs'

const digest = value=>createHash('sha256').update(value).digest('hex')

function setup(t) {
  const home=realpathSync(mkdtempSync(join(tmpdir(),'af-recheck-')))
  t.after(()=>rmSync(home,{recursive:true,force:true}))
  const cwd=join(home,'repo')
  mkdirSync(cwd)
  const options={cwd,encoding:'utf8',timeout:10000,env:{HOME:home,GIT_ALLOW_PROTOCOL:'file',PATH:home+':/usr/bin:/bin'}}
  const git=(...args)=>execFileSync('git',args,options).trim()
  const repo='example/project', branch='main', project='fixture'
  git('init','-q')
  git('remote','add','origin','https://github.com/'+repo+'.git')
  const source=join(cwd,'source')
  writeFileSync(source,'original')
  git('add','source')
  git('-c','user.name=Test','-c','user.email=test@example.invalid','commit','-qm','initial')
  const head=git('rev-parse','HEAD')
  const base='b'.repeat(40)
  const remote={full_name:repo}
  options.env.SNAPSHOT=JSON.stringify({number:7,state:'open',head:{repo:remote,sha:head},base:{repo:remote,ref:branch,sha:base}})
  options.env.BRANCH=JSON.stringify({commit:{sha:base}})
  writeFileSync(join(home,'gh'),`#!/bin/sh
case "$*" in
  "api repos/example/project/pulls/7") printf "%s" "$SNAPSHOT" ;;
  "api repos/example/project/branches/main") printf "%s" "$BRANCH" ;;
  "api --method POST repos/example/project/statuses/"*) exit 0 ;;
  *) exit 2 ;;
esac
`,{mode:0o700})
  const dir=join(home,'.agentflow-desk','verified-projects',digest(project))
  mkdirSync(dir,{recursive:true})
  copyFileSync(new URL('verify.mjs',import.meta.url),join(home,'verify.mjs'))
  const {privateKey,publicKey}=generateKeyPairSync('ec',{namedCurve:'prime256v1'})
  const key=publicKey.export({type:'spki',format:'der'}).toString('base64')
  save(join(home,'config.json'),{repo,branch,project,common:join(cwd,'.git')})
  save(join(dir,'policy.json'),{repo,branch,key})
  const proof=join(dir,digest([project,'pr-7',head].join('\0'))+'.json')
  const history=join(home,'pr-7.json')
  const receipt=JSON.stringify({target:{project,head,run:'pr-7'},regressions:2})
  const envelope=seal({repo,branch,base,pr:7,round:1,issued:Math.floor(Date.now()/1000),receipt},privateKey)
  save(proof,envelope)
  const attempt={head,round:1,outcome:'passed',receiptDigest:digest(envelope.payload)}
  const record=extra=>save(history,seal({number:7,attempts:[{...attempt,...extra}]},privateKey))
  record({})
  const check=(args=['check','7'])=>spawnSync(process.execPath,[join(home,'verify.mjs'),...args],options)
  return {check,record,history,proof,source,git,env:options.env}
}

test('check requires the same clean checkout and never renews a receipt',t=>{
  const {check,source,git,proof,history}=setup(t)
  const snapshot=()=>[proof,history].map(file=>readFileSync(file,'utf8'))
  const before=snapshot()
  assert.equal(JSON.parse(check().stdout).ready,true)
  writeFileSync(source,'different')
  assert.match(check().stderr,/dirty_checkout/)
  git('add','source')
  assert.match(check().stderr,/dirty_checkout/)
  git('reset','-q','HEAD','source')
  writeFileSync(source,'original')
  writeFileSync(source+'.tmp','untracked')
  assert.match(check().stderr,/dirty_checkout/)
  rmSync(source+'.tmp')
  assert.equal(JSON.parse(check().stdout).ready,true)
  assert.deepEqual(snapshot(),before)
})

test('PR base can still name a previous tip after the target branch advances',t=>{
  const {check,env}=setup(t)
  env.BRANCH=JSON.stringify({commit:{sha:'c'.repeat(40)}})
  const result=check()
  assert.equal(result.status,1,result.stdout)
  assert.match(result.stderr,/base_changed/)
})

test('check rejects superseded success and unauthenticated history',t=>{
  const {check,record,history}=setup(t)
  for (const extra of [{outcome:'verification_failed'},{head:'a'.repeat(40)},{round:2},
    {receiptDigest:undefined},{receiptDigest:'0'.repeat(64)}]) {
    record(extra)
    assert.match(check().stderr,/not_current/)
  }
  const forged=JSON.parse(readFileSync(history))
  save(history,{...forged,payload:forged.payload+' '})
  assert.match(check().stderr,/invalid_history_signature/)
  rmSync(history)
  assert.match(check().stderr,/not_current/)
})

test('invalid history cannot start a new attempt or pass recheck',t=>{
  const {check,history}=setup(t)
  for (const value of [null,false,0,'',{}]) {
    save(history,value)
    const before=readFileSync(history,'utf8')
    for (const result of [check(),check(['7'])]) {
      assert.equal(result.status,1)
      assert.match(result.stderr,/invalid_history_signature/)
    }
    assert.equal(readFileSync(history,'utf8'),before)
  }
})
