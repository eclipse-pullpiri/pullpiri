/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
'use strict';
const assert=require('node:assert/strict');
const {chromium}=require(process.env.PLAYWRIGHT_MODULE||'/tmp/pullpiri-browser-test/node_modules/playwright');
const {createServer}=require('./server');
let state,commands=[];
const traffic=(remaining,time=30)=>({time,duration:30,speed:120,total:100,remaining,
  progress:1-remaining/100,progressAvailable:true,capacity:20,network:'4G',bars:3,
  ad:10,ivi:3,throughput:13,limited:true,appliedLimited:true,
  reconcilePhase:'qos-measured',convergences:0,cycles:0,iviOverride:false,manualDrifts:0,
  finished:true,mapCompletedAt:remaining===0?time:null,distance:Math.max(0,30-time)*120/3600});
function fixture(a,b,time=30){
  return {runId:'fixture',mode:'pullpiri',status:time===30?'finished':'running',stage:4,events:[],trace:[],
    managed:traffic(a,time),original:traffic(b,time),network:{source:'pullpiri-kernel-qos',time,
      duration_seconds:30,total_bytes:100000000,playback_rate:10,phase:'qos-measured',error:null,
      input:{received_mbps:20,ad_mbps:17,ivi_mbps:3},
      wireless:{managed_configured_mbps:20,original_configured_mbps:20,equal:true},
      policy:{mode:'CONSTRAINED',verified:true,application_budget_mbps:100,requested_ad_mbps:90,
        requested_ivi_mbps:3,ivi_ceil_mbps:3},
      radio:{technology:'4G',bars:3}},podMonitoring:{enabled:true,pods:[],stats:[]}};
}
(async()=>{
  state=fixture(50,50);
  const controller={state:()=>state,tick:async()=>{},emit:()=>{},command:async(action,body)=>{
    commands.push({action,body});
    if(action==='reset'){
      state=fixture(100,100,0);state.status='idle';state.managed.finished=false;state.original.finished=false;
    }
    if(action==='start'){
      state.status='running';state.network.total_bytes=body.totalBytes;
      state.managed.total=state.original.total=body.totalBytes/1e6;
      state.managed.finished=state.original.finished=false;
    }
  }};
  const server=createServer(controller,{intervalMs:60000,podsEnabled:false});
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  const browser=await chromium.launch({executablePath:'/usr/bin/google-chrome',args:['--no-sandbox']});
  const page=await browser.newPage({viewport:{width:1920,height:1080}});
  const errors=[];page.on('pageerror',e=>errors.push(e.message));
  try{
    await page.goto(`http://127.0.0.1:${server.address().port}`);
    await page.waitForFunction(()=>backendState);
    assert.equal(await page.locator('.pod-stats,#statsRows,#statsTime,#traceSource').count(),0);
    assert.doesNotMatch(await page.locator('body').innerText(),/PODMAN STATS|journal · actual internal call log · \d+ sources/);
    if(process.env.QOS_FIXTURE_SCREENSHOTS==='1'){
      await page.evaluate(()=>{
        const banner=document.createElement('div');
        banner.textContent='TCP UI FIXTURE — NOT LIVE WIRELESS MEASUREMENTS';
        banner.style.cssText='position:fixed;top:0;left:0;right:0;z-index:99999;background:#7b2b16;color:white;text-align:center;padding:6px;font:bold 16px sans-serif';
        document.body.append(banner);
      });
      await page.screenshot({path:__dirname+'/.qos-tcp-fixture-border.png',fullPage:true});
      const value=fixture(50,50,15);value.managed.finished=value.original.finished=false;
      await page.evaluate(value=>acceptState(value),value);
      await page.screenshot({path:__dirname+'/.qos-tcp-fixture-running.png',fullPage:true});
    }
    for(const [a,b,expected] of [[50,50,[true,true]],[0,50,[false,true]],[50,0,[true,false]],[0,0,[false,false]]]){
      const value=fixture(a,b);
      await page.evaluate(value=>acceptState(value),value);
      for(const [i,prefix] of ['', 'original-'].entries()){
        assert.equal(await page.locator(`#${prefix}mapWarning`).isVisible(),expected[i]);
        assert.equal(await page.locator(`#${prefix}distance`).textContent(),'Border in 0.00 km · ETA 00:00');
        const endpoint=await page.evaluate(prefix=>{
          const road=document.getElementById(prefix+'road'),car=document.getElementById(prefix+'car');
          const end=road.getPointAtLength(road.getTotalLength()),m=car.transform.baseVal.consolidate().matrix;
          return Math.hypot(m.e-end.x,m.f-end.y);
        },prefix);
        assert.ok(endpoint<.01);
      }
      assert.equal(value.network.error,null,'Map warning is not a QoS error');
    }
    const before=fixture(50,50,29);before.managed.finished=before.original.finished=false;
    await page.evaluate(value=>acceptState(value),before);
    assert.equal(await page.locator('#mapWarning').isVisible(),false);
    assert.equal(await page.locator('#original-mapWarning').isVisible(),false);
    assert.match(await page.locator('#prediction').textContent(),/Received input 20.0.*Wireless capacity 20.*Class output/);
    assert.match(await page.locator('#network').textContent(),/capacity 20 Mbps/);
    assert.match(await page.locator('#original-network').textContent(),/capacity 20 Mbps/);
    assert.match(await page.locator('#visualCaption').textContent(),/never Simulator metadata or MAP progress/);
    assert.match(await page.locator('#transportNote').textContent(),/TCP test payload.*not a real MAP/);
    assert.doesNotMatch(await page.locator('body').textContent(),/UDP|multicast|SHARED HTB/);
    const restored=fixture(0,50,20);
    restored.network.policy={mode:'NORMAL',verified:true,application_budget_mbps:100,
      requested_ad_mbps:64,requested_ivi_mbps:36,ivi_ceil_mbps:36,selection_reason:'HIGH_PRIORITY_DEMAND_IDLE'};
    restored.network.priority_demand={status:'IDLE_CONFIRMED',confirmation_seconds:5,idle_seconds:5.5};
    restored.managed.finished=restored.original.finished=false;
    restored.managed.ad=0;restored.managed.ivi=32;restored.managed.throughput=32;
    await page.evaluate(value=>acceptState(value),restored);
    assert.match(await page.locator('#policy').textContent(),/high-priority demand idle/);
    assert.match(await page.locator('#visualCaption').textContent(),/no high-priority.*empty queue.*36.0 Mbps/);
    const log=fixture(50,50,10);
    const stages=[['NetworkService','NetworkService','request'],['NetworkService','NetworkQoS','request'],
      ['NetworkQoS','NetworkPolicyExecutor','request'],['NetworkPolicyExecutor','NetworkQoS','return'],
      ['NetworkQoS','NetworkService','return'],['NetworkService','NetworkService','return']];
    log.trace=stages.map(([from,to,phase],index)=>({id:`process-1:${index+1}`,event_id:`process-1:${index+1}`,
      process_instance_id:'process-1',correlation_id:'process-1-op-1',cycle:'process-1-op-1',
      sequence:index+1,timestamp_unix_ms:Date.UTC(2026,10,23,6,0,0)+index,
      timestamp_utc:`2026-11-23T06:00:00.00${index}+00:00`,time:index/1000,
      from,to,phase,operation:'ApplyPolicy',event:phase==='request'?'CallStarted':'CallSucceeded',
      kind:'ACTUAL',level:phase==='return'?'OK':'INFO',duration_ms:phase==='return'?1.25:null,
      payload:{verified:true},transport:'journal · actual internal call log'}));
    log.traceCollection={source:'journal · actual internal call log',error:null,notices:[],
      retained_events:6,retention_limit:1000,evicted_events:0};
    await page.evaluate(value=>acceptState(value),log);
    assert.equal(await page.locator('#overviewTab').getAttribute('aria-selected'),'true');
    assert.equal(await page.locator('.architecture-wrap .arch-node').count(),17);
    assert.equal(await page.locator('.arch-node.is-pulsing').count(),0,'Retained events are not replayed');
    await page.evaluate(()=>selectTraceNode('NetworkService'));
    assert.match(await page.locator('#traceNodeScope').textContent(),/NetworkService/);
    assert.match(await page.locator('#tracePayload').textContent(),/NetworkService/);
    await page.locator('.arch-node[data-trace-node="browser"]').click();
    assert.match(await page.locator('#tracePayload').textContent(),/static, unobserved/);
    assert.equal(await page.locator('.trace-row').count(),0);
    await page.locator('#traceNodeClear').click();
    await page.locator('#detailTab').click();
    assert.equal(await page.locator('.message-arrow').count(),6);
    assert.ok(await page.locator('.message-arrow line[stroke-dasharray="4 3"]').count()>=2);
    assert.match(await page.locator('#traceCollectionDetails').textContent(),/journal.*actual internal call log/);
    assert.equal(await page.locator('#traceCollectionError').isVisible(),false);
    await page.locator('.trace-row').first().click();
    assert.match(await page.locator('#tracePayload').textContent(),/process-1-op-1/);
    await page.reload();await page.waitForFunction(()=>backendState);
    await page.evaluate(value=>acceptState(value),log);
    await page.locator('#detailTab').click();
    assert.equal(await page.locator('.message-arrow').count(),6);
    await page.locator('.trace-row').first().click();
    const fresh=structuredClone(log);
    const makeEvent=(sequence,phase,from,to)=>({...log.trace[0],id:`process-1:${sequence}`,event_id:`process-1:${sequence}`,
      sequence,timestamp_unix_ms:Date.now(),correlation_id:`process-1-op-${sequence}`,cycle:`process-1-op-${sequence}`,
      from,to,phase,operation:'ReadbackClasses',level:phase==='error'?'ERROR':phase==='return'?'OK':'INFO'});
    fresh.trace.push(makeEvent(7,'request','NetworkQoS','NetworkPolicyExecutor'));
    await page.evaluate(value=>acceptState(value),fresh);
    const activityEvidence={kind:'browser fixture, not live journal activity',
      freshRequestNodes:await page.locator('.architecture-wrap .arch-node.is-pulsing').evaluateAll(nodes=>nodes.map(n=>n.dataset.traceNode)),
      historicalChainPulses:await page.locator('.message-arrow.is-pulsing').count()};
    assert.equal(await page.locator('#detailTab').getAttribute('aria-selected'),'true','Stream does not change tabs');
    assert.equal(await page.locator('.message-arrow.is-pulsing').count(),0,'Selected historical chain is separate from current activity');
    assert.equal(await page.locator('.arch-node.is-pulsing').count(),0,'A readback request is console-only');
    assert.equal(await page.locator('.arch-node[data-trace-node="web"]').evaluate(e=>e.classList.contains('is-pulsing')),false);
    assert.equal(await page.locator('[data-log-edge="NetworkQoS|NetworkPolicyExecutor"]').textContent(),'↔');
    fresh.trace.push(makeEvent(8,'return','NetworkPolicyExecutor','NetworkQoS'));
    fresh.trace.at(-1).operation='ApplyClasses';fresh.trace.at(-1).payload={verified:true};
    await page.evaluate(value=>acceptState(value),fresh);
    activityEvidence.terminalResultNodes=await page.locator('.architecture-wrap .arch-node.is-pulsing').evaluateAll(nodes=>nodes.map(n=>n.dataset.traceNode));
    assert.ok(activityEvidence.terminalResultNodes.includes('kernel'));
    activityEvidence.returnDirection=await page.locator('[data-log-edge="NetworkQoS|NetworkPolicyExecutor"]').textContent();
    assert.equal(await page.locator('[data-log-edge="NetworkQoS|NetworkPolicyExecutor"]').textContent(),'←');
    fresh.trace.push(makeEvent(9,'error','NetworkPolicyExecutor','NetworkQoS'));
    await page.evaluate(value=>acceptState(value),fresh);
    assert.ok(await page.locator('.arch-node[data-trace-node="NetworkPolicyExecutor"]').evaluate(e=>e.classList.contains('is-error')));
    await page.selectOption('#traceLevel','WARN');
    assert.equal(await page.locator('.trace-row').count(),1);
    assert.match(await page.locator('.trace-row').textContent(),/ERROR/);
    await page.selectOption('#traceLevel','ALL');
    await page.waitForTimeout(2000);
    await page.evaluate(value=>acceptState(value),fresh);
    activityEvidence.duplicateReplayPulses=await page.locator('.arch-node.is-pulsing').count();
    assert.equal(await page.locator('.arch-node.is-pulsing').count(),0,'Duplicate state does not replay activity');
    await page.emulateMedia({reducedMotion:'reduce'});
    fresh.trace.push(makeEvent(10,'request','NetworkQoS','NetworkPolicyExecutor'));
    await page.evaluate(value=>acceptState(value),fresh);
    assert.equal(await page.locator('.arch-node[data-trace-node="NetworkQoS"]').evaluate(e=>getComputedStyle(e).transitionDuration),'0s');
    const rejected=structuredClone(log);
    rejected.trace=[{id:100,kind:'ACTUAL',from:'NetworkQoS',to:'NetworkPolicyExecutor',
      operation:'AllocationSettingsVerified',cycle:'inferred',level:'OK',time:1,payload:{}}];
    await page.evaluate(value=>acceptState(value),rejected);
    assert.equal(await page.locator('.message-arrow').count(),0,'Real mode rejects inferred snapshot events');
    rejected.traceCollection.error='Journal collection failed';
    await page.evaluate(value=>acceptState(value),rejected);
    assert.match(await page.locator('#traceCollectionError').textContent(),/Journal collection failed/);
    assert.equal(await page.locator('#traceCollectionError').isVisible(),true);
    assert.match(await page.locator('#traceCollectionDetails').textContent(),/Journal collection failed/);
    assert.equal(rejected.network.error,null,'Trace error is not a QoS failure');
    rejected.traceCollection.error=null;
    rejected.traceCollection.notices=[{kind:'COLLECTOR',code:'journal_gap',message:'Missing source range'}];
    await page.evaluate(value=>acceptState(value),rejected);
    assert.equal(await page.locator('#traceCollectionError').isVisible(),false);
    await page.locator('.evidence-note summary').click();
    assert.match(await page.locator('#traceCollectionDetails').innerText(),/Missing source range/);
    assert.ok(await page.evaluate(()=>{
      const controls=document.querySelector('main>.toolbar').getBoundingClientRect();
      const trace=document.querySelector('.engineering').getBoundingClientRect();
      return Math.abs(controls.bottom-trace.bottom)<=2;
    }));
    await page.locator('.evidence-note summary').click();
    await page.evaluate(()=>{
      const value=structuredClone(backendState);value.status='idle';
      value.managed.finished=value.original.finished=false;acceptState(value);
    });
    await page.locator('#mapSize').fill('7');
    await page.locator('#start').click();
    await page.waitForFunction(()=>!backendCommand.busy);
    assert.equal(commands.at(-1).body.totalBytes,7000000);
    assert.equal(await page.locator('#mapSize').isDisabled(),true);
    await page.reload();await page.waitForFunction(()=>backendState);
    assert.equal(await page.locator('#mapSize').inputValue(),'7','Reload preserves actual run MB');
    await page.locator('#reset').click();await page.waitForFunction(()=>!backendCommand.busy);
    assert.equal(await page.locator('#mapSize').isEnabled(),true);
    await page.locator('#mapSize').fill('0');
    const count=commands.length;
    await page.locator('#start').click();await page.waitForFunction(()=>!backendCommand.busy);
    assert.equal(commands.length,count,'Invalid map size rejected before HTTP command');
    assert.deepEqual(errors,[]);
    require('node:fs').writeFileSync(__dirname+'/.qos-architecture-activity-fixture-results.json',
      JSON.stringify({...activityEvidence,reducedMotionTransition:'0s',tabStayedSelected:true,
        nodeFilterAndClear:true,warningFilter:true},null,2));
    console.log('PASS: independent border warnings/early suppression, endpoints, actual MAP MB/reload/lock/validation, input-vs-output and TCP note');
  }finally{await browser.close();await new Promise(resolve=>server.close(resolve));}
})().catch(error=>{console.error(error);process.exitCode=1;});
