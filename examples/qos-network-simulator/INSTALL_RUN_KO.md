<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
SPDX-License-Identifier: Apache-2.0
-->

# 설치, Web 접속 및 초기 설정

## 0. 컨테이너로 실행 (권장)

Web과 SimulatorControl은 특권 컨테이너 1개로 실행합니다. 상세 절차와 환경 변수는
[Podman 실행 안내](container/CONTAINER_KO.md)를 참고하세요.

```bash
cd "$SIM/container"
./build-images.sh   # control / qos-manager / vehicle-dds / worker 이미지 (root podman)
./run.sh up         # http://localhost:11832
./run.sh down
```

컨테이너는 **패키징 편의 기능이며 격리(sandbox)가 아닙니다.** 호스트의 network namespace, `tc`, iptables, Podman을
그대로 사용하므로 호스트 의존성은 아래처럼 나뉩니다.

| 구분 | 컨테이너가 대신함 (호스트 설치 불필요) | 호스트에 계속 필요 |
|---|---|---|
| 소프트웨어 | Node.js, Python 3, PyYAML, iproute2, ethtool, iptables, `podman-remote`, Rust 빌드 환경 | Podman 4+, root 권한(`sudo`), Docker/Podman 이미지 빌드 환경 |
| 커널 | 없음 | network namespace, veth, bridge, PRIO, TBF, netem, u32, matchall, (선택) BBR |
| 플랫폼 | 없음 | 실행 중인 Pullpiri(apiserver, ActionController, NodeAgent), `systemd/30-runtime-pods.conf` 적용, `/etc/pullpiri/settings.yaml` |
| 소켓·경로 | 없음 | root Podman 소켓 `/run/podman/podman.sock`, `/run/netns`, `/run/pullpiri-qos`, 호스트 journal |
| QoS Manager | 이미지 빌드만 | `pullpiri-qosnetworkmanager` 컨테이너는 플랫폼 설치(`PULLPIRI_QOS=on`)가 시작 |

- Web 주소는 `config/web.conf`가 아니라 `LISTEN_URL`(기본 `http://localhost:11832`)로 지정합니다.
  예: `LISTEN_URL=http://10.231.178.206:11832 ./run.sh up`
- 호스트의 systemd 서비스(`pullpiri-qos-web`, `pullpiri-qos-simulator`)와 동시에 실행할 수 없습니다(50092, 11832 포트 충돌).
  컨테이너를 쓰기 전에 두 서비스를 중지하세요.
- 아래 1~5장은 컨테이너를 쓰지 않는 **수동/systemd 방식**입니다. 6장 이후(브라우저 설정, 동작 제한, 테스트)는 두 방식에 공통입니다.


## 1. 적용 범위와 준비사항

이 예제는 이 브랜치의 QoS 변경을 포함한 Linux Pullpiri가 이미 배포된 환경을
전제로 합니다. 플랫폼 전체, 데이터베이스, NodeAgent를 새로 설치하는 도구가 아닙니다.
실험용 호스트에서 기존 서비스/컨테이너 정의를 백업하고 실행 중인 예제 워커를
종료한 뒤 변경하세요. 제품 운영 호스트에서 임의로 실행하지 마세요.

필요 소프트웨어: Node.js 18 이상, Python 3 및 PyYAML 6.x, Podman, systemd,
iproute2, ethtool, 저장소의 Rust 빌드 의존성입니다. 커널은 network namespace,
veth, bridge, PRIO, TBF, netem, u32, matchall을 지원해야 합니다.
`simulator-wireless.yaml`에서 BBR을 선택했다면 BBR 지원도 필요합니다.
Web 실행에는 npm 패키지가 필요하지 않으며 선택적 브라우저 테스트만 Playwright를 사용합니다.

현재 체크아웃 기준 경로:

```bash
export REPO="$(git rev-parse --show-toplevel)"
export SIM="$REPO/examples/qos-network-simulator"
cd "$SIM"
node --version
python3 -c 'import yaml; print(yaml.__version__)'
```

다른 호스트에서는 REPO를 해당 저장소의 절대 경로로 바꾸세요.
PyYAML은 SimulatorControl을 실행하는 Python에 설치해야 합니다. 가상환경 사용 예:

```bash
python3 -m venv "$SIM/.venv"
"$SIM/.venv/bin/pip" install -r "$SIM/requirements.txt"
```

제공 서비스는 `/usr/bin/python3`를 사용합니다. 가상환경을 쓴다면 설치된 서비스의
ExecStart를 해당 Python으로 수정하세요. 컨테이너 내부 워커는 자체 이미지를 사용하며, 이 이미지에는 Traffic Generator(`traffic_gen.py`, TCP·UDP)와 무선 Simulator가 들어 있습니다.

## 2. Web 접속 주소 설정

`config/web.conf`를 수정합니다.

```ini
# Default when listen_url is omitted:
# listen_url=http://localhost:11832
listen_url=http://10.231.178.206:11832
```

이 값은 화면에 표시되는 주소만 바꾸는 것이 아니라 서버가 실제로 수신 대기하는 IP와 port를 바꿉니다.
지정한 IP는 서버에 할당되어 있어야 합니다.
로컬 접속만 허용하려면 활성 줄을 주석 처리하고 localhost 줄의 주석을 해제하세요.
주석만 있는 파일은 기본값인 localhost:11832를 사용하고, 파일이 없으면 시작할 때 오류가 발생합니다.
HTTP origin은 한 개만 지정할 수 있으며, 경로·계정 정보·query·fragment가 포함되었거나 설정이 중복되면 거부합니다.
`PULLPIRI_WEB_CONFIG`로 다른 설정 파일을 지정할 수 있습니다.
CLI의 `--port`는 port만 덮어쓰지만 제공되는 서비스에서는 이 옵션을 쓰지 않으므로 파일 설정을 따릅니다.
설정을 바꾼 뒤에는 Web 서비스를 재시작하세요.

브라우저의 API/SSE 요청은 접속한 주소와 같은 origin을 사용합니다. 내부 SimulatorControl(50092)과
QoS RPC(50093)는 loopback 주소로 유지하고 외부 IP로 바꾸지 마세요.
이 관리 화면에는 **인증과 TLS가 없습니다**. 방화벽에서 승인된 실험 클라이언트만 11832 port에
접속하도록 제한하고, 인터넷에는 공개하지 마세요.

## 3. 워커와 QoS Manager 빌드

```bash
cd "$REPO/src"
cargo build --locked -p qosnetworkmanager --bin qos-network-manager
(cd tools && cargo build --locked -p qos-network-client)
cd "$REPO"
sudo podman build -t localhost/pullpiri-qos-worker:v1 \
  -f "$SIM/worker-image/Dockerfile" "$SIM"
# 저장소 .dockerignore가 **/target을 제외하므로 실행 파일만 임시 context로 복사
CTX=$(mktemp -d)
mkdir -p "$CTX/src/target/debug"
cp "$REPO"/src/target/debug/qos-network-manager "$CTX/src/target/debug/"
sudo podman build -t localhost/pullpiri:qos-tbf \
  -f "$SIM/deploy/Dockerfile.qos-manager" "$CTX"
rm -rf "$CTX"
# DDS Simulator (Publisher/Receiver Pods): separate Cargo workspace
cd "$SIM/ddsSimulator" && cargo build --release
sudo podman build -t localhost/pullpiri-qos-vehicle-dds:v1 -f Dockerfile .
```

> 주의: `src/common`(스펙·QoS 타입)이 바뀌면 **apiserver, filtergateway, actioncontroller, qos-network-manager**를 함께 다시 배포해야 합니다. 예전 API Server는 새 필드(예: `wanQoS.uplink`)를 거부해 모든 배포 요청이 실패합니다.

두 번째 이미지는 QoS Manager(`qos-network-manager`)를 포함합니다.
ActionController·artifact API는 기존 플랫폼 절차로 배포하며, NodeAgent는 main과 동일합니다.

QoS Manager는 컨테이너 하나로 실행합니다. Podman 소켓이 필요하며 모든 Podman 호출은 `podman_guard.rs`의 허용 목록을 거칩니다.

| 컨테이너 | 설정 |
|---|---|
| `pullpiri-qosnetworkmanager` | `--pid=host`, `NET_ADMIN`/`SYS_ADMIN`/`SYS_PTRACE`, `-v /run/podman/podman.sock:/run/podman/podman.sock`, `PULLPIRI_QOS_PODMAN_SOCKET=/run/podman/podman.sock`, `PULLPIRI_QOS_NODE`(settings.yaml host.name), `PULLPIRI_QOS_CAPACITY_FILE=/observations/capacity.json` |

systemd 서비스가 이 컨테이너 하나를 시작·정지합니다.
WAN은 Simulator가 제출하는 `kind: Network`(`networkType: wan`) 문서로 정합니다. QoS Model마다 하나씩이며 별도 설정 파일은 쓰지 않습니다.

## 4. 독립 실험 네트워크 준비

```bash
sudo ip netns list
```

필요 namespace는 `ppq-original-source`, `ppq-qos-source`, `ppq-wireless`,
`ppq-original-input`, `ppq-original`과 전용 DDS 경로 `ppq-vehicle-tx` / `ppq-vehicle-rx`입니다.
호스트에는 Simulator용 모뎀 인터페이스 `ppq-wan-net`(10.253.2.254/24)과 그 인터페이스를 대상으로 하는 FORWARD 허용 규칙 2개가 추가됩니다. 이 인터페이스가 생성되는 Network 문서의 `wanIf`입니다. WAN bridge의 대역은 Podman이 정하므로 대역이 아니라 인터페이스 기준으로 허용합니다.
QoS 비교군의 Model은 Pullpiri가 배포하고 QoS Manager가 WAN에 연결합니다.
DDS 경로만 없는 경우에는 `sudo python3 "$SIM/network_lab.py" vehicle-setup`을 실행하세요.
실험 네트워크는 없을 때 한 번만 생성합니다.

```bash
sudo python3 "$SIM/network_lab.py" setup
sudo install -d -m 755 /run/pullpiri-qos/network
sudo python3 "$SIM/network_lab.py" status
```

`setup`은 실험 namespace가 이미 있으면 실행을 거부합니다. 프로세스가 동작 중인 namespace는
삭제하지 마세요. `setup`은 호스트의 관리용 NIC는 건드리지 않고 격리된 실험용 장치만 구성합니다.
`/run`은 재부팅하면 초기화되므로, 실행 전에 namespace와 telemetry 디렉토리를 다시
준비해야 합니다. `systemd/30-runtime-pods.conf`를 실제 NodeAgent 서비스의 drop-in에
적용할 때는 허용 목록을 확인하고, 유지보수 시간에만 서비스를 재시작하세요.

QoS Manager는 직접 만들지 않은 root qdisc를 자동으로 삭제하지 않습니다. 전용 인터페이스를 사용하고
기존 큐와 충돌하지 않는지 확인하세요. 커스텀 커널 모듈은 필요하지 않습니다.

## 5. 서비스 설치와 기동

`/etc/pullpiri/settings.yaml`의 host.name을 확인합니다. 예제는 `node: HPC`를 쓰며, 실제 노드 이름은 `PULLPIRI_WORKLOAD_NODE`로 지정합니다(이 호스트는 `aovran`).
설치 스크립트는 root가 아닌 Web 로그인 사용자로 실행하세요.

```bash
cd "$SIM"
PULLPIRI_WORKLOAD_NODE=aovran bash systemd/install-services.sh
sudo systemctl restart pullpiri-qos-simulator.service
systemctl --user restart pullpiri-qos-web.service
sudo systemctl --no-pager status pullpiri-qos-simulator.service
systemctl --user --no-pager status pullpiri-qos-web.service
```

> `pullpiri-qos-simulator`는 **시스템** 서비스(`sudo systemctl ...`), `pullpiri-qos-web`은 **사용자** 서비스(`systemctl --user ...`, sudo 불필요)입니다. 사용자 서비스가 실행 중이면 `server.js`를 직접 띄우지 마세요. 둘 다 11832 포트를 사용합니다.

```bash
curl -fsS http://127.0.0.1:50092/state
curl -fsS http://10.231.178.206:11832/api/state
```

설치 스크립트는 스크립트 자신의 위치를 기준으로 경로를 정하며, 시스템 서비스인 SimulatorControl과
사용자 서비스인 Web만 설치합니다. QoS Manager, NodeAgent, 네트워크는 설치하지 않습니다.
다른 호스트에서는 설치된 unit의 Python 경로가 맞는지 확인하세요.
로그아웃 후에도 Web을 유지하려면 관리자가 사용자 linger를 설정하면 됩니다.
다만 이 설정이 재부팅 후 namespace까지 다시 만들어 주지는 않습니다. SimulatorControl을 중복 실행하지 마세요.

터미널에서 직접 실행해 확인하려면 사용자 Web 서비스를 먼저 멈춘 뒤 실행합니다.

```bash
cd "$SIM"
PULLPIRI_NETWORK_MODE=pullpiri \
PULLPIRI_RECEIVER_DIR=/run/pullpiri-qos/network node server.js
```

## 6. Web 초기 설정과 실행

1. `http://10.231.178.206:11832/`에 접속합니다. 이전 Finished 상태는 Reset하고 Idle을 기다립니다.
2. CONFIG에서 4가지 Model 유형의 Deploy가 선택되었는지 확인합니다. 기본 Model은
   `EmergncyLocation`(Emergency, 7 Mbps), `VideoPhone`(Realtime, 15 Mbps),
   `VideoStream`(BestEffort, 30 Mbps), `ADMapDownload`(Deadline, 80 Mbps)입니다.
   4가지 Model 유형을 모두 선택하면 송수신 워커 16개(이 중 Pullpiri에 배포하는 Model은 4개)와
   외부 Pod 3개(무선 Simulator, DDS Publisher, DDS Receiver)를 실행합니다.
   최대 속도(Sender / 차량)는 목표 송신량이지 실측 속도나 자동 Min 예약이 아닙니다.
3. 최초 확인은 Use YAML Min을 해제합니다. 체크하면 명시적 최소 예약을 추가합니다.
4. 선택된 Deadline Model에는 양수 Download MB가 필요합니다. 복구 전에 다운로드가
   끝나지 않도록 복구 실험은 1,000MB로 설정합니다.
5. 고정 용량 실험은 5G Min=Max=100, 4G Min=Max=8, 주기 3초,
   DDS 속도 Min/Max=100/140km/h, 변화폭 3km/h, 거리 10km, 재생 1x로 설정하고 Save settings → Start합니다.
6. Wireless Coverage를 기본값 **4G → 5G → 4G → 5G**로 확인합니다.
   300초 주행은 구간별 75초이며 첫 저속→고속 전환은 75초, 다음은 225초입니다.
7. 할당값 외에 실제 누적 수신량과 TPUT을 확인하세요. 커널 설정 verified만으로
   TCP 복구 성공을 판단하지 않습니다. Pause/Resume은 실험 시계를 제어합니다.
8. 유지보수 전 Stop/Reset하고 예제 워커가 남지 않았는지 확인하세요.

CONFIG는 페이지 메모리에 있으므로 새로고침하면 기본값으로 돌아갈 수 있습니다.
접속 주소 파일 `config/web.conf`는 별도로 디스크에 유지됩니다.
각 설정의 뜻과 그래프 판독 예시는 [화면과 CONFIG 사용법](CONFIGURATION_KO.md)을
참고하세요. 특히 할당 목표, 실제 RX, API 접수와 워커 준비 상태를 구분해야 합니다.

## 7. 동작과 제약

제품 배분기가 목표를 계산하며 PRIO + 흐름별 TBF가 상한을 적용합니다.
할당 0은 8kbit/s(1,000 bytes/s)로 처리하며 엄격한 0bps가 아닙니다.
유지 트래픽을 예산에 포함하므로 양수 할당도 조금 줄 수 있습니다. QoS 없는 Downlink 트래픽은
분류된 흐름에 배분하고 남은 용량을 쓰며, Uplink는 미분류 트래픽용으로 5%(최소 1 Mbps)를 남깁니다.
HTB처럼 쓰지 않는 대역폭을 빌려 쓰는 기능은 없습니다. 승인된 인터페이스 하나에서 최대 15개의
흐름을 분류할 수 있고, 마지막 PRIO band는 분류되지 않은 트래픽용입니다.
PRIO band는 QoS 등급 순서(Emergency → Realtime → Deadline → BestEffort)로 배치하고,
같은 등급 안에서는 등록 순서를 따릅니다.

헤더, 패킷화, 버퍼, 손실, 재전송 때문에 payload 실측은 설정값과 다를 수 있습니다.
1KB/s는 TCP 윈도우 크기나 매초 ACK 발생 보장이 아닙니다.
무선 0은 netem 100% loss이며 완전 단절 후 즉시 복구를 보장하지 않습니다.
실제 지도 파일의 내용/무결성을 검증하는 예제는 아닙니다.

## 8. 테스트와 문제 확인

```bash
cd "$SIM"
node test_web_units.js
python3 -m unittest test_simulator_config test_demand_reporting test_workload_artifacts \
  test_workload_start test_workload_stop test_yaml_history test_qos_independence
sudo journalctl --no-pager -u pullpiri-qos-simulator.service -n 100
journalctl --user --no-pager -u pullpiri-qos-web.service -n 100
sudo tc -s qdisc show dev "$(sudo podman network inspect pullpiri-wan-ppq-wan-net --format '{{.NetworkInterface}}')"
```

- EADDRNOTAVAIL: 지정 IP가 서버에 없습니다. EADDRINUSE: 주소/port를 다른 프로세스가 사용 중입니다.
- backend 오류: loopback 50092, 이동한 서비스 경로, Python/PyYAML을 확인합니다.
- QoS client 없음: 빌드하거나 절대 경로 `PULLPIRI_QOS_CLIENT`를 지정합니다.
- 워커 준비 실패: artifact 기록, NodeAgent 로그, 이미지, namespace allowlist를 확인합니다.
  artifact HTTP accepted만으로 준비 완료라고 판단하지 마세요.
- 브라우저 자동 테스트를 실행하려면 Playwright를 별도로 설치해야 합니다. 테스트로 생성한 캡처 이미지와
  실험용 커널 패치는 이 저장소에 포함되어 있지 않습니다.
