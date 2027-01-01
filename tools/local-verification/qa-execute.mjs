import { execFile, execFileSync } from 'node:child_process'
import { createHash, randomUUID } from 'node:crypto'
import { copyFileSync, cpSync, existsSync, symlinkSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { promisify } from 'node:util'
import { createPureMemo, runQa } from './qa-run.mjs'
import { catalogFiles, fixtureList, gitChanges, needsList, planQa } from './qa-scope.mjs'
import { buildRecord, existingChecks } from './qa-shadow.mjs'
import { conflictProbes, designCatalogProbes, designProbes, pmComposerProbes } from './qa-web-probes.mjs'

const here = realpathSync(fileURLToPath(import.meta.url))
const digest = value => createHash('sha256').update(value).digest('hex')
const check = (ok, message) => { if (!ok) throw new Error(message) }
const commit = /^[0-9a-f]{40}$/
const taskId = /^[A-Za-z0-9_.:][A-Za-z0-9_.:-]{0,199}$/
const flags = ['--base','--head','--evidence','--provider','--task']
const optionalFlags = ['--concurrency','--screens']
const every = ['focused','pair','property','mutation','model']
const classBDisabled = () => process.env.AFDESK_B_OFF === '1' || process.env.AF_B_OFF === '1'
const executor = path => /^tools\/(?:local-verification|skill-eval-loop)\//.test(path) || path==='skills/skills.lock.json'
const elapsed = started => Math.round(performance.now()-started)

function runProcess(bin, args, {cwd,env,signal,timeout=10000,maxBuffer=8*1024*1024,input}={}) {
  return new Promise((resolve,reject) => {
    const child = execFile(bin,args,{cwd,env,signal,timeout,maxBuffer,encoding:'utf8'},(error,stdout,stderr) => {
      if (error && (typeof error.code!=='number' || error.signal)) return reject(error)
      resolve({status:error ? error.code : 0,stdout,stderr})
    })
    if (child.stdin) {
      child.stdin.on('error',() => {})
      if (input!==undefined) child.stdin.end(input)
      else child.stdin.end()
    }
  })
}

const git = (cwd, ...args) => execFileSync('git',['--no-replace-objects','--no-optional-locks',...args],{cwd,encoding:'utf8',
  timeout:90000,maxBuffer:8*1024*1024,stdio:['ignore','pipe','pipe'],
  env:{...Object.fromEntries(Object.entries(process.env).filter(([key]) => !key.startsWith('GIT_'))),
    GIT_CONFIG_GLOBAL:'/dev/null',GIT_CONFIG_NOSYSTEM:'1',GIT_NO_LAZY_FETCH:'1',LC_ALL:'C'}})

const scopeFile = 'tools/local-verification/qa-scope.mjs'
const scopeTest = 'tools/local-verification/qa-scope.test.mjs'
const change = (path, extra={}) => ({path,status:'M',oldMode:'100644',newMode:'100644',...extra})
const samples = {
  doc:change('docs/guide.md'),copy:change('app/apps/web/src/index.css'),guard:change('app/tests/sample.json'),
  policy:change('AGENTS.md'),link:change('docs/link.md',{oldMode:'120000',newMode:'120000'})
}
const kinds = Object.keys(samples)
const sequences = depth => depth===0 ? [[]] : sequences(depth-1).flatMap(head => [head,...(head.length===depth-1 ? kinds.map(kind => [...head,kind]) : [])])
const changesOf = names => names.map(name => samples[name])
let loads = 0
const load = file => import(`${pathToFileURL(file).href}?load=${++loads}`)

function selectionFailures({planQa:plan}) {
  const checks = {hold:0,union:0,order:0,kept:0}, failures = []
  const expect = (rule, kind, ok) => { checks[rule]++; if (!ok) failures.push({rule,kind}) }
  for (const names of sequences(3).filter(names => names.length)) {
    const changes = changesOf(names), result = plan({changes}), alone = changes.map(item => plan({changes:[item]}).extra)
    expect('hold','unblocked',result.blocked===names.includes('link'))
    expect('union','lost_check',JSON.stringify(result.extra)===JSON.stringify(every.filter(id => alone.some(extra => extra.includes(id)))))
    expect('order','order_dependent',JSON.stringify(plan({changes:[...changes].reverse()}))===JSON.stringify(result))
    const kept = plan({changes,required:['lint','pair']})
    expect('kept','required_dropped',JSON.stringify(kept.required)==='["lint","pair"]' && !kept.extra.includes('pair'))
  }
  return {checks,failures}
}

function exploreSelection({planQa:plan}, {cumulative}) {
  const checks = {hold:0,retained:0,recovery:0}, failures = [], all = sequences(3)
  const planned = names => plan({changes:changesOf(cumulative ? names : names.slice(-1))})
  for (const names of all.filter(names => names.length)) {
    const result = planned(names)
    const expect = (rule, kind, ok) => { checks[rule]++; if (!ok) failures.push({rule,kind,trace:names}) }
    if (names.includes('link')) {
      expect('hold','hold_forgotten',result.blocked)
      const repaired = names.filter(name => name!=='link')
      if (repaired.length) expect('recovery','hold_stuck',!planned(repaired).blocked)
    }
    if (names.length>1) expect('retained','check_forgotten',planned(names.slice(0,-1)).extra.every(id => result.extra.includes(id)))
  }
  return {states:all.length,bounds:{depth:3,kinds:kinds.length},complete:true,checks,failures}
}

function runTests(root, scratch, files, signal) {
  return new Promise((resolve, reject) => {
    const env = {PATH:process.env.PATH,HOME:scratch,TMPDIR:scratch,LC_ALL:'C'}
    execFile(process.execPath,['--test','--test-reporter=tap',...files],{cwd:root,env,signal,encoding:'utf8',maxBuffer:32*1024*1024},(error, stdout) => {
      if (error && typeof error.code!=='number') return reject(new Error('tests_interrupted'))
      const count = Object.fromEntries([...stdout.matchAll(/^# (tests|pass|fail|cancelled|skipped|todo) (\d+)$/gm)].map(([,name,value]) => [name,Number(value)]))
      const {tests,pass,fail,cancelled,skipped,todo} = count
      if (!(tests>0) || tests!==pass+fail || cancelled!==0 || skipped!==0 || todo!==0 || Boolean(error)!==(fail>0))
        return reject(new Error('tests_not_fully_executed'))
      resolve({checks:{tests},failures:fail ? [{rule:'tests',kind:'test_failed'}] : []})
    })
  })
}

const hook = 'tools/dev-stop-hook.sh'
const smoke = 'tools/test-dev-stop-hook-smoke.sh'
const completion = 'tools/local-verification/complete.sh'
const adapterTest = 'tools/local-verification/complete.test.mjs'
const sidebar = 'app/apps/web/src/components/shell/sidebar/project-group.tsx'
const sidebarTest = 'app/apps/web/test/sidebar-project-group-layout.test.tsx'
const executionTest = 'tools/local-verification/qa-execute.test.mjs'
const webProbesFile = 'tools/local-verification/qa-web-probes.mjs'
const commandFiles = ['tools/local-verification/qa-execute.mjs',executionTest,'tools/local-verification/qa-run.md',webProbesFile]
const designInputs = [
  ...catalogFiles,
  'docs/design/nara/README.md',
  'docs/design/nara/REQUESTS.md',
  'docs/qa/desk-feature-map.md',
  'design/tokens/colors.json',
  'design/tokens/shared-parts.json',
  'app/apps/web/src/styles/generated-tokens.css',
  'app/apps/web/src/styles/generated-spacing.css'
]
const designFiles = [
  'docs/design/nara/gallery/phone-shell.js',
  'docs/design/nara/system/tokens/color.css',
  'docs/design/nara/system/tokens/type.css',
  'docs/design/nara/system/tokens/radius.css',
  'docs/design/nara/system/tokens/size.css',
  'docs/design/nara/system/tokens/motion.css',
  'docs/design/nara/system/tokens/shadow.css',
  'docs/design/nara/system/icons.js',
  'docs/design/nara/system/bots.js',
  'docs/design/nara/system/brand.js',
  'docs/design/nara/composer.css',
  'docs/design/nara/check.mjs',
  'docs/design/nara/components.html',
  'docs/design/nara/ui.css',
  'docs/design/nara/common-parts.css',
  'docs/design/nara/common-parts.js',
  'docs/design/nara/icons.js',
  'docs/design/nara/data.js',
  'docs/design/nara/parts.js',
  'docs/design/nara/examples.js',
  'docs/design/nara/states.js',
  'docs/design/nara/kit.js',
  'docs/design/nara/live.js',
  'docs/design/nara/mirror.js',
  'docs/design/nara/activity.js',
  'docs/design/nara/host.js',
  'docs/design/nara/secret.js',
  'docs/design/nara/ux.js',
  'docs/design/nara/question.js',
  'docs/design/nara/screens.js',
  'docs/design/nara/screens-2.js',
  'docs/design/nara/screens-3.js',
  'docs/design/nara/screens-4.js',
  'docs/design/nara/rotate.js',
  'docs/design/nara/account-name.js',
  'docs/design/nara/remote-login.js',
  'docs/design/nara/model.js',
  'docs/design/nara/usage.js',
  'docs/design/nara/situations.js',
  'docs/design/nara/scenarios.js',
  'docs/design/nara/phone-lock.js',
  'docs/design/nara/app.js'
]
const pmComposerReviewTests = [
  'app/apps/web/test/home-project-request.test.tsx',
  'app/apps/web/test/role-chat.test.tsx',
  'app/apps/web/e2e/home-c20-pm-request.spec.ts'
]
const pmComposerFiles = [
  'app/apps/web/src/components/composer/composer-box.tsx',
  'app/apps/web/src/components/composer/composer-frame.tsx',
  'app/apps/web/src/components/composer/composer.tsx',
  'app/apps/web/src/components/orchestration/home-project-request-controller.ts',
  'app/apps/web/src/components/orchestration/role-chat.tsx',
  'app/apps/web/src/components/ui/home-project-request-card.tsx',
  'app/apps/web/src/routes/pm-start.css',
  'app/apps/web/src/styles/voice-composer.css',
  ...pmComposerReviewTests
]
const conflictReviewTests = [
  'app/apps/web/test/new-session-conflict.test.tsx'
]
const conflictFiles = [
  'app/apps/web/src/components/project/conflict-card.tsx',
  'app/apps/web/src/lib/new-session.ts',
  ...conflictReviewTests
]

const managedFiles = ['managed-task','managed-qa','managed-run'].flatMap(name =>
  ['.mjs','.test.mjs'].map(suffix => 'tools/local-verification/'+name+suffix))

function completionProbes({root,scratch,scratchFor,memo}) {
  const source = join(root,hook)
  const sourceDigest = digest(readFileSync(source))
  const focusedScratch = scratchFor ? scratchFor('stop-focused') : scratch
  const pairScratch = scratchFor ? scratchFor('stop-pair') : scratch
  const propertyScratch = scratchFor ? scratchFor('stop-property') : scratch
  const mutationScratch = scratchFor ? scratchFor('stop-mutation') : scratch
  const modelScratch = scratchFor ? scratchFor('stop-model') : scratch
  const envFor = folder => ({PATH:process.env.PATH,HOME:folder,TMPDIR:folder,LC_ALL:'C'})
  const stop = async (path,required,repeat=false,session='qa-probe',probeScratch=pairScratch,signal=undefined) => {
    const {status,stdout,stderr} = await runProcess('/bin/sh',[path,'claude'],{cwd:root,
      env:{...envFor(probeScratch),AF_VERIFY_REQUIRED:required},
      input:JSON.stringify({session_id:session,stop_hook_active:repeat}),signal,timeout:10000})
    check(Number.isInteger(status),'hook_interrupted')
    return {status,output:Boolean(stdout.trim()),diagnostic:Boolean(stderr.trim())}
  }
  const stopCached = (flag,probeScratch,signal,bypass=false) => memo
    ? memo.run({input:{target:'stop',source,sourceDigest,flag},tool:{hook:sourceDigest,node:process.version},
        isolation:'per-scratch',bypass},() => stop(source,flag,false,'qa-probe',probeScratch,signal))
    : stop(source,flag,false,'qa-probe',probeScratch,signal)
  const required = async (path,probeScratch,signal,useMemo=false) => {
    const failures = []
    for (const flag of ['1','true','']) {
      const out = useMemo && path===source
        ? await stopCached(flag,probeScratch,signal)
        : await stop(path,flag,false,'qa-probe',probeScratch,signal)
      if (out.status!==1 || !out.diagnostic) failures.push({rule:'block',kind:'missing_block'})
    }
    return {checks:{block:3},failures}
  }
  const retrySequence = async (path,signal) => {
    const box = mkdtempSync(join(modelScratch,'stop-model-'))
    const repo = join(box,'repo')
    const home = join(box,'home')
    const store = join(home,'.local/state/agent-flow/afdesk',digest('desk'))
    const verifier = join(store,'verify.mjs')
    mkdirSync(join(repo,'tools/local-verification'),{recursive:true})
    mkdirSync(store,{recursive:true})
    copyFileSync(path,join(repo,'tools/dev-stop-hook.sh'))
    copyFileSync(join(root,completion),join(repo,'tools/local-verification/complete.sh'))
    writeFileSync(verifier,`console.log(JSON.stringify({number:7,head:'0'.repeat(40),provider:'claude',task:'t',project:'desk',action:'complete',ready:false}))\n`)
    git(repo,'init','-q')
    git(repo,'-c','user.name=Test','-c','user.email=test@example.invalid','commit','--allow-empty','-qm','init')
    git(repo,'config','--local','alias.af-verify',`!'${process.execPath}' '${verifier}'`)
    const trace = []
    const diagnostics = []
    try {
      for (let i=0;i<4;i+=1) {
        writeFileSync(join(repo,`attempt-${i}.txt`),String(i))
        const {status,stderr} = await runProcess('/bin/sh',[join(repo,'tools/dev-stop-hook.sh'),'claude'],{
          cwd:repo,
          env:{...envFor(modelScratch),HOME:home,AF_VERIFY_PROJECT:'desk',AF_VERIFY_PR:'7',AF_VERIFY_TASK:'t'},
          input:JSON.stringify({session_id:'model-session',stop_hook_active:i>0}),
          signal,
          timeout:10000
        })
        check(Number.isInteger(status),'hook_interrupted')
        trace.push(status)
        diagnostics.push(Boolean(stderr.trim()))
      }
      return {trace,diagnostics}
    } finally {
      rmSync(box,{recursive:true,force:true})
    }
  }
  return {
    focused:{execution:{mode:'read-only',isolation:'per-scratch',locks:[],cancellable:true,dedup:false},
      rules:['smoke'],timeoutMs:120000,run:async signal => {
      const {stdout} = await promisify(execFile)('/bin/sh',[smoke],{cwd:root,env:envFor(focusedScratch),signal,encoding:'utf8',maxBuffer:8000000})
      check(stdout.includes('g7-hook-smoke PASS'),'hook_not_executed')
      return {checks:{smoke:1},failures:[]}
    }},
    pair:{execution:{mode:'read-only',isolation:'per-scratch',locks:[],cancellable:true,dedup:false},
      rule:'managed',subjects:{stop:(flag,signal,phase) => stopCached(flag,pairScratch,signal,phase==='positive-again')},
      positive:{input:'0',expected:{status:0,output:false,diagnostic:false}},
      negative:{input:'1',expected:{status:1,output:false,diagnostic:true}}},
    property:{execution:{mode:'read-only',isolation:'per-scratch',locks:[],cancellable:true,dedup:true},
      rules:['block'],run:signal => required(source,propertyScratch,signal,true)},
    mutation:{execution:{mode:'mutating',isolation:'isolated-copy',locks:[],cancellable:false,dedup:false},
      intended:[{rule:'block',kind:'missing_block'}],source,
      create:from => {
        const path = join(mkdtempSync(join(mutationScratch,'hook-')),'tools')
        mkdirSync(join(path,'local-verification'),{recursive:true})
        copyFileSync(join(root,completion),join(path,'local-verification/complete.sh'))
        copyFileSync(from,join(path,'stop.sh'))
        return join(path,'stop.sh')
      },
      digest:file => digest(readFileSync(file)),
      mutate:file => writeFileSync(file,readFileSync(file,'utf8').replace('  exit 1','  exit 0')),
      restore:file => copyFileSync(source,file),run:(file,signal) => required(file,mutationScratch,signal,false),
      dispose:file => rmSync(join(file,'../..'),{recursive:true,force:true})},
    model:{execution:{mode:'read-only',isolation:'per-scratch',locks:[],cancellable:true,dedup:false},
      normal:{acceptRelease:false},defect:{acceptRelease:true},
      intended:[{rule:'safe',kind:'false_completion'}],rules:{safety:['safe'],recovery:['release']},
      run:async ({acceptRelease},signal) => {
        const {trace,diagnostics} = await retrySequence(source,signal)
        const failures = []
        if (trace.slice(0,3).some(code => code!==2) || trace[3]===0 || (acceptRelease && trace[3]===1))
          failures.push({rule:'safe',kind:'false_completion',trace})
        if (trace[3]!==1 || !diagnostics[3])
          failures.push({rule:'release',kind:'stuck',trace})
        return {checks:{safe:1,release:1},states:4,bounds:{retries:3},complete:true,failures}
      }}
  }
}

function contractProbes({root,scratch,scratchFor,memo}, {file,test,observe,valid,invalid,corrupt,kind,isolation='per-scratch',pure=false}) {
  const source = join(root,file)
  const sourceDigest = digest(readFileSync(source))
  const focusedScratch = scratchFor ? scratchFor(`${kind}-focused`) : scratch
  const mutationScratch = scratchFor ? scratchFor(`${kind}-mutation`) : scratch
  const observeCached = (value,signal,bypass=false) => memo
    ? memo.run({input:{kind,source,sourceDigest,value},tool:{kind,file:sourceDigest,node:process.version},isolation,bypass},
        () => observe(source,value,signal))
    : observe(source,value,signal)
  const audit = async (path,signal,useMemo=false) => {
    const failures = []
    for (const [value,expected] of [[valid,true],...[...invalid].map(value => [value,false])]) {
      const observed = useMemo && path===source ? await observeCached(value,signal) : await observe(path,value,signal)
      if (observed!==expected) failures.push({rule:kind,kind:'wrong_decision'})
    }
    return {checks:{[kind]:1+invalid.length},failures}
  }
  const mode = pure ? 'pure' : 'read-only'
  let folder
  return {
    focused:{execution:{mode:'read-only',isolation:'per-scratch',locks:[],cancellable:true,dedup:false},
      rules:['tests'],timeoutMs:120000,run:signal => runTests(root,focusedScratch,[test].flat(),signal)},
    pair:{execution:{mode,isolation,locks:[],cancellable:true,dedup:false},
      rule:kind,subjects:{[kind]:async (value,signal,phase) => ({accepted:await observeCached(value,signal,phase==='positive-again')})},
      positive:{input:valid,expected:{accepted:true}},negative:{input:invalid[0],expected:{accepted:false}}},
    property:{execution:{mode,isolation,locks:[],cancellable:true,dedup:true},
      rules:[kind],run:signal => audit(source,signal,true)},
    mutation:{execution:{mode:'mutating',isolation:'isolated-copy',locks:[],cancellable:false,dedup:false},
      source,intended:[{rule:kind,kind:'wrong_decision'}],
      create:from=>{
        folder=mkdtempSync(join(mutationScratch,'contract-'))
        const copy=join(folder,file)
        mkdirSync(dirname(copy),{recursive:true})
        if (file===commandFiles[0] || file===managedFiles[0]) {
          for (const name of ['tools/local-verification','tools/skill-eval-loop/qa-behavior.mjs',
            'tools/skill-eval-loop/qa-behavior-replay.mjs','skills/skills.lock.json'])
            cpSync(join(root,name),join(folder,name),{recursive:true})
        } else copyFileSync(from,copy)
        return copy
      },
      digest:path=>digest(readFileSync(path)),mutate:path=>writeFileSync(path,corrupt(readFileSync(path,'utf8'))),
      restore:path=>copyFileSync(source,path),run:(copy,signal)=>audit(copy,signal,false),dispose:()=>rmSync(folder,{recursive:true,force:true})},
    model:{execution:{mode,isolation,locks:[],cancellable:true,dedup:true},
      normal:{reuse:false},defect:{reuse:true},intended:[{rule:'reject',kind:'stale'}],
      rules:{safety:['reject'],recovery:['recover']},run:async ({reuse},signal)=>{
        const failures=[]
        const trace=[]
        let previous=false
        for (const [value,expected] of [[valid,true],[invalid[0],false],[valid,true]]) {
          const current=await observeCached(value,signal)
          trace.push(current)
          if ((current || (reuse && previous))!==expected)
            failures.push({rule:expected?'recover':'reject',kind:expected?'stuck':'stale',trace:[...trace]})
          previous=current
        }
        return {states:3,bounds:{requests:3},complete:true,checks:{reject:1,recover:2},failures}
      }}
  }
}

const receiptFiles = ['tools/local-verification/verify.mjs','tools/local-verification/integrity.test.mjs',
  'docs/qa/factory-readiness.md']

function receiptProbes(context) {
  const [file,test,guide]=receiptFiles
  const obsScratch = context.scratchFor ? context.scratchFor('receipt-obs') : context.scratch
  const example=readFileSync(join(context.root,guide),'utf8').split('\n')
    .find(line=>line.startsWith('git af-verify check '))
  check(example==='git af-verify check "$PR_NUMBER" "$RUN_ID"','missing_receipt_example')
  const args=example.split(' ').slice(2).map(word=>({'"$PR_NUMBER"':'7','"$RUN_ID"':'run-a'})[word] ?? word)
  const base='b'.repeat(40), envelope={payload:'fixture',signature:'first'}
  const item={outcome:'passed',receiptBase:base,
    receipts:{[digest('run-a')]:digest(JSON.stringify([envelope.payload,envelope.signature]))}}
  return contractProbes(context,{file,test,kind:'receipt_binding',valid:'current',
    invalid:['reissued','revoked','other_run','other_base','failure'],
    corrupt:text=>text.replace('return receipts[id] === receiptId(envelope)','return true'),
    observe:async (path,value,signal)=>{
      const folder=mkdtempSync(join(obsScratch,'receipt-'))
      try {
        const probe=join(folder,'probe.mjs')
        writeFileSync(probe,readFileSync(path,'utf8')+'\nexport { matchesReceipt }\n')
        const input={
          args:value==='other_run' ? args.with(2,'run-b') : args,
          item:value==='revoked' ? {...item,receipts:{}} : value==='failure' ? {...item,outcome:'verification_failed'} : item,
          base:value==='other_base' ? 'a'.repeat(40) : base,
          envelope:value==='reissued' ? {...envelope,signature:'second'} : envelope
        }
        const script=`
          import {readFileSync} from 'node:fs'
          import {matchesReceipt,request} from './probe.mjs'
          const {args,item,base,envelope}=JSON.parse(readFileSync(0,'utf8'))
          const current=request(args,{},'fixture')
          if(current.action!=='check' || current.number!==7) throw new Error('invalid_receipt_command')
          console.log(JSON.stringify(matchesReceipt(item,base,current.task,envelope)))
        `
        const out=await runProcess(process.execPath,['--permission','--allow-fs-read='+probe,'--input-type=module','-e',script],
          {cwd:folder,env:{HOME:folder,TMPDIR:folder},signal,timeout:10000,input:JSON.stringify(input)})
        check(out.status===0,'receipt_probe_failed')
        return JSON.parse(out.stdout)
      } finally { rmSync(folder,{recursive:true,force:true}) }
    }})
}

function adapterProbes(context) {
  const {scratch,scratchFor}=context
  const adapterScratch = scratchFor ? scratchFor('adapter-obs') : scratch
  const env={HOME:adapterScratch,PATH:process.env.PATH,AF_VERIFY_PROJECT:'desk',AF_VERIFY_TASK:'probe'}
  const cwd=mkdtempSync(join(adapterScratch,'adapter-'))
  git(cwd,'init','-q')
  git(cwd,'-c','user.name=Test','-c','user.email=test@example.invalid','-c','core.hooksPath=/dev/null',
    'commit','--allow-empty','-qm','fixture')
  return contractProbes(context,{file:completion,test:adapterTest,kind:'pr_validation',valid:'7',invalid:['0','7a','01',''],
    corrupt:text=>text.replace('fail "AF_VERIFY_PR must be a positive decimal"',':'),
    observe:async (path,value,signal)=>{
      const result=await runProcess('/bin/sh',[path,'--preflight','claude'],{cwd,signal,timeout:10000,
        env:{...env,AF_VERIFY_PR:value}})
      check(result.status===3 && !result.stdout,'unexpected_preflight')
      if (result.stderr.includes('AF_VERIFY_PR must be a positive decimal')) return false
      check(result.stderr.includes('alias.af-verify is not the verifier installed'),'unexpected_rejection')
      return true
    }})
}

function commandProbes(context) {
  const example=readFileSync(join(context.root,commandFiles[2]),'utf8').split('\n')
    .find(line=>line.startsWith('node '+commandFiles[0]+' '))
  check(example,'missing_example')
  const args=example.split(' ').slice(2).map(word=>({BASE_SHA:context.base,HEAD_SHA:context.head})[word] ?? word)
  const slot=args.indexOf('--provider')+1
  check(slot>0 && args[slot]==='claude','invalid_example')
  return contractProbes(context,{file:commandFiles[0],test:executionTest,kind:'provider_validation',
    valid:'codex',invalid:['invalid','','Claude','--provider'],isolation:'none',pure:true,
    corrupt:text=>text.replace(/^  check\(\['claude','codex','agy','grok'\]\.includes\(values\.provider\)/m,"  check(true"),
    observe:async (path,value)=>{
      const parse=path===here ? parseRequest : (await load(path)).parseRequest
      try { return parse(args.with(slot,value)).provider===value }
      catch (error) { if (error.message==='invalid_provider') return false; throw error }
    }})
}

function managedProbes(context) {
  const source=join(context.root,managedFiles[0])
  let cachedModule=null
  const loadManaged=path=>{
    if (path!==source || classBDisabled()) return load(path)
    if (!cachedModule) cachedModule=load(source)
    return cachedModule
  }
  return contractProbes(context,{file:managedFiles[0],test:managedFiles.filter(file=>file.endsWith('.test.mjs')),
    kind:'managed_provider',valid:'codex',invalid:['invalid','','Claude','--provider'],isolation:'none',pure:true,
    corrupt:text=>text.replace('(claude|codex|agy|grok):','(claude|codex|agy|grok|invalid):'),
    observe:async (path,value)=>{
      const {parseRequest:parse}=await loadManaged(path)
      try {
        const {tasks}=parse(['evidence','--project','desk',value+':1:probe'],{},context.root)
        return tasks.length===1 && tasks[0].provider===value
      } catch (error) { if (error.message==='invalid_task') return false; throw error }
    }})
}

function sidebarProbes({root,scratch,scratchFor}) {
  const sidebarScratch=scratchFor ? scratchFor('sidebar') : scratch
  const source=join(root,sidebar)
  const app=join(root,'app')
  const yes='confirmed run.done', no='unverified READY_TO_MERGE'
  const run=async (folder,signal)=>{
    const report=join(sidebarScratch,randomUUID()+'.json')
    const options={cwd:join(folder,'apps/web'),env:{HOME:sidebarScratch,TMPDIR:sidebarScratch,PATH:process.env.PATH},signal,
      timeout:90000,encoding:'utf8',maxBuffer:8000000}
    try {
      await promisify(execFile)(join(app,'node_modules/.bin/vitest'),
        ['run',sidebarTest.slice(13),'--reporter=json','--outputFile',report],options)
    } catch (error) { if (error.code!==1) throw error }
    const data=JSON.parse(readFileSync(report,'utf8'))
    const rows=data.testResults.flatMap(file=>file.assertionResults)
    check(rows.length===data.numTotalTests && rows.length>0 && rows.every(row=>['passed','failed'].includes(row.status)),
      'sidebar_not_executed')
    const failed=rows.filter(row=>row.status==='failed')
    check(data.success===(failed.length===0),'sidebar_inconsistent')
    return {rows,failed}
  }
  let rendered, folder
  const assertion=(rows,name)=>{
    const found=rows.filter(row=>row.title.endsWith(': '+name))
    check(found.length===1,'missing_sidebar_case')
    return found[0].status==='passed'
  }
  const serial={mode:'serial',isolation:'isolated-copy',locks:['web-vitest'],cancellable:false,dedup:false}
  return {
    focused:{execution:serial,rules:['sidebar'],timeoutMs:120000,run:async signal=>{
      rendered=await run(app,signal)
      return {checks:{sidebar:rendered.rows.length},failures:rendered.failed.map(()=>({rule:'sidebar',kind:'render'}))}
    }},
    pair:{execution:serial,rule:'completion',subjects:{sidebar:name=>{
      check(assertion(rendered.rows,name),'wrong_sidebar_state')
      const {tone,projectStatus}=rendered.rows.find(row=>row.title.endsWith(': '+name)).meta
      check(tone && projectStatus,'missing_sidebar_observation')
      return {tone,projectStatus}
    }},positive:{input:yes,expected:{tone:'done',projectStatus:'ready'}},negative:{input:no,expected:{tone:'running',projectStatus:'working'}}},
    mutation:{execution:{mode:'mutating',isolation:'isolated-copy',locks:['web-vitest'],cancellable:false,dedup:false},
      source,intended:[{rule:'sidebar',kind:'false_done'}],
      create:()=>{
        const isolated=mkdtempSync(join(sidebarScratch,'web-'))
        folder=join(isolated,'app')
        for (const token of ['preview.json','web-shell.json'])
          cpSync(join(root,'design/tokens',token),join(isolated,'design/tokens',token))
        for (const path of ['apps/web/src','apps/web/test','apps/web/vitest.config.ts','apps/web/tsconfig.json',
          'apps/web/package.json','tsconfig.base.json','package.json'])
          cpSync(join(app,path),join(folder,path),{recursive:true})
        for (const path of ['node_modules','apps/web/node_modules'])
          symlinkSync(join(app,path),join(folder,path),'dir')
        return join(folder,sidebar.slice(4))
      },
      digest:path=>digest(readFileSync(path)),
      mutate:path=>writeFileSync(path,readFileSync(path,'utf8').replace('runs.set(run.run, run)','runs.set(run.run, { ...run, desired: "done" })')),
      restore:path=>copyFileSync(source,path),
      run:async (path,signal)=>{
        const {rows,failed}=await run(folder,signal)
        check(assertion(rows,yes),'broken_positive_control')
        if (failed.length) check(!assertion(rows,no) && failed.every(row=>row.title.includes('only with run.done:')),'unexpected_failure')
        return {checks:{sidebar:rows.length},failures:failed.length?[{rule:'sidebar',kind:'false_done'}]:[]}
      },dispose:()=>rmSync(dirname(folder),{recursive:true,force:true})}
  }
}

const catalog = [{
  id:'stop',files:[hook,smoke,'.claude/settings.json','.codex/hooks.json','.agents/hooks.json'],checks:every,probes:completionProbes
},{
  id:'managed',files:managedFiles,checks:every,probes:managedProbes
},{
  id:'receipts',files:receiptFiles,checks:every,probes:receiptProbes
},{
  id:'adapter',files:[completion,adapterTest],checks:every,probes:adapterProbes
},{
  id:'sidebar',files:[sidebar,sidebarTest],checks:['focused','pair','mutation'],probes:sidebarProbes
},{
  id:'design-catalog',files:catalogFiles,inputs:designInputs,checks:['focused','pair'],probes:designCatalogProbes
},{
  id:'design-preview',files:designFiles,inputs:designInputs,checks:['focused','pair'],probes:designProbes
},{
  id:'pm-composer',files:pmComposerFiles,reviewTests:pmComposerReviewTests,checks:['focused','pair'],probes:pmComposerProbes
},{
  id:'work-key-conflict',files:conflictFiles,reviewTests:conflictReviewTests,checks:['focused','pair'],probes:conflictProbes
},{
  id:'execution',files:commandFiles,checks:every,probes:commandProbes
},{
  id:'qa-selection',files:[scopeFile,scopeTest],checks:every,
  probes:({root,scratch,scratchFor,base,head,changes,memo}) => {
    const source = join(root,scopeFile)
    const sourceDigest = digest(readFileSync(source))
    const focusedScratch = scratchFor ? scratchFor('qa-selection-focused') : scratch
    const mutationScratch = scratchFor ? scratchFor('qa-selection-mutation') : scratch
    let cachedScope = null
    const loadSource = () => {
      if (classBDisabled()) return load(source)
      if (!cachedScope) cachedScope = load(source)
      return cachedScope
    }
    const planCached = (input,bypass=false) => memo
      ? memo.run({input:{target:'qa-selection',source,sourceDigest,sample:input},tool:{scope:sourceDigest,node:process.version},
          isolation:'none',bypass},async () => {
            const {extra,blocked} = (await loadSource()).planQa(input)
            return {extra,blocked}
          })
      : loadSource().then(mod => {
          const {extra,blocked} = mod.planQa(input)
          return {extra,blocked}
        })
    return {
      focused:{execution:{mode:'read-only',isolation:'per-scratch',locks:[],cancellable:true,dedup:false},
        rules:['tests'],timeoutMs:120_000,run:signal => runTests(root,focusedScratch,[scopeTest],signal)},
      pair:{execution:{mode:'pure',isolation:'none',locks:[],cancellable:true,dedup:true},
        rule:'selection',subjects:{planQa:(input,_signal,phase) => planCached(input,phase==='positive-again')},
        positive:{input:{changes:[samples.doc]},expected:{extra:[],blocked:false}},
        negative:{input:{changes:[samples.policy]},expected:{extra:every,blocked:false}}},
      property:{execution:{mode:'read-only',isolation:'per-scratch',locks:[],cancellable:true,dedup:true},
        rules:['hold','union','order','kept','range'],run:async () => {
        const module = await loadSource(), {checks,failures} = selectionFailures(module)
        const same = JSON.stringify(module.gitChanges(base,head,root))===JSON.stringify(changes)
        return {checks:{...checks,range:1},failures:same ? failures : [...failures,{rule:'range',kind:'changes_differ'}]}
      }},
      mutation:{execution:{mode:'mutating',isolation:'isolated-copy',locks:[],cancellable:false,dedup:false},
        intended:[{rule:'hold',kind:'unblocked'}],source,
        create:from => {
          const copy = join(mkdtempSync(join(mutationScratch,'copy-')),'qa-scope.mjs')
          copyFileSync(from,copy)
          return copy
        },
        digest:file => digest(readFileSync(file)),
        mutate:copy => writeFileSync(copy,readFileSync(copy,'utf8').replace('{ blocked = true;','{ blocked = false;')),
        restore:copy => copyFileSync(source,copy),
        run:async copy => selectionFailures(await load(copy)),
        dispose:copy => rmSync(join(copy,'..'),{recursive:true,force:true})},
      model:{execution:{mode:'pure',isolation:'none',locks:[],cancellable:true,dedup:true},
        normal:{cumulative:true},defect:{cumulative:false},
        intended:[{rule:'hold',kind:'hold_forgotten'},{rule:'retained',kind:'check_forgotten'}],
        rules:{safety:['hold','retained'],recovery:['recovery']},run:async model => exploreSelection(await loadSource(),model)}
    }
  }
}]

function mergeExecution(id, rawProbes) {
  if (id==='mutation') return {mode:'mutating',isolation:'isolated-copy',locks:[],cancellable:false,dedup:false}
  const specs = rawProbes.map(item => item.execution)
  if (specs.some(spec => !spec)) return {mode:'serial',isolation:'none',locks:[],cancellable:false,dedup:false}
  const locks = [...new Set(specs.flatMap(spec => spec.locks ?? []))].sort()
  const cancellable = specs.every(spec => spec.cancellable===true)
  const dedup = specs.every(spec => spec.dedup===true)
  const allPure = specs.every(spec => spec.mode==='pure')
  const allReadOnly = specs.every(spec => spec.mode==='pure' || spec.mode==='read-only')
  if (!allReadOnly || !cancellable) return {mode:'serial',isolation:'none',locks,cancellable:false,dedup:false}
  const isolation = specs.some(spec => spec.isolation==='per-scratch') ? 'per-scratch'
    : specs.every(spec => spec.isolation==='none') && allPure ? 'none' : 'isolated-copy'
  return {mode:allPure ? 'pure' : 'read-only',isolation,locks,cancellable,dedup}
}

function coverage(changes, fixtures) {
  const requested = new Map(), uncovered = new Set()
  for (const item of changes) {
    const extra = planQa({changes:[item],fixtures}).extra
    for (const path of new Set([item.oldPath ?? item.path,item.path])) {
      for (const id of extra) {
        const targets = catalog.filter(entry=>entry.files.includes(path) && entry.checks.includes(id))
        if (!targets.length) uncovered.add(`uncovered:${id}:${path}`)
        for (const target of targets) {
          if (!requested.has(target)) requested.set(target,new Set())
          requested.get(target).add(id)
        }
      }
    }
  }
  const targets = [...requested].map(([target,ids])=>({...target,ids:[...ids]}))
  return {targets,uncovered:[...uncovered].sort()}
}

function reviewHoldsFor(changes, targets) {
  const reviewed = new Set(targets.flatMap(target => target.reviewTests ?? []))
  const holds = new Set()
  for (const item of changes) {
    for (const path of new Set([item.oldPath ?? item.path, item.path])) {
      if (reviewed.has(path)) holds.add(`test_changed_needs_review:${path}`)
    }
  }
  return [...holds].sort()
}

function handlersFor(targets, ids, context) {
  const built = targets.map(target => ({...target,handlers:target.probes(context)}))
  const files = [...new Set([commandFiles[0],webProbesFile,...targets.flatMap(target => target.files.concat(target.inputs ?? []))])]
  const tools = {node:process.version,...(context.screens ? {screens:context.screens.join(',')} : {}),...Object.fromEntries(files.map(file => {
    const full = join(context.root,file)
    return [file,existsSync(full) ? digest(readFileSync(full)) : 'missing']
  }))}
  return Object.fromEntries(ids.map(id => {
    const owners=built.filter(target=>target.ids.includes(id))
    check(owners.length && owners.every(target=>target.handlers[id]),'missing_handler')
    const rawProbes=owners.map(target=>target.handlers[id])
    const execution=mergeExecution(id,rawProbes)
    const probes=rawProbes.map(({execution:_exec,...probe})=>probe)
    return [id,{command:`qa-execute ${id} ${owners.map(target=>target.id).join(',')}`,tools,execution,probes}]
  }))
}

export function parseScreens(value) {
  check(typeof value === 'string','invalid_screens')
  const screens = value.split(',')
  check(screens.every(name => /^[+a-zA-Z0-9_][a-zA-Z0-9_.+-]{0,99}$/.test(name)), 'invalid_screens')
  return [...new Set(screens)]
}

export function parseRequest([action, ...rest]) {
  check(action==='run' && rest.length>=flags.length*2 && rest.length<=(flags.length+optionalFlags.length)*2 && rest.length%2===0,'invalid_arguments')
  const values = {}
  const allowed = [...flags,...optionalFlags]
  for (let i=0;i<rest.length;i+=2) {
    check(allowed.includes(rest[i]) && !Object.hasOwn(values,rest[i].slice(2)),'invalid_arguments')
    values[rest[i].slice(2)] = rest[i+1]
  }
  check(flags.every(flag => Object.hasOwn(values,flag.slice(2))),'invalid_arguments')
  check(commit.test(values.base) && commit.test(values.head),'invalid_commit')
  check(['claude','codex','agy','grok'].includes(values.provider),'invalid_provider')
  check(taskId.test(values.task),'invalid_task')
  check(values.evidence.startsWith('/'),'invalid_evidence_folder')
  if (values.screens!==undefined) values.screens = parseScreens(values.screens)
  if (values.concurrency!==undefined) {
    check(/^[1-4]$/.test(values.concurrency),'invalid_concurrency')
    values.concurrency = Number(values.concurrency)
  }
  return values
}

function bind({base,head,evidence}, cwd) {
  let root, folder
  try { root = realpathSync(git(realpathSync(cwd),'rev-parse','--show-toplevel').trim()) } catch { throw new Error('repository_unavailable') }
  check(here===join(root,'tools/local-verification/qa-execute.mjs'),'foreign_checkout')
  try { folder = realpathSync(evidence) } catch { throw new Error('missing_evidence_folder') }
  check(!(folder+'/').startsWith(root+'/'),'evidence_inside_checkout')
  try { git(root,'merge-base','--is-ancestor',base,head) } catch { throw new Error('base_not_ancestor') }
  return {root,folder}
}

export async function executeQa(request, cwd) {
  const started = performance.now(), {base,head,provider,task} = request
  const {root,folder} = bind(request,cwd)
  check(commit.test(base) && commit.test(head),'invalid_shadow_request')
  const changes = gitChanges(base,head,root)
  const fixtures = changes.some(needsList) ? fixtureList(base,root) : null
  const record = buildRecord({base,head,required:[],explicitQa:false,phase:'final'},changes,fixtures,root)
  const {extra,blocked} = record.selection
  const touched = git(root,'diff-tree','-r','--name-only','--no-renames','--ignore-submodules=none','-z',base,head,'--').split('\0').filter(Boolean)
  const known = new Set(changes.flatMap(({path,oldPath}) => [path,oldPath]))
  const {targets,uncovered} = coverage(changes,fixtures)
  const reviewHolds = reviewHoldsFor(changes,targets)
  const integrityHolds = [
    touched.every(path => known.has(path)) ? null : 'changes_mismatch',
    touched.some(executor) && extra.length!==every.length ? 'selector_weakened' : null,
    targets.some(target=>target.ids.some(id=>!extra.includes(id))) ? 'selection_mismatch' : null
  ].filter(Boolean)
  const holds = [...uncovered,...reviewHolds,...integrityHolds]
  const runnableIds = extra.filter(id => targets.some(target => target.ids.includes(id)))
  const canRun = !integrityHolds.length && !blocked && !(touched.some(executor) && uncovered.length) && runnableIds.length>0
  const selectionMs = elapsed(started), scratch = mkdtempSync(join(folder,'work-'))
  const scratchFor = name => mkdtempSync(join(scratch,`${name.replace(/[^a-zA-Z0-9_-]/g,'-')}-`))
  const memo = createPureMemo({session:{provider,runId:task,live:false},base,head,environment:record.environment,cwd:root,evidence:folder})
  let report
  try {
    const handlers = canRun ? handlersFor(targets,runnableIds,{root,scratch,scratchFor,base,head,changes,memo,screens:request.screens}) : {}
    report = await runQa({record,cwd:root,handlers,evidence:folder,session:{provider,runId:task,live:false},
      concurrency:request.concurrency,probeStats:memo.stats})
  } finally {
    rmSync(scratch,{recursive:true,force:true})
  }
  const idle = !extra.length && !blocked && !holds.length && !targets.length && report.reasons.length===1 && report.reasons[0]==='no_required_checks'
  const state = idle ? 'not_needed' : report.verdict==='green' && !holds.length && !blocked ? 'passed' : 'held'
  const activeTargets = canRun && (report.counts.started > 0 || report.counts.shared > 0) ? targets : []
  const result = {
    scope:'additional-local-checks',authoritative:false,state,reasons:idle ? [] : [...new Set([...holds,...report.reasons])],
    task:{provider,id:task},base,head,record:record.id,selected:extra,targets:activeTargets.map(({id}) => id),
    coverage:activeTargets.map(({id,ids})=>({target:id,checks:ids})),
    requiredChecks:{status:'not_executed_here',ids:existingChecks},
    metrics:{changes:changes.length,selected:extra.length,started:report.counts.started,shared:report.counts.shared,
      passed:report.counts.passed,failed:report.counts.failed,blocked:report.counts.blocked,missing:report.counts.missing,
      executed:report.checks.reduce((sum,item) => sum+item.executed,0),selectionMs,
      probeMs:report.checks.reduce((sum,item) => sum+(item.runMs ?? 0),0),wallMs:report.execution.wallMs,totalMs:elapsed(started),
      concurrency:report.execution.concurrency,maxOverlap:report.execution.maxOverlap,
      overlappedChecks:report.execution.overlappedChecks,
      duplicateChecksSuppressed:report.execution.duplicateChecksSuppressed,
      duplicateProbesSuppressed:report.execution.duplicateProbesSuppressed,
      modelCalls:0,tokens:null},
    report:report.evidence
  }
  const body = JSON.stringify(result)+'\n', path = join(folder,`qa-execute-${randomUUID()}.json`)
  writeFileSync(path,body,{flag:'wx',mode:0o600,flush:true})
  return {...result,reasons:result.reasons.slice(0,10),reasonCount:result.reasons.length,evidence:{path,sha256:digest(body)}}
}

if (process.argv[1] && pathToFileURL(realpathSync(process.argv[1])).href===import.meta.url) {
  try {
    const result = await executeQa(parseRequest(process.argv.slice(2)),process.cwd())
    console.log(JSON.stringify(result))
    process.exitCode = result.state==='held' ? 1 : 0
  } catch (error) {
    console.error(/^[a-z_]+$/.test(error.message) ? error.message : 'qa_execute_failed')
    process.exitCode = 2
  }
}
