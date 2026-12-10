/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
'use strict';
const {AsyncLocalStorage}=require('node:async_hooks');
const storage=new AsyncLocalStorage(),start=process.hrtime.bigint();
const instance=`web-${process.pid}-${start}`;
let sequence=0,operations=0;
function emit(scope,from,to,operation,phase,event,payload,began){
  const id=++sequence;
  console.log('PULLPIRI_WEB_EVENT '+JSON.stringify({type:'pullpiri.web.event',schema_version:1,producer:'web',
    event_id:`${instance}:${id}`,process_instance_id:instance,correlation_id:scope.correlation,
    sequence:id,timestamp_unix_ms:Date.now(),monotonic_ms:Number((process.hrtime.bigint()-start)/1000000n),
    from,to,operation,phase,event,level:phase==='error'?'ERROR':phase==='return'?'OK':'INFO',
    duration_ms:began?Number(process.hrtime.bigint()-began)/1e6:null,payload}));
}
function begin(action){
  const scope={correlation:`${instance}-op-${++operations}`,action,began:process.hrtime.bigint(),started_ms:Date.now(),finished:false};
  emit(scope,'HttpClient','WebServer','HttpCommand','request','CommandReceived',{action});
  scope.finish=status=>{
    if(scope.finished)return;
    scope.finished=true;
    emit(scope,'WebServer','HttpClient','HttpCommand',status<400?'return':'error',
      status<400?'CommandSucceeded':'CommandFailed',{action,status},scope.began);
  };
  return scope;
}
async function call(action,function_){
  const scope=storage.getStore()||{correlation:`${instance}-op-${++operations}`};
  const began=process.hrtime.bigint();
  emit(scope,'WebServer','SimulatorControl','SimulatorHttpCommand','request','CallStarted',{action});
  try{
    const value=await function_();
    emit(scope,'SimulatorControl','WebServer','SimulatorHttpCommand','return','CallSucceeded',{action,status:value.status},began);
    return value;
  }catch(error){
    emit(scope,'SimulatorControl','WebServer','SimulatorHttpCommand','error','CallFailed',{action,error_type:error.name},began);
    throw error;
  }
}
module.exports={begin,call,run:(scope,fn)=>storage.run(scope,fn),correlation:()=>storage.getStore()?.correlation,
  startedMs:()=>storage.getStore()?.started_ms};
