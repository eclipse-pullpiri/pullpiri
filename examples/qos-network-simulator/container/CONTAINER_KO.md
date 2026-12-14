<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
SPDX-License-Identifier: Apache-2.0
-->

# Podman으로 QoSNetworkSimulator 실행

Web과 SimulatorControl을 **특권 컨트롤 컨테이너 1개**로 실행합니다. 격리(sandbox)가 아니라
패키징 편의 기능이며, 호스트의 network namespace, `tc`, iptables, Podman을 그대로 사용합니다.

## 호스트에 여전히 필요한 것

- Linux, root(`sudo`), Podman 4+, 커널 netns/veth/bridge/PRIO/TBF/netem (BBR 선택 시 BBR).
- 실행 중인 Pullpiri 플랫폼(apiserver, ActionController, NodeAgent)과 `systemd/30-runtime-pods.conf` 적용,
  `/etc/pullpiri/settings.yaml`.
- root Podman 소켓 `/run/podman/podman.sock` (`systemctl enable --now podman.socket`).

## 빠른 시작

```bash
cd examples/qos-network-simulator/container
./build-images.sh          # control, qos-manager(localhost/pullpiri:qos-tbf), vehicle-dds, worker
./run.sh up                # ppq-* namespace가 없으면 생성 후 컨테이너 시작
./run.sh status
# http://localhost:11832 접속
./run.sh logs
./run.sh down
```

`run.sh` 하위 명령: `up | down | restart | logs | status | shell | lab-setup | lab-cleanup`.

QoS Manager 컨테이너(`pullpiri-qosnetworkmanager`)는 플랫폼 설치(`PULLPIRI_QOS=on`)가 계속 시작하며,
`build-images.sh`는 이미지만 빌드합니다.

## 환경 변수

| 변수 | 기본값 | 의미 |
|---|---|---|
| `PULLPIRI_WORKLOAD_NODE` | settings.yaml의 `host.name` | Package에 쓰이는 노드 이름 |
| `LISTEN_URL` | `http://localhost:11832` | Web 주소, `config/web.conf`보다 우선 |
| `PPQ_AUTO_SETUP` | `1`(`run.sh`) | namespace가 없으면 생성 |
| `PODMAN_SOCKET`, `SETTINGS`, `IMAGE` | `run.sh` 참고 | 호스트 경로/이미지 태그 |

Web에는 **인증이 없습니다.** 접근이 통제된 망이 아니면 `localhost`를 유지하세요.

## Podman kube YAML

`pullpiri-qos-sim.kube.yaml`의 노드 이름과 `LISTEN_URL`을 수정한 뒤:

```bash
./run.sh lab-setup
sudo podman kube play pullpiri-qos-sim.kube.yaml
sudo podman kube down pullpiri-qos-sim.kube.yaml
```

Kube YAML은 mount propagation을 지정할 수 없으므로 namespace를 먼저 만들고(`lab-setup`)
`PPQ_AUTO_SETUP=0`을 유지합니다.

## 제한

- Journal trace: 컨테이너 로그는 호스트 journal에 `CONTAINER_NAME=pullpiri-qos-sim`으로 기록됩니다.
  `run.sh`가 `PULLPIRI_QOS_SIM_CONTAINER`를 지정하므로 `simulator`, `web` trace 소스는 systemd unit 대신
  이 컨테이너를 읽습니다. QoS Manager와 플랫폼 소스(`pullpiri-qosnetworkmanager`, `pullpiri-*` 컨테이너)는 그대로입니다.
  이 변수가 없으면 기존처럼 systemd unit을 읽습니다.
- systemd 서비스 `pullpiri-qos-web`, `pullpiri-qos-simulator`는 필요 없으며 이 컨테이너와 함께 실행하면 안 됩니다(포트 50092/11832).
  자동 시작을 끄세요: `systemctl --user disable pullpiri-qos-web.service`, `sudo systemctl disable pullpiri-qos-simulator.service`.
- 재부팅하면 `/run/netns`가 비므로 `run.sh up`이 namespace를 다시 만듭니다.
- 컨테이너화 대상은 Web/SimulatorControl뿐이며 플랫폼은 포함하지 않습니다.
