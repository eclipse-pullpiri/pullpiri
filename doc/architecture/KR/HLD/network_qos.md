<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.

SPDX-License-Identifier: Apache-2.0
-->

# Network QoS (WAN) 아키텍처

셀룰러/Wi-Fi 모뎀 같은 WAN 링크의 대역폭을 QoS 등급(Emergency > Realtime > Deadline > BestEffort)에
따라 Model 간에 배분하는 선택 기능입니다.
설정과 사용법은 [Network QoS 가이드](../../../guides/network-qos_KO.md)를 참조하세요.

## 구성 요소

| 구성 요소 | 위치 | 역할 |
|-----------|------|------|
| WAN Network / `wanQoS` 타입 | `src/common/src/spec/artifact/network` (`qos/` 하위 모듈) | Network 스펙, QoS 선언과 등록 계약을 구성 요소 간에 공유 |
| ActionController | `src/player/actioncontroller/src/qos_network_lifecycle.rs` | 워크로드 시작·종료에 맞춰 QoS Manager에 Model 등록·해제, 실패 시 롤백 |
| `qos-network-manager` | `src/player/qosnetworkmanager/src/main.rs` | 노드 로컬 gRPC 서버. 배분 계산 후 Linux `tc`/`iptables` 적용 |
| Podman 허용 목록 | `src/player/qosnetworkmanager/src/podman_guard.rs` | Manager의 모든 Podman 요청이 거치는 검사. 조회와 네트워크 생성(bridge, macvlan, ipvlan이며 subnet 등 다른 옵션 불가)·연결·해제만 허용 |
| `qos-network-client` | `src/tools/qos-network-client` | 상태 조회와 관측값 보고용 loopback CLI |

## 흐름

```mermaid
flowchart LR
    AC[ActionController] -- RegisterModel / RemoveModel --> QM[qos-network-manager]
    REP[관측 보고자] -- ReportObservations --> QM
    QM -- 허용 목록 --> PM[Podman]
    QM -- tc / iptables --> K[Linux 커널]
```

- Downlink: WAN bridge의 PRIO + 흐름별 TBF, 목적지 Model WAN IP로 분류합니다.
- Uplink: 모뎀 인터페이스의 PRIO + TBF, 출발지 NAT 전에 iptables `CLASSIFY`로 분류합니다.
- 노드당 `wanIf` 하나: Wi-Fi와 5G처럼 링크가 여럿이면 배포 환경이 bridge 등 하나의 인터페이스로 묶고, 모뎀은 묶음 전체의 합산 용량을 보고합니다.

## 권한 경계

Manager가 Podman 소켓을 가지므로 호출 범위 제한은 별도 프로세스가 아니라 허용 목록(`podman_guard.rs`) 코드로 지킵니다. Manager는 호스트 네트워크 관리(`tc`, `iptables`,
Model network namespace)가 필요하지만 컨테이너 생성·시작·삭제는 할 수 없으며,
워크로드 수명주기는 NodeAgent가 담당합니다.
