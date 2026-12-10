/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
// Synthetic preview events only, not captured RPC traffic.
(function(root){
  'use strict';
  class QoSTrace{
    constructor(){this.reset();}
    reset(){this.events=[];this.sequence=0;this.cycle=0;this.lastTarget=null;this.current=null;}
    emit(time,from,to,operation,payload,level='INFO'){
      const event={id:++this.sequence,cycle:`qos-${this.cycle}`,time,from,to,operation,payload,level,kind:'SIMULATED'};
      this.events.push(event);this.events=this.events.slice(-240);this.current=event;
    }
    update(s){
      const key=`${s.limited}/${s.appliedLimited}`;
      if(key!==this.lastTarget){
        this.cycle++;
        this.emit(s.time,'NetworkQoS','NetworkQoS','InputBandwidthObserved',{usage:s.capacity});
        if(!s.iviOverride){
          this.emit(s.time,'NetworkQoS','NetworkPolicyExecutor','ApplyApplicationClasses',{limited:s.limited});
          this.emit(s.time,'NetworkPolicyExecutor','NetworkQoS','KernelReadback',{settingsMatched:true},'OK');
        }
        this.lastTarget=key;
      }
      return this.events;
    }
  }
  if(typeof module!=='undefined')module.exports=QoSTrace;else root.QoSTrace=QoSTrace;
})(globalThis);
