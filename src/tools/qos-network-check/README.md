# qos-network-check

[한국어](README_KO.md)

Product-only sanity check for Pullpiri QoS network management. It needs no Simulator, only a running
Pullpiri node (API Server, ActionController, NodeAgent) and the QoS Manager.

## What it checks
1. QoS Manager is reachable, idle and reports no error.
2. Two Models (Emergency, BestEffort) on a `networkType: wan` Network register in **Downlink and Uplink**.
3. Downlink bands follow the level (Emergency before BestEffort); each Model has a WAN IP.
4. Downlink `htb` + `fq_codel` queue exists on the WAN bridge and the Model IP classifier is in place (eBPF attached via `tcx` or `cls_bpf`; with the CLI fallback, per-Model `tc filter` entries).
5. Uplink `htb` + `fq_codel` queue exists on the modem interface and the classifier is in place (eBPF, or iptables `CLASSIFY` rules with the CLI fallback).
6. After `terminate`, registrations, CLASSIFY rules and queues are gone.

## Run
```bash
sudo env PULLPIRI_QOS_CLIENT=$REPO/src/tools/target/debug/qos-network-client \
  python3 src/tools/qos-network-check/qos_network_check.py
```
Exit code 0 means every check passed. It creates a test veth (`qoschk-up`) as the modem interface and the
Podman network `qoschk-wan`, and removes both at the end. Stop any running Simulator first; this check
writes the capacity observation file itself.

Requires: root, `python3` with PyYAML, `tc`, `iptables`, `podman`, and the Alpine image used by the test Models.

It verifies that settings are applied and released correctly. It does not shape real traffic or follow
changing radio conditions; use the QoSNetworkSimulator for that.
