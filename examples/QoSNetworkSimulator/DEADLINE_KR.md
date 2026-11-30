<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
SPDX-License-Identifier: Apache-2.0
-->
# Deadline 시뮬레이션

## 시스템 아키텍처의 데이터 흐름

- CONFIG → Model `spec.qos` → ActionController 승인·등록 → QoS Manager
- 실제 수신량 + 모의 잔여 시간 → `ReportObservations` → 제품 필요 Mbps·배분 계산
- 송신 → 무선 제한·손실 → 앱별 QoS 제한 → 수신

## 인터페이스 명세

- 기본 MAP: **500 MB**, 송신 상한 80 Mbps; `downloadTargetBytes: 500000000`
- 기본 커버리지: **4G → 5G → 4G → 5G**; CONFIG Driving scenario 하단 Wireless Coverage 선택창 4개
- 구간 길이: 전체 경로의 1/4; 모두 4G·모두 5G 포함 16개 조합 지원
- 주행 기본값: 120 km/h, Border 10 km, 1× 기준 300초
- 4G: 8–25 Mbps; 5G: 50–100 Mbps; 종류별 갱신 주기: 3초
- 앱 관측값: `modelId`, `offeredMbps`, `receivedBytes`, `secondsLeft`
- 보고 경로: `qos-network-client --report-observations` → gRPC `127.0.0.1:50093`
- 필요 속도: 잔여 바이트 × 8 ÷ max(남은 초, 0.5) ÷ 1000000
- 보정 수요: 필요 속도 ÷ 실측 전달 효율; 바이트 차이 기반 1초 이상 표본·시정수 3초 EWMA; 효율 0.5–1.0, 최대 2배 보정
- 복구 동작: 잔여량·남은 시간 재계산 및 효율 보정; 필요한 보상분의 BestEffort 선행 배분, 효율 회복 시 반환

## 제약 사항

- Deadline 필수 수요: Emergency·Realtime 이후, BestEffort 이전; 추가 가속: 다른 앱 수요 충족 후 잔여분
- 모의 주행 시간·거리; 실차 Navigation·GNSS·ECU 연동 부재; 탑재 플랫폼별 어댑터 구현 필요
- 미래 커버리지의 제품 전달 없음; 기한 내 완료·실제 RX 보장 없음
- 서버 적용: 워커 이미지 재빌드·배포, DemoControl 재시작, 브라우저 새로고침 필요
- 기존 coverage 미포함 CONFIG: 5G → 4G → 5G → 4G 호환 경로

## 예외 처리 요구사항

- 활성 Deadline의 다운로드 목표 0: 실행 거부
- 수신 카운터 누락·노후화·실행 ID 불일치: 관측 오류
- 현재 배분의 예상 실효량 부족·기한 경과: `atRisk` 표시; 일시정지·장기 표본 공백: 피드백 기준점 초기화
- 배포·이미지 갱신: 실행 종료 후 수행; 단위/UI 시험과 실트래픽 완료 검증 분리
- 정차·경로 변경·차량 신호 오류: 플랫폼 어댑터 처리
- 배포 실측 `00a3e74d-dff8-40d1-9cd0-fb813adca59f`: 500 MB·300초·4G → 5G → 4G → 5G; Original 278.925초, Managed 300.502초 완료; 엄격한 기한 미충족
- 완료 판정 근거: 수신기 `elapsed_seconds`·완료 카운터; 300초 상한 UI 시각의 정밀 완료 판정 사용 금지; 무작위 단일 실행의 개선 인과관계 판정 제외