<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
SPDX-License-Identifier: Apache-2.0
-->
# 요구량 기반 QoS 배분

- `minBandwidthMbps` 생략 또는 0: 고정 예약 없음. `level`만으로 등록 가능.
- 배분 순서: Emergency → Realtime → Deadline → BestEffort → None.
  높은 등급의 요구량을 채운 뒤 남은 용량만 다음 등급으로 전달한다.
- Min 지정: 같은 등급 안에서만 실제 요구량까지의 Min을 먼저 반영하고,
  그 등급의 남은 요구량을 충족한다. 같은 등급의 부족분은 비례 배분한다.
  낮은 등급의 Min이 높은 등급의 요구량보다 우선하지 않으며 물리적 보장은 아니다.
- Deadline은 남은 다운로드 bytes와 목적지까지 남은 시간으로 필요 Mbps를 계산한다.
  추가 가속은 다른 앱의 요구량을 충족하고도 남는 용량에만 허용한다.
- `targetBandwidthMbps`는 선택적인 승인된 요구량 상한이며 Min과 별개.
- 요구량 보고가 없으면 미확인/포화로 취급하며 상태에 `demandKnown=false` 표시.
  제한된 RX를 요구량으로 추정하지 않으며 30Mbps 등의 고정 추정값도 사용하지 않음.

## 데모와 일반 서비스

데모의 Required RX는 Source의 송신 목표다. 모델 YAML의 Min/Target을 자동
생성하지 않는다. 외부 관리자가 Source 카운터의 `offered_demand_mbps`를 읽고
등록된 수신 모델에 `ReportDemand`로 전달한다. 공통 시작 게이트 해제 전에 보고하며,
실행 중 목표가 바뀌면 재보고한다. 데모 CONFIG JSON에는 선택적으로
`applications[].minBandwidthMbps`를 지정할 수 있다. 화면의 Required RX를
자동으로 Min으로 예약하지 않는다.

일반 서비스는 노드 로컬 요구량 보고 경로를 제공해야 한다:

```sh
qos-network-client --report-demand MODEL_ID MBPS
```

보고는 등록된 모델에만 허용되며 등록 해제 시 삭제된다. 현재 API는 기존
노드 로컬 loopback 신뢰 경계를 사용한다. 원격 인증/앱별 권한, 자동 요구량 추정,
보고 TTL은 제공하지 않는다. 보고자는 목표 변경/중지 시 갱신해야 한다.

예: Min 없이 요구량 10/5/35Mbps를 보고하면 용량 35/12/10Mbps에서
각각 10/5/20, 10/2/0, 10/0/0Mbps로 할당한다. 낮은 등급에 명시적 Min이
있어도 높은 등급을 먼저 채우므로 위 숫자는 바뀌지 않는다.

이는 할당 목표다. TCP payload RX는 헤더/손실/재전송으로 더 낮을 수 있으며,
상류 무선 병목의 전환 지연과 이미 유입된 패킷 경쟁을 제거하는 기능은 아니다.