/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
'use strict';
const defaultQosLevels={ad:'Emergency',realtime:'Realtime',ivi:'BestEffort',deadline:'Deadline'};
window.demoConfig={applications:window.QOS_APPLICATIONS.map(a=>({stream:a.stream,name:a.name,requiredMbps:a.required,downloadMB:a.stream==='deadline'?500:0,enabled:true,qosLevel:defaultQosLevels[a.stream]})),
 radios:{'5G':{minMbps:50,maxMbps:100,seconds:3},'4G':{minMbps:8,maxMbps:25,seconds:3}},speedMinKmh:100,speedMaxKmh:140,speedStepKmh:3,borderKm:10,wirelessCoverage:['4G','5G','4G','5G']};
const configDialog=document.createElement('dialog');configDialog.id='configDialog';
const configForm=document.createElement('form');
const heading=document.createElement('h2');heading.textContent='Simulator configuration';configForm.append(heading);
const intro=document.createElement('p');intro.className='config-intro';intro.textContent='Set application requirements, QoS priority and driving conditions before Start.';configForm.append(intro);
const configInputs={};
function configSection(title,note,className){
 const section=document.createElement('fieldset');section.className=className;
 const legend=document.createElement('legend');legend.textContent=title;section.append(legend);
 const help=document.createElement('p');help.className='config-help';help.textContent=note;section.append(help);
 configForm.append(section);return section;
}
function configField(parent,label,value,key,min,max,step=1){
 const row=document.createElement('label');const text=document.createElement('span');text.textContent=label;row.append(text);
 const input=document.createElement('input');input.value=value;input.required=true;
 input.id='config-'+key;input.name=key;
 input.type=typeof value==='string'?'text':'number';
 if(input.type==='number'){input.min=min;input.max=max;input.step=step;}else input.maxLength=32;
 configInputs[key]=input;row.append(input);parent.append(row);
}
const appSection=configSection('1 · Model types & QoS','Four Model types; Deploy selects Receive and Send in Original / Managed (16 Models when all selected). Priority: Emergency → Realtime → Deadline → BestEffort → None. Deadline · 기한 목표형: 기한내에 완료를 보장하지 않습니다. Completion by the deadline is not guaranteed.','config-applications');
const appCards=document.createElement('div');appCards.className='config-app-cards';appSection.append(appCards);
for(const a of window.demoConfig.applications){
 const card=document.createElement('section');card.className='config-app-card '+a.stream;card.dataset.stream=a.stream;
 const title=document.createElement('h3');title.textContent=a.name;card.append(title);appCards.append(card);
 const deployLabel=document.createElement('label');deployLabel.textContent='Deploy';
 const deploy=document.createElement('input');deploy.type='checkbox';deploy.id='config-'+a.stream+'enabled';deploy.checked=a.enabled!==false;
 configInputs[a.stream+'enabled']=deploy;deployLabel.append(deploy);card.append(deployLabel);
 configField(card,'Model name',a.name,a.stream+'name');configField(card,'Required RX (Mbps)',a.requiredMbps,a.stream+'required',1,100);
 const label=document.createElement('label'),text=document.createElement('span');text.textContent='QoS Level';label.append(text);
 const select=document.createElement('select');select.id='config-'+a.stream+'level';select.name=a.stream+'level';
 for(const [level,description] of [['Emergency','Highest priority'],['Realtime','Time-sensitive'],['Deadline','기한 목표형 / Completion target, not guaranteed'],['BestEffort','Remaining capacity'],['None','Lowest priority']]){
  const option=document.createElement('option');option.value=level;option.textContent=level+' · '+description;select.append(option);
 }select.value=a.qosLevel;configInputs[a.stream+'level']=select;label.append(select);card.append(label);
 const minimumLabel=document.createElement('label'),minimumText=document.createElement('span');
 minimumText.textContent='Use YAML Min';minimumLabel.append(minimumText);
 const minimumEnabled=document.createElement('input');minimumEnabled.type='checkbox';
 minimumEnabled.id='config-'+a.stream+'minEnabled';minimumEnabled.name=a.stream+'minEnabled';
 minimumEnabled.checked=Object.hasOwn(a,'minBandwidthMbps');
 configInputs[a.stream+'minEnabled']=minimumEnabled;minimumLabel.append(minimumEnabled);card.append(minimumLabel);
 configField(card,'Minimum RX (Mbps)',a.minBandwidthMbps??a.requiredMbps,a.stream+'minimum',0,a.requiredMbps);
 const minimumInput=configInputs[a.stream+'minimum'];minimumInput.disabled=!minimumEnabled.checked;
 minimumEnabled.onchange=()=>{minimumInput.disabled=!minimumEnabled.checked;};
 configInputs[a.stream+'required'].oninput=()=>{minimumInput.max=configInputs[a.stream+'required'].value;};
 configField(card,'Download (MB)',a.downloadMB,a.stream+'download',0,1000000);
 const help=document.createElement('small');help.textContent='RX = source limit; Min = reservation. 0 MB = continuous; Deadline needs > 0 MB.';card.append(help);
}
const radioSection=configSection('2 · Wireless conditions','Equal Min / Max values produce a fixed bandwidth. Wireless Coverage selects the radio for each route segment.','config-radios');
const radioCards=document.createElement('div');radioCards.className='config-radio-cards';radioSection.append(radioCards);
for(const [name,r] of Object.entries(window.demoConfig.radios)){
 const card=document.createElement('section');const title=document.createElement('h3');title.textContent=name;card.append(title);radioCards.append(card);
 for(const [key,label] of [['minMbps','Minimum (Mbps)'],['maxMbps','Maximum (Mbps)'],['seconds','Update interval (s)']])
  configField(card,label,r[key],name+key,key==='seconds'?1:0,key==='seconds'?60:100);
}
const driveSection=configSection('3 · Driving scenario · DDS Simulator','DDS publishes speed/ETA each second (Min–Max, ±Step, avg (Min+Max)/2); ETA drives Deadline.','config-driving');
configField(driveSection,'Min speed (km/h)',100,'speedMin',10,150,.1);configField(driveSection,'Max speed (km/h)',140,'speedMax',10,150,.1);
configField(driveSection,'Speed step per second (km/h)',3,'speedStep',.1,30,.1);configField(driveSection,'Border distance (km)',10,'distance',.01,1000,.01);
const coverageTitle=document.createElement('h3');coverageTitle.textContent='Wireless Coverage';driveSection.append(coverageTitle);
const coverageRow=document.createElement('div');coverageRow.className='config-coverage';coverageRow.setAttribute('role','group');coverageRow.setAttribute('aria-label','Wireless Coverage');driveSection.append(coverageRow);
for(let index=0;index<4;index++){
 if(index){const arrow=document.createElement('span');arrow.textContent='→';arrow.setAttribute('aria-hidden','true');coverageRow.append(arrow);}
 const select=document.createElement('select');select.id='config-coverage'+index;select.name='coverage'+index;
 select.setAttribute('aria-label',`Wireless Coverage segment ${index+1}`);
 for(const radio of ['4G','5G']){const option=document.createElement('option');option.value=radio;option.textContent=radio;select.append(option);}
 select.value=window.demoConfig.wirelessCoverage[index];configInputs['coverage'+index]=select;coverageRow.append(select);
}
const coverageHelp=document.createElement('p');coverageHelp.className='config-help';coverageHelp.textContent='Four equal route segments, from start to border. Both branches use the same selected coverage.';driveSection.append(coverageHelp);
const configError=document.createElement('p');configError.className='failure';configForm.append(configError);
configError.setAttribute('role','alert');
const actions=document.createElement('div');actions.className='config-actions';configForm.append(actions);
const configSave=document.createElement('button');configSave.textContent='Save settings';configSave.className='primary';configSave.type='submit';actions.append(configSave);
const configClose=document.createElement('button');configClose.textContent='Cancel';configClose.type='button';configClose.onclick=()=>configDialog.close();actions.append(configClose);
configForm.onsubmit=e=>{
 e.preventDefault();if(!configForm.reportValidity())return;
 const value={applications:window.demoConfig.applications.map(a=>{
  const app={...a,stream:a.stream,enabled:configInputs[a.stream+'enabled'].checked,name:configInputs[a.stream+'name'].value.trim(),requiredMbps:Number(configInputs[a.stream+'required'].value),downloadMB:Number(configInputs[a.stream+'download'].value),qosLevel:configInputs[a.stream+'level'].value};
  if(configInputs[a.stream+'minEnabled'].checked)app.minBandwidthMbps=Number(configInputs[a.stream+'minimum'].value);
  else delete app.minBandwidthMbps;
  return app;
 }),
 radios:Object.fromEntries(['5G','4G'].map(n=>[n,Object.fromEntries(['minMbps','maxMbps','seconds'].map(k=>[k,Number(configInputs[n+k].value)]))])),
 speedMinKmh:Number(configInputs.speedMin.value),speedMaxKmh:Number(configInputs.speedMax.value),speedStepKmh:Number(configInputs.speedStep.value),borderKm:Number(configInputs.distance.value),
 wirelessCoverage:Array.from({length:4},(_,index)=>configInputs['coverage'+index].value)};
 if(Object.values(value.radios).some(r=>r.minMbps>r.maxMbps)){configError.textContent='Min must not exceed Max';return;}
 if(value.speedMinKmh>value.speedMaxKmh){configError.textContent='Min speed must not exceed Max speed';return;}
 if(value.applications.some(a=>!a.name)||new Set(value.applications.map(a=>a.name)).size!==value.applications.length){configError.textContent='Model names must be nonempty and unique';return;}
 if(!value.applications.some(a=>a.enabled)){configError.textContent='Select at least one Model type to Deploy';return;}
 if(value.applications.some(a=>a.enabled&&a.qosLevel==='Deadline'&&a.downloadMB<=0)){window.alert('Deadline 시뮬레이션에는 Download (MB)가 필요합니다 (1 MB 이상).');return;}
 window.demoConfig=value;document.getElementById('speed').value=(value.speedMinKmh+value.speedMaxKmh)/2;
 for(const a of window.QOS_APPLICATIONS){const cfg=value.applications.find(c=>c.stream===a.stream);a.name=cfg.name;a.required=cfg.requiredMbps;}
 configDialog.close();
};
configDialog.append(configForm);document.body.append(configDialog);
const configButton=document.createElement('button');configButton.id='configButton';configButton.textContent='CONFIG';
configButton.onclick=()=>{
 configError.textContent='';
 for(const app of window.demoConfig.applications){configInputs[app.stream+'name'].value=app.name;configInputs[app.stream+'required'].value=app.requiredMbps;configInputs[app.stream+'download'].value=app.downloadMB;configInputs[app.stream+'level'].value=app.qosLevel||defaultQosLevels[app.stream];appCards.querySelector(`[data-stream="${app.stream}"] h3`).textContent=app.name;
  configInputs[app.stream+'enabled'].checked=app.enabled!==false;
  configInputs[app.stream+'minEnabled'].checked=Object.hasOwn(app,'minBandwidthMbps');
  const minimum=configInputs[app.stream+'minimum'];minimum.value=app.minBandwidthMbps??app.requiredMbps;minimum.max=app.requiredMbps;minimum.disabled=!configInputs[app.stream+'minEnabled'].checked;
 }
 for(const [name,r] of Object.entries(window.demoConfig.radios))for(const key of ['minMbps','maxMbps','seconds'])configInputs[name+key].value=r[key];
 configInputs.speedMin.value=window.demoConfig.speedMinKmh;configInputs.speedMax.value=window.demoConfig.speedMaxKmh;
 configInputs.speedStep.value=window.demoConfig.speedStepKmh;configInputs.distance.value=window.demoConfig.borderKm;
 for(let index=0;index<4;index++)configInputs['coverage'+index].value=(window.demoConfig.wirelessCoverage||['4G','5G','4G','5G'])[index];
 configDialog.showModal();
};document.querySelector('.run-actions').before(configButton);
const runtimeScript=document.createElement('script');runtimeScript.src='runtime.js';document.head.append(runtimeScript);