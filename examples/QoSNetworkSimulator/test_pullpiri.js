/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
'use strict';
const assert=require('node:assert/strict');
const fs=require('node:fs'),os=require('node:os'),path=require('node:path');
const Controller=require('./pullpiri');
(async()=>{
  const directory=fs.mkdtempSync(path.join(os.tmpdir(),'qos-bridge-')),requests=[];
  const raw={source:'external-tcp-demo',runtime_version:'qos-levels-v1',status:'idle',run_id:null,time:0,total_bytes:1150000000,
    duration_seconds:300,playback_rate:1,managed:{ad:17,realtime:5,ivi:3,throughput:25},original:{ad:10,realtime:5,ivi:10,throughput:25},
    flow_comparison:[{branch:'managed',stream:'realtime',throughputMbps:5,receivedBytes:5000000}],
    qos:{source:'pullpiri-kernel-qos',input:{received_mbps:20,ad_mbps:17,ivi_mbps:3},
      policy:{mode:'CONSTRAINED',verified:true,application_budget_mbps:100},error:null},
    trace:[],error:null,pod_monitoring:{enabled:true,pods:[],stats:[]}};
  const c=new Controller({directory,fetch:async(url,options)=>{
    const action=url.split('/').pop(),body=options.body?JSON.parse(options.body):{};
    requests.push({action,body});
    if(action==='start'){
      raw.status='running';raw.run_id='fixture';raw.total_bytes=body.totalBytes;
      raw.playback_rate=body.playbackRate;raw.duration_seconds=300/body.playbackRate;
      for(const branch of ['managed','original'])fs.writeFileSync(path.join(directory,branch+'-ad.json'),
        JSON.stringify({run_id:raw.run_id,target_bytes:raw.total_bytes,received_bytes:1000000,updated_unix_ms:Date.now()}));
    }
    return {ok:true,json:async()=>raw};
  }});
  try{
    await c.tick();
    assert.equal(c.state().managed.ad,null,'Idle must not expose stale class traffic');
    assert.equal(c.state().original.ivi,null);
    assert.equal(c.state().network.input,undefined);
    assert.equal(c.state().network.policy,undefined);
    await c.command('start',{totalBytes:7000000,playbackRate:10});
    assert.equal(requests.at(-1).body.totalBytes,7000000);
    assert.equal(c.state().managed.total,7);assert.equal(c.state().managed.remaining,6);
    assert.equal(c.state().original.remaining,6);assert.equal(c.state().managed.duration,30);
    assert.equal(c.state().network.input.received_mbps,20);
    assert.equal(c.state().managed.ad,17);assert.equal(c.state().capabilities.tcpSources,8);
    assert.equal(c.state().managed.realtime,5);
    assert.equal(c.state().managed.downloadedBytes.realtime,5000000);
    raw.status='deploying';
    assert.equal(c.state().managed.ivi,null,'Startup must not show a previous run measurement');
    assert.equal(c.state().network.input,null);
    raw.status='running';raw.measurement_started_unix_ms=2000;raw.qos.measurement_unix_ms=1000;
    assert.equal(c.state().managed.ivi,null,'Wait for the new activation measurement window');
    raw.qos.measurement_unix_ms=3000;
    assert.equal(c.state().managed.ivi,3);
    await assert.rejects(c.command('start',{totalBytes:7500000}),/integer MB/);
    await assert.rejects(c.command('start',{totalBytes:7000000,config:{applications:Array(4).fill({enabled:true})}}),/deployment is pending/);
    const apps=['ad','realtime','ivi','deadline'].map((stream,i)=>({stream,enabled:i<3,qosLevel:i===3?'Deadline':'BestEffort'}));
    await c.command('start',{totalBytes:7000000,config:{applications:apps}});
    assert.equal(requests.at(-1).body.config.applications.length,3);
    assert.equal(Object.hasOwn(requests.at(-1).body.config.applications[0],'enabled'),false);
    assert.equal(apps.length,4,'Compatibility must not mutate CONFIG');
    raw.runtime_version='legacy';
    await assert.rejects(c.command('start',{totalBytes:7000000}),/Unsupported QosNetworkManager runtime version/);
    c.fetch=async()=>{throw new Error('External manager unavailable');};
    await c.tick();assert.equal(c.state().managed.ad,null);
    assert.match(c.state().network.error,/manager unavailable/);
    console.log('PASS: external-manager bridge, real MAP bytes/time-only scaling, paired progress and explicit errors');
  }finally{
    for(const name of ['managed-ad.json','original-ad.json'])fs.unlinkSync(path.join(directory,name));
    fs.rmdirSync(directory);
  }
})().catch(error=>{console.error(error);process.exitCode=1;});
