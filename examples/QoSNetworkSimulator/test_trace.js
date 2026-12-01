/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
'use strict';
const assert=require('node:assert/strict'),Simulation=require('./web/simulation'),Trace=require('./web/trace');
const sim=new Simulation(),trace=new Trace();
while(!sim.finished)trace.update(sim.tick());
assert.ok(trace.events.length<=240);
assert.ok(trace.events.every(e=>e.kind==='SIMULATED'));
assert.ok(trace.events.some(e=>e.operation==='InputBandwidthObserved'));
for(const cycle of new Set(trace.events.map(e=>e.cycle))){
  const events=trace.events.filter(e=>e.cycle===cycle);
  assert.ok(events.findIndex(e=>e.operation==='ApplyApplicationClasses')<events.findIndex(e=>e.operation==='KernelReadback'));
}
trace.reset();assert.equal(trace.events.length,0);
console.log('PASS: bounded synthetic QoS observation/application/readback events');
