const path=require('node:path')
process.env.R=path.resolve(__dirname,'../../../../..')
process.env.F=path.resolve(__dirname,'../..')
const fs=require('fs'),{chromium}=require(process.env.R+'/app/apps/web/node_modules/@playwright/test')
const devices={Android:[360,740],iOS:[390,844],Web:[1280,800],Mac:[1440,900]}
const read=n=>fs.readFileSync(n,'utf8'), write=(n,t)=>fs.writeFileSync(n,t)
const req='PR #918에서 병합을 막는 문제를 찾아줘.'
function homeURL(d,s,t='dark',zoom=false){
const url=require('node:url').pathToFileURL(path.join(__dirname,'home.html'))
url.search=new URLSearchParams({d,s,t,...(zoom?{zoom:'1'}:{})})
return url
}
async function page(b,[width,height],html){
let p=await b.newPage({offline:true,viewport:{width,height}});p.on('pageerror',e=>{console.error('pageError',e.message);process.exitCode=1});p.setDefaultTimeout(2500);if(html instanceof URL)await p.goto(html.href);else await p.setContent(html);await p.evaluate(()=>document.fonts.ready);return p}
async function snap(p,n){await p.waitForTimeout(130);await p.screenshot({path:n+'.png',animations:'disabled'})}
const list=async p=>console.log(await p.evaluate(()=>[document.body.innerText.slice(0,610),Array.from(document.querySelectorAll('button,textarea')).filter(b=>b.clientWidth).map(b=>[b.dataset.id||b.dataset.path||b.dataset.act||b.dataset.k||b.id,b.getAttribute('aria-label')||b.innerText.slice(0,13)].join('/')).join(' ')]))
module.exports={homeURL,devices,read,write,req,page,snap,list,chromium}
