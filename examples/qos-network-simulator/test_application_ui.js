/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
'use strict';
const assert=require('node:assert/strict');
const {chromium}=require(process.env.PLAYWRIGHT_MODULE||'/tmp/pullpiri-browser-test/node_modules/playwright');
const {createServer}=require('./server');
const traffic={time:1,duration:300,speed:120,total:1150,remaining:1149,progress:.001,
  progressAvailable:true,capacity:75,network:'5G',bars:5,ad:3,realtime:5,ivi:30,
  throughput:38,finished:false,distance:9.9};
const state={runId:'fixture',runtimeVersion:'qos-levels-v1',mode:'pullpiri',status:'running',
  qos:{...traffic},original:{...traffic},trace:[],
  network:{error:null,radio:{technology:'5G',bars:5},wireless:{qos_configured_mbps:75,original_configured_mbps:75}},
  qosPolicy:{budgetMbps:100,verified:true,allocations:[
    {destinationPort:23101,kernelRateMbps:3,allocatedMbps:3},
    {destinationPort:23103,kernelRateMbps:5,allocatedMbps:5},
    {destinationPort:23102,kernelRateMbps:2,allocatedMbps:2}]},
  flowComparison:['original','qos'].flatMap(branch=>[
    {branch,stream:'ad',throughputMbps:3,receivedBytes:3000000,averageMbps:2.5},
    {branch,stream:'realtime',throughputMbps:5,receivedBytes:5000000,averageMbps:4.5},
    {branch,stream:'ivi',throughputMbps:30,receivedBytes:30000000,averageMbps:29}]),
  podMonitoring:{pods:[],tcpSourceCount:6}};
(async()=>{
  const server=createServer({state:()=>state,tick:async()=>{},emit:()=>{}},{intervalMs:60000,podsEnabled:false});
  await new Promise(r=>server.listen(0,'127.0.0.1',r));
  const browser=await chromium.launch({executablePath:'/usr/bin/google-chrome',args:['--no-sandbox']});
  const page=await browser.newPage();const errors=[];page.on('pageerror',e=>errors.push(e.message));
  try{
    await page.goto(`http://127.0.0.1:${server.address().port}`);
    await page.waitForSelector('#applicationMonitor');
    assert.equal(await page.locator('#policy,#prediction,#share,#interface,#chart').count(),0);
    assert.equal(await page.locator('#applicationMonitor small').count(),0);
    for(const width of [1920,1280,600]){
      await page.setViewportSize({width,height:1080});
      assert.equal(await page.locator('.reconcile-scene').isVisible(),true);
      // CONFIG에 있는 무선 안내는 중복 표시하지 않고 목표와 실측 설명은 패널 안에 온전히 남겨야 한다.
      assert.equal(await page.locator('#syncCount').isVisible(),false);
      assert.equal(await page.locator('#visualCaption').textContent(),'');
      // With no caption or error the bottom row is hidden (no empty strip); any text that appears must fit inside the panel.
      assert.ok(await page.locator('#visualCaption').evaluate(element=>{
        const row=element.closest('.reconcile-bottom');
        if(!element.textContent)return getComputedStyle(row).display==='none';
        const bounds=element.getBoundingClientRect(),panel=element.closest('.reconcile-scene').getBoundingClientRect();
        return bounds.top>=panel.top&&bounds.bottom<=panel.bottom&&bounds.left>=panel.left&&bounds.right<=panel.right;
      }),'Empty caption row is hidden; non-empty caption is not clipped by the panel');
      assert.ok(await page.locator('.reconcile-body').evaluate(e=>e.scrollHeight<=e.clientHeight+1)||width<1000,'QoS settings graph has no scrollbar at desktop widths');
      assert.equal(await page.locator('#applicationMonitor tbody tr').count(),4);
      assert.equal(await page.locator('#applicationMonitor .bandwidth-groups th').count(),3);
      assert.match(await page.locator('#applicationMonitor .bandwidth-groups').innerText(),/Original · No QoS.*Pullpiri · QoS enabled/s);
      assert.notEqual(await page.locator('#applicationMonitor tbody tr').first().locator('td').nth(2).evaluate(e=>getComputedStyle(e).backgroundColor),
        await page.locator('#applicationMonitor tbody tr').first().locator('td').nth(4).evaluate(e=>getComputedStyle(e).backgroundColor));
      for(const prefix of ['', 'original-']){
        assert.match(await page.locator(`#${prefix}cluster`).innerText(),/EmergncyLocation.*VideoPhone.*VideoStream/s);
        assert.equal(await page.locator(`#${prefix}realtime`).textContent(),'5.0 Mbps');
        assert.equal(await page.locator(`#${prefix}downloaded-realtime`).textContent(),'5.00 MB');
        const stats=page.locator(`#${prefix}map`).locator('..').locator('.service-downloads');
        assert.equal(await stats.locator('.progress,canvas').count(),0);
        assert.ok(await stats.evaluate(el=>{
          const outer=el.getBoundingClientRect();
          return [...el.querySelectorAll('.stat')].every(row=>{
            const label=row.querySelector('small').getBoundingClientRect();
            const value=row.querySelector('strong').getBoundingClientRect();
            return Math.abs((label.top+label.bottom)/2-(value.top+value.bottom)/2)<2&&
              label.left>=outer.left&&value.right<=outer.right&&value.bottom<=outer.bottom;
          });
        }),'Each application total fits on one line without clipping');
        assert.doesNotMatch(await page.locator(`#${prefix}map`).locator('..').innerText(),/HD map download|Remaining data/);
      }
      assert.equal(await page.locator('.allocation-legend').count(),2);
      assert.match(await page.locator('.allocation-legend').last().innerText(),/VideoPhone/);
      assert.match(await page.locator('#desiredValue').textContent(),/EmergncyLocation.*VideoPhone.*VideoStream/);
      assert.match(await page.locator('#actualValue').textContent(),/EmergncyLocation 3.0.*VideoPhone 5.0.*VideoStream 30.0/);
      assert.ok(await page.locator('#applicationMonitor td').first().evaluate(e=>parseFloat(getComputedStyle(e).fontSize)<=12));
      assert.doesNotMatch(await page.locator('#applicationMonitor').innerText(),/Emergency|Realtime|BestEffort|[가-힣]/);
    }
    await page.evaluate(value=>{value.status='paused';acceptState(value);},state);
    assert.match(await page.locator('#actualValue').textContent(),/EmergncyLocation 3.0.*VideoPhone 5.0/);
    assert.equal(await page.locator('#realtime').textContent(),'5.0 Mbps');
    assert.equal(await page.locator('#downloaded-realtime').textContent(),'5.00 MB');
    assert.equal(await page.locator('#applicationMonitor [data-stream="realtime"] td').nth(4).textContent(),'5.0 Mbps');
    assert.equal(await page.locator('#applicationMonitor [data-stream="realtime"] td').nth(3).textContent(),'4.5 Mbps');
    assert.equal(await page.locator('#applicationMonitor [data-stream="realtime"] td').nth(5).textContent(),'4.5 Mbps');
    assert.match(await page.locator('#desiredValue').textContent(),/EmergncyLocation 3.0.*VideoPhone 5.0.*VideoStream 2.0/);
    await page.evaluate(value=>{value.status='running';delete value.qos.realtime;delete value.original.realtime;acceptState(value);},state);
    assert.equal(await page.locator('#realtime').textContent(),'5.0 Mbps','Flow telemetry repairs an old bridge missing realtime');
    assert.match(await page.locator('#actualValue').textContent(),/VideoPhone 5.0/);
    await page.evaluate(value=>{value.status='idle';acceptState(value);},state);
    await page.locator('#configButton').click();
    assert.equal(await page.locator('#configDialog').isVisible(),true);
    assert.equal(await page.locator('#configDialog fieldset').count(),4);
    assert.equal(await page.locator('#configDialog select').count(),17);
    assert.equal(await page.locator('#config-direction').isVisible(),true,'Direction selector must be visible in CONFIG');
    await page.locator('#config-direction').selectOption('upload');
    assert.equal(await page.locator('#config-adname').inputValue(),'EmergencyEvent','Upload renames default Model names');
    assert.match(await page.locator('.config-app-card.deadline:not(.config-gen-card)').textContent(),/Upload \(MB\)/);
    await page.locator('#config-direction').selectOption('download');
    assert.equal(await page.locator('#config-adname').inputValue(),'EmergncyLocation','Download restores default Model names');
    assert.deepEqual(await page.locator('.config-coverage select').evaluateAll(nodes=>nodes.map(n=>n.value)),['4G','5G','4G','5G']);
    for(let i=0;i<4;i++)await page.locator('#config-coverage'+i).selectOption('4G');
    assert.equal(await page.locator('#configDialog input[type="checkbox"]').count(),12);
    assert.equal(await page.locator('#config-adrequired').inputValue(),'7');
    assert.equal(await page.locator('#config-realtimerequired').inputValue(),'15');
    assert.equal(await page.locator('#config-deadlinelevel').inputValue(),'Deadline');
    assert.equal(await page.locator('#config-deadlinedownload').inputValue(),'500');
    for(const viewport of [{width:1920,height:1080},{width:1280,height:720},{width:1024,height:768}]){
      await page.setViewportSize(viewport);
      assert.ok(await page.locator('#configDialog').evaluate(dialog=>{
        const bounds=dialog.getBoundingClientRect();
        const cards=[...dialog.querySelectorAll('.config-app-card:not(.config-gen-card)')].map(e=>e.getBoundingClientRect());
        // Full desktop height fits without scrolling; smaller windows scroll vertically inside the dialog, never sideways.
        const tall=window.innerHeight>=1000;
        return cards.length===4&&cards.every(r=>Math.abs(r.top-cards[0].top)<2&&r.left>=bounds.left&&r.right<=bounds.right)&&
          (!tall||dialog.scrollHeight<=dialog.clientHeight+2)&&dialog.scrollWidth<=dialog.clientWidth+2;
      }),'CONFIG cards stay in one row without sideways scrolling; no scrolling at full desktop height');
    }
    await page.locator('#config-deadlineenabled').uncheck();
    assert.equal(await page.locator('#config-iviminimum').isDisabled(),true);
    await page.locator('#config-iviminEnabled').check();
    await page.locator('#config-iviminimum').fill('4');
    await page.locator('#config-ivirequired').fill('20');
    await page.locator('#config-ividownload').fill('7');
    await page.locator('#config-adlevel').selectOption('BestEffort');
    await page.locator('#config-realtimelevel').selectOption('BestEffort');
    await page.locator('#config-ivilevel').selectOption('Emergency');
    await page.locator('#configDialog button').filter({hasText:'Save'}).click();
    assert.equal(await page.evaluate(()=>window.simulatorConfig.applications[2].requiredMbps),20);
    assert.equal(await page.evaluate(()=>window.simulatorConfig.applications[2].downloadMB),7);
    assert.equal(await page.evaluate(()=>window.simulatorConfig.applications[2].minBandwidthMbps),4);
    assert.deepEqual(await page.evaluate(()=>window.simulatorConfig.applications.map(a=>a.qosLevel)),['BestEffort','BestEffort','Emergency','Deadline']);
    assert.equal(await page.evaluate(()=>window.simulatorConfig.applications[3].enabled),false);
    assert.deepEqual(await page.evaluate(()=>window.simulatorConfig.wirelessCoverage),['4G','4G','4G','4G']);
    await page.locator('#configButton').click();
    assert.equal(await page.locator('#config-ivilevel').inputValue(),'Emergency');
    assert.deepEqual(await page.locator('.config-coverage select').evaluateAll(nodes=>nodes.map(n=>n.value)),['4G','4G','4G','4G']);
    assert.equal(await page.locator('#config-iviminEnabled').isChecked(),true);
    assert.equal(await page.locator('#config-iviminimum').inputValue(),'4');
    for(const width of [1920,1280,600,390]){
      await page.setViewportSize({width,height:900});
      assert.ok(await page.locator('#configDialog').evaluate(e=>e.scrollWidth<=e.clientWidth+2),'CONFIG has no horizontal overflow');
      assert.equal(await page.locator('#config-ivilevel').isVisible(),true);
      assert.equal(await page.locator('.config-coverage select').count(),4);
    }
    for(let i=0;i<4;i++)await page.locator('#config-coverage'+i).selectOption('5G');
    await page.locator('#config-iviminEnabled').uncheck();
    await page.locator('#configDialog button').filter({hasText:'Save'}).click();
    assert.deepEqual(await page.evaluate(()=>window.simulatorConfig.wirelessCoverage),['5G','5G','5G','5G']);
    assert.equal(await page.evaluate(()=>Object.hasOwn(window.simulatorConfig.applications[2],'minBandwidthMbps')),false);
    await page.locator('#configButton').click();
    assert.deepEqual(await page.locator('.config-coverage select').evaluateAll(nodes=>nodes.map(n=>n.value)),['5G','5G','5G','5G']);
    await page.locator('#config-coverage0').selectOption('4G');
    await page.locator('#config-iviminEnabled').check();
    await page.locator('#config-iviminimum').fill('21');
    await page.locator('#configDialog button').filter({hasText:'Save'}).click();
    assert.equal(await page.locator('#configDialog').isVisible(),true,'Min greater than source demand is rejected');
    await page.locator('#configDialog button').filter({hasText:'Cancel'}).click();
    assert.deepEqual(await page.evaluate(()=>window.simulatorConfig.wirelessCoverage),['5G','5G','5G','5G'],'Cancel preserves saved coverage');
    assert.equal(await page.locator('#speed').isVisible(),false);
    assert.equal(await page.locator('#nodes').isVisible(),false);
    assert.deepEqual(errors,[]);
    await page.locator('#configButton').click();
    await page.locator('#config-deadlineenabled').check();
    await page.locator('#config-deadlinedownload').fill('0');
    const dialog=page.waitForEvent('dialog');
    const save=page.locator('#configDialog button').filter({hasText:'Save'}).click();
    const alert=await dialog;assert.match(alert.message(),/Download/);await alert.accept();await save;
    assert.equal(await page.locator('#configDialog').isVisible(),true);
    await page.locator('#configDialog button').filter({hasText:'Cancel'}).click();
    console.log('PASS: four applications, Deploy selection, Deadline default/validation popup, responsive CONFIG and pause');
  }finally{await browser.close();server.closeAllConnections();await new Promise(r=>server.close(r));}
})().catch(e=>{console.error(e);process.exitCode=1;});