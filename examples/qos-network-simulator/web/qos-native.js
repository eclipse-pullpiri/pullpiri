/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
// Application labels preserve the existing telemetry stream IDs.
'use strict';
window.QOS_APPLICATIONS=[
  {stream:'ad',name:'EmergncyLocation',required:7,port:23101,id:'Ad'},
  {stream:'realtime',name:'VideoPhone',required:15,port:23103,id:'Realtime'},
  {stream:'ivi',name:'VideoStream',required:30,port:23102,id:'Ivi'},
  {stream:'deadline',name:'ADMapDownload',required:80,port:23104,id:'Deadline'}
];
window.renderNativeQoS=function(s){
  // Add the fourth flow to the existing allocation and cluster layout.
  for(const kind of ['desired','actual']){
    if(!document.getElementById(kind+'Deadline')){
      const bar=document.createElement('div');bar.id=kind+'Deadline';bar.style.background='#fbbf24';
      document.getElementById(kind+'Ivi').parentElement.append(bar);
    }
  }
  for(const prefix of ['','original-']){
    if(!document.getElementById(prefix+'deadline')){
      const row=document.createElement('div');row.className='row';
      const label=document.createElement('span');label.textContent='ADMapDownload';
      const value=document.createElement('b');value.id=prefix+'deadline';value.textContent='—';
      row.append(label,value);document.getElementById(prefix+'ivi').parentElement.after(row);
    }
  }
  if(s.config){
    const config={...s.config,applications:s.config.applications.map(a=>({...a}))};
    if(config.applications.length===3)config.applications.push({stream:'deadline',name:'ADMapDownload',requiredMbps:80,downloadMB:250,qosLevel:'Deadline',enabled:false});
    s.config=config;window.simulatorConfig=config;
    for(const a of window.QOS_APPLICATIONS){const c=s.config.applications.find(c=>c.stream===a.stream);if(c){a.name=c.name;a.required=c.requiredMbps;}}
  }
  const apps=window.QOS_APPLICATIONS,active=s.status==='running',paused=s.status==='paused',p=s.qosPolicy;
  if(window.qosMonitorRun!==s.runId){window.qosMonitorRun=s.runId;window.qosMonitorSamples={};}
  const format=v=>Number.isFinite(v)?v.toFixed(1):'—';
  document.querySelectorAll('.allocation-legend').forEach(legend=>{
    [...legend.children].forEach((label,index)=>label.textContent=apps[index].name);
  });
  for(const id of ['actualAd','desiredAd']){
    const track=document.getElementById(id).parentElement;
    if(!track.parentElement.querySelector('.allocation-legend')){
      const legend=document.createElement('div');legend.className='allocation-legend';
      for(const app of apps){const label=document.createElement('span');label.textContent=app.name;
        label.className=app.stream+'-legend';legend.append(label);}
      track.after(legend);
    }
  }
  let panel=document.getElementById('applicationMonitor');
  if(!panel){
    panel=document.createElement('div');panel.id='applicationMonitor';panel.className='section application-monitor';
    const title=document.createElement('h3');title.textContent='Model bandwidth';panel.append(title);
    const table=document.createElement('table');
    const head=table.createTHead(),groups=head.insertRow();groups.className='bandwidth-groups';
    for(const [label,span,kind] of [['Model requirements',2,'requirements'],['Original · No QoS',2,'original'],['Pullpiri · QoS enabled',3,'qos']]){
      const th=document.createElement('th');th.textContent=label;th.colSpan=span;th.scope='colgroup';th.className='bandwidth-'+kind;groups.append(th);
    }
    const header=head.insertRow();
    for(const label of ['Model','Max rate','Original RX','Average','Pullpiri RX (QoS)','Average','QoS Target']){
      const th=document.createElement('th');th.textContent=label;th.scope='col';header.append(th);
      th.className=header.cells.length>=5?'bandwidth-qos':header.cells.length>=3?'bandwidth-original':'bandwidth-requirements';
      if(label==='QoS Target')th.title='Applied allocation target based on the selected QoS Level and the Max rate. Not measured received payload.';
    }
    const body=table.createTBody();
    for(const app of apps){const row=body.insertRow();row.dataset.stream=app.stream;
      for(const [index,label] of [app.name,`${app.required} Mbps`,'—','—','—','—','—'].entries()){
        const cell=row.insertCell();cell.textContent=label;cell.className=index>=4?'bandwidth-qos':index>=2?'bandwidth-original':'bandwidth-requirements';
      }
    }
    panel.append(table);
    document.getElementById('livePods').parentElement.after(panel);
  }
  for(const app of apps){
    const allocation=p?.allocations?.find(a=>a.destinationPort===app.port);
    const row=panel.querySelector(`[data-stream="${app.stream}"]`);
    row.cells[0].textContent=app.name;row.cells[1].textContent=`${app.required} Mbps`;
    const cfg=s.config?.applications.find(a=>a.stream===app.stream);
    const enabled=cfg?.enabled!==false;
    row.hidden=!enabled;
    row.cells[0].title='QoS Level: '+(allocation?.level||cfg?.qosLevel||{ad:'Emergency',realtime:'Realtime',ivi:'BestEffort',deadline:'Deadline'}[app.stream]);
    for(const [branch,index] of [['original',2],['qos',4]]){
      const key=branch+app.stream;
      const sample=s.flowComparison?.find(f=>f.branch===branch&&f.stream===app.stream)?.throughputMbps;
      if(active&&!s.network?.error&&Number.isFinite(sample))window.qosMonitorSamples[key]=sample;
      const value=paused&&!s.network?.error?window.qosMonitorSamples[key]??sample:active&&!s.network?.error?sample:null;
      row.cells[index].textContent=Number.isFinite(value)?`${format(value)} Mbps`:'Not observed';
      row.cells[index].title=Number.isFinite(value)?`${value>=app.required?'Requirement met':'Below requirement'} · required RX ${app.required} Mbps`:'Receiver measurement unavailable';
      const avg=s.flowComparison?.find(f=>f.branch===branch&&f.stream===app.stream)?.averageMbps;
      row.cells[index+1].textContent=Number.isFinite(avg)?`${format(avg)} Mbps`:'—';
    }
    row.cells[6].textContent=p?.verified&&allocation?`${format(allocation.allocatedMbps)} Mbps`:'Awaiting apply';
    const desired=document.getElementById('desired'+app.id),actual=document.getElementById('actual'+app.id);
    const flow=s.flowComparison?.find(f=>f.branch==='qos'&&f.stream===app.stream);
    const measured=active&&!s.network?.error?flow?.throughputMbps??s.qos[app.stream]:null;
    const scale=Math.max(p?.budgetMbps||100,s.qos.throughput||0);
    desired.style.width=`${p?.verified&&allocation?allocation.allocatedMbps/Math.max(1,p.budgetMbps)*100:0}%`;
    actual.style.width=`${Number.isFinite(measured)?measured/scale*100:0}%`;
    for(const [prefix,branch] of [['','qos'],['original-','original']]){
      const sample=s.flowComparison?.find(f=>f.branch===branch&&f.stream===app.stream);
      const bw=active&&!s.network?.error?sample?.throughputMbps??s[branch][app.stream]:null;
      document.getElementById(prefix+app.stream).textContent=Number.isFinite(bw)?`${format(bw)} Mbps`:'—';
      const label=document.getElementById(prefix+app.stream).parentElement.querySelector('span');if(label)label.textContent=app.name;
      document.getElementById(prefix+app.stream).parentElement.hidden=!enabled;
    }
  }
  const selected=apps.filter(app=>s.config?.applications.find(a=>a.stream===app.stream)?.enabled!==false);
  const summary=values=>selected.map(app=>`${app.name} ${format(values(app))}`).join(' / ')+' Mbps';
  document.getElementById('desiredValue').textContent=p?.verified?summary(app=>p.allocations.find(a=>a.destinationPort===app.port)?.allocatedMbps):'';
  document.getElementById('actualValue').textContent=['idle','finished'].includes(s.status)?'':summary(app=>active&&!s.network?.error?s.flowComparison?.find(f=>f.branch==='qos'&&f.stream===app.stream)?.throughputMbps??s.qos[app.stream]:null);
  document.getElementById('syncBadge').textContent=s.network?.error?'QOS ERROR':p?.verified?'KERNEL SETTINGS VERIFIED':(['idle','finished'].includes(s.status)?'':'Awaiting policy');
  // Per-app requirements are already in the table; keep only a short target-vs-measured note to avoid clipping.
  document.getElementById('visualCaption').textContent=s.network?.error||'';
  // Wireless ranges and update intervals are shown in CONFIG, so they are not repeated in the allocation panel.
  document.getElementById('syncCount').hidden=true;
  document.getElementById('syncCount').textContent='';
  for(const [prefix,branch] of [['','qos'],['original-','original']]){
    const stats=document.getElementById(prefix+'map').parentElement.querySelector('.stats');
    if(!stats.classList.contains('service-downloads')){
      stats.classList.add('service-downloads');stats.replaceChildren();
      for(const app of apps){
        const card=document.createElement('div');card.className='stat';
        const label=document.createElement('small');label.textContent=app.name;
        const total=document.createElement('strong');total.id=prefix+'downloaded-'+app.stream;
        card.append(label,total);stats.append(card);
      }
    }
    for(const app of apps){
      const sample=s.flowComparison?.find(f=>f.branch===branch&&f.stream===app.stream);
      const bytes=s[branch].downloadedBytes?.[app.stream]??sample?.receivedBytes;
      document.getElementById(prefix+'downloaded-'+app.stream).textContent=Number.isSafeInteger(bytes)?`${(bytes/1e6).toFixed(2)} MB`:'—';
      document.getElementById(prefix+'downloaded-'+app.stream).previousElementSibling.textContent=app.name;
      const cfg=s.config?.applications.find(a=>a.stream===app.stream);
      const card=document.getElementById(prefix+'downloaded-'+app.stream).parentElement;
      card.hidden=cfg?.enabled===false;
      if(cfg?.qosLevel==='Deadline'&&cfg.downloadMB>0){
        const complete=Number.isSafeInteger(bytes)&&bytes>=cfg.downloadMB*1e6;
        const detail=branch==='qos'?s.deadlineReconciliation?.[app.stream]:null;
        const allocation=p?.allocations?.find(a=>a.destinationPort===app.port);
        const risk=!complete&&(s.status==='finished'||detail&&(detail.atRisk??(allocation&&allocation.allocatedMbps+.001<detail.requiredMbps)));
        document.getElementById(prefix+'downloaded-'+app.stream).textContent+=` / ${cfg.downloadMB} MB · ${complete?'Complete':risk?'At risk':'Downloading'}`;
        document.getElementById(prefix+'downloaded-'+app.stream).style.whiteSpace='normal';
        card.title=detail?`Arrival in ${detail.secondsLeft.toFixed(1)}s · needed ${detail.requiredMbps.toFixed(2)} Mbps · control ${(detail.controlMbps??detail.requiredMbps).toFixed(2)} Mbps · efficiency ${((detail.deliveryEfficiency??1)*100).toFixed(0)}%`:'';
      }
    }
    document.getElementById(prefix+'mapWarning').hidden=true;
    document.getElementById(prefix+'mapError').setAttribute('visibility','hidden');
    document.getElementById(prefix+'mapError').setAttribute('aria-hidden','true');
    document.getElementById(prefix+'map').parentElement.classList.remove('map-failure');
  }
  document.querySelector('.map-size-control').hidden=true;
  document.querySelector('.playback-control + small').textContent='Playback shortens the four driving segments. Payload totals are actual received bytes.';
  document.getElementById('transportNote').textContent='Continuous test payload (TCP/UDP): service totals are decimal MB (1 MB = 1,000,000 bytes), not real application files.';
  document.getElementById('status').classList.remove('map-failure');
  if(s.status==='finished')document.getElementById('status').textContent='Arrived · Run ended';
};