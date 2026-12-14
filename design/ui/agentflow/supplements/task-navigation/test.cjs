'use strict';
const fs=require('node:fs');
const path=require('node:path');
const {pathToFileURL}=require('node:url');
const {chromium}=require(require.resolve('@playwright/test',{paths:[path.resolve('app/apps/web'),process.cwd(),__dirname]}));
const assert=require('node:assert/strict');
const file=pathToFileURL(path.join(__dirname,'index.html')).href;
const sha256=require('node:crypto').createHash('sha256').update(fs.readFileSync(path.join(__dirname,'index.html'))).digest('hex');
(async()=>{
 const browser=await chromium.launch({headless:true});
 const results={sha256,browser:browser.version(),date:new Date().toISOString(),platform:process.platform,fixture:'offline synthetic tasks',scenarios:[],errors:[]};
 const dest=fs.mkdtempSync(path.join(require('node:os').tmpdir(),'agentflow-wire-'));
 console.log(dest);
 const save=()=>fs.writeFileSync(path.join(dest,'results.json'),JSON.stringify(results,null,2));
 try{
 for(const [width,height] of [[1280,800],[390,844]]){
 for(const theme of ['dark','light']){
 const page=await browser.newPage({viewport:{width,height},locale:'ko-KR',deviceScaleFactor:1,offline:true});
 const tag=width+'-'+theme,wide=width>760;
 page.setDefaultTimeout(7000);
 const step={tag,width,height,theme,checks:[],trials:[],screens:[]};results.scenarios.push(step);
 page.on('pageerror',err=>results.errors.push(String(err)));
 await page.route(/^https?:/,route=>{results.errors.push('external request blocked');return route.abort()});
 await page.addInitScript(()=>{
 window.wireLog=[];
 for(const type of ['click','keydown','input'])document.addEventListener(type,e=>{
 window.wireLog.push({type,key:e.key,field:e.target.id||e.target.closest('button')?.className,id:e.target.closest('[data-id]')?.dataset.id,at:performance.now()});
 },true);
 });
 await page.goto(file);
 const L=s=>page.locator(s),C=s=>L(s).click(),P=k=>page.keyboard.press(k),R=(id,c='name')=>'.task[data-id="'+id+'"] .'+c;
 const tick=()=>page.evaluate(()=>new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r))));
 const snap=async name=>{await tick();const p=tag+'-'+name+'.png';await page.screenshot({path:path.join(dest,p)});step.screens.push(p)};
 const check=(label,v)=>{step.checks.push({label,pass:!!v});assert.ok(v,label)};
 const opened=async id=>await L('#drawer').isVisible()&&await L('#drawer').getAttribute('data-id')===id&&await L('#detailTitle').isVisible();
 const focus=s=>L(s).evaluate(el=>document.activeElement===el);
 const scroll=()=>L('#rows').evaluate(el=>el.scrollTop);
 const withinWidth=async()=>page.evaluate(()=>['body','.bar','#work','#list','#tools','#cards','#drawer','.task','.name','.open'].every(s=>Array.from(document.querySelectorAll(s)).every(el=>el.clientWidth===0||el.scrollWidth<=el.clientWidth+1)));
 const selectPreset=async id=>{await C('#guide');await C('#'+id);await tick()};
 if(theme==='light')await C('#theme');
 check('initial count',await L('.task').count()===120&&await L('#projects button').count()===24);
 check('initial fit',await withinWidth());await snap('list');
 await C('#old');await selectPreset('presetOpen');
 await C(R('047'));check('old title inactive',await L('#drawer').isHidden());
 await C(R('047','open'));check('old number opens',await opened('047'));
 if(wide){
 await C('#handle');await C(R('047','open'));check('old top close reproduces stale selection',await L('#drawer').isHidden());
 await snap('old-reopen');await C(R('047','open'));check('old second click opens',await opened('047'));
 }
 await C('#close');await C(R('047','open'));check('old X works',await opened('047'));await C('#close');
 await C('#next');await selectPreset('presetOpen');
 for(const method of wide?['#handle','#close','Escape']:['#close','Escape']){
 const before=await scroll();await C(R('047'));check('title opens '+method,await opened('047'));
 check('detail fits '+method,await withinWidth());
 if(method==='Escape')await P('Escape');else await C(method);
 await tick();check('return '+method,await L('#drawer').isHidden()&&await focus(R('047'))&&Math.abs((await scroll())-before)<1);
 await C(R('047'));check('first click reopens '+method,await opened('047'));await C('#close');
 }
 await C(R('047','open'));await P('Escape');check('number focus',await focus(R('047','open')));
 await P('/');check('slash focus',await focus('#q'));
 await L('#q').fill('로그인 화면 검토');await L('#filter').selectOption({label:'승인 대기'});
 check('duplicate titles',await L('.task').count()===2);
 await L('#q').press('Enter');check('ambiguous Enter',await L('#drawer').isHidden()&&await focus(R('047')));await P('ArrowDown');check('keyboard selection',await focus(R('107')));await P('Enter');check('correct target',await opened('107')&&await L('#info').innerText().then(t=>t.includes('#907')));
 await snap('duplicate');await C('#qa');await P('Escape');
 check('focus and filters',await focus(R('107'))&&await L('#filter').inputValue()==='승인 대기'&&await L('#q').inputValue()==='로그인 화면 검토');
 await C('#clear');await L('#filter').selectOption('');
 for(const size of [119,120,121]){
 await C('#guide');await L('#size').selectOption(String(size));await C('#dismiss');
 for(let i=0;i<3;i++){
 const count=await L('.task').count();
 await page.evaluate(()=>window.wireLog=[]);await P('/');
 const started=await page.evaluate(()=>performance.now());
 await L('#q').fill('검토');await tick();
 const rendered=await L('.task').count(),settled=await page.evaluate(()=>performance.now());
 const t=L(R('107'));await t.evaluate(el=>el.scrollIntoView({block:'center'}));await tick();
 const top=await scroll();await t.click();const right=await opened('107');
 await P('Escape');await tick();
 const back=await scroll(),events=await page.evaluate(()=>window.wireLog);
 const trial={size,iteration:i+1,count,rendered,top,back,right,focus:await focus(R('107')),query:await L('#q').inputValue(),fillToTwoFramesIncludingDriverMs:settled-started,events};
 step.trials.push(trial);
 check('search scroll '+size+'-'+i,count===size&&top>0&&Math.abs(back-top)<1&&right&&trial.focus&&trial.query==='검토');
 await C('#clear');
 }
 }
 await L('#q').fill('없음');check('empty',await L('#empty').isVisible());await C('#resetSearch');
 await L('#q').fill('PR #847');check('PR lookup',await L('.task').count()===1&&await L(R('047')).isVisible());
 await L('#q').press('Enter');check('keyboard open',await opened('047'));await P('Escape');
 async function project(name){if(!wide)await C('#menu');await C('[data-project="'+name+'"]')}
 await project('atlas-web');check('project isolated',await L('#q').inputValue()==='');
 await project('atlas-api');check('project restore',await L('#q').inputValue()==='PR #847');
 await selectPreset('presetFail');check('missing',await L('#retry').isVisible());await snap('failure');
 await C('#retry');check('retry same id',await opened('047'));await C('#close');

 const iTaskTerm=(pass,last)=>pass===1?last:'run: '+last;
 const scale=async mode=>{await L('#scale').selectOption(mode);await tick()};
 const jump=async type=>{await C('#'+type);await tick()};
 const records=async()=>page.evaluate(()=>[...document.querySelectorAll('.task')].map(t=>t.dataset.id));
 const scrollTo=async id=>{await L(R(id)).evaluate(e=>e.closest('.task').scrollIntoView({block:'center'}));await tick()};
 step.scaleRuns=[];
 for(const mode of ['normal','large']){
 const large=mode==='large',issueN=large?1000:170,prN=large?1000:70,taskN=large?1000:120;
 await scale(mode);await jump('tasks');
 check('task size '+mode,await L('.task').count()===taskN);
 const last=String(taskN);await scrollTo(last);const pos=await scroll();
 await C(R(last));check('task end '+mode,await opened(last)&&!(await L('#detailTitle').innerText()).includes('undefined'));
 await P('Escape');await tick();check('task end restore '+mode,await focus(R(last))&&Math.abs(pos-(await scroll()))<1);
 for(let pass=0;pass<3;pass++){
 await L('#q').fill('');await page.evaluate(()=>window.wireLog=[]);const t0=await page.evaluate(()=>performance.now());await L('#q').fill(iTaskTerm(pass,last));await tick();
 const ms=await page.evaluate(()=>performance.now())-t0;
 check('task exact '+mode+' '+pass,await L('.task').count()===1&&await L(R(last)).isVisible());
 await P('Enter');check('task keyboard '+mode+' '+pass,await opened(last));await P('Escape');
 step.scaleRuns.push({mode,type:'tasks',pass,ms,count:taskN,events:await page.evaluate(()=>window.wireLog)});
 }
 await C('#clear');await C('#old');await jump('issues');
 const firstIssue=String(2000+issueN),firstPr=String(4000+prN);
 const baseline=await page.evaluate(()=>{const box=document.querySelector('#rows').getBoundingClientRect();return {height:box.height,issueOffset:document.querySelector('[data-type="issues"]').getBoundingClientRect().top-box.top,rendered:document.querySelectorAll('.task').length}});
 check('old returned rows '+mode,baseline.rendered===issueN+prN);
 await L('#q').fill('#2001');await tick();
 check('old PR unaffected '+mode,await L('.task').count()===prN+1&&await L(R('2001')).isVisible());
 step.scaleRuns.push({mode,type:'old',...baseline,filteredRows:await L('.task').count()});
 if(theme==='dark')await snap(large?'old-issue-search':'normal-old-search');
 await C('#clear');await C('#next');
 for(const [type,n,base,other] of [['issues',issueN,2000,'prs'],['prs',prN,4000,'issues']]){
 await jump(type);if(await L('#clear').isVisible())await C('#clear');
 const expected=Array.from({length:n},(_,i)=>String(base+n-i)),actual=[];
 let pages=0,peak=0;
 do{
 const ids=await records();actual.push(...ids);pages++;peak=Math.max(peak,ids.length);
 if(await L('#forwardPage').isDisabled()||pages>21)break;
 await C('#forwardPage');
 }while(true);
 check('all pages '+type+mode,JSON.stringify(actual)===JSON.stringify(expected)&&peak<=50&&pages===Math.ceil(n/50));
 const last=String(base+1);await scrollTo(last);
 const y=await scroll();await C(R(last));check('final page '+type+mode,await opened(last));
 await P('Escape');await tick();
 check('final page back '+type+mode,await focus(R(last))&&Math.abs(y-await scroll())<1);
 await jump(other);await jump(type);
 check('tab retention '+type+mode,await L('#pageNumber').innerText()===pages+' / '+pages&&Math.abs(y-await scroll())<1);
 if(large&&theme==='dark')await snap(type+'-end');
 const times=[];
 for(let i=0;i<3;i++){
 await L('#q').fill('');await page.evaluate(()=>window.wireLog=[]);
 const start=await page.evaluate(()=>performance.now());await L('#q').fill('#'+last);await tick();
 const ms=await page.evaluate(()=>performance.now())-start;
 check('exact '+type+mode+i,JSON.stringify(await records())===JSON.stringify([last]));
 if(i===0&&theme==='dark'&&type==='issues')await snap(mode+'-new-search');
 await P('Enter');check('correct '+type+mode+i,await opened(last)&&await L('#info').innerText().then(t=>t.includes((type==='issues'?'이슈':'PR')+' #'+last)));
 await P('Escape');check('restore '+type+mode+i,await focus(R(last))&&(await L('#q').inputValue())==='#'+last);
 await C(R(last));check('same again '+type+mode+i,await opened(last));await C('#close');
 times.push({ms,events:await page.evaluate(()=>window.wireLog)});
 }
 step.scaleRuns.push({mode,type,n,pages,peak,unique:new Set(actual).size,times,scroll:y});
 await L('#q').fill('로그인 화면 검토');check('ambiguity '+type+mode,await L('.task').count()===2);
 await P('Enter');check('no autoselect '+type+mode,await L('#drawer').isHidden());await P('ArrowDown');await P('Enter');
 check('second hit '+type+mode,await opened(String(base+2)));
 if(large&&theme==='light')await snap(type+'-detail');
 check('fit '+type+mode,await withinWidth());await P('Escape');await C('#clear');
 await L('#filter').selectOption({index:1});await tick();const ids=await records();check('category '+type+mode,ids.length>0&&ids.every(id=>(+id-base-1)%4===0));
 await C(R(ids[0]));await P('Escape');await jump(other);await jump(type);
 check('restore status '+type+mode,await L('#filter').evaluate(el=>el.selectedIndex===1));
 await L('#filter').selectOption('');await L('#q').fill('#'+(type==='issues'?firstPr:firstIssue));check('isolated '+type+mode,await L('#empty').isVisible());await C('#resetSearch');
 if(large&&type==='issues')await snap('issues');
 if(!large&&theme==='dark')await snap('normal-'+type);
 save();
 }
 }
 await scale('normal');await jump('tasks');
 const preview=await browser.newPage({viewport:{width,height},offline:true});
 await preview.goto(file+'#large');
 check('large link',await preview.locator('#issues').getAttribute('aria-pressed')==='true'&&await preview.locator('#pageNumber').innerText()==='1 / 20');
 await preview.close();

 await C('#guide');await C('#runTests');await L('#checkResult:not(:empty)').waitFor();
 step.builtIn=await L('#checkResult').innerText();check('self-check',!/(^|\n)실패/.test(step.builtIn)&&/^([1-9]\d*) \/ \1 통과/.test(step.builtIn));
 console.log(tag,step.checks.length,step.builtIn.split('\n')[0]);save();await page.close();
 }
 }
 assert.equal(results.errors.length,0);
 }catch(e){results.errors.push(String(e));throw e}
 finally{save();await browser.close()}
})().catch(e=>{console.error(e);process.exitCode=1});
