/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/

/**
 * Serve the comparison UI, run-control HTTP API, and shared SSE snapshots.
 * Uses the Pullpiri bridge by default and simulation only when explicitly selected.
 * Errors: invalid commands return HTTP errors; controller failures remain visible
 * in telemetry instead of being replaced with synthetic measurements.
 */
'use strict';
// Pullpiri telemetry bridge. Simulation requires an explicit mode selection.
const http = require('node:http');
const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');
const Simulation = require('./web/simulation.js');
const Trace = require('./web/trace.js');
const webEvents = require('./web_events');
const {execFile}=require('node:child_process');
const os=require('node:os');

function createController() {
  let managed, original, trace, runId, status, stage, events, sequence, deployTime;
  const stages = ['Registering artifacts', 'Deploying demo-control-web', 'Deploying ad-map', 'Deploying ivi-traffic', 'All Pods Ready'];
  function emit(message, modules = []) {
    events.push({id:++sequence,time:managed.time,message,modules});
    events = events.slice(-100);
  }
  function reset(speed = 120) {
    managed = new Simulation(speed); original = new Simulation(speed); original.disturb();
    trace = new Trace(); runId = crypto.randomUUID(); status = 'idle'; stage = -1;
    events = []; sequence = 0; deployTime = 0;
    emit('Ready · Backend simulation; no real Pods or tc control');
  }
  reset();
  function state() {
    return {runId,mode:'simulation',status,stage,events,trace:trace.events,
      managed:managed.state(),original:original.state(),
      capabilities:{tcpSources:0,pullpiri:false,tc:false,dds:false}};
  }
  function command(action, body = {}) {
    if (action === 'reset') { reset(body.speed || managed.speed); return state(); }
    if (action === 'start') {
      if (body.mode && body.mode !== 'simulation') throw new Error('Real mode unavailable: Pullpiri/tc/DDS integration is not configured');
      if (status !== 'idle') throw new Error('Reset the existing run before starting');
      const speed = Number(body.speed ?? 120);
      if (!Number.isFinite(speed) || speed < 10 || speed > 150) throw new Error('Speed must be between 10 and 150');
      managed.reset(speed); original.reset(speed); original.disturb();
      status = 'deploying'; emit('Deployment started (simulated)', ['API Server']);
    } else if (action === 'pause') {
      if (status !== 'running') throw new Error('No running drive');
      status = 'paused'; emit('Run paused');
    } else if (action === 'resume') {
      if (status !== 'paused') throw new Error('No paused drive');
      status = 'running'; emit('Run resumed');
    } else if (action === 'ivi-override') {
      if (!['running','paused'].includes(status) || !managed.disturb()) throw new Error('Override unavailable');
      trace.update(managed.state()); emit('IVI override latched until Reset', ['ActionController']);
    } else if (action === 'stop') {
      status = 'stopped'; emit('Run stopped');
    } else throw new Error('Unknown command');
    return state();
  }
  function tick() {
    if (status === 'deploying') {
      const next = Math.min(4, Math.floor(deployTime / 1.2));
      if (next !== stage) { stage = next; emit(`${stages[stage]} (simulated)`, ['ActionController','NodeAgent']); }
      deployTime++;
      if (deployTime >= 7) {status = 'running'; emit('Vehicle departing (simulated)', ['FilterGateway']);}
    } else if (status === 'running') {
      const before = managed.transitions.length;
      managed.tick(); original.tick(); trace.update(managed.state());
      for (const e of managed.transitions.slice(before)) emit({limit:'IVI limit requested',restore:'IVI allocation restored',drift:'Manual override',mapComplete:'AD map complete · Remove AD Pod (simulated)',cleanup:'QoS cleanup (simulated)'}[e.type], ['ActionController','StateManager']);
      if (managed.finished) {status='finished';emit(`Border reached · Original ${original.remaining.toFixed(1)} MB remaining · Pullpiri ${managed.remaining.toFixed(1)} MB remaining`);}
    }
    return state();
  }
  return {state,command,tick,emit};
}

function createServer(controller, options = {}) {
  controller = controller || (process.env.PULLPIRI_NETWORK_MODE==='simulation'
    ? createController() : new (require('./pullpiri'))());
  const PodMonitor = require('./pods');
  const monitor = options.monitor || new PodMonitor();
  const podsEnabled=(options.podsEnabled ?? (process.env.PULLPIRI_DEMO_PODS==='1'))
    && controller.state().mode!=='pullpiri';
  let operation=false, polling=false;
  let commandWaiting=false;
  let cleanup={status:'idle',error:null,runId:null};
  const snapshot=()=>{const s=controller.state();return {...s,cleanup,
    podMonitoring:s.mode==='pullpiri'?s.podMonitoring:{enabled:podsEnabled,...monitor.snapshot()}};};
  const clients = new Set();
  const root = path.join(__dirname,'web');
  const yamlHistoryPath=path.join(options.yamlDirectory||controller.directory||process.env.PULLPIRI_RECEIVER_DIR||'/run/pullpiri/network','yaml-submissions.json');
  // Web can persist Reset visibility even when the legacy root-owned manager
  // cannot yet clear its receipt file. Never requires elevated permissions.
  const yamlResetPath=options.yamlResetPath||path.join(os.homedir(),'.local/state/pullpiri-web/yaml-reset.json');
  const readYamlReset=async()=>{
    try{return JSON.parse(await fs.promises.readFile(yamlResetPath,'utf8'));}
    catch(error){if(error.code==='ENOENT')return {clearedUnixMs:0,runId:null};throw error;}
  };
  const broadcast = () => {
    const data = `event: state\ndata: ${JSON.stringify(snapshot())}\n\n`;
    for (const res of clients) { if (res.writableLength > 1024*1024) {res.destroy();clients.delete(res);} else res.write(data); }
  };
  const server = http.createServer(async (req,res) => {
    const url = new URL(req.url, 'http://localhost');
    let commandEvent;
    const json = (code,value) => {res.writeHead(code,{'Content-Type':'application/json','Cache-Control':'no-store'});res.end(JSON.stringify(value));commandEvent?.finish(code);};
    if(req.method==='GET'&&(url.pathname==='/api/yaml-submissions'||url.pathname.startsWith('/api/yaml-submissions/'))){
      try{
        let entries=[];
        try{entries=JSON.parse(await fs.promises.readFile(yamlHistoryPath,'utf8'));}
        catch(error){if(error.code!=='ENOENT')throw error;}
        const reset=await readYamlReset();
        entries=entries.filter(entry=>entry.submittedUnixMs>reset.clearedUnixMs);
        // Old resident managers never captured outbound text. Do not present
        // their manifests as accepted receipts or invent a submission time.
        const run=controller.state().network?.run_id;
        if(run!==reset.runId&&typeof run==='string'&&/^[a-f0-9-]{36}$/.test(run)){
          const manifestPath=path.join(path.dirname(yamlHistoryPath),run+'.artifacts.json');
          let manifest;
          try{manifest=await fs.promises.readFile(manifestPath,'utf8');}
          catch(error){if(error.code!=='ENOENT')throw error;}
          if(manifest){
            const artifacts=JSON.parse(manifest).filter(a=>a.model?.metadata?.annotations?.['io.pullpiri.role']!=='simulate');
            const missing=artifacts.filter(artifact=>!entries.some(entry=>entry.name===artifact.scenario.metadata.name+'.yaml'&&entry.action==='launch'));
            if(missing.length){
              const reconstructed=await new Promise((resolve,reject)=>{
                const child=execFile('python3',[path.join(__dirname,'manifest_yaml.py')],{timeout:10000,maxBuffer:4*1024*1024},(error,stdout)=>{
                  if(error)return reject(error);
                  try{resolve(JSON.parse(stdout));}catch(error){reject(error);}
                });
                child.stdin.on('error',()=>{});child.stdin.end(JSON.stringify(missing));
              });
              entries=[...reconstructed,...entries].slice(-100);
            }
          }
        }
        if(url.pathname==='/api/yaml-submissions')
          return json(200,{source:'web-submitted-yaml',limit:100,entries:entries.slice().reverse().map(({yaml,...metadata})=>metadata)});
        const identifier=url.pathname.slice('/api/yaml-submissions/'.length);
        const entry=entries.find(entry=>entry.id===identifier);
        return entry?json(200,{source:'web-submitted-yaml',entry}):json(404,{error:'Saved YAML not found'});
      }catch(error){return json(500,{error:'Saved YAML could not be read'});}
    }
    if (req.method === 'GET' && url.pathname === '/api/qos-level-example') {
      return json(200, {yaml: fs.readFileSync(path.join(__dirname, 'qos-level-models.yaml'), 'utf8')});
    }
    if (req.method === 'POST' && url.pathname === '/api/qos-plan') {
      if (req.headers.origin && req.headers.origin !== `http://${req.headers.host}`) return json(403,{error:'Origin rejected'});
      try {
        const chunks = []; let size = 0;
        for await (const chunk of req) {
          size += chunk.length;
          if (size > 65536) return json(413,{error:'Preview input exceeds 64 KiB'});
          chunks.push(chunk);
        }
        const input = JSON.parse(Buffer.concat(chunks).toString('utf8'));
        return json(200, await require('./qos_planner').plan(input));
      } catch (error) {return json(400,{error:error.message});}
    }
    if (req.method === 'GET' && url.pathname === '/api/state') return json(200,snapshot());
    if (req.method === 'GET' && url.pathname === '/api/network') {
      const state=controller.state();
      return json(200,{mode:state.mode,runId:state.runId,
        ...(state.network||{source:'simulation',managed:state.managed,original:state.original})});
    }
    if (req.method === 'GET' && url.pathname === '/api/events') {
      res.writeHead(200,{'Content-Type':'text/event-stream','Cache-Control':'no-cache','Connection':'keep-alive'});
      res.write(`event: state\ndata: ${JSON.stringify(snapshot())}\n\n`);
      clients.add(res);req.on('close',()=>clients.delete(res));return;
    }
    if (req.method === 'POST' && url.pathname.startsWith('/api/runs/')) {
      const requestedAction=url.pathname.split('/').pop();
      commandEvent=webEvents.begin(['start','pause','resume','stop','reset','apply','ivi-override'].includes(requestedAction)?requestedAction:'unknown');
      return webEvents.run(commandEvent,async()=>{
      // Same-origin browser controls; this development server has no authentication.
      if (req.headers.origin && req.headers.origin !== `http://${req.headers.host}`) return json(403,{error:'Origin rejected'});
      let raw='';
      try {
        for await (const chunk of req) {raw+=chunk;if(raw.length>4096)throw new Error('Request too large');}
        const body = raw ? JSON.parse(raw) : {};
        if (body.runId && body.runId !== controller.state().runId) return json(409,{error:'Stale run ID'});
        if(operation||commandWaiting)return json(409,{error:'Pod operation in progress; retry shortly'});
        // Commands get priority over periodic reads; Reset must not starve behind polling.
        commandWaiting=true;
        try {
          while(polling)await new Promise(resolve=>setTimeout(resolve,25));
        } finally {commandWaiting=false;}
        const action=url.pathname.split('/').pop();
        if(podsEnabled&&['reset','stop'].includes(action)) {
          operation=true;
          try{await monitor.remove();}finally{operation=false;}
        }
        operation=true;
        try {
          const previousRun=controller.state().network?.run_id;
          await controller.command(action,body);
          if(action==='reset'){
            await fs.promises.mkdir(path.dirname(yamlResetPath),{recursive:true});
            const temporary=yamlResetPath+'.tmp';
            await fs.promises.writeFile(temporary,JSON.stringify({clearedUnixMs:Date.now(),runId:previousRun||null}));
            await fs.promises.rename(temporary,yamlResetPath);
          }
        } finally {operation=false;}
        if(['reset','start'].includes(action))cleanup={status:'idle',error:null,runId:controller.state().runId};
        if(podsEnabled&&action==='start') {
          operation=true;
          monitor.deploy(controller.state().runId).catch(()=>{controller.command('stop');})
            .finally(()=>{operation=false;broadcast();});
        }
        json(200,snapshot());broadcast();
      } catch(e) {json(400,{error:e.message});}
      return;
      });
    }
    if (req.method !== 'GET') return json(405,{error:'Method not allowed'});
    let filename;
    try {filename=path.resolve(root,'.'+decodeURIComponent(url.pathname==='/'?'/index.html':url.pathname));}
    catch {return json(400,{error:'Invalid path'});}
    if (!filename.startsWith(root+path.sep)) return json(403,{error:'Forbidden'});
    fs.readFile(filename,(err,data)=>{
      if(err)return json(404,{error:'Not found'});
      const types={'.html':'text/html; charset=utf-8','.js':'text/javascript; charset=utf-8','.css':'text/css; charset=utf-8'};
      res.writeHead(200,{'Content-Type':types[path.extname(filename)]||'application/octet-stream','Cache-Control':'no-store'});res.end(data);
    });
  });
  const timer = setInterval(async()=>{
    if(polling||commandWaiting||operation&&controller.state().mode!=='pullpiri')return;
    polling=true;
    try { await controller.tick(); }
    catch(e) { controller.emit(`Controller error: ${e.message}`,[]); }
    finally {polling=false;}
    if(podsEnabled){polling=true;try{
      await monitor.refresh();
      const s=controller.state();
      if(['finished','stopped'].includes(s.status)&&cleanup.status!=='complete') {
        cleanup={status:'running',error:null,runId:s.runId};
        controller.emit('Shutdown started · Stop remaining demo Pods',[]);broadcast();
        await monitor.remove();
        await monitor.refreshStats();
        if(monitor.snapshot().pods.length)throw new Error('Demo Pods remain after shutdown');
        cleanup={status:'complete',error:null,runId:s.runId};
        controller.emit('Shutdown complete · All demo Pods removed · Web results retained',[]);
      } else if(!['finished','stopped'].includes(s.status)) {
        if(s.managed.remaining===0)await monitor.remove('ad','managed');
        if(s.original.remaining===0)await monitor.remove('ad','original');
        await monitor.refreshStats();
      }
    }catch(e){monitor.error=e.message;
      if(cleanup.status==='running'){
        cleanup={...cleanup,status:'failed',error:e.message};
        controller.emit(`Shutdown failed · ${e.message} · Will retry`,[]);
      }
    }finally{polling=false;}}
    broadcast();
  },options.intervalMs || 1000);
  server.on('close',()=>{clearInterval(timer);for(const res of clients)res.end();});
  return server;
}
if (require.main === module) {
  const args=process.argv.slice(2), idx=args.indexOf('--port');
  const config=require('./web_config').load();
  const port=Number(idx>=0?args[idx+1]:config.port);
  if(!Number.isInteger(port)||port<1||port>65535)throw new Error('Invalid listen port');
  createServer().listen(port,config.host,()=>console.log(`Network mode: ${process.env.PULLPIRI_NETWORK_MODE||'pullpiri'} · http://${config.host}:${port}`));
}
module.exports={createController,createServer};