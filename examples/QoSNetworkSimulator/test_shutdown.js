/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/

/**
 * Test cleanup ordering/retries, result retention, and graceful Stop with fixtures.
 * No native container mutation is performed. Assertion failures fail the test.
 */
'use strict';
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
    assert.equal(s.status,'finished');assert.equal(s.managed.remaining,0);
    assert.ok(s.events.some(e=>e.message.includes('Shutdown failed')));
    const count=attempts;await wait(50);assert.equal(attempts,count,'successful cleanup must not repeat');
  }finally{server.closeAllConnections();await new Promise(r=>server.close(r));}
  const m=new PodMonitor();m.runId='test';let calls=[];
  m.refresh=async()=>{};m.pods=[{id:'owned',containers:[]}];
  m.command=async args=>{calls.push(args);if(args[1]==='inspect')return JSON.stringify({Labels:{'io.pullpiri.run':'test','io.pullpiri.qos-demo':'true'}});return '';};
  await m.remove();assert.deepEqual(calls.map(a=>a.slice(0,2)),[['pod','inspect'],['pod','stop'],['pod','rm']]);
  console.log('PASS: terminal cleanup, retry, preserved results, no repeat, graceful stop before removal');
}
main().catch(e=>{console.error(e);process.exitCode=1;});