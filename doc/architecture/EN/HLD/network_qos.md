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
| WAN Network (`networkType: wan`, `wanQoS`) types | `src/common/src/spec/artifact/network` (`qos/` submodule) | Network spec, QoS declaration and registration contract shared by components |
| ActionController | `src/player/actioncontroller/src/qos_network_lifecycle.rs` | Registers/removes a Model with the QoS Manager around workload start/stop, rolls back on failure |
| `qos-network-manager` | `src/player/qosnetworkmanager/src/main.rs` | Node-local gRPC server. Calculates allocation and applies Linux `tc`/`iptables` rules |
| Podman allow list | `src/player/qosnetworkmanager/src/podman_guard.rs` | Every Podman request of the manager passes it: inspection and network create (bridge, macvlan, ipvlan; no subnet or other options)/connect/disconnect only |
| `qos-network-client` | `src/tools/qos-network-client` | Loopback CLI to query state and report observations (not part of the manager crate) |

## Flow

```mermaid
flowchart LR
    AC[ActionController] -- RegisterModel / RemoveModel --> QM[qos-network-manager]
    REP[Observation reporter] -- ReportObservations --> QM
    QM -- allow list --> PM[Podman]
    QM -- tc / iptables --> K[Linux kernel]
```

- Downlink: PRIO + per-flow TBF on the WAN bridge, matched by destination Model WAN IP.
- Uplink: PRIO + TBF on the modem interface, classified by iptables `CLASSIFY` before source NAT.
- One `wanIf` per node: several links (for example Wi-Fi and 5G) are bundled by the deployment behind one interface such as a bridge, and the modem reports the total capacity of the bundle.

## Privilege boundary

The manager holds the Podman socket, so the limit on what it may call is enforced in code
by the allow list (`podman_guard.rs`) rather than by a separate process. It needs host network
administration (`tc`, `iptables`, Model network namespaces) but never creates, starts or
deletes containers; workload lifecycle stays with NodeAgent.
