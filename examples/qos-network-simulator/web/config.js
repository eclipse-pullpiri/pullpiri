/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
'use strict';
const defaultQosLevels={ad:'Emergency',realtime:'Realtime',ivi:'BestEffort',deadline:'Deadline'};
window.simulatorConfig={applications:window.QOS_APPLICATIONS.map(a=>({stream:a.stream,name:a.name,requiredMbps:a.required,downloadMB:a.stream==='deadline'?500:0,enabled:true,qosLevel:defaultQosLevels[a.stream],protocol:'TCP',congestionControl:'bbr',udpAdapt:true})),
 radios:{'5G':{minMbps:50,maxMbps:100,seconds:3,perPercent:3},'4G':{minMbps:8,maxMbps:25,seconds:3,perPercent:3}},speedMinKmh:100,speedMaxKmh:140,speedStepKmh:3,borderKm:10,wirelessCoverage:['4G','5G','4G','5G'],direction:'download'};
// Default Model names per traffic direction; QoS levels are the same in both directions.
const directionNames={download:{ad:'EmergncyLocation',realtime:'VideoPhone',ivi:'VideoStream',deadline:'ADMapDownload'},upload:{ad:'EmergencyEvent',realtime:'OTATelemetry',ivi:'UXStatistics',deadline:'ADDataUpload'}};
const configDialog=document.createElement('dialog');configDialog.id='configDialog';
const configForm=document.createElement('form');
const heading=document.createElement('h2');heading.textContent='Simulator configuration';configForm.append(heading);
const intro=document.createElement('p');intro.className='config-intro';intro.textContent='Set application requirements, QoS priority and driving conditions before Start.';configForm.append(intro);
const configInputs={};
function configSection(title,note,className){
 const section=document.createElement('fieldset');section.className=className;
 const legend=document.createElement('legend');legend.textContent=title;section.append(legend);
 if(note){const help=document.createElement('p');help.className='config-help';help.textContent=note;section.append(help);}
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
const directionSection=document.createElement('span');directionSection.className='config-direction';directionSection.title='Download: Internet → vehicle Model. Upload: vehicle Model → Internet.';
const directionLabel=document.createElement('label');const directionText=document.createElement('span');directionText.textContent='Direction';directionLabel.append(directionText);
const directionSelect=document.createElement('select');directionSelect.id='config-direction';directionSelect.name='direction';
for(const [value,text] of [['download','Download'],['upload','Upload']]){const option=document.createElement('option');option.value=value;option.textContent=text;directionSelect.append(option);}
directionSelect.value=window.simulatorConfig.direction||'download';configInputs.direction=directionSelect;directionLabel.append(directionSelect);directionSection.append(directionLabel);
function applyDirectionLabels(direction){
 for(const card of document.querySelectorAll('.config-app-card')){
  const download=card.querySelector('[id$="download"]')?.closest('label')?.querySelector('span');if(download)download.textContent=direction==='upload'?'Upload (MB)':'Download (MB)';
  const required=configInputs[card.dataset.stream+'required']?.closest('label')?.querySelector('span');if(required)required.textContent=direction==='upload'?'Vehicle max TX rate (Mbps)':'Sender max rate (Mbps)';
 }
}
directionSelect.onchange=()=>{
 const previous=directionSelect.dataset.previous||'download',next=directionSelect.value;
 // Rename only Models still using the previous direction's default name.
 for(const a of window.simulatorConfig.applications){const input=configInputs[a.stream+'name'];if(input.value===directionNames[previous][a.stream]){input.value=directionNames[next][a.stream];input.closest('.config-app-card').querySelector('h3').textContent=input.value;}}
 for(const a of window.simulatorConfig.applications){const t=document.querySelector('.config-gen-card[data-stream="'+a.stream+'"] h3');if(t)t.textContent=configInputs[a.stream+'name'].value;}
 directionSelect.dataset.previous=next;applyDirectionLabels(next);
};
directionSelect.dataset.previous=directionSelect.value;
const appSection=configSection('Model types & QoS','Four Model types; Deploy selects Receive and Send in Original / QoS (16 Models when all selected). Priority: Emergency → Realtime → Deadline → BestEffort.','config-applications');
// The intro paragraph is hidden by CSS, so the direction selector lives in the section title row.
appSection.querySelector('legend').append(directionSection);
const appCards=document.createElement('div');appCards.className='config-app-cards';appSection.append(appCards);
for(const a of window.simulatorConfig.applications){
 const card=document.createElement('section');card.className='config-app-card '+a.stream;card.dataset.stream=a.stream;
 const title=document.createElement('h3');title.textContent=a.name;card.append(title);appCards.append(card);
 const deployLabel=document.createElement('label');deployLabel.textContent='Deploy';
 const deploy=document.createElement('input');deploy.type='checkbox';deploy.id='config-'+a.stream+'enabled';deploy.checked=a.enabled!==false;
 configInputs[a.stream+'enabled']=deploy;deployLabel.append(deploy);card.append(deployLabel);
 configField(card,'Model name',a.name,a.stream+'name');
 const label=document.createElement('label'),text=document.createElement('span');text.textContent='QoS Level';label.append(text);
 const select=document.createElement('select');select.id='config-'+a.stream+'level';select.name=a.stream+'level';
 for(const [level,description] of [['Emergency','Highest priority'],['Realtime','Time-sensitive'],['Deadline','Load balancing · required rate only'],['BestEffort','Remaining capacity']]){
  const option=document.createElement('option');option.value=level;option.textContent=level+' · '+description;select.append(option);
 }select.value=a.qosLevel;configInputs[a.stream+'level']=select;label.append(select);card.append(label);
 const minimumLabel=document.createElement('label'),minimumText=document.createElement('span');
 minimumText.textContent='Use YAML Min';minimumLabel.append(minimumText);
 const minimumEnabled=document.createElement('input');minimumEnabled.type='checkbox';
 minimumEnabled.id='config-'+a.stream+'minEnabled';minimumEnabled.name=a.stream+'minEnabled';
 minimumEnabled.checked=Object.hasOwn(a,'minBandwidthMbps');
 configInputs[a.stream+'minEnabled']=minimumEnabled;minimumLabel.append(minimumEnabled);card.append(minimumLabel);
 configField(card,'Minimum request (Mbps)',a.minBandwidthMbps??a.requiredMbps,a.stream+'minimum',0,a.requiredMbps);
 const minimumInput=configInputs[a.stream+'minimum'];minimumInput.disabled=!minimumEnabled.checked;
 minimumEnabled.onchange=()=>{minimumInput.disabled=!minimumEnabled.checked;};
 configField(card,'Download (MB)',a.downloadMB,a.stream+'download',0,1000000);
 const help=document.createElement('small');help.textContent='Min = reservation. 0 MB = continuous; Deadline needs > 0 MB and TCP.';card.append(help);
}
const genSection=configSection('Traffic Generator','','config-generator');
const genCards=document.createElement('div');genCards.className='config-app-cards';genSection.append(genCards);
function genSelect(card,label,id,options,value){
 const l=document.createElement('label'),s=document.createElement('span');s.textContent=label;l.append(s);
 const sel=document.createElement('select');sel.id=id;sel.name=id;
 for(const [v,t] of options){const o=document.createElement('option');o.value=v;o.textContent=t;sel.append(o);}
 sel.value=value;l.append(sel);card.append(l);configInputs[id.replace('config-','')]=sel;return sel;
}
for(const a of window.simulatorConfig.applications){
 const card=document.createElement('section');card.className='config-app-card config-gen-card '+a.stream;card.dataset.stream=a.stream;
 const title=document.createElement('h3');title.textContent=a.name;card.append(title);genCards.append(card);
 const protocol=genSelect(card,'Protocol','config-'+a.stream+'protocol',[['TCP','TCP'],['UDP','UDP']],a.protocol||'TCP');
 const cc=genSelect(card,'TCP Congestion','config-'+a.stream+'cc',[['bbr','BBR'],['cubic','CUBIC'],['reno','Reno']],a.congestionControl||'bbr');
 configField(card,'Sender max rate (Mbps)',a.requiredMbps,a.stream+'required',1,100);
 const adaptLabel=document.createElement('label'),adaptText=document.createElement('span');adaptText.textContent='UDP rate adaptation';adaptLabel.append(adaptText);
 const adapt=document.createElement('input');adapt.type='checkbox';adapt.id='config-'+a.stream+'udpadapt';adapt.checked=a.udpAdapt!==false;
 adapt.title='The receiver reports loss every 100 ms and the sender lowers its rate, like real UDP services. Off: fixed rate that ignores loss.';
 adaptLabel.append(adapt);card.append(adaptLabel);configInputs[a.stream+'udpadapt']=adapt;
 const sync=()=>{cc.disabled=protocol.value==='UDP';adapt.disabled=protocol.value!=='UDP'||!configInputs[a.stream+'enabled'].checked;};
 protocol.onchange=sync;sync();
 configInputs[a.stream+'required'].oninput=()=>{configInputs[a.stream+'minimum'].max=configInputs[a.stream+'required'].value;};
 const enabled=configInputs[a.stream+'enabled'];
 const follow=()=>{card.style.opacity=enabled.checked?'':'.5';for(const el of card.querySelectorAll('input,select'))el.disabled=!enabled.checked||(el===cc&&protocol.value==='UDP')||(el===adapt&&protocol.value!=='UDP');};
 enabled.addEventListener('change',follow);follow();
}
const radioSection=configSection('Wireless conditions','','config-radios');
const radioCards=document.createElement('div');radioCards.className='config-radio-cards';radioSection.append(radioCards);
const radioNote=document.createElement('p');radioNote.className='config-help';radioNote.textContent='Equal Min / Max values produce a fixed bandwidth.';
const radioFields=[['minMbps','Minimum (Mbps)'],['maxMbps','Maximum (Mbps)'],['seconds','Update interval (s)'],['perPercent','PER (%)']];
const radioLimits={minMbps:[0,100,1],maxMbps:[0,100,1],seconds:[1,60,1],perPercent:[0,100,.1]};
for(const [name,r] of Object.entries(window.simulatorConfig.radios)){
 const card=document.createElement('section');const title=document.createElement('h3');title.textContent=name;card.append(title);radioCards.append(card);
 for(const [key,label] of radioFields)configField(card,label,r[key]??3,name+key,...radioLimits[key]);
}
radioSection.append(radioNote);
const driveSection=configSection('Driving scenario · DDS Simulator','DDS publishes speed/ETA each second (Min–Max, ±Step, avg (Min+Max)/2); ETA drives Deadline.','config-driving');
configField(driveSection,'Min speed (km/h)',100,'speedMin',10,150,.1);configField(driveSection,'Max speed (km/h)',140,'speedMax',10,150,.1);
configField(driveSection,'SpeedStep/Sec (km/h)',3,'speedStep',.1,30,.1);configField(driveSection,'Border distance (km)',10,'distance',.01,1000,.01);
const coverageTitle=document.createElement('h3');coverageTitle.textContent='Wireless Coverage';driveSection.append(coverageTitle);
const coverageRow=document.createElement('div');coverageRow.className='config-coverage';coverageRow.setAttribute('role','group');coverageRow.setAttribute('aria-label','Wireless Coverage');driveSection.append(coverageRow);
for(let index=0;index<4;index++){
 if(index){const arrow=document.createElement('span');arrow.textContent='→';arrow.setAttribute('aria-hidden','true');coverageRow.append(arrow);}
 const select=document.createElement('select');select.id='config-coverage'+index;select.name='coverage'+index;
 select.setAttribute('aria-label',`Wireless Coverage segment ${index+1}`);
 for(const radio of ['4G','5G']){const option=document.createElement('option');option.value=radio;option.textContent=radio;select.append(option);}
 select.value=window.simulatorConfig.wirelessCoverage[index];configInputs['coverage'+index]=select;coverageRow.append(select);
}
const coverageHelp=document.createElement('p');coverageHelp.className='config-help';coverageHelp.textContent='Four equal route segments, from start to border. Both branches use the same selected coverage.';driveSection.append(coverageHelp);
const configError=document.createElement('p');configError.className='failure';configForm.append(configError);
configError.setAttribute('role','alert');
const actions=document.createElement('div');actions.className='config-actions';configForm.append(actions);
const configSave=document.createElement('button');configSave.textContent='Save settings';configSave.className='primary';configSave.type='submit';actions.append(configSave);
const configClose=document.createElement('button');configClose.textContent='Cancel';configClose.type='button';configClose.onclick=()=>configDialog.close();actions.append(configClose);
configForm.onsubmit=e=>{
 e.preventDefault();if(!configForm.reportValidity())return;
 const value={applications:window.simulatorConfig.applications.map(a=>{
  const app={...a,stream:a.stream,enabled:configInputs[a.stream+'enabled'].checked,name:configInputs[a.stream+'name'].value.trim(),requiredMbps:Number(configInputs[a.stream+'required'].value),downloadMB:Number(configInputs[a.stream+'download'].value),qosLevel:configInputs[a.stream+'level'].value,protocol:configInputs[a.stream+'protocol'].value,congestionControl:configInputs[a.stream+'cc'].value,udpAdapt:configInputs[a.stream+'udpadapt'].checked};
  if(configInputs[a.stream+'minEnabled'].checked)app.minBandwidthMbps=Number(configInputs[a.stream+'minimum'].value);
  else delete app.minBandwidthMbps;
  return app;
 }),
  radios:Object.fromEntries(['5G','4G'].map(n=>[n,Object.fromEntries(radioFields.map(([k])=>[k,Number(configInputs[n+k].value)]))])),
 speedMinKmh:Number(configInputs.speedMin.value),speedMaxKmh:Number(configInputs.speedMax.value),speedStepKmh:Number(configInputs.speedStep.value),borderKm:Number(configInputs.distance.value),
 wirelessCoverage:Array.from({length:4},(_,index)=>configInputs['coverage'+index].value),direction:configInputs.direction.value};
 if(Object.values(value.radios).some(r=>r.minMbps>r.maxMbps)){configError.textContent='Min must not exceed Max';return;}
 if(value.speedMinKmh>value.speedMaxKmh){configError.textContent='Min speed must not exceed Max speed';return;}
 if(value.applications.some(a=>!a.name)||new Set(value.applications.map(a=>a.name)).size!==value.applications.length){configError.textContent='Model names must be nonempty and unique';return;}
 if(!value.applications.some(a=>a.enabled)){configError.textContent='Select at least one Model type to Deploy';return;}
 if(value.applications.some(a=>a.enabled&&a.qosLevel==='Deadline'&&a.protocol==='UDP')){configError.textContent='Deadline requires TCP (UDP has no retransmission)';return;}
 if(value.applications.some(a=>a.enabled&&a.qosLevel==='Deadline'&&a.downloadMB<=0)){window.alert('Deadline simulation requires Download (MB) of at least 1 MB.');return;}
 window.simulatorConfig=value;document.getElementById('speed').value=(value.speedMinKmh+value.speedMaxKmh)/2;
 for(const a of window.QOS_APPLICATIONS){const cfg=value.applications.find(c=>c.stream===a.stream);a.name=cfg.name;a.required=cfg.requiredMbps;}
 configDialog.close();
};
configDialog.append(configForm);document.body.append(configDialog);
const configButton=document.createElement('button');configButton.id='configButton';configButton.textContent='CONFIG';
configButton.onclick=()=>{
 configError.textContent='';
 configInputs.direction.value=window.simulatorConfig.direction||'download';configInputs.direction.dataset.previous=configInputs.direction.value;
 for(const app of window.simulatorConfig.applications){configInputs[app.stream+'name'].value=app.name;configInputs[app.stream+'required'].value=app.requiredMbps;configInputs[app.stream+'download'].value=app.downloadMB;configInputs[app.stream+'protocol'].value=app.protocol||'TCP';configInputs[app.stream+'cc'].value=app.congestionControl||'bbr';configInputs[app.stream+'cc'].disabled=configInputs[app.stream+'protocol'].value==='UDP';configInputs[app.stream+'udpadapt'].checked=app.udpAdapt!==false;configInputs[app.stream+'udpadapt'].disabled=configInputs[app.stream+'protocol'].value!=='UDP';configInputs[app.stream+'level'].value=(app.qosLevel==='None'?'BestEffort':app.qosLevel)||defaultQosLevels[app.stream];appCards.querySelector(`[data-stream="${app.stream}"] h3`).textContent=app.name;
  configInputs[app.stream+'enabled'].checked=app.enabled!==false;
  configInputs[app.stream+'minEnabled'].checked=Object.hasOwn(app,'minBandwidthMbps');
  const minimum=configInputs[app.stream+'minimum'];minimum.value=app.minBandwidthMbps??app.requiredMbps;minimum.max=app.requiredMbps;minimum.disabled=!configInputs[app.stream+'minEnabled'].checked;
 }
 for(const [name,r] of Object.entries(window.simulatorConfig.radios))for(const [key] of radioFields)configInputs[name+key].value=r[key]??window.simulatorConfig.blerPercent??3;
 configInputs.speedMin.value=window.simulatorConfig.speedMinKmh;configInputs.speedMax.value=window.simulatorConfig.speedMaxKmh;
 configInputs.speedStep.value=window.simulatorConfig.speedStepKmh;configInputs.distance.value=window.simulatorConfig.borderKm;
 for(let index=0;index<4;index++)configInputs['coverage'+index].value=(window.simulatorConfig.wirelessCoverage||['4G','5G','4G','5G'])[index];
 applyDirectionLabels(configInputs.direction.value);
 configDialog.showModal();
};document.querySelector('.run-actions').before(configButton);
const runtimeScript=document.createElement('script');runtimeScript.src='runtime.js';document.head.append(runtimeScript);