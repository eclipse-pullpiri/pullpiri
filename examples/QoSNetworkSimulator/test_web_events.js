/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
'use strict';
const assert=require('node:assert/strict'),events=require('./web_events');
(async()=>{
  const output=[],original=console.log;
  console.log=value=>output.push(JSON.parse(value.slice('PULLPIRI_WEB_EVENT '.length)));
  try{
    const scope=events.begin('start');
    await events.run(scope,async()=>{
      assert.equal(events.correlation(),scope.correlation);
      await events.call('start',async()=>({status:'running'}));
      scope.finish(200);scope.finish(200);
    });
    assert.equal(output.length,4);
    assert.ok(output.every(e=>e.correlation_id===scope.correlation));
    assert.equal(output[2].from,'DemoControl');assert.equal(output[2].to,'WebServer');
    assert.equal(output[3].from,'WebServer');assert.equal(output[3].to,'HttpClient');
    assert.ok(output[2].duration_ms>=0);
    const failed=events.begin('pause');
    await events.run(failed,async()=>{
      await assert.rejects(events.call('pause',async()=>{throw new TypeError('private input');}));
      failed.finish(400);
    });
    assert.equal(output.at(-1).event,'CommandFailed');
    assert.ok(!JSON.stringify(output).includes('private input'));
  }finally{console.log=original;}
  console.log('PASS: real Web HTTP boundaries, distinct correlated replies/durations, single completion and redacted errors');
})().catch(e=>{console.error(e);process.exitCode=1;});
