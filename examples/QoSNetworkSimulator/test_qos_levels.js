/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
'use strict';
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const {createController, createServer} = require('./server');

async function main() {
  const server = createServer(createController(), {podsEnabled:false});
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  const base = `http://127.0.0.1:${server.address().port}`;
  const yaml = fs.readFileSync(path.join(__dirname, 'qos-level-models.yaml'), 'utf8');
  const request = async (input, headers={}) => {
    const response = await fetch(base+'/api/qos-plan', {method:'POST',
      headers:{'Content-Type':'application/json',...headers}, body:JSON.stringify(input)});
    return {status:response.status, data:await response.json()};
  };
  try {
    for (const budgetMbps of [0,10,30,50,100]) {
      const {status,data} = await request({budgetMbps,yaml});
      assert.equal(status,200);
      assert.equal(data.source,'rust-qos-level-planner');
      assert.equal(data.kernelApplied,false);
      assert.equal(data.plan.allocatedMbps,budgetMbps);
      assert.equal(data.plan.degraded,budgetMbps<35);
    }
    let result = await request({budgetMbps:30,yaml});
    assert.deepEqual(result.data.plan.allocations.map(a=>a.allocatedMbps),[20,10,0]);
    result = await request({budgetMbps:30,yaml,inactiveModels:['emergency-map']});
    assert.equal(result.data.plan.allocations[0].allocatedMbps,0);
    assert.equal(result.data.plan.degraded,false);
    result = await request({budgetMbps:30,yaml,demandsMbps:{'emergency-map':1}});
    assert.equal(result.status,200);
    assert.deepEqual(result.data.plan.allocations.map(a=>a.allocatedMbps),[1,29,0]);
    assert.equal(result.data.plan.allocations[0].unusedMinimumMbps,19);
    assert.equal(result.data.plan.degraded,false);
    result = await request({budgetMbps:30,yaml,demandsMbps:{'emergency-map':1,'realtime-stream':2,'infotainment':3}});
    assert.equal(result.data.plan.unallocatedMbps,24);
    result = await request({budgetMbps:30,yaml,demandsMbps:{'emergency-map':20}});
    assert.deepEqual(result.data.plan.allocations.map(a=>a.allocatedMbps),[20,10,0]);
    result = await request({budgetMbps:12,
      yaml:yaml.replace('minBandwidthMbps: 0','minBandwidthMbps: 4'),
      demandsMbps:{'emergency-map':10,'realtime-stream':5,'infotainment':35}});
    assert.equal(result.status,200);
    assert.deepEqual(result.data.plan.allocations.map(a=>a.allocatedMbps),[10,2,0]);
    for (const input of [
      {budgetMbps:-1,yaml},{budgetMbps:1.5,yaml},{budgetMbps:1,yaml:''},
      {budgetMbps:30,yaml:yaml.replace('level: Emergency','level: Typo')},
      {budgetMbps:30,yaml:yaml.replace('minBandwidthMbps: 20','minBandwidthMbps: 21')},
      {budgetMbps:30,yaml:yaml.replace('name: realtime-stream','name: emergency-map')},
      {budgetMbps:30,yaml,inactiveModels:['missing']},
      {budgetMbps:30,yaml:yaml.replaceAll('kind: Model','kind: Pod')},
      {budgetMbps:30,yaml,unexpected:true},
      {budgetMbps:30,yaml,demandsMbps:{missing:1}},
      {budgetMbps:30,yaml,demandsMbps:{'emergency-map':-1}},
      {budgetMbps:30,yaml,demandsMbps:{'emergency-map':'1'}},
      {budgetMbps:30,yaml,demandsMbps:{'emergency-map':1000001}},
    ]) assert.equal((await request(input)).status,400);
    assert.equal((await request({budgetMbps:30,yaml},{Origin:'http://untrusted.invalid'})).status,403);
    assert.equal((await request({budgetMbps:30,yaml:'x'.repeat(66000)})).status,413);
    const example = await (await fetch(base+'/api/qos-level-example')).json();
    assert.equal(example.yaml,yaml);
    assert.equal((await fetch(base+'/qos-levels.html')).status,200);
    assert.equal((await fetch(base+'/qos-levels.js')).status,200);
    assert.equal((await (await fetch(base+'/api/state')).json()).status,'idle');
    console.log('PASS: Rust allocator HTTP preview, priorities, deficits, inactivity, YAML validation, origin/body limits, static page, no run mutation');
  } finally {
    server.closeAllConnections();
    await new Promise(resolve=>server.close(resolve));
  }
}
main().catch(error=>{console.error(error);process.exitCode=1;});