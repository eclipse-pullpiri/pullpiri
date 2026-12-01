/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/

/**
 * Verify Reset waits for blocked polling and returns a fresh Idle fixture run.
 * Assertion or unexpected request failures cause a nonzero test exit.
 */
'use strict';
const assert=require('node:assert/strict');
const {createController,createServer}=require('./server');
async function main(){
  const controller=createController();
  let release,entered;
  const started=new Promise(resolve=>entered=resolve);
  const blocked=new Promise(resolve=>release=resolve);
  controller.tick=async()=>{entered();await blocked;};
  const server=createServer(controller,{intervalMs:20,podsEnabled:false});
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  const base=`http://127.0.0.1:${server.address().port}`;
  try{
    await started;
    const old=controller.state().runId;
    const reset=fetch(base+'/api/runs/reset',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({runId:old})});
    setTimeout(release,150);
    const response=await reset;
    assert.equal(response.status,200,'Reset waits for polling instead of returning 409');
    const state=await response.json();
    assert.equal(state.status,'idle');assert.notEqual(state.runId,old);
    console.log('PASS: Reset during blocked polling waits, succeeds, and returns a fresh idle run');
  }finally{release();server.closeAllConnections();await new Promise(resolve=>server.close(resolve));}
}
main().catch(e=>{console.error(e);process.exitCode=1;});