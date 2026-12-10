/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
'use strict';
let backendState=null,backendRun=null;
const liveBadge=document.querySelector('header > .badge');
$('rate').value='1';$('holdMismatch').checked=false;$('holdMismatch').disabled=true;

async function backendCommand(action){
  if(backendCommand.busy)return;
  backendCommand.busy=true;
  ['start','pause','reset'].forEach(id=>$(id).disabled=true);
  try{
    if(action==='start'){
      const selected=window.simulatorConfig.applications.filter(a=>a.enabled!==false);
      if(!selected.length)throw new Error('Select at least one application to Deploy');
      if(selected.some(a=>a.qosLevel==='Deadline'&&!(a.downloadMB>0))){
        window.alert('Deadline simulation requires Download (MB) of at least 1 MB.');return;
      }
    }
    const map=Number($('mapSize').value);
    if(action==='start'&&(!Number.isInteger(map)||map<1||map>1000000))
      throw new Error('MAP size: integer 1..1000000 MB (1 MB = 1000000 bytes)');
    const body=JSON.stringify({runId:backendState?.runId,speed:Number($('speed').value),
      playbackRate:Number($('rate').value),totalBytes:map*1000000,
      ...(action==='start'?{config:window.simulatorConfig}:{})});
    let response,data;
    for(let attempt=0;attempt<1200;attempt++){
      response=await fetch(`/api/runs/${action}`,{method:'POST',headers:{'Content-Type':'application/json'},body});
      data=await response.json();
      if(response.status===409&&data.error==='Stale run ID'){
        acceptState(await(await fetch('/api/state')).json());
        if(action==='reset'||action==='stop')continue;
      }
      if(response.status!==409||!data.error?.includes('operation in progress'))break;
      await new Promise(resolve=>setTimeout(resolve,200));
    }
    if(!response.ok)throw new Error(data.error);
    if(action==='reset')window.clearYamlHistoryView();
    backendCommand.error=null;
    acceptState(data);
  }catch(error){backendCommand.error=error.message;}
  finally{
    backendCommand.busy=false;
    if(backendState)acceptState(backendState);
    if(backendCommand.error)liveBadge.textContent=backendCommand.error;
  }
}

function acceptState(data){
  window.backendPaused=data.status==='paused';
  // Pause skips the screen refresh below, so update the activity lights first to avoid stale state.
  refreshSimulatorActivity(data.status);
  if(data.status==='paused'&&backendState?.runId===data.runId&&['running','paused'].includes(backendState.status)){
    backendState={...backendState,status:'paused'};
    $('status').textContent='Paused';$('pause').disabled=true;$('start').textContent='Resume';
    $('start').disabled=!!backendCommand.busy;$('reset').disabled=!!backendCommand.busy;return;
  }
  if($('configButton'))$('configButton').disabled=data.status!=='idle';
  backendState=data;
  if(backendRun!==data.runId){backendRun=data.runId;history=[];resetEngineering();}
  Object.assign(sim,data.qos);sim.snapshot=data.qos;
  Object.assign(originalSim,data.original);originalSim.snapshot=data.original;
  running=false;deploying=false;started=data.status!=='idle';removed=false;removingAt=null;
  trace.events=data.trace||[];trace.sequence=trace.events.at(-1)?.id||0;trace.current=trace.events.at(-1)||null;
  trace.collection=data.traceCollection;
  trace.runStatus=data.status;
  renderEngineering();
  if(!history.length||history.at(-1).time!==data.qos.time){history.push(data.qos);history=history.slice(-90);}
  render();
  const n=data.network||{},active=data.status==='running',paused=data.status==='paused';
  const available=!n.error;
  if(data.mode==='pullpiri'){
    ['webCard','adCard','iviCard'].forEach(id=>$(id).hidden=true);
    const apps=(data.status==='idle'?window.simulatorConfig:data.config)?.applications||window.simulatorConfig.applications;
    const sources=2*apps.filter(a=>a.enabled!==false).length;
    const actualSources=data.podMonitoring?.tcpSourceCount||0;
    liveBadge.textContent=backendCommand.error|| (n.error?`QoS error · ${n.error}`:`Traffic Generator · ${sources} Sources planned / ${actualSources} active · External wireless / internal QoS`);
    liveBadge.title=data.capabilities?.deadline===false?'The QoS Manager does not support Deadline. Check service compatibility.':'';
    $('status').textContent=data.status==='finished'?'Border reached · Run ended':data.status;
    for(const [prefix,s] of [['',data.qos],['original-',data.original]]){
      for(const key of ['ad','realtime','ivi','throughput'])
        $(`${prefix}${key}`).textContent=Number.isFinite(s[key])&&(data.runtimeVersion!=='qos-levels-v1'||active&&!n.error)?`${s[key].toFixed(1)} Mbps`:'—';
      $(`${prefix}network`).textContent=n.radio?.technology?`${n.radio.technology} SIM`:'Measured input';
      const configured=prefix?n.wireless?.original_configured_mbps:n.wireless?.qos_configured_mbps;
      $(`${prefix}network`).textContent+=Number.isFinite(configured)?` · capacity ${configured} Mbps`:' · capacity unavailable';
      $(`${prefix}throughput`).title='Delivered Location + VideoPhone + IVI payload; not wireless capacity';
      if(s.measurementUnixMs)$(`${prefix}throughput`).title=
        `Class sample ending ${new Date(s.measurementUnixMs).toISOString()} (${s.sampleSeconds?.toFixed(2)??'—'}s window). Wireless label is current configuration; transitions may fall within this sample.`;
      $(`${prefix}bars`).innerHTML=n.radio?.bars?
        Array.from({length:5},(_,i)=>`<i class="${i<n.radio.bars?'on':''}" style="height:${4+i*3}px"></i>`).join(''):'RF N/A';
      $(`${prefix}bars`).title='External simulator display only; not used by QoS control';
      $(`${prefix}carSpeed`).textContent=`${active?s.speed:0} km/h`;
      if(!s.progressAvailable&&$(`${prefix}percent`)){
        $(`${prefix}percent`).textContent='—';
        $(`${prefix}downloadEta`).textContent=s.progressError||'Payload progress awaiting run';
      }
    }
    const p=data.runtimeVersion==='qos-levels-v1'?null:n.policy;
    const demand=n.priority_demand;
    $('desiredValue').textContent=p?`AD setting ${p.requested_ad_mbps.toFixed(1)} / IVI setting ${p.requested_ivi_mbps.toFixed(1)} · ceil ${p.ivi_ceil_mbps.toFixed(1)} Mbps`:'Waiting for received-BW observation';
    $('actualValue').textContent=`AD ${data.qos.ad?.toFixed(1)??'—'} / IVI ${data.qos.ivi?.toFixed(1)??'—'} Mbps`;
    if(data.runtimeVersion!=='qos-levels-v1')for(const [id,value] of [['desiredAd',p?.requested_ad_mbps],['desiredIvi',p?.requested_ivi_mbps],
      ['actualAd',data.qos.ad],['actualIvi',data.qos.ivi]])
      $(id).style.width=`${p?.application_budget_mbps&&Number.isFinite(value)?Math.min(100,value/p.application_budget_mbps*100):0}%`;
    $('syncBadge').textContent=p?.verified?'KERNEL SETTINGS VERIFIED':n.phase||'Waiting';
    $('syncCount').textContent='';
    if(!active&&n.measurement_unix_ms){
      const observed=new Date(n.measurement_unix_ms).toISOString();
      $('actualValue').title=`Last measured sample ${observed}, not current traffic`;
    }
    $('visualCaption').textContent=n.error||'';
    $('clock').textContent=clock(data.qos.time);
    $('rate').disabled=data.status!=='idle'||!!backendCommand.busy;
    if(data.status!=='idle')$('rate').value=String(n.playback_rate||1);
    $('mapSize').disabled=data.status!=='idle'||!!backendCommand.busy;
    if(data.status!=='idle')$('mapSize').value=String(data.qos.total);
    $('speed').value=data.qos.speed;$('speed').disabled=data.status!=='idle';
    $('start').textContent=paused?'Resume':'Start';
    $('start').disabled=!['idle','paused'].includes(data.status)||!available||!!backendCommand.busy;
    $('pause').disabled=!active||!available||!!backendCommand.busy;
    document.querySelectorAll('.panel-title .badge').forEach(e=>{if(e.textContent==='Simulated state')e.textContent='Measured QoS';});
    document.querySelectorAll('.node').forEach(e=>{
      const observed=['ActionController'].includes(e.dataset.module);
      e.querySelector('.dot').textContent=observed?'QoS instrumentation':'RPC not captured';
    });
  }
  const monitor=data.podMonitoring;
  $('livePods').replaceChildren();
  for(const pod of monitor?.pods||[]){
    const card=document.createElement('div');card.className='pod';
    if(pod.role==='simulate'||pod.role==='send')card.classList.add('source');
    const name=document.createElement('b');name.textContent=pod.role==='simulate'?
      `WirelessNetworkSimulator · ${pod.resourceKind||'Model'}`:pod.role?.startsWith('vehicle-')?
      `VehicleDdsSimulator · ${pod.role==='vehicle-publish'?'DDS Publisher':'DDS Receiver'}`:`${pod.branch} / ${window.QOS_APPLICATIONS.find(a=>a.stream===pod.stream)?.name||pod.stream} · ${pod.role==='send'?'Traffic source':'Traffic receiver'}`;
    name.title=name.textContent;
    const state=document.createElement('span');state.className='pill';state.textContent=pod.status;
    const id=document.createElement('div');id.className='muted';id.textContent=pod.name||pod.id;
    card.append(name,state,id);$('livePods').append(card);
  }
  if(!$('livePods').children.length)$('livePods').textContent='No active simulator workers';
  const v=data.vehicle;
  $('podHealth').textContent=monitor?.error?`Native worker error: ${monitor.error}`:v?.error?`Vehicle DDS: ${v.error}`:'';
  const planned=2*((data.status==='idle'?window.simulatorConfig:data.config)?.applications||window.simulatorConfig.applications).filter(a=>a.enabled!==false).length;
  $('deployment').textContent='';
  if(data.status==='deploying'&&data.deployment){
    const d=data.deployment;
    $('deployment').textContent=`Actual Ready ${d.step}/${d.total_steps}: ${d.branch}/${window.QOS_APPLICATIONS.find(a=>a.stream===d.stream)?.name||d.stream}/${d.role} · ${d.resource_kind}. Start gate held; drive clock is stopped.`;
  }
  {const box=$('deployment').closest('.section');if(box)box.hidden=!$('deployment').textContent&&['webCard','adCard','iviCard'].every(id=>$(id).hidden);}
  const failed=[data.qos,data.original].some(s=>s.finished&&s.progressAvailable!==false&&s.remaining>0);
  $('status').classList.toggle('map-failure',failed);
  if(failed)$('status').textContent='Border reached · MAP incomplete (display only)';
  $('reset').disabled=!!backendCommand.busy;
  if(backendCommand.busy)['start','pause','reset'].forEach(id=>$(id).disabled=true);
  if(data.runtimeVersion==='qos-levels-v1')window.renderNativeQoS(data);
  if(window.renderRuntimeNodes)window.renderRuntimeNodes(data);
}
$('start').onclick=()=>backendCommand(backendState?.status==='paused'?'resume':'start');
$('pause').onclick=()=>backendCommand('pause');
$('reset').onclick=()=>backendCommand('reset');
$('speed').onchange=()=>{};
const stream=new EventSource('/api/events');
stream.addEventListener('state',event=>acceptState(JSON.parse(event.data)));
stream.onerror=()=>{liveBadge.textContent='Disconnected · Measurements unavailable';$('start').disabled=true;$('pause').disabled=true;};
