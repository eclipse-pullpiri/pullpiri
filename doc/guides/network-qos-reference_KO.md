<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
SPDX-License-Identifier: Apache-2.0
-->

# Network QoS Reference

[Network QoS 가이드](network-qos_KO.md) · [English](network-qos-reference.md)

이 문서는 연동 개발자와 운영자를 위한 보고 형식, 환경변수 및 오류 동작을 정리합니다.

## Observations and Configuration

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

## Supported Scope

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

## Validation and Error Handling

- 잘못된 QoSManager 설정·노드·네임스페이스·분류기·등록 거부; 등록 실패 시 워크로드 롤백
- 실행 중 관측값 5초 초과: 마지막 검증 설정 유지 및 오류 표시
- 용량 시각 5초 경과 또는 미래 1초 초과: 거부
- 중복·불완전 관측, 범위 오류, 승인 다운로드 목표 초과 진행량: 거부
- 피드백 표본: 일시정지 기준점 초기화; 배분 0.1 Mbps 미만의 효율 학습 제외; 5초 초과 공백·카운터 역행의 피드백 초기화; 최대 2배 보정 제한
- 정차·경로 재탐색·목적지 변경·차량 신호 누락·노후화: 어댑터 유효성 처리; 별도 경로 유효성 필드 부재
- 전용 관리 범위의 미등록 트래픽: 제한된 기본 리프 적용; 자동 Model 분류 미지원
