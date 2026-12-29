import test from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync, spawn, spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { appendFileSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { setTimeout as delay } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import { detach, request, save, seal } from './verify.mjs'

const digest=value=>createHash('sha256').update(value).digest('hex')
const managed={AF_VERIFY_PR:'8',AF_VERIFY_TASK:'other',AF_VERIFY_REQUIRED:'true',AF_DESK_DEV_HOOKS:'1'}

test('every required marker except unset and 0 needs a managed context',()=>{
  for (const args of [['check','7'],['7'],['complete','claude','7','pr-7'],['merge','agy','7','pr-7']]) {
    for (const AF_VERIFY_REQUIRED of ['','1','true','yes','false',' '])
      assert.throws(()=>request(args,{AF_VERIFY_REQUIRED}),/^Error: missing_managed_context$/)
    for (const AF_VERIFY_REQUIRED of [undefined,'0'])
      assert.equal(request(args,{AF_VERIFY_REQUIRED}).number,7)
  }
})

test('children lose Git, managed task, shadow opt-in and CLI session state but keep credentials',()=>{
  const kept={PATH:'/bin',HOME:'/h',GH_TOKEN:'x',CODEX_HOME:'/c',CLAUDE_CONFIG_DIR:'/d',CLAUDE_CODE_OAUTH_TOKEN:'x'}
  const dropped={...managed,AF_QA_SHADOW:'1',GIT_DIR:'/x',GIT_CONFIG_COUNT:'1',CLAUDECODE:'1',CLAUDE_EFFORT:'low',
    CLAUDE_CODE_SESSION_ID:'x',CLAUDE_CODE_MESSAGING_TOKEN:'x',CODEX_THREAD_ID:'x'}
  const env={...kept,...dropped}
  assert.deepEqual(detach(env),{...kept,...dropped})
  assert.deepEqual(env,kept)
})

test('metrics runs only from pinned files and ignores inherited Git and session state',t=>{
  const home=realpathSync(mkdtempSync(join(tmpdir(),'af-integrity-')))
  t.after(()=>rmSync(home,{recursive:true,force:true}))
  const [cwd,other]=['repo','other'].map(name=>join(home,name))
  const env={HOME:home,PATH:home+':/usr/bin:/bin'}
  const git=(...args)=>execFileSync('git',args,{cwd,env,encoding:'utf8'}).trim()
  for (const path of [cwd,other]) {
    mkdirSync(path)
    git('init','-q',path)
  }
  git('remote','add','origin','https://github.com/example/project.git')
  writeFileSync(join(home,'gh'),`#!/bin/sh
env | grep -qE '^(GIT_|AF_VERIFY_|AF_DESK_DEV_HOOKS=|CLAUDECODE=)' && exit 3
case "$1" in repo) printf example/project ;; *) printf '{"default_branch":"main"}' ;; esac
`,{mode:0o700})
  writeFileSync(join(home,'tools'),'#!/bin/sh\nexit 1\n',{mode:0o700})
  const store=join(home,'.local','state','agent-flow','afdesk',digest('fixture'))
  const inherited={...managed,CLAUDECODE:'1',GIT_DIR:join(other,'.git'),GIT_WORK_TREE:other}
  const run=(file,...args)=>spawnSync(process.execPath,[file,...args],{cwd,env:{...env,...inherited},encoding:'utf8'})
  const install=()=>run(fileURLToPath(new URL('verify.mjs',import.meta.url)),'install','fixture',join(home,'tools'))
  const metrics=()=>run(join(store,'verify.mjs'),'metrics')
  const accepts=result=>assert.equal(result.status,0,result.stderr)
  accepts(install())
  const alias=git('config','--local','alias.af-verify')
  accepts(metrics())

  appendFileSync(join(store,'metrics.mjs'),'\nconsole.error("tampered")\n')
  const refuses=()=>{
    const result=metrics()
    assert.deepEqual([result.status,result.stdout,result.stderr],[1,'','integrity_mismatch\n'])
  }
  refuses()
  accepts(install())
  accepts(metrics())

  const pins=join(home,'.agentflow-desk','verified-projects',digest('fixture'),'integrity.json')
  const legacy=JSON.parse(JSON.parse(readFileSync(pins)).payload)
  delete legacy.files['metrics.mjs']
  save(pins,seal(legacy,readFileSync(join(store,'signing.pem'))))
  refuses()
  accepts(install())
  accepts(metrics())
  assert.equal(git('config','--local','alias.af-verify'),alias)
})

const standIn=String.raw`
const {readFileSync,writeFileSync}=require('node:fs')
const {createHash}=require('node:crypto')
const {AFDESK_FACTORY_EVIDENCE_DIR:folder,BASE:base_sha,HEAD:head_sha,FAIL}=process.env
const [role,...args]=process.argv.slice(2)
const print=value=>console.log(JSON.stringify(value))
if (role!=='tools') print({...JSON.parse(args.at(-1).split('\n').find(line=>line.startsWith('{"head_sha"'))),verdict:'approve'})
else if (args.includes('--plan')) print({head_sha,base_sha,manifest_sha256:'a'.repeat(64),round:1,paths:['source']})
else {
  if (args[0]!=='verify-change' || args[1]!=='--round' || !/^[1-9]\d*$/.test(args[2]??'') || args[3]!=='--managed' || args.length!==9) {
    process.stderr.write('verify-change: invalid_arguments\n')
    process.exit(1)
  }
  if (FAIL) process.exit(1)
  const [project,run]=args.slice(5,7)
  const report='d'.repeat(64)
  const name=createHash('sha256').update([project,run,head_sha].join('\0')).digest('hex')
  writeFileSync(folder+'/'+name+'.json',JSON.stringify({target:{project,run,head:head_sha},regressions:2,report}))
  print({head_sha,base_sha,regressions:2,report_sha256:report})
}
`

const names=['qa-scope.mjs','qa-shadow.mjs']

function fixture(t) {
  const home=realpathSync(mkdtempSync(join(tmpdir(),'af-shadow-install-')))
  t.after(()=>rmSync(home,{recursive:true,force:true}))
  const cwd=join(home,'repo')
  mkdirSync(cwd)
  const env={HOME:home,PATH:home+':/usr/bin:/bin',GH_TOKEN:'secret-value'}
  const git=(...args)=>execFileSync('git',args,{cwd,env,encoding:'utf8'}).trim()
  git('init','-q')
  git('remote','add','origin','https://github.com/example/project.git')
  const commit=content=>{
    writeFileSync(join(cwd,'source'),content)
    git('add','source')
    git('-c','user.name=Test','-c','user.email=test@example.invalid','commit','-qm',content)
    return git('rev-parse','HEAD')
  }
  const base=commit('initial'), head=commit('changed')
  const script=(name,body)=>writeFileSync(join(home,name),'#!/bin/sh\n'+body+'\n',{mode:0o700})
  writeFileSync(join(home,'stand-in.cjs'),standIn)
  for (const [name,role] of [['tools','tools'],['claude','claude'],['agy','agy']])
    script(name,'exec "'+process.execPath+'" "'+home+'/stand-in.cjs" '+role+' "$@"')
  const repo={full_name:'example/project'}
  const pull=JSON.stringify({number:7,state:'open',head:{repo,sha:head},base:{repo,ref:'main',sha:base}})
  script('gh',['case "$*" in','"repo view"*) printf example/project ;;',"*/pulls/7) printf '%s' '"+pull+"' ;;",
    "*/branches/main) printf '%s' '"+JSON.stringify({commit:{sha:base}})+"' ;;",'*/statuses/*) exit 0 ;;',
    "*) printf '{\"default_branch\":\"main\"}' ;;",'esac'].join('\n'))
  const store=join(home,'.local','state','agent-flow','afdesk',digest('fixture'))
  const trust=join(home,'.agentflow-desk','verified-projects',digest('fixture'))
  const pins=join(trust,'integrity.json'), folder=join(store,'shadow')
  const run=(file,args,extra={})=>spawnSync(process.execPath,[file,...args],{cwd,env:{...env,...extra},encoding:'utf8'})
  const update=(source=fileURLToPath(new URL('verify.mjs',import.meta.url)))=>run(source,['install','fixture',join(home,'tools')])
  const install=()=>{
    const result=update()
    assert.deepEqual([result.status,result.stderr],[0,''])
  }
  install()
  script('git','[ "$1" = fetch ] && exit 0\nexec /usr/bin/git "$@"')
  const payload=()=>JSON.parse(JSON.parse(readFileSync(pins)).payload)
  const digests=()=>Object.fromEntries(names.map(name=>[name,digest(readFileSync(join(store,name)))]))
  const verify=extra=>run(join(store,'verify.mjs'),['7'],{BASE:base,HEAD:head,AF_QA_SHADOW:'1',...extra})
  const line=result=>result.stderr.split('\n').filter(text=>text.startsWith('Shadow QA'))
  const stub=body=>{
    writeFileSync(join(store,'qa-shadow.mjs'),body)
    save(pins,seal({...payload(),shadow:digests()},readFileSync(join(store,'signing.pem'))))
  }
  const ready={number:7,head,round:1,regressions:2,ready:true}
  return {home,env,cwd,base,head,store,trust,pins,folder,git,run,update,install,payload,digests,verify,line,stub,script,ready}
}

test('shadow QA starts only for AF_QA_SHADOW=1 and leaves every required step unchanged',t=>{
  const {home,store,trust,folder,run,verify,line,stub,script,ready}=fixture(t)
  const ran=join(home,'shadow-ran'), calls=join(home,'calls'), history=join(store,'pr-7.json')
  stub('import {writeFileSync} from "node:fs"\nwriteFileSync('+JSON.stringify(ran)+',"")\nconsole.log("{}")')
  appendFileSync(join(home,'stand-in.cjs'),'\nrequire("node:fs").appendFileSync('+JSON.stringify(calls)
    +',[role,args.length,"AF_QA_SHADOW" in process.env].join(" ")+"\\n")\n')
  copyFileSync(join(home,'gh'),join(home,'gh-answers'))
  script('gh','printf "%s\\n" "gh $* ${AF_QA_SHADOW-unset}" >> "'+calls+'"\nexec "'+home+'/gh-answers" "$@"')
  const resetHistory=()=>{
    for (const path of [history,join(trust,'checkpoints','pr-7.json'),join(store,'floors','pr-7.json')])
      rmSync(path,{force:true})
  }
  const observe=extra=>{
    for (const path of [ran,calls,folder]) rmSync(path,{recursive:true,force:true})
    resetHistory()
    const result=verify(extra)
    const {rounds}=JSON.parse(JSON.parse(readFileSync(history)).payload.replace(/"session":"[0-9a-f-]{36}"/g,'"session":"new"'))
    return {shadow:[existsSync(ran),existsSync(folder),line(result)],required:{status:result.status,stdout:result.stdout,
      stderr:result.stderr.split('\n').filter(text=>!text.startsWith('Shadow QA')).sort(),calls:readFileSync(calls,'utf8').split('\n').sort(),
      rounds:rounds.map(({started,finished,receipts,reviewers,...rest})=>({
        ...rest,
        reviewers:reviewers.map(({attempts,...rv})=>({
          ...rv,
          attempts:attempts.map(({started:aStart,finished:aEnd,...a})=>a)
        })),
        runs:Object.keys(receipts??{})
      }))}}
  }
  const shown=[true,true,['Shadow QA, not a required check: {}']]
  const enabled=observe(), failed=observe({FAIL:'1'})
  assert.deepEqual([enabled.shadow,failed.shadow],[shown,shown])
  assert.deepEqual([enabled.required.status,JSON.parse(enabled.required.stdout)],[0,ready])
  assert.deepEqual([failed.required.status,failed.required.stdout],[1,''])
  for (const role of ['claude ','agy ','tools ','gh ']) assert.ok(enabled.required.calls.some(text=>text.startsWith(role)),role)
  assert.ok(enabled.required.calls.filter(Boolean).every(text=>/ (false|unset)$/.test(text)))
  for (const AF_QA_SHADOW of [undefined,'','0','2','01','true','yes','on',' 1','1 '])
    assert.deepEqual(observe({AF_QA_SHADOW}),{shadow:[false,false,[]],required:enabled.required},'AF_QA_SHADOW='+AF_QA_SHADOW)
  assert.deepEqual(observe({AF_QA_SHADOW:undefined,FAIL:'1'}),{shadow:[false,false,[]],required:failed.required})

  assert.equal(verify({AF_QA_SHADOW:undefined}).status,0)
  const checked=run(join(store,'verify.mjs'),['check','7'],{AF_QA_SHADOW:'1'})
  assert.deepEqual([checked.status,JSON.parse(checked.stdout).ready,line(checked),existsSync(ran)],[0,true,[],false],checked.stderr)

  writeFileSync(join(store,'qa-shadow.mjs'),'changed')
  assert.deepEqual(observe({AF_QA_SHADOW:undefined}),{shadow:[false,false,[]],required:enabled.required})
  assert.deepEqual(observe(),{shadow:[false,false,['Shadow QA unavailable: shadow_integrity_mismatch']],required:enabled.required})
})

test('installed shadow QA runs only from signed files and never decides a required check',t=>{
  const {home,base,head,store,trust,pins,folder,run,install,payload,digests,verify,line,stub,ready}=fixture(t)
  assert.deepEqual(payload().shadow,digests())

  const prefix='Shadow QA, not a required check: '
  const failed=verify({FAIL:'1'})
  assert.deepEqual([failed.status,failed.stdout,line(failed).length],[1,'',1])
  assert.match(failed.stderr,/verification_tool_failed\n$/)
  const check=()=>run(join(store,'verify.mjs'),['check','7'])
  assert.match(check().stderr,/^not_current\n$/)

  const passed=verify()
  assert.equal(passed.status,0,passed.stderr)
  assert.deepEqual(JSON.parse(passed.stdout),ready)
  const shown=JSON.parse(line(passed)[0].slice(prefix.length))
  const raw=readFileSync(shown.evidence.path,'utf8'), record=JSON.parse(raw)
  assert.equal(digest(raw),shown.evidence.sha256)
  assert.deepEqual([shown.mode,shown.authoritative,record.base,record.head,record.policy],['shadow',false,base,head,digests()])
  assert.deepEqual(record.plan,{pr:7,round:1,manifest_sha256:'a'.repeat(64),reviewable:1})
  assert.deepEqual([record.timing.wait_ms,record.timing.run_ms.review],[null,null])
  assert.equal(Number.isInteger(record.timing.run_ms.regression),true)
  assert.equal(readFileSync(join(store,'pr-7.json'),'utf8').includes('shadow'),false)
  const replayed=run(join(store,'qa-shadow.mjs'),['replay',shown.evidence.path])
  assert.deepEqual([replayed.status,JSON.parse(replayed.stdout).same],[0,true],replayed.stderr)

  const proof=join(trust,digest(['fixture','pr-7',head].join('\0'))+'.json')
  copyFileSync(shown.evidence.path,proof)
  const forged=check()
  assert.deepEqual([forged.status,forged.stdout],[1,''])
  const kept=readdirSync(folder)
  const ran=join(home,'shadow-ran')
  for (const name of names) {
    appendFileSync(join(store,name),'\n(await import("node:fs")).writeFileSync('+JSON.stringify(ran)+',"")\n')
    const result=verify()
    assert.deepEqual([result.status,JSON.parse(result.stdout)],[0,ready],result.stderr)
    assert.deepEqual(line(result),['Shadow QA unavailable: shadow_integrity_mismatch'])
    install()
  }
  assert.deepEqual([existsSync(ran),readdirSync(folder)],[false,kept])

  const sign=value=>save(pins,seal(value,readFileSync(join(store,'signing.pem'))))
  const {shadow,...legacy}=payload()
  assert.deepEqual(shadow,digests())
  sign(legacy)
  assert.deepEqual(line(verify()),['Shadow QA unavailable: shadow_integrity_mismatch'])
  stub('import {getHeapStatistics} from "node:v8"\nconsole.log(JSON.stringify({ready:true,pid:process.pid,parent:process.ppid,'
    +'env:Object.keys(process.env),heap:getHeapStatistics().heap_size_limit}))')
  const claimed=verify({FAIL:'1'})
  assert.deepEqual([claimed.status,claimed.stdout],[1,''])
  const printed=JSON.parse(line(claimed)[0].slice(prefix.length))
  assert.equal(printed.parent,claimed.pid)
  assert.deepEqual([printed.ready,printed.env.includes('HOME'),printed.env.includes('GH_TOKEN'),printed.heap<512*1024*1024],[true,true,false,true])
  assert.match(check().stderr,/^not_current\n$/)
  for (const [body,reason] of [['throw new Error("broken module")'],['console.error("bad_target");process.exit(1)','bad_target'],['console.log("{]}")'],
    ['process.kill(process.pid,"SIGKILL")','shadow_worker_stopped'],['','invalid_shadow_summary'],
    ['console.log(JSON.stringify({a:"x".repeat(20000)}))','invalid_shadow_summary']]) {
    stub(body)
    const broken=verify()
    assert.deepEqual([broken.status,JSON.parse(broken.stdout),line(broken)],
      [0,ready,['Shadow QA unavailable: '+(reason ?? 'shadow_qa_failed')]],broken.stderr)
  }
})

test('shadow output limits count received and printed UTF-8 bytes',t=>{
  const {verify,line,stub,ready}=fixture(t)
  const limit=16*1024, prefix='Shadow QA, not a required check: '
  const printed=value=>'process.stdout.write(JSON.stringify('+value+')+"\\n")'
  const observe=body=>{
    stub(body)
    const result=verify()
    assert.deepEqual([result.status,JSON.parse(result.stdout)],[0,ready],result.stderr)
    return line(result)
  }
  const full='가'.repeat((limit-10)/3)+'x'
  assert.equal(Buffer.byteLength(JSON.stringify({a:full})+'\n'),limit)
  for (const a of [full,'🙂한é'.repeat(1500)])
    assert.deepEqual(observe(printed(JSON.stringify({a}))),[prefix+JSON.stringify({a})])
  const split=JSON.stringify({a:'한🙂'})
  assert.deepEqual(observe('const bytes=Buffer.from('+JSON.stringify(split+'\n')+')\nfor (const byte of bytes) {\n'
    +'process.stdout.write(Buffer.from([byte]))\nawait new Promise(done=>setTimeout(done,5))\n}'),[prefix+split])
  assert.deepEqual(observe('process.stderr.write("가".repeat(20000))\n'+printed('{a:1}')),[prefix+'{"a":1}'])

  const refused=[
    [printed(JSON.stringify({a:full+'x'})),'invalid_shadow_summary'],
    [printed('{a:"한".repeat(6000)}'),'invalid_shadow_summary'],
    [printed('{a:"🙂".repeat(5000)}'),'invalid_shadow_summary'],
    ['console.log(\'{"a":[\'+Array(2000).fill("1e20").join()+"]}")','invalid_shadow_summary'],
    ['process.stdout.write(Buffer.concat([Buffer.from(\'{"a":"\'),Buffer.alloc(9,255),Buffer.from(\'"}\\n\')]))','invalid_shadow_summary'],
    ['process.stderr.write("a".repeat(20000)+"\\n");process.exitCode=1','shadow_qa_failed'],
    ['process.stderr.write("한".repeat(6000)+"\\nbad_target\\n");process.exitCode=1','shadow_qa_failed'],
    ['process.stderr.write("bad_target\\n");process.exitCode=1','bad_target']
  ]
  assert.deepEqual(refused.map(([body])=>observe(body).map(text=>text.slice(0,80))),
    refused.map(([,reason])=>['Shadow QA unavailable: '+reason]))
})

test('a stalled shadow worker is stopped with its children after the required result is settled',async t=>{
  const {home,env,cwd,base,head,store,stub,line,ready}=fixture(t)
  const marker=join(home,'stalled')
  stub('import {execFileSync} from "node:child_process"\nexecFileSync("/bin/sh",["-c","echo $PPID $$ > "+'
    +JSON.stringify(marker+'.draft')+'+" && mv "+'+JSON.stringify(marker+'.draft '+marker)+'+" && exec sleep 60"])')
  for (const [signal,reason] of [[null,'shadow_timeout'],['SIGINT','shadow_interrupted']]) {
    const child=spawn(process.execPath,[join(store,'verify.mjs'),'7'],{cwd,env:{...env,BASE:base,HEAD:head,AF_QA_SHADOW:'1'}})
    const result={stdout:'',stderr:''}
    for (const name of ['stdout','stderr']) child[name].on('data',data=>{ result[name]+=data })
    const closed=new Promise(done=>child.on('close',(...status)=>done(status)))
    for (let i=0; !existsSync(marker); i++) {
      assert.ok(i<1000 && child.exitCode===null,result.stderr)
      await delay(20)
    }
    const started=performance.now()
    const pids=readFileSync(marker,'utf8').trim().split(' ').map(Number)
    rmSync(marker)
    assert.deepEqual(readdirSync(store).filter(name=>name.endsWith('.lock')),[])
    if (signal) child.kill(signal)
    assert.deepEqual(await closed,[0,null],result.stderr)
    assert.equal(performance.now()-started<(signal ? 3000 : 12000),true)
    assert.deepEqual([JSON.parse(result.stdout),line(result)],[ready,['Shadow QA unavailable: '+reason]])
    const alive=()=>pids.filter(pid=>{ try { return process.kill(pid,0) } catch { return false } })
    for (let i=0; i<100 && alive().length; i++) await delay(20)
    assert.deepEqual([pids.length,alive()],[2,[]])
  }
})

test('an update missing shadow files installs the rest, and a failed update keeps the previous install',t=>{
  const {home,store,trust,pins,git,update,install,payload,digests,verify,line,script,ready}=fixture(t)
  const source=join(home,'source'), entry=join(source,'verify.mjs')
  mkdirSync(source)
  for (const name of [...names,'verify.mjs','isolation.mjs','metrics.mjs'])
    copyFileSync(fileURLToPath(new URL(name,import.meta.url)),join(source,name))
  appendFileSync(entry,'\n')
  const files=()=>Object.fromEntries([store,trust,dirname(trust)].flatMap(path=>readdirSync(path,{withFileTypes:true})
    .filter(item=>item.isFile() || path!==store).map(({name})=>[join(path,name),path===dirname(trust) || digest(readFileSync(join(path,name)))])))
  const usable=shadow=>{
    const result=verify()
    assert.deepEqual([result.status,result.stdout && JSON.parse(result.stdout),line(result).length],[0,ready,1],result.stderr)
    assert.equal(line(result)[0]==='Shadow QA unavailable: shadow_integrity_mismatch',!shadow)
  }
  const alias=git('config','--local','alias.af-verify'), before=files()
  const unchanged=reason=>{
    const result=update(entry)
    assert.deepEqual([result.status,result.stdout],[1,''])
    assert.match(result.stderr,reason)
    assert.deepEqual([files(),git('config','--local','alias.af-verify')],[before,alias])
    assert.deepEqual(readdirSync(store).filter(name=>name.startsWith('install-')),[])
  }
  const isolation=readFileSync(join(source,'isolation.mjs'))
  rmSync(join(source,'isolation.mjs'))
  unchanged(/^local_verification_failed\n$/)
  writeFileSync(join(source,'isolation.mjs'),isolation)
  script('git','case "$*" in "config --local alias.af-verify "*) exit 1 ;; esac\nexec /usr/bin/git "$@"')
  unchanged(/^local_verification_failed\n$/)
  script('git','[ "$1" = fetch ] && exit 0\nexec /usr/bin/git "$@"')
  usable(true)

  const notice='Shadow QA not installed. Required checks are unaffected.\n'
  for (const name of names) {
    rmSync(join(source,name))
    const result=update(entry)
    assert.deepEqual([result.status,result.stderr],[0,notice])
    assert.deepEqual([payload().shadow,payload().files['verify.mjs']],[{},digest(readFileSync(entry))])
    usable(false)
    copyFileSync(fileURLToPath(new URL(name,import.meta.url)),join(source,name))
  }
  for (const name of names) appendFileSync(join(source,name),'\n')
  for (const [name,other] of [names,names.toReversed()]) for (const prior of [true,false]) {
    install()
    rmSync(join(store,name))
    mkdirSync(join(store,name))
    if (!prior) rmSync(join(store,other))
    const kept=prior && readFileSync(join(store,other),'utf8')
    for (let attempt=0; attempt<2; attempt++) {
      const result=update(entry)
      assert.deepEqual([result.status,result.stderr],[0,notice])
      assert.deepEqual([payload().shadow,existsSync(join(store,other)) && readFileSync(join(store,other),'utf8')],[{},kept],name)
      assert.equal(payload().files['verify.mjs'],digest(readFileSync(join(store,'verify.mjs'))))
    }
    usable(false)
    rmSync(join(store,name),{recursive:true})
  }
  install()
  assert.deepEqual(payload().shadow,digests())
  usable(true)
})

test('plain documents and copy are recorded in-process while code and policy changes use the bounded worker',t=>{
  const {home,cwd,store,trust,run,verify,line,stub,script,git}=fixture(t)
  const prefix='Shadow QA, not a required check: '
  const shown=result=>JSON.parse(line(result)[0].slice(prefix.length))
  const clearPr=()=>{
    for (const path of [join(store,'pr-7.json'),join(trust,'checkpoints','pr-7.json'),join(store,'floors','pr-7.json')])
      rmSync(path,{force:true})
  }
  const pr=(file,before,after)=>{
    const save=content=>{
      mkdirSync(dirname(join(cwd,file)),{recursive:true})
      writeFileSync(join(cwd,file),content)
      git('add','-A')
      git('-c','user.name=Test','-c','user.email=test@example.invalid','commit','-qm','edit')
      return git('rev-parse','HEAD')
    }
    const base=save(before), head=save(after)
    const repo={full_name:'example/project'}
    const pull=JSON.stringify({number:7,state:'open',head:{repo,sha:head},base:{repo,ref:'main',sha:base}})
    script('gh',['case "$*" in','"repo view"*) printf example/project ;;',"*/pulls/7) printf '%s' '"+pull+"' ;;",
      "*/branches/main) printf '%s' '"+JSON.stringify({commit:{sha:base}})+"' ;;",'*/statuses/*) exit 0 ;;',
      "*) printf '{\"default_branch\":\"main\"}' ;;",'esac'].join('\n'))
    writeFileSync(join(home,'stand-in.cjs'),standIn.replace("paths:['source']",'paths:['+JSON.stringify(file)+']'))
    clearPr()
    return {BASE:base,HEAD:head}
  }
  for (const [file,before,after,extra] of [['README.md','a\n','b\n',[]],['app/apps/web/src/index.css','.a {}\n','.b {}\n',['focused']]]) {
    const range=pr(file,before,after)
    const result=verify(range)
    assert.equal(result.status,0,result.stderr)
    const summary=shown(result)
    assert.deepEqual([summary.mode,summary.authoritative,summary.extra,summary.blocked],['shadow',false,extra,false],file)
    const replayed=run(join(store,'qa-shadow.mjs'),['replay',summary.evidence.path])
    assert.deepEqual([replayed.status,JSON.parse(replayed.stdout).same],[0,true],replayed.stderr)
    clearPr()
    assert.deepEqual(line(verify({...range,AF_QA_SHADOW:'0'})),[],file)
  }
  const worker='\nif (process.argv[2]==="record") console.log(JSON.stringify({worker:true,parent:process.ppid}))'
  const doc=pr('docs/guide.md','a\n','b\n')
  stub('export function recordFast(){ return {pid:process.pid} }'+worker)
  const inside=verify(doc)
  assert.equal(shown(inside).pid,inside.pid)
  stub('export function recordFast(){ return null }'+worker)
  clearPr()
  const declined=verify(doc)
  assert.deepEqual(shown(declined),{worker:true,parent:declined.pid})
  for (const [file,before,after] of [['AGENTS.md','a\n','b\n'],['app/apps/web/src/components/a.tsx','a\n','b\n']]) {
    const range=pr(file,before,after)
    stub('export function recordFast(){ return {pid:process.pid} }'+worker)
    const result=verify(range)
    assert.deepEqual(shown(result),{worker:true,parent:result.pid},file)
  }
})

function runReceipts(t) {
  const {home,store,trust,base,head,run}=fixture(t)
  const history=join(store,'pr-7.json')
  const calls=join(home,'calls')
  appendFileSync(join(home,'stand-in.cjs'),'\nrequire("node:fs").appendFileSync('+JSON.stringify(calls)
    +',(role==="tools"?args.includes("--plan")?"plan":args[6]:role)+"\\n")\n')
  const exec=(args,extra={})=>run(join(store,'verify.mjs'),args,{BASE:base,HEAD:head,...extra})
  const proof=task=>join(trust,digest(['fixture',task,head].join('\0'))+'.json')
  const verify=task=>{
    const result=exec(['7',task])
    assert.equal(result.status,0,result.stderr)
  }
  const check=(task,expected)=>{
    const result=exec(['complete','codex','7',task])
    if (expected) {
      assert.equal(result.status,1,result.stdout)
      assert.equal(result.stderr,expected+'\n')
    } else {
      assert.equal(result.status,0,result.stderr)
      const bound=JSON.parse(result.stdout)
      assert.deepEqual([bound.task,bound.head,bound.regressions],[task,head,2])
    }
  }
  const record=()=>JSON.parse(JSON.parse(readFileSync(history)).payload)
  const sign=value=>seal(value,readFileSync(join(store,'signing.pem')))
  const checkpoint=join(trust,'checkpoints','pr-7.json')
  const floor=join(store,'floors','pr-7.json')
  const resignV2=value=>{
    const next={...value,revision:value.revision+1}
    const envelope=sign(next)
    const historySha=digest(JSON.stringify(envelope))
    save(history,envelope)
    save(checkpoint,sign({schema:'af-local-review-checkpoint/1',project:'fixture',repo:'example/project',branch:'main',number:7,revision:next.revision,history_sha256:historySha}))
    save(floor,sign({schema:'af-local-review-floor/1',number:7,revision:next.revision,history_sha256:historySha}))
  }
  return {exec,verify,check,proof,record,sign,resignV2,history,checkpoint,floor,calls,home,base,head,trust}
}

test('one approved change retains separate signed results for every verified run',t=>{
  const {verify,check,proof,record,calls}=runReceipts(t)
  const tasks=['a','b','__proto__']
  const original=[]
  for (const task of tasks) {
    verify(task)
    original.push(readFileSync(proof(task)))
    for (const [i,file] of original.entries()) {
      check(tasks[i])
      assert.deepEqual(readFileSync(proof(tasks[i])),file)
    }
  }
  assert.deepEqual(readFileSync(calls,'utf8').trim().split('\n').sort(),['claude','agy','plan','plan','plan',...tasks].sort())
  assert.equal(record().rounds.length,1)
  copyFileSync(proof('a'),proof('b'))
  check('b','not_current')
  rmSync(proof('a'))
  check('a','not_current')
  check('__proto__')
})

test('preflight failures keep the previous signed results until the status is pending',t=>{
  const {exec,verify,check,proof,history,home}=runReceipts(t)
  verify('a')
  const before=[history,proof('a')].map(file=>readFileSync(file))
  const gh=join(home,'gh')
  const script=readFileSync(gh,'utf8')
  for (const pattern of ['*/branches/main','*/statuses/*']) {
    writeFileSync(gh,script.replace('case "$*" in','case "$*" in\n'+pattern+') exit 1 ;;'))
    const result=exec(['7','a'])
    writeFileSync(gh,script)
    assert.equal(result.status,1)
    assert.deepEqual([history,proof('a')].map(file=>readFileSync(file)),before)
    check('a')
  }
})

test('a failed regression blocks earlier results and a later pass does not revive them',t=>{
  const {exec,verify,check,proof}=runReceipts(t)
  verify('a')
  verify('b')
  const old=readFileSync(proof('b'))
  assert.equal(exec(['7','b'],{FAIL:'1'}).status,1)
  check('a','not_current')
  writeFileSync(proof('b'),old)
  check('b','not_current')
  verify('c')
  check('a','not_current')
  check('b','not_current')
  check('c')
})

test('a signed single-run history survives a new run but cannot override a reissue',t=>{
  const {verify,check,proof,record,sign,history,checkpoint,floor,base,head}=runReceipts(t)
  verify('legacy')
  const v2=record()
  const v2Round=v2.rounds[0]
  const payload=JSON.parse(JSON.parse(readFileSync(proof('legacy'))).payload)
  const legacy=sign({...payload,issued:payload.issued-10})
  save(proof('legacy'),legacy)
  const legacyApprovals=v2Round.reviewers.map((rv,i)=>{
    const a=rv.attempts.at(-1)
    return {reviewer:{provider:rv.provider,model:rv.model,session:a.session},raw_sha256:a.raw_sha256,findings:a.findings}
  })
  const legacyHistory={number:7,attempts:[{round:1,head,mergeBase:base,paths:v2Round.paths,manifest:v2Round.manifest,
    started:v2Round.started,outcome:'passed',reviewed:true,approvals:legacyApprovals,receiptDigest:digest(legacy.payload)}]}
  rmSync(checkpoint,{force:true})
  rmSync(floor,{force:true})
  save(history,sign(legacyHistory))
  check('legacy')
  verify('later')
  check('legacy')
  verify('legacy')
  check('later')
  check('legacy')
  save(proof('legacy'),legacy)
  check('legacy','not_current')
  check('later')
})

test('signed receipt indexes reject revoked, replaced and untrusted entries',t=>{
  const {verify,check,proof,record,sign,resignV2,history,checkpoint,floor}=runReceipts(t)
  verify('a')
  verify('b')
  const pristine=readFileSync(history)
  const pristineCp=readFileSync(checkpoint)
  const pristineFl=readFileSync(floor)
  const prior=record()
  const last=prior.rounds[0]
  delete last.receipts[digest('a')]
  resignV2(prior)
  check('a','not_current')
  check('b')
  last.receiptBase='a'.repeat(40)
  resignV2(prior)
  check('b','not_current')
  const tampered=JSON.parse(pristine)
  save(history,{...tampered,payload:tampered.payload+' '})
  check('b','invalid_history_signature')
  writeFileSync(history,pristine)
  writeFileSync(checkpoint,pristineCp)
  writeFileSync(floor,pristineFl)
  const envelope=JSON.parse(readFileSync(proof('b')))
  save(proof('b'),{...envelope,payload:envelope.payload+' '})
  check('b','invalid_signature')
  save(proof('b'),sign({...JSON.parse(envelope.payload),issued:Math.floor(Date.now()/1000)-60}))
  check('b','not_current')
  check('a')
})

test('a mismatched regression result is never signed or published',t=>{
  const {exec,verify,check,proof,home}=runReceipts(t)
  verify('a')
  writeFileSync(join(home,'stand-in.cjs'),standIn.replace('project,run,head:head_sha','project,run:"other",head:head_sha'))
  const result=exec(['7','b'])
  assert.equal(result.status,1)
  assert.match(result.stderr,/wrong_execution/)
  assert.equal(existsSync(proof('b')),false)
  check('a','not_current')
})
