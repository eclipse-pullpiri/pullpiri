/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/

/**
 * Render QoS application/measurement events and selected payload details.
 * Distinguishes actual controller events from proposed synthetic model traces.
 * Requires the trace module and engineering panel elements supplied by the page.
 */
'use strict';
const trace = new QoSTrace();
const simulationEvents = [];
let simulationEventSequence = 0;
function appendSimulationEvent(time, message) {
  simulationEvents.push({id:`sim-${++simulationEventSequence}`,time,message,
    level:/mismatch|override|released|failed|incomplete/i.test(message)?'WARN':'INFO'});
  if(simulationEvents.length>100) simulationEvents.shift();
  renderEngineering();
}
let selectedTrace=null, traceSignature='';
let selectedTraceNode=null;
let selectedTraceSnapshot=null;
const traceActivity=new QosTraceActivity.TraceActivity();
const traceModules=['API Server','NodeAgent','MonitoringServer','StateManager','ActionController'];
const executorDetails=new Set(['KernelCounters','NetworkExecutor','tc']);
const networkModules=['NetworkService','NetworkQoS','NetworkPolicyExecutor'];
const traceMessageLimit=24, traceRowHeight=46;
// Reserve the largest layout: nested module headers plus all ten message rows.
const traceDiagramHeight=132+9*traceRowHeight+30;
function componentTraceEvents() {
  return trace.events.flatMap(event=>{
    if(event.kind==='ACTUAL'&&(!event.event_id||!event.correlation_id||!event.process_instance_id
      ||event.transport!=='journal · actual internal call log'))return [];
    const local=event.kind==='ACTUAL'&&(executorDetails.has(event.from)||executorDetails.has(event.to));
    if(local){
      // These are controller-local instrumentation, never captured module RPCs.
      if(![event.from,event.to].every(name=>name==='ActionController'||executorDetails.has(name)))return [];
      return [{...event,from:'ActionController',to:'ActionController',local:true,
        payload:{executionDetail:{from:event.from,to:event.to},data:event.payload}}];
    }
    const known=[...traceModules,...networkModules,'SimulatorControl','NetworkClient','ArtifactAPI','ExternalSimulator','RuntimeWorkers','WebServer','HttpClient','APIServer','FilterGateway','PolicyManager','QosNetworkManager','Kernel'];
    return known.includes(event.from)&&known.includes(event.to)?[event]:[];
  });
}
const svgNS='http://www.w3.org/2000/svg';
function svgNode(name,attrs,text) {
  const node=document.createElementNS(svgNS,name);
  Object.entries(attrs).forEach(([key,value])=>node.setAttribute(key,value));
  if(text!==undefined) node.textContent=text;
  return node;
}
function resetEngineering() { trace.reset(); traceActivity.clearHighlights();simulationEvents.length=0;simulationEventSequence=0;selectedTrace=null;selectedTraceNode=null;selectedTraceSnapshot=null;traceSignature='';renderEngineering();updateYamlHistoryVisibility(); }
function selectTraceNode(node){
  selectedTraceNode=node;
  const events=componentTraceEvents().filter(event=>QosTraceActivity.matches(event,node));
  selectedTrace=events.at(-1)?.id||null;
  selectedTraceSnapshot=componentTraceEvents();
  $('payloadDetails').open=true;
  renderEngineering();
  updateYamlHistoryVisibility();
}
function selectTraceEvent(id){selectedTrace=id;selectedTraceSnapshot=componentTraceEvents();$('payloadDetails').open=true;renderEngineering();}
function setTraceView(detail){
  if(detail&&selectedTrace===null){
    selectedTraceSnapshot=componentTraceEvents();
    selectedTrace=selectedTraceSnapshot.at(-1)?.id||null;
    traceSignature='';renderEngineering();
  }
  $('overviewTab').setAttribute('aria-selected',String(!detail));
  $('detailTab').setAttribute('aria-selected',String(detail));
  $('traceOverview').hidden=detail;
  $('traceDetail').hidden=!detail;
  updateYamlHistoryVisibility();
}
// Ready only means connected; light the activity indicator only while running after the start gate is released.
function refreshSimulatorActivity(status){
  const communicating=status==='running';
  document.querySelectorAll('.arch-node[data-trace-node="workloads"]').forEach(node=>{
    node.classList.toggle('is-communicating',communicating);
    const label=node.querySelector('.node-log-state');
    if(label)label.textContent=communicating?'Communication active':status==='paused'?'Communication paused':'Communication inactive';
    node.title=communicating?'Simulator traffic running after the common startup barrier release':
      status==='paused'?'Payload transmission paused':'Simulator traffic is not running';
  });
}
function refreshTraceActivity(){
  if(window.backendPaused)return;
  const now=Date.now(),selected=trace.events.find(event=>event.id===selectedTrace);
  const playback=traceActivity.playback(now),stage=playback.event;
  $('deploymentPlayback').textContent=stage?
    `Step ${playback.step} · ${stage.from} → ${stage.to} · ${stage.operation} · ${playback.pending} queued`:
    playback.step?`Observed deployment flow complete · ${playback.step} boundaries shown · actual execution was not delayed`:
    'Waiting for actual REST / YAML deployment calls';
  document.querySelectorAll('[data-trace-node]').forEach(node=>{
    const key=node.dataset.traceNode,state=traceActivity.node(key,now);
    node.classList.toggle('is-pulsing',state.pulsing);
    node.classList.toggle('is-error',state.error);
    node.classList.toggle('is-selected',key===selectedTraceNode||!!selected&&QosTraceActivity.matches(selected,key));
    node.dataset.observed=String(state.observed);
    const logActivity=state.event?.kind==='LOG_ACTIVITY';
    const text=logActivity?'Podman log activity':state.event?state.event.operation:'No observed log';
    const label=node.querySelector('.node-log-state');
    if(label)label.textContent=text;
    node.title=logActivity?'Existing container log observed; not RPC or success evidence':state.event?`${state.event.operation} · ${state.event.phase}${state.repeatCount?' · '+state.repeatCount+' repeated errors coalesced':''}`:
      'Static deployment route; no activity evidence in these journal sources';
  });
  document.querySelectorAll('[data-log-edge]').forEach(edge=>{
    const [left,right]=edge.dataset.logEdge.split('|');
    const events=[];
    for(const [from,to] of [[left,right],[right,left]])for(const phase of ['request','return','error']){
      const event=traceActivity.edge(from,to,phase,null,now);if(event)events.push(event);
    }
    const event=events.sort((a,b)=>a.timestamp_unix_ms-b.timestamp_unix_ms||a.sequence-b.sequence).at(-1);
    edge.classList.toggle('is-pulsing',!!event);
    edge.classList.toggle('is-error',event?.phase==='error');
    edge.textContent=event?(event.from===left?'→':'←'):'↔';
    edge.title=event?`${event.from} → ${event.to} · ${event.operation} · ${event.phase}`:
      'Only matching actual internal request/return events highlight this connector';
  });
  document.querySelectorAll('.message-arrow').forEach(arrow=>{
    const event=traceActivity.edge(arrow.dataset.logFrom,arrow.dataset.logTo,arrow.dataset.logPhase,
      arrow.dataset.logCorrelation,now);
    arrow.classList.toggle('is-pulsing',!!event&&event.operation===arrow.dataset.logOperation);
    arrow.classList.toggle('is-selected',arrow.dataset.eventId===selectedTrace);
  });
  // Re-apply the actual run state last so log updates do not overwrite the activity text.
  refreshSimulatorActivity(trace.runStatus);
}
function renderEngineering() {
  const collection=trace.collection;
  if(trace.runStatus!==undefined)traceActivity.ingest(trace.events,Date.now(),true);
  const signature=`${trace.sequence}/${simulationEventSequence}/${selectedTrace}/${selectedTraceNode}/${$('traceLevel').value}/${$('traceFreeze').checked}/${JSON.stringify(collection)}`;
  // The run state can change without new logs, so reflect the lights right after reload or Resume.
  if(signature===traceSignature){refreshTraceActivity();return;}
  traceSignature=signature;
  const componentEvents=componentTraceEvents();
  // Pin the operation, not an incomplete request-only copy of its lifetime.
  if(selectedTraceSnapshot){
    const pinned=selectedTraceSnapshot.find(e=>e.id===selectedTrace);
    if(pinned){
      const merged=new Map(selectedTraceSnapshot.map(e=>[e.id,e]));
      for(const event of componentEvents)if(event.cycle===pinned.cycle)merged.set(event.id,event);
      selectedTraceSnapshot=[...merged.values()];
    }
  }
  const scopedEvents=selectedTraceNode?componentEvents.filter(event=>QosTraceActivity.matches(event,selectedTraceNode)):componentEvents;
  const events=[...scopedEvents,...(selectedTraceNode?[]:simulationEvents)]
    .filter(e=>$('traceLevel').value!=='WARN'||['WARN','ERROR'].includes(e.level));
  $('traceCollectionError').hidden=!collection?.error;
  $('traceCollectionError').textContent=collection?.error?`Log collection error: ${collection.error}`:'';
  const consoleScroll=$('traceConsole').scrollTop;
  const rows=events;
  $('traceConsole').replaceChildren(...rows.map(event=>{
    const row=document.createElement('button');row.className=`trace-row ${event.level==='ERROR'?'warn':event.level.toLowerCase()}${selectedTrace===event.id?' selected':''}`;
    if(event.message) {
      row.textContent=`${String(event.time).padStart(3,'0')}s  ${event.level.padEnd(4)}  [SIM] ${event.message}`;
      row.onclick=()=>selectTraceEvent(event.id);return row;
    }
    if(event.kind==='LOG_ACTIVITY'){
      row.textContent=`${event.from} · Podman log activity · message redacted`;
      row.onclick=()=>selectTraceEvent(event.id);return row;
    }
    const correlation=event.correlation_id?.split('-op-').at(-1)||event.cycle;
    const p=event.payload||{};
    const summary=p.role?` · ${p.step?`${p.step}/${p.total_steps} `:''}${p.branch}/${p.stream}/${p.role} ${p.resource_kind||''}`:
      p.action?` · ${p.action}`:'';
    const outcome=p.ready===true?' · actual ready':p.accepted===true?' · accepted (not ready yet)':
      event.operation==='ApplyClasses'&&p.verified===true?' · kernel settings verified':'';
    row.textContent=`${event.level} op-${correlation} ${event.from} → ${event.to} ${event.operation} · ${event.event||event.kind}${summary}${outcome}`;
    row.onclick=()=>selectTraceEvent(event.id);return row;
  }));
  if(!$('traceFreeze').checked&&selectedTrace===null) $('traceConsole').scrollTop=$('traceConsole').scrollHeight;
  else $('traceConsole').scrollTop=consoleScroll;
  const detailEvents=selectedTraceSnapshot?.some(e=>e.id===selectedTrace)?selectedTraceSnapshot:componentEvents;
  const selected=[...detailEvents,...simulationEvents].find(e=>e.id===selectedTrace)||scopedEvents.at(-1);
  $('traceNodeClear').hidden=!selectedTraceNode;
  $('traceNodeScope').textContent=selectedTraceNode?`Node filter: ${selectedTraceNode}`:'All logged modules';
  $('tracePayload').textContent=selected?JSON.stringify(selected,null,2):selectedTraceNode?
    `No captured QoS journal events for ${selectedTraceNode}. This is a static, unobserved route; no activity is inferred.`:
    'Waiting: received-BW measurements, QoS application and kernel verification events appear during a run.';
  $('traceCycle').textContent=selected?(selected.message?'SIMULATION EVENT':`${selected.cycle} · ${selected.kind}`):'NO CORRELATION';
  const svg=$('sequenceDiagram');svg.replaceChildren();
  svg.append(svgNode('defs',{}));
  const marker=svgNode('marker',{id:'traceArrow',viewBox:'0 0 10 10',refX:9,refY:5,markerWidth:6,markerHeight:6,orient:'auto-start-reverse'});
  marker.append(svgNode('path',{d:'M0 0 L10 5 L0 10 Z',fill:'#86bfff'}));svg.firstChild.append(marker);
  if(selected&&!selected.message)$('traceCycle').textContent=`${selected.cycle} · ${selected.kind}`;
  const cycle=selected?.cycle;
  const chain=selected?.kind==='LOG_ACTIVITY'?[]:detailEvents.filter(e=>e.kind!=='LOG_ACTIVITY'&&e.cycle===cycle);
  const messages=chain.slice(-traceMessageLimit);
  $('traceCollectionDetails').textContent=JSON.stringify({
    collection:collection||{source:'Explicit preview: synthetic events, not journal capture'},
    selected_correlation:cycle||null,shown_events:messages.length,correlation_events:chain.length,
  },null,2);
  const native=chain.some(e=>e.producer?.startsWith('native-'));
  const internal=!native&&(chain.some(e=>networkModules.includes(e.from)||networkModules.includes(e.to))||
    (window.BACKEND_MODE&&!componentEvents.length));
  const live=window.BACKEND_MODE||componentEvents.some(e=>e.kind==='ACTUAL');
  const observedModules=[...new Set(chain.flatMap(e=>[e.from,e.to]))];
  const actualChain=chain.some(e=>e.kind==='ACTUAL');
  const modules=internal?networkModules:actualChain?observedModules:live?['ActionController']:traceModules;
  const firstMessageY=internal?132:80;
  const rowHeight=Math.min(traceRowHeight,(traceDiagramHeight-firstMessageY-30)/Math.max(1,messages.length-1));
  const diagramHeight=traceDiagramHeight;
  svg.closest('.engineering').style.setProperty('--diagram-height',`${diagramHeight}px`);
  // Fit the instrumented group to its panel without scroll gutters.
  svg.setAttribute('viewBox',`0 0 ${internal?640:actualChain?Math.max(240,modules.length*210):live?240:1040} ${diagramHeight}`);
  svg.setAttribute('preserveAspectRatio','xMinYMin meet');
  if(internal){
    svg.append(svgNode('rect',{x:1,y:1,width:638,height:diagramHeight-2,rx:9,fill:'#102034',stroke:'#61c7ff','data-owner':'ActionController'}));
    svg.append(svgNode('text',{x:18,y:19,fill:'#d5e6fb','font-size':13},'ActionController · code modules'));
    svg.append(svgNode('rect',{x:5,y:25,width:630,height:diagramHeight-30,rx:7,fill:'#12263a',stroke:'#67e8b3','data-owner':'NetworkManager'}));
    svg.append(svgNode('text',{x:22,y:44,fill:'#67e8b3','font-size':12},'NetworkManager · internal modules'));
  }
  const moduleX=index=>internal?110+index*210:95+index*210;
  modules.forEach((name,index)=>{
    const x=moduleX(index);
    const offset=internal&&index<3?48:0;
    const moduleNodes={APIServer:'api',FilterGateway:'gateway',ActionController:'workload-controller',PolicyManager:'policy-manager',QosNetworkManager:'qos-manager',NodeAgent:'agent',Kernel:'kernel',SimulatorControl:'manager',NetworkClient:'client',ArtifactAPI:'api',RuntimeWorkers:'workloads',WebServer:'web',HttpClient:'browser'};
    const key=moduleNodes[name]||name;
    const box=svgNode('g',{class:'trace-module-box','data-trace-node':key,role:'button',tabindex:0,'aria-label':`${name} logs`});
    box.append(svgNode('rect',{x:x-91,y:6+offset,width:182,height:34,rx:4,fill:'#162b44',stroke:'#3d5977'}));
    box.append(svgNode('text',{x,y:28+offset,'text-anchor':'middle',fill:'#d5e6fb','font-size':13},name));
    box.onclick=()=>selectTraceNode(key);
    box.onkeydown=event=>{if(event.key==='Enter'||event.key===' '){event.preventDefault();selectTraceNode(key);}};
    svg.append(box);
    const file={QosNetworkManager:'qosnetworkmanager/src/main.rs',NetworkService:'qosnetworkmanager/src/main.rs',
      NetworkQoS:'qos_network_levels.rs',NetworkPolicyExecutor:'qosnetworkmanager/src/main.rs'}[name];
    svg.append(svgNode('text',{x,y:51+offset,'text-anchor':'middle',fill:'#91a5bf','font-size':9},file|| (actualChain?'Observed call participant':'No captured call')));
    svg.append(svgNode('line',{x1:x,x2:x,y1:56+offset,y2:diagramHeight-8,stroke:'#35475e','stroke-dasharray':'4 5'}));
  });
  messages.forEach((event,index)=>{
    if(!modules.includes(event.from)||!modules.includes(event.to))return;
    const x1=moduleX(modules.indexOf(event.from)),x2=moduleX(modules.indexOf(event.to)),y=firstMessageY+index*rowHeight;
    const color=['WARN','ERROR'].includes(event.level)?'#ff737f':event.level==='OK'?'#67e8b3':'#86bfff';
    const group=svgNode('g',{class:'message-arrow',tabindex:0,role:'button','aria-label':`${event.from} to ${event.to} ${event.operation}`,
      'data-log-from':event.from,'data-log-to':event.to,'data-log-phase':event.phase,
      'data-log-correlation':event.correlation_id,'data-log-operation':event.operation,'data-event-id':event.id});
    if(x1===x2)group.append(svgNode('path',{d:`M${x1} ${y}h45v14h-45`,fill:'none',stroke:color,'marker-end':'url(#traceArrow)'}));
    else group.append(svgNode('line',{x1,x2,y1:y,y2:y,stroke:color,'stroke-width':selected?.id===event.id?3:1.5,
      'stroke-dasharray':event.phase==='return'?'4 3':'','marker-end':'url(#traceArrow)'}));
    const label=svgNode('text',{x:(x1+x2)/2,y:y-10,'text-anchor':'middle',fill:color,'font-size':11,
      stroke:'#12263a','stroke-width':4,'paint-order':'stroke', 'stroke-linejoin':'round'},`${event.operation}${event.phase==='return'?' ↩':event.phase==='error'?' ✕':''}`);
    label.append(svgNode('title',{},event.transport|| (event.local?'LOCAL':'ACTUAL')));
    group.append(label);
    group.onclick=()=>selectTraceEvent(event.id);
    group.onkeydown=e=>{if(e.key==='Enter'||e.key===' '){e.preventDefault();group.onclick();}};
    svg.append(group);
  });
  refreshTraceActivity();
}
function updateEngineering(s) { trace.update(s);renderEngineering(); }
$('traceLevel').onchange=renderEngineering;
$('traceFreeze').onchange=renderEngineering;
$('traceLive').onclick=()=>{
  selectedTraceSnapshot=componentTraceEvents();
  const events=selectedTraceNode?selectedTraceSnapshot.filter(e=>QosTraceActivity.matches(e,selectedTraceNode)):selectedTraceSnapshot;
  selectedTrace=events.at(-1)?.id||null;renderEngineering();
};
$('traceNodeClear').onclick=()=>{selectedTraceNode=null;renderEngineering();updateYamlHistoryVisibility();};
document.querySelectorAll('.arch-node[data-trace-node]').forEach(node=>node.onclick=()=>selectTraceNode(node.dataset.traceNode));
$('overviewTab').onclick=()=>setTraceView(false);
$('detailTab').onclick=()=>setTraceView(true);
for(const tab of [$('overviewTab'),$('detailTab')])tab.onkeydown=event=>{
  if(['ArrowLeft','ArrowRight'].includes(event.key)){
    event.preventDefault();const detail=tab.id==='overviewTab';setTraceView(detail);
    $(detail?'detailTab':'overviewTab').focus();
  }
};
setInterval(refreshTraceActivity,150);
renderEngineering();
let yamlHistoryRequest=0,yamlContentRequest=0,yamlHistoryLoading=false,yamlHistorySignature=null;
async function loadYamlHistory(){
  if(yamlHistoryLoading)return;
  yamlHistoryLoading=true;
  const request=++yamlHistoryRequest;
  if(yamlHistorySignature===null)$('yamlHistoryStatus').textContent='Loading saved YAML…';
  try{
    const response=await fetch('/api/yaml-submissions');
    const value=await response.json();
    if(!response.ok)throw new Error(value.error||'Failed to load YAML list');
    if(request!==yamlHistoryRequest)return;
    const signature=JSON.stringify(value.entries);
    if(signature===yamlHistorySignature)return;
    yamlHistorySignature=signature;
    const scrollTop=$('yamlSubmissionList').scrollTop;
    const buttons=value.entries.map(entry=>{
      const button=document.createElement('button');button.type='button';button.className='yaml-submission';
      const title=document.createElement('b');title.textContent=entry.name;
      const meta=document.createElement('small');
      meta.textContent=entry.status==='reconstructed'?'Reconstructed from manifest · original submission and receipt unknown':`${entry.action||'submit'} · ${entry.status} · ${new Date(entry.submittedUnixMs).toLocaleString()}`;
      button.append(title,meta);button.title=entry.resources.join(' / ');
      button.onclick=()=>showSubmittedYaml(entry.id,button);return button;
    });
    $('yamlSubmissionList').replaceChildren(...buttons);
    $('yamlSubmissionList').scrollTop=scrollTop;
    const reconstructed=value.entries.some(entry=>entry.status==='reconstructed');
    $('yamlHistoryStatus').textContent=buttons.length?`${buttons.length} item(s)${reconstructed?' · items without a recorded submission were reconstructed from the current manifest.':' · submission history (latest '+value.limit+')'}`:'No saved submissions or current-run manifest.';
  }catch(error){if(request===yamlHistoryRequest)$('yamlHistoryStatus').textContent=error.message;}
  finally{yamlHistoryLoading=false;}
}
async function showSubmittedYaml(id,button){
  const request=++yamlContentRequest;
  if(!$('yamlDialog').open)$('yamlDialog').showModal();
  $('yamlContentNote').textContent='';
  $('yamlContentTitle').textContent='YAML content';$('yamlContent').textContent='Loading…';
  document.querySelectorAll('.yaml-submission').forEach(item=>item.setAttribute('aria-pressed',String(item===button)));
  try{
    const response=await fetch(`/api/yaml-submissions/${encodeURIComponent(id)}`),value=await response.json();
    if(!response.ok)throw new Error(value.error||'Failed to load YAML content');
    if(request!==yamlContentRequest)return;
    $('yamlContentTitle').textContent=`${value.entry.name} · ${value.entry.status==='reconstructed'?'reconstructed from manifest (not the submitted original)':value.entry.action+' · '+value.entry.status}`;
    renderSubmittedYaml(value.entry.yaml);
    $('yamlContentNote').textContent=(value.entry.status==='reconstructed'?'YAML reconstructed from the current manifest; the submitted original and receipt are unknown. ':'Original YAML submitted by the Web. ')+
      'QoS requirements are declared in the kind: Network document of each QoS Model (spec.wanQoS). No QoS Policy document or Package policy reference is created.';
    if(value.entry.error)$('yamlHistoryStatus').textContent=`API submission failed: ${value.entry.error}`;
  }catch(error){if(request===yamlContentRequest)$('yamlContent').textContent=error.message;}
}
// Explicit extension paths verified against Pullpiri's Git baseline.
// Outbound YAML is generated with block mappings by yaml.safe_dump_all.
const WAN_NETWORK_FIELDS=new Set(['spec.networkType','spec.wanIf']);
function submittedYamlQosLines(text){
  const lines=text.split('\n'),highlighted=new Set();
  let stack=[],kind=null,scalarIndent=null;
  const blocks=[];
  for(let index=0;index<lines.length;index++){
    const line=lines[index];
    if(/^---\s*$/.test(line)){stack=[];kind=null;scalarIndent=null;continue;}
    if(!line.trim()||/^\s*#/.test(line))continue;
    const indent=line.match(/^ */)[0].length;
    if(scalarIndent!==null){if(indent>scalarIndent)continue;scalarIndent=null;}
    // PyYAML uses indentless sequences under containers/args. Keep their owner.
    if(/^\s*-\s/.test(line))continue;
    while(stack.length&&stack.at(-1).indent>=indent)stack.pop();
    const match=line.match(/^\s*([\w.-]+):(?:\s+(.*))?$/);
    if(!match)continue;
    const [,key,value='']=match,path=[...stack.map(entry=>entry.key),key].join('.');
    if(path==='kind')kind=value.trim();
    // Extensions over original Pullpiri: the wanQoS block, the networkType: wan Network fields, and a Model's reference to that Network.
    if(kind==='Network'&&path==='spec.wanQoS')blocks.push({index,indent});
    if(kind==='Network'&&WAN_NETWORK_FIELDS.has(path))highlighted.add(index);
    if(kind==='Package'&&path==='spec.models.resources.network'&&value.trim()&&value.trim()!=='null')highlighted.add(index);
    if(/^[|>][+-]?\d?/.test(value.trim()))scalarIndent=indent;
    stack.push({key,indent,index});
  }
  for(const block of blocks){
    highlighted.add(block.index);
    for(let index=block.index+1;index<lines.length;index++){
      const line=lines[index];
      if(!line.trim())continue;
      if(line.match(/^ */)[0].length<=block.indent)break;
      highlighted.add(index);
    }
  }
  return highlighted;
}
function renderSubmittedYaml(text){
  const highlighted=submittedYamlQosLines(text),fragment=document.createDocumentFragment();
  text.split('\n').forEach((line,index,lines)=>{
    const span=document.createElement('span');span.textContent=line+(index<lines.length-1?'\n':'');
    if(highlighted.has(index)){span.className='yaml-qos-added';span.title='Extension added compared with original Pullpiri';}
    fragment.append(span);
  });
  $('yamlContent').replaceChildren(fragment);
}
function updateYamlHistoryVisibility(){
  const visible=selectedTraceNode==='api'&&!$('traceDetail').hidden;
  const wasVisible=!$('yamlHistory').hidden;
  $('yamlHistory').hidden=!visible;
  document.querySelector('.trace-context').classList.toggle('has-yaml-history',visible);
  if(visible&&!wasVisible)loadYamlHistory();
}
$('yamlRefresh').onclick=()=>{yamlHistorySignature=null;loadYamlHistory();};
setInterval(()=>{if(!$('yamlHistory').hidden)loadYamlHistory();},3000);
$('yamlDialogClose').onclick=()=>$('yamlDialog').close();
$('yamlDialog').addEventListener('close',()=>{yamlContentRequest++;});
window.clearYamlHistoryView=function(){
  yamlHistorySignature=null;yamlHistoryRequest++;yamlContentRequest++;
  if($('yamlDialog').open)$('yamlDialog').close();
  $('yamlContent').replaceChildren();$('yamlContentNote').textContent='';
  $('yamlSubmissionList').replaceChildren();$('yamlHistoryStatus').textContent='YAML history cleared by Reset.';
};
const fullscreenButton=document.createElement('button');
fullscreenButton.id='fullscreen';fullscreenButton.textContent='Fullscreen ⛶';
fullscreenButton.onclick=async()=>{
  try {
    if(document.fullscreenElement) await document.exitFullscreen();
    else await document.documentElement.requestFullscreen();
  } catch { fullscreenButton.textContent='Use browser F11'; }
};
document.querySelector('header').append(fullscreenButton);
document.addEventListener('fullscreenchange',()=>{
  fullscreenButton.textContent=document.fullscreenElement?'Exit fullscreen ⛶':'Fullscreen ⛶';
  if(document.fullscreenElement)window.scrollTo(0,0);
});