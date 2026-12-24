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
| `qos-network-manager` | `src/player/qosnetworkmanager/src/main.rs` | Node-local gRPC server. Calculates allocation and applies it to the Linux kernel through rtnetlink and eBPF (the `tc`/`iptables` CLI is only a fallback) |
| Podman allow list | `src/player/qosnetworkmanager/src/podman_guard.rs` | Every Podman request of the manager passes it: inspection and network create (bridge, macvlan, ipvlan; no subnet or other options)/connect/disconnect only |
| `qos-network-client` | `src/tools/qos-network-client` | Loopback CLI to query state and report observations (not part of the manager crate) |

## Flow

```mermaid
flowchart LR
    AC[ActionController] -- RegisterModel / RemoveModel --> QM[qos-network-manager]
    REP[Observation reporter] -- ReportObservations --> QM
    QM -- allow list --> PM[Podman]
    QM -- rtnetlink / eBPF maps --> K[Linux kernel]
```

- Downlink: HTB + per-Model fq_codel leaves on the WAN bridge, classified by destination Model WAN IP in an eBPF program on the bridge egress.
- Uplink: HTB + fq_codel on the modem interface, classified before source NAT: an eBPF program on the bridge ingress marks the packet by source Model WAN IP and a second one on the modem egress selects the HTB class from the mark.
- Borrowing: each Model class guarantees its allocated rate; idle guaranteed capacity is lent to lower classes by an adaptive controller (hold time, safety margin, immediate reclaim) that reads only the kernel class counters. See the network QoS guide.
- One `wanIf` per node: several links (for example Wi-Fi and 5G) are bundled by the deployment behind one interface such as a bridge, and the modem reports the total capacity of the bundle.

## Kernel control

- No child processes: qdiscs, classes, statistics and the default route of a Model network namespace are handled over rtnetlink (`netlink.rs`). The namespace is joined with `setns` on a dedicated thread.
- Classification is done by tc eBPF programs (`ebpf/`, `bpf.rs`). They look up the Model WAN IP in a map and set `skb->priority`, which selects the HTB leaf class directly. The manager rewrites only the map entries that changed and reads them back to verify.
- Attach prefers TCX and falls back to a clsact `cls_bpf` filter when the kernel rejects it. The mode in use is reported as `classifierAttach` in the QoS state.
- Fallback: if the eBPF object was not built, BPF is not permitted, or `PULLPIRI_QOS_CLASSIFIER=cli` is set, the manager keeps using `tc filter` (Downlink) and iptables `CLASSIFY` (Uplink) (`classifierAttach: cli`).
- `ReportObservations` must cover every Deadline Model. A Model left out of a report gets no offered-demand adjustment: its demand is the `targetBandwidthMbps` the operator declared in `wanQoS` on the `kind: Network`, or unknown (treated as saturated) when no target was declared. The 5 s observation expiry applies only while a Deadline Model is registered.

## Privilege boundary

The manager holds the Podman socket, so the limit on what it may call is enforced in code
by the allow list (`podman_guard.rs`) rather than by a separate process. It needs host network
administration (rtnetlink, eBPF programs and maps, Model network namespaces; `tc`/`iptables` only in the fallback) but never creates, starts or
deletes containers; workload lifecycle stays with NodeAgent.
Loading the eBPF classifiers needs `CAP_BPF` in addition to `CAP_NET_ADMIN`. The install script adds it only when the `qos-network-manager` in the image contains the classifiers.
