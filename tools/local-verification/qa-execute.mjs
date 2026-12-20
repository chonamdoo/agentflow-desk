import { execFile, execFileSync, spawnSync } from 'node:child_process'
import { createHash, randomUUID } from 'node:crypto'
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { promisify } from 'node:util'
import { runQa } from './qa-run.mjs'
import { fixtureList, gitChanges, planQa } from './qa-scope.mjs'
import { existingChecks, select } from './qa-shadow.mjs'

const here = realpathSync(fileURLToPath(import.meta.url))
const digest = value => createHash('sha256').update(value).digest('hex')
const check = (ok, message) => { if (!ok) throw new Error(message) }
const commit = /^[0-9a-f]{40}$/
const taskId = /^[A-Za-z0-9_.:][A-Za-z0-9_.:-]{0,199}$/
const flags = ['--base','--head','--evidence','--provider','--task']
const every = ['focused','pair','property','mutation','model']
const executor = path => /^tools\/(?:local-verification|skill-eval-loop)\//.test(path) || path==='skills/skills.lock.json'
const elapsed = started => Math.round(performance.now()-started)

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

const hook = 'tools/claude-dev-hook.sh'
const smoke = 'tools/test-claude-dev-hook-smoke.sh'
const completion = 'tools/local-verification/complete.sh'
const adapterTest = 'tools/local-verification/complete.test.mjs'
const sidebar = 'app/apps/web/src/components/shell/sidebar/project-group.tsx'
const sidebarTest = 'app/apps/web/test/sidebar-project-group-layout.test.tsx'
const executionTest = 'tools/local-verification/qa-execute.test.mjs'
const commandFiles = ['tools/local-verification/qa-execute.mjs',executionTest,'tools/local-verification/qa-run.md']

function completionProbes({root,scratch,changes}) {
  const source = join(root,hook)
  const env = {PATH:process.env.PATH,HOME:scratch,TMPDIR:scratch,LC_ALL:'C'}
  const stop = (path,required,repeat=false) => {
    const {status,stdout,stderr} = spawnSync('/bin/sh',[path],{cwd:root,env:{...env,AF_VERIFY_REQUIRED:required},
      input:JSON.stringify({stop_hook_active:repeat}),encoding:'utf8',timeout:10000})
    check(Number.isInteger(status),'hook_interrupted')
    return {status,output:Boolean(stdout.trim()),diagnostic:Boolean(stderr.trim())}
  }
  const required = path => {
    const failures = []
    for (const flag of ['1','true','']) {
      const out = stop(path,flag)
      if (out.status!==2 || !out.output || !out.diagnostic) failures.push({rule:'block',kind:'missing_block'})
    }
    return {checks:{block:3},failures}
  }
  const screen = changes.some(({path}) => path===sidebar || path===sidebarTest)
  return {
    focused:{rules:['tests','smoke',...(screen ? ['sidebar'] : [])],timeoutMs:120000,run:async signal => {
      const result = await runTests(root,scratch,[adapterTest],signal)
      const run = promisify(execFile)
      const options = {cwd:root,env,signal,encoding:'utf8',maxBuffer:8000000}
      const {stdout} = await run('/bin/sh',[smoke],options)
      check(stdout.includes('g7-hook-smoke PASS'),'hook_not_executed')
      result.checks.smoke = 1
      if (screen) {
        const report = join(scratch,'vitest.json')
        await run('node_modules/.bin/vitest',['run',sidebarTest.slice(4),'--reporter=json','--outputFile',report],{...options,cwd:join(root,'app')})
        const counts = JSON.parse(readFileSync(report,'utf8'))
        check(counts.numTotalTests>0 && counts.numPassedTests===counts.numTotalTests && counts.success===true,'sidebar_not_verified')
        result.checks.sidebar = counts.numPassedTests
      }
      return result
    }},
    pair:{rule:'managed',subjects:{stop:flag => stop(source,flag)},
      positive:{input:'0',expected:{status:0,output:false,diagnostic:false}},
      negative:{input:'1',expected:{status:2,output:true,diagnostic:true}}},
    property:{rules:['block'],run:() => required(source)},
    mutation:{intended:[{rule:'block',kind:'missing_block'}],source,
      create:from => {
        const path = join(mkdtempSync(join(scratch,'hook-')),'tools')
        mkdirSync(join(path,'local-verification'),{recursive:true})
        copyFileSync(join(root,completion),join(path,'local-verification/complete.sh'))
        copyFileSync(from,join(path,'stop.sh'))
        return join(path,'stop.sh')
      },
      digest:file => digest(readFileSync(file)),
      mutate:file => writeFileSync(file,readFileSync(file,'utf8').replace('  exit 2','  exit 0')),
      restore:file => copyFileSync(source,file),run:required,
      dispose:file => rmSync(join(file,'../..'),{recursive:true,force:true})},
    model:{normal:{acceptRelease:false},defect:{acceptRelease:true},
      intended:[{rule:'safe',kind:'false_completion'}],rules:{safety:['safe'],recovery:['release']},
      run:({acceptRelease}) => {
        const first = stop(source,'1'), next = stop(source,'1',true)
        const trace = [first.status,next.status]
        const failures = []
        if (first.status!==2 || next.status===0 || (acceptRelease && next.status===1))
          failures.push({rule:'safe',kind:'false_completion',trace})
        if (next.status!==1 || !next.diagnostic) failures.push({rule:'release',kind:'stuck',trace})
        return {checks:{safe:1,release:1},states:3,bounds:{retries:1},complete:true,failures}
      }}
  }
}

const catalog = [{
  id:'completion',files:[hook,smoke,completion,adapterTest,sidebar,sidebarTest],probes:completionProbes
},{
  id:'qa-selection',files:[scopeFile,scopeTest,...commandFiles],
  probes:({root,scratch,base,head,changes}) => {
    const source = join(root,scopeFile)
    return {
      focused:{rules:['tests'],timeoutMs:120_000,run:signal => runTests(root,scratch,
        changes.some(({path})=>commandFiles.includes(path)) ? [scopeTest,executionTest] : [scopeTest],signal)},
      pair:{rule:'selection',subjects:{planQa:async input => {
        const {extra,blocked} = (await load(source)).planQa(input)
        return {extra,blocked}
      }},positive:{input:{changes:[samples.doc]},expected:{extra:[],blocked:false}},
        negative:{input:{changes:[samples.policy]},expected:{extra:every,blocked:false}}},
      property:{rules:['hold','union','order','kept','range'],run:async () => {
        const module = await load(source), {checks,failures} = selectionFailures(module)
        const same = JSON.stringify(module.gitChanges(base,head,root))===JSON.stringify(changes)
        return {checks:{...checks,range:1},failures:same ? failures : [...failures,{rule:'range',kind:'changes_differ'}]}
      }},
      mutation:{intended:[{rule:'hold',kind:'unblocked'}],source,
        create:from => {
          const copy = join(mkdtempSync(join(scratch,'copy-')),'qa-scope.mjs')
          copyFileSync(from,copy)
          return copy
        },
        digest:file => digest(readFileSync(file)),
        mutate:copy => writeFileSync(copy,readFileSync(copy,'utf8').replace('{ blocked = true;','{ blocked = false;')),
        restore:copy => copyFileSync(source,copy),
        run:async copy => selectionFailures(await load(copy)),
        dispose:copy => rmSync(join(copy,'..'),{recursive:true,force:true})},
      model:{normal:{cumulative:true},defect:{cumulative:false},
        intended:[{rule:'hold',kind:'hold_forgotten'},{rule:'retained',kind:'check_forgotten'}],
        rules:{safety:['hold','retained'],recovery:['recovery']},run:async model => exploreSelection(await load(source),model)}
    }
  }
}]

function coverage(changes, fixtures) {
  const targets = new Set(), uncovered = new Set()
  for (const item of changes) {
    const extra = planQa({changes:[item],fixtures}).extra
    if (!extra.length) continue
    for (const path of new Set([item.oldPath ?? item.path,item.path])) {
      const target = catalog.find(({files}) => files.includes(path))
      if (target) targets.add(target)
      else for (const id of extra) uncovered.add(`uncovered:${id}:${path}`)
    }
  }
  return {targets:[...targets],uncovered:[...uncovered].sort()}
}

function handlersFor(targets, ids, context) {
  const built = targets.map(target => target.probes(context))
  const files = ['tools/local-verification/qa-execute.mjs',...targets.flatMap(target => target.files.filter(path => path!==sidebar && path!==sidebarTest ||
    context.changes.some(change => change.path===sidebar || change.path===sidebarTest)))]
  const tools = {node:process.version,...Object.fromEntries(files.map(file => [file,digest(readFileSync(join(context.root,file)))]))}
  return Object.fromEntries(ids.map(id => [id,{command:`qa-execute ${id} ${targets.map(target => target.id).join(',')}`,tools,
    probes:built.map(probes => probes[id])}]))
}

export function parseRequest([action, ...rest]) {
  check(action==='run' && rest.length===flags.length*2,'invalid_arguments')
  const values = {}
  for (let i=0;i<rest.length;i+=2) {
    check(flags.includes(rest[i]) && !Object.hasOwn(values,rest[i].slice(2)),'invalid_arguments')
    values[rest[i].slice(2)] = rest[i+1]
  }
  check(commit.test(values.base) && commit.test(values.head),'invalid_commit')
  check(['claude','codex','agy'].includes(values.provider),'invalid_provider')
  check(taskId.test(values.task),'invalid_task')
  check(values.evidence.startsWith('/'),'invalid_evidence_folder')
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
  const changes = gitChanges(base,head,root), record = select({base,head},root), {extra,blocked} = record.selection
  const touched = git(root,'diff-tree','-r','--name-only','--no-renames','--ignore-submodules=none','-z',base,head,'--').split('\0').filter(Boolean)
  const known = new Set(changes.flatMap(({path,oldPath}) => [path,oldPath]))
  const {targets,uncovered} = coverage(changes,fixtureList(base,root))
  const holds = [...uncovered,touched.every(path => known.has(path)) ? null : 'changes_mismatch',
    touched.some(executor) && extra.length!==every.length ? 'selector_weakened' : null].filter(Boolean)
  const selectionMs = elapsed(started), scratch = mkdtempSync(join(folder,'work-'))
  let report
  try {
    const handlers = holds.length || blocked || !extra.length ? {} : handlersFor(targets,extra,{root,scratch,base,head,changes})
    report = await runQa({record,cwd:root,handlers,evidence:folder,session:{provider,runId:task,live:false}})
  } finally {
    rmSync(scratch,{recursive:true,force:true})
  }
  const idle = !extra.length && !blocked && !holds.length && report.reasons.length===1 && report.reasons[0]==='no_required_checks'
  const state = idle ? 'not_needed' : report.verdict==='green' && !holds.length ? 'passed' : 'held'
  const result = {
    scope:'additional-local-checks',authoritative:false,state,reasons:idle ? [] : [...new Set([...holds,...report.reasons])],
    task:{provider,id:task},base,head,record:record.id,selected:extra,targets:targets.map(({id}) => id),
    requiredChecks:{status:'not_executed_here',ids:existingChecks},
    metrics:{changes:changes.length,selected:extra.length,started:report.counts.started,shared:report.counts.shared,
      passed:report.counts.passed,failed:report.counts.failed,blocked:report.counts.blocked,missing:report.counts.missing,
      executed:report.checks.reduce((sum,item) => sum+item.executed,0),selectionMs,
      probeMs:report.checks.reduce((sum,item) => sum+(item.runMs ?? 0),0),totalMs:elapsed(started),modelCalls:0,tokens:null},
    report:report.evidence
  }
  const body = JSON.stringify(result)+'\n', path = join(folder,`qa-execute-${randomUUID()}.json`)
  writeFileSync(path,body,{flag:'wx',mode:0o600,flush:true})
  return {...result,reasons:result.reasons.slice(0,10),reasonCount:result.reasons.length,evidence:{path,sha256:digest(body)}}
}

if (process.argv[1] && realpathSync(process.argv[1])===here) {
  try {
    const result = await executeQa(parseRequest(process.argv.slice(2)),process.cwd())
    console.log(JSON.stringify(result))
    process.exitCode = result.state==='held' ? 1 : 0
  } catch (error) {
    console.error(/^[a-z_]+$/.test(error.message) ? error.message : 'qa_execute_failed')
    process.exitCode = 2
  }
}
