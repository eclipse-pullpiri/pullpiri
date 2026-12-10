/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
'use strict';
// Small Web-side unit tests (configuration, synthetic trace, simulation preview, event boundaries), run in order.
function webConfig(){
  const assert=require('node:assert/strict');
  const {parse,load}=require('./web_config');
  assert.deepEqual(parse('# listen_url=http://elsewhere:1\n'),{host:'localhost',port:11832,url:'http://localhost:11832'});
  assert.equal(load().url,'http://10.231.178.206:11832');
  for(const text of ['other=x','listen_url=https://localhost:11832','listen_url=http://a/a','listen_url=http://a\nlisten_url=http://b','listen_url=http://u:p@a'])assert.throws(()=>parse(text));
  console.log('PASS: web configuration defaults, configured URL, validation');
}
function syntheticTrace(){
  const assert=require('node:assert/strict'),Simulation=require('./web/simulation'),Trace=require('./web/trace');
  const sim=new Simulation(),trace=new Trace();
  while(!sim.finished)trace.update(sim.tick());
  assert.ok(trace.events.length<=240);
  assert.ok(trace.events.every(e=>e.kind==='SIMULATED'));
  assert.ok(trace.events.some(e=>e.operation==='InputBandwidthObserved'));
  for(const cycle of new Set(trace.events.map(e=>e.cycle))){
    const events=trace.events.filter(e=>e.cycle===cycle);
    assert.ok(events.findIndex(e=>e.operation==='ApplyApplicationClasses')<events.findIndex(e=>e.operation==='KernelReadback'));
  }
  trace.reset();assert.equal(trace.events.length,0);
  console.log('PASS: bounded synthetic QoS observation/application/readback events');
}
function simulationPreview(){
  const assert=require('node:assert/strict'),Simulation=require('./web/simulation');
  for(const speed of [10,120,150]){
    const small=new Simulation(speed),large=new Simulation(speed);
    large.total=large.remaining=1000000;
    while(!small.finished){
      const a=small.tick(),b=large.tick();
      assert.equal(a.limited,b.limited,'Remaining MAP data must not affect policy');
      assert.equal(a.appliedLimited,b.appliedLimited);
      for(const s of [a,b])assert.ok(s.ad>=0&&s.ivi>=0&&s.ad+s.ivi<=s.capacity);
    }
    assert.equal(small.time,300);assert.equal(large.time,300);
    assert.ok(large.remaining>0);assert.equal(large.finished,true,'Incomplete MAP is only a background outcome');
    assert.equal(large.state().distance,0);
  }
  console.log('PASS: deadline-free explicit preview policies and independent incomplete MAP outcome');
}
async function webEvents(){
  const assert=require('node:assert/strict'),events=require('./web_events');
  await (async()=>{
    const output=[],original=console.log;
    console.log=value=>output.push(JSON.parse(value.slice('PULLPIRI_WEB_EVENT '.length)));
    try{
      const scope=events.begin('start');
      await events.run(scope,async()=>{
        assert.equal(events.correlation(),scope.correlation);
        await events.call('start',async()=>({status:'running'}));
        scope.finish(200);scope.finish(200);
      });
      assert.equal(output.length,4);
      assert.ok(output.every(e=>e.correlation_id===scope.correlation));
      assert.equal(output[2].from,'SimulatorControl');assert.equal(output[2].to,'WebServer');
      assert.equal(output[3].from,'WebServer');assert.equal(output[3].to,'HttpClient');
      assert.ok(output[2].duration_ms>=0);
      const failed=events.begin('pause');
      await events.run(failed,async()=>{
        await assert.rejects(events.call('pause',async()=>{throw new TypeError('private input');}));
        failed.finish(400);
      });
      assert.equal(output.at(-1).event,'CommandFailed');
      assert.ok(!JSON.stringify(output).includes('private input'));
    }finally{console.log=original;}
    console.log('PASS: real Web HTTP boundaries, distinct correlated replies/durations, single completion and redacted errors');
  })();
}
(async()=>{webConfig();syntheticTrace();simulationPreview();await webEvents();})().catch(e=>{console.error(e);process.exitCode=1;});
