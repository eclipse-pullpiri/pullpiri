<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
SPDX-License-Identifier: Apache-2.0
-->

# 네트워크 QoS

- [English](network-qos.md)

## Overview

여러 Model이 같은 네트워크를 사용할 때 무선 용량이 줄어들면 모든 Model의 요구량을
동시에 충족할 수 없습니다. Network QoS는 Model에 선언된 중요도와 다운로드
기한을 읽고, 남은 용량을 어떤 순서로 배분할지 결정합니다. 계산한 목표는 Linux
커널의 흐름별 속도 제한으로 적용합니다. Model의 실제 처리량이나 패킷 지연을 보장하는
기능은 아니므로 목표 할당과 실제 수신량을 함께 확인해야 합니다.

<!-- TODO: 예제 전용 repository가 생기면 예제 링크를 추가합니다. -->

## How It Works

- Model / Package → ActionController QoS 검증 → 워크로드 시작 → `RegisterModel` → 노드 로컬 QoS Manager
- Model 관측값 → `ReportObservations` → 필요 속도 계산 → 대역폭 배분 → WAN bridge의 Linux HTB / Model별 fq_codel, Model WAN IP eBPF 분류기
- 종료 → `RemoveModel` → 해당 흐름 제거; 마지막 등록 해제 → 루트 큐 정리
- 외부 책임: 기존 네트워크 구성, 원본 수요·진행량 보고자, 링크 용량 보고자(모뎀)

역할은 다음과 같이 나뉩니다. Package는 Model별 QoS 요구사항을 선언하고,
ActionController는 워크로드의 시작·종료에 맞춰 QoS 등록을 관리합니다. 외부 보고자는
실제 송신 목표, 누적 수신량과 남은 시간을 전달합니다. QoS Manager는 이 값과
모뎀이 보고한 최근 1초의 링크 용량을 바탕으로 목표를 계산하고 커널 설정을 적용합니다.

## Configuration

### Network(networkType: wan)와 Package

```yaml
apiVersion: v1
kind: Network
metadata: {name: map-download-net}   # Model마다 Network를 하나씩 두고 QoS를 여기에 선언
spec:
  networkType: wan         # QoS Manager가 관리하는 차량 외부망(모뎀·셀룰러·인터넷)
  wanIf: wwan0            # 모뎀 쪽 인터페이스
  wanQoS:
    level: Deadline
    targetBandwidthMbps: 80
    downloadTargetBytes: 500000000
---
apiVersion: v1
kind: Package
metadata: {name: map-download}
spec:
  pattern:
    - type: plain
  models:
    - name: map-download
      node: HPC
      resources:
        volume: null
        network: map-download-net   # 기존과 같은 문자열: 위 kind: Network의 이름
```

- **차량 Network(기본):** 모든 Model은 Podman 기본 네트워크에 연결되며, 이것이 차량 내 통신의 기본 인터페이스입니다. 차량 내 통신 프로토콜은 OEM이 선택하며 WAN QoS는 이 경로에 관여하지 않습니다.
- **WAN(선택):** 5G/4G/Wi-Fi 모뎀에 연결된 Bridge 인터페이스입니다. `resources.network`가 `networkType: wan` Network를 가리키는 Model만 QoS Manager가 WAN에 연결합니다. 연결 후 Model 안의 기본 경로를 WAN 게이트웨이로 바꾸고, Model의 **WAN IP로 트래픽을 구분**합니다.
- 방향: 방향을 구분하지 않는 기본 형식(`level`, `targetBandwidthMbps`, `downloadTargetBytes`)은 Downlink로 처리합니다. Uplink를 제어하려면 등급은 하나만 두고 방향별 항목을 따로 선언합니다.
  ```yaml
  spec:                       # kind: Network
    networkType: wan
    wanIf: wwan0
    wanQoS:
      level: Deadline
      downlink: {targetBandwidthMbps: 80, downloadTargetBytes: 500000000}
      uplink: {targetBandwidthMbps: 20, uploadTargetBytes: 500000000}
  ```
  Downlink는 WAN bridge에서 목적지 IP(Model WAN IP)로, Uplink는 `wanIf` 인터페이스에서 제어합니다. 모뎀 경로에서 출발지 NAT가 일어나므로 Uplink는 NAT 전에 eBPF 프로그램으로 출발지 IP(Model WAN IP)를 분류합니다(ingress 프로그램이 패킷에 mark를 달고 모뎀 egress 프로그램이 HTB class를 고릅니다).
- `wanQoS`는 Model이 `resources.network`로 참조하는 `kind: Network`에 선언합니다. 워크로드(Model)와 그가 쓰는 리소스를 분리하기 위해서이며, `resources.network`는 기존과 같은 이름 문자열 그대로입니다. `wanQoS`는 WAN 안에서의 등급과 대역폭이고, 생략하면 BestEffort로 등록됩니다. `networkType: wan`이 WAN Network의 표시이며, 이것 없이 `wanQoS`를 적으면 거부합니다. `networkType: wan`이 아닌 Network(`dummy` 등)는 기존 경로 그대로이며 QoS를 거치지 않습니다.
- WAN 링크는 Network 이름이 아니라 `wanIf`(모뎀 쪽 인터페이스)로 구분합니다. 등급이 Model마다 다르므로 Model마다 자기 Network를 참조하고, `wanIf`가 같은 Network들은 Podman 네트워크(`pullpiri-wan-<wanIf>`) 하나를 함께 씁니다. Podman이 비어 있는 대역을 고르고 QoS Manager가 gateway를 읽습니다. 노드는 `wanIf` 하나만 받으므로 `wanIf`가 다른 Network는 거부합니다. 차량에 Wi-Fi와 5G처럼 링크가 여럿이면, 배포 환경이 bridge 등으로 하나의 인터페이스로 묶어 그 이름을 `wanIf`로 지정합니다. QoS Manager는 그 인터페이스 하나만 봅니다.
- QoS는 Model 자체가 아니라 배포 속성이므로 Model YAML은 변경하지 않습니다.
- `minBandwidthMbps`: 같은 등급 안에서 예약할 최소 대역폭입니다(선택, 기본 0). 하위 등급의 최소량이 상위 등급의 수요보다 먼저 배분되지는 않습니다.
- `targetBandwidthMbps`: 승인된 수요의 상한입니다(선택). 예약이 아니므로 `80`이라고 적어도 80 Mbps를 미리 잡아 두지 않습니다. 수요와 상한을 모두 적지 않으면 수요가 충분히 크다고 보고 배분합니다.
- `downloadTargetBytes`: 완료할 목표 크기입니다(예: 500 MB).
- `wanQoS`를 생략하면 **BestEffort와 같은 순위로 배분**합니다. QoS를 적지 않았다고 우선순위가 낮아지지 않습니다.
- `level`: Emergency, Realtime, Deadline, BestEffort 중 하나입니다.

## Bandwidth Allocation

먼저 높은 등급의 수요를 처리하고, 남은 용량을 다음 등급으로 넘긴다고 생각하면
이해하기 쉽습니다. 예를 들어 Emergency가 7 Mbps, Realtime이 15 Mbps를 요구하는데
전체 용량이 20 Mbps라면 각각 7 Mbps와 13 Mbps가 목표가 됩니다. 이때 하위 등급의
최소 요청량이 있어도 높은 등급보다 먼저 가져가지는 못합니다.

- 처리 순서: **Emergency → Realtime → Deadline → BestEffort**. 상위 등급의 수요를 처리한 뒤 남은 용량을 다음 등급에 배분합니다.
- 우선순위는 대역폭이 모자랄 때 배분하는 순서를 뜻합니다. 고정 비율로 나누거나 패킷 지연을 보장하지는 않습니다.

| 등급 | 배분 규칙 |
|---|---|
| Emergency | 수요 범위 내 최우선 배분 |
| Realtime | Emergency 이후 잔여 용량 배분 |
| Deadline | **부하 분산형**: 기한까지 필요한 속도만 BestEffort보다 먼저 받고, 가속은 모든 다른 Model 수요 충족 후 남는 용량에서만 사용 |
| BestEffort | 상위 등급 수요 처리 후 잔여 용량 배분. `qos`를 생략한 Model 포함 |

- Emergency / Realtime: 원본 수요와 승인된 상한 안에서 요청합니다. 상위 등급이 용량을 모두 쓰면 하위 등급의 목표는 0이 될 수 있습니다.
- Deadline: 남은 크기와 남은 시간으로 필요 속도를 계산하고 전달 효율로 보정합니다. 상한이 80 Mbps여도 무조건 80 Mbps를 요청하지는 않습니다. 보정한 필요량은 BestEffort보다 먼저 배분하고, 일찍 끝내기 위한 추가 가속은 남는 용량에서만 씁니다.
- BestEffort: 예약 없이 남은 용량을 씁니다. Deadline이 부족분을 보충하는 동안은 잠시 줄었다가, 보정 수요가 줄거나 다운로드가 끝나면 용량을 돌려받습니다.
- 같은 등급: 선언한 최소량을 먼저 반영하고 남은 수요는 비례해서 나눕니다. 최소량도 모자라면 비율대로 줄입니다. 하위 등급의 최소량이 상위 등급의 수요보다 먼저 배분되지는 않습니다.
- 최소량이 없는 같은 등급의 예: 수요가 10/30 Mbps이고 쓸 수 있는 용량이 20 Mbps이면 5/15 Mbps로 배분합니다.
- `wanQoS`를 생략한 Model: BestEffort 순위로 배분합니다. QoS Manager에 등록되지 않은 트래픽은 등록된 흐름에 배분하고 남은 용량을 쓰며, 1 kbit/s로 막지 않습니다.

### Deadline은 "급한 것"이 아니라 부하 분산(Load Balancing)용 Priority입니다

Deadline을 "Emergency처럼 먼저 받는 등급"으로 오해하는 경우가 많습니다. 의도는 반대입니다.

- **목적:** 큰 다운로드(예: 지도 500 MB)를 받는 동안, 현재 무선 대역폭에서 서비스 중인
  다른 Model(위치·영상통화·영상 스트리밍 등)의 대역폭을 **최대한 지켜주는 것**입니다.
- **방법:** 가능한 만큼 한꺼번에 받지 않고 `남은 크기 ÷ 남은 시간`으로 계산한 **필요 속도만**
  받습니다. 기한까지 시간을 넓게 써서 다운로드 부하를 펼쳐 놓는 방식입니다.
- **무선 대역폭 변화에 따른 동작:** 대역폭이 줄면 Emergency·Realtime이 먼저 유지되고 Deadline은
  남은 만큼만 받습니다. 대역폭이 늘어 모든 Model의 수요가 채워지고도 남으면, 그 여유분으로만
  앞당겨 받습니다. 덕분에 나중에 대역폭이 나빠졌을 때 필요한 속도가 커지는 것을 줄입니다.
- **BestEffort와의 관계:** 기한을 맞추는 데 필요한 속도만큼은 BestEffort보다 먼저 받습니다.
  그 이상(조기 완료용 가속)은 BestEffort를 포함한 다른 Model의 수요를 줄이지 않습니다.
- **Emergency와의 차이:** Emergency는 수요 전체를 최우선으로 받고, Deadline은 필요 속도만 받습니다.
  Deadline 상한(`targetBandwidthMbps`)이 80 Mbps여도 80 Mbps를 먼저 가져가지 않습니다.

예를 들어 40 Mbps에서 Deadline을 Emergency처럼 처리하면 지도가 남은 18 Mbps를 모두 가져가
영상 스트리밍은 0이 됩니다. 부하 분산형 Deadline은 필요한 16 Mbps만 받고 2 Mbps를 영상
스트리밍에 남깁니다(아래 표의 40 Mbps 행).

- 입력: Emergency 7, Realtime 15, BestEffort 30 Mbps. Deadline은 남은 크기 500 MB, 남은 시간 250초, 상한 80 Mbps
- 가정: 전달 효율은 1.0이고, Deadline의 보정 수요는 필요 속도와 같습니다.
- Deadline 필요 속도: `remainingBytes × 8 / max(secondsLeft, 0.5) / 1000000` = 16 Mbps
- 표의 값은 페이로드 기준 배분 목표입니다. 쓰지 않는 용량이 있을 때에 한해 최대 6%의 패킷 헤더 여유분을 더하며, 이 값은 `kernelRateMbps`와 `overheadAllowanceMbps`로 따로 표시합니다.

| 무선 대역폭(Mbps) | Emergency | Realtime | Deadline | BestEffort |
|---:|---:|---:|---:|---:|
| 60 | 7 | 15 | 16 | 22 |
| 40 | 7 | 15 | 16 | 2 |
| 30 | 7 | 15 | 8 | 0 |
| 20 | 7 | 13 | 0 | 0 |

- 40 Mbps 행: Emergency 7 + Realtime 15를 주고 18이 남으면, Deadline이 16을 받고 BestEffort에 2 Mbps가 남습니다.
- 같은 조건에서 전달 효율이 0.8이면 Deadline의 보정 수요는 20 Mbps가 됩니다. 실제 배분은 남은 18 Mbps로 제한되고 BestEffort는 0 Mbps이며, 현재 배분으로는 기한을 놓칠 위험이 있는 상태가 됩니다.

표의 Deadline 16 Mbps는 500 MB를 250초 안에 보내기 위한 필요 속도입니다.
즉 지도 Model의 상한이 80 Mbps여도 매번 80 Mbps 전체를 먼저 가져가지 않습니다.
다만 손실 때문에 할당 대비 실제 전달량이 줄면 필요 수요를 보정합니다. 보정분도
Emergency와 Realtime보다 우선하지 않으며, 조기 완료를 위한 추가 가속은 다른 Model의
수요까지 처리하고 남은 용량에서만 가능합니다. 다운로드가 끝나면 그 수요는 0이 됩니다.

또한 표의 0은 페이로드 목표입니다. 할당이 없는 class도 HTB rate 최대 8 KB/s(64 kbit/s, 아주 작은 예산에서는 더 낮음)를 유지하므로 작은 전송은
계속될 수 있고, 실제 관측값이 항상 정확히 0이 되지는 않습니다. 표는 배분 규칙을 설명하는 계산 예시이며
실측 성능이나 완료 보장의 근거로 사용하지 않습니다.

## 사용 시 알아둘 점

Deadline은 완료 기한을 목표로 대역폭을 조정하지만 **기한 내 완료를 보장하지 않습니다.**
또한 할당 목표가 0이어도 class마다 TCP 유지용 하한 최대 8 KB/s(64 kbit/s)가 있으므로 완전한 차단은 아닙니다.
이 하한은 보장이 아니며, 선점된 TCP 흐름이 끊기지 않게만 합니다(아래 "선점 하한" 참고).
현재는 노드 로컬 WAN Network에서 Model의 IPv4 WAN IP로 흐름을 구분합니다. QoS 선언을 바꾸려면 Model을
종료한 뒤 다시 시작하세요. 이 기능은 처리량·지연·기한 준수나 안전 인증을 보장하지 않습니다.

## 더 알아보기

- Simulator 사용법: 설치부터 실행, 화면 확인까지의 안내는 후속 PR에서 별도로 제공합니다.

## Deployment Considerations

### Limitation

현재 QoS는 노드 로컬 동작만 지원합니다. Master에서 대상 Slave로 QoS 등록을 전달하거나
Slave의 인터페이스·네트워크 설정을 자동 구성하는 기능은 없으며, 노드별 사전 설정이
필요합니다. 다중 노드 QoS 연동은 다음 버전에서 구현할 예정입니다.

### 지원 환경

| 항목 | 요구사항 |
|---|---|
| 커널 (QoS Manager) | `CONFIG_NET_SCH_HTB`, `CONFIG_NET_SCH_FQ_CODEL` |
| eBPF 분류기 (기본) | `CONFIG_BPF_SYSCALL`, `CAP_BPF`와 `CAP_NET_ADMIN`. 커널 6.6 이상은 TCX로 attach하고, 그보다 낮은 커널의 `cls_bpf` 대체 attach에는 `CONFIG_NET_SCH_INGRESS`(clsact)와 `CONFIG_NET_CLS_BPF`도 필요합니다. 이미지는 nightly와 `bpf-linker`로 빌드해야 함(`containers/Dockerfile`이 처리) |
| 대체 경로 (eBPF 없음) | iproute2 5.5 이상, `CONFIG_NET_CLS_U32`, `CONFIG_NET_CLS_MATCHALL`. Uplink는 `CONFIG_NETFILTER_XT_TARGET_CLASSIFY`와 `iptables`도 필요 |
| 커널 (QoSNetworkSimulator 전용) | `CONFIG_NET_SCH_NETEM`, BBR 선택 시 `CONFIG_TCP_CONG_BBR` |
| IP 버전 | IPv4 전용. QoS 인터페이스의 IPv6 트래픽은 분류하지 않음 |

이전 버전 iproute2에서는 분류기 설정이 실패하여 모든 QoS 등록이 거부됩니다.

### 커널 제어 비용

QoS Manager는 실행 중에 `tc`, `iptables`, `nsenter` 프로세스를 띄우지 않습니다. 한 장비(Xeon w7-3445, 커널 6.8.2-rt11)에서 항목마다 한 번 측정한 값입니다. Model 4개, 제어 경로는 100회 평균이고 패킷 경로는 dummy 장치에서 패킷 30만 개를 7회 보낸 중앙값입니다.

| 제어 경로 (관측 보고 1회) | CLI | rtnetlink / eBPF | 비율 |
|---|---|---|---|
| qdisc 조회 | 1327.7 us | 30.8 us | 1/43 |
| Uplink 규칙 조회 (`iptables -S` 대 맵 read-back) | 952.9 us | 20.6 us | 1/46 |
| Downlink 분류기 적용·검증 (Model 4개) | 7925.6 us | 26.7 us | 1/297 |
| Uplink 분류기 적용·검증 (Model 4개) | 8389.7 us | 32.0 us | 1/262 |

| 패킷 경로 (패킷당 추가 비용, Model 15개) | u32 필터 | eBPF |
|---|---|---|
| 마지막 Model 목적지 | +164.7 ns | +29.7 ns |
| Model이 아닌 목적지 | +186.1 ns | +63.8 ns |

u32 필터는 순서대로 검사하므로 Model 수에 따라 비용이 늘고, eBPF 프로그램은 맵 조회 한 번입니다(커널 안에서 실행당 약 51 ns, Model 수와 무관). Model이 4개일 때는 차이가 측정 잡음 안에 있습니다. 결과는 하드웨어와 커널에 따라 다르므로 대상 장비에서 직접 측정하세요.

### Simulator와 실제 서비스의 구분

Web, SimulatorControl, 외부 무선 Simulator와 비교용 송수신 워커는 **QoS 설명을 위한
Simulator 구성**입니다. 실제 서비스에서는 이들을 필수 구성으로 배포하지 않습니다.
대신 QoS를 지원하는 Pullpiri 공통 모듈·ActionController·NodeAgent와 별도 프로세스인
`qos-network-manager`를 배포하고, 실제 Model과 신뢰할 수 있는 관측 보고자를 연결합니다.

현재 QoS RPC는 loopback만 지원합니다. ActionController의 QoS 호출과 보고자가
Manager에 접근할 수 있도록 동일 호스트의 loopback을 공유하는 배치를 사용해야 합니다.
서로 다른 컨테이너의 `127.0.0.1`은 네트워크 namespace를 공유하지 않으면 서로 다른
주소입니다. 원격 노드 간 인증 통신이나 다중 노드의 자동 QoS 라우팅을 전제로 배포하지 마세요.

### WAN Network와 QoS Manager 배치

- WAN 정의(업링크, 대역, 게이트웨이)는 `kind: Network`(`networkType: wan`)로 배포합니다. 별도 운영자 설정 파일은 사용하지 않습니다.
- QoS Manager는 WAN Podman 네트워크를 만들고 Model을 연결한 뒤, 호스트의 WAN bridge에서 IP별 HTB class와 fq_codel을 적용합니다. 2초마다 연결과 IP를 다시 확인하여 재시작으로 바뀐 IP를 반영합니다.
- 대역폭 제어는 호스트가 **라우팅해서 WAN bridge로 넣는** 트래픽에 적용됩니다. 모뎀(업링크)에서 들어온 패킷이 호스트 라우팅을 거쳐 WAN bridge로 가도록 경로와 방화벽(FORWARD 허용)을 준비하세요.
- QoS Manager는 Podman을 허용 목록(`podman_guard.rs`)을 거쳐서만 호출합니다. 허용하는 것은 컨테이너·네트워크 조회와 네트워크 생성·연결·해제이고, 컨테이너 생성·시작·삭제는 거부합니다. 워크로드는 NodeAgent만 만듭니다. 이 허용 목록은 Manager 프로세스 안에서 코드로 지켜지므로 Manager가 Podman 소켓을 직접 마운트해야 합니다.

```ini
# qos-network-manager (Model 네트워크 공간에 들어가기 위해 --pid=host, Podman 소켓 마운트,
# CAP_BPF는 이미지에 eBPF 분류기가 있을 때만 설치 스크립트가 추가)
PULLPIRI_QOS_NODE=vehicle-node-01
PULLPIRI_QOS_LISTEN=127.0.0.1:50093
PULLPIRI_QOS_PODMAN_SOCKET=/run/podman/podman.sock
# ActionController / 관측 보고자
PULLPIRI_QOS_ENDPOINT=http://127.0.0.1:50093
```

**차량 Network의 인터넷 출구 (권장 사항)**

차량 Network(Podman 기본 네트워크)에는 NAT로 인터넷에 나가는 경로가 남아 있어, WAN을 선언하지 않은 Model도 QoS 없이 인터넷에 접근할 수 있습니다. 운영 환경에서는 노드 방화벽으로 기본 네트워크에서 모뎀 방향으로 나가는 트래픽을 차단하는 것을 권장합니다.

### 실제 수요·진행량과 가용 용량 연결

Simulator의 CONFIG·모의 시계 대신 실제 서비스가 원본 송신 수요, 누적 수신 바이트와
완료까지 남은 시간을 보고해야 합니다. Deadline에는 다운로드 목표와 실제 업무 기한에
맞춘 `secondsLeft`가 필요합니다. Web이 없어도 동작하도록 노드 로컬 보고자를 구성하고,
Deadline Model 전체를 포함한 `ReportObservations` 배치를 갱신하세요. 다른 Model은 생략할 수 있습니다. 생략한 Model은 보고값에 따른 수요 보정을 받지 않고, 운영자가 `kind: Network`의 `wanQoS`에 선언한 `targetBandwidthMbps`가 수요가 됩니다. 목표를 선언하지 않았다면 수요를 알 수 없는 상태(saturated)로 처리합니다. 5초 관측 만료는 Deadline Model이 등록된 동안에만 적용합니다.

무선 링크 대역은 4G/5G 모뎀이 RI, DL/UL MCS, 할당받은 PRB, BLER을 바탕으로 방향별(Downlink/Uplink) 최대 링크 대역을
추정해 1초 주기로 보고하는 구성이 전제입니다. `wanIf` 인터페이스 뒤에 여러 링크를 묶었다면 보고값은 묶인 링크 전체의 합산 용량이어야 합니다. 모뎀 쪽 추정과 보고는 배포 환경이 구현해야 하는 항목이며, 이 문서는 보고
형식만 정의합니다. 신뢰할 수 있는 제공자가 `PULLPIRI_QOS_CAPACITY_FILE`이 가리키는 파일에
`downlinkCapacityMbps`, `uplinkCapacityMbps`(Downlink 값으로 대체하지 않음)와 `observedUnixMs`를 갱신해야 합니다. 형식은 아래 보고 형식 절을 봅니다.
방향별 예산(CurrentBudgetMbps)은 최근 1초 동안 보고된 링크 용량입니다.
제공자가 없으면 등록이 거부되고, 보고가 10초 넘게 끊기면 노서비스로 판단해 등록과 재배분을 거부합니다.
Model별 `minBandwidthMbps`는 관측 용량 안에서의 하한이며 용량에 더해지지 않습니다. 커널 계획에는 최소 양수 예산을 쓰므로 용량 0을 완전한 차단으로
해석하면 안 됩니다. 단절 처리와 차량 신호의 유효성 검증은 배포 시스템의 책임입니다.

### 링크 용량 보고 형식

제공자는 `PULLPIRI_QOS_CAPACITY_FILE`이 가리키는 파일에 JSON 객체 하나를 쓰고, 1초마다 다시 씁니다.

```json
{"downlinkCapacityMbps": 85, "uplinkCapacityMbps": 30, "observedUnixMs": 1796700000000}
```

| 키 | 타입과 범위 | 의미 |
|---|---|---|
| `downlinkCapacityMbps` | 정수, 0..10000 | `wanIf` 인터페이스의 Downlink(인터넷 -> Model) 최대 용량(Mbps). Downlink 예산으로 쓰입니다 |
| `uplinkCapacityMbps` | 정수, 0..10000 | Uplink(Model -> 인터넷) 최대 용량(Mbps). Uplink 예산으로 쓰이며 Downlink 값으로 대체하지 않습니다 |
| `observedUnixMs` | 정수, Unix 시각(밀리초) | 값을 측정한 시각 |

- 방향마다 자기 키만 읽습니다. 등록된 Model이 없는 방향의 키는 없어도 됩니다.
- 키가 없거나 정수가 아니거나 10000을 넘으면 거부합니다(`Missing or invalid <key>`).
- 10초보다 오래되었거나 1초 넘게 미래인 보고는 노서비스로 보고 거부합니다(`Stale capacity observation`).
- 용량 0은 완전한 차단이 아니라 1 Mbps 예산으로 적용합니다.
- Manager는 매번 파일 전체를 읽습니다. 쓰는 도중의 파일을 읽지 않도록 임시 파일을 같은 디렉터리에 쓴 뒤 `rename`하는 방식으로 쓰기를 권장합니다. 권장 사항이며 Manager가 강제하지는 않습니다.
- 컨테이너 설치: 설치 스크립트가 호스트 디렉터리 `/run/pullpiri-qos/network`를 `/observations`로(읽기 전용) 마운트하고 `PULLPIRI_QOS_CAPACITY_FILE=/observations/capacity.json`을 설정하므로, 제공자는 호스트의 `/run/pullpiri-qos/network/capacity.json`에 씁니다.

### 배포 전 검증

- Manager당 WAN Network 1개, WAN에 연결된 Model 최대 15개를 지원합니다. IPv6와 Model당 다중 WAN은 지원하지 않습니다.
- 워크로드 준비 상태, 실제 패킷 경로, WAN 연결·IP 분류, 커널 readback과 수신 카운터를 함께 검증하세요. `verified`만으로 성능 성공을 판단하지 않습니다.
- 등록 실패 시 워크로드 롤백, 종료 시 큐 정리, Manager 재시작 후 재등록 절차를 검증하세요. 등록 상태의 영속 복구는 제공하지 않습니다.
- 관측 중단·링크 저하·프로세스 장애·네트워크 충돌에 대한 감시와 운영 복구 절차를 마련하세요. 오래된 관측에서 마지막 설정이 유지되는 것이 업무상 안전한지는 별도 판단이 필요합니다.
- 이 구현은 인증된 원격 제어, 처리량·지연·안전 인증을 제공하지 않습니다. **Deadline은 기한 내 완료를 보장하지 않습니다.** 실제 서비스 요구사항에 맞춘 검증 없이 Simulator 구성을 운영에 그대로 적용하지 마세요.

### Downlink와 Uplink 동시 지정
Model의 `level`은 하나이고 대역폭은 방향별로 선언합니다. 선언한 방향마다 따로 등록되고 독립적으로 제어됩니다.

| | Downlink (인터넷 -> Model) | Uplink (Model -> 인터넷) |
|---|---|---|
| 제어 위치 | WAN bridge, 큐 `7a:` | 모뎀 `wanIf` 인터페이스, 큐 `7b:` |
| 분류 기준 | 목적지 IP = Model WAN IP (eBPF) | 출발지 IP = Model WAN IP (NAT 전, eBPF) |
| 예산 | 보고된 `downlinkCapacityMbps` | 보고된 `uplinkCapacityMbps` |
| 경쟁 대상 | Downlink를 선언한 Model | Uplink를 선언한 Model |
| Deadline 목표 | `downloadTargetBytes` | `uploadTargetBytes` |

Model은 방향과 관계없이 WAN 연결과 IP를 하나만 가지며 `terminate`는 두 방향을 모두 해제합니다. 한 방향 등록이 실패하면 나머지 방향을 해제하고 워크로드를 롤백합니다.

```yaml
kind: Network
metadata: {name: videophone-net}
spec: {networkType: wan, wanIf: wwan0,
       wanQoS: {level: Realtime, downlink: {targetBandwidthMbps: 15}, uplink: {targetBandwidthMbps: 5}}}   # 양방향
---
kind: Network
metadata: {name: map-and-log-net}
spec:
  networkType: wan
  wanIf: wwan0
  wanQoS:                         # 양방향 모두 Deadline
    level: Deadline
    downlink: {targetBandwidthMbps: 80, downloadTargetBytes: 500000000}
    uplink: {targetBandwidthMbps: 10, uploadTargetBytes: 200000000}
---
kind: Network
metadata: {name: emergency-event-net}
spec: {networkType: wan, wanIf: wwan0,
       wanQoS: {level: Emergency, uplink: {targetBandwidthMbps: 3}}}                                     # Uplink만
---
kind: Network
metadata: {name: video-stream-net}
spec: {networkType: wan, wanIf: wwan0,
       wanQoS: {level: BestEffort, targetBandwidthMbps: 30}}                                             # 기본 형식 = Downlink만
---
kind: Package
spec:
  models:
    - {name: videophone, node: HPC, resources: {volume: null, network: videophone-net}}
    - {name: map-and-log, node: HPC, resources: {volume: null, network: map-and-log-net}}
    - {name: emergency-event, node: HPC, resources: {volume: null, network: emergency-event-net}}
    - {name: video-stream, node: HPC, resources: {volume: null, network: video-stream-net}}
```
- 등급은 두 방향이 공유하며 방향별로 다른 등급은 지원하지 않습니다.
- 거부되는 경우: 방향 구분 없는 기본 형식과 `downlink`/`uplink` 항목을 함께 쓰는 경우, `uplink` 아래 `downloadTargetBytes`(또는 `downlink` 아래 `uploadTargetBytes`), 목표 크기 없는 Deadline.
- `wanQoS`를 생략하면 Downlink BestEffort만 등록됩니다.
- 양쪽이 Deadline이면 관측 보고도 방향별로 해야 합니다.

### 한계
- **Downlink는 실제 병목 뒤인 WAN bridge에서 제어**하므로 TCP 혼잡 제어에 의존합니다. 관측 용량은 실제 링크 속도를 넘지 않아야 합니다.
- **Uplink**는 `uplinkCapacityMbps`만 사용합니다(Downlink 값으로 대체하지 않음). Uplink 예산의 5%(최소 1 Mbps)는 호스트 DNS/NTP, Downlink 흐름의 TCP ACK 등 미분류 트래픽용으로 남깁니다.
- **노드당 `wanIf` 하나:** 링크가 여럿이면 배포 환경이 bridge 등으로 묶어야 합니다. 묶인 링크에 흐름을 어떻게 나눌지는 QoS Manager 밖의 일이며, 링크 속도 차이가 크면 묶음 안에서 등급 순서가 흐트러질 수 있습니다. bridge나 bonding 장치에 건 큐는 실제 장비에서 확인하지 못했습니다. 데모는 veth 하나를 `wanIf`로 쓰고 있습니다.
- 이미 root 큐가 있는 모뎀 인터페이스는 QoS Manager에 `PULLPIRI_QOS_REPLACE_ROOT_QDISC=true`를 설정하지 않으면 거부됩니다.
- 대체 경로(eBPF 분류기 없음)에서만: 호스트 `iptables` 백엔드(nft/legacy)가 QoS Manager 이미지(iptables 1.8.x nft)와 같아야 합니다.
- eBPF 분류기는 Ethernet + IPv4만 분류하며, 그 외 패킷은 기본 class로 갑니다.
- Podman API v4 libpod(CNI)를 가정합니다. Netavark 기반 호스트는 확인하지 못했습니다.

## 적응형 대역폭 대여

HTB는 다른 class가 쓰지 않는 대역폭을 `ceil`까지 빌려 쓸 수 있게 합니다. Downlink에서는 HTB 큐가 실제 병목 뒤에 있어,
상위 class가 무선 손실 때문에 느려진 것과 단순히 쉬는 것을 HTB가 구분하지 못합니다. 그래서 Model class의 `ceil`을
항상 열어 두지 않고 QoS Manager(`borrowing.rs`)가 동적으로 정합니다.

- 다른 class가 일정 유지 시간 동안 쓰지 않은 보장 대역폭에서 안전 여유를 뤓 만큼만 QoS 등급 순서대로 빌려 줍니다.
- 보장 속도에 도달하거나 큐가 쌓이거나 drop이 나는 class는 유지 시간이 다시 지날 때까지 빌려 주지 않습니다.
- 대여량은 주기마다 한 단계씩 늘립니다. 상위 class가 다시 바빠지면(순간 사용량이 자기 rate의 70 % 이상) 또는 drop이 나면
  즉시 회수하며, 그때 더 낮은 class는 모두 `ceil = rate`로 돌아갑니다.
- 용량이 35 % 이상 줄면(예: 5G에서 4G) 모든 class를 `ceil = rate`에서 다시 시작합니다. 그보다 작은 감소(예: 5G 97에서
  80 Mbit)는 유지 시간을 그대로 두고 ceil을 비례해 줄이며, 빌려 준 총량도 줄어든 풀 한도로 즉시 맞춥니다.
- Downlink에서는 사용량이 자기 rate의 15 % 이하일 때만 빌려 주고(이미 빌려 주는 중이면 25 %까지 유지), 느리지만 쉬지 않는
  class는 무선 손실로 물러난 것일 수 있기 때문입니다. Uplink에는 이 한도를 적용하지 않습니다.
- 어느 class도 아직 트래픽을 보내기 전(시작 대기 구간)에는 아무것도 빌려 주지 않습니다.
- 정책 상한: 선언한 `targetBandwidthMbps`에 패킷 오버헤드 6 %를 더한 값(커널 rate는 헤더를 포함하므로)이며,
  목표가 없으면 전체 예산입니다. Deadline은 마감에 필요한 속도(`control_mbps` + 6 %)까지만 빌리고 완료하면 바닥값만 갖습니다.
- 신호는 커널 class 카운터(bytes, backlog, drops)뿐이며 애플리케이션 관측 보고는 필요 없습니다. 제어기 상태는 class 슬롯이
  아니라 Model을 따라가고, ceil은 커널이 새 값을 되읽어 확인한 뒤에야 적용된 것으로 봅니다. 바뀐 class만 제자리에서 쓰며,
  실패하면 전체 계획을 다시 적용합니다.
- flow 스냅샷에는 `lended`, `borrowed`(HTB `tc_htb_xstats`)도 보고합니다.

### 선점 하한

할당이 없는 class(용량이 모자랄 때의 Deadline, BestEffort)도 막지 않고 HTB rate를 최대 8 KB/s(64 kbit/s,
`PREEMPTED_FLOOR_KBIT`)로 둡니다. 예전 1 KB/s에서는 MSS 크기 세그먼트 하나에 약 1.5초가 걸렸습니다. 시뮬레이터에서
TCP BBR Deadline 흐름이 이 값에 약 18초(시작 4G 구간) 머문 뒤, 용량이 돌아와도 일부 실행에서 0 Mbit 근처에 머물렀습니다
(측정 결과 참고). 하한은 보장이 아니며 빌려 주지도 않습니다. rate가 하한이어도 보장 여부는 커널 rate로 정하지 않습니다. Manager가 class마다 `guaranteed = allocated_mbps > 0`을 넘기므로, 빠듯한
예산 때문에 하한 rate까지 줄어든 보호 대상 class도 계속 보호됩니다.

**동적 하한.** class마다 64 kbit/s를 고정하면 작은 예산에서 선점 class들이 예산 대부분을 차지합니다(1 Mbit 예산에
15개이면 960 kbit/s를 쓰고 Emergency class에는 약 103 kbit/s만 남았습니다). 그래서 하한을 줄입니다.
class당 하한은 `예산 x 10 % / 선점 class 수`이며 1 KB/s(8 kbit/s, `PREEMPTED_FLOOR_MIN_KBIT`) ~ 8 KB/s(64 kbit/s)
범위로 제한합니다. **10 %는 목표일 뿐 엄격한 상한이 아닙니다.** 1 KB/s 최솟값이 우선하므로, 아주 작은 예산에 선점 class가
많으면 하한 합계가 10 %를 넘습니다(1 Mbit에 14개이면 112 kbit/s = 11.2 %, 15개이면 12.0 %).
선점 class가 4개이면 예산 2.56 Mbit부터(10개이면 6.4 Mbit부터) 하한이 8 KB/s가 되므로, 기본 시뮬레이터 시나리오
(예산 8 Mbit, 선점 class 2개)는 달라지지 않습니다. 그래도 예산이 모자라면 가장 낮은 QoS 등급부터 하한 비용을 내고,
같은 등급 안에서는 더 줄일 수 있는 양에 비례해 나눕니다. 순서는 더 이상 Model 이름에 따라 달라지지 않습니다.
계약은 다음과 같습니다. 선점 class는 TCP 흐름이 전송하고 회복할 수 있을 만큼의 rate를 유지하며, 예산이 포화되면 상위
등급도 할당의 일부를 잃을 수 있습니다(손상되지 않는다고 보장하지 않습니다). 1 Mbit 예산에서 Emergency 1 Mbit 할당과
선점 class 14개이면 Emergency는 887 kbit/s를 유지합니다(단위 테스트로 계산한 값이며 트래픽으로 측정하지 않았습니다).

제어기 상태도 커널과 같은 트랜잭션 규칙을 따릅니다. 새 계획은 제어기의 임시 복사본에서 계산하고, 커널이 모든 class를
되읽어 확인한 뒤에만 활성 제어기가 됩니다. 거부된 계획(예: 실패한 등록)은 버려지며 활성 제어기를 바꾸지 않습니다.
다만 보호되는 것은 제어기 상태뿐입니다. 실패 전에 이미 커널에 쓴 class나 분류기는 롤백되지 않으며 다음 apply가 고칩니다.

| | Downlink | Uplink |
|---|---:|---:|
| 유지 시간 | 5초 | 1초 |
| 안전 여유 | 예산의 10 % | 2 % |
| 250 ms당 단계 | 2.5 % | 10 % |

이 값과 위의 임계값(용량 35 % 감소, 70 % 빠른 회수, Downlink 유휴 15 / 25 %, 다음 단계 전 75 % 여유)은 초기 추정치이며
측정으로 조정하지 않았습니다. 상태는 정책의 `borrowing`(`state`, `poolKbit`, `borrowedKbit`)로
보고하며, 이전의 `workConserving` 필드는 없어졌습니다.

## 측정 결과 (초안)

### 서버에서 시뮬레이터로 실행 (각 1회)

무선 용량 30 Mbit, PER 0 %, 요구 Emergency 7, Realtime 15, BestEffort 30(보장 7 / 15 / 7~8)입니다.
Emergency 송신을 약 35초 멈추었다가 재개했고, class 카운터는 1초마다 읽었습니다.

| | Downlink | Uplink |
|---|---:|---:|
| 모두 활동: Emergency / Realtime / BestEffort (Mbit) | 7.0 / 14.7 / 7.9 | 7.0 / 14.7 / 6.9 |
| 모두 활동: 합계 | 29.6 | 28.6 |
| Emergency 유휴: Emergency / Realtime / BestEffort | 0.0 / 15.7 / 11.0 | 0.0 / 15.6 / 12.3 |
| Emergency 유휴: 합계 | 26.7 | 27.9 |
| 빌려 준 용량 (풀 한도) | 4.15 (4.0) Mbit | 6.4 (6.4) Mbit |
| Emergency가 쉬고 나서 처음 빌려 준 시점 | 4초 | 1초 |
| Emergency가 6.3 Mbit로 복귀하고 대여가 0으로 돌아온 시간 | 1초 | 1초 |

1초 값은 샘플링 해상도입니다. Realtime은 정책 상한(15.9 Mbit)를 넘지 않았습니다.
남는 유휴 대역폭은 커널의 한계가 아니라 안전 여유입니다.

### 시뮬레이터로 PER 0 / 1 / 3 % (Downlink)

실험실 호스트 1대, 대체(CLI) 분류기를 쓰는 컨테이너 이미지입니다. 75초 주행, 무선은 4G(8~25 Mbit)와 5G(50~100 Mbit)가
4G, 5G, 4G, 5G 순으로 3초마다 변합니다. Emergency 7, Realtime 15, BestEffort 30은 UDP(속도 적응 켬), Deadline은 TCP 125 MB입니다.
Original 쪽은 같은 worker를 QoS 없이 실행합니다. 용량 순서는 실행마다 다릅니다.

QoS 쪽 Deadline 수신량(MB, 요구 125 MB), TCP BBR:

| PER | 하한 1 KB/s, 2회 | 하한 8 KB/s, 3회 |
|---|---|---|
| 0 % | 57.1, 0.2 | 122.3, 115.1, 123.0 |
| 1 % | 0.2, 125.0 | 125.0, 106.2, 119.9 |
| 3 % | 59.8, 125.0 | 119.6, 125.0, 92.6 |

TCP CUBIC에 하한 1 KB/s(각 2회)에서는 PER 0 / 1 / 3 %에서 Deadline이 120.8 / 120.7, 51.8 / 54.5, 25.9 / 29.7 MB를 받았습니다.
멈춘 BBR 실행에서도 QoS Manager는 4G 구간이 끝난 뒤 Deadline에 수십 Mbit의 ceil을 주었지만 흐름은 거의 아무것도 싣지 못했습니다.
하한 8 KB/s는 9회 실행에서 이를 재현하지 않았습니다. 두 번째 실험실 호스트도 PER 3 %에서 같은 정체와 하한 8 KB/s에서의
회복을 보고했고, 4G 15 / 5G 80 Mbit 고정 실행과 Uplink 실행도 포함합니다. 이것은 증명이 아닙니다. 실행 횟수가 적고
용량 순서가 무작위이며, 정체된 흐름의 TCP 상태(혼잡 윈도, 재전송 타이머)를 기록하지 못했습니다.

다른 class(같은 9회): Emergency는 모든 실행에서 Original보다 많이 받았고 Realtime은 9회 중 8회였습니다. VideoStream(BestEffort)은
모든 실행에서 Original보다 적게 받았고(PER 3 %의 3회 모두 약 72~74 % 적음), 의도한 선점이지만 PER 3 %에서 폭이 큽니다. 하한 8 KB/s에서
Deadline이 125 MB를 완료한 것은 9회 중 2회뿐이므로 **완료는 보장되지 않습니다.**

통제 실행(처음 18초는 4G 15 Mbit 고정, 이후 5G 80 Mbit 고정, PER 3 %, 각 3회)입니다. 하한 8 KB/s 이미지는 보장 class 판정도
하한 1 KB/s 이미지와 달라서 하한만 분리한 비교는 아닙니다. QoS 쪽 Deadline 수신량(MB)입니다.

| TCP | 하한 1 KB/s | 하한 8 KB/s |
|---|---|---|
| BBR | 0.2, 0.2, 0.2 | 119.5, 119.6, 118.2 |
| CUBIC | 24.0, 27.0, 27.5 | 26.9, 27.3, 27.7 |

BBR에서는 5G 80 Mbit가 두 번 열렸는데도 하한 1 KB/s는 3회 모두 멈췄고, 하한 8 KB/s는 3회 모두 첫 5G 구간 이후 10초 안에
Deadline이 10 Mbit를 넘었습니다. CUBIC은 PER 3 % 자체에 제한되어 차이가 없습니다. 하한은 8 KB/s로 확정합니다.

### veth 쌍에서 정적 HTB (각 1회, 적응형 제어기 이전)

`tc`와 UDP 발신기로 예산 30 Mbit(Emergency 7, Realtime 15이며 25 전송, BestEffort 3이며 10 전송)를 구성했고, class는
eBPF 분류기가 아니라 `SO_PRIORITY`로 골랐으며 `ceil`을 열어 둔 상태입니다. 단계 A는 Emergency가 쉬는 구간, 단계 B는 7 Mbit를
보내는 구간입니다.

| 항목 | PRIO + TBF (이전) | HTB + fq_codel |
|---|---:|---:|
| 단계 A 전체 처리량 | 17.39 Mbit | 28.94 Mbit |
| 단계 B 전체 처리량 | 24.15 Mbit | 28.94 Mbit |
| 단계 B Emergency class RTT (p50 / p99) | 147 / 251 ms | 1.2 / 1.6 ms |
| BestEffort class RTT (p50) | 1000 ms (probe 전부 타임아웃) | 3.0 ~ 3.3 ms |

### 확인하지 못한 것

- 적응형 대여 절의 임계값과 8 KB/s 하한은 위 시뮬레이터 실행에서만 측정했습니다(조건당 실행이 적고 용량 순서가 무작위).
  두 번째 실험실 호스트는 1 Mbit 예산에 Model 15개이면 선점 하한 14개(896 kbit/s) 때문에 Emergency class가 할당의 약 90 %가
  줄어든 약 103 kbit/s만 받는다고 보고했습니다. Model 4~8개에 5 Mbit 이상이면 영향이 약 11 % 이하였습니다. 여기서는 측정하지
  않았습니다. 동적 하한("선점 하한" 참고)이 이를 다루지만 단위 테스트로만 확인했습니다. 시뮬레이터 실행(8 / 100 Mbit,
  Model 4개, PER 0 %)은 하한이 8 KB/s 아래로 내려가는 범위에 닿지 않으므로 회귀가 없음을 보일 뿐 동적 하한을 실행하지는 않습니다.
- 8 KB/s보다 낮은 하한에서는 선점된 TCP 흐름의 회복이 느립니다. 격리된 두 namespace 시험(fq_codel 리프가 있는 HTB, 1 Mbit 예산,
  하한에 머문 선점 TCP 흐름, 상위 UDP 흐름이 10초간 예산을 채운 뒤 ceil을 900 kbit/s로 개방, 수신 측 측정, 조건당 3회)에서
  하한 1 KB/s는 300 kbit/s에 도달하는 데 6초가 걸렸고 8 KB/s는 1~2초였습니다. 이후 18초 평균 수신도 약 20 % 낮았습니다
  (641~699 대 816~874 kbit/s). TCP BBR과 CUBIC이 같았고 모든 실행이 회복했으므로, 예전 1 KB/s 하한에서 본 BBR 정체는 이 시험에서
  재현되지 않았습니다. 1 KB/s보다 높은 최솟값이 나은지는 정하지 않았습니다.
- 시뮬레이터 자체의 `container/Containerfile`은 nightly와 `bpf-linker` 없이 QoS Manager를 빌드해 대체 분류기를 쓰고, 제품의
  `containers/Dockerfile`은 eBPF 분류기를 빌드합니다. eBPF 분류기는 root 커널 테스트(CI에서는 실행하지 않음)와, nightly와
  `bpf-linker`로 빌드한 이미지의 시뮬레이터 3회(4G 15 / 5G 80 Mbit 고정, PER 3 %, TCP BBR)로 확인했고, 이때
  `ebpf-model-wan-ip`(TCX)가 보고되었습니다. CUBIC과 다른 PER 값은 eBPF로 실행하지 않았습니다.
- Burst(1 / 5 / 10 ms)는 비교하지 않았고, eBPF 경로를 거친 커널 RTT도 측정하지 못했습니다.
- BBR 정체의 원인은 이 호스트에서 관측하지 못했습니다. 두 번째 실험실 호스트가 정체된 흐름의 `ss -ti`를 기록했는데, 하한 1 KB/s에서는
  BBR pacing rate가 실행이 끝날 때까지 약 7.5 kbit/s에 머물렀고 하한 8 KB/s에서는 약 8초 뒤 그 상태를 벗어났습니다. 낮은 하한에서
  대역폭 탐색 주기가 약 8배 길어진다는 설명과 맞지만, 다른 호스트에서 적은 실행으로 얻은 값입니다.
