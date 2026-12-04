<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
SPDX-License-Identifier: Apache-2.0
-->

# Network QoS

- [한국어](network-qos_KR.md)

## Overview

When Models share a link whose capacity drops, not all requests can be met.
Network QoS reads Model priorities and download deadlines, chooses allocation
targets, and applies per-flow limits through the Linux kernel. These are control
targets, not guarantees of actual throughput or packet latency.

The Simulator example (separate follow-up PR) compares
**four Model types**: emergency location, video call, video streaming and map
download. Enabling all four deploys 16 sender/receiver Models across Original and
QoS branches, plus one externally created wireless Simulator Pod. Four is the
example's Model-type count, not the product's maximum supported Model count.

## How It Works

- Model / Package → ActionController QoS validation → workload launch → `RegisterModel` → node-local QoS Manager
- Model observations → `ReportObservations` → required-rate calculation → allocation → Linux PRIO / per-flow TBF / Model WAN IP filters on the WAN bridge
- Termination → `RemoveModel` → flow removal; final registration removal → root cleanup
- External responsibilities: existing network topology, offered-load/progress reporting, optional capacity provider

The Model declares requirements; ActionController owns registration and
removal around workload lifecycle. An external reporter supplies offered demand,
received bytes and remaining time. QoS Manager calculates targets within the
operator's network budget and applies kernel settings. The Web observes these
results rather than making the product's allocation decisions.

## Configuration

### Network (type: wan) and Package

```yaml
apiVersion: v1
kind: Network
metadata: {name: cellular-wan}
spec:
  type: wan                # vehicle-external network (modem/cellular/Internet) managed by the QoS Manager
  uplink: wwan0            # modem-side interface
  subnet: 10.200.0.0/24    # WAN IP range assigned to Models
  gateway: 10.200.0.1
  budgetMbps: 100          # Downlink budget (Internet -> Model)
  uplinkMbps: 20           # Uplink budget (Model -> Internet); required only for uplink QoS
---
apiVersion: v1
kind: Package
metadata: {name: map-download}
spec:
  pattern:
    - type: plain
  models:
    - name: map-download
      node: HPC
      resources: {volume: null, network: cellular-wan}   # references the type: wan Network
      wanQoS:
        level: Deadline
        targetBandwidthMbps: 80
        downloadTargetBytes: 500000000
```

- **Vehicle network (default):** every Model joins the Podman default network, which is the default interface for in-vehicle communication. The in-vehicle protocol is the OEM's choice, and WAN QoS never touches this path.
- **WAN (optional):** the bridge interface connected to the 5G/4G/Wi-Fi modem. only Models whose `resources.network` names a `type: wan` Network are attached to the WAN by the QoS Manager, which then routes the Model default route via the WAN gateway and **classifies traffic by the Model WAN IP**. No port is declared.
- Direction: the flat form (`level`, `targetBandwidthMbps`, `downloadTargetBytes`) is Downlink. To control Uplink, declare sections with one shared level:
  ```yaml
  wanQoS:
    level: Deadline
    downlink: {targetBandwidthMbps: 80, downloadTargetBytes: 500000000}
    uplink: {targetBandwidthMbps: 20, uploadTargetBytes: 500000000}
  ```
  Downlink is shaped on the WAN bridge (destination = Model WAN IP). Uplink is shaped on the `uplink` interface; because the modem path applies source NAT, packets are classified before NAT with iptables `CLASSIFY` (source = Model WAN IP).
- `wanQoS` sets the level and bandwidth inside the WAN; when omitted the Model is registered as BestEffort. Non-WAN Networks (e.g. legacy `dummy`) keep the existing path without QoS.
- QoS is a deployment property, so Model YAML is unchanged and no QoS Policy document or Package policy reference is created.
- `targetBandwidthMbps: 80` caps demand and does not reserve 80 Mbps. `downloadTargetBytes` is the 500-MB completion goal.

- `minBandwidthMbps`: optional within-level reservation, default 0; lower-level minima without preemption of higher-level demand
- `targetBandwidthMbps`: optional approved demand ceiling; unknown demand without a ceiling: saturated demand
- Omitted `qos`: **allocated at the BestEffort level**; omitting QoS never lowers a Model's priority
- `level`: one of Emergency, Realtime, Deadline, BestEffort; there is no separate `None` level

## Bandwidth Allocation

Think of the algorithm as satisfying higher levels first and passing the remainder
down. With 20 Mbps available, Emergency demand of 7 Mbps receives a 7-Mbps target
and Realtime demand of 15 Mbps receives 13 Mbps. Lower-level minima cannot take
capacity ahead of these requests.

- Processing order: **Emergency → Realtime → Deadline → BestEffort**; higher-level demand satisfied before allocation to the next level
- Priority meaning: order of bandwidth allocation under contention, not fixed percentages or automatic packet-latency guarantees

| Level | Allocation rule |
|---|---|
| Emergency | First access to capacity, up to demand |
| Realtime | Remaining capacity after Emergency |
| Deadline | **Load balancing**: only the rate required to meet the deadline ahead of BestEffort; acceleration only from capacity left after all other Model demand |
| BestEffort | Remaining capacity after higher-level demand, including Models with omitted `qos` |

- Emergency / Realtime: demand capped by offered/approved ceiling; zero lower-level targets possible when higher-level demand consumes the budget
- Deadline: remaining bytes / remaining time followed by delivery-efficiency correction; no unconditional request for the entire 80-Mbps ceiling; compensating demand ahead of BestEffort, additional acceleration only from otherwise unused capacity
- BestEffort: residual-capacity use rather than fixed reservation; temporary reduction during Deadline catch-up, capacity return as compensated demand decreases or download completes
- Same-level allocation: declared minima first, remaining capacity proportional to remaining demand; proportional minimum reduction under shortage; no lower-level minimum ahead of higher-level demand
- Same-level example without minima: demands 10/30 Mbps and 20-Mbps available capacity → allocations 5/15 Mbps
- Omitted QoS: BestEffort allocation rank. Traffic not registered with the QoS Manager uses the kernel capacity left after registered flows (not a 1 kbit/s block)

### Deadline Is a Load-Balancing Priority, Not an Urgent One

Deadline is often misread as "served first like Emergency". The intent is the opposite.

- **Purpose:** while a large download (for example a 500-MB map) is received, **protect
  as much as possible the bandwidth of other Models** already being served on the current
  wireless link (location, video call, video streaming).
- **Method:** instead of taking all available capacity, receive only the **required rate**
  `remaining bytes ÷ remaining time`, spreading the download load over the time until the deadline.
- **As wireless bandwidth changes:** when it drops, Emergency and Realtime are kept first
  and Deadline receives what remains. When it rises and capacity is left after every Model's
  demand, Deadline uses only that surplus to get ahead, reducing the rate it will need if the
  link degrades later.
- **Relation to BestEffort:** only the rate needed to meet the deadline is served ahead of
  BestEffort. Acceleration beyond it never reduces other Models' demand, including BestEffort.
- **Difference from Emergency:** Emergency receives its whole demand first; Deadline receives
  only its required rate. An 80-Mbps `targetBandwidthMbps` is never taken up front.

For example, at 40 Mbps an Emergency-like Deadline would take all remaining 18 Mbps and leave
video streaming at 0. The load-balancing Deadline takes the required 16 Mbps and leaves 2 Mbps
for video streaming (the 40-Mbps row below).

- Example inputs: Emergency=7, Realtime=15, BestEffort=30 Mbps; Deadline remaining=500 MB, time=250 s, ceiling=80 Mbps
- Example feedback assumption: delivery efficiency 1.0; compensated Deadline demand equal to required rate
- Deadline required rate: `remainingBytes × 8 / max(secondsLeft, 0.5) / 1000000` = 16 Mbps
- Table values: payload allocation targets; idle-capacity-only packet headroom up to 6%, separate `kernelRateMbps` / `overheadAllowanceMbps`

| Wireless bandwidth (Mbps) | Emergency | Realtime | Deadline | BestEffort |
|---:|---:|---:|---:|---:|
| 60 | 7 | 15 | 16 | 22 |
| 40 | 7 | 15 | 16 | 2 |
| 30 | 7 | 15 | 8 | 0 |
| 20 | 7 | 13 | 0 | 0 |

- 40-Mbps row: Emergency 7 + Realtime 15 → remaining 18; Deadline 16 → BestEffort 2 Mbps
- Same row at delivery efficiency 0.8: compensated Deadline demand 20 Mbps; actual allocation limited to remaining 18 Mbps; BestEffort 0 Mbps; current-plan deadline risk

The 16-Mbps Deadline target comes from sending 500 MB in 250 seconds. An 80-Mbps
ceiling therefore does not mean requesting the entire ceiling on every cycle.
Delivery losses can increase compensated demand, but not ahead of Emergency or
Realtime. Extra acceleration is allowed only after other Models' demand is
met. A completed download releases its demand.

Zero in this table means a payload target, not a strict traffic block: kernel
maintenance floors can still permit small transfers. These are explanatory
calculations, not measured performance or completion guarantees.

## Usage Notes

Deadline adjusts bandwidth toward a completion deadline, but **completion by the deadline is not guaranteed**.
A zero allocation retains a TCP maintenance floor rather than blocking all traffic.
The current implementation classifies flows by the Model IPv4 WAN IP on one node-local WAN Network. Change QoS
declarations by terminating and relaunching the Model. Throughput, latency, deadline
compliance and safety certification are not guaranteed.

## Further Reading

- Simulator walkthrough (separate follow-up PR): installation, running the example and reading its dashboard.

## Deployment Considerations

### Limitation

QoS currently supports node-local operation only. Master-to-Slave QoS registration
and automatic provisioning of Slave network interfaces/settings are not implemented;
each node requires prior network configuration. Multi-node QoS integration is planned
for the next version.

### Supported Environment

| Item | Requirement |
|---|---|
| iproute2 | 5.5 or later; `tc -j qdisc show` must report numeric TBF `rate` values (verify with `tc -V`) |
| Kernel (QoS Manager) | `CONFIG_NET_SCH_PRIO`, `CONFIG_NET_SCH_TBF`, `CONFIG_NET_CLS_U32`, `CONFIG_NET_CLS_MATCHALL`; Uplink also needs `CONFIG_NETFILTER_XT_TARGET_CLASSIFY` and `iptables` |
| Kernel (QoSNetworkSimulator only) | `CONFIG_NET_SCH_NETEM`; `CONFIG_TCP_CONG_BBR` when BBR is selected |
| IP version | IPv4 only; IPv6 traffic on the QoS interface is not classified |

With older iproute2, the TBF rate readback fails and every QoS registration is rejected.

### Separate the Simulator from the Service

The Web, SimulatorControl, wireless Simulator and comparison workers demonstrate QoS;
they are **not required production components**. Deploy the QoS-enabled Pullpiri
common modules, ActionController and NodeAgent, the separate `qos-network-manager`
process, actual workload Models and a trusted observation reporter instead.

The current QoS RPC supports loopback only. ActionController's QoS client and the
reporter must reach the Manager through a shared host-local loopback arrangement.
Containers have different `127.0.0.1` endpoints unless they share the appropriate
network namespace. Do not assume authenticated remote-node transport or automatic
multi-node QoS routing is implemented.

### WAN Network and QoS Manager Deployment

- Deploy the WAN definition (uplink, subnet, budget) as `kind: Network` (`type: wan`); no separate operator file is used.
- The QoS Manager creates the WAN Podman network, attaches Models, and applies per-IP PRIO/TBF on the host WAN bridge. It re-checks attachments and IPs every 2 s so restarts that change IPs are followed.
- Shaping applies to traffic the host **routes into the WAN bridge**. Prepare the path and firewall (FORWARD accept) so packets from the modem (uplink) are routed by the host into the WAN bridge.
- The QoS Manager pod includes a restricted Podman gateway (`qos-podman-gateway`). It allows only container/network inspection and network create/connect/disconnect; container create/start/delete are rejected. Only NodeAgent creates workloads.

```ini
# qos-network-manager (uses only the gateway socket; --pid=host to enter Model network namespaces)
PULLPIRI_QOS_NODE=vehicle-node-01
PULLPIRI_QOS_LISTEN=127.0.0.1:50093
PULLPIRI_QOS_PODMAN_SOCKET=/run/pullpiri-qos/gateway/podman.sock
# qos-podman-gateway (the Podman socket is mounted only here)
PULLPIRI_QOS_GATEWAY_SOCKET=/run/pullpiri-qos/gateway/podman.sock
# ActionController / observation reporter
PULLPIRI_QOS_ENDPOINT=http://127.0.0.1:50093
```

**Internet exit of the vehicle network (recommendation)**

The vehicle network (Podman default network) keeps a NAT path to the Internet, so Models without a WAN declaration can reach the Internet without QoS. In production, blocking traffic from the default network toward the modem with the node firewall is recommended.

### Supply Real Observations and Capacity

Replace simulator CONFIG and the simulated clock with actual offered demand, cumulative
received bytes and remaining business time. Deadline needs an approved download
target and a valid `secondsLeft` for the real completion requirement. Provide a
node-local reporter independent of the Web and refresh complete
`ReportObservations` batches covering registered Models.

If `PULLPIRI_QOS_CAPACITY_FILE` is configured, a trusted external provider must
refresh `capacityMbps` (Downlink), `uplinkCapacityMbps` (Uplink; falls back to `capacityMbps`) and `observedUnixMs`. Without it, the Manager uses the JSON
budget; it does not measure wireless capacity automatically. Observations older
than five seconds are rejected and values are capped by the budget. The kernel
plan retains a positive minimum budget, so capacity zero is not a complete block.
Link-disconnection handling and vehicle-signal validation belong to the deployment.

### Validate Before Deployment

- One WAN Network and at most 15 attached Models are supported per Manager; IPv6 and multiple WANs per Model are not supported. Do not assume multi-interface management.
- Verify workload readiness, actual packet paths, classifiers, kernel readback and receiver counters together. `verified` alone is not throughput evidence.
- Exercise rollback after registration failure, queue cleanup on termination and Model re-registration after Manager restart. Persistent registration replay is not provided.
- Monitor observation loss, link degradation, process failures and network conflicts. Define recovery procedures and assess whether retaining the last configuration on stale observations is safe for the actual service.
- Authenticated remote control, throughput/latency guarantees and safety certification are not provided. **Completion by the Deadline is not guaranteed.** Do not treat the simulator deployment as a validated production design.

### Downlink and Uplink together
A Model has one `level`; bandwidth is declared per direction. Each declared direction is registered separately and shaped independently.

| | Downlink (Internet -> Model) | Uplink (Model -> Internet) |
|---|---|---|
| Shaped on | WAN bridge, queue `7a:` | modem `uplink` interface, queue `7b:` |
| Classified by | destination IP = Model WAN IP | source IP = Model WAN IP (iptables `CLASSIFY`, before NAT) |
| Budget | Network `budgetMbps` / `capacityMbps` | Network `uplinkMbps` / `uplinkCapacityMbps` |
| Competes with | Models declaring Downlink | Models declaring Uplink |
| Deadline goal | `downloadTargetBytes` | `uploadTargetBytes` |

The Model keeps one WAN attachment and IP for both directions, and `terminate` releases both. If one direction fails to register, the other is released and the workload is rolled back.

```yaml
kind: Network
metadata: {name: cellular-wan}
spec: {type: wan, uplink: wwan0, subnet: 10.200.0.0/24, gateway: 10.200.0.1, budgetMbps: 100, uplinkMbps: 20}
---
kind: Package
spec:
  models:
    - name: videophone            # both directions
      node: HPC
      resources: {volume: null, network: cellular-wan}
      wanQoS: {level: Realtime, downlink: {targetBandwidthMbps: 15}, uplink: {targetBandwidthMbps: 5}}
    - name: map-and-log           # Deadline in both directions
      node: HPC
      resources: {volume: null, network: cellular-wan}
      wanQoS:
        level: Deadline
        downlink: {targetBandwidthMbps: 80, downloadTargetBytes: 500000000}
        uplink: {targetBandwidthMbps: 10, uploadTargetBytes: 200000000}
    - name: emergency-event       # Uplink only
      node: HPC
      resources: {volume: null, network: cellular-wan}
      wanQoS: {level: Emergency, uplink: {targetBandwidthMbps: 3}}
    - name: video-stream          # legacy flat form = Downlink only
      node: HPC
      resources: {volume: null, network: cellular-wan}
      wanQoS: {level: BestEffort, targetBandwidthMbps: 30}
```
- The level is shared by both directions; a different level per direction is not supported.
- Rejected: mixing the flat form with `downlink`/`uplink`; `downloadTargetBytes` under `uplink` (or `uploadTargetBytes` under `downlink`); `uplink` without `uplinkMbps` on the Network; Deadline without a target size.
- Omitting `wanQoS` registers Downlink BestEffort only.
- Deadline in both directions needs observation reports per direction.

### Limitations
- **Downlink is shaped on the WAN bridge, behind the real bottleneck**, so it relies on TCP congestion control to slow senders. Set `budgetMbps` at or below the real link rate.
- **Uplink** uses `uplinkMbps`/`uplinkCapacityMbps` only (no Downlink fallback). 5% of the Uplink budget (min 1 Mbps) is kept for unclassified traffic such as host DNS/NTP and TCP ACKs of Downlink flows.
- A modem interface that already has a root queue is rejected unless `PULLPIRI_QOS_REPLACE_ROOT_QDISC=true` is set for the QoS Manager.
- Host `iptables` must use the same backend (nft/legacy) as the QoS Manager image (iptables 1.8.x nft).
- Podman API v4 libpod is assumed (CNI). Netavark-based hosts are not verified.
