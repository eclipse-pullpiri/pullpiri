<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
SPDX-License-Identifier: Apache-2.0
-->

> **Deadline · 기한 목표형:** 완료 기한을 목표로 대역폭을 조정합니다. **기한내에 완료를 보장하지 않습니다.**
# 네트워크 QoS

- [English](network-qos.md)

## 이 기능이 해결하는 문제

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

## 시스템 아키텍처의 데이터 흐름

- Model / Package → ActionController QoS 검증 → 워크로드 시작 → `RegisterModel` → 노드 로컬 QoS Manager
- Model 관측값 → `ReportObservations` → 필요 속도 계산 → 대역폭 배분 → Linux PRIO / 흐름별 TBF / 목적지 포트 필터
- 종료 → `RemoveModel` → 해당 흐름 제거; 마지막 등록 해제 → 루트 큐 정리
- 외부 책임: 기존 네트워크 토폴로지, 원본 수요·진행량 보고기, 선택적 용량 정보 제공자

역할을 나누어 보면 다음과 같습니다. Model은 Model에 요구사항을 선언하고,
ActionController는 워크로드의 시작·종료에 맞춰 QoS 등록을 관리합니다. 외부 보고자는
실제 송신 목표, 누적 수신량과 남은 시간을 전달합니다. QoS Manager는 이 관측값과
운영자가 허용한 네트워크 예산으로 목표를 계산하고 커널 설정을 적용합니다.
Web은 이 과정을 관측하는 화면이며 제품 배분 판단을 대신하지 않습니다.

## 인터페이스 명세

### Model / QoSManager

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

### 배분 예시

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

### 관측값 / 환경 설정

- `ReportObservations`: `sequence`, `observedUnixMs`, `paused`, `applications` 포함 JSON 배치
- Model 필드: `modelId`, `offeredMbps`, `receivedBytes`, `secondsLeft`; 등록 Model 전체 포함
- Deadline 잔여량: 승인 `downloadTargetBytes` − 실제 `receivedBytes`; 완료 수요: 0
- 전달 피드백: 누적 바이트 차이의 1초 이상 표본; 실측 처리량/배분량 비율의 시정수 3초 EWMA; 효율 범위 0.5–1.0, 초기값 1.0
- 보정 수요: `requiredMbps / deliveryEfficiency`; 원본 수요·승인 상한 적용; 보정 필요량만 BestEffort 선행 배분; 전달 효율 회복 시 용량 반환
- 진단값: `controlMbps`, `recentGoodputMbps`, `deliveryEfficiency`, `atRisk`; 현재 배분의 예상 실효량 부족 또는 기한 경과 시 위험 표시
- 기본 루프백 주소: `127.0.0.1:50093`; 등록·제거 주체: ActionController; 보고 CLI: stdin 기반 `qos-network-client --report-observations`
- `PULLPIRI_QOS_LISTEN` / `PULLPIRI_QOS_ENDPOINT`: 서비스 수신 주소 / 클라이언트 목적지
- `PULLPIRI_QOS_NODE` / `PULLPIRI_QOS_NAMESPACES`: 노드 식별자 / 승인 네임스페이스
- `PULLPIRI_QOS_CAPACITY_FILE`: 선택적 `capacityMbps`, `observedUnixMs`; 파일 설정 생략 시 QoSManager 예산 사용
- `PULLPIRI_NAMESPACE_ALLOWLIST`: 별도 NodeAgent 네임스페이스 승인

## 제약 사항

- 실행기당 승인 범위 1개, 서로 다른 IPv4 TCP 목적지 포트 흐름 최대 15개
- 기존 네임스페이스·인터페이스 및 QoSManager 설정 필수; egress 인터페이스만 제한
- QoSManager 예산 이하 용량 제한; 커널 계획 최소 용량 1 Mbps
- 페이로드 0 배분: 흐름별 1,000 bytes/s 유지 하한; 엄격한 0 아님; 기본 리프 1 kbit/s; 커널 속도 합계의 예산 준수
- 처리량·기한 내 완료·즉시 TCP 복구·안전 인증 보장 없음
- 영속 등록 복구·인증된 원격 보고·Model 단위 보고 ACL 미지원
- QoS 선언 변경: 종료 후 재시작; update/rollback 조정 미지원
- YAML `spec.containers` / `spec.volumes` 유지; YAML `spec.pod` 중첩 불필요; 내부 Rust 접근: `model.spec.pod` 또는 `get_podspec()`
- 탑재 플랫폼별 Navigation / ECU 어댑터 구현 필요: DDS·SOME/IP·고유 API; 지도 필요 지점 ETA의 `secondsLeft` 전달; 배분기 외부 경로 계산
- 미래 커버리지 예측 미제공; 속도 적분 거리 추정의 초기 경로 거리 의존

## 예외 처리 요구사항

- 잘못된 QoSManager 설정·노드·네임스페이스·분류기·등록 거부; 등록 실패 시 워크로드 롤백
- 실행 중 관측값 5초 초과: 마지막 검증 설정 유지 및 오류 표시
- 용량 시각 5초 경과 또는 미래 1초 초과: 거부
- 중복·불완전 관측, 범위 오류, 승인 다운로드 목표 초과 진행량: 거부
- 피드백 표본: 일시정지 기준점 초기화; 배분 0.1 Mbps 미만의 효율 학습 제외; 5초 초과 공백·카운터 역행의 피드백 초기화; 최대 2배 보정 제한
- 정차·경로 재탐색·목적지 변경·차량 신호 누락·노후화: 어댑터 유효성 처리; 별도 경로 유효성 필드 부재
- 전용 관리 범위의 미등록 트래픽: 제한된 기본 리프 적용; 자동 Model 분류 미지원