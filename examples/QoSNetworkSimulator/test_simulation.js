/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
'use strict';
const assert=require('node:assert/strict'),Simulation=require('./web/simulation');
for(const speed of [10,120,150]){
  const small=new Simulation(speed),large=new Simulation(speed);
  large.total=large.remaining=1000000;
  while(!small.finished){
    const a=small.tick(),b=large.tick();
    assert.equal(a.limited,b.limited,'Remaining MAP data must not affect policy');
    assert.equal(a.appliedLimited,b.appliedLimited);
    for(const s of [a,b])assert.ok(s.ad>=0&&s.ivi>=0&&s.ad+s.ivi<=s.capacity);
  }
  assert.equal(small.time,300);assert.equal(large.time,300);
  assert.ok(large.remaining>0);assert.equal(large.finished,true,'Incomplete MAP is only a background outcome');
  assert.equal(large.state().distance,0);
}
console.log('PASS: deadline-free explicit preview policies and independent incomplete MAP outcome');
