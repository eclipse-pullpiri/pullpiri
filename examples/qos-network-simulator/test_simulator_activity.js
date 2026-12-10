/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
'use strict';
const assert=require('node:assert/strict');
const {chromium}=require(process.env.PLAYWRIGHT_MODULE||'/tmp/pullpiri-browser-test/node_modules/playwright');
const {createServer}=require('./server');

// 실제 Pod를 건드리지 않고 실행 상태에 따른 Simulator 배치와 지속 점등만 브라우저에서 확인한다.
const traffic={time:0,duration:60,speed:120,total:100,remaining:100,progress:0,
  progressAvailable:true,capacity:20,network:'4G',bars:2,ad:17,ivi:3,throughput:20,
  limited:true,appliedLimited:true,reconcilePhase:'qos-measured',finished:false,distance:2};
const state={runId:'simulator-ui-fixture',mode:'pullpiri',status:'idle',qos:{...traffic},original:{...traffic},
  trace:[],events:[],network:{error:null,source:'pullpiri-kernel-qos',time:0,duration_seconds:60,
    total_bytes:1e8,playback_rate:5,input:{received_mbps:20},
    // 기존 화면이 IVI 상한까지 출력하므로 fixture에도 같은 정책 필드를 빠짐없이 제공한다.
    policy:{mode:'CONSTRAINED',verified:true,application_budget_mbps:100,requested_ad_mbps:90,requested_ivi_mbps:3,ivi_ceil_mbps:3},
    wireless:{qos_configured_mbps:20,original_configured_mbps:20}},
  podMonitoring:{enabled:true,pods:[],stats:[]}};

(async()=>{
  const server=createServer({state:()=>state,tick:async()=>{},emit:()=>{},
    command:async()=>{throw new Error('UI fixture must not execute workload commands');}},
    {intervalMs:60000,podsEnabled:false});
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  let browser;
  try{
    browser=await chromium.launch({executablePath:'/usr/bin/google-chrome',args:['--no-sandbox']});
    const page=await browser.newPage({viewport:{width:1440,height:900}});
    const errors=[];page.on('pageerror',error=>errors.push(error.message));
    await page.goto(`http://127.0.0.1:${server.address().port}`);
    // backendState는 전역 let 변수라 window 속성이 아니므로 기존 브라우저 테스트처럼 직접 확인한다.
    await page.waitForFunction(()=>backendState);
    const simulator=page.locator('.arch-node[data-trace-node="workloads"]');
    assert.equal(await simulator.count(),1);
    assert.equal(await simulator.locator('b').textContent(),'TCP/Wireless Simulator');
    assert.equal(await simulator.evaluate(node=>node.closest('.architecture-lane').querySelector('h3').textContent),'Simulator control');
    assert.equal(await page.locator('.architecture-lane').filter({has:page.locator('h3', {hasText:'Native workload execution'})})
      .locator('[data-trace-node="workloads"]').count(),0);
    // Ready나 일회성 강조와 혼동하지 않도록 배포 중에는 꺼지고 running에서만 계속 켜지는지 확인한다.
    for(const status of ['idle','deploying','running','paused','running','finished','stopped','idle']){
      await page.evaluate(value=>acceptState(value),{...state,status});
      assert.equal(await simulator.evaluate(node=>node.classList.contains('is-communicating')),status==='running',status);
      if(status==='running'){
        await page.waitForTimeout(2300);
        assert.equal(await simulator.evaluate(node=>node.classList.contains('is-communicating')),true,'Highlight expiry must not extinguish communication');
        assert.equal(await simulator.locator('.node-log-state').textContent(),'Communication active');
      }
      if(status==='paused')assert.equal(await simulator.locator('.node-log-state').textContent(),'Communication paused');
    }
    // 실행 중 새로고침과 모션 축소 설정에서도 실제 통신 상태 표시는 빠지지 않아야 한다.
    state.status='running';
    await page.emulateMedia({reducedMotion:'reduce'});
    // 새로고침 후에도 window 속성이 아닌 전역 상태 변수가 채워질 때까지 기다린다.
    await page.reload();await page.waitForFunction(()=>backendState);
    assert.equal(await simulator.evaluate(node=>node.classList.contains('is-communicating')),true);
    assert.equal(await simulator.evaluate(node=>getComputedStyle(node).animationName),'none');
    assert.deepEqual(errors,[]);
    console.log('PASS: Simulator placement, Simulator name, persistent running indicator, pause/resume/end/reset, reload and reduced motion');
  }finally{
    if(browser)await browser.close();
    await new Promise(resolve=>server.close(resolve));
  }
})().catch(error=>{console.error(error);process.exitCode=1;});