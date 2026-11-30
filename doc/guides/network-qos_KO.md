<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
SPDX-License-Identifier: Apache-2.0
-->
# 네트워크 QoS

- [English](network-qos.md)

## 시스템 아키텍처의 데이터 흐름

- Model / Package / 저장된 Policy → ActionController 승인 → 워크로드 시작 → `RegisterModel` → 노드 로컬 QoS Manager
- 앱 관측값 → `ReportObservations` → 필요 속도 계산 → 대역폭 배분 → Linux PRIO / 흐름별 TBF / 목적지 포트 필터
- 종료 → `RemoveModel` → 해당 흐름 제거; 마지막 등록 해제 → 루트 큐 정리
- 외부 책임: 기존 네트워크 토폴로지, 원본 수요·진행량 보고기, 선택적 용량 정보 제공자

## 인터페이스 명세

### Model / Policy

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
---
apiVersion: v1
kind: Policy
metadata: {name: vehicle-network}
spec:
  placement:
    availableNodes: [HPC]
  procedure:
    type: network-qos
    strategy: ""
    trigger: {resourceThreshold: null, deadlineMissThreshold: null}
  networkQos:
    namespace: vehicle-input
    ingressInterface: in0
    egressInterface: out0
    budgetMbps: 100
    maxMinimumMbps: 100
```

- 예제 이미지: 앱 측 제공 대상; Package 책임: 저장된 Policy 및 대상 노드 선택
- `procedure.strategy: ""`: 필수 필드의 빈 문자열 지정; 네트워크 QoS 실행의 전략 선택 없음; 공통 문자열 스키마의 필드 생략·null 불가
- 실제 제어 항목: Model `qos.level`의 배분 순서, 수요·진행량의 요청 속도, Policy `networkQos`의 승인 범위·예산; strategy 문자열만 변경해도 배분 방식 변경 없음
- 별도 PolicyManager 장애 처리 경로: deadline-miss 처리기의 `stop` 지원; 빈 strategy의 장애 조치 사용 불가; 기존 배치 승인 서비스와 QoS 이미지 패키징의 독립성
- `minBandwidthMbps`: 선택적 등급 내 예약량, 기본 0; 하위 등급 최소량의 상위 수요 선점 불가
- `targetBandwidthMbps`: 선택적 승인 수요 상한; 수요·상한 모두 미지정 시 포화 수요 취급
- 명시적 `None`: 최하위 관리 등급; `spec.qos` 생략: 등록 우회

### 배분 예시

- 처리 순서: **Emergency → Realtime → Deadline → BestEffort → None**; 상위 등급 수요 처리 후 다음 등급 배분
- Priority 의미: 경쟁 상황의 대역폭 배분 순서; 고정 비율 분배·자동 패킷 지연 보장 아님

| 등급 | 배분 규칙 |
|---|---|
| Emergency | 수요 범위 내 최우선 배분 |
| Realtime | Emergency 이후 잔여 용량 배분 |
| Deadline | 전달 효율 보정 필요 속도의 BestEffort 선행 배분; 모든 다른 앱 수요 충족 후 잔여분의 선택적 가속 사용 |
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

### 관측값 / 환경 설정

- `ReportObservations`: `sequence`, `observedUnixMs`, `paused`, `applications` 포함 JSON 배치
- 앱 필드: `modelId`, `offeredMbps`, `receivedBytes`, `secondsLeft`; 등록 Model 전체 포함
- Deadline 잔여량: 승인 `downloadTargetBytes` − 실제 `receivedBytes`; 완료 수요: 0
- 전달 피드백: 누적 바이트 차이의 1초 이상 표본; 실측 처리량/배분량 비율의 시정수 3초 EWMA; 효율 범위 0.5–1.0, 초기값 1.0
- 보정 수요: `requiredMbps / deliveryEfficiency`; 원본 수요·승인 상한 적용; 보정 필요량만 BestEffort 선행 배분; 전달 효율 회복 시 용량 반환
- 진단값: `controlMbps`, `recentGoodputMbps`, `deliveryEfficiency`, `atRisk`; 현재 배분의 예상 실효량 부족 또는 기한 경과 시 위험 표시
- 기본 루프백 주소: `127.0.0.1:50093`; 등록·제거 주체: ActionController; 보고 CLI: stdin 기반 `qos-network-client --report-observations`
- `PULLPIRI_QOS_LISTEN` / `PULLPIRI_QOS_ENDPOINT`: 서비스 수신 주소 / 클라이언트 목적지
- `PULLPIRI_QOS_NODE` / `PULLPIRI_QOS_NAMESPACES`: 노드 식별자 / 승인 네임스페이스
- `PULLPIRI_QOS_CAPACITY_FILE`: 선택적 `capacityMbps`, `observedUnixMs`; 파일 설정 생략 시 Policy 예산 사용
- `PULLPIRI_NAMESPACE_ALLOWLIST`: 별도 NodeAgent 네임스페이스 승인

## 제약 사항

- 실행기당 승인 범위 1개, 서로 다른 IPv4 TCP 목적지 포트 흐름 최대 15개
- 기존 네임스페이스·인터페이스 및 저장된 Policy 서비스 필수; egress 인터페이스만 제한
- Policy 예산 이하 용량 제한; 커널 계획 최소 용량 1 Mbps
- 페이로드 0 배분: 흐름별 1,000 bytes/s 유지 하한; 엄격한 0 아님; 기본 리프 1 kbit/s; 커널 속도 합계의 예산 준수
- 처리량·기한 내 완료·즉시 TCP 복구·안전 인증 보장 없음
- 영속 등록 복구·인증된 원격 보고·앱 단위 보고 ACL 미지원
- QoS 선언 변경: 종료 후 재시작; update/rollback 조정 미지원
- YAML `spec.containers` / `spec.volumes` 유지; YAML `spec.pod` 중첩 불필요; 내부 Rust 접근: `model.spec.pod` 또는 `get_podspec()`
- 탑재 플랫폼별 Navigation / ECU 어댑터 구현 필요: DDS·SOME/IP·고유 API; 지도 필요 지점 ETA의 `secondsLeft` 전달; 배분기 외부 경로 계산
- 미래 커버리지 예측 미제공; 속도 적분 거리 추정의 초기 경로 거리 의존

## 예외 처리 요구사항

- 잘못된 Policy·노드·네임스페이스·분류기·등록 거부; 등록 실패 시 워크로드 롤백
- 실행 중 관측값 5초 초과: 마지막 검증 설정 유지 및 오류 표시
- 용량 시각 5초 경과 또는 미래 1초 초과: 거부
- 중복·불완전 관측, 범위 오류, 승인 다운로드 목표 초과 진행량: 거부
- 피드백 표본: 일시정지 기준점 초기화; 배분 0.1 Mbps 미만의 효율 학습 제외; 5초 초과 공백·카운터 역행의 피드백 초기화; 최대 2배 보정 제한
- 정차·경로 재탐색·목적지 변경·차량 신호 누락·노후화: 어댑터 유효성 처리; 별도 경로 유효성 필드 부재
- 전용 관리 범위의 미등록 트래픽: 제한된 기본 리프 적용; 자동 앱 분류 미지원