<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.

SPDX-License-Identifier: Apache-2.0
-->

# Network QoS (WAN) Architecture

Optional feature that allocates the bandwidth of a WAN link (cellular/Wi-Fi modem)
among Models by QoS level (Emergency > Realtime > Deadline > BestEffort).
For configuration and usage, see [Network QoS guide](../../../guides/network-qos.md).

## Components

| Component | Location | Role |
|-----------|----------|------|
| WAN Network / `wanQoS` types | `src/common/src/spec/artifact/network` (`qos/` submodule) | Network spec, QoS declaration and registration contract shared by components |
| ActionController | `src/player/actioncontroller/src/qos_network_lifecycle.rs` | Registers/removes a Model with the QoS Manager around workload start/stop, rolls back on failure |
| `qos-network-manager` | `src/player/qosnetworkmanager/src/main.rs` | Node-local gRPC server. Calculates allocation and applies Linux `tc`/`iptables` rules |
| `qos-podman-gateway` | `src/player/qosnetworkmanager/src/gateway.rs` | Restricted Podman API proxy. Allows inspection and bridge network create/connect/disconnect only |
| `qos-network-client` | `src/player/qosnetworkmanager/src/client.rs` | Loopback CLI to query state and report observations |

## Flow

```mermaid
flowchart LR
    AC[ActionController] -- RegisterModel / RemoveModel --> QM[qos-network-manager]
    REP[Observation reporter] -- ReportObservations --> QM
    QM -- restricted API --> GW[qos-podman-gateway]
    GW -- unix socket --> PM[Podman]
    QM -- tc / iptables --> K[Linux kernel]
```

- Downlink: PRIO + per-flow TBF on the WAN bridge, matched by destination Model WAN IP.
- Uplink: PRIO + TBF on the modem interface, classified by iptables `CLASSIFY` before source NAT.

## Privilege boundary

Only the gateway has the Podman socket. The manager needs host network
administration (`tc`, `iptables`, Model network namespaces) but cannot create,
start or delete containers; workload lifecycle stays with NodeAgent.
