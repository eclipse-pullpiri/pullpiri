<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
SPDX-License-Identifier: Apache-2.0
-->

# Web 전송 YAML 조회

[English](YAML_VIEW.md)

## 요청 열기

Overview에서 **API Server**를 선택한 뒤 **Internal**을 열면 오른쪽에 전송한 YAML 이름 버튼이 나타납니다.
버튼을 누르면 팝업 대화상자에 YAML 내용이 표시되며, 닫기 버튼이나 Esc 키로 닫을 수 있습니다.

- 팝업에서는 `launch`/`terminate` 구분, 전송 시각, `sending`/`accepted`/`failed` 상태를 확인할 수 있습니다.
- **Refresh YAML list**를 누르면 최근 전송 기록을 다시 불러옵니다. 계측 정보가 자동으로 갱신되어도 이미 열어 둔 YAML은 바뀌지 않습니다.

## Model 수와 요청 수는 다릅니다

기본 Model 유형은 `EmergncyLocation`, `VideoPhone`, `VideoStream`, `ADMapDownload` 4가지입니다.
4가지를 모두 Deploy하면 유형마다 Original과 QoS 비교군에 송신·수신 워커가 있지만,
Pullpiri로 배포를 요청하는 것은 유형별 QoS 비교군 Model뿐이므로 **Model 배포 요청은 4개**입니다.
각 요청은 Scenario, Network, Package, Model 4개 문서로 구성되며, 문서 수는 Model 유형 수와 관계없이 같습니다.
Terminate 요청은 별도로 기록됩니다.

외부 Simulator Pod 3개(무선 1개, DDS Publisher·Receiver 2개)와 나머지 송수신 워커 12개는
예제의 SimulatorControl이 직접 만들므로 artifact API로 전송하지 않습니다. 따라서 실험 워커는 모두 19개이지만
API Server로 가는 배포 요청은 4개입니다. Simulator의 manifest에서 재구성한 YAML은 실제 API 전송 원문이 아닙니다.
Deploy를 일부 해제하면 선택한 Model 유형 수만큼 요청 수도 줄어듭니다.

## QoS 요구사항 위치

QoS를 선언하는 곳은 QoS 비교군의 차량 쪽 Model(Download는 수신 Model, Upload는 송신 Model)에 딸린
Network 문서의 `spec.wanQoS`뿐입니다. Original 워커와 직접 만드는 워커에는 `wanQoS`를 넣지 않으며,
QoS용 Policy 문서나 Package의 policy 참조도 만들지 않습니다. 제어할 WAN은 각 QoS Model과 함께 전송하는
`kind: Network`(`networkType: wan`) 문서로 정하며, 별도의 설정 파일은 쓰지 않습니다.

QoS 관련 필드는 색으로 강조해 찾기 쉽게 했을 뿐, 저장하거나 전송하는 YAML은 바꾸지 않습니다.
공통 수신 요구 대역폭 annotation만으로는 QoS가 적용되지 않습니다. Deadline Model의 선언은
완료 목표를 나타낼 뿐이며 **기한 내 완료를 보장하지 않습니다**.

## 접수 결과와 재구성 내용 구분

- `launch`/`terminate`는 요청한 동작을 나타냅니다.
- `sending`, `accepted`, `failed`는 전송 및 API 접수 상태를 나타냅니다.
- `accepted`는 API가 요청을 접수했다는 뜻일 뿐, Pod가 Ready 상태이거나 Pullpiri 내부에 올바르게 저장되었거나 실제 트래픽이 흐른다는 증거는 아닙니다.
- 전송 원문 기록이 없으면 Web이 현재 manifest와 label로 YAML을 재구성해 따로 표시합니다.
  이 경우 실제 전송 원문, 접수 결과, 전송 시각은 복원할 수 없고, 이미 정리된 Model은 목록에 없을 수 있습니다.

## 저장 위치와 접근

전송 원문은 `PULLPIRI_RECEIVER_DIR/yaml-submissions.json`에 최근 100건까지 보관합니다.
코드의 기본 경로는 `/run/pullpiri/network/yaml-submissions.json`이며, 실제 배포 경로는 서비스 환경 설정에서 확인하세요.
Reset이 성공하면 화면의 목록과 팝업이 비워지고 SimulatorControl이 저장한 기록도 삭제됩니다.
Web에서 삭제한 기준은 재시작 후에도 유지됩니다. `/run` 아래 파일은 OS를 재부팅하면 사라질 수 있습니다.

이 Web은 인증이 없고 요청 원문 전체를 저장하므로 신뢰할 수 있는 실험 환경에서만 사용하세요.
YAML 조회는 Web과 외부 SimulatorControl이 제공하며, Pullpiri 제품 소스나 서비스를 변경할 필요가 없습니다.
