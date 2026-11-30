<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
SPDX-License-Identifier: Apache-2.0
-->

# 요구량 기반 QoS 배분

[English](QOS_DEMAND.md)

> **Deadline · 기한 목표형:** 완료 기한을 목표로 대역폭을 조정합니다. **기한내에 완료를 보장하지 않습니다.**

## 요구량, 최소 요청량, 실제 수신량의 차이

기본 실험의 4가지 Model 유형은 Emergency 7 Mbps, Realtime 15 Mbps, BestEffort 30 Mbps,
Deadline 송신 상한 80 Mbps로 시작합니다. 이는 4가지 Model 유형에 그 속도가 보장된다는 뜻이
아닙니다. 요구량은 Model이 보내려는 양, Min은 같은 등급 안에서 우선 반영할 최소
요청량, 할당은 제품이 계산한 목표, RX는 실제 받은 속도입니다. 특히 혼잡으로
낮아진 RX를 원래 수요로 사용하면 배분이 계속 줄어들 수 있어 원본 송신 수요를
따로 보고합니다.

- `minBandwidthMbps` 생략 또는 0: 고정 예약 없음. `level`만으로 등록 가능.
- 배분 순서: Emergency → Realtime → Deadline → BestEffort → None.
  높은 등급의 요구량을 채운 뒤 남은 용량만 다음 등급으로 전달한다.
- Min 지정: 같은 등급 안에서만 실제 요구량까지의 Min을 먼저 반영하고,
  그 등급의 남은 요구량을 충족한다. 같은 등급의 부족분은 비례 배분한다.
  낮은 등급의 Min이 높은 등급의 요구량보다 우선하지 않으며 물리적 보장은 아니다.
- Deadline은 남은 다운로드 bytes와 목적지까지 남은 시간으로 필요 Mbps를 계산한다.
  추가 가속은 다른 Model의 요구량을 충족하고도 남는 용량에만 허용한다.
- `targetBandwidthMbps`는 선택적인 승인된 요구량 상한이며 Min과 별개.
- 요구량 보고가 없으면 미확인/포화로 취급하며 상태에 `demandKnown=false` 표시.
  제한된 RX를 요구량으로 추정하지 않으며 30Mbps 등의 고정 추정값도 사용하지 않음.

## 데모와 일반 서비스

데모의 Required RX는 Source의 송신 목표이며 Managed 수신 Model의
`targetBandwidthMbps`에도 전달한다. Min은 Use YAML Min을 선택하거나 CONFIG의
`applications[].minBandwidthMbps`를 명시한 경우에만 전달한다. Required RX를
자동으로 Min으로 예약하지 않는다.

외부 관리자는 Source 카운터의 `offered_demand_mbps`, 실제 누적 수신량과 남은
시간을 읽고 등록된 수신 Model 전체에 대해 `ReportObservations` 배치로 전달한다.
제품은 이 원본 관측으로 Deadline 필요 속도와 전달 효율 보정을 계산한다. Web이
미리 계산한 할당값을 보내는 구조가 아니다.

일반 서비스는 노드 로컬 요구량 보고 경로를 제공해야 한다:

```sh
qos-network-client --report-demand MODEL_ID MBPS
```

보고는 등록된 모델에만 허용되며 등록 해제 시 삭제된다. 현재 API는 기존
노드 로컬 loopback 신뢰 경계를 사용한다. 원격 인증/Model별 권한, 자동 요구량 추정,
보고 TTL은 제공하지 않는다. 보고자는 목표 변경/중지 시 갱신해야 한다.

4가지 Model 유형을 함께 보는 계산 예로 Emergency 7 Mbps, Realtime 15 Mbps,
BestEffort 30 Mbps를 요청하고 Deadline은 500 MB·250초가 남았다고 가정한다.
전달 효율이 1.0이면 Deadline 필요 속도는 16 Mbps다. 가용량이 40 Mbps일 때
Emergency 7 → Realtime 15 → Deadline 16 → BestEffort 2 Mbps 순으로 배분한다.
20 Mbps로 줄면 Emergency 7, Realtime 13 Mbps가 되고 나머지 목표는 0이다.
이는 기본값으로 항상 나오는 실측 결과가 아니라 배분 순서를 설명하는 예시다.

이는 할당 목표다. TCP payload RX는 헤더/손실/재전송으로 더 낮을 수 있으며,
상류 무선 병목의 전환 지연과 이미 유입된 패킷 경쟁을 제거하는 기능은 아니다.
