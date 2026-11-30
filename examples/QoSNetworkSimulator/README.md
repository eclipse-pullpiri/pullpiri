<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
SPDX-License-Identifier: Apache-2.0
-->
# QoSNetworkSimulator

Real TCP senders/receivers and an external wireless emulator for Pullpiri network QoS.

- [Architecture, CONFIG, and headless verification](CONFIGURATION.md)
- [Screenshots and screen walkthrough](CONFIGURATION.md#screen-walkthrough)
- [Product priorities, compatibility, and zero-rate recovery](../../doc/guides/network-qos.md)
- [Product interfaces and constraints](../../doc/guides/network-qos.md)

- [Installation and initial configuration](INSTALL_RUN.md)
- [한국어 설치 및 초기 설정](INSTALL_RUN_KR.md)
- Listener: `config/web.conf`, currently `http://10.231.178.206:11832`.
- Stock-kernel PRIO classification and per-flow TBF limits; no custom kernel module.
- Zero allocation means 1,000 bytes/s (8kbit/s), not strict zero traffic.
- No ACK injection or receiver read suspension. App workers use artifact lifecycle;
  only the external wireless simulator is created directly by the example.
- The unauthenticated HTTP interface is intended only for access-controlled lab networks.
