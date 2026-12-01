/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
'use strict';
const assert=require('node:assert/strict'),fs=require('node:fs'),os=require('node:os'),path=require('node:path');
const {createServer}=require('./server');
(async()=>{
  const directory=fs.mkdtempSync(path.join(os.tmpdir(),'manifest-yaml-'));
  const run='12345678-1234-1234-1234-123456789abc';
  const artifact={scenario:{kind:'Scenario',metadata:{name:'test-model'},spec:{action:'launch'}},
    package:{kind:'Package',metadata:{name:'test-model'},spec:{}},
    model:{kind:'Model',metadata:{name:'test-model'},spec:{qos:{level:'Emergency',destinationPort:23101}}}};
  fs.writeFileSync(path.join(directory,run+'.artifacts.json'),JSON.stringify([artifact]));
  let currentRun=run;
  const controller={state:()=>({mode:'pullpiri',network:{run_id:currentRun}}),tick:async()=>{},command:async()=>{currentRun=null;}};
  const options={yamlDirectory:directory,yamlResetPath:path.join(directory,'reset.json'),intervalMs:60000};
  const server=createServer(controller,options);
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  const url='http://127.0.0.1:'+server.address().port;
  try{
    const list=await(await fetch(url+'/api/yaml-submissions')).json();
    assert.equal(list.entries.length,1);assert.equal(list.entries[0].status,'reconstructed');
    assert.equal(list.entries[0].submittedUnixMs,null);assert.equal(list.entries[0].yaml,undefined);
    const detail=await(await fetch(url+'/api/yaml-submissions/'+list.entries[0].id)).json();
    assert.match(detail.entry.yaml,/qos:\n.*level: Emergency/s);
    assert.equal(detail.entry.source,'web-manifest-reconstruction');
    const receipt={...detail.entry,id:'captured',status:'accepted',source:'web-submitted-yaml',submittedUnixMs:Date.now()};
    fs.writeFileSync(path.join(directory,'yaml-submissions.json'),JSON.stringify([receipt]));
    const captured=await(await fetch(url+'/api/yaml-submissions')).json();
    assert.equal(captured.entries.length,1);assert.equal(captured.entries[0].id,'captured');
    assert.equal((await fetch(url+'/api/runs/reset',{method:'POST',body:'{}'})).status,200);
    assert.equal((await(await fetch(url+'/api/yaml-submissions')).json()).entries.length,0);
    currentRun=run;
    assert.equal((await(await fetch(url+'/api/yaml-submissions')).json()).entries.length,0,'Reset suppresses old manifest');
    const restarted=createServer(controller,options);
    await new Promise(resolve=>restarted.listen(0,'127.0.0.1',resolve));
    try{
      const result=await(await fetch('http://127.0.0.1:'+restarted.address().port+'/api/yaml-submissions')).json();
      assert.equal(result.entries.length,0,'Reset remains cleared after Web restart');
    }finally{restarted.closeAllConnections();await new Promise(resolve=>restarted.close(resolve));}
    console.log('PASS: legacy manifest fallback, honest provenance, exact receipt precedence and YAML detail');
  }finally{server.closeAllConnections();await new Promise(resolve=>server.close(resolve));fs.rmSync(directory,{recursive:true,force:true});}
})().catch(error=>{console.error(error);process.exitCode=1;});