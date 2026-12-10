/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
'use strict';
const assert=require('node:assert/strict');
const fs=require('node:fs');
const os=require('node:os'),path=require('node:path');
const {chromium}=require(process.env.PLAYWRIGHT_MODULE||'/tmp/pullpiri-browser-test/node_modules/playwright');
const {createServer}=require('./server');
const actual=process.env.QOS_LAYOUT_URL;
const measureOnly=process.argv.includes('--measure-only');
const traffic={time:15,duration:60,speed:120,total:1000,remaining:900,progress:.1,progressAvailable:true,
  capacity:23,network:'4G',bars:2,ad:17,ivi:3,throughput:20,limited:true,appliedLimited:true,
  reconcilePhase:'qos-applied',finished:false,distance:1.5};
function fixture(count=1000){
  const events=Array.from({length:count},(_,i)=>{
    const phase=i%6<3?'request':'return';
    const modules=['NetworkService','NetworkQoS','NetworkPolicyExecutor'];
    return {id:`instance-1:${i+1}`,event_id:`instance-1:${i+1}`,process_instance_id:'instance-1',sequence:i+1,
      timestamp_unix_ms:Date.UTC(2026,10,23,8,0,0)+i,
      correlation_id:`instance-1-op-${Math.floor((i+(24-count%24)%24)/24)}`,
      cycle:`instance-1-op-${Math.floor((i+(24-count%24)%24)/24)}`,
      time:i/1000,timestamp_utc:'2026-11-23T08:00:00.000+00:00',operation:'ReadbackClasses',
      event:phase==='return'?'CallSucceeded':'CallStarted',phase,kind:'ACTUAL',level:phase==='return'?'OK':'INFO',
      from:modules[i%3],to:modules[(i+1)%3],duration_ms:phase==='return'?1.5:null,
      transport:'journal · actual internal call log',payload:{verified:true,details:'Long selected readback detail. '.repeat(200)}};
  });
  return {runId:'layout-fixture',mode:'pullpiri',status:'running',qos:{...traffic},original:{...traffic},
    network:{source:'pullpiri-kernel-qos',error:null,time:15,duration_seconds:60,total_bytes:1e9,playback_rate:5,
      policy:{mode:'CONSTRAINED',verified:true,requested_ad_mbps:90,requested_ivi_mbps:3,ivi_ceil_mbps:3,application_budget_mbps:100},
      input:{received_mbps:20,ad_mbps:17,ivi_mbps:3},wireless:{qos_configured_mbps:23,original_configured_mbps:23}},
    trace:events,traceCollection:{source:'journal · actual internal call log',unit:'pullpiri-network-controller.service',
      error:null,retained_events:count,retention_limit:1000,evicted_events:1000,process_instance_id:'instance-1',notices:[]},
    podMonitoring:{enabled:true,runtimePodCount:1,modelCount:8,tcpSourceCount:4,pods:[],stats:
      Array.from({length:9},(_,i)=>({name:`tcp-worker-${i}`,cpu_percent:'1%',mem_usage:'8 MB',net_io:'1 MB / 2 MB'}))}};
}
async function metrics(page){
  return page.evaluate(()=>{
    const bounds=selector=>{const r=document.querySelector(selector).getBoundingClientRect();return {top:r.top,bottom:r.bottom,height:r.height,width:r.width};};
    const controls=bounds('main>.toolbar'),trace=bounds('.engineering');
    return {viewport:{width:innerWidth,height:innerHeight},controls,trace,
      bottomError:Math.abs(controls.bottom-trace.bottom),
      horizontalOverflow:document.documentElement.scrollWidth-innerWidth,
      diagramScroll:{height:document.querySelector('.sequence-wrap').clientHeight,
        scrollHeight:document.querySelector('.sequence-wrap').scrollHeight},
      payloadScroll:{height:document.getElementById('tracePayload').clientHeight,
        scrollHeight:document.getElementById('tracePayload').scrollHeight},
      diagramTextScale:document.querySelector('#sequenceDiagram text')?.getScreenCTM()?.a};
  });
}
(async()=>{
  let server,url=actual;
  const yamlDirectory=fs.mkdtempSync(path.join(os.tmpdir(),'yaml-ui-'));
  const savedYaml='kind: Scenario\nmetadata:\n  name: 테스트-application\n# <script>throw new Error("unsafe")</script>\n---\nkind: Network\nmetadata:\n  name: my-network-app-receive\nspec:\n  networkType: wan\n  wanIf: ppq-wan-net\n  wanQoS:\n    level: Emergency\n    minBandwidthMbps: 3\n---\nkind: Package\nspec:\n  models:\n  - name: app\n    resources:\n      volume: null\n      network: my-network-app-receive\n---\nkind: Model\nmetadata:\n  annotations:\n    io.pullpiri.receive-required-mbps: "3"\nspec:\n  containers:\n  - name: app\n    image: alpine\n';
  const savedEntry={id:'yaml-fixture',name:'테스트-application.yaml',resources:['테스트-application'],action:'launch',status:'accepted',submittedUnixMs:Date.now(),yaml:savedYaml};
  fs.writeFileSync(path.join(yamlDirectory,'yaml-submissions.json'),JSON.stringify([savedEntry]));
  let state=fixture();
  const recorded=process.env.QOS_LAYOUT_TRACE_JSON;
  if(recorded){
    const data=JSON.parse(fs.readFileSync(recorded,'utf8'));
    state.trace=data.trace;state.traceCollection=data.collector;
  }
  if(!url){
    server=createServer({state:()=>state,tick:async()=>{},emit:()=>{},
      command:async()=>{throw new Error('Layout fixture does not execute run commands');}},
      {intervalMs:60000,podsEnabled:false,yamlDirectory,yamlResetPath:path.join(yamlDirectory,'reset.json')});
    await new Promise(r=>server.listen(0,'127.0.0.1',r));
    url=`http://127.0.0.1:${server.address().port}`;
  }
  const browser=await chromium.launch({executablePath:'/usr/bin/google-chrome',args:['--no-sandbox']});
  const page=await browser.newPage();
  const errors=[],results=[];
  page.on('pageerror',e=>errors.push(e.message));
  try{
    await page.goto(url);await page.waitForFunction(()=>backendState);
    assert.equal(await page.locator('.pod-stats,#statsRows,#statsTime,#traceSource').count(),0);
    assert.equal(await page.locator('.engineering').evaluate(e=>e.children.length),5,'No empty stats/status grid rows remain');
    assert.doesNotMatch(await page.locator('body').innerText(),/PODMAN STATS|journal · actual internal call log · \d+ sources/);
    await page.locator('#detailTab').click();
    await page.evaluate(()=>document.getElementById('payloadDetails').open=true);
    if(!actual){
      await page.evaluate(()=>{
        const event=backendState.trace.at(-1);
        selectedTrace=event.id;traceSignature='';renderEngineering();
      });
      if(!recorded){
        const pinned=await page.locator('#traceCycle').textContent();
        await page.evaluate(()=>{
          selectTraceEvent(backendState.trace.at(-1).id);
          const value={...backendState,trace:[...backendState.trace]};
          const old=value.trace.at(-1);
          value.trace.push({...old,id:'instance-1:1001',event_id:'instance-1:1001',sequence:1001,
            cycle:'instance-1-op-new',correlation_id:'instance-1-op-new'});
          acceptState(value);
        });
        assert.equal(await page.locator('#traceCycle').textContent(),pinned,'New actions must not replace the selected process');
        assert.equal(await page.locator('.trace-row').count(),1001,'All retained events are browsable');
      }
    }
    for(const viewport of [{width:1920,height:1080},{width:1440,height:900},{width:1536,height:864},
      {width:1280,height:720},{width:390,height:844}]){
      await page.setViewportSize(viewport);
      await page.evaluate(()=>window.scrollTo(0,0));
      await page.waitForTimeout(120);
      const value=await metrics(page);
      results.push(value);
      if(measureOnly)continue;
      if(viewport.width>=1200){
        assert.ok(value.bottomError<=2,JSON.stringify(value));
        assert.ok(value.trace.height>0);
        assert.ok(value.diagramScroll.height>0&&value.payloadScroll.height>0);
        assert.ok(value.horizontalOverflow<=2,JSON.stringify(value));
        assert.ok(value.diagramTextScale>=.999,'Diagram text is not reduced below its original size');
        if(!actual&&!recorded)assert.equal(await page.locator('.message-arrow').count(),24);
        await page.locator('#overviewTab').click();
        await page.evaluate(()=>document.getElementById('payloadDetails').open=false);
        const overview=await metrics(page);
        assert.ok(overview.bottomError<=2,JSON.stringify(overview));
        assert.equal(await page.locator('.architecture-wrap .arch-node').count(),13);
        assert.equal(await page.locator('.architecture-wrap .is-pulsing').count(),0,'History is not fresh activity');
        value.overviewBottomError=overview.bottomError;
        value.defaultOverviewScroll=await page.locator('#traceOverview').evaluate(e=>({height:e.clientHeight,scrollHeight:e.scrollHeight}));
        value.removedRowsAbsent=true;
        assert.ok(value.defaultOverviewScroll.scrollHeight<=value.defaultOverviewScroll.height+2,JSON.stringify(value));
        await page.locator('#detailTab').click();
        await page.evaluate(()=>document.getElementById('payloadDetails').open=true);
      }else{
        assert.ok(value.horizontalOverflow<=2,JSON.stringify(value));
        assert.ok(value.controls.height>0&&value.trace.height>0);
        await page.locator('#tracePayload').scrollIntoViewIfNeeded();
        assert.ok(await page.locator('#tracePayload').isVisible());
        await page.locator('#start').scrollIntoViewIfNeeded();
        assert.ok(await page.locator('#start').isVisible());
      }
    }
    if(!measureOnly){
      await page.setViewportSize({width:1920,height:1080});
      if(!actual){
        const large=fixture(1008);
        // One complete24-event operation with a large payload and full retention.
        large.trace=large.trace.slice(-1000);
        await page.evaluate(value=>{acceptState(value);selectedTrace=value.trace.at(-1).id;traceSignature='';renderEngineering();},large);
        assert.equal(await page.locator('.message-arrow').count(),24);
        assert.ok((await metrics(page)).bottomError<=2);
        assert.ok((await metrics(page)).payloadScroll.scrollHeight>(await metrics(page)).payloadScroll.height);
        await page.locator('.message-arrow').first().click();
        assert.match(await page.locator('#tracePayload').textContent(),/correlation_id/);
      }
      assert.equal(await page.locator('#qosDaemon,.arch-daemon,#disturb,#loopVisual').count(),0);
      assert.equal(await page.locator('#yamlHistory').isVisible(),false);
      if(!actual){
        const list=await (await fetch(url+'/api/yaml-submissions')).json();
        assert.equal(list.entries[0].yaml,undefined,'List does not transfer full YAML');
        assert.equal((await fetch(url+'/api/yaml-submissions/missing')).status,404);
        await page.locator('#overviewTab').click();
        await page.locator('.architecture-wrap [data-trace-node="api"]').click();
        await page.locator('#detailTab').click();
        await page.locator('.yaml-submission').click();
        await page.waitForFunction(()=>document.getElementById('yamlContent').textContent.includes('kind: Scenario'));
        assert.equal(await page.locator('#yamlContent').textContent(),savedYaml);
        assert.match(await page.locator('#yamlContentNote').textContent(),/No QoS Policy document or Package policy reference is created/);
        assert.doesNotMatch(await page.locator('#yamlContentNote').textContent(),/shared Policy on the first qos/);
        const redLines=await page.locator('#yamlContent .yaml-qos-added').allTextContents();
        assert.match(redLines.join(''),/wanQoS:\n.*level: Emergency/s);
        // New WAN Network fields and the Model's reference to it are red; the Network name and Package structure are not.
        const joined=redLines.join('');
        for(const field of ['networkType: wan','wanIf: ppq-wan-net'])assert.ok(joined.includes(field),field);
        assert.match(joined,/network: my-network-app-receive/);
        assert.doesNotMatch(joined,/name: my-network-app-receive|kind: Network|volume: null/);
        assert.doesNotMatch(redLines.join(''),/io.pullpiri.receive-required-mbps/);
        assert.doesNotMatch(redLines.join(''),/placement|image:|containers:|models:/);
        assert.equal(await page.locator('#yamlContent .yaml-qos-added').first().evaluate(el=>getComputedStyle(el).color),'rgb(255, 115, 127)');
        const ordinary=await page.evaluate(()=>[...submittedYamlQosLines('kind: Model\nspec:\n  description: |\n    qos:\n      level: Emergency\n# qos: ignored\n  containers: []\n---\nkind: Package\nspec:\n  policy: placement-policy\n')]);
        assert.deepEqual(ordinary,[],'Non-QoS fields, comments and scalar text are not additions');
        const commonSecurity=await page.evaluate(()=>[...submittedYamlQosLines('kind: Model\nspec:\n  containers:\n  - name: worker\n    securityContext:\n      readOnlyRootFilesystem: true\n    volumeMounts:\n    - name: runtime\n      mountPath: /usr\n      readOnly: true\n')]);
        assert.deepEqual(commonSecurity,[],'Shared filesystem protections are not qos QoS differences');
        assert.equal(await page.locator('#yamlContent script').count(),0);
        assert.equal(await page.locator('#yamlDialog').isVisible(),true);
        await page.locator('#yamlDialogClose').click();
        assert.equal(await page.locator('#yamlDialog').isVisible(),false);
        for(const viewport of [{width:1920,height:1080},{width:1280,height:720},{width:390,height:844}]){
          await page.setViewportSize(viewport);await page.waitForTimeout(100);
          const m=await metrics(page);assert.ok(m.horizontalOverflow<=2,JSON.stringify(m));
          if(viewport.width>=1200)assert.ok(m.bottomError<=2,JSON.stringify(m));
        }
        await page.evaluate(()=>acceptState({...backendState,trace:[...backendState.trace]}));
        assert.equal(await page.locator('#yamlContent').textContent(),savedYaml,'Telemetry must not replace selected YAML');
        await page.locator('#overviewTab').click();
        assert.equal(await page.locator('#yamlHistory').isVisible(),false);
        await page.locator('#detailTab').click();
        await page.locator('#traceNodeClear').click();
        assert.equal(await page.locator('#yamlHistory').isVisible(),false);
        await page.reload();await page.waitForFunction(()=>backendState);
        await page.locator('.architecture-wrap [data-trace-node="api"]').click();
        await page.locator('#detailTab').click();
        await page.locator('.yaml-submission').click();
        await page.waitForFunction(()=>document.getElementById('yamlContent').textContent.includes('kind: Scenario'));
        assert.equal(await page.locator('#yamlContent').textContent(),savedYaml,'Saved content survives reload');
        await page.keyboard.press('Escape');
        assert.equal(await page.locator('#yamlDialog').isVisible(),false);
        await page.setViewportSize({width:1920,height:1080});
      }
      assert.match(await page.locator('#traceCollectionDetails').textContent(),/collection/);
      await page.locator('#overviewTab').click();
      await page.evaluate(()=>document.getElementById('payloadDetails').open=false);
      await page.evaluate(()=>window.scrollTo(0,0));
      await page.screenshot({path:`${__dirname}/.qos-trace-layout-${actual?'actual':'fixture'}.png`,fullPage:true});
    }
    assert.deepEqual(errors,[]);
    if(!actual){
      await page.setViewportSize({width:1440,height:900});
      const flow=fixture(0),now=Date.now();
      const route=[['APIServer','APIServer','ReceiveArtifactYaml','api'],
        ['APIServer','FilterGateway','HandleScenario','gateway'],
        ['FilterGateway','ActionController','TriggerAction','workload-controller'],
        ['ActionController','PolicyManager','CheckNodePolicy','policy-manager'],
        ['ActionController','QosNetworkManager','RegisterModel','qos-manager'],
        ['QosNetworkManager','Kernel','ApplyNetworkClasses','kernel'],
        ['ActionController','NodeAgent','HandleWorkload','agent']];
      flow.trace=route.map(([from,to,operation],i)=>({kind:'ACTUAL',producer:'native-actioncontroller',
        transport:'journal · actual internal call log',id:`native-flow:${i+1}`,event_id:`native-flow:${i+1}`,
        process_instance_id:'native-flow',sequence:i+1,correlation_id:`native-flow-op-${i+1}`,cycle:`native-flow-op-${i+1}`,
        timestamp_unix_ms:now+i,timestamp_utc:new Date(now+i).toISOString(),from,to,operation,
        phase:'request',event:'CallStarted',level:'INFO',payload:{}}));
      await page.evaluate(({flow,now})=>{window.testOriginalNow=Date.now;Date.now=()=>now;traceActivity.clearHighlights();acceptState(flow);}, {flow,now});
      for(let i=0;i<route.length;i++){
        await page.evaluate(at=>{Date.now=()=>at;refreshTraceActivity();},now+i*2000);
        const node=page.locator(`.architecture-wrap .arch-node[data-trace-node="${route[i][3]}"]`);
        assert.ok(await node.isVisible(),'Native deployment node is visible');
        assert.ok(await node.evaluate(n=>n.classList.contains('is-pulsing')));
        assert.match(await page.locator('#deploymentPlayback').textContent(),new RegExp(route[i][2]));
        assert.equal(await page.locator('.architecture-wrap .arch-node.is-pulsing').count(),1,'Only the observed target is highlighted');
      }
      await page.evaluate(()=>{Date.now=window.testOriginalNow;traceActivity.clearHighlights();refreshTraceActivity();});
      assert.equal(await page.locator('.architecture-wrap .arch-node.is-pulsing').count(),0);
      const simulator=fixture(0),at=Date.now();
      const request={...flow.trace[0],id:'simulator-test:1',event_id:'simulator-test:1',process_instance_id:'simulator-test',
        producer:'simulator',sequence:1,cycle:'simulator-test-op-1',correlation_id:'simulator-test-op-1',
        timestamp_unix_ms:at,from:'SimulatorControl',to:'RuntimeWorkers',operation:'StartWorkers'};
      simulator.trace=[request];
      await page.evaluate(value=>{acceptState(value);selectTraceEvent(value.trace[0].id);setTraceView(true);},simulator);
      assert.equal(await page.locator('#sequenceDiagram [data-trace-node="manager"]').count(),1);
      assert.equal(await page.locator('#sequenceDiagram [data-trace-node="workloads"]').count(),1);
      assert.equal(await page.locator('.message-arrow').count(),1,'Simulator calls must not disappear behind ActionController-only layout');
      simulator.trace.push({...request,id:'simulator-test:2',event_id:'simulator-test:2',sequence:2,phase:'return',
        from:'RuntimeWorkers',to:'SimulatorControl',level:'OK'});
      simulator.trace.push({...request,id:'simulator-test:3',event_id:'simulator-test:3',sequence:3,
        cycle:'simulator-test-op-2',correlation_id:'simulator-test-op-2',operation:'OtherAction'});
      await page.evaluate(value=>acceptState(value),simulator);
      assert.equal(await page.locator('.message-arrow').count(),2,'Pinned operation includes its later return but not unrelated actions');
      assert.match(await page.locator('#traceCycle').textContent(),/simulator-test-op-1/);
      assert.equal(await page.locator('#runtimeLogDetail').count(),0,'Unrelated service logs are not appended to Internal');
      console.log('PASS: browser native route placement and sequential 2s actual-call display');
    }
    const output={kind:actual?'read-only actual page':'layout stress fixture',results,errors};
    fs.writeFileSync(`${__dirname}/.qos-trace-layout-${actual?'actual':'fixture'}-metrics.json`,JSON.stringify(output,null,2));
    console.log(JSON.stringify(output));
  }finally{await browser.close();if(server)await new Promise(r=>server.close(r));fs.rmSync(yamlDirectory,{recursive:true,force:true});}
})().catch(error=>{console.error(error);process.exitCode=1;});
