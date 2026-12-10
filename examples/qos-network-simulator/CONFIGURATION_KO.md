<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
SPDX-License-Identifier: Apache-2.0
-->

# 화면과 CONFIG 사용법

## 1. 실험의 전체 구조

이 실험은 4가지 Model 유형을 Original과 QoS 두 비교군에서 동시에
실행합니다. 각 Model에는 데이터를 보내는 Source와 받는 Receiver가 있습니다.
Original에는 QoS를 등록하지 않고, QoS 비교군의 Model에만 등록합니다.
기본 이름·등급·송신량은 [개요](README_KO.md)의 4가지 Model 유형 표를 참고하세요.

```mermaid
flowchart LR
    Browser[Web CONFIG / Start] --> Simulator[외부 SimulatorControl]
    Simulator --> API[Pullpiri artifact API]
    API --> Workers[Pullpiri가 배포하는 Model 4개]
    Simulator --> Direct[직접 만드는 송수신 워커 12개]
    Simulator --> Radio[외부 무선 Simulator Pod 1개]
    Simulator --> Dds[DDS Simulator Pod 2개: Publisher / Receiver]
    Dds --> Counters
    Counters[실제 송수신 카운터 / DDS ETA] --> Manager[제품 QoS Manager]
    Manager --> Kernel[QoS 흐름별 커널 속도 제한]
    Counters --> UI[Web 그래프 / 다운로드 진행률]
```

위 개수는 4가지 Model 유형을 모두 선택했을 때의 값입니다. 선택한 Model 유형이 $N$개이면
송수신 워커는 $4N$개이고, 이 중 Pullpiri에 배포되는 Model은 $N$개입니다. 여기에 외부 Simulator Pod 3개(무선 1개, DDS 2개)를
더하면 전체 워커는 $4N+3$개입니다. Simulator 정보가 YAML 형태로 보이더라도 Pullpiri API에 제출된 Model은 아닙니다.

데이터는 `Source → 무선 용량·손실 제한 → Model별 QoS 제한 → Receiver` 순서로
이동합니다. 무선 환경과 워커 생성은 예제가 담당하고, QoS Model 사이의 대역폭 배분은
Rust로 구현된 제품 QoS Manager가 담당합니다. Web은 자체 알고리즘으로 할당값을
계산하지 않습니다.

## 2. CONFIG의 Model 설정

실험이 Idle일 때 CONFIG를 열고 4가지 Model 유형을 설정한 뒤 **Save settings**를 누릅니다.
이 작업은 다음 실행에 사용할 설정을 저장하는 것이며, 실행 중인 Model을 즉시
변경하는 기능은 아닙니다. 변경된 조건을 적용하려면 실험을 종료하고 다시 시작하세요.

| 화면 항목 | 의미와 사용 방법 |
|---|---|
| Deploy | 해당 Model의 Original/QoS 송수신 워커를 함께 배포합니다. 최소 한 Model을 선택해야 합니다. |
| Model name | 화면 및 리소스 이름에 사용할 이름입니다. 비어 있으면 안 되고 4가지 Model 유형 사이에서 고유해야 합니다. |
| QoS Level | 부족한 대역폭을 나누는 순서입니다. Emergency → Realtime → Deadline → BestEffort 순입니다. Deadline은 다른 Model의 대역폭을 지키며 기한까지 필요한 속도만 받는 부하 분산형입니다. |
| Use YAML Min | 선택했을 때만 Minimum request를 `minBandwidthMbps`로 전달합니다. 최대 속도를 자동으로 최소 예약하지 않습니다. |
| Minimum request (Mbps) | 같은 등급의 Model 사이에서 먼저 반영할 최소 요청량입니다. 상위 등급을 제치거나 물리 대역폭을 보장하지는 않습니다. |
| Download (MB) | 전송할 총 크기입니다. 0은 연속 전송이며, Deadline Model에는 1 MB 이상의 값이 필요합니다. 1 MB는 1,000,000 bytes입니다. |

### Traffic Generator

Model 카드 아래의 **Traffic Generator** 상자에는 Model마다 카드가 하나씩 있습니다.
송신 쪽이 트래픽을 만드는 방식을 정하는 곳이며, QoS Level은 바꾸지 않습니다.

| 화면 항목 | 의미와 사용 방법 |
|---|---|
| Protocol | `TCP` 또는 `UDP`입니다. QoS는 Model IP로 구분하므로 둘 다 제어됩니다. UDP rate adaptation을 끄면 송신 쪽이 스스로 속도를 줄이지 않으므로, QoS 한도를 넘는 패킷은 버려지고 그만큼 수신량이 줄어듭니다. |
| TCP Congestion | BBR, CUBIC, Reno 중에서 고릅니다. Protocol이 UDP이면 선택할 수 없습니다. |
| UDP rate adaptation | UDP에서만 쓰며 기본값은 켜짐입니다. 수신 쪽이 100 ms마다 손실률을 알려 주고, 송신 쪽이 속도를 낮추었다가 손실이 없으면 다시 올립니다. 최대 속도를 넘지 않으며, QUIC나 RTP 영상 같은 실제 UDP 서비스의 동작을 따릅니다. 끄면 손실을 무시하고 고정 속도로 보냅니다. |
| Sender max rate (Mbps) / Vehicle max TX rate (Mbps) | Download는 Sender가, Upload는 차량이 보낼 수 있는 최대 속도입니다. TCP에서는 송신 속도의 상한이고, UDP에서는 애플리케이션이 보내는 비트레이트입니다. QoS 수신 Model의 `targetBandwidthMbps`에도 전달됩니다. 반드시 이 속도를 받아야 한다는 뜻은 아니며, Receiver에서 보장되는 속도도 아닙니다. |

Downlink QoS는 무선 구간을 지난 뒤의 트래픽을 제한하므로, 패킷이 버려지면 송신 쪽이 속도를 낮춘다는 전제가 필요합니다.
TCP는 스스로 그렇게 동작합니다. 반면 손실에 반응하지 않는 UDP 송신(속도 조절 끄기)은 양호한 무선 링크를 계속 가득 채워
Emergency와 Realtime을 포함한 모든 등급의 Model이 데이터를 제대로 받지 못하게 만들 수 있으며, QoS로도 이를 막을 수 없습니다.

Deadline Model은 TCP만 사용할 수 있습니다. UDP는 유실된 데이터를 다시 보내지 않아
목표 크기를 끝까지 채우지 못할 수 있기 때문입니다. Deadline Model에 UDP를 선택하면 CONFIG가 저장되지 않습니다.
이 항목이 없는 이전 설정은 TCP, BBR로 간주합니다. 배포하지 않는 Model의 카드는 흐리게 표시됩니다.

창이 작으면 CONFIG 창 안에서 세로로 스크롤되고, 화면이 충분히 크면 스크롤 없이 모두 보입니다.

기본 지도(MAP) 크기는 500 MB이고 송신 상한은 80 Mbps입니다. 이 값이 80 Mbps를 항상
예약한다는 뜻은 아닙니다. 예를 들어 500 MB가 남고 기한까지 250초가 남았다면, 손실을
고려하지 않은 필요 속도는 16 Mbps입니다. 실제 전달 효율이 낮으면 필요 수요를 보정하지만,
상위 등급을 처리하고 남은 용량이나 승인된 상한을 넘겨서 배분할 수는 없습니다.

## 3. 무선 환경과 주행 설정

4G와 5G 각각의 Min/Max 및 갱신 주기를 지정합니다. 예를 들어 4G를 8–25 Mbps,
5G를 50–100 Mbps로 두면 해당 범위에서 용량이 변합니다. Min과 Max를 같게 하면
고정 용량 실험이 됩니다. 기본 갱신 주기는 두 무선 종류 모두 3초입니다.

**Wireless Coverage**의 네 선택창은 경로를 같은 길이의 네 구간으로 나눕니다.
기본 순서는 **4G → 5G → 4G → 5G**입니다. 전 구간 4G나 전 구간 5G도 가능합니다.
두 비교군에 같은 용량 조건을 적용하지만 큐와 무작위 손실은 서로 독립적입니다.

평균 속도 120 km/h(Min 100, Max 140), Border distance 10 km, Playback 1×이면 전체 실험은 약 300초입니다.
각 구간은 75초이므로 기본 순서에서 75초와 225초에 저속에서 고속으로 바뀝니다.
주행 설정은 **DDS Simulator**가 사용합니다. DDS Publisher Pod는 1초마다 속도를 Min과 Max 사이에서
바꾸되 직전 속도 대비 **Speed step** 이상 변하지 않게 하고, 평균이 (Min+Max)/2에 가깝도록
조정합니다. Min과 Max를 같게 하면 고정 속도입니다. Publisher는 `VehicleSpeed`(km/h)와
`DestinationEta`(실제 주행 기준 초)를 실험망과 분리된 전용 DDS 경로(`10.254.0.0/30`)로 보내고,
Receiver Pod는 Pullpiri FilterGateway의 기존 DDS 수신 코드로 받습니다. Pullpiri는 받은 ETA를
재생 배속으로 나눈 값을 Deadline 남은 시간(`secondsLeft`)으로 사용하며, 화면 지도 영역의 ETA도
이 값(`· DDS` 표시)입니다. 5초보다 오래된 ETA는 사용하지 않습니다. 실제 차량 신호는 아닙니다.
Playback을 높이면 사용할 실제 시간이 짧아질 뿐 TCP 전송 속도가 배속되지는 않습니다.
따라서 같은 다운로드 크기로 배속하면 완료가 더 어려워질 수 있습니다.

## 4. Start 후 화면을 읽는 순서

1. **배포 상태**에서 선택한 워커가 준비되었는지 확인합니다. API의 `accepted`는
   요청 접수이며 Pod Ready나 트래픽 흐름의 증거는 아닙니다.
2. **무선 용량**과 현재 4G/5G 구간을 확인합니다. 용량이 줄어드는 시점과 Model별
   할당 변화를 함께 비교하면 우선순위 동작을 이해하기 쉽습니다.
3. **Allocation**은 제품 배분 목표이고 **RX / TPUT**은 실제 수신량 기반 속도입니다.
   헤더, 손실, 재전송, 버퍼 때문에 두 값은 일치하지 않을 수 있습니다.
4. **다운로드 진행률**은 실제 수신 바이트를 기준으로 봅니다. `atRisk`는 현재
   배분과 전달 효율로 기한을 맞추기 어렵다는 진단이지 미래 완료를 확정한 값은 아닙니다.
5. **Internal / Trace**는 수집된 실제 호출 경계 로그를 보여 줍니다. 회색이거나
   이벤트가 없다는 것만으로 서비스 장애를 단정하지 마세요.
6. **전송 YAML**에서는 요청 원문, 접수 결과와 manifest 재구성 정보를 구분합니다.
   자세한 판독 방법은 [YAML 조회](YAML_VIEW_KO.md)를 참고하세요.

Pause/Resume은 실험 시계를 제어합니다. 조건을 바꾸어 비교하려면 Stop/Reset 후
Idle을 확인하고 CONFIG에서 다음 조건을 저장하세요. 페이지를 새로고침하면 CONFIG가
기본값으로 돌아갈 수 있으며, 접속 주소를 정하는 `config/web.conf`와는 별개입니다.

## 5. 처음 실행할 때 권장하는 확인 방법

먼저 4가지 Model 유형을 모두 선택하고 기본 QoS Level을 유지합니다. Use YAML Min은 해제하여
최소 예약 없이 등급 순서에 따른 배분을 관찰하세요. 무선은 4G Min=Max=8,
5G Min=Max=100으로 두면 용량 전환과 할당 변화를 비교하기 쉽습니다.

지도 다운로드는 기본 500 MB로 시작할 수 있습니다. 복구 시점까지 다운로드가
진행 중인 상태를 더 오래 보고 싶다면 1,000 MB로 늘릴 수 있습니다. 어느 설정도
기한 내 완료를 보장하지 않습니다. 화면이 Finished라고 해서 모든 다운로드가
기한 안에 완료되었다고 해석해서는 안 됩니다.

정밀 완료 판정에는 수신기의 완료 바이트와 `elapsed_seconds`를 사용합니다.
UI 시간은 종료 시점에서 잘려 표시될 수 있으므로 정확한 완료 시간의 근거로
쓰지 않습니다. 무작위 손실이 있는 단일 실험으로 인과적 개선을 주장하지 마세요.

## 6. 검증과 안전 범위

단위/UI 테스트는 설정과 렌더링을 확인하며 실제 TCP 완료 검증과는 다릅니다.
테스트 명령과 설치 조건은 [설치 안내](INSTALL_RUN_KO.md)에 있습니다.
실제 트래픽은 Web에서 1x로 실행해 확인합니다.

커널 설정의 `verified`는 읽어 본 설정이 계획과 일치한다는 뜻이지 처리량 보장이
아닙니다. 할당이 0이어도 TCP 유지용 하한이 있으며, 무선 용량 0은 별도의 100% 손실
상태로 다룹니다. 완전 단절 후 즉시 TCP가 복구되거나 지도가 반드시 완료되지는 않습니다.
실차 연동에는 Navigation/GNSS/ECU 신호를 검증해 전달하는 별도 어댑터가 필요합니다.
