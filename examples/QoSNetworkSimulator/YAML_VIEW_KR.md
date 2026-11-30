<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
SPDX-License-Identifier: Apache-2.0
-->
# Web 전송 YAML 조회

- Overview에서 **API Server** 선택 후 **Internal**을 열면 오른쪽에 전송한 YAML 이름 버튼이 표시됩니다.
- 버튼을 누르면 별도 팝업 대화상자에 YAML을 표시합니다. 닫기 버튼 또는 Esc로 닫습니다. `launch`/`terminate`, 전송 시각, `sending`/`accepted`/`failed`를 구분합니다.
- 원문에서 `Model.spec.qos`, `Policy.spec.networkQos`, `network-qos` 실행 설정, Package의 `qos-` 정책 참조 및 receive-policy 인자를 빨간색으로 표시합니다. 공통 수신 요구 대역폭 annotation은 QoS 적용이 아니므로 강조하지 않습니다. 저장/전송 내용은 변경하지 않습니다.
- `accepted`는 API 접수 결과이며 실제 Pod Ready나 Pullpiri 내부 저장 내용의 검증이 아닙니다.
- **Refresh YAML list**로 새 전송 기록을 조회합니다. 자동 계측 업데이트는 열어 둔 원문을 덮어쓰지 않습니다.
- 저장 위치는 `PULLPIRI_RECEIVER_DIR/yaml-submissions.json`이며 기본값은 `/run/pullpiri/network/yaml-submissions.json`입니다. 최근 100건을 유지하며 Reset 성공 시 목록·팝업을 비웁니다. 새 demo-control은 저장 파일도 비웁니다. 구버전 root manager는 Web의 `~/.local/state/pullpiri-web/yaml-reset.json` 삭제 기준으로 이전 기록과 manifest를 숨기므로 Web 재시작 후에도 다시 나타나지 않습니다. `/run` 기본 경로는 OS 재부팅 시 삭제될 수 있습니다.
- 13개 요청은 Original/Pullpiri 2개 비교군 × 3개 앱 × 송신/수신 + 무선 Simulator 1개입니다. 각 요청은 Scenario/Package/Model 묶음이며 첫 managed 수신 요청은 공용 Policy도 포함합니다. Original 요청에는 Policy 문서를 포함하지 않습니다. Original 모델에는 `spec.qos`와 QoS 정책 참조가 없으며, 공용 Policy가 Original 이름의 요청에 포함되어도 Original에 적용되는 것은 아닙니다.
- 변경 적용 이후 전송부터 원문을 기록합니다. 구버전 manager가 시작한 현재 실행은 전송 원문이 없으므로 manifest에서 YAML을 재구성해 별도 표시합니다. 이는 원문/접수 결과/전송 시각을 복원한 것이 아니며 이미 정리된 모델은 manifest에 없을 수 있습니다. 실제 전송 원문 기록에는 demo-control 재시작이 필요합니다.
- 원문 전체를 저장하므로 이 인증 없는 개발용 Web은 신뢰된 환경에서만 사용해야 합니다.
- QoS Daemon 화면과 기능 없는 Observe/Apply/Verify 표시, 준비 상태만 재확인하던 Apply QoS now 버튼을 제거했습니다. 실제 kernel 검증 결과와 RX 계측 표시는 유지합니다.
- Pullpiri 제품 소스나 서비스는 변경하지 않습니다. 실행 중인 Web 및 외부 demo-control 프로세스는 새 코드를 읽도록 재시작이 필요합니다.