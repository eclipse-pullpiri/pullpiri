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

Simulator 예제 (separate follow-up PR)는 긴급 위치 정보,
영상 통화, 영상 스트리밍, 지도 다운로드의 **4가지 Model 유형**을 비교합니다. 4가지 Model 유형을 모두
선택하면 Pullpiri는 QoS 수신 Model 4개를 WAN Network에 배포하고, 비교용
송신·Original 워커와 무선 Simulator는 SimulatorControl가 직접 실행합니다. 4가지 Model 유형은 예제의 구성일 뿐 제품이 지원하는
Model 수를 네 개로 제한한다는 뜻은 아닙니다.

## How It Works

- Model / Package → ActionController QoS 검증 → 워크로드 시작 → `RegisterModel` → 노드 로컬 QoS Manager
- Model 관측값 → `ReportObservations` → 필요 속도 계산 → 대역폭 배분 → WAN bridge의 Linux PRIO / 흐름별 TBF / Model WAN IP 필터
- 종료 → `RemoveModel` → 해당 흐름 제거; 마지막 등록 해제 → 루트 큐 정리
- 외부 책임: 기존 네트워크 토폴로지, 원본 수요·진행량 보고기, 선택적 용량 정보 제공자

역할을 나누어 보면 다음과 같습니다. Model은 Model에 요구사항을 선언하고,
ActionController는 워크로드의 시작·종료에 맞춰 QoS 등록을 관리합니다. 외부 보고자는
실제 송신 목표, 누적 수신량과 남은 시간을 전달합니다. QoS Manager는 이 관측값과
운영자가 허용한 네트워크 예산으로 목표를 계산하고 커널 설정을 적용합니다.
Web은 이 과정을 관측하는 화면이며 제품 배분 판단을 대신하지 않습니다.

## Configuration

### Network(type: wan)와 Package

```yaml
apiVersion: v1
kind: Network
metadata: {name: cellular-wan}
spec:
  type: wan                # QoS Manager가 관리하는 차량 외부망(모뎀·셀룰러·인터넷)
  uplink: wwan0            # 모뎀 쪽 인터페이스
  subnet: 10.200.0.0/24    # Model에 할당할 WAN IP 대역
  gateway: 10.200.0.1
  budgetMbps: 100          # Downlink 예산 (인터넷 -> Model)
  uplinkMbps: 20           # Uplink 예산 (Model -> 인터넷), Uplink QoS를 쓸 때만 필요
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
      resources: {volume: null, network: cellular-wan}   # type: wan Network 참조
      wanQoS:
        level: Deadline
        targetBandwidthMbps: 80
        downloadTargetBytes: 500000000
```

- **차량 Network(기본):** 모든 Model은 Podman 기본 네트워크에 연결되며, 이것이 차량 내 통신의 기본 인터페이스입니다. 차량 내 통신 프로토콜은 OEM이 선택하며 WAN QoS는 이 경로에 관여하지 않습니다.
- **WAN(선택):** 5G/4G/Wi-Fi 모뎀에 연결된 Bridge 인터페이스입니다. `resources.network`가 `type: wan` Network를 가리키는 Model만 QoS Manager가 WAN에 연결합니다. 연결 후 Model 안의 기본 경로를 WAN 게이트웨이로 바꾸고, Model의 **WAN IP로 트래픽을 구분**합니다. 포트 지정은 필요 없습니다.
- 방향: 기존 평면 형식(`level`, `targetBandwidthMbps`, `downloadTargetBytes`)은 Downlink입니다. Uplink를 제어하려면 등급 하나에 방향별 구역을 선언합니다.
  ```yaml
  wanQoS:
    level: Deadline
    downlink: {targetBandwidthMbps: 80, downloadTargetBytes: 500000000}
    uplink: {targetBandwidthMbps: 20, uploadTargetBytes: 500000000}
  ```
  Downlink는 WAN bridge에서 목적지 IP(Model WAN IP)로, Uplink는 `uplink` 인터페이스에서 제어합니다. 모뎀 경로에서 출발지 NAT가 일어나므로 Uplink는 NAT 전에 iptables `CLASSIFY`로 출발지 IP(Model WAN IP)를 분류합니다.
- `wanQoS`는 WAN 안에서의 등급과 대역폭입니다. 생략하면 BestEffort로 등록됩니다. `type: wan`이 아닌 Network(기존 `dummy` 등)는 기존 경로 그대로이며 QoS를 거치지 않습니다.
- QoS는 Model 자체가 아니라 배포 속성이므로 Model YAML은 변경하지 않습니다. QoS용 Policy 문서·Package policy 참조는 만들지 않습니다.
- `targetBandwidthMbps: 80`은 수요 상한이지 80 Mbps 예약이 아닙니다. `downloadTargetBytes`는 완료 목표 크기(500 MB)입니다.

- `minBandwidthMbps`: 선택적 등급 내 예약량, 기본 0; 하위 등급 최소량의 상위 수요 선점 불가
- `targetBandwidthMbps`: 선택적 승인 수요 상한; 수요·상한 모두 미지정 시 포화 수요 취급
- `qos` 생략: **BestEffort와 같은 순위로 배분**. QoS를 적지 않았다는 이유로 우선순위가 낮아지지 않음
- `level`: Emergency, Realtime, Deadline, BestEffort 중 하나. 별도의 `None` 등급은 없음

## Bandwidth Allocation

먼저 높은 등급의 수요를 처리하고, 남은 용량을 다음 등급으로 넘긴다고 생각하면
이해하기 쉽습니다. 예를 들어 Emergency가 7 Mbps, Realtime이 15 Mbps를 요구하는데
전체 용량이 20 Mbps라면 각각 7 Mbps와 13 Mbps가 목표가 됩니다. 이때 하위 등급의
최소 요청량이 있어도 높은 등급보다 먼저 가져가지는 못합니다.

- 처리 순서: **Emergency → Realtime → Deadline → BestEffort**; 상위 등급 수요 처리 후 다음 등급 배분
- Priority 의미: 경쟁 상황의 대역폭 배분 순서; 고정 비율 분배·자동 패킷 지연 보장 아님

| 등급 | 배분 규칙 |
|---|---|
| Emergency | 수요 범위 내 최우선 배분 |
| Realtime | Emergency 이후 잔여 용량 배분 |
| Deadline | **부하 분산형**: 기한까지 필요한 속도만 BestEffort보다 먼저 받고, 가속은 모든 다른 Model 수요 충족 후 남는 용량에서만 사용 |
| BestEffort | 상위 등급 수요 처리 후 잔여 용량 배분. `qos`를 생략한 Model 포함 |

- Emergency / Realtime: 원본 수요·승인 상한 이내 요청; 상위 수요의 예산 소진 시 하위 등급 배분 목표 0 가능
- Deadline: 잔여량/남은 시간 계산 후 전달 효율 보정; 상한 80 Mbps 전체의 무조건 요청 아님; 보정 필요량의 BestEffort 선행 배분, 추가 조기 완료 가속의 유휴 용량 한정
- BestEffort: 고정 예약이 아닌 잔여 용량 사용; Deadline 부족분 보상 시 일시 감소, 보정 수요 감소·다운로드 완료 시 용량 반환
- 같은 등급: 선언 최소량 우선 반영 후 잔여 수요 비례 배분; 최소량조차 부족하면 비례 축소; 하위 최소량의 상위 수요 선점 불가
- 같은 등급의 최소량 없는 예시: 수요 10/30 Mbps·가용 20 Mbps → 배분 5/15 Mbps
- QoS 생략 Model: 배분 순위는 BestEffort. QoS Manager에 등록되지 않은 트래픽은 커널에서 등록 흐름에 배분하고 남은 용량을 사용 (1 kbit/s 차단 아님)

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

- 입력: Emergency=7, Realtime=15, BestEffort=30 Mbps; Deadline 잔여량=500 MB, 남은 시간=250초, 상한=80 Mbps
- 피드백 가정: 전달 효율 1.0; Deadline 보정 수요와 필요 속도 동일
- Deadline 필요 속도: `remainingBytes × 8 / max(secondsLeft, 0.5) / 1000000` = 16 Mbps
- 표 기준: 페이로드 배분 목표; 승인 유휴 용량 내 최대 6% 패킷 여유분; 별도 `kernelRateMbps` / `overheadAllowanceMbps` 표시

| 무선 대역폭(Mbps) | Emergency | Realtime | Deadline | BestEffort |
|---:|---:|---:|---:|---:|
| 60 | 7 | 15 | 16 | 22 |
| 40 | 7 | 15 | 16 | 2 |
| 30 | 7 | 15 | 8 | 0 |
| 20 | 7 | 13 | 0 | 0 |

- 40 Mbps 행: Emergency 7 + Realtime 15 → 잔여 18; Deadline 16 → BestEffort 2 Mbps
- 같은 조건·전달 효율 0.8: Deadline 보정 수요 20 Mbps; 실제 배분은 잔여 18 Mbps로 제한; BestEffort 0 Mbps; 현재 배분의 기한 위험 상태

표의 Deadline 16 Mbps는 500 MB를 250초 안에 보내기 위한 필요 속도입니다.
즉 지도 Model의 상한이 80 Mbps여도 매번 80 Mbps 전체를 먼저 가져가지 않습니다.
다만 손실 때문에 할당 대비 실제 전달량이 줄면 필요 수요를 보정합니다. 보정분도
Emergency와 Realtime보다 우선하지 않으며, 조기 완료를 위한 추가 가속은 다른 Model의
수요까지 처리하고 남은 용량에서만 가능합니다. 다운로드가 끝나면 그 수요는 0이 됩니다.

또한 표의 0은 페이로드 목표입니다. 커널에는 TCP 유지용 작은 하한을 두므로 실제
관측값이 항상 정확히 0이 되지는 않습니다. 표는 배분 규칙을 설명하는 계산 예시이며
실측 성능이나 완료 보장의 근거로 사용하지 않습니다.

## 사용 시 알아둘 점

Deadline은 완료 기한을 목표로 대역폭을 조정하지만 **기한내에 완료를 보장하지 않습니다.**
또한 할당 목표가 0이어도 TCP 유지용 하한이 있으므로 완전한 차단은 아닙니다.
현재는 노드 로컬 WAN Network에서 Model의 IPv4 WAN IP로 흐름을 구분합니다. QoS 선언을 바꾸려면 Model을
종료한 뒤 다시 시작하세요. 이 기능은 처리량·지연·기한 준수나 안전 인증을 보장하지 않습니다.

## 더 알아보기

- Simulator 사용법 (separate follow-up PR): 설치부터 실행과 화면 확인까지 안내합니다.

## Deployment Considerations

### Limitation

현재 QoS는 노드 로컬 동작만 지원합니다. Master에서 대상 Slave로 QoS 등록을 전달하거나
Slave의 인터페이스·네트워크 설정을 자동 구성하는 기능은 없으며, 노드별 사전 설정이
필요합니다. 다중 노드 QoS 연동은 Next Version에서 추가 구현할 예정입니다.

### 지원 환경

| 항목 | 요구사항 |
|---|---|
| iproute2 | 5.5 이상. `tc -j qdisc show`가 TBF `rate`를 숫자로 출력해야 함 (`tc -V`로 확인) |
| 커널 (QoS Manager) | `CONFIG_NET_SCH_PRIO`, `CONFIG_NET_SCH_TBF`, `CONFIG_NET_CLS_U32`, `CONFIG_NET_CLS_MATCHALL`. Uplink는 `CONFIG_NETFILTER_XT_TARGET_CLASSIFY`와 `iptables`도 필요 |
| 커널 (QoSNetworkSimulator 전용) | `CONFIG_NET_SCH_NETEM`, BBR 선택 시 `CONFIG_TCP_CONG_BBR` |
| IP 버전 | IPv4 전용. QoS 인터페이스의 IPv6 트래픽은 분류하지 않음 |

이전 버전 iproute2에서는 TBF rate 확인이 실패하여 모든 QoS 등록이 거부됩니다.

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

- WAN 정의(업링크, 대역, 예산)는 `kind: Network`(`type: wan`)로 배포합니다. 별도 운영자 설정 파일은 사용하지 않습니다.
- QoS Manager는 WAN Podman 네트워크를 만들고 Model을 연결한 뒤, 호스트의 WAN bridge에서 IP별 PRIO/TBF를 적용합니다. 2초마다 연결과 IP를 다시 확인하여 재시작으로 바뀐 IP를 반영합니다.
- 대역폭 제어는 호스트가 **라우팅해서 WAN bridge로 넣는** 트래픽에 적용됩니다. 모뎀(업링크)에서 들어온 패킷이 호스트 라우팅을 거쳐 WAN bridge로 가도록 경로와 방화벽(FORWARD 허용)을 준비하세요.
- QoS Manager pod에는 제한 Podman 게이트웨이(`qos-podman-gateway`)를 함께 둡니다. 게이트웨이는 컨테이너·네트워크 조회와 네트워크 생성·연결·해제만 허용하고, 컨테이너 생성·시작·삭제는 거부합니다. 워크로드 생성은 NodeAgent만 담당합니다.

```ini
# qos-network-manager (gateway 소켓만 사용, Model 네트워크 공간 진입을 위해 --pid=host)
PULLPIRI_QOS_NODE=vehicle-node-01
PULLPIRI_QOS_LISTEN=127.0.0.1:50093
PULLPIRI_QOS_PODMAN_SOCKET=/run/pullpiri-qos/gateway/podman.sock
# qos-podman-gateway (Podman 소켓은 이 컨테이너에만 마운트)
PULLPIRI_QOS_GATEWAY_SOCKET=/run/pullpiri-qos/gateway/podman.sock
# ActionController / 관측 보고자
PULLPIRI_QOS_ENDPOINT=http://127.0.0.1:50093
```

**차량 Network의 인터넷 출구 (권장 사항)**

차량 Network(Podman 기본 네트워크)에는 NAT로 인터넷에 나가는 경로가 남아 있어, WAN을 선언하지 않은 Model도 QoS 없이 인터넷에 접근할 수 있습니다. 운영 환경에서는 노드 방화벽으로 기본 네트워크에서 모뎀 방향으로 나가는 트래픽을 차단하는 것을 권장합니다.

### 실제 수요·진행량과 가용 용량 연결

Simulator의 CONFIG·모의 시계 대신 실제 서비스가 원본 송신 수요, 누적 수신 바이트와
완료까지 남은 시간을 보고해야 합니다. Deadline에는 다운로드 목표와 실제 업무 기한에
맞춘 `secondsLeft`가 필요합니다. Web이 없어도 동작하도록 노드 로컬 보고자를 구성하고,
등록된 Model 전체를 포함한 `ReportObservations` 배치를 갱신하세요.

선택적 `PULLPIRI_QOS_CAPACITY_FILE`을 사용하면 신뢰할 수 있는 별도 제공자가
`capacityMbps`(Downlink), `uplinkCapacityMbps`(Uplink, 없으면 `capacityMbps` 사용)와 `observedUnixMs`를 갱신해야 합니다. 생략하면 WAN Network의 `budgetMbps`를
사용할 뿐 무선 가용량을 자동 측정하지 않습니다. 값은 예산으로 제한되며 5초를 넘긴
관측은 거부됩니다. 커널 계획에는 최소 양수 예산을 쓰므로 capacity 0을 완전 차단으로
해석하면 안 됩니다. 단절 처리와 차량 신호의 유효성 검증은 배포 시스템의 책임입니다.

### 배포 전 검증

- Manager당 WAN Network 1개, WAN에 연결된 Model 최대 15개를 지원합니다. IPv6와 Model당 다중 WAN은 지원하지 않습니다.
- 워크로드 준비 상태, 실제 패킷 경로, WAN 연결·IP 분류, 커널 readback과 수신 카운터를 함께 검증하세요. `verified`만으로 성능 성공을 판단하지 않습니다.
- 등록 실패 시 워크로드 롤백, 종료 시 큐 정리, Manager 재시작 후 재등록 절차를 검증하세요. 등록 상태의 영속 복구는 제공하지 않습니다.
- 관측 중단·링크 저하·프로세스 장애·네트워크 충돌에 대한 감시와 운영 복구 절차를 마련하세요. 오래된 관측에서 마지막 설정이 유지되는 것이 업무상 안전한지는 별도 판단이 필요합니다.
- 이 구현은 인증된 원격 제어, 처리량·지연·안전 인증을 제공하지 않습니다. **Deadline은 기한내에 완료를 보장하지 않습니다.** 실제 서비스 요구사항에 맞춘 검증 없이 Simulator 구성을 운영에 그대로 적용하지 마세요.

### Downlink와 Uplink 동시 지정
Model의 `level`은 하나이고 대역폭은 방향별로 선언합니다. 선언한 방향마다 따로 등록되고 독립적으로 제어됩니다.

| | Downlink (인터넷 -> Model) | Uplink (Model -> 인터넷) |
|---|---|---|
| 제어 위치 | WAN bridge, 큐 `7a:` | 모뎀 `uplink` 인터페이스, 큐 `7b:` |
| 분류 기준 | 목적지 IP = Model WAN IP | 출발지 IP = Model WAN IP (NAT 전 iptables `CLASSIFY`) |
| 예산 | Network `budgetMbps` / `capacityMbps` | Network `uplinkMbps` / `uplinkCapacityMbps` |
| 경쟁 대상 | Downlink를 선언한 Model | Uplink를 선언한 Model |
| Deadline 목표 | `downloadTargetBytes` | `uploadTargetBytes` |

Model은 방향과 관계없이 WAN 연결과 IP를 하나만 가지며 `terminate`는 두 방향을 모두 해제합니다. 한 방향 등록이 실패하면 나머지 방향을 해제하고 워크로드를 롤백합니다.

```yaml
kind: Network
metadata: {name: cellular-wan}
spec: {type: wan, uplink: wwan0, subnet: 10.200.0.0/24, gateway: 10.200.0.1, budgetMbps: 100, uplinkMbps: 20}
---
kind: Package
spec:
  models:
    - name: videophone            # both directions
      node: HPC
      resources: {volume: null, network: cellular-wan}
      wanQoS: {level: Realtime, downlink: {targetBandwidthMbps: 15}, uplink: {targetBandwidthMbps: 5}}
    - name: map-and-log           # Deadline in both directions
      node: HPC
      resources: {volume: null, network: cellular-wan}
      wanQoS:
        level: Deadline
        downlink: {targetBandwidthMbps: 80, downloadTargetBytes: 500000000}
        uplink: {targetBandwidthMbps: 10, uploadTargetBytes: 200000000}
    - name: emergency-event       # Uplink only
      node: HPC
      resources: {volume: null, network: cellular-wan}
      wanQoS: {level: Emergency, uplink: {targetBandwidthMbps: 3}}
    - name: video-stream          # legacy flat form = Downlink only
      node: HPC
      resources: {volume: null, network: cellular-wan}
      wanQoS: {level: BestEffort, targetBandwidthMbps: 30}
```
- 등급은 두 방향이 공유하며 방향별로 다른 등급은 지원하지 않습니다.
- 거부되는 경우: 평면 형식과 `downlink`/`uplink` 혼용, `uplink` 아래 `downloadTargetBytes`(또는 `downlink` 아래 `uploadTargetBytes`), Network에 `uplinkMbps` 없이 `uplink` 선언, 목표 크기 없는 Deadline.
- `wanQoS`를 생략하면 Downlink BestEffort만 등록됩니다.
- 양쪽이 Deadline이면 관측 보고도 방향별로 해야 합니다.

### 한계
- **Downlink는 실제 병목 뒤인 WAN bridge에서 제어**하므로 TCP 혼잡 제어에 의존합니다. `budgetMbps`는 실제 링크 속도 이하로 설정하세요.
- **Uplink**는 `uplinkMbps`/`uplinkCapacityMbps`만 사용합니다(Downlink 값으로 대체하지 않음). Uplink 예산의 5%(최소 1 Mbps)는 호스트 DNS/NTP, Downlink 흐름의 TCP ACK 등 미분류 트래픽용으로 남깁니다.
- 이미 root 큐가 있는 모뎀 인터페이스는 QoS Manager에 `PULLPIRI_QOS_REPLACE_ROOT_QDISC=true`를 설정하지 않으면 거부됩니다.
- 호스트 `iptables` 백엔드(nft/legacy)가 QoS Manager 이미지(iptables 1.8.x nft)와 같아야 합니다.
- Podman API v4 libpod(CNI)를 가정합니다. Netavark 기반 호스트는 확인하지 못했습니다.
