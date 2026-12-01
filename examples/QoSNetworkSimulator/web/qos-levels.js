/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
'use strict';
const byId = id => document.getElementById(id);
let generation = 0;
let busy = false;
async function calculate() {
  if (busy) return;
  busy = true;
  const current = ++generation;
  byId('error').textContent = '';
  byId('summary').textContent = '계산 중';
  byId('result').replaceChildren();
  try {
    const response = await fetch('/api/qos-plan', {method:'POST', headers:{'Content-Type':'application/json'},
      body:JSON.stringify({budgetMbps:Number(byId('budget').value), yaml:byId('yaml').value,
        demandsMbps:JSON.parse(byId('demands').value || '{}'),
        inactiveModels:byId('inactive').value.split(',').map(s=>s.trim()).filter(Boolean)})});
    const value = await response.json();
    if (current !== generation) return;
    if (!response.ok) throw new Error(value.error || '계산 실패');
    const p = value.plan;
    byId('summary').textContent = `${p.degraded?'현재 수요에 필요한 최소량 미충족':'현재 수요에 필요한 최소량 충족'} · budget ${p.budgetMbps} / 배분 ${p.allocatedMbps} / 미사용 ${p.unallocatedMbps} Mbps · ${new Date().toLocaleTimeString()} · 커널 미적용`;
    const table = document.createElement('table');
    const header = table.createTHead().insertRow();
    for (const text of ['Model','Level','활동','선언 최소 Mbps','제공 수요 Mbps','수요 반영 최소 Mbps','미사용 최소 Mbps','배분 Mbps','미충족 Mbps']) {
      const th = document.createElement('th'); th.textContent=text; header.append(th);
    }
    const body = table.createTBody();
    for (const a of p.allocations) {
      const row = body.insertRow();
      for (const text of [a.model,a.level,a.active?'활성':'비활성',a.minBandwidthMbps,
        a.demandMbps ?? '미관측/포화 가정',a.effectiveMinimumMbps,a.unusedMinimumMbps,a.allocatedMbps,a.unmetMinimumMbps]) {
        row.insertCell().textContent=String(text);
      }
      const bar = document.createElement('div'); bar.className='bar';
      bar.style.width=`${p.budgetMbps ? a.allocatedMbps/p.budgetMbps*100 : 0}%`;
      row.cells[7].append(bar);
    }
    byId('result').append(table);
  } catch (error) {
    if (current !== generation) return;
    byId('summary').textContent = '계산 실패 · 이전 결과 표시하지 않음';
    byId('error').textContent = error.message;
  } finally {
    busy = false;
  }
}
async function example() {
  try {
    const response = await fetch('/api/qos-level-example');
    if (!response.ok) throw new Error('예제 읽기 실패');
    byId('yaml').value=(await response.json()).yaml;
    byId('inactive').value='';
    await calculate();
  } catch (error) {byId('error').textContent=error.message;}
}
byId('calculate').addEventListener('click',calculate);
byId('example').addEventListener('click',example);
byId('low-demand').addEventListener('click',()=>{byId('demands').value='{"emergency-map":1}';calculate();});
byId('full-demand').addEventListener('click',()=>{byId('demands').value='{"emergency-map":20}';calculate();});
for (const button of document.querySelectorAll('[data-budget]')) {
  button.addEventListener('click',()=>{byId('budget').value=button.dataset.budget;calculate();});
}
example();
setInterval(()=>{if(byId('refresh').checked)calculate();},1000);