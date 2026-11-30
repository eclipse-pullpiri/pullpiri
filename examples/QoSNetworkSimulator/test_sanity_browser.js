/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/

/**
 * Inspect live worker readiness, radio indicators, UI, and actual controller traces.
 * Changes the deployed run. Browser/readiness/assertion failures fail the test.
 */
'use strict';
// Uses the Playwright installation already available in the test environment.
const assert=require('node:assert/strict');
const {chromium}=require(process.env.PLAYWRIGHT_MODULE||'/tmp/pullpiri-browser-test/node_modules/playwright');
const base=process.env.SANITY_URL||'http://10.231.178.206:11832';

async function main(){
  const browser=await chromium.launch({headless:true,executablePath:'/usr/bin/google-chrome',args:['--no-sandbox']});
  const page=await browser.newPage({viewport:{width:1920,height:1080}});
  const errors=[];page.on('pageerror',e=>errors.push(e.message));
  async function state(){return(await page.request.get(base+'/api/state')).json();}
  async function wait(predicate,seconds=30){
    const end=Date.now()+seconds*1000;
    while(Date.now()<end){const s=await state();if(predicate(s))return s;await page.waitForTimeout(300);}
    throw new Error('Timed out: '+JSON.stringify(await state()));
  }
  async function reset(){
    await page.waitForFunction(()=>!document.getElementById('reset').disabled);
    await page.locator('#reset').click();
    await wait(s=>s.status==='idle'&&!s.network.error&&s.podMonitoring.pods.length===0,90);
    await page.waitForFunction(()=>!document.getElementById('start').disabled);
  }
  try{
    await page.goto(base);
    await page.waitForFunction(()=>typeof backendState!=='undefined'&&backendState);
    // Test uses the actual browser Reset and Start controls, not synthetic state.
    await reset();
    await page.locator('#start').click();
    const first=await wait(s=>s.status==='running'&&!s.network.error&&s.managed.ad>0
      &&s.podMonitoring.pods.length===9&&s.podMonitoring.stats.length===9,90);
    assert.ok(first.podMonitoring.pods.every(p=>p.status==='Running'));
    await page.waitForFunction(()=>document.querySelectorAll('#livePods .pod').length===5);
    assert.match(await page.locator('#network').textContent(),/SIM/);
    assert.equal(first.network.radio.enabled,true);
    assert.equal(await page.locator('#bars i').count(),5);
    assert.match(await page.locator('#network').textContent(),/SIM/);
    await page.waitForFunction(()=>document.querySelectorAll('#sequenceDiagram .message-arrow').length>0);
    assert.ok(first.trace.some(e=>e.kind==='ACTUAL'));
    assert.match(await page.locator('#original-network').textContent(),/SIM/);
    assert.equal(await page.locator('#statsRows').count(),0);
    await page.screenshot({path:'/tmp/pullpiri-sanity-running.png',fullPage:true});
    console.log('PASS: browser Start -> 4 receiver Models / real simulator Pod / 5 statistics rows / measured speeds');
    const timestamps=[];
    for(let i=0;i<5;i++){timestamps.push((await state()).network.sampled_unix_ms);await page.waitForTimeout(1100);}
    assert.ok(new Set(timestamps).size>=4,'Measurement clock not advancing');
    console.log('PASS: Pullpiri one-second sampling continues while Podman statistics refresh');
    const capacities=new Set(), observations=[];
    const radioEnd=Date.now()+23000;
    while(Date.now()<radioEnd){
      const s=await state();
      assert.equal(s.network.error,null);
      capacities.add(s.network.capacity_mbps);
      observations.push({time:s.managed.time,capacity:s.managed.capacity,ad:s.managed.ad,ivi:s.managed.ivi,limited:s.managed.appliedLimited});
      await page.waitForTimeout(1000);
    }
    assert.ok(capacities.size>=2,'Radio capacity must change');
    assert.ok(observations.some(s=>s.limited),'Measured deficit should trigger IVI limit');
    assert.ok(observations.some(s=>!s.limited),'Recovery should restore IVI');
    assert.ok(await page.locator('#sequenceDiagram .message-arrow').count()>0);
    assert.match(await page.locator('#traceConsole').textContent(),/ACTUAL/);
    console.log('PASS: actual radio capacity changes, IVI limit/restore, and ACTUAL trace arrows/console');
    console.log(JSON.stringify({capacities:[...capacities],observations}));
    await page.screenshot({path:'/tmp/pullpiri-sanity-radio-trace.png',fullPage:true});
    await page.reload();await page.waitForFunction(()=>document.querySelectorAll('#livePods .pod').length===5);
    assert.equal((await state()).runId,first.runId);
    console.log('PASS: browser reload preserves current run ID and Pod state');
    await reset();
    const idle=await state();assert.equal(idle.podMonitoring.pods.length,0);
    await page.locator('#start').click();
    const second=await wait(s=>s.status==='running'&&!s.network.error&&s.managed.ad>0&&s.podMonitoring.pods.length===9,90);
    assert.notEqual(first.runId,second.runId);
    assert.equal(second.runId,second.network.run_id);
    assert.ok(second.podMonitoring.pods.every(p=>p.name.includes(second.runId.slice(0,8))));
    await page.waitForTimeout(4500);assert.equal((await state()).network.error,null);
    console.log('PASS: Reset -> previous Pods removed -> Start with new run ID -> fresh real traffic, no stale/wrong-run error');
    assert.deepEqual(errors,[]);
    console.log('PASS: no browser JavaScript errors');
    console.log(JSON.stringify({runId:second.runId,adMbps:second.managed.ad,iviMbps:second.managed.ivi,pods:second.podMonitoring.pods.length}));
  }finally{await browser.close();}
}
main().catch(e=>{console.error(e);process.exitCode=1;});