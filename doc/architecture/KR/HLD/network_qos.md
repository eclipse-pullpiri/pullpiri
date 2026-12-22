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
| `qos-network-manager` | `src/player/qosnetworkmanager/src/main.rs` | 노드 로컬 gRPC 서버. 배분 계산 후 rtnetlink와 eBPF로 Linux 커널에 적용 (`tc`/`iptables` CLI는 대체 경로) |
| Podman 허용 목록 | `src/player/qosnetworkmanager/src/podman_guard.rs` | Manager의 모든 Podman 요청이 거치는 검사. 조회와 네트워크 생성(bridge, macvlan, ipvlan이며 subnet 등 다른 옵션 불가)·연결·해제만 허용 |
| `qos-network-client` | `src/tools/qos-network-client` | 상태 조회와 관측값 보고용 loopback CLI |

## 흐름

```mermaid
flowchart LR
    AC[ActionController] -- RegisterModel / RemoveModel --> QM[qos-network-manager]
    REP[관측 보고자] -- ReportObservations --> QM
    QM -- 허용 목록 --> PM[Podman]
    QM -- rtnetlink / eBPF 맵 --> K[Linux 커널]
```

- Downlink: WAN bridge의 HTB + Model별 fq_codel 리프. 목적지 Model WAN IP를 bridge egress의 eBPF 프로그램으로 분류합니다.
- Uplink: 모뎀 인터페이스의 HTB + fq_codel. 출발지 NAT 전에 분류하며, bridge ingress의 eBPF 프로그램이 출발지 Model WAN IP로 패킷에 mark를 달고 모뎀 egress의 eBPF 프로그램이 mark로 HTB class를 고릅니다.
- 대여: Model class는 배분된 속도를 보장하고, 쓰지 않는 보장 대역폭은 적응형 제어기(유지 시간, 안전 여유, 즉시 회수)가 커널 class 카운터만 보고 하위 class에 빌려 줍니다. 자세한 내용은 네트워크 QoS 가이드를 보세요.
- 노드당 `wanIf` 하나: Wi-Fi와 5G처럼 링크가 여럿이면 배포 환경이 bridge 등 하나의 인터페이스로 묶고, 모뎀은 묶음 전체의 합산 용량을 보고합니다.

## 커널 제어

- 자식 프로세스를 만들지 않습니다. qdisc, class, 통계, Model network namespace의 기본 경로는 rtnetlink(`netlink.rs`)로 처리합니다. namespace 진입은 전용 스레드에서 `setns`로 합니다.
- 분류는 tc eBPF 프로그램(`ebpf/`, `bpf.rs`)이 합니다. Model WAN IP를 맵에서 찾아 `skb->priority`를 설정하면 HTB leaf class가 바로 정해집니다. Manager는 바뀐 맵 항목만 다시 쓰고 읽어서 검증합니다.
- attach는 TCX를 먼저 시도하고, 커널이 거부하면 clsact `cls_bpf` 필터로 넘어갑니다. 사용한 방식은 QoS 상태의 `classifierAttach`로 보고합니다.
- 대체 경로: eBPF 오브젝트가 빌드되지 않았거나, BPF 권한이 없거나, `PULLPIRI_QOS_CLASSIFIER=cli`이면 기존 `tc filter`(Downlink)와 iptables `CLASSIFY`(Uplink)를 그대로 사용합니다(`classifierAttach: cli`).
- `ReportObservations`는 Deadline Model 전체를 포함해야 하며, 다른 Model은 생략할 수 있습니다. 생략한 Model은 보고값에 따른 수요 보정을 받지 않고, 운영자가 `kind: Network`의 `wanQoS`에 선언한 `targetBandwidthMbps`가 수요가 됩니다. 목표를 선언하지 않았다면 수요를 알 수 없는 상태(saturated)로 처리합니다. 5초 관측 만료는 Deadline Model이 등록된 동안에만 적용합니다.

## 권한 경계

Manager가 Podman 소켓을 가지므로 호출 범위 제한은 별도 프로세스가 아니라 허용 목록(`podman_guard.rs`) 코드로 지킵니다. Manager는 호스트 네트워크 관리(rtnetlink, eBPF 프로그램·맵,
Model network namespace. `tc`/`iptables`는 대체 경로에서만)가 필요하지만 컨테이너 생성·시작·삭제는 할 수 없으며,
워크로드 수명주기는 NodeAgent가 담당합니다.
eBPF 분류기를 올리려면 `CAP_NET_ADMIN`에 더해 `CAP_BPF`가 필요합니다. 설치 스크립트는 이미지의 `qos-network-manager`에 분류기가 들어 있을 때만 이를 추가합니다.
