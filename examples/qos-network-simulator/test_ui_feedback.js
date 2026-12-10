/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
'use strict';
const assert=require('node:assert/strict');
const {chromium}=require(process.env.PLAYWRIGHT_MODULE||'/tmp/pullpiri-browser-test/node_modules/playwright');
const {createServer}=require('./server');

const applications=[
  {stream:'ad',name:'EmergncyLocation',requiredMbps:7,qosLevel:'Emergency',downloadMB:0},
  {stream:'realtime',name:'VideoPhone',requiredMbps:15,qosLevel:'Realtime',downloadMB:0},
  {stream:'ivi',name:'VideoStream',requiredMbps:30,qosLevel:'BestEffort',downloadMB:0},
  {stream:'deadline',name:'ADMapDownload',requiredMbps:80,qosLevel:'Deadline',downloadMB:100}
].map(app=>({...app,enabled:true}));
function fixture(status='running',qosBytes=50000000,originalBytes=50000000){
  const traffic=bytes=>({time:status==='finished'?30:10,duration:30,speed:120,total:100,
    remaining:Math.max(0,100-bytes/1e6),progress:bytes/1e8,progressAvailable:true,
    capacity:20,network:'4G',bars:3,ad:7,realtime:13,ivi:0,deadline:0,throughput:20,
    finished:status==='finished',distance:status==='finished'?0:2/3,
    downloadedBytes:{ad:1000000,realtime:2000000,ivi:0,deadline:bytes}});
  return {runId:'feedback-fixture',runtimeVersion:'qos-levels-v1',mode:'pullpiri',status,
    config:{applications,radios:{'4G':{minMbps:20,maxMbps:20,seconds:3},
      '5G':{minMbps:100,maxMbps:100,seconds:3}},speedMinKmh:120,speedMaxKmh:120,speedStepKmh:3,borderKm:1,
      wirelessCoverage:['4G','5G','4G','5G']},
    qos:traffic(qosBytes),original:traffic(originalBytes),trace:[],
    network:{error:null,duration_seconds:30,playback_rate:1,
      radio:{technology:'4G',bars:3},wireless:{qos_configured_mbps:20,original_configured_mbps:20}},
    qosPolicy:{verified:true,budgetMbps:20,allocations:[23101,23103,23102,23104].map((port,index)=>({
      destinationPort:port,allocatedMbps:[7,13,0,0][index]}))},
    deadlineReconciliation:{deadline:{secondsLeft:20,requiredMbps:20,controlMbps:25,
      deliveryEfficiency:.8,atRisk:true}},
    flowComparison:['qos','original'].flatMap(branch=>applications.map(app=>({branch,
      stream:app.stream,throughputMbps:{ad:5,realtime:9,ivi:0,deadline:0}[app.stream],
      averageMbps:1,receivedBytes:app.stream==='deadline'?(branch==='qos'?qosBytes:originalBytes):1000000}))),
    podMonitoring:{pods:[],tcpSourceCount:8}};
}
(async()=>{
  let state=fixture();
  const commands=[];
  const controller={state:()=>state,tick:async()=>{},emit:()=>{},command:async(action,body)=>{
    commands.push({action,body});
    if(action==='reset')state=fixture('idle',0,0);
    if(action==='start')state={...fixture(),config:body.config};
  }};
  const server=createServer(controller,{intervalMs:60000,podsEnabled:false});
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  let browser;
  try{
    browser=await chromium.launch({executablePath:'/usr/bin/google-chrome',args:['--no-sandbox']});
    const page=await browser.newPage({viewport:{width:1920,height:1080}});
    page.setDefaultTimeout(5000);
    const errors=[];page.on('pageerror',error=>errors.push(error.message));
    await page.goto(`http://127.0.0.1:${server.address().port}`);
    await page.waitForSelector('#applicationMonitor');
    // The current UI intentionally replaces legacy predictions with measured rows.
    assert.equal(await page.locator('#prediction,#policy,#share,#interface,#chart').count(),0);
    assert.equal(await page.locator('#applicationMonitor tbody tr').count(),4);
    const emergency=page.locator('#applicationMonitor tr[data-stream="ad"]');
    assert.equal(await emergency.locator('td').nth(4).textContent(),'5.0 Mbps');
    assert.equal(await emergency.locator('td').nth(6).textContent(),'7.0 Mbps');
    assert.equal(await page.locator('#visualCaption').textContent(),'');
    assert.match(await page.locator('#transportNote').textContent(),/test payload.*not real application files/);
    for(const prefix of ['','original-']){
      assert.match(await page.locator(`#${prefix}network`).textContent(),/capacity 20 Mbps/);
      assert.equal(await page.locator(`#${prefix}mapWarning`).isVisible(),false);
    }
    for(const [qos,original] of [[50,50],[100,50],[50,100],[100,100]]){
      await page.evaluate(value=>acceptState(value),fixture('finished',qos*1e6,original*1e6));
      for(const [prefix,bytes] of [['',qos],['original-',original]]){
        assert.match(await page.locator(`#${prefix}downloaded-deadline`).textContent(),
          bytes===100?/100.00 MB \/ 100 MB · Complete/:/50.00 MB \/ 100 MB · At risk/);
        assert.equal(await page.locator(`#${prefix}mapWarning`).isVisible(),false);
        assert.equal(await page.locator(`#${prefix}distance`).textContent(),'Border in 0.00 km · ETA 00:00');
      }
      assert.equal(await page.locator('#status').textContent(),'Arrived · Run ended');
    }
    const unavailable=fixture();unavailable.network.error='Receiver counters stale';
    await page.evaluate(value=>acceptState(value),unavailable);
    assert.equal(await emergency.locator('td').nth(4).textContent(),'Not observed');
    assert.equal(await page.locator('#syncBadge').textContent(),'QOS ERROR');
    assert.equal(await page.locator('#visualCaption').textContent(),'Receiver counters stale');
    // Exercise the real CONFIG/Start path, not the hidden legacy MAP-size input.
    state=fixture('idle',0,0);
    await page.evaluate(value=>acceptState(value),state);
    await page.locator('#configButton').click();
    for(const radio of ['4G','5G'])
      assert.equal(await page.locator(`.config-radio-cards section:has(h3:text-is("${radio}")) #config-${radio}perPercent`).inputValue(),'3');
    assert.equal(await page.locator('.config-radios').getByText(/BLER|netem/).count(),0);
    await page.locator('#config-4GperPercent').fill('7.5');
    await page.locator('#config-5GperPercent').fill('1.5');
    assert.doesNotMatch(await page.locator('#configDialog .config-applications > .config-help').innerText(),/기한 목표형|기한내에 완료를 보장하지 않습니다|Completion by the deadline is not guaranteed/);
    assert.match(await page.locator('#config-deadlinelevel option:checked').textContent(),/Load balancing/);
    assert.equal(await page.locator('#config-deadlinelevel').inputValue(),'Deadline');
    await page.locator('#config-deadlinedownload').fill('7');
    await page.getByRole('button',{name:'Save settings',exact:true}).click();
    await page.locator('#start').click();
    await page.waitForFunction(()=>!backendCommand.busy&&backendState.status==='running');
    assert.equal(commands.at(-1).body.config.applications[3].downloadMB,7);
    assert.equal(commands.at(-1).body.config.radios['4G'].perPercent,7.5);
    assert.equal(commands.at(-1).body.config.radios['5G'].perPercent,1.5);
    assert.equal(await page.locator('#configButton').isDisabled(),true);
    await page.reload();await page.waitForSelector('#applicationMonitor');
    assert.equal(await page.evaluate(()=>window.simulatorConfig.applications[3].downloadMB),7);
    assert.equal(await page.evaluate(()=>window.simulatorConfig.radios['4G'].perPercent),7.5);
    await page.locator('#reset').click();
    await page.waitForFunction(()=>!backendCommand.busy&&backendState.status==='idle');
    assert.equal(await page.locator('#configButton').isEnabled(),true);
    assert.deepEqual(errors,[]);
    console.log('PASS: current four-Model UI, target vs RX, independent Deadline completion/risk, counter errors, CONFIG/Start/reload/Reset and CONFIG disclaimer removal');
  }finally{
    if(browser)await browser.close();
    server.closeAllConnections();
    await new Promise(resolve=>server.close(resolve));
  }
})().catch(error=>{console.error(error);process.exitCode=1;});