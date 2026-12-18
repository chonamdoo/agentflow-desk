import test from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import { createHash, generateKeyPairSync } from 'node:crypto'
import { appendFileSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { request, save, seal } from './verify.mjs'

const digest = value=>createHash('sha256').update(value).digest('hex')
const read = path=>JSON.parse(readFileSync(path,'utf8'))
const tip = sha=>JSON.stringify({commit:{sha}})
const newKeys = ()=>generateKeyPairSync('ec',{namedCurve:'prime256v1'})
const providers = ['claude','codex','agy'], gates = ['complete','merge']
const pinned = ['verify.mjs','isolation.mjs','metrics.mjs','af-desk-tools']
const digests = folder=>Object.fromEntries(pinned.map(name=>[name,digest(readFileSync(join(folder,name)))]))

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
  const commit=content=>{
    writeFileSync(source,content)
    git('add','source')
    git('-c','user.name=Test','-c','user.email=test@example.invalid','commit','-qm',content)
    return git('rev-parse','HEAD')
  }
  const base=commit('initial'), head=commit('original')
  const remote={full_name:repo}
  const pull=(sha,extra)=>JSON.stringify({number:7,state:'open',head:{repo:remote,sha},base:{repo:remote,ref:branch,sha:base},...extra})
  options.env.SNAPSHOT=pull(head)
  options.env.MERGED=pull(head,{state:'closed',merged:true,merge_commit_sha:'e'.repeat(40)})
  options.env.OTHER=pull(head,{number:8})
  options.env.BRANCH=tip(base)
  const log=join(home,'calls')
  writeFileSync(log,'')
  writeFileSync(join(home,'gh'),`#!/bin/sh
printf "%s|%s\\n" "$GH_REPO" "$*" >> "${log}"
case "$*" in
  "api repos/example/project/pulls/7")
    if [ -e "${home}/merged" ]; then printf "%s" "$MERGED"; else printf "%s" "$SNAPSHOT"; fi ;;
  "api repos/example/project/pulls/8") printf "%s" "$OTHER" ;;
  "api repos/example/project/branches/main") printf "%s" "$BRANCH" ;;
  "api --method POST repos/example/project/statuses/"*) exit 0 ;;
  "api repos/example/project") printf '{"default_branch":"main"}' ;;
  "repo view --json nameWithOwner --jq .nameWithOwner") printf "example/project" ;;
  "pr merge 7 --squash --match-head-commit ${head}")
    [ "$MERGE" != fail ] || exit 1
    [ "$MERGE" = queued ] || : > "${home}/merged" ;;
  *) exit 2 ;;
esac
`,{mode:0o700})
  const dir=join(home,'.agentflow-desk','verified-projects',digest(project))
  mkdirSync(dir,{recursive:true})
  for (const name of pinned.slice(0,3)) copyFileSync(new URL(name,import.meta.url),join(home,name))
  writeFileSync(join(home,'af-desk-tools'),'#!/bin/sh\nexit 1\n',{mode:0o700})
  const {privateKey,publicKey}=newKeys()
  const key=publicKey.export({type:'spki',format:'der'}).toString('base64')
  save(join(home,'config.json'),{repo,branch,project,common:join(cwd,'.git')})
  save(join(dir,'policy.json'),{repo,branch,key})
  const pins=join(dir,'integrity.json')
  const pin=(signer=privateKey,extra={})=>save(pins,seal({project,files:digests(home),...extra},signer))
  pin()
  const proofFor=task=>join(dir,digest([project,task,head].join('\0'))+'.json')
  const proof=proofFor('pr-7')
  const history=join(home,'pr-7.json')
  const receipt=regressions=>JSON.stringify({target:{project,head,run:'pr-7'},regressions})
  const record=extra=>save(history,seal({number:7,attempts:[
    {head,round:1,outcome:'passed',receiptDigest:digest(read(proof).payload),...extra}]},privateKey))
  const issue=(claim={},signer=privateKey)=>{
    save(proof,seal({repo,branch,base,pr:7,round:1,issued:Math.floor(Date.now()/1000),receipt:receipt(2),...claim},signer))
    record({})
  }
  issue()
  const check=(args=['check','7'])=>spawnSync(process.execPath,[join(home,'verify.mjs'),...args],options)
  const accept=args=>{
    const result=check(args)
    assert.equal(result.status,0,result.stderr)
    return JSON.parse(result.stdout)
  }
  const refuse=(reason,...args)=>{
    const result=check(args)
    assert.deepEqual([result.status,result.stdout],[1,''],args.join(' '))
    assert.match(result.stderr,reason)
  }
  const refuseGates=(reason,number='7',task='pr-7')=>{
    for (const provider of providers) for (const gate of gates) refuse(reason,gate,provider,number,task)
  }
  const calls=()=>readFileSync(log,'utf8').split('\n').filter(line=>line && !/\|(api repos\/|repo view )/.test(line))
  return {home,options,env:options.env,source,git,commit,pull,base,head,privateKey,pin,pins,proof,proofFor,history,
    receipt,record,issue,check,accept,refuse,refuseGates,calls}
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

for (const provider of providers) {
  test(provider+' completes read-only and merges only the verified head',t=>{
    const {accept,refuse,calls,history,proof,base,head}=setup(t)
    const snapshot=()=>[proof,history].map(file=>readFileSync(file,'utf8'))
    const before=snapshot()
    const target=[provider,'7','pr-7']
    const bound={number:7,head,ready:true,round:1,provider,repo:'example/project',branch:'main',project:'fixture',
      task:'pr-7',base,regressions:2}
    assert.deepEqual(accept(['complete',...target]),{...bound,action:'complete'})
    assert.deepEqual(calls(),[])
    assert.deepEqual(accept(['merge',...target]),{...bound,action:'merge',merged:true,mergeCommit:'e'.repeat(40)})
    refuse(/pr_mismatch/,'merge',...target)
    assert.deepEqual(calls(),['github.com/example/project|pr merge 7 --squash --match-head-commit '+head])
    assert.deepEqual(snapshot(),before)
  })
}

test('no provider can complete or merge with absent, failed or altered evidence',t=>{
  const {refuseGates,calls,issue,record,receipt,proof,history,source,env,base}=setup(t)
  const other='c'.repeat(40)
  const cases=[
    [/not_current/,()=>rmSync(proof),()=>rmSync(history),
      ()=>record({outcome:'verification_failed'}),()=>record({outcome:'incomplete'}),
      ()=>issue({issued:Math.floor(Date.now()/1000)-86500}),()=>issue({base:other}),
      ()=>issue({pr:8}),()=>issue({repo:'example/other'})],
    [/invalid_signature/,()=>issue({},newKeys().privateKey),()=>{
      const signed=read(proof)
      save(proof,{...signed,payload:signed.payload.replace('"round":1','"round":2')})
    }],
    [/missing_regressions/,()=>issue({receipt:receipt(0)}),()=>issue({receipt:receipt()})],
    [/dirty_checkout/,()=>writeFileSync(source,'different')],
    [/base_changed/,()=>{ env.BRANCH=tip(other) }]
  ]
  for (const [reason,...alterations] of cases) for (const alter of alterations) {
    issue()
    writeFileSync(source,'original')
    env.BRANCH=tip(base)
    alter()
    refuseGates(reason)
  }
  assert.deepEqual(calls(),[])
})

test('no provider can use evidence issued for another target',t=>{
  const {refuseGates,calls,proof,proofFor,history,home,commit,env,pull}=setup(t)
  copyFileSync(proof,proofFor('pr-8'))
  for (const target of [['7','other-task'],['7','pr-8'],['8','pr-7']]) refuseGates(/not_current/,...target)
  copyFileSync(history,join(home,'pr-8.json'))
  refuseGates(/invalid_history/,'8')
  const next=commit('next')
  refuseGates(/pr_mismatch/)
  env.SNAPSHOT=pull(next)
  refuseGates(/not_current/)
  assert.deepEqual(calls(),[])
})

test('a merge is reported only after GitHub confirms it',t=>{
  const {home,accept,refuse,calls,env,pull,head}=setup(t)
  const target=['merge','claude','7','pr-7']
  for (const [outcome,reason] of [['fail',/merge_failed/],['queued',/merge_not_confirmed/]]) {
    env.MERGE=outcome
    refuse(reason,...target)
  }
  assert.equal(calls().length,2)
  delete env.MERGE
  const confirmed={state:'closed',merged:true,merge_commit_sha:'e'.repeat(40)}
  for (const [sha,change] of [[head,{merged:false}],[head,{merged:undefined}],[head,{merged:'true'}],['a'.repeat(40),{}],
    [head,{merge_commit_sha:null}],[head,{merge_commit_sha:'e'.repeat(39)}]]) {
    env.MERGED=pull(sha,{...confirmed,...change})
    refuse(/merge_not_confirmed/,...target)
    rmSync(join(home,'merged'))
  }
  env.MERGED=pull(head,confirmed)
  assert.equal(accept(target).merged,true)
})

test('a lock left by another process blocks every path and is never removed',t=>{
  const {home,refuse,calls,history,proof}=setup(t)
  const snapshot=()=>[proof,history].map(file=>readFileSync(file,'utf8'))
  const before=snapshot(), lock=history+'.lock'
  mkdirSync(lock)
  for (const args of [['check','7'],['7'],...gates.map(gate=>[gate,'claude','7','pr-7'])]) refuse(/verification_in_progress/,...args)
  assert.equal(existsSync(lock),true)
  assert.equal(existsSync(join(home,'merged')),false)
  assert.deepEqual([snapshot(),calls()],[before,[]])
})

test('gates need an explicit provider, PR and task',()=>{
  const invalid=['',' claude',' claude 7',' 7 pr-7',' other 7 pr-7',' Claude 7 pr-7',' claude 0 pr-7',' claude 07 pr-7',
    ' claude 7x pr-7',' claude '+'9'.repeat(16)+' pr-7',' claude 7 ',' claude 7 a/b',' claude 7 pr-7 extra']
  for (const gate of gates) for (const args of invalid)
    assert.throws(()=>request((gate+args).split(' '),{}),/^Error: invalid_arguments$/,args)
  assert.deepEqual(request(['check','7'],{}),{action:'check',provider:undefined,number:7,task:'pr-7'})
  assert.deepEqual(request(['7','run-1'],{}),{action:'verify',provider:undefined,number:7,task:'run-1'})
})

test('managed context is complete, matches the target and is never inferred',t=>{
  const context=(pr,task,required)=>({AF_VERIFY_PR:pr,AF_VERIFY_TASK:task,AF_VERIFY_REQUIRED:required})
  const managed=context('7','run-1')
  const rejected=[
    [/^Error: missing_managed_context$/,[undefined,undefined,'1'],[undefined,undefined,''],[undefined,undefined,'false'],['7'],[undefined,'run-1'],['','run-1'],['07','run-1'],['7','']],
    [/^Error: managed_target_mismatch$/,['8','run-1'],['7','run-2']]
  ]
  for (const args of [...gates.map(gate=>[gate,'codex','7','run-1']),['check','7','run-1'],['7','run-1']]) {
    for (const [reason,...contexts] of rejected) for (const values of contexts)
      assert.throws(()=>request(args,context(...values)),reason)
    for (const env of [{},managed,context('7','run-1','1')]) assert.equal(request(args,env).task,'run-1')
  }
  assert.throws(()=>request(['check','7'],managed),/managed_target_mismatch/)
  const {refuse,calls,env}=setup(t)
  for (env.AF_VERIFY_REQUIRED of ['1','']) for (const gate of gates) refuse(/missing_managed_context/,gate,'agy','7','pr-7')
  assert.deepEqual(calls(),[])
})

test('a managed project needs a whole context and must be the configured project',t=>{
  const {accept,refuse,calls,env}=setup(t)
  const paths=[['check','7'],['7'],...gates.map(gate=>[gate,'claude','7','pr-7'])]
  const context=extra=>{
    for (const name of Object.keys(env)) if (name.startsWith('AF_VERIFY_')) delete env[name]
    Object.assign(env,extra)
  }
  const whole={AF_VERIFY_PROJECT:'fixture',AF_VERIFY_PR:'7',AF_VERIFY_TASK:'pr-7'}
  for (const [reason,extra] of [[/missing_managed_context/,{AF_VERIFY_PROJECT:'fixture'}],
    [/missing_managed_context/,{AF_VERIFY_PROJECT:'fixture',AF_VERIFY_REQUIRED:'0'}],
    [/missing_managed_context/,{...whole,AF_VERIFY_TASK:''}],[/missing_managed_context/,{...whole,AF_VERIFY_PROJECT:''}],
    [/managed_target_mismatch/,{...whole,AF_VERIFY_PROJECT:'other'}],[/managed_target_mismatch/,{...whole,AF_VERIFY_PROJECT:'Fixture'}]]) {
    context(extra)
    for (const args of paths) refuse(reason,...args)
  }
  assert.deepEqual(calls(),[])
  assert.throws(()=>request(['check','7'],whole),/managed_target_mismatch/)
  context(whole)
  for (const args of [paths[0],...paths.slice(2)]) assert.equal(accept(args).ready,true)
})

test('every path refuses a missing, foreign or mismatched integrity pin',t=>{
  const {accept,refuse,calls,home,pin,pins}=setup(t)
  const refuseAll=reason=>{
    for (const args of [['check','7'],['7'],...gates.map(gate=>[gate,'claude','7','pr-7'])]) refuse(reason,...args)
  }
  rmSync(pins)
  refuseAll(/missing_integrity_pin/)
  pin(newKeys().privateKey)
  refuseAll(/invalid_integrity_signature/)
  for (const extra of [{project:'other'},{files:{}}]) {
    pin(undefined,extra)
    refuseAll(/integrity_mismatch/)
  }
  pin()
  for (const name of pinned) {
    const path=join(home,name), original=readFileSync(path)
    appendFileSync(path,'\n')
    refuseAll(/integrity_mismatch/)
    writeFileSync(path,original)
    accept(['check','7'])
  }
  rmSync(join(home,'isolation.mjs'))
  refuseAll(/integrity_mismatch/)
  assert.deepEqual(calls(),[])
})

test('install pins the exact files it copies and keeps the server policy shape',t=>{
  const {home,options}=setup(t)
  const verifier=fileURLToPath(new URL('verify.mjs',import.meta.url))
  const store=join(home,'.local','state','agent-flow','afdesk',digest('installed'))
  const dir=join(home,'.agentflow-desk','verified-projects',digest('installed'))
  const policy=()=>readFileSync(join(dir,'policy.json'),'utf8')
  const installed=()=>{
    const result=spawnSync(process.execPath,[verifier,'install','installed',join(home,'af-desk-tools')],options)
    assert.equal(result.status,0,result.stderr)
    recheck(/not_current/)
    return policy()
  }
  const recheck=reason=>assert.match(spawnSync('git',['af-verify','complete','claude','7','pr-7'],options).stderr,reason)
  const first=installed()
  assert.deepEqual(Object.keys(JSON.parse(first)).sort(),['branch','key','repo'])
  assert.deepEqual(JSON.parse(read(join(dir,'integrity.json')).payload).files,digests(store))
  appendFileSync(join(store,'isolation.mjs'),'\n')
  recheck(/integrity_mismatch/)
  rmSync(join(dir,'integrity.json'))
  recheck(/missing_integrity_pin/)
  assert.equal(installed(),first)
})

test('reinstall moves its own alias to a new Node path and never replaces another alias',t=>{
  const {home,options,git}=setup(t)
  const entry=join(home,'.local','state','agent-flow','afdesk',digest('installed'),'verify.mjs')
  const current=`!'${process.execPath}' '${entry}'`
  const set=value=>git('config','--local','--replace-all','alias.af-verify',value)
  const aliases=()=>git('config','--local','--get-all','alias.af-verify')
  const install=()=>spawnSync(process.execPath,[fileURLToPath(new URL('verify.mjs',import.meta.url)),'install','installed',join(home,'af-desk-tools')],options)
  const foreign=["!'/old/node' '/other/verify.mjs'",`!'old/node' '${entry}'`,`!'/old/wrapper' '${entry}'`,`!'/old/node' '${entry}' check`,
    `!'/old/node' '${entry}'; true`,`!'/old/node' --require /x '${entry}'`,`!/old/node ${entry}`,'status']
  for (const value of foreign) {
    set(value)
    const result=install()
    assert.deepEqual([result.status,result.stdout,result.stderr],[1,'','alias_already_in_use\n'],value)
    assert.equal(aliases(),value)
    assert.equal(existsSync(entry),false)
  }
  set(`!'/old/node' '${entry}'`)
  git('config','--local','--add','alias.af-verify',current)
  assert.match(install().stderr,/alias_already_in_use/)
  for (const value of [`!'/old/node' '${entry}'`,current]) {
    set(value)
    const result=install()
    assert.equal(result.status,0,result.stderr)
    assert.equal(aliases(),current)
  }
  assert.match(spawnSync('git',['af-verify','check','7'],options).stderr,/not_current/)
})

const standIn=String.raw`
const {appendFileSync,writeFileSync}=require('node:fs')
const {createHash}=require('node:crypto')
const {AFDESK_HOME:scoped,AFDESK_ATTACH_PORT:port,AFDESK_FACTORY_EVIDENCE_DIR:folder,USED,PLAN,FAIL,TAMPER}=process.env
const [role,...args]=process.argv.slice(2)
const print=value=>console.log(JSON.stringify(value))
const plan=JSON.parse(PLAN)
appendFileSync(USED,JSON.stringify({role,scoped,port})+'\n')
if (role!=='tools') print({...JSON.parse(args.at(-1).split('\n').find(line=>line.startsWith('{"head_sha"'))),verdict:'approve'})
else if (args.includes('--plan')) print(plan)
else if (FAIL) process.exit(1)
else {
  const {head_sha:head,base_sha}=plan
  const [project,run]=args.slice(4,6)
  const report='d'.repeat(64)
  const name=createHash('sha256').update([project,run,head].join('\0')).digest('hex')
  writeFileSync(folder+'/'+name+'.json',JSON.stringify({target:{project,run,head},regressions:2,report}))
  if (TAMPER) appendFileSync(TAMPER,'\n')
  print({head_sha:head,base_sha,regressions:2,report_sha256:report})
}
`

test('verification isolates every child, and completion reuses its evidence without new calls',t=>{
  const {home,accept,refuse,pin,history,proof,proofFor,privateKey,head,base,env}=setup(t)
  rmSync(history)
  rmSync(proof)
  writeFileSync(join(home,'signing.pem'),privateKey.export({format:'pem',type:'pkcs8'}),{mode:0o600})
  writeFileSync(join(home,'stand-in.cjs'),standIn)
  const script=(name,body)=>writeFileSync(join(home,name),'#!/bin/sh\n'+body+'\n',{mode:0o700})
  for (const [name,role] of [['af-desk-tools','tools'],['claude','claude'],['agy','agy']])
    script(name,`exec "${process.execPath}" "${home}/stand-in.cjs" ${role} "$@"`)
  script('git','[ "$1" = fetch ] && exit 0\nexec /usr/bin/git "$@"')
  pin()
  Object.assign(env,{USED:join(home,'used'),AFDESK_ATTACH_PORT:'4327',
    PLAN:JSON.stringify({head_sha:head,base_sha:base,manifest_sha256:'a'.repeat(64),round:1,paths:['source']})})
  const assertRoles=(...expected)=>{
    const used=readFileSync(env.USED,'utf8').trim().split('\n').map(line=>JSON.parse(line))
    rmSync(env.USED)
    assert.deepEqual(used.map(call=>call.role).sort(),expected)
    assert.match(used[0].scoped,/\/af-local-review-/)
    assert.equal(existsSync(used[0].scoped),false)
    for (const {scoped,port} of used) assert.deepEqual([scoped,port],[used[0].scoped,'0'])
  }
  const target=['7','run-1'], complete=['complete','claude',...target]

  env.FAIL='1'
  refuse(/verification_tool_failed/,...target)
  assertRoles('agy','claude','tools','tools')
  refuse(/not_current/,...complete)

  delete env.FAIL
  accept(target)
  assertRoles('tools','tools')
  assert.equal(accept(complete).task,'run-1')
  assert.equal(existsSync(env.USED),false)

  env.TAMPER=join(home,'isolation.mjs')
  refuse(/integrity_mismatch/,...target)
  assert.equal(existsSync(proofFor('run-1')),false)
})
