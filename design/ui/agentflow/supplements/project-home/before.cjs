const {chromium,page,devices,read,snap}=require('./base.cjs')
;(async()=>{let b=await chromium.launch();try{for(let [d,size] of Object.entries(devices)){
const p=await page(b,size,read('previous.html').replace('window.options||location.search',JSON.stringify('d='+d+'&s=scoped')));await snap(p,d+'-00');console.log(d,await p.locator('.idea').allInnerTexts());await p.close()
}}finally{await b.close()}})()
