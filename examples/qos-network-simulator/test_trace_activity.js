/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
'use strict';
const assert=require('node:assert/strict');
const {TraceActivity,matches,important,DISPLAY_MS,STEP_MS}=require('./web/trace_activity');
const event=(sequence,time,overrides={})=>({kind:'ACTUAL',transport:'journal · actual internal call log',
  event_id:`instance-1:${sequence}`,process_instance_id:'instance-1',sequence,
  correlation_id:`instance-1-op-${sequence}`,timestamp_unix_ms:time,
  from:'NetworkPolicyExecutor',to:'NetworkQoS',phase:'return',operation:'ReadbackClasses',payload:{readback_available:true},...overrides});
const activity=new TraceActivity(),now=10000;
activity.ingest([event(1,now)],now);
activity.ingest([event(2,now+1)],now+1);
assert.equal(activity.node('NetworkQoS',now+1).pulsing,false,'Periodic readback is console-only');
const terminal=event(3,now+2,{operation:'ApplyClasses',payload:{verified:true}});
activity.ingest([terminal],now+2);
for(const node of ['NetworkQoS','NetworkPolicyExecutor','daemon','kernel'])assert.equal(activity.node(node,now+2).pulsing,true);
for(const node of ['browser','web','client','agent','NetworkService'])assert.equal(activity.node(node,now+2).pulsing,false);
assert.ok(matches(terminal,'kernel'));assert.equal(matches(event(2,now),'kernel'),false);
assert.ok(activity.edge('NetworkPolicyExecutor','NetworkQoS','return','instance-1-op-3',now+2));
activity.ingest([terminal],now+DISPLAY_MS+3);
assert.equal(activity.node('NetworkQoS',now+DISPLAY_MS+3).pulsing,false,'Duplicate records cannot extend display time');
activity.ingest([event(4,now+2000,{phase:'error'})],now+2000);
assert.equal(activity.node('NetworkPolicyExecutor',now+2000).error,true);
activity.ingest([event(5,now+4000,{phase:'error'})],now+4000);
assert.equal(activity.node('NetworkPolicyExecutor',now+4000).pulsing,false,'Identical repeated errors are coalesced');
const worker=event(1,now+4100,{producer:'simulator',event_id:'simulator-1:1',process_instance_id:'simulator-1',
  from:'RuntimeWorkers',to:'SimulatorControl',operation:'WorkerReady',payload:{ready:true,role:'receive'}});
activity.ingest([worker],now+4100);
assert.equal(activity.node('manager',now+4100).pulsing,true);
assert.equal(activity.node('workloads',now+4100).pulsing,true);
assert.equal(matches(worker,'daemon'),false);
const receipt={...worker,event_id:'simulator-1:2',sequence:2,from:'ArtifactAPI',operation:'ArtifactPost',payload:{accepted:true,ready:false}};
activity.ingest([receipt],now+4100);
assert.equal(matches(receipt,'api'),true);
assert.equal(matches(receipt,'agent'),false,'API HTTP receipt is not NodeAgent execution evidence');
assert.equal(important(event(6,now+4100,{operation:'TrafficObserved',phase:'observation'})),false);
activity.clearHighlights();
activity.ingest([event(6,now-5000,{operation:'ApplyClasses',payload:{verified:true}})],now+4100);
assert.equal(activity.node('daemon',now+4100).pulsing,false,'Old retained results never replay');
const reload=new TraceActivity();
reload.ingest([terminal],now+2);
assert.equal(reload.node('kernel',now+2).pulsing,false);
console.log('PASS: terminal-only results, kernel verification, external actual boundary mapping, error coalescing and no replay');
const flow=new TraceActivity();flow.ingest([],now);
const route=[['APIServer','APIServer','ReceiveArtifactYaml','api'],
  ['APIServer','FilterGateway','HandleScenario','gateway'],
  ['FilterGateway','ActionController','TriggerAction','workload-controller'],
  ['ActionController','PolicyManager','CheckNodePolicy','policy-manager'],
  ['ActionController','QosNetworkManager','RegisterModel','qos-manager'],
  ['QosNetworkManager','Kernel','ApplyNetworkClasses','kernel'],
  ['ActionController','NodeAgent','HandleWorkload','agent']];
const calls=route.map(([from,to,operation],i)=>event(i+1,now+i,{from,to,operation,phase:'request',producer:'native-actioncontroller'}));
flow.ingest([...calls].reverse(),now+10);
for(let i=0;i<route.length;i++){
  const at=now+10+i*STEP_MS;
  assert.equal(flow.playback(at).event.operation,route[i][2]);
  assert.equal(flow.node(route[i][3],at).pulsing,true);
  assert.equal(flow.playback(at+STEP_MS-1).event.operation,route[i][2],'Each boundary remains visible for 2 seconds');
  if(i+1<route.length)assert.equal(flow.node(route[i+1][3],at).pulsing,false,'Later node cannot light before its turn');
}
assert.equal(flow.playback(now+10+route.length*STEP_MS).event,undefined);
flow.ingest(calls,now+10+route.length*STEP_MS);
assert.equal(flow.playback(now+10+route.length*STEP_MS).event,undefined,'Duplicates never replay');
flow.clearHighlights();assert.equal(flow.playback(now).pending,0);
const runtime=new TraceActivity();runtime.ingest([],now);
for(const sequence of [1,2]){
  const applied=event(sequence,now+sequence,{from:'Kernel',to:'QosNetworkManager',
    producer:'native-qosnetworkmanager',operation:'ApplyNetworkClasses',phase:'return'});
  runtime.ingest([applied],now+sequence);
  assert.equal(runtime.node('qos-manager',now+sequence).pulsing,true);
  assert.equal(runtime.node('kernel',now+sequence).pulsing,true);
}
console.log('PASS: actual deployment order, first observed boundaries, 2s display-only pacing, no premature activation and queue reset');
const logs=new TraceActivity();
const log=(sequence,time)=>({kind:'LOG_ACTIVITY',transport:'podman log · journald',
  event_id:'log-'+sequence,process_instance_id:'log-actioncontroller',sequence,
  timestamp_unix_ms:time,from:'ActionController',to:'ActionController',
  operation:'ContainerLogActivity',phase:'observation',payload:{messageRedacted:true}});
logs.ingest([log(1,now)],now);
assert.equal(logs.node('workload-controller',now).pulsing,false,'Reload history never blinks');
logs.ingest([log(2,now+1)],now+1);
assert.equal(logs.node('workload-controller',now+1).pulsing,true);
assert.equal(logs.node('agent',now+1).pulsing,false);
assert.equal(logs.edge('ActionController','NodeAgent','request',null,now+1),null);
assert.equal(logs.playback(now+1).event,undefined);
assert.equal(matches(log(2,now+1),'workload-controller'),true);
logs.ingest([log(2,now+1)],now+DISPLAY_MS+2);
assert.equal(logs.node('workload-controller',now+DISPLAY_MS+2).pulsing,false);
logs.ingest([log(3,now-10000)],now+DISPLAY_MS+3);
assert.equal(logs.node('workload-controller',now+DISPLAY_MS+3).pulsing,false);
console.log('PASS: Podman logs blink only their node, no invented RPC edges, timing or success');
{
  const supporting=new TraceActivity(),t0=Date.now();
  const entry=(sequence,time,module)=>({kind:'LOG_ACTIVITY',transport:'podman log \u00b7 journald',
    event_id:'log-'+sequence+module,process_instance_id:'log-'+module,sequence,timestamp_unix_ms:time,from:module,to:module,
    operation:'ContainerLogActivity',phase:'observation',payload:{messageRedacted:true}});
  supporting.ingest([entry(1,t0,'StateManager'),entry(1,t0,'LogService')],t0);
  assert.equal(supporting.node('state-manager',t0).pulsing,false,'Reload history never blinks');
  supporting.ingest([entry(2,t0+1,'StateManager'),entry(2,t0+1,'LogService'),entry(2,t0+1,'MonitoringServer')],t0+1);
  for(const key of ['state-manager','log','monitoring'])assert.equal(supporting.node(key,t0+1).pulsing,true,key);
  for(const key of ['resource-manager','settings','db'])assert.equal(supporting.node(key,t0+1).pulsing,false,key);
  console.log('PASS: Supporting services light up from LogService tags only after reload');
}
