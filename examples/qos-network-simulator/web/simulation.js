/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
// Explicit preview fixture only; never substituted for failed real telemetry.
(function(root){
  'use strict';
  class Simulation{
    constructor(speed=120){this.reset(speed);}
    reset(speed=120){
      this.speed=Math.max(10,Math.min(150,Number(speed)||120));
      this.time=0;this.duration=300;this.total=1150;this.remaining=this.total;
      this.limited=false;this.appliedLimited=false;this.iviOverride=false;
      this.finished=false;this.mapCompletedAt=null;this.transitions=[];
      this.reconcilePhase='inactive';this.manualDrifts=0;this.cycles=0;
      this.snapshot=this.measure();
    }
    measure(){
      const low=Math.floor(this.time/10)%2===1;
      const capacity=low?23:97;
      return {capacity,network:low?'4G':'5G',bars:low?2:5};
    }
    tick(){
      if(this.finished)return this.state();
      this.snapshot=this.measure();
      const capacity=this.snapshot.capacity,before=this.limited;
      this.limited=capacity<40;
      this.appliedLimited=this.limited&&!this.iviOverride;
      this.reconcilePhase='qos-applied';
      if(before!==this.limited)this.transitions.push({time:this.time,type:this.limited?'limit':'restore'});
      const ivi=this.appliedLimited?3:Math.min(36,capacity/2);
      const ad=Math.min(capacity-ivi,this.remaining*8);
      this.remaining=Math.max(0,this.remaining-ad/8);
      this.snapshot={...this.snapshot,ad,ivi,throughput:ad+ivi};
      this.time++;
      if(this.remaining===0&&this.mapCompletedAt===null){this.mapCompletedAt=this.time;this.transitions.push({time:this.time,type:'mapComplete'});}
      this.finished=this.time>=this.duration;
      return this.state();
    }
    disturb(){
      if(this.iviOverride||this.finished)return false;
      this.iviOverride=true;this.appliedLimited=false;this.manualDrifts++;
      return true;
    }
    state(){return {...this.snapshot,time:this.time,duration:this.duration,speed:this.speed,total:this.total,
      remaining:this.remaining,limited:this.limited,appliedLimited:this.appliedLimited,reconcilePhase:this.reconcilePhase,
      iviOverride:this.iviOverride,manualDrifts:this.manualDrifts,cycles:0,finished:this.finished,mapCompletedAt:this.mapCompletedAt,
      distance:this.speed/3600*Math.max(0,this.duration-this.time),progress:1-this.remaining/this.total};}
  }
  if(typeof module!=='undefined')module.exports=Simulation;else root.Simulation=Simulation;
})(globalThis);
