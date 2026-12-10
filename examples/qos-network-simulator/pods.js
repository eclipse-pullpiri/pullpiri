/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/

/**
 * Manage optional ownership-checked rootless diagnostic Pods and their statistics.
 * These optional sleep workloads are separate from the native TCP simulator lifecycle.
 * Errors: Podman failures and ownership mismatches are reported rather than
 * removing unrelated containers or claiming successful diagnostic cleanup.
 */
'use strict';
const {execFile} = require('node:child_process');
const {promisify} = require('node:util');
const exec = promisify(execFile);

// Dedicated simulator labels prevent modifying unrelated Pods.
class PodMonitor {
  constructor() {this.runId=null;this.pods=[];this.error=null;this.busy=false;this.stats=[];this.statsError=null;this.statsAt=null;this.statsBusy=false;}
  async command(args) {
    const {stdout} = await exec('podman',args,{timeout:30000,maxBuffer:2*1024*1024});
    return stdout;
  }
  async deploy(runId) {
    if(this.busy)throw new Error('Pod operation already running');
    if(!/^[a-f0-9-]{36}$/.test(runId))throw new Error('Invalid run ID');
    this.busy=true;this.runId=runId;this.error=null;
    try {
      for(const branch of ['original','qos'])for(const stream of ['ad','ivi']) {
        const name=`ppq-${runId.slice(0,8)}-${branch}-${stream}`;
        const labels=['--label','io.pullpiri.qos-simulator=true','--label',`io.pullpiri.run=${runId}`];
        await this.command(['pod','create','--name',name,'--network','none',...labels]);
        // Lifecycle diagnostic only; no network payload traffic.
        await this.command(['run','-d','--pull=never','--pod',name,'--name',`${name}-worker`,...labels,
          'docker.io/library/alpine:3.21.3','sleep','infinity']);
        await this.refresh();
      }
    } catch(e) {this.error=e.stderr||e.message;throw e;}
    finally {this.busy=false;await this.refresh();}
  }
  async refresh() {
    if(!this.runId)return;
    try {
      const raw=await this.command(['pod','ps','--filter',`label=io.pullpiri.run=${this.runId}`,'--format','json']);
      const pods=JSON.parse(raw||'[]');
      this.pods=pods.map(p=>({id:p.Id||p.ID,name:p.Name,status:p.Status,
        containers:p.Containers,branch:p.Name.includes('-original-')?'original':'qos',
        stream:p.Name.endsWith('-ad')?'ad':'ivi'}));
      this.error=null;
    } catch(e) {this.error=e.stderr||e.message;throw e;}
  }
  async remove(stream,branch) {
    await this.refresh();
    for(const pod of this.pods.filter(p=>(!stream||p.stream===stream)&&(!branch||p.branch===branch))) {
      // Recheck ownership immediately before destructive action.
      const info=JSON.parse(await this.command(['pod','inspect',pod.id]));
      const item=Array.isArray(info)?info[0]:info;
      if(item.Labels?.['io.pullpiri.run']!==this.runId||item.Labels?.['io.pullpiri.qos-simulator']!=='true')throw new Error('Pod ownership mismatch');
      // Stop first (SIGTERM + bounded grace period), then remove stopped resources.
      await this.command(['pod','stop','--time','3',pod.id]);
      await this.command(['pod','rm',pod.id]);
    }
    await this.refresh();
    // Drop statistics belonging to containers that no longer exist.
    const liveIds=new Set(this.pods.flatMap(p=>(p.containers||[]).map(c=>c.Id)));
    this.stats=this.stats.filter(s=>liveIds.has(s.id||s.Id||s.ID));
    if(!this.pods.length){this.stats=[];this.statsAt=null;this.statsError=null;}
  }
  async refreshStats() {
    if(this.statsBusy)return;
    const ids=this.pods.flatMap(p=>(p.containers||[]).filter(c=>c.Status==='running').map(c=>c.Id));
    if(!ids.length){this.stats=[];this.statsAt=null;this.statsError=null;return;}
    this.statsBusy=true;
    try {
      const raw=await this.command(['stats','--no-stream','--format','json',...ids]);
      this.stats=JSON.parse(raw||'[]');this.statsAt=new Date().toISOString();this.statsError=null;
    }catch(e){this.statsError=e.stderr||e.message;}
    finally{this.statsBusy=false;}
  }
  snapshot(){return {source:'podman',workload:'lifecycle-diagnostic',runId:this.runId,pods:this.pods,error:this.error,busy:this.busy,
    stats:this.stats,statsError:this.statsError,statsAt:this.statsAt};}
}
module.exports=PodMonitor;