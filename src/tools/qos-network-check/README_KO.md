# qos-network-check

[English](README.md)

Pullpiri QoS 네트워크 관리를 제품 단독으로 점검하는 도구입니다. Simulator 없이 Pullpiri 노드(API Server,
ActionController, NodeAgent)와 QoS Manager만 있으면 됩니다.

## 확인 항목
1. QoS Manager에 연결되고, 유휴 상태이며 오류가 없습니다.
2. `networkType: wan` Network의 Model 2개(Emergency, BestEffort)가 **Downlink와 Uplink 양쪽**에 등록됩니다.
3. Downlink band가 등급 순서(Emergency가 BestEffort보다 앞)이고, Model마다 WAN IP가 있습니다.
4. WAN bridge에 Downlink `htb` + `fq_codel` 큐가 있고 Model IP 분류기가 적용됩니다(eBPF는 `tcx` 또는 `cls_bpf`로 attach, CLI 대체 경로에서는 Model별 `tc filter` 항목).
5. 모뎀 인터페이스에 Uplink `htb` + `fq_codel` 큐가 있고 분류기가 적용됩니다(eBPF, CLI 대체 경로에서는 iptables `CLASSIFY` 규칙).
6. `terminate` 후 등록, `CLASSIFY` 규칙, 큐가 모두 사라집니다.

## 실행
```bash
sudo env PULLPIRI_QOS_CLIENT=$REPO/src/tools/target/debug/qos-network-client \
  python3 src/tools/qos-network-check/qos_network_check.py
```
종료 코드 0은 모든 확인이 통과했다는 뜻입니다. 모뎀 인터페이스 역할의 시험용 veth(`qoschk-up`)와 Podman 네트워크
`qoschk-wan`을 만들었다가 마지막에 지웁니다. 이 도구가 용량 관측 파일을 직접 쓰므로 실행 중인 Simulator는 먼저 멈추세요.

필요 조건: root, PyYAML이 있는 `python3`, `tc`, `iptables`, `podman`, 시험 Model이 쓰는 Alpine 이미지.

설정이 올바르게 적용되고 해제되는지만 확인합니다. 실제 트래픽 제어나 무선 환경 변화는 확인하지 않으며,
그 부분은 QoSNetworkSimulator로 확인합니다.
