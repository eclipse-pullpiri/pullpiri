/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/

/**
 * Test playback, pause/resume, reload, and recovery with isolated browser fixtures.
 * Does not touch native runs. Browser/assertion failures cause a nonzero exit.
 */
'use strict';
// Isolated full UI/HTTP/SSE/transport scenario; never touches deployed Pods.
const assert=require('node:assert/strict');
const {chromium}=require(process.env.PLAYWRIGHT_MODULE||'/tmp/pullpiri-browser-test/node_modules/playwright');
const PullpiriController=require('./pullpiri');
const {createController,createServer}=require('./server');
const fs=require('node:fs'),os=require('node:os'),path=require('node:path');

async function main(){
  const model=createController(),calls=[];
  let disconnected=false;
  let playbackRate=1;
  const controller=new PullpiriController({fetch:async(url,options)=>{
    const action=url.split('/').pop(),body=options.body?JSON.parse(options.body):{};
    calls.push(action);
    if(disconnected)throw new Error('Fixture RPC disconnected');
    if(action==='state')model.tick();
    else {
      if(action==='start')playbackRate=body.playbackRate;
      model.command(action,body);
    }
    const s=model.state();
    return {ok:true,json:async()=>({source:'external-tcp-demo',runtime_version:'qos-levels-v1',deadline_supported:true,run_id:s.status==='idle'?null:s.runId,
      status:s.status,time:s.managed.time,total_bytes:1_150_000_000,
      duration_seconds:300/playbackRate,playback_rate:playbackRate,
      qos:{phase:s.managed.reconcilePhase,override_active:s.managed.iviOverride},
      managed:s.managed,original:s.original,trace:s.trace})};
  }});
  await controller.tick();
  const yamlDirectory=fs.mkdtempSync(path.join(os.tmpdir(),'playback-yaml-'));
  const server=createServer(controller,{intervalMs:30,podsEnabled:false,yamlDirectory,yamlResetPath:path.join(yamlDirectory,'reset.json')});
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  let browser;
  try{
    browser=await chromium.launch({executablePath:'/usr/bin/google-chrome',args:['--no-sandbox']});
    const page=await browser.newPage({viewport:{width:1920,height:1080}});
    const errors=[];page.on('pageerror',e=>errors.push(e.message));
    await page.goto(`http://127.0.0.1:${server.address().port}`);
    await page.waitForFunction(()=>backendState?.status==='idle');
    assert.equal(await page.locator('#pause').isDisabled(),true);
    await page.locator('#start').click();
    await page.waitForFunction(()=>backendState?.status==='running'&&!backendCommand.busy);
    assert.equal(await page.locator('#pause').isEnabled(),true);
    await page.locator('#pause').click();
    await page.waitForFunction(()=>backendState?.status==='paused'&&!backendCommand.busy);
    assert.equal(await page.locator('#start').textContent(),'Resume');
    assert.equal(await page.locator('#start').isEnabled(),true);
    assert.equal(await page.locator('#pause').isDisabled(),true);
    const paused=await page.evaluate(()=>backendState.managed.time);
    await page.waitForTimeout(250);
    assert.equal(await page.evaluate(()=>backendState.managed.time),paused);
    await page.reload();
    await page.waitForFunction(()=>backendState?.status==='paused');
    assert.equal(await page.locator('#start').textContent(),'Resume');
    await page.locator('#start').click();
    await page.waitForFunction(time=>backendState?.status==='running'&&backendState.managed.time>time,paused);
    assert.equal(await page.locator('#start').textContent(),'Start');
    assert.equal(await page.locator('#disturb,#loopVisual,#observeStage,#applyStage,#verifyStage').count(),0);
    await page.waitForFunction(()=>backendState?.status==='finished',null,{timeout:20000});
    assert.equal(await page.locator('#pause').isDisabled(),true);
    assert.equal(await page.locator('#start').isDisabled(),true);
    await page.locator('#reset').click();
    await page.waitForFunction(()=>backendState?.status==='idle'&&!backendCommand.busy);
    assert.equal(await page.locator('#disturb').count(),0);
    await page.locator('#start').click();
    await page.waitForFunction(()=>backendState?.status==='running'&&!backendCommand.busy);
    await page.locator('#pause').click();
    await page.waitForFunction(()=>backendState?.status==='paused'&&!backendCommand.busy);
    await page.locator('#reset').click();
    await page.waitForFunction(()=>backendState?.status==='idle'&&!backendCommand.busy);
    disconnected=true;
    await page.waitForFunction(()=>backendState?.network.error);
    assert.equal(await page.locator('#start').isDisabled(),true);
    assert.equal(await page.locator('#pause').isDisabled(),true);
    assert.equal(await page.locator('#reset').isEnabled(),true);
    disconnected=false;
    await page.locator('#reset').click();
    await page.waitForFunction(()=>backendState?.status==='idle'&&!backendState.network.error&&!backendCommand.busy);
    assert.equal(await page.locator('#start').isEnabled(),true);
    assert.deepEqual(await page.locator('#rate option').evaluateAll(options=>options.map(option=>option.value)),['1','5']);
    for(const rate of [5]){
      assert.equal(await page.locator('#rate').isEnabled(),true);
      await page.selectOption('#rate',String(rate));
      await page.locator('#start').click();
      await page.waitForFunction(()=>backendState?.status==='running'&&!backendCommand.busy);
      assert.equal(playbackRate,rate,'Selected rate must reach the controller transport');
      assert.equal(await page.locator('#rate').inputValue(),String(rate));
      assert.equal(await page.locator('#rate').isDisabled(),true);
      assert.equal(await page.evaluate(()=>backendState.network.duration_seconds),300/rate);
      await page.reload();
      await page.waitForFunction(()=>backendState?.status==='running');
      assert.equal(await page.locator('#rate').inputValue(),String(rate));
      await page.locator('#reset').click();
      await page.waitForFunction(()=>backendState?.status==='idle'&&!backendCommand.busy);
    }
    assert.ok(calls.includes('pause')&&calls.includes('resume'));
    assert.deepEqual(errors,[]);
    console.log('PASS: Start/Pause/Resume/finish/Reset, RPC recovery; only 1x/5x options, selector forwarding, run locking and reload persistence (fixture, not live Pods)');
  }finally{
    if(browser)await browser.close();
    server.closeAllConnections();
    await new Promise(resolve=>server.close(resolve));
    fs.rmSync(yamlDirectory,{recursive:true,force:true});
  }
}
main().catch(e=>{console.error(e);process.exitCode=1;});