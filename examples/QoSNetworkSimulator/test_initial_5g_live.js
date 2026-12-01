/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
'use strict';
const fs=require('node:fs');
const path=require('node:path');
const {execFileSync}=require('node:child_process');

// 명시적으로 승인된 root 실행에서만 실제 워크로드를 배포하고 초기 5G 병목을 수집한다.
if(process.getuid()!==0||process.env.PULLPIRI_LIVE_ACCEPTANCE!=='1')throw new Error('Explicit root live acceptance required');
const directory=process.env.PULLPIRI_RECEIVER_DIR||'/run/pullpiri-qos/network';
const output=process.env.PULLPIRI_DIAG_OUTPUT||'/tmp/pullpiri-initial-5g-diagnosis';
const endpoint='http://127.0.0.1:50092';
const streams=['ad','realtime','ivi','deadline'];
const sleep=ms=>new Promise(resolve=>setTimeout(resolve,ms));
fs.mkdirSync(output,{recursive:true});

// Web 캐시가 아닌 DemoControl의 현재 실행 상태를 읽고 배포 중에도 시간 제한을 둔다.
async function request(action,body){
  const response=await fetch(`${endpoint}/${action}`,{signal:AbortSignal.timeout(180000),
    ...(body===undefined?{}:{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(body)})});
  const state=await response.json();
  if(!response.ok)throw new Error(`${action}: ${JSON.stringify(state)}`);
  return state;
}
// shell을 쓰지 않고 승인된 테스트 namespace의 관측 명령만 실행한다.
function observe(namespace,args){
  try{return execFileSync('/usr/sbin/ip',['netns','exec',namespace,...args],{encoding:'utf8',timeout:5000,maxBuffer:4*1024*1024});}
  catch(error){return {error:error.message,stderr:error.stderr?.toString()};}
}
// 다른 실행의 오래된 카운터가 섞이면 측정 증거로 사용하지 않는다.
function counters(run){
  const result={};
  for(const branch of ['original','managed'])for(const stream of streams)for(const suffix of ['','-source']){
    const key=`${branch}-${stream}${suffix}`;
    try{const value=JSON.parse(fs.readFileSync(path.join(directory,key+'.json'),'utf8'));
      if(value.run_id!==run)throw new Error('Counter run mismatch');result[key]=value;
    }catch(error){result[key]={error:error.message};}
  }
  return result;
}

// 기본 실행을 보존하고 별도 고정 용량 진단은 환경변수를 지정한 경우에만 사용한다.
async function main(){
  // 복구 진단은 별도 승인 플래그로만 허용하고 일반 초기 5G 테스트의 기본값은 유지한다.
  const recovery=process.env.PULLPIRI_DIAG_RECOVERY==='1';
  const initial=await request('state');
  if(initial.status!=='idle'||initial.pod_monitoring?.pods?.length)throw new Error('Idle and no demo workers required');
  const config={applications:[
    {stream:'ad',name:'EmergncyLocation',requiredMbps:7,downloadMB:0,enabled:true,qosLevel:'Emergency'},
    {stream:'realtime',name:'VideoPhone',requiredMbps:15,downloadMB:0,enabled:true,qosLevel:'Realtime'},
    {stream:'ivi',name:'VideoStream',requiredMbps:30,downloadMB:0,enabled:true,qosLevel:'BestEffort'},
    {stream:'deadline',name:'ADMapDownload',requiredMbps:80,downloadMB:250,enabled:true,qosLevel:'Deadline'}],
    radios:{'5G':{minMbps:50,maxMbps:100,seconds:3},'4G':{minMbps:8,maxMbps:25,seconds:3}},speedMinKmh:120,speedMaxKmh:120,speedStepKmh:3,borderKm:10};
  if(process.env.PULLPIRI_DIAG_CAPACITY){const capacity=Number(process.env.PULLPIRI_DIAG_CAPACITY);
    if(!Number.isInteger(capacity)||capacity<50||capacity>100)throw new Error('Diagnostic 5G capacity must be 50..100');
    config.radios['5G'].minMbps=config.radios['5G'].maxMbps=capacity;}
  // 5분 시나리오의 150초 복구 전에 다운로드가 끝나지 않도록 원본 목표 바이트를 늘린다.
  if(recovery){
    config.applications[3].downloadMB=1000;
    const low=Number(process.env.PULLPIRI_DIAG_LOW_CAPACITY||8);
    if(!Number.isInteger(low)||low<0||low>25)throw new Error('Recovery 4G capacity must be 0..25');
    config.radios['4G'].minMbps=config.radios['4G'].maxMbps=low;
  }
  fs.writeFileSync(path.join(output,'config.json'),JSON.stringify(config,null,2));
  let run;
  try{
    const started=await request('start',{totalBytes:1150000000,playbackRate:1,speed:120,config});
    run=started.run_id;if(!run)throw new Error('Missing run identity');
    fs.writeFileSync(path.join(output,'startup.json'),JSON.stringify(started.startup,null,2));
    const end=Number(process.env.PULLPIRI_DIAG_SECONDS||65);
    // 복구 테스트는 두 번째 5G 구간까지만 관측하고 시나리오 자동 종료 전에 정리한다.
    if(!Number.isFinite(end)||end<10||end>(recovery?220:70))throw new Error('Diagnostic observation duration out of range');
    while(true){
      const state=await request('state');
      if(state.run_id!==run||state.status!=='running'||state.error)throw new Error(`Unexpected state: ${state.status} ${state.error}`);
      const sample={observedUnixMs:Date.now(),time:state.time,runId:run,policy:state.qos?.policy,
        deadline:state.deadline_reconciliation,flows:state.flow_comparison,radio:state.radio,
        counters:counters(run),kernel:{}};
      for(const branch of ['original','managed']){
        sample.kernel[branch]={qdisc:observe(`ppq-${branch}-input`,['tc','-s','-j','qdisc','show','dev','out0']),
          classes:observe(`ppq-${branch}-input`,['tc','-s','-j','class','show','dev','out0']),
          filters:observe(`ppq-${branch}-input`,['tc','-s','filter','show','dev','out0']),
          tcp:observe(`ppq-${branch}-source`,['ss','-tinm']),
          wireless:observe('ppq-wireless',['tc','-s','-j','qdisc','show','dev',branch==='original'?'radio_o':'radio_r'])};
      }
      fs.appendFileSync(path.join(output,'samples.jsonl'),JSON.stringify(sample)+'\n');
      console.log(`sample t=${state.time.toFixed(2)} capacity=${state.qos?.policy?.budgetMbps}`);
      if(state.time>=end)break;
      await sleep(1000);
    }
  }finally{
    // 진단이 실패해도 이번 실행만 정리하고 다른 사용자의 새 실행에는 reset을 보내지 않는다.
    const state=await request('state');
    // Start가 오류 응답을 반환해도 배포된 테스트 실행은 회수하되 다른 새 실행은 건드리지 않는다.
    if(state.run_id===run||!run&&['deploying','stopped'].includes(state.status))await request('reset',{});
    const cleaned=await request('state');
    fs.writeFileSync(path.join(output,'cleanup.json'),JSON.stringify({status:cleaned.status,pods:cleaned.pod_monitoring?.pods},null,2));
    if(cleaned.status!=='idle'||cleaned.pod_monitoring?.pods?.length)throw new Error('Cleanup not verified');
    console.log('PASS: initial 5G samples collected; cleanup verified Idle / no demo workers');
  }
}
main().catch(error=>{console.error(error);process.exitCode=1;});