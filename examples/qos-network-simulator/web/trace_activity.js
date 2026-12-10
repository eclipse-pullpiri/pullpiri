/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
(function(root){
  'use strict';
  const qosModules=new Set(['NetworkService','NetworkQoS','NetworkPolicyExecutor']);
  const nodeMap={NetworkService:'NetworkService',NetworkQoS:'NetworkQoS',NetworkPolicyExecutor:'NetworkPolicyExecutor',
    SimulatorControl:'manager',NetworkClient:'client',ArtifactAPI:'api',RuntimeWorkers:'workloads',WebServer:'web',HttpClient:'browser',
    APIServer:'api',FilterGateway:'gateway',ActionController:'workload-controller',PolicyManager:'policy-manager',QosNetworkManager:'qos-manager',NodeAgent:'agent',Kernel:'kernel',
    StateManager:'state-manager',ResourceManager:'resource-manager',MonitoringServer:'monitoring',SettingsService:'settings',LogService:'log',RocksDBService:'db'};
  const modules=new Set(Object.keys(nodeMap));
  const DISPLAY_MS=1800;
  const STEP_MS=2000;
  const deploymentOperations=new Set(['HttpCommand','SimulatorHttpCommand','SimulatorCommand','ArtifactPost',
    'ReceiveArtifactYaml','HandleScenario','TriggerAction','CheckNodePolicy',
    'RegisterModel','HandleWorkload','ApplyNetworkClasses']);
  function deployment(event){
    return event.phase==='request'&&deploymentOperations.has(event.operation)
      &&(!event.payload?.action||['start','launch'].includes(event.payload.action));
  }
  function actual(event){
    return event.kind==='ACTUAL'&&event.transport==='journal · actual internal call log'
      &&typeof event.event_id==='string'&&typeof event.process_instance_id==='string'
      &&typeof event.correlation_id==='string'&&Number.isInteger(event.sequence)&&event.sequence>0
      &&Number.isFinite(event.timestamp_unix_ms)&&modules.has(event.from)&&modules.has(event.to)
      &&['request','return','error','observation','decision'].includes(event.phase);
  }
  function logActivity(event){
    return event.kind==='LOG_ACTIVITY'&&event.transport==='podman log · journald'
      &&event.operation==='ContainerLogActivity'&&event.phase==='observation'
      &&event.from===event.to&&modules.has(event.from)
      &&typeof event.event_id==='string'&&typeof event.process_instance_id==='string'
      &&Number.isSafeInteger(event.sequence)&&event.sequence>0&&Number.isFinite(event.timestamp_unix_ms);
  }
  function matches(event,node){
    return (actual(event)||logActivity(event))&&nodesFor(event).has(node);
  }
  function kernelVerified(event){
    return event.operation==='ApplyClasses'&&event.phase==='return'&&event.payload?.verified===true;
  }
  function nodesFor(event){
    const nodes=new Set([nodeMap[event.from],nodeMap[event.to]]);
    if(qosModules.has(event.from)||qosModules.has(event.to))nodes.add('daemon');
    if(kernelVerified(event))nodes.add('kernel');
    return nodes;
  }
  function important(event){
    if(event.phase==='error')return true;
    if(event.phase!=='return')return false;
    if(event.operation==='ApplyNetworkClasses')return true;
    if(kernelVerified(event))return true;
    if(event.operation==='ApplyPolicy'&&event.payload?.applied===true)return true;
    if(['ConfigurePolicy','SetActive'].includes(event.operation))return true;
    if(event.event==='CommandSucceeded'&&['ConfigurePolicy','SetActive','ApplyPolicy','SimulatorCommand','HttpCommand'].includes(event.operation))return true;
    if(['QosCommand','SimulatorHttpCommand','PauseWorkers','TerminateWorkers','StartupBarrierReleased'].includes(event.operation))return true;
    if(event.operation==='ArtifactPost')return event.payload?.accepted===true;
    if(event.operation==='WorkerReady')return event.payload?.ready===true;
    return false;
  }
  class TraceActivity{
    constructor(){this.initialized=false;this.sequences=new Map();this.last=new Map();this.results=new Map();this.pulses=new Map();this.edges=new Map();this.errors=new Map();this.repeatCounts=new Map();this.pending=[];this.shown=new Set();this.active=null;this.stepCount=0;}
    ingest(events,now=Date.now(),allowPulse=true){
      const baseline=!this.initialized;
      for(const event of [...events].sort((a,b)=>a.timestamp_unix_ms-b.timestamp_unix_ms||a.sequence-b.sequence)){
        if(!actual(event)&&!logActivity(event))continue;
        const previous=this.sequences.get(event.process_instance_id)||0;
        if(event.sequence<=previous)continue;
        this.sequences.set(event.process_instance_id,event.sequence);
        if(this.sequences.size>32)this.sequences.delete(this.sequences.keys().next().value);
        const nodes=nodesFor(event);
        for(const node of nodes)this.last.set(node,event);
        const age=now-event.timestamp_unix_ms;
        if(logActivity(event)){
          if(!baseline&&allowPulse&&age>=-200&&age<=3000){
            for(const node of nodes)this.pulses.set(node,{event,expires:now+DISPLAY_MS});
          }
          continue; // Never infer RPC edges, success, or deployment order from logs.
        }
        const native=event.producer?.startsWith('native-')||['APIServer','FilterGateway','ActionController','PolicyManager','QosNetworkManager','NodeAgent'].includes(event.from);
        if(!baseline&&allowPulse&&age>=-200&&age<=15000&&(deployment(event)||native&&event.phase==='request')){
          // Show the first observed boundary per run, not every repeated Model deployment.
          // Full repetitions and original timestamps remain available in the console.
          const key=`${event.from}|${event.to}|${event.operation}`;
          if(!this.shown.has(key)&&this.shown.size<64){this.shown.add(key);this.pending.push(event);}
        }
        if(!important(event))continue;
        for(const node of nodes)this.results.set(node,event);
        if(native&&event.phase==='return'&&event.operation!=='ApplyNetworkClasses')continue;
        if(!baseline&&allowPulse&&age>=-200&&age<=3000){
          if(event.phase==='error'){
            const key=[event.from,event.to,event.operation,event.payload?.error_type,event.payload?.action].join('|');
            const previous=this.errors.get(key);
            if(previous&&now-previous.at<10000){
              previous.count++;for(const node of nodes)this.repeatCounts.set(node,(this.repeatCounts.get(node)||0)+1);
              continue;
            }
            this.errors.set(key,{at:now,count:1});
            if(this.errors.size>96)this.errors.delete(this.errors.keys().next().value);
          }
          const highlight={event,expires:now+DISPLAY_MS};
          for(const node of nodes)this.pulses.set(node,highlight);
          this.edges.set(`${event.from}|${event.to}|${event.phase}`,highlight);
        }
      }
      this.initialized=true;
      this.advance(now);
    }
    advance(now=Date.now()){
      if(this.active?.expires>now)return;
      this.active=null;
      if(this.pending.length)this.active={event:this.pending.shift(),expires:now+STEP_MS,step:++this.stepCount};
    }
    playback(now=Date.now()){
      this.advance(now);
      return {event:this.active?.event,step:this.active?.step||this.stepCount,pending:this.pending.length,remainingMs:this.active?Math.max(0,this.active.expires-now):0};
    }
    node(node,now=Date.now()){
      this.advance(now);
      const stage=this.active&&nodeMap[this.active.event.to]===node?this.active:null;
      const highlight=stage||this.pulses.get(node);
      const event=stage?.event||highlight?.event||this.last.get(node)||this.results.get(node);
      return {event,observed:!!event,pulsing:!!highlight&&highlight.expires>now,
        repeatCount:this.repeatCounts.get(node)||0,
        error:!!highlight&&highlight.expires>now&&highlight.event.phase==='error'};
    }
    edge(from,to,phase,correlation,now=Date.now()){
      this.advance(now);
      const stage=this.active,e=stage?.event;
      const highlight=e&&e.from===from&&e.to===to&&e.phase===phase?stage:this.edges.get(`${from}|${to}|${phase}`);
      return highlight&&highlight.expires>now&&(!correlation||highlight.event.correlation_id===correlation)?highlight.event:null;
    }
    clearHighlights(){this.pulses.clear();this.edges.clear();this.errors.clear();this.repeatCounts.clear();this.pending=[];this.shown.clear();this.active=null;this.stepCount=0;}
  }
  if(typeof module!=='undefined')module.exports={TraceActivity,actual,matches,important,DISPLAY_MS,STEP_MS};
  else root.QosTraceActivity={TraceActivity,actual,matches,important,DISPLAY_MS,STEP_MS};
})(globalThis);
