/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
'use strict';
const path=require('node:path');
const fs=require('node:fs');
const crypto=require('node:crypto');
const webEvents=require('./web_events');

// The Web bridge calls external simulator management. Product QoS has no run API.
class PullpiriController{
  constructor(options={}){
    this.endpoint=options.endpoint||process.env.PULLPIRI_QOS_SIM_ENDPOINT||'http://127.0.0.1:50092';
    const uri=new URL(this.endpoint);
    if(uri.protocol!=='http:'||!['127.0.0.1','localhost','[::1]'].includes(uri.hostname))
      throw new Error('External simulator bridge requires a loopback HTTP endpoint');
    this.fetch=options.fetch||fetch;this.raw=null;this.error='Waiting for external traffic simulator';
    this.runId=crypto.randomUUID();
    this.directory=options.directory||process.env.PULLPIRI_RECEIVER_DIR||'/run/pullpiri/network';
  }
  async request(action,body={}){
    const perform=async()=>{
    const response=await this.fetch(`${this.endpoint}/${action}`,action==='state'?{signal:AbortSignal.timeout(120000)}:
      {method:'POST',headers:{'Content-Type':'application/json',
        ...(webEvents.correlation()?{'X-Pullpiri-Parent-Correlation':webEvents.correlation()}:{}),
        ...(webEvents.startedMs()?{'X-Pullpiri-Trace-Start-Unix-Ms':String(webEvents.startedMs())}:{})},
        body:JSON.stringify(body),signal:AbortSignal.timeout(180000)});
    const value=await response.json();
    if(!response.ok)throw new Error(value.error||`External simulator HTTP ${response.status}`);
    if(value.source!=='external-tcp-simulator')throw new Error('Unexpected external simulator state source');
    if((value.observed_unix_ms||0)<(this.raw?.observed_unix_ms||0))return this.state();
    this.raw=value;this.error=null;if(value.run_id)this.runId=value.run_id;
    return this.state();
    };
    return action==='state'?perform():webEvents.call(action,perform);
  }
  async tick(){try{await this.request('state');}catch(error){this.error=error.message;}}
  async command(action,body={}){
    if(!['start','pause','resume','stop','reset','apply'].includes(action))throw new Error('Unknown simulator command');
    if(action==='start'){
      // Check the manager protocol before sending a workload command.
      await this.request('state');
      if(this.raw?.runtime_version!=='qos-levels-v1')
        throw new Error('Unsupported QosNetworkManager runtime version. Deploy compatible product and SimulatorControl services before Start.');
      if(body.config?.applications?.length===4&&!this.raw?.deadline_supported){
        const apps=body.config.applications;
        if(apps[3].enabled!==false||apps.slice(0,3).some(a=>a.enabled===false||a.qosLevel==='Deadline'))
          throw new Error('Deadline deployment is pending: the QoS Manager does not support the requested Model configuration. Check product service and SimulatorControl compatibility.');
        body={...body,config:{...body.config,applications:apps.slice(0,3).map(({enabled,...app})=>app)}};
      }
      const bytes=body.totalBytes??1_150_000_000,rate=body.playbackRate??1,speed=body.speed??120;
      if(!Number.isSafeInteger(bytes)||bytes<1_000_000||bytes>1_000_000_000_000||bytes%1_000_000)
        throw new Error('MAP size must be 1..1000000 integer MB (MB = 1000000 bytes)');
      if(![1,5,10].includes(rate))throw new Error('Invalid playback rate');
      if(!Number.isFinite(speed)||speed<10||speed>150)throw new Error('Invalid speed');
    }
    await this.request(action,body);
    if(action==='reset')this.runId=crypto.randomUUID();
    return this.state();
  }
  emit(){}
  progress(branch){
    const r=this.raw,total=(r?.total_bytes||1_150_000_000)/1e6;
    if(r?.config)return {remaining:0,progress:0,progressAvailable:false,progressError:null};
    if(!r?.run_id)return {remaining:total,progress:0,progressAvailable:false,progressError:null};
    try{
      const value=JSON.parse(fs.readFileSync(path.join(this.directory,branch+'-ad.json'),'utf8'));
      if(r.status==='deploying'&&value.run_id!==r.run_id)
        return {remaining:total,progress:0,progressAvailable:false,progressError:'Waiting for receiver Ready'};
      if(value.run_id!==r.run_id||value.target_bytes!==r.total_bytes||!Number.isSafeInteger(value.received_bytes)||value.received_bytes<0)
        throw new Error('Wrong run, MAP goal or malformed payload counter');
      if(r.status==='running'&&Date.now()-value.updated_unix_ms>3000)throw new Error('Stale payload counter');
      const received=Math.min(value.received_bytes,r.total_bytes);
      return {remaining:(r.total_bytes-received)/1e6,progress:received/r.total_bytes,progressAvailable:true,progressError:null};
    }catch(error){return {remaining:total,progress:0,progressAvailable:false,
      progressError:r.status==='deploying'&&error.code==='ENOENT'?'Waiting for receiver Ready':error.message};}
  }
  state(){
    const r=this.raw,rawQ=r?.run_id?r.qos_manager:null,elapsed=r?.time||0,duration=r?.duration_seconds||300,total=(r?.total_bytes||1_150_000_000)/1e6;
    const observedMs=rawQ?.measurementUnixMs??rawQ?.measurement_unix_ms;
    const fresh=r?.status!=='deploying'&&(!r?.measurement_started_unix_ms||observedMs>=r.measurement_started_unix_ms);
    const q=rawQ?{...rawQ,input:fresh?rawQ.input:null,output:fresh?rawQ.output:null,
      measurement_unix_ms:fresh?observedMs:null}:null;
    const unavailable=!!this.error||!!r?.error;
    const measured=branch=>branch==='qos'?fresh:r?.status!=='deploying'
      &&(!r?.measurement_started_unix_ms||r.original?.measurement_unix_ms>=r.measurement_started_unix_ms);
    const downloads=branch=>Object.fromEntries(['ad','realtime','ivi','deadline'].map(stream=>{
      const flow=r?.run_id&&r.status!=='deploying'?r.flow_comparison?.find(f=>f.branch===branch&&f.stream===stream):null;
      return [stream,Number.isSafeInteger(flow?.receivedBytes)&&flow.receivedBytes>=0?flow.receivedBytes:null];
    }));
    // Vehicle speed and ETA come from the DDS Receiver; ETA is real drive time, scaled to the playback clock.
    const v=r?.vehicle&&!r.vehicle.error&&Number.isFinite(r.vehicle.etaSeconds)?r.vehicle:null;
    const rate=r?.playback_rate||1,mean=r?.config?(r.config.speedMinKmh+r.config.speedMaxKmh)/2:null;
    const traffic=branch=>({...this.progress(branch),time:elapsed,duration,total,
      speed:Number.isFinite(v?.speedKmh)?Math.round(v.speedKmh*10)/10:r?.speed||120,
      etaSeconds:v?v.etaSeconds/rate:null,etaSource:v?'dds':'clock',
      capacity:r?.wireless?.[branch+'_configured_mbps']??null,network:r?.radio?.technology||'External wireless',bars:r?.radio?.bars||0,
      ad:unavailable||!r?.run_id||!measured(branch)?null:r?.[branch]?.ad??null,
       realtime:unavailable||!r?.run_id||!measured(branch)?null:r?.[branch]?.realtime??null,
      ivi:unavailable||!r?.run_id||!measured(branch)?null:r?.[branch]?.ivi??null,
      deadline:unavailable||!r?.run_id||!measured(branch)?null:r?.[branch]?.deadline??null,
      throughput:unavailable||!r?.run_id||!measured(branch)?null:r?.[branch]?.throughput??null,
      downloadedBytes:downloads(branch),
      measurementUnixMs:branch==='qos'?q?.measurement_unix_ms:r?.original?.measurement_unix_ms,
      sampleSeconds:branch==='qos'?q?.input?.sample_seconds:r?.original?.sample_seconds,
      limited:branch==='qos'&&q?.policy?.mode==='CONSTRAINED',
      appliedLimited:branch==='qos'&&q?.policy?.mode==='CONSTRAINED'&&!!q?.policy?.verified,
      reconcilePhase:q?.phase||'unavailable',convergences:0,cycles:0,iviOverride:false,manualDrifts:0,
      finished:r?.status==='finished',distance:v&&mean?Math.max(0,v.etaSeconds*mean/3600):r?.config?Math.max(0,r.config.borderKm*(1-elapsed/duration)):(r?.speed||120)/3600*Math.max(0,duration-elapsed)});
    return {runId:this.runId,mode:'pullpiri',status:r?.status||'unavailable',stage:4,
      qos:traffic('qos'),original:traffic('original'),events:[],trace:r?.trace||[],
      deployment:r?.deployment,startup:r?.startup,
      traceCollection:r?.trace_collection||{source:'journal · actual internal call log',error:'Trace collector not yet connected'},
      network:{...q,source:r?.qos_manager?.source,run_id:r?.run_id,time:elapsed,total_bytes:r?.total_bytes,duration_seconds:duration,playback_rate:r?.playback_rate||1,
        wireless:r?.wireless,radio:r?.radio,error:this.error||r?.error||q?.error||null},
      podMonitoring:r?.pod_monitoring||{enabled:false,pods:[],stats:[]},
       flowComparison:r?.flow_comparison||[],
       qosPolicy:r?.qos_manager?.policy||null,
       runtimeVersion:r?.runtime_version||'legacy-deployment',
       config:r?.config,
        deadlineReconciliation:r?.deadline_reconciliation||{},
        vehicle:r?.vehicle||null,
       runtimeNodes:r?.runtime_nodes||[],
        capabilities:{pullpiri:true,tc:true,dds:false,deadline:!!r?.deadline_supported,tcpSources:2*(r?.config?.applications.filter(a=>a.enabled!==false).length??4)}};
  }
}
module.exports=PullpiriController;
