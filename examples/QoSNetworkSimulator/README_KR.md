<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
SPDX-License-Identifier: Apache-2.0
-->

# QoSNetworkSimulator

> **Deadline · 기한 목표형:** 완료 기한을 목표로 대역폭을 조정합니다. **기한내에 완료를 보장하지 않습니다.**

이 예제는 무선 대역폭이 부족해질 때 Pullpiri가 Model의 중요도와 다운로드
기한에 따라 대역폭을 어떻게 나누는지 보여 줍니다. 그래프용 가상 수치가 아니라
Linux 네트워크를 통과하는 실제 TCP 송수신량을 관측합니다. 다만 차량 이동과
4G/5G 환경은 실험용 에뮬레이션이며, 실제 모뎀이나 차량에 연결되는 예제는 아닙니다.

## 기본 Model 유형은 4가지입니다

CONFIG에는 다음 4가지 Model 유형이 있으며 기본적으로 모두 Deploy가 선택됩니다.
이름과 QoS Level은 사용자가 바꿀 수 있습니다. 아래 이름은 코드의 기본 표시값입니다.

| 기본 이름 | 용도 | 기본 QoS Level | Required RX | Download |
|---|---|---|---:|---:|
| `EmergncyLocation` | 긴급 위치 정보 트래픽 | Emergency | 7 Mbps | 0 MB: 연속 전송 |
| `VideoPhone` | 영상 통화 트래픽 | Realtime | 15 Mbps | 0 MB: 연속 전송 |
| `VideoStream` | 영상 스트리밍 트래픽 | BestEffort | 30 Mbps | 0 MB: 연속 전송 |
| `ADMapDownload` | 도착 전 지도 다운로드 | Deadline | 80 Mbps | 500 MB |

여기서 **Model 유형 4가지**와 **배포되는 Model 수**는 다릅니다. Model 유형 하나당
Original과 Managed 비교군에 송신·수신 워커가 각각 필요합니다. 4가지 유형을 모두 켜면
`4가지 Model 유형 × 2개 비교군 × 송신/수신 2개 = 16개 Model`이 artifact API로 배포됩니다.
별도로 무선 환경을 만드는 외부 Simulator Pod 1개가 있으므로 실험 워커는 총 17개입니다.
Simulator는 Pullpiri Model로 배포하지 않고 예제 관리자가 직접 생성합니다.
Deploy를 일부 해제하면 선택한 Model 유형 수에 따라 Model 수도 줄어듭니다.

## 무엇을 비교하나요?

- **Original**: Model별 `spec.qos` 없이 동일한 TCP 워커를 실행하는 비교군입니다.
- **Managed / Pullpiri**: 수신 Model의 `spec.qos`를 등록하여 제품 배분기가 대역폭을 나눕니다.
- 두 비교군은 같은 무선 용량 설정을 사용하지만 큐와 손실은 독립적입니다.
  따라서 한 번의 실행 결과만으로 성능 개선이나 기한 내 완료를 보장할 수는 없습니다.

예를 들어 무선 용량이 20 Mbps로 줄면 Emergency 7 Mbps를 먼저 처리하고 Realtime에
남은 13 Mbps를 배분합니다. 그 순간에는 Deadline과 BestEffort의 목표 할당이 0일 수
있습니다. 용량이 회복되면 남은 다운로드 크기와 시간에 맞춰 Deadline 수요를 다시
계산합니다. 화면의 할당 목표와 실제 수신 속도는 손실·재전송 때문에 다를 수 있습니다.

## 데모 화면

Web은 제품 QoS를 설명하고 비교하기 위한 데모이며 실제 서비스 배포의 필수 구성요소가
아닙니다. 아래 캡처는 화면 구성을 보여 줍니다. 캡처 속 수치는 촬영 시 설정이므로
실행 시에는 문서의 기본값과 저장한 CONFIG를 기준으로 확인하세요.

### Web Dashboard

![Original과 Pullpiri의 QoS를 비교하는 Web Dashboard](docs/images/overview.png)

두 비교군의 실제 RX, 할당 목표, 다운로드 진행률을 함께 확인합니다. Internal은
수집된 호출 활동을 보여 주며, 할당 목표가 실제 처리량이나 완료 시간을 보장하지는 않습니다.

### CONFIG Settings

![Model QoS와 무선 용량 및 주행 조건을 지정하는 CONFIG](docs/images/configuration.png)

배포할 Model, QoS 등급, 송신 상한, 선택적 Min, 다운로드 크기와 무선·주행 조건을
지정합니다. 각 항목은 [CONFIG 사용법](CONFIGURATION_KR.md)에서 설명합니다.
이 화면은 데모 조건을 설정하는 것이며 실제 네트워크 인터페이스를 생성·배치하는 도구는 아닙니다.

## 문서 안내

1. [설치 및 초기 설정](INSTALL_RUN_KR.md): 준비물, 빌드, 서비스 설정과 첫 실행 순서입니다.
2. [화면과 CONFIG 사용법](CONFIGURATION_KR.md): 4가지 Model 유형의 설정, 비교군, 그래프를 읽는 방법입니다.
3. [Deadline 동작](DEADLINE_KR.md): 지도 다운로드의 기한과 무선 구간을 설명합니다.
4. [요구량 기반 배분](QOS_DEMAND_KR.md): Required RX, Min, 할당 목표의 차이를 설명합니다.
5. [전송 YAML 조회](YAML_VIEW_KR.md): 실제 API 요청과 외부 Simulator 정보를 구분합니다.
6. [제품 Network QoS](../../doc/guides/network-qos_KO.md): 제품 인터페이스와 지원 범위입니다.

[English overview](README.md)도 제공합니다. Web 접속 주소는 `config/web.conf`에서 설정합니다.

## 실험 전 알아둘 제한

표준 커널의 PRIO 분류와 흐름별 TBF 속도 제한을 사용하며 커널 패치는 필요하지 않습니다.
0 할당에도 TCP 유지용 1,000 bytes/s(8 kbit/s) 하한을 두므로 완전한 차단은 아닙니다.
ACK 주입이나 수신 Model의 읽기 중단으로 그래프를 만들지 않습니다.
인증 없는 HTTP 관리 화면이므로 접근 통제된 실험망에서만 사용하세요.
