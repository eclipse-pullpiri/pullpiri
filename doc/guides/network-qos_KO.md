<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
SPDX-License-Identifier: Apache-2.0
-->

# 네트워크 QoS

> **Deadline · 기한 목표형:** 완료 기한을 목표로 대역폭을 조정합니다. **기한내에 완료를 보장하지 않습니다.**

- [English](network-qos.md)

## Overview

여러 Model이 같은 네트워크를 사용할 때 무선 용량이 줄어들면 모든 Model의 요구량을
동시에 충족할 수 없습니다. Network QoS는 Model에 선언된 중요도와 다운로드
기한을 읽고, 남은 용량을 어떤 순서로 배분할지 결정합니다. 계산한 목표는 Linux
커널의 흐름별 속도 제한으로 적용합니다. Model의 실제 처리량이나 패킷 지연을 보장하는
기능은 아니므로 목표 할당과 실제 수신량을 함께 확인해야 합니다.

[Simulator 예제](../../examples/QoSNetworkSimulator/README_KR.md)는 긴급 위치 정보,
영상 통화, 영상 스트리밍, 지도 다운로드의 **4가지 Model 유형**을 비교합니다. 4가지 Model 유형을 모두
선택하면 Original/Managed 송수신 조합으로 Model 16개를 배포하고, 별도로 외부
무선 Simulator Pod 1개를 실행합니다. 4가지 Model 유형은 예제의 구성일 뿐 제품이 지원하는
Model 수를 네 개로 제한한다는 뜻은 아닙니다.

## How It Works

- Model / Package → ActionController QoS 검증 → 워크로드 시작 → `RegisterModel` → 노드 로컬 QoS Manager
- Model 관측값 → `ReportObservations` → 필요 속도 계산 → 대역폭 배분 → Linux PRIO / 흐름별 TBF / 목적지 포트 필터
- 종료 → `RemoveModel` → 해당 흐름 제거; 마지막 등록 해제 → 루트 큐 정리
- 외부 책임: 기존 네트워크 토폴로지, 원본 수요·진행량 보고기, 선택적 용량 정보 제공자

역할을 나누어 보면 다음과 같습니다. Model은 Model에 요구사항을 선언하고,
ActionController는 워크로드의 시작·종료에 맞춰 QoS 등록을 관리합니다. 외부 보고자는
실제 송신 목표, 누적 수신량과 남은 시간을 전달합니다. QoS Manager는 이 관측값과
운영자가 허용한 네트워크 예산으로 목표를 계산하고 커널 설정을 적용합니다.
Web은 이 과정을 관측하는 화면이며 제품 배분 판단을 대신하지 않습니다.

## Configuration

### Model and QoS Manager

```yaml
apiVersion: v1
kind: Model
metadata: {name: map-download}
spec:
  qos:
    level: Deadline
    destinationPort: 23104
    targetBandwidthMbps: 80
    downloadTargetBytes: 500000000
  containers:
    - {name: app, image: example.org/map-downloader:1}
```

이 YAML은 필드의 위치를 설명하는 예시입니다. `example.org` 이미지는 실제 배포할
이미지로 바꿔야 하며 기존 namespace, 네트워크 경로와 보고자도 준비해야 합니다.
`destinationPort`는 관리할 TCP 흐름을 구분하고, `targetBandwidthMbps: 80`은 최대
수요 상한이지 항상 80 Mbps를 예약하는 뜻이 아닙니다. `downloadTargetBytes`는
완료 목표 크기이며 이 예시에서는 500 MB입니다. 기존 `spec.containers` 구조는
그대로 사용하며 QoS를 위해 `spec.pod`로 감싸지 않습니다.

- Model QoS 요구사항은 Model `spec.qos`에서 전달하며, QoS용 Policy 문서·Package policy 참조·저장소 Key는 생성하지 않습니다.
- 기존 PolicyManager 배치 승인과 장애 처리 기능은 변경하지 않습니다.
- QoSManager는 `PULLPIRI_QOS_CONFIG`가 가리키는 운영자 관리 JSON에서 네트워크 제어 설정을 시작 시 읽고 검증합니다. 호출자는 이 설정을 덮어쓸 수 없습니다.

```json
{"namespace":"ppq-managed-input","egressInterface":"out0","budgetMbps":100}
```

- `minBandwidthMbps`: 선택적 등급 내 예약량, 기본 0; 하위 등급 최소량의 상위 수요 선점 불가
- `targetBandwidthMbps`: 선택적 승인 수요 상한; 수요·상한 모두 미지정 시 포화 수요 취급
- 명시적 `None`: 최하위 관리 등급; `spec.qos` 생략: 등록 우회

## Bandwidth Allocation

먼저 높은 등급의 수요를 처리하고, 남은 용량을 다음 등급으로 넘긴다고 생각하면
이해하기 쉽습니다. 예를 들어 Emergency가 7 Mbps, Realtime이 15 Mbps를 요구하는데
전체 용량이 20 Mbps라면 각각 7 Mbps와 13 Mbps가 목표가 됩니다. 이때 하위 등급의
최소 요청량이 있어도 높은 등급보다 먼저 가져가지는 못합니다.

- 처리 순서: **Emergency → Realtime → Deadline → BestEffort → None**; 상위 등급 수요 처리 후 다음 등급 배분
- Priority 의미: 경쟁 상황의 대역폭 배분 순서; 고정 비율 분배·자동 패킷 지연 보장 아님

| 등급 | 배분 규칙 |
|---|---|
| Emergency | 수요 범위 내 최우선 배분 |
| Realtime | Emergency 이후 잔여 용량 배분 |
| Deadline | 전달 효율 보정 필요 속도의 BestEffort 선행 배분; 모든 다른 Model 수요 충족 후 잔여분의 선택적 가속 사용 |
| BestEffort | 상위 등급 수요 처리 후 잔여 용량 배분 |
| None | BestEffort 이후 잔여 용량 배분 |

- Emergency / Realtime: 원본 수요·승인 상한 이내 요청; 상위 수요의 예산 소진 시 하위 등급 배분 목표 0 가능
- Deadline: 잔여량/남은 시간 계산 후 전달 효율 보정; 상한 80 Mbps 전체의 무조건 요청 아님; 보정 필요량의 BestEffort 선행 배분, 추가 조기 완료 가속의 유휴 용량 한정
- BestEffort: 고정 예약이 아닌 잔여 용량 사용; Deadline 부족분 보상 시 일시 감소, 보정 수요 감소·다운로드 완료 시 용량 반환
- 같은 등급: 선언 최소량 우선 반영 후 잔여 수요 비례 배분; 최소량조차 부족하면 비례 축소; 하위 최소량의 상위 수요 선점 불가
- 같은 등급의 최소량 없는 예시: 수요 10/30 Mbps·가용 20 Mbps → 배분 5/15 Mbps
- 명시적 None / QoS 생략: 최하위 관리 흐름 / 미등록 흐름 구분; 동일 동작 아님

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
현재는 노드 로컬의 승인된 네트워크 범위에서 IPv4 TCP 목적지 포트로 흐름을 구분하며,
실제 namespace와 인터페이스는 미리 준비해야 합니다. QoS 선언을 바꾸려면 Model을
종료한 뒤 다시 시작하세요. 이 기능은 처리량·지연·기한 준수나 안전 인증을 보장하지 않습니다.

## 더 알아보기

- [연동 및 운영 Reference](network-qos-reference_KO.md): 관측 보고 형식, 환경변수, 지원 범위와 오류 처리입니다.
- [Simulator 사용법](../../examples/QoSNetworkSimulator/README_KR.md): 설치부터 실행과 화면 확인까지 안내합니다.

## Deployment Considerations

### Limitation

현재 QoS는 노드 로컬 동작만 지원합니다. Master에서 대상 Slave로 QoS 등록을 전달하거나
Slave의 인터페이스·네트워크 설정을 자동 구성하는 기능은 없으며, 노드별 사전 설정이
필요합니다. 다중 노드 QoS 연동은 Next Version에서 추가 구현할 예정입니다.

### 데모와 실제 서비스의 구분

Web, DemoControl, 외부 무선 Simulator와 비교용 송수신 워커는 **QoS 설명을 위한
데모 구성**입니다. 실제 서비스에서는 이들을 필수 구성으로 배포하지 않습니다.
대신 QoS를 지원하는 Pullpiri 공통 모듈·ActionController·NodeAgent와 별도 프로세스인
`qos-network-manager`를 배포하고, 실제 Model과 신뢰할 수 있는 관측 보고자를 연결합니다.

현재 QoS RPC는 loopback만 지원합니다. ActionController의 QoS 호출과 보고자가
Manager에 접근할 수 있도록 동일 호스트의 loopback을 공유하는 배치를 사용해야 합니다.
서로 다른 컨테이너의 `127.0.0.1`은 네트워크 namespace를 공유하지 않으면 서로 다른
주소입니다. 원격 노드 간 인증 통신이나 다중 노드의 자동 QoS 라우팅을 전제로 배포하지 마세요.

### 네트워크 인터페이스와 제어 범위 지정

운영자가 QoSManager용 JSON 파일을 준비하고 `PULLPIRI_QOS_CONFIG`로 지정합니다.
다음은 **미리 구성된 네트워크에 맞춰 바꿔야 하는 설정 예시**입니다.

```json
{
  "namespace": "service-net",
  "egressInterface": "qos-out0",
  "budgetMbps": 100
}
```

| 항목 | 실제 배포 시 확인할 내용 |
|---|---|
| `namespace` | Manager가 `ip netns exec`로 접근할 기존 network namespace 이름입니다. 설정만으로 namespace를 생성하지 않습니다. |
| `egressInterface` | **해당 namespace 안에서** 속도 제한을 적용할 egress 인터페이스입니다. 실제 관리 대상 패킷이 이 방향을 통과해야 합니다. |
| `budgetMbps` | 운영자가 허용한 총 배분 상한입니다. 물리 링크 속도나 실측 가용량을 자동으로 알아내는 값이 아닙니다. |

호스트의 NIC 이름을 무조건 넣는 것이 아니라, 패킷 경로와 제어 방향을 먼저 설계해야
합니다. 특히 수신 트래픽을 제어하려면 수신 전에 통과하는 라우팅·veth 등의 egress
지점이 필요합니다. 이 구현은 임의의 호스트 ingress를 자동으로 전환하거나 네트워크를
생성하지 않습니다. 데모의 `ppq-managed-input` / `out0`을 운영 환경에 그대로 복사하지 마세요.

### 서비스 설정과 권한

아래는 서비스 관리자의 환경변수에 넣을 값의 예시입니다. Model의 Package 배치 노드와
`PULLPIRI_QOS_NODE`의 실제 노드 식별자가 일치해야 합니다.

```ini
# qos-network-manager service
PULLPIRI_QOS_CONFIG=/etc/pullpiri/qos-network.json
PULLPIRI_QOS_NODE=vehicle-node-01
PULLPIRI_QOS_NAMESPACES=service-net
PULLPIRI_QOS_LISTEN=127.0.0.1:50093

# ActionController and observation reporter
PULLPIRI_QOS_ENDPOINT=http://127.0.0.1:50093
```

컨테이너로 배포한다면 설정 파일은 읽기 전용으로 마운트하고, 제어할 `/run/netns`와
필요한 도구(`ip`, `tc`), namespace 진입 및 커널 큐 관리 권한을 준비하세요.
필요 권한은 런타임과 보안 정책에 따라 검증하며, 오류를 피하려고 무조건 privileged로
실행하지 마세요. 다른 관리자가 사용하는 qdisc나 관리·안전 관련 NIC를 공유하지 말고,
전용 제어 지점에서 충돌과 복구 절차를 검증해야 합니다. 설정은 시작할 때 읽으므로
설정 변경은 워크로드를 정리하고 유지보수 절차로 적용하세요.

Model을 지정된 namespace에서 실행할 때는 별도로 NodeAgent의
`PULLPIRI_NAMESPACE_ALLOWLIST`와 Model metadata의 `io.pullpiri.network-namespace`를
구성합니다. 워크로드 namespace와 shaping namespace는 패킷 경로에 따라 다를 수 있으며,
QoSManager 설정만으로 워크로드의 네트워크 연결이 만들어지지는 않습니다.

### 실제 수요·진행량과 가용 용량 연결

데모의 CONFIG·모의 시계 대신 실제 서비스가 원본 송신 수요, 누적 수신 바이트와
완료까지 남은 시간을 보고해야 합니다. Deadline에는 다운로드 목표와 실제 업무 기한에
맞춘 `secondsLeft`가 필요합니다. Web이 없어도 동작하도록 노드 로컬 보고자를 구성하고,
등록된 Model 전체를 포함한 `ReportObservations` 배치를 갱신하세요.

선택적 `PULLPIRI_QOS_CAPACITY_FILE`을 사용하면 신뢰할 수 있는 별도 제공자가
`capacityMbps`와 `observedUnixMs`를 갱신해야 합니다. 생략하면 JSON의 `budgetMbps`를
사용할 뿐 무선 가용량을 자동 측정하지 않습니다. 값은 예산으로 제한되며 5초를 넘긴
관측은 거부됩니다. 커널 계획에는 최소 양수 예산을 쓰므로 capacity 0을 완전 차단으로
해석하면 안 됩니다. 단절 처리와 차량 신호의 유효성 검증은 배포 시스템의 책임입니다.

### 배포 전 검증

- Manager당 네트워크 범위 1개, 서로 다른 IPv4 TCP 목적지 포트 흐름 최대 15개를 지원합니다. UDP·자동 앱 분류·다중 인터페이스 관리를 가정하지 마세요.
- 워크로드 준비 상태, 실제 패킷 경로, 포트 분류, 커널 readback과 수신 카운터를 함께 검증하세요. `verified`만으로 성능 성공을 판단하지 않습니다.
- 등록 실패 시 워크로드 롤백, 종료 시 큐 정리, Manager 재시작 후 재등록 절차를 검증하세요. 등록 상태의 영속 복구는 제공하지 않습니다.
- 관측 중단·링크 저하·프로세스 장애·네트워크 충돌에 대한 감시와 운영 복구 절차를 마련하세요. 오래된 관측에서 마지막 설정이 유지되는 것이 업무상 안전한지는 별도 판단이 필요합니다.
- 이 구현은 인증된 원격 제어, 처리량·지연·안전 인증을 제공하지 않습니다. **Deadline은 기한내에 완료를 보장하지 않습니다.** 실제 서비스 요구사항에 맞춘 검증 없이 데모 구성을 운영에 그대로 적용하지 마세요.
