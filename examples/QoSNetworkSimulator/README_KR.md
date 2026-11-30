<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
SPDX-License-Identifier: Apache-2.0
-->
# QoSNetworkSimulator

Pullpiri 네트워크 QoS용 실제 TCP 송수신 및 외부 무선 에뮬레이터입니다.

- [설치 및 초기 설정](INSTALL_RUN_KR.md)
- [English installation guide](INSTALL_RUN.md)
- 주소: `config/web.conf`, 현재 `http://10.231.178.206:11832`.
- 기본 커널 PRIO 분류 + 흐름별 TBF 제한을 사용합니다. 커널 패치는 사용하지 않습니다.
- 0 할당은 1,000 bytes/s(8kbit/s)입니다. 엄격한 0bps가 아닙니다.
- ACK 주입과 앱 수신 중단은 사용하지 않습니다. 앱은 artifact lifecycle로 배포하며
  외부 무선 Simulator만 예제 관리자가 직접 생성합니다.
- 인증 없는 HTTP 관리 화면이므로 접근 통제된 실험망에서만 사용하세요.
