/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
'use strict';
const runtimeRoutes=[
 ['Supporting services',['state-manager','StateManager'],['resource-manager','ResourceManager'],['monitoring','MonitoringServer'],['settings','SettingsService'],['log','LogService'],['db','RocksDBService']]
];
const runtimeNames={api:'apiserver',gateway:'filtergateway','workload-controller':'actioncontroller',agent:'NodeAgent',
 'policy-manager':'policymanager','qos-manager':'qosnetworkmanager',web:'WebServer',manager:'SimulatorControl',
 'state-manager':'statemanager','resource-manager':'resourcemanager',monitoring:'monitoringserver',settings:'settingsservice',log:'logservice',db:'rocksdbservice'};
window.renderRuntimeNodes=function(state){
 let panel=document.getElementById('runtimeNodes');
 if(!panel){panel=document.createElement('div');panel.id='runtimeNodes';panel.className='runtime-nodes';
 const kernel=document.querySelector('#traceOverview .kernel-route');
 if(kernel)kernel.before(panel);else document.getElementById('traceOverview').append(panel);}
 if(!panel.dataset.built){
 panel.replaceChildren();
  const title=document.createElement('small');title.textContent='Supporting services · runtime status only; participation in this run is not established';panel.append(title);
 for(const [label,...nodes] of runtimeRoutes){
  const lane=document.createElement('section');lane.className='runtime-lane';
  const heading=document.createElement('h3');heading.textContent=label;lane.append(heading);
  for(const [key,name] of nodes){
    const button=document.createElement('button');button.className='runtime-step';button.dataset.serviceKey=key;button.dataset.traceNode=key;
   const title=document.createElement('b');title.textContent=name;
   const status=document.createElement('small');status.className='runtime-status';status.textContent='Not observed';
   const event=document.createElement('small');event.className='runtime-event';event.textContent='No captured call';
   button.append(title,status,event);button.onclick=()=>{
    const observed=window.runtimeLatestState?.runtimeNodes?.find(n=>n.name===runtimeNames[key]);
    document.getElementById('payloadDetails').open=true;document.getElementById('tracePayload').textContent=JSON.stringify({node:name,observation:observed||null,events:(window.runtimeLatestState?.trace||[]).filter(e=>QosTraceActivity.matches(e,key)).slice(-10)},null,2);
   };lane.append(button);
  }panel.append(lane);
 }panel.dataset.built='true';
 }
 window.runtimeLatestState=state;
 document.querySelectorAll('#runtimeNodes .runtime-step').forEach(button=>{
   const observation=state.runtimeNodes?.find(n=>n.name===runtimeNames[button.dataset.serviceKey]);
  button.querySelector('.runtime-status').textContent=observation?observation.status+' · '+observation.source:'Not observed';
 });
 // Raw service logs belong to the explicit service selection, not the pinned
 // Internal call sequence: unrelated updates must not replace its context.
};