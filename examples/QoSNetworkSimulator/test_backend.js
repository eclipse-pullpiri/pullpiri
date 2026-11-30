/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/

/**
 * Test shared simulation state, lifecycle commands, HTTP, and SSE with fixtures.
 * Does not change native workloads. Assertion/request failures fail the test.
 */
'use strict';
const assert = require('node:assert/strict');
const {createController,createServer} = require('./server');
async function main() {
  const c = createController();
  c.command('start',{speed:120});
  for(let i=0;i<7;i++)c.tick();
  assert.equal(c.state().status,'running');
  c.tick();c.command('pause');const paused=c.state().managed.time;c.tick();
  assert.equal(c.state().managed.time,paused);
  c.command('resume');while(c.state().status==='running')c.tick();
  assert.equal(c.state().status,'finished');
  assert.ok(c.state().managed.remaining>=0&&c.state().original.remaining>=0);
  c.command('reset');c.command('start');for(let i=0;i<7;i++)c.tick();
  c.command('ivi-override');while(c.state().status==='running'){c.tick();assert.equal(c.state().managed.appliedLimited,false);}
  assert.equal(c.state().status,'finished');
  c.command('reset');assert.equal(c.state().managed.iviOverride,false);
  assert.throws(()=>c.command('start',{mode:'real'}),/unavailable/);
  const server=createServer(c);await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  const base=`http://127.0.0.1:${server.address().port}`;
  try {
    const first=await (await fetch(base+'/api/state')).json();
    const second=await (await fetch(base+'/api/state')).json();assert.equal(first.runId,second.runId);
    const invalid=await fetch(base+'/api/runs/start',{method:'POST',body:'{"speed":999}'});assert.equal(invalid.status,400);
    const stale=await fetch(base+'/api/runs/start',{method:'POST',body:'{"runId":"old"}'});assert.equal(stale.status,409);
    const sse=await fetch(base+'/api/events');const reader=sse.body.getReader();const msg=await reader.read();
    assert.match(new TextDecoder().decode(msg.value),/event: state/);await reader.cancel();
    assert.equal((await fetch(base+'/')).status,200);
  } finally {server.closeAllConnections();await new Promise(resolve=>server.close(resolve));}
  console.log('PASS: shared state, pause/resume, paired outcomes, override, reset, real-mode rejection, HTTP and SSE');
}
main().catch(e=>{console.error(e);process.exitCode=1;});