/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
'use strict';
// Controller and HTTP server lifecycle tests with fixtures (state/SSE, reset during polling, cleanup/shutdown, YAML manifest), run in order.
async function stateAndHttp(){
  const assert = require('node:assert/strict');
  const {createController,createServer} = require('./server');
  async function main() {
    const c = createController();
    c.command('start',{speed:120});
    for(let i=0;i<7;i++)c.tick();
    assert.equal(c.state().status,'running');
    c.tick();c.command('pause');const paused=c.state().qos.time;c.tick();
    assert.equal(c.state().qos.time,paused);
    c.command('resume');while(c.state().status==='running')c.tick();
    assert.equal(c.state().status,'finished');
    assert.ok(c.state().qos.remaining>=0&&c.state().original.remaining>=0);
    c.command('reset');c.command('start');for(let i=0;i<7;i++)c.tick();
    c.command('ivi-override');while(c.state().status==='running'){c.tick();assert.equal(c.state().qos.appliedLimited,false);}
    assert.equal(c.state().status,'finished');
    c.command('reset');assert.equal(c.state().qos.iviOverride,false);
    assert.throws(()=>c.command('start',{mode:'real'}),/unavailable/);
    const server=createServer(c);await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
    const base=`http://127.0.0.1:${server.address().port}`;
    try {
      const first=await (await fetch(base+'/api/state')).json();
      const second=await (await fetch(base+'/api/state')).json();assert.equal(first.runId,second.runId);
      const invalid=await fetch(base+'/api/runs/start',{method:'POST',body:'{"speed":999}'});assert.equal(invalid.status,400);
      const stale=await fetch(base+'/api/runs/start',{method:'POST',body:'{"runId":"old"}'});assert.equal(stale.status,409);
      const sse=await fetch(base+'/api/events');const reader=sse.body.getReader();const msg=await reader.read();
      assert.match(new TextDecoder().decode(msg.value),/event: state/);await reader.cancel();
      assert.equal((await fetch(base+'/')).status,200);
    } finally {server.closeAllConnections();await new Promise(resolve=>server.close(resolve));}
    console.log('PASS: shared state, pause/resume, paired outcomes, override, reset, real-mode rejection, HTTP and SSE');
  }
  await main();
}
async function resetDuringPolling(){
  const assert=require('node:assert/strict');
  const {createController,createServer}=require('./server');
  async function main(){
    const controller=createController();
    let release,entered;
    const started=new Promise(resolve=>entered=resolve);
    const blocked=new Promise(resolve=>release=resolve);
    controller.tick=async()=>{entered();await blocked;};
    const server=createServer(controller,{intervalMs:20,podsEnabled:false});
    await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
    const base=`http://127.0.0.1:${server.address().port}`;
    try{
      await started;
      const old=controller.state().runId;
      const reset=fetch(base+'/api/runs/reset',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({runId:old})});
      setTimeout(release,150);
      const response=await reset;
      assert.equal(response.status,200,'Reset waits for polling instead of returning 409');
      const state=await response.json();
      assert.equal(state.status,'idle');assert.notEqual(state.runId,old);
      console.log('PASS: Reset during blocked polling waits, succeeds, and returns a fresh idle run');
    }finally{release();server.closeAllConnections();await new Promise(resolve=>server.close(resolve));}
  }
  await main();
}
async function cleanupAndShutdown(){
  const assert=require('node:assert/strict');
  const {createController,createServer}=require('./server');
  const PodMonitor=require('./pods');
  const wait=ms=>new Promise(r=>setTimeout(r,ms));
  async function main(){
    const c=createController();c.command('start');
    while(c.state().status!=='finished')c.tick();
    let attempts=0,remaining=3;
    const monitor={error:null,refresh:async()=>{},refreshStats:async()=>{},
      remove:async()=>{attempts++;if(attempts===1)throw Error('temporary stop failure');remaining=0;},
      snapshot:()=>({pods:Array.from({length:remaining}),stats:[]})};
    const server=createServer(c,{monitor,podsEnabled:true,intervalMs:10});
    await new Promise(r=>server.listen(0,'127.0.0.1',r));
    try{
      const url=`http://127.0.0.1:${server.address().port}/api/state`;
      let s;
      for(let i=0;i<100;i++){s=await(await fetch(url)).json();if(s.cleanup.status==='complete')break;await wait(10);}
      assert.equal(s.cleanup.status,'complete');assert.equal(s.podMonitoring.pods.length,0);
      assert.equal(s.status,'finished');assert.equal(s.qos.remaining,0);
      assert.ok(s.events.some(e=>e.message.includes('Shutdown failed')));
      const count=attempts;await wait(50);assert.equal(attempts,count,'successful cleanup must not repeat');
    }finally{server.closeAllConnections();await new Promise(r=>server.close(r));}
    const m=new PodMonitor();m.runId='test';let calls=[];
    m.refresh=async()=>{};m.pods=[{id:'owned',containers:[]}];
    m.command=async args=>{calls.push(args);if(args[1]==='inspect')return JSON.stringify({Labels:{'io.pullpiri.run':'test','io.pullpiri.qos-simulator':'true'}});return '';};
    await m.remove();assert.deepEqual(calls.map(a=>a.slice(0,2)),[['pod','inspect'],['pod','stop'],['pod','rm']]);
    console.log('PASS: terminal cleanup, retry, preserved results, no repeat, graceful stop before removal');
  }
  await main();
}
async function yamlManifest(){
  const assert=require('node:assert/strict'),fs=require('node:fs'),os=require('node:os'),path=require('node:path');
  const {createServer}=require('./server');
  await (async()=>{
    const directory=fs.mkdtempSync(path.join(os.tmpdir(),'manifest-yaml-'));
    const run='12345678-1234-1234-1234-123456789abc';
    const artifact={scenario:{kind:'Scenario',metadata:{name:'test-model'},spec:{action:'launch'}},
      package:{kind:'Package',metadata:{name:'test-model'},spec:{}},
      model:{kind:'Model',metadata:{name:'test-model'},spec:{qos:{level:'Emergency',destinationPort:23101}}}};
    fs.writeFileSync(path.join(directory,run+'.artifacts.json'),JSON.stringify([artifact]));
    let currentRun=run;
    const controller={state:()=>({mode:'pullpiri',network:{run_id:currentRun}}),tick:async()=>{},command:async()=>{currentRun=null;}};
    const options={yamlDirectory:directory,yamlResetPath:path.join(directory,'reset.json'),intervalMs:60000};
    const server=createServer(controller,options);
    await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
    const url='http://127.0.0.1:'+server.address().port;
    try{
      const list=await(await fetch(url+'/api/yaml-submissions')).json();
      assert.equal(list.entries.length,1);assert.equal(list.entries[0].status,'reconstructed');
      assert.equal(list.entries[0].submittedUnixMs,null);assert.equal(list.entries[0].yaml,undefined);
      const detail=await(await fetch(url+'/api/yaml-submissions/'+list.entries[0].id)).json();
      assert.match(detail.entry.yaml,/qos:\n.*level: Emergency/s);
      assert.equal(detail.entry.source,'web-manifest-reconstruction');
      const receipt={...detail.entry,id:'captured',status:'accepted',source:'web-submitted-yaml',submittedUnixMs:Date.now()};
      fs.writeFileSync(path.join(directory,'yaml-submissions.json'),JSON.stringify([receipt]));
      const captured=await(await fetch(url+'/api/yaml-submissions')).json();
      assert.equal(captured.entries.length,1);assert.equal(captured.entries[0].id,'captured');
      assert.equal((await fetch(url+'/api/runs/reset',{method:'POST',body:'{}'})).status,200);
      assert.equal((await(await fetch(url+'/api/yaml-submissions')).json()).entries.length,0);
      currentRun=run;
      assert.equal((await(await fetch(url+'/api/yaml-submissions')).json()).entries.length,0,'Reset suppresses old manifest');
      const restarted=createServer(controller,options);
      await new Promise(resolve=>restarted.listen(0,'127.0.0.1',resolve));
      try{
        const result=await(await fetch('http://127.0.0.1:'+restarted.address().port+'/api/yaml-submissions')).json();
        assert.equal(result.entries.length,0,'Reset remains cleared after Web restart');
      }finally{restarted.closeAllConnections();await new Promise(resolve=>restarted.close(resolve));}
      console.log('PASS: legacy manifest fallback, honest provenance, exact receipt precedence and YAML detail');
    }finally{server.closeAllConnections();await new Promise(resolve=>server.close(resolve));fs.rmSync(directory,{recursive:true,force:true});}
  })();
}
(async()=>{await stateAndHttp();await resetDuringPolling();await cleanupAndShutdown();await yamlManifest();})().catch(e=>{console.error(e);process.exitCode=1;});
