const {chromium, webkit} = require('playwright');
const fs = require('fs'), assert = require('assert');
(async () => {
  for (const engine of [chromium, webkit]) {
    const browser = await engine.launch({headless:true});
    const page = await browser.newPage();
    let polls = 0, requests = [], failure = false;
    await page.route('**/*', route => {
      const path = new URL(route.request().url()).pathname;
      if (path === '/') return route.fulfill({contentType:'text/html', body:'<!doctype html><title>AI jobs</title>'});
      if (path === '/api/recommend/jobs') {
        requests.push(route.request().postDataJSON()); polls = 0;
        return route.fulfill({status:202,json:{jobId:'owned-job',status:'running'}});
      }
      if (path === '/api/recommend/jobs/owned-job') {
        polls++;
        if (failure) return route.fulfill({status:504,json:{error:'Bounded timeout'}});
        return route.fulfill({json: polls === 1 ? {status:'running',elapsedSeconds:25} : {movies:[{id:'safe-id',kind:requests.at(-1).kind}],reason:'Done'}});
      }
      return route.fulfill({status:404});
    });
    await page.goto('http://test.local/');
    await page.addScriptTag({content:'function t(s){return s} function localizeResponse(x){return x}\n'+fs.readFileSync('/app-static/network.js','utf8')});
    for (const kind of ['movie','show']) {
      const result = await page.evaluate(async kind => {
        const progress = [], c = new AbortController();
        const result = await recommendInBackground({kind,prompt:'test'},c.signal,s => progress.push(s));
        return {result,progress};
      }, kind);
      assert.equal(result.result.movies[0].kind,kind);
      assert.deepEqual(result.progress,[0,25]);
      assert.equal(polls,2);
    }
    failure = true;
    assert.equal(await page.evaluate(() => recommendInBackground({kind:'show'},new AbortController().signal,()=>{}).catch(e=>e.message)), 'Bounded timeout');
    await page.route('**/api/recommend/jobs/owned-job', route => route.fulfill({json:{status:'failed',error:'Readable provider error'}}));
    assert.equal(await page.evaluate(() => recommendInBackground({kind:'show'},new AbortController().signal,()=>{}).catch(e=>e.message)), 'Readable provider error');
    await page.unroute('**/api/recommend/jobs/owned-job');
    failure = false;
    const cancelled = await page.evaluate(async () => {
      const c = new AbortController();
      return recommendInBackground({kind:'movie'},c.signal,()=>setTimeout(()=>c.abort(),50)).catch(e=>e.message);
    });
    assert.equal(cancelled,'Sökningen avbröts.');
    assert.equal(polls,0,'cancel while waiting must not issue another poll');
    const changed = await page.evaluate(async () => {
      const c = new AbortController();
      return recommendInBackground({kind:'movie'},c.signal,()=>sessionEpoch++).catch(e=>e.message);
    });
    assert.equal(changed,'Sessionen har ändrats.');
    console.log(engine.name()+': movie/TV jobs, progress, provider error, cancel and session isolation passed');
    await browser.close();
  }
})().catch(error=>{console.error(error);process.exit(1)});
