import test from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fixtureList, gitChanges, listPath, planQa } from './qa-scope.mjs'

const shapes = "export const fixtures = { circle: { id: 'c' }, square: { id: 's' } }\n"
const imported = "import { fixtures } from '../src/lib/api/mock/fixtures/shapes'\n"
const swaps = [
  ['id with spread fixture',"export const rows = [{id:'a',...fixtures.circle},{id:'b',...fixtures.square}]","export const rows = [{id:'b',...fixtures.circle},{id:'a',...fixtures.square}]"],
  ['JSX with a double slash in a string','export const v = <Table title="a // b" a={fixtures.circle} b={fixtures.square} />','export const v = <Table title="a // b" a={fixtures.square} b={fixtures.circle} />'],
  ['JSX inside an object','export const m = { view: <Table a={fixtures.circle} b={fixtures.square} /> }','export const m = { view: <Table a={fixtures.square} b={fixtures.circle} /> }'],
  ['JSX over lines','export const v = (\n  <Table\n    a={fixtures.circle}\n    b={fixtures.square}\n  />\n)','export const v = (\n  <Table\n    a={fixtures.square}\n    b={fixtures.circle}\n  />\n)'],
  ['plain JSX','export const v = <Table a={fixtures.circle} b={fixtures.square} />','export const v = <Table b={fixtures.circle} a={fixtures.square} />']
]
const kept = [
  ['whitespace','export const v = <Table a={fixtures.circle} b={fixtures.square} />','export const v = <Table  a={fixtures.circle}  b={fixtures.square} />'],
  ['display copy','export const v = <Table title="보관" a={fixtures.circle} />','export const v = <Table title="저장" a={fixtures.circle} />'],
  ['comment','export const v = <Table a={fixtures.circle} />','export const v = <Table a={fixtures.circle} />\n// 설명']
]

function repository(t) {
  const root = mkdtempSync(join(tmpdir(),'af-qa-sites-'))
  t.after(() => rmSync(root,{recursive:true,force:true}))
  const env = {...Object.fromEntries(Object.entries(process.env).filter(([name]) => !name.startsWith('GIT_'))),GIT_CONFIG_GLOBAL:'/dev/null',GIT_CONFIG_NOSYSTEM:'1'}
  const git = (...args) => execFileSync('git',['-c','user.name=t','-c','user.email=t@localhost',...args],{cwd:root,env,encoding:'utf8',stdio:['ignore','pipe','pipe']}).trim()
  const write = (path, text) => {
    mkdirSync(dirname(join(root,path)),{recursive:true})
    writeFileSync(join(root,path),text)
  }
  const commit = () => {
    git('add','-A')
    git('commit','-qm','x')
    return git('rev-parse','HEAD')
  }
  git('init','-q')
  return {root,git,write,commit}
}

const planned = (root, base, head) => planQa({changes:gitChanges(base,head,root),fixtures:fixtureList(base,root)})

test('every binding swap and every binding-preserving edit of fixture-wired code selects mutation',t => {
  const {root,write,commit} = repository(t)
  write(listPath,'app/apps/web/src/lib/api/index.tsx\n')
  write('app/apps/web/src/lib/api/mock/fixtures/shapes.ts',shapes)
  const sites = ['app/apps/web/test/forms.test.tsx','app/apps/web/src/lib/api/mock/world.ts','app/apps/web/e2e/forms.spec.ts']
  for (const [name,before,after] of [...swaps,...kept]) for (const site of sites) {
    write(site,imported+before+'\n')
    const base = commit()
    write(site,imported+after+'\n')
    const head = commit()
    const plan = planned(root,base,head)
    assert.deepEqual([plan.blocked,plan.extra.includes('mutation')],[false,true],name+' in '+site)
  }
})

test('the real world.ts swap and an alias-only edit both select mutation',t => {
  const {root,write,commit} = repository(t)
  const world = 'app/apps/web/src/lib/api/mock/world.ts'
  const text = "import { sessions as a } from './fixtures/sessions'\nimport { inbox as b } from './fixtures/inbox'\nexport const world = { sessions: structuredClone(a), inbox: structuredClone(b) }\n"
  write(listPath,'')
  write(world,text)
  const base = commit()
  write(world,text.replace('structuredClone(a), inbox: structuredClone(b)','structuredClone(b), inbox: structuredClone(a)'))
  const swapped = commit()
  write(world,text.replaceAll(' as a',' as first').replace('structuredClone(a)','structuredClone(first)'))
  const aliased = commit()
  for (const [from,to] of [[base,swapped],[swapped,aliased]]) assert.ok(planned(root,from,to).extra.includes('mutation'))
})

test('a production module that imports fixtures selects mutation only through the trusted list',t => {
  const {root,write,commit} = repository(t)
  const screen = 'app/apps/web/src/components/table.tsx'
  write(listPath,'')
  write(screen,'export const v = 1\n')
  const before = commit()
  write(screen,"import { fixtures } from '../lib/api/mock/fixtures/shapes'\nexport const v = fixtures.circle\n")
  const unlisted = commit()
  assert.deepEqual(planned(root,before,unlisted).extra,['focused','pair'])
  write(listPath,screen+'\n')
  const listed = commit()
  const plan = planned(root,unlisted,listed)
  assert.deepEqual([plan.blocked,plan.extra],[false,['focused','pair','property','mutation','model']])
  write(screen,"import { fixtures } from '../lib/api/mock/fixtures/shapes'\nexport const v = fixtures.square\n")
  assert.ok(planned(root,listed,commit()).extra.includes('mutation'))
})

test('every target of the property mutation registry selects the mutation check',() => {
  const script = readFileSync(new URL('../verify-property-mutations.sh',import.meta.url),'utf8')
  const values = Object.fromEntries([...script.matchAll(/^(\w+)=([\w./-]+)$/gm)].map(([,name,value]) => [name,value]))
  const targets = [...new Set([...script.matchAll(/^mutation M\d+ "([^"]+)"/gm)].map(([,target]) => target.replace(/\$(\w+)/g,(_,name) => values[name])))]
  assert.ok(targets.length>=10)
  const listed = readFileSync(new URL('fixture-sensitive-paths.txt',import.meta.url),'utf8').split('\n').filter(Boolean)
  const fixtures = {paths:new Set(listed),sha256:''}
  for (const path of targets) {
    const plan = planQa({changes:[{path,status:'M',oldMode:'100644',newMode:'100644'}],fixtures})
    assert.deepEqual([plan.blocked,plan.extra.includes('mutation')],[false,true],path)
  }
  assert.ok(listed.includes('experiments/desk-gpui/crates/desk-gpui/src/gallery/registry.rs'))
})

test('a branch whose name looks like an option is still a commit',t => {
  const {root,git,write,commit} = repository(t)
  write('README.md','a\n')
  const base = commit()
  write('README.md','b\n')
  commit()
  git('update-ref','refs/heads/-odd','HEAD')
  assert.deepEqual(gitChanges(base,'-odd',root).map(({path}) => path),['README.md'])
})

test('a missing git record stops the plan instead of shortening it',t => {
  const {root,git,write,commit} = repository(t)
  write('rows/a.rs','fn a() {}\n')
  const base = commit()
  write('rows/a.rs','fn b() {}\n')
  const head = commit()
  assert.equal(gitChanges(base,head,root).length,1)
  const tree = git('rev-parse','HEAD:rows')
  rmSync(join(root,'.git/objects',tree.slice(0,2),tree.slice(2)))
  assert.throws(() => gitChanges(base,head,root),/unable to read|bad tree|not a tree|could not read/i)
})
