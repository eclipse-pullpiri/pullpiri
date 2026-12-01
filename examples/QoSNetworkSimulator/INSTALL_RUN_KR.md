<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
SPDX-License-Identifier: Apache-2.0
-->

# 설치, Web 접속 및 초기 설정

## 1. 적용 범위와 준비사항

이 예제는 이 브랜치의 QoS 변경을 포함한 Linux Pullpiri가 이미 배포된 환경을
전제로 합니다. 플랫폼 전체, 데이터베이스, NodeAgent를 새로 설치하는 도구가 아닙니다.
실험용 호스트에서 기존 서비스/컨테이너 정의를 백업하고 실행 중인 예제 워커를
종료한 뒤 변경하세요. 제품 운영 호스트에서 임의로 실행하지 마세요.

필요 소프트웨어: Node.js 18 이상, Python 3 및 PyYAML 6.x, Podman, systemd,
iproute2, ethtool, 저장소의 Rust 빌드 의존성입니다. 커널은 network namespace,
veth, bridge, PRIO, TBF, netem, u32, matchall을 지원해야 합니다.
`demo-wireless.yaml`에서 BBR을 선택했다면 BBR 지원도 필요합니다.
Web 실행에는 npm 패키지가 필요하지 않으며 선택적 브라우저 테스트만 Playwright를 사용합니다.

현재 체크아웃 기준 경로:

```bash
export REPO="$(git rev-parse --show-toplevel)"
export SIM="$REPO/examples/QoSNetworkSimulator"
cd "$SIM"
node --version
python3 -c 'import yaml; print(yaml.__version__)'
```

다른 호스트에서는 REPO를 해당 저장소의 절대 경로로 바꾸세요.
PyYAML은 DemoControl을 실행하는 Python에 설치해야 합니다. 가상환경 사용 예:

```bash
python3 -m venv "$SIM/.venv"
"$SIM/.venv/bin/pip" install -r "$SIM/requirements.txt"
```

제공 서비스는 `/usr/bin/python3`를 사용합니다. 가상환경을 쓴다면 설치된 서비스의
ExecStart를 해당 Python으로 수정하세요. 컨테이너 내부 워커는 자체 이미지를 사용합니다.

## 2. Web 접속 주소 설정

`config/web.conf`를 수정합니다.

```ini
# Default when listen_url is omitted:
# listen_url=http://localhost:11832
listen_url=http://10.231.178.206:11832
```

화면 표시뿐 아니라 실제 listen IP/port가 변경됩니다. 지정 IP가 서버에 있어야 합니다.
로컬 접속만 허용하려면 활성 줄을 주석 처리하고 localhost 줄의 주석을 해제하세요.
주석만 있는 파일의 기본값은 localhost:11832입니다. 파일이 없으면 시작 오류입니다.
HTTP origin 한 개만 허용하며 경로, 계정정보, query, fragment, 중복 설정은 거부합니다.
`PULLPIRI_WEB_CONFIG`로 다른 설정 파일을 지정할 수 있습니다.
CLI `--port`는 port만 덮어쓰지만 제공 서비스에서는 사용하지 않아 파일 설정을 따릅니다.
변경 후 Web 서비스를 재시작하세요.

브라우저 API/SSE는 접속한 주소와 같은 origin을 사용합니다. 내부 DemoControl
50092와 QoS RPC 50093은 loopback으로 유지하며 외부 IP로 바꾸지 마세요.
**인증/TLS 없는 관리 화면**입니다. 방화벽에서 승인된 실험 클라이언트만 11832에
접속하도록 제한하고 인터넷에 공개하지 마세요.

## 3. 워커 및 QoS 실행기 빌드

```bash
cd "$REPO/src"
cargo build --locked -p actioncontroller --bin qos-network-manager --bin qos-network-client --bin qos-network-plan
cd "$REPO"
sudo podman build -t localhost/pullpiri-qos-worker:v1 \
  -f "$SIM/worker-image/Dockerfile" "$SIM"
sudo podman build -t localhost/pullpiri:qos-tbf \
  -f "$SIM/deploy/Dockerfile.qos-manager" "$REPO"
# DDS Simulator (Publisher/Receiver Pods): separate Cargo workspace
cd "$SIM/ddsSimulator" && cargo build --release
sudo podman build -t localhost/pullpiri-qos-vehicle-dds:v1 -f Dockerfile .
```

두 번째 이미지는 노드 로컬 QoS 실행기만 포함합니다. 이 브랜치의 ActionController
QoS 등록, NodeAgent namespace 지원, artifact API는 기존 플랫폼 절차로 배포되어야
합니다. 위 빌드만으로 다른 컴포넌트가 갱신되지는 않습니다.

기존 QoS 관리자 컨테이너를 새 이미지로 재생성할 때는 기존 pod, capability,
보안 설정, loopback RPC 연결, 환경변수와 mount를 보존하세요.

| 항목 | 값 또는 용도 |
|---|---|
| `PULLPIRI_QOS_NODE` | `/etc/pullpiri/settings.yaml`의 host.name |
| `PULLPIRI_QOS_NAMESPACES` | `ppq-managed-input` |
| `PULLPIRI_QOS_CAPACITY_FILE` | `/observations/capacity.json` |
| `PULLPIRI_QOS_CONFIG` | `/etc/pullpiri/qos-network.json` (read-only container mount) |
| `/run/netns` bind mount | 승인된 namespace 진입 |
| `/etc/pullpiri/settings.yaml:ro` | 기존 노드/플랫폼 설정 |
| `/run/pullpiri-qos/network:/observations:ro` | 무선 용량 관측 경로 |

필요한 권한만 부여하고, 컨테이너 생성 시 빌드한 이미지를 사용하세요.

QoSManager 설정 파일은 Policy가 아닙니다. 아래 예제 파일을 호스트에 설치하고, QoSManager 컨테이너에 읽기 전용 마운트한 뒤 `PULLPIRI_QOS_CONFIG=/etc/pullpiri/qos-network.json`을 설정하세요. 기존 컨테이너 실행 명령에 이 환경변수와 마운트를 추가해야 합니다. Model의 Model별 QoS 값은 변경하지 않습니다.

```bash
sudo install -m 644 "$SIM/config/qos-network.json" /etc/pullpiri/qos-network.json
# Container options:
# -e PULLPIRI_QOS_CONFIG=/etc/pullpiri/qos-network.json
# -v /etc/pullpiri/qos-network.json:/etc/pullpiri/qos-network.json:ro
```

## 4. 독립 실험 네트워크 준비

```bash
sudo ip netns list
```

필요 namespace는 `ppq-original-source`, `ppq-managed-source`, `ppq-wireless`,
`ppq-original-input`, `ppq-managed-input`, `ppq-original`, `ppq-managed`와 전용 DDS 경로
`ppq-vehicle-tx` / `ppq-vehicle-rx`(`10.254.0.0/30`, 속도 제한 없음)입니다. DDS 경로만 없으면
`sudo python3 "$SIM/network_lab.py" vehicle-setup`을 실행하세요.
없을 때만 한 번 생성하세요.

```bash
sudo python3 "$SIM/network_lab.py" setup
sudo install -d -m 755 /run/pullpiri-qos/network
sudo python3 "$SIM/network_lab.py" status
```

`setup`은 기존 실험 namespace가 있으면 거부합니다. 프로세스가 실행 중인 namespace를
삭제하지 마세요. 호스트 관리 NIC가 아닌 격리된 실험 장치만 구성합니다.
`/run`은 재부팅 후 유지되지 않으므로 실행 전에 namespace/telemetry 디렉토리를 다시
준비해야 합니다. `systemd/30-runtime-pods.conf`를 실제 NodeAgent 서비스의 drop-in에
적용할 때는 허용 목록을 확인하고 유지보수 시간에만 재시작하세요.
QoS 실행기의 input namespace allowlist는 워커용 목록과 별개입니다.

QoSManager는 소유하지 않은 root qdisc를 자동 삭제하지 않습니다. 전용 인터페이스를 사용하고 기존 큐와의 충돌 여부를 확인하세요. 커스텀 커널 모듈은 필요하지 않습니다.

## 5. 서비스 설치와 기동

`/etc/pullpiri/settings.yaml`의 host.name을 확인합니다. 현재 호스트는 `aovran`입니다.
설치 helper는 root가 아닌 Web 로그인 사용자로 실행하세요.

```bash
cd "$SIM"
PULLPIRI_WORKLOAD_NODE=aovran bash systemd/install-services.sh
sudo systemctl restart pullpiri-demo-control.service
systemctl --user restart pullpiri-qos-web.service
sudo systemctl --no-pager status pullpiri-demo-control.service
systemctl --user --no-pager status pullpiri-qos-web.service
curl -fsS http://127.0.0.1:50092/state
curl -fsS http://10.231.178.206:11832/api/state
```

helper는 자신의 위치를 기준으로 경로를 생성하며 system DemoControl과 user Web
서비스만 설치합니다. QoS 실행기, NodeAgent, 네트워크를 설치하지는 않습니다.
다른 호스트에서는 설치된 unit의 Python 경로를 검토하세요.
로그아웃 후에도 Web을 유지하려면 관리자가 사용자 linger를 설정할 수 있습니다.
이 설정이 재부팅 후 namespace까지 생성하지는 않습니다. 제어기를 중복 실행하지 마세요.

foreground 확인이 필요하면 user Web 서비스를 먼저 정지한 후 실행합니다.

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
   4가지 Model 유형 모두 선택하면 송수신 Model 16개와 외부 Pod 3개(무선 Simulator, DDS Publisher, DDS Receiver)를 실행합니다.
   Required RX는 Source 목표 송신량이지 실측 속도나 자동 Min 예약이 아닙니다.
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
각 설정의 뜻과 그래프 판독 예시는 [화면과 CONFIG 사용법](CONFIGURATION_KR.md)을
참고하세요. 특히 할당 목표, 실제 RX, API 접수와 워커 준비 상태를 구분해야 합니다.

## 7. 동작과 제약

제품 배분기가 목표를 계산하며 PRIO + 흐름별 TBF가 상한을 적용합니다.
0 할당은 8kbit/s(1,000 bytes/s)이며 엄격한 0bps가 아닙니다.
유지 트래픽과 미분류 1kbit/s 몫을 예산에 포함하므로 양수 할당도 조금 줄 수 있습니다.
HTB식 미사용 대역폭 차용은 없습니다. 승인된 인터페이스 한 범위에서 최대 15개
분류 흐름을 지원하며 마지막 PRIO band는 미분류 트래픽용입니다.
PRIO band 순서는 등록 순서입니다. 별도 등급 스케줄러가 아니며 Model 중요도는
제품 배분 계산으로 반영됩니다.

헤더, 패킷화, 버퍼, 손실, 재전송 때문에 payload 실측은 설정값과 다를 수 있습니다.
1KB/s는 TCP 윈도우 크기나 매초 ACK 발생 보장이 아닙니다.
무선 0은 netem 100% loss이며 완전 단절 후 즉시 복구를 보장하지 않습니다.
실제 지도 파일의 내용/무결성을 검증하는 예제는 아닙니다.

## 8. 테스트와 문제 확인

```bash
cd "$SIM"
node test_web_config.js
python3 -m unittest test_demo_config test_demand_reporting test_workload_artifacts \
  test_workload_start test_workload_stop test_yaml_history test_qos_independence
sudo journalctl --no-pager -u pullpiri-demo-control.service -n 100
journalctl --user --no-pager -u pullpiri-qos-web.service -n 100
sudo ip netns exec ppq-managed-input tc -s qdisc show dev out0
```

- EADDRNOTAVAIL: 지정 IP가 서버에 없습니다. EADDRINUSE: 주소/port를 다른 프로세스가 사용 중입니다.
- backend 오류: loopback 50092, 이동한 서비스 경로, Python/PyYAML을 확인합니다.
- QoS client 없음: 빌드하거나 절대 경로 `PULLPIRI_QOS_CLIENT`를 지정합니다.
- 워커 준비 실패: artifact 기록, NodeAgent 로그, 이미지, namespace allowlist를 확인합니다.
  artifact HTTP accepted만으로 준비 완료라고 판단하지 마세요.
- 브라우저 자동 테스트에는 별도 Playwright 설치가 필요합니다. 생성 캡처,
  실험 커널 패치는 포함하지 않습니다.
