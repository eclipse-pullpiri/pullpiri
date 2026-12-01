/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/

/**
 * Render paired drive, transfer, and allocation views with shared UI controls.
 * Supplies visualization helpers reused by the authoritative backend subscription.
 * Requires the page elements and simulation module to be loaded before execution.
 */
'use strict';
const sim = new Simulation();
// Paired counterfactual: identical inputs, but no automatic policy enforcement.
const originalSim = new Simulation();
originalSim.disturb();
const drivingPanel = document.querySelector('main > .panel');
const comparison = document.createElement('div');
comparison.className = 'driving-comparison';
drivingPanel.before(comparison);
const originalPanel = drivingPanel.cloneNode(true);
originalPanel.querySelectorAll('[id]').forEach(el => { el.id = `original-${el.id}`; });
originalPanel.querySelectorAll('[href^="#"]').forEach(el => {
  el.setAttribute('href', `#original-${el.getAttribute('href').slice(1)}`);
});
originalPanel.querySelectorAll('[fill^="url(#"]').forEach(el => {
  el.setAttribute('fill', el.getAttribute('fill').replace('url(#', 'url(#original-'));
});
originalPanel.querySelector('.panel-title').textContent = 'Original · No QoS';
drivingPanel.querySelector('.panel-title').textContent = 'Pullpiri · QoS enabled';
comparison.append(originalPanel, drivingPanel);
let running = false, started = false, budget = 0, last = performance.now(), history = [], seen = 0;
let deploying = false, deploymentTime = 0, deploymentStep = -1, removingAt = null, removed = false;
const pulseUntil = new Map();
const deploymentStages = [
  ['Registering artifacts', ['API Server','RocksDBService'], null],
  ['Deploying demo-control-web', ['ActionController','NodeAgent'], 'webCard'],
  ['Deploying ad-map', ['ActionController','NodeAgent','ResourceManager'], 'adCard'],
  ['Deploying ivi-traffic', ['ActionController','NodeAgent'], 'iviCard'],
  ['All Pods Ready · Departure enabled', ['StateManager','FilterGateway'], null]
];
const services = ['API Server','FilterGateway','ActionController','NodeAgent','StateManager','PolicyManager','ResourceManager','MonitoringServer','RocksDBService','SettingsService','LogService'];
$('nodes').innerHTML = services.map(name => `<div class="node" data-module="${name}"><span>${name}</span><span class="dot">Idle</span></div>`).join('');
function clock(t) { return `${Math.floor(t / 60).toString().padStart(2,'0')}:${Math.floor(t % 60).toString().padStart(2,'0')}`; }
// Prefer the DDS-received ETA (already scaled to the playback clock); fall back to the run clock.
function etaText(s) { return Number.isFinite(s.etaSeconds) ? `ETA ${clock(Math.max(0,s.etaSeconds))} · DDS` : `ETA ${clock(Math.max(0,(s.duration||300)-s.time))}`; }
function downloadDetails(s) {
  if (s.remaining === 0) return 'Complete · ETA 00:00';
  if (s.finished) return 'Incomplete · Download stopped';
  if (!s.ad) return '0.0 Mbps · ETA —';
  return `${s.ad.toFixed(1)} Mbps · ETA ${clock(Math.ceil(s.remaining * 8 / s.ad))}`;
}
function renderMapWarning(prefix,s) {
  if(window.BACKEND_MODE&&document.getElementById(prefix+'map').parentElement.querySelector('.service-downloads'))return;
  const failed=s.finished&&s.progressAvailable!==false&&s.remaining>0;
  const warning=$(`${prefix}mapWarning`);
  warning.hidden=!failed;
  warning.textContent=failed?`⚠ Border reached · Location MAP DOWNLOAD INCOMPLETE · ${s.remaining.toFixed(1)} MB remaining`:'';
  $(`${prefix}map`).closest('.panel').classList.toggle('map-failure',failed);
}
function log(message, modules = []) {
  for (const name of modules) pulseUntil.set(name, performance.now() + 2400);
  appendSimulationEvent(sim.time, message);
}
function renderOriginal(fraction) {
  const s = window.BACKEND_MODE && originalSim.snapshot?.duration ? originalSim.snapshot : originalSim.state();
  const active = started && !deploying && !s.finished;
  renderMapWarning('original-',s);
  const el = id => $(`original-${id}`);
  el('carSpeed').textContent = `${started && !deploying && !s.finished ? s.speed : 0} km/h`;
  el('network').textContent = s.network;
  el('bars').innerHTML = Array.from({length:5}, (_,i) => `<i class="${i<s.bars?'on':''}" style="height:${4+i*3}px"></i>`).join('');
  for (const [id,key] of [['throughput','throughput'],['ivi','ivi'],['ad','ad']])
    el(id).textContent = `${active ? (s[key]||0).toFixed(1) : '0.0'} Mbps`;
  el('distance').textContent = `Border in ${s.distance.toFixed(2)} km · ${etaText(s)}`;
  if(el('percent'))el('percent').textContent = `${(s.progress*100).toFixed(1)}%`;
  if(el('progress'))el('progress').style.width = `${s.progress*100}%`;
  if(el('remaining'))el('remaining').textContent = `${s.remaining.toFixed(1)} MB`;
  if(el('downloadEta'))el('downloadEta').textContent = downloadDetails(s);
  const road = el('road'), length = road.getTotalLength();
  const t = Math.min(1,(s.time+(running?fraction:0))/(s.duration||300));
  const a = road.getPointAtLength(length*t), b = road.getPointAtLength(Math.min(length,length*t+1));
  el('car').setAttribute('transform',`translate(${a.x},${a.y}) rotate(${Math.atan2(b.y-a.y,b.x-a.x)*180/Math.PI+90})`);
  el('mapError').setAttribute('transform',`translate(${Math.min(465,a.x+23)},${a.y-25})`);
  el('mapError').setAttribute('visibility',s.finished&&s.progressAvailable!==false&&s.remaining>0?'visible':'hidden');
  el('mapError').setAttribute('aria-hidden',String(!(s.finished&&s.progressAvailable!==false&&s.remaining>0)));
  positionCluster(el('map'),el('cluster'),el('car'));
}
function positionCluster(map,cluster,car) {
  const m=map.getBoundingClientRect(), c=car.getBoundingClientRect();
  const w=cluster.offsetWidth,h=cluster.offsetHeight,inset=8,gap=14;
  const x=(c.left+c.right)/2-m.left,y=(c.top+c.bottom)/2-m.top;
  const clamp=(v,max)=>Math.max(inset,Math.min(v,max));
  const candidates=[
    [x-w/2,c.top-m.top-h-gap],[x-w/2,c.bottom-m.top+gap],
    [c.right-m.left+gap,y-h/2],[c.left-m.left-w-gap,y-h/2],
    [inset,inset],[m.width-w-inset,inset],
    [inset,m.height-h-inset],[m.width-w-inset,m.height-h-inset]
  ].map(([left,top])=>[clamp(left,map.clientWidth-w-inset),clamp(top,map.clientHeight-h-inset)]);
  const score=([left,top])=>{
    const overlap=Math.max(0,Math.min(left+w,c.right-m.left+gap)-Math.max(left,c.left-m.left-gap))*
      Math.max(0,Math.min(top+h,c.bottom-m.top+gap)-Math.max(top,c.top-m.top-gap));
    return overlap*100000+Math.hypot(left+w/2-x,top+h/2-y);
  };
  candidates.sort((a,b)=>score(a)-score(b));
  cluster.style.left=`${candidates[0][0]}px`;cluster.style.top=`${candidates[0][1]}px`;
}
function render(fraction = 0) {
  const s = window.BACKEND_MODE && sim.snapshot?.duration ? sim.snapshot : sim.state();
  const active = started && !deploying && !s.finished;
  renderMapWarning('',s);
  renderOriginal(fraction);
  renderQoS(s, active);
  $('clock').textContent=`${clock(s.time)} / 05:00`;
  $('status').textContent=s.finished ? (s.remaining===0?'Border reached · HD map complete':'Border reached · HD map incomplete') : running ? (s.remaining===0?'AD complete · IVI / driving continue':s.limited?'Scenario 2 · IVI limited':s.cycles?'Scenario 3 · Restored':'Scenario 1 · Normal') : started?'Paused':'Idle';
  $('speed').disabled=started;
  $('start').disabled=deploying || running || s.finished;
  $('pause').disabled=deploying || !running;
  if(deploying) $('status').textContent='Before departure · Deploying Pods';
  $('carSpeed').textContent=`${started && !deploying && !s.finished ? s.speed : 0} km/h`;
  $('network').textContent=s.network;
  $('throughput').textContent=`${active?(s.throughput||0).toFixed(1):'0.0'} Mbps`;
  $('bars').innerHTML=Array.from({length:5},(_,i)=>`<i class="${i<s.bars?'on':''}" style="height:${4+i*3}px"></i>`).join('');
  $('ivi').textContent=`${active?(s.ivi||0).toFixed(1):'0.0'} Mbps`;
  $('ad').textContent=`${active?(s.ad||0).toFixed(1):'0.0'} Mbps`;
  $('distance').textContent=`Border in ${s.distance.toFixed(2)} km · ${etaText(s)}`;
  if($('percent'))$('percent').textContent=`${(s.progress*100).toFixed(1)}%`;
  if($('progress'))$('progress').style.width=`${s.progress*100}%`;
  if($('remaining'))$('remaining').textContent=`${s.remaining.toFixed(1)} MB`;
  if($('downloadEta'))$('downloadEta').textContent=downloadDetails(s);
  if(s.iviOverride&&!s.finished) {
    $('status').textContent=running?'Manual override · IVI unlimited':'Paused · IVI override active';
  }
  $('webPod').textContent=started?'Running · Simulated':'Idle';
  $('adPod').textContent=!started?'Idle':s.remaining===0?'Completed · Simulated':s.finished?'DeadlineMiss · Simulated':'Running · Simulated';
  $('iviPod').textContent=s.finished?'Stopped · Simulated':started?(s.appliedLimited?'Throttled · Simulated':'Running · Simulated'):'Idle';
  if(deploying) {
    ['web','ad','ivi'].forEach((name,i)=>{const ready=deploymentStep>i+1,visible=deploymentStep>=i+1;$(name+'Pod').textContent=ready?'Ready · Simulated':visible?'ContainerCreating · Simulated':'Idle';$(name+'Card').classList.toggle('loading',visible&&!ready);});
  }
  if(removingAt !== null && !removed) $('adPod').textContent='Terminating · Simulated';
  if(started && !deploying) $('deployment').textContent=removed?'AD Pod removed · IVI/Web retained':removingAt!==null?'AD complete → Removing Pod · IVI/driving continue':'3 Pods Ready · Driving';
  if(s.finished) $('deployment').textContent='Border reached · Web retained';
  document.querySelectorAll('.node').forEach(el=>{const lit=(pulseUntil.get(el.dataset.module)||0)>performance.now();el.classList.toggle('active',lit);el.querySelector('.dot').textContent=lit?'● Active':started?'● Ready':'Idle';});
  // Border is at the endpoint of the route, not below it.
  const road=$('road'),length=road.getTotalLength();
  const p=Math.min(1,(s.time+(running?fraction:0))/(s.duration||300)), a=road.getPointAtLength(length*p),b=road.getPointAtLength(Math.min(length,length*p+1));
  $('car').setAttribute('transform',`translate(${a.x},${a.y}) rotate(${Math.atan2(b.y-a.y,b.x-a.x)*180/Math.PI+90})`);
  const mapFailed = s.finished && s.progressAvailable!==false && s.remaining > 0;
  $('mapError').setAttribute('transform', `translate(${Math.min(465,a.x+23)},${a.y-25})`);
  $('mapError').setAttribute('visibility', mapFailed ? 'visible' : 'hidden');
  $('mapError').setAttribute('aria-hidden', String(!mapFailed));
  // Use rendered pixel bounds: the map is resized independently of its SVG viewBox.
  positionCluster($('map'),$('cluster'),$('car'));
}
$('start').onclick=()=>{
  if(sim.finished||deploying)return;
  if(!started){sim.reset($('speed').value);originalSim.reset($('speed').value);originalSim.disturb();started=true;deploying=true;deploymentTime=0;deploymentStep=-1;log('Deploying Pods before departure (simulated)', ['API Server']);return;}
  running=true;last=performance.now();render();
};
$('pause').onclick=()=>{running=false;render();};
$('reset').onclick=()=>{running=false;started=false;deploying=false;deploymentTime=0;deploymentStep=-1;removingAt=null;removed=false;pulseUntil.clear();resetEngineering();['webCard','adCard','iviCard'].forEach(id=>{$(id).hidden=true;$(id).classList.remove('loading','removing');});$('deployment').textContent='Start registers and deploys Pods; driving begins after Ready.';budget=0;history=[];seen=0;sim.reset($('speed').value);originalSim.reset($('speed').value);originalSim.disturb();log('Reset · Ready to run');render();};
$('speed').onchange=()=>{if(!started){sim.reset($('speed').value);originalSim.reset($('speed').value);originalSim.disturb();render();}};
function frame(now){
  const dt=Math.min(1,(now-last)/1000);last=now;
  if(deploying){
    deploymentTime+=dt;
    const step=Math.min(4,Math.floor(deploymentTime/1.2));
    if(step!==deploymentStep){deploymentStep=step;const [message,modules,card]=deploymentStages[step];if(card)$(card).hidden=false;$('deployment').textContent=message;log(message+' (Simulated)',modules);}
    if(deploymentTime>=6){deploying=false;running=true;document.querySelectorAll('.pod').forEach(el=>el.classList.remove('loading'));log('3 Pods deployed · Vehicle departing', ['FilterGateway','ActionController','StateManager']);}
  }
  if(removingAt!==null&&!removed&&now-removingAt>=1600){removed=true;$('adCard').hidden=true;log('ad-map Pod removed · IVI/Web retained', ['NodeAgent','StateManager','API Server']);}
  if(running){const slow=$('holdMismatch').checked&&(sim.limited!==sim.appliedLimited||sim.reconcilePhase!=='synced');budget+=dt*(slow?1:Number($('rate').value));while(budget>=1&&!sim.finished){budget--;const s=sim.tick();originalSim.tick();updateEngineering(s);history.push(s);history=history.slice(-90);while(seen<sim.transitions.length){const e=sim.transitions[seen++];if(e.type==='mapComplete'){removingAt=now;$('adCard').classList.add('removing');log('AD map complete → Request ad-map Pod removal · IVI/driving continue',['ActionController','NodeAgent','StateManager']);}else log(e.type==='limit'?'Target changed → Request IVI limit (simulated)':e.type==='restore'?'Target changed → Request normal allocation (simulated)':e.type==='drift'?'Manual override active · Target unchanged (simulated)':'QoS cleanup (simulated)',['ActionController','StateManager']);}if(s.time%5===0)log('Collect throughput · Update state (simulated)',['MonitoringServer','NodeAgent']);if(s.finished){running=false;log(s.remaining===0?`Border reached · HD map complete · ${s.cycles} cycles · Web retained / Traffic stopped`:'Border reached · HD map incomplete',['ActionController','StateManager']);}if($('holdMismatch').checked&&s.reconcilePhase!=='synced'){budget=0;break;}}}
  render(budget);requestAnimationFrame(frame);
}
function renderQoS(s, active) {
  if(window.BACKEND_MODE)return;
  const capacity=s.capacity;
  const desiredIvi=s.limited?Math.min(3,capacity*.1):Math.min(36,capacity*.65);
  const desiredAd=s.remaining>0?Math.min(capacity-desiredIvi,s.remaining*8):0;
  const mismatch=s.limited!==s.appliedLimited;
  document.querySelector('.reconcile-scene').classList.toggle('mismatch',active&&mismatch);
  for(const [id,value] of [['desiredAd',desiredAd],['desiredIvi',desiredIvi],['actualAd',s.ad||0],['actualIvi',s.ivi||0]]) $(id).style.width=`${active?value/capacity*100:0}%`;
  $('desiredValue').textContent=active?`AD ${desiredAd.toFixed(1)} / IVI ${desiredIvi.toFixed(1)} Mbps`:'Allocation shown during driving';
  $('actualValue').textContent=active?`AD ${(s.ad||0).toFixed(1)} / IVI ${(s.ivi||0).toFixed(1)} Mbps`:'Allocation shown during driving';
  $('syncBadge').textContent=!active?'Awaiting drive / Finished':mismatch?'POLICY NOT APPLIED':'QOS SETTINGS APPLIED';
  $('visualCaption').textContent=!active?'Press Start to begin the MAP / IVI demo.':'QoS settings follow input bandwidth; MAP progress is display-only.';
  $('syncCount').textContent='QoS application, readback and actual traffic are separate evidence';
  if(s.iviOverride) {
    $('syncBadge').textContent='MANUAL OVERRIDE';
    $('visualCaption').textContent=s.finished
      ? s.remaining>0?`Border reached: HD map incomplete · ${s.remaining.toFixed(1)} MB remaining.`:'Border reached: HD map complete despite the override.'
      : 'IVI unrestricted until Reset · Automatic enforcement blocked.';
  } else if(s.finished) {
    $('visualCaption').textContent=s.remaining>0?'Border reached: HD map incomplete.':'Border reached: HD map download complete.';
  }
}
if (!window.BACKEND_MODE) { log('Ready · Driving scenario + QoS preview');render();requestAnimationFrame(frame); }