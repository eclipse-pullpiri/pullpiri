<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
SPDX-License-Identifier: Apache-2.0
-->

# Network QoS

- [한국어](network-qos_KO.md)

## Overview

When Models share a link whose capacity drops, not all requests can be met.
Network QoS reads Model priorities and download deadlines, chooses allocation
targets, and applies per-flow limits through the Linux kernel. These are control
targets, not guarantees of actual throughput or packet latency.

<!-- TODO: add the example link once the separate example repository exists. -->

## How It Works

- Model / Package → ActionController QoS validation → workload launch → `RegisterModel` → node-local QoS Manager
- Model observations → `ReportObservations` → required-rate calculation → allocation → Linux HTB / per-Model fq_codel on the WAN bridge, Model WAN IP eBPF classifier
- Termination → `RemoveModel` → flow removal; final registration removal → root cleanup
- External responsibilities: existing network topology, offered-load/progress reporting, optional capacity provider

The Model declares requirements; ActionController owns registration and
removal around workload lifecycle. An external reporter supplies offered demand,
received bytes and remaining time. QoS Manager calculates targets within the
the link capacity observed over the last second and applies kernel settings.

## Configuration

### Network (networkType: wan) and Package

```yaml
apiVersion: v1
kind: Network
metadata: {name: map-download-net}   # one Network per Model: the QoS is declared on it
spec:
  networkType: wan         # vehicle-external network (modem/cellular/Internet) managed by the QoS Manager
  wanIf: wwan0            # modem-side interface
  wanQoS:
    level: Deadline
    targetBandwidthMbps: 80
    downloadTargetBytes: 500000000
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
      resources:
        volume: null
        network: map-download-net   # unchanged string: the name of the kind: Network above
```

- **Vehicle network (default):** every Model joins the Podman default network, which is the default interface for in-vehicle communication. The in-vehicle protocol is the OEM's choice, and WAN QoS never touches this path.
- **WAN (optional):** the bridge interface connected to the 5G/4G/Wi-Fi modem. only Models whose `resources.network` names a `networkType: wan` Network are attached to the WAN by the QoS Manager, which then routes the Model default route via the WAN gateway and **classifies traffic by the Model WAN IP**.
- Direction: the flat form (`level`, `targetBandwidthMbps`, `downloadTargetBytes`) is Downlink. To control Uplink, declare sections with one shared level:
  ```yaml
  spec:                       # of the kind: Network
    networkType: wan
    wanIf: wwan0
    wanQoS:
      level: Deadline
      downlink: {targetBandwidthMbps: 80, downloadTargetBytes: 500000000}
      uplink: {targetBandwidthMbps: 20, uploadTargetBytes: 500000000}
  ```
  Downlink is shaped on the WAN bridge (destination = Model WAN IP). Uplink is shaped on the `wanIf` interface; because the modem path applies source NAT, packets are classified before NAT by eBPF programs (source = Model WAN IP; an ingress program marks the packet and the modem egress program selects the HTB class).
- `wanQoS` is declared on the `kind: Network` that the Model references through `resources.network`, so the workload (Model) and the resource it uses stay separate and `resources.network` remains the plain name string it always was. `wanQoS` sets the level and bandwidth inside the WAN; when omitted the Model is registered as BestEffort. `networkType: wan` marks a WAN Network; `wanQoS` on a Network without it is rejected. Non-WAN Networks (e.g. `dummy`) keep the existing path without QoS.
- The WAN link is identified by `wanIf` (the modem-side interface), not by the Network name. Because the level differs per Model, each Model references its own Network; Networks with the same `wanIf` share one Podman network (`pullpiri-wan-<wanIf>`). Podman picks a free subnet for that network and the QoS Manager reads the gateway back. A node accepts one `wanIf`, so Networks with a different `wanIf` are rejected. When the vehicle has several links (for example Wi-Fi and 5G), the deployment bundles them behind one interface, such as a bridge, and names that interface as `wanIf`; the QoS Manager only sees that one interface.
- QoS is a deployment property, so Model YAML is unchanged.
- `minBandwidthMbps`: optional within-level reservation, default 0; lower-level minima without preemption of higher-level demand
- `targetBandwidthMbps`: optional approved demand ceiling, not a reservation (e.g. `80` caps demand and does not reserve 80 Mbps); unknown demand without a ceiling: saturated demand
- `downloadTargetBytes`: completion goal size (e.g. 500 MB)
- Omitted `qos`: **allocated at the BestEffort level**; omitting QoS never lowers a Model's priority
- `level`: one of Emergency, Realtime, Deadline, BestEffort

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

Zero in this table means a payload target, not a strict traffic block: a class without
allocation keeps an HTB rate of up to 8 KB/s (64 kbit/s; less on a very small budget, see "Preempted floor") so small transfers can continue. These are
explanatory calculations, not measured performance or completion guarantees.

## Usage Notes

Deadline adjusts bandwidth toward a completion deadline, but **completion by the deadline is not guaranteed**.
A zero allocation retains a TCP maintenance floor of up to 8 KB/s (64 kbit/s) per class rather than blocking all traffic.
The floor is not a guarantee; it only keeps a preempted TCP flow alive (see "Preempted floor" below).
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
| Kernel (QoS Manager) | `CONFIG_NET_SCH_HTB`, `CONFIG_NET_SCH_FQ_CODEL` |
| eBPF classifier (default) | `CONFIG_BPF_SYSCALL`, `CAP_BPF` and `CAP_NET_ADMIN`; kernel 6.6 or later attaches through TCX, and the `cls_bpf` fallback for older kernels also needs `CONFIG_NET_SCH_INGRESS` (clsact) and `CONFIG_NET_CLS_BPF`; the image must be built with nightly and `bpf-linker` (`containers/Dockerfile` does) |
| Fallback (no eBPF) | iproute2 5.5 or later, `CONFIG_NET_CLS_U32`, `CONFIG_NET_CLS_MATCHALL`; Uplink also needs `CONFIG_NETFILTER_XT_TARGET_CLASSIFY` and `iptables` |
| Kernel (QoSNetworkSimulator only) | `CONFIG_NET_SCH_NETEM`; `CONFIG_TCP_CONG_BBR` when BBR is selected |
| IP version | IPv4 only; IPv6 traffic on the QoS interface is not classified |

The eBPF classifier is used automatically when it is built into the image and BPF is permitted; otherwise, or with `PULLPIRI_QOS_CLASSIFIER=cli`, the manager falls back to `tc filter` and iptables. The mode in use is reported as `classifier` / `classifierAttach` (`tcx`, `cls_bpf` or `cli`) in the QoS state. With the fallback and an older iproute2, classifier setup fails and every QoS registration is rejected.

### Kernel Control Cost

The QoS Manager no longer starts `tc`, `iptables` or `nsenter` processes while it runs. Measured on one machine (Xeon w7-3445, kernel 6.8.2-rt11, one run per item, 4 Models, mean of 100 runs for the control path; packet path on a dummy device, median of 7 runs of 300k packets):

| Control path (one observation cycle) | CLI | rtnetlink / eBPF | Ratio |
|---|---|---|---|
| Read qdiscs | 1327.7 us | 30.8 us | 1/43 |
| Read Uplink rules (`iptables -S` vs. map read-back) | 952.9 us | 20.6 us | 1/46 |
| Apply and verify Downlink classifiers (4 Models) | 7925.6 us | 26.7 us | 1/297 |
| Apply and verify Uplink classifiers (4 Models) | 8389.7 us | 32.0 us | 1/262 |

| Packet path (added cost per packet, 15 Models) | u32 filters | eBPF |
|---|---|---|
| Destination of the last Model | +164.7 ns | +29.7 ns |
| Destination without a Model | +186.1 ns | +63.8 ns |

u32 filters are walked in order, so their cost grows with the number of Models; the eBPF program does one map lookup (about 51 ns per run in the kernel, independent of the number of Models). With 4 Models the difference is inside the measurement noise. Results depend on hardware and kernel; measure on the target device.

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

- Deploy the WAN definition (`wanIf`) as `kind: Network` (`networkType: wan`); no separate operator file is used.
- The QoS Manager creates the WAN Podman network, attaches Models, and applies per-IP HTB classes with fq_codel on the host WAN bridge. It re-checks attachments and IPs every 2 s so restarts that change IPs are followed.
- Shaping applies to traffic the host **routes into the WAN bridge**. Prepare the path and firewall (FORWARD accept) so packets from the modem (uplink) are routed by the host into the WAN bridge.
- The QoS Manager talks to Podman only through an allow list (`podman_guard.rs`) that every request must pass: container/network inspection and network create/connect/disconnect. Container create/start/delete are refused, so only NodeAgent creates workloads. The allow list is enforced in code inside the Manager process, which therefore needs the Podman socket.

```ini
# qos-network-manager (--pid=host to enter Model network namespaces, Podman socket mounted;
# CAP_BPF is added by the install script only if the image contains the eBPF classifiers)
PULLPIRI_QOS_NODE=vehicle-node-01
PULLPIRI_QOS_LISTEN=127.0.0.1:50093
PULLPIRI_QOS_PODMAN_SOCKET=/run/podman/podman.sock
# ActionController / observation reporter
PULLPIRI_QOS_ENDPOINT=http://127.0.0.1:50093
```

**Internet exit of the vehicle network (recommendation)**

The vehicle network (Podman default network) keeps a NAT path to the Internet, so Models without a WAN declaration can reach the Internet without QoS. In production, blocking traffic from the default network toward the modem with the node firewall is recommended.

### Supply Real Observations and Capacity

Replace simulator CONFIG and the simulated clock with actual offered demand, cumulative
received bytes and remaining business time. Deadline needs an approved download
target and a valid `secondsLeft` for the real completion requirement. Provide a
node-local reporter independent of the Web and refresh
`ReportObservations` batches covering every Deadline Model. Other Models may be omitted: an omitted Model gets no offered-demand adjustment, and its demand is the `targetBandwidthMbps` declared in `wanQoS` on the `kind: Network` (unknown, treated as saturated, if none was declared); the 5 s observation expiry applies only while a Deadline Model is registered.

The wireless link capacity is expected to be estimated and reported by the 4G/5G modem: from the RI, DL/UL MCS, the allocated PRBs
and the BLER it derives the maximum link capacity per direction (Downlink/Uplink) and reports it every second.
When several links are bundled behind the `wanIf` interface, the report is the total capacity of all bundled links per direction.
Estimating and reporting it is the deployment's responsibility; this guide only defines the report format. A trusted
provider writes the file named by `PULLPIRI_QOS_CAPACITY_FILE` with `downlinkCapacityMbps`,
`uplinkCapacityMbps` (no Downlink fallback) and `observedUnixMs`; see the report format below.
The budget of each direction (CurrentBudgetMbps) is the link capacity reported over the last second.
Without the provider, registration is rejected. If the report stops for more than ten seconds the link is treated as
out of service, and registration and reallocation are rejected.
Per-Model `minBandwidthMbps` is a lower bound inside the observed capacity, not an addition to it.
The kernel plan retains a positive minimum budget, so capacity zero is not a complete block.
Link-disconnection handling and vehicle-signal validation belong to the deployment.

### Link capacity report format

The provider writes one JSON object to the file named by `PULLPIRI_QOS_CAPACITY_FILE` and rewrites it every second:

```json
{"downlinkCapacityMbps": 85, "uplinkCapacityMbps": 30, "observedUnixMs": 1796700000000}
```

| Key | Type and range | Meaning |
|---|---|---|
| `downlinkCapacityMbps` | integer, 0..10000 | Maximum Downlink capacity (Internet -> Model) of the `wanIf` interface in Mbps; the Downlink budget |
| `uplinkCapacityMbps` | integer, 0..10000 | Maximum Uplink capacity (Model -> Internet) in Mbps; the Uplink budget. Never derived from the Downlink value |
| `observedUnixMs` | integer, Unix time in milliseconds | When the values were measured |

- Each direction reads only its own key. A direction without registered Models does not need its key.
- A missing key, a non-integer or a value above 10000 is rejected (`Missing or invalid <key>`).
- A report older than 10 seconds, or more than 1 second in the future, is rejected as out of service (`Stale capacity observation`).
- A capacity of 0 is applied as a 1 Mbps budget, not as a complete block.
- The Manager reads the whole file each time. Write it atomically (write a temporary file in the same directory, then `rename` it) so the Manager never reads a half-written file; this is a recommendation, the Manager does not enforce it.
- Container install: the install script mounts the host directory `/run/pullpiri-qos/network` as `/observations` (read-only) and sets `PULLPIRI_QOS_CAPACITY_FILE=/observations/capacity.json`, so the provider writes `/run/pullpiri-qos/network/capacity.json` on the host.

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
| Shaped on | WAN bridge, queue `7a:` | modem `wanIf` interface, queue `7b:` |
| Classified by | destination IP = Model WAN IP (eBPF) | source IP = Model WAN IP (eBPF, before NAT) |
| Budget | reported `downlinkCapacityMbps` | reported `uplinkCapacityMbps` |
| Competes with | Models declaring Downlink | Models declaring Uplink |
| Deadline goal | `downloadTargetBytes` | `uploadTargetBytes` |

The Model keeps one WAN attachment and IP for both directions, and `terminate` releases both. If one direction fails to register, the other is released and the workload is rolled back.

```yaml
kind: Network
metadata: {name: videophone-net}
spec: {networkType: wan, wanIf: wwan0,
       wanQoS: {level: Realtime, downlink: {targetBandwidthMbps: 15}, uplink: {targetBandwidthMbps: 5}}}   # both directions
---
kind: Network
metadata: {name: map-and-log-net}
spec:
  networkType: wan
  wanIf: wwan0
  wanQoS:                         # Deadline in both directions
    level: Deadline
    downlink: {targetBandwidthMbps: 80, downloadTargetBytes: 500000000}
    uplink: {targetBandwidthMbps: 10, uploadTargetBytes: 200000000}
---
kind: Network
metadata: {name: emergency-event-net}
spec: {networkType: wan, wanIf: wwan0,
       wanQoS: {level: Emergency, uplink: {targetBandwidthMbps: 3}}}                                     # Uplink only
---
kind: Network
metadata: {name: video-stream-net}
spec: {networkType: wan, wanIf: wwan0,
       wanQoS: {level: BestEffort, targetBandwidthMbps: 30}}                                             # default form = Downlink only
---
kind: Package
spec:
  models:
    - {name: videophone, node: HPC, resources: {volume: null, network: videophone-net}}
    - {name: map-and-log, node: HPC, resources: {volume: null, network: map-and-log-net}}
    - {name: emergency-event, node: HPC, resources: {volume: null, network: emergency-event-net}}
    - {name: video-stream, node: HPC, resources: {volume: null, network: video-stream-net}}
```
- The level is shared by both directions; a different level per direction is not supported.
- Rejected: mixing the flat form with `downlink`/`uplink`; `downloadTargetBytes` under `uplink` (or `uploadTargetBytes` under `downlink`); Deadline without a target size.
- Omitting `wanQoS` registers Downlink BestEffort only.
- Deadline in both directions needs observation reports per direction.

### Limitations
- **Downlink is shaped on the WAN bridge, behind the real bottleneck**, so it relies on TCP congestion control to slow senders. The observed capacity must not exceed the real link rate.
- **Uplink** uses `uplinkCapacityMbps` only (no Downlink fallback). 5% of the Uplink budget (min 1 Mbps) is kept for unclassified traffic such as host DNS/NTP and TCP ACKs of Downlink flows.
- **One `wanIf` per node.** Several links must be bundled by the deployment (for example a bridge). How a flow is spread over the bundled links is outside the QoS Manager, and if the links differ a lot in speed the level order can be disturbed inside the bundle. Queues on a bridge or bonded device have not been verified on real hardware: the demo uses a single veth as `wanIf`.
- A modem interface that already has a root queue is rejected unless `PULLPIRI_QOS_REPLACE_ROOT_QDISC=true` is set for the QoS Manager.
- Only in the fallback (no eBPF classifier): host `iptables` must use the same backend (nft/legacy) as the QoS Manager image (iptables 1.8.x nft).
- The eBPF classifier handles Ethernet + IPv4 only; other packets fall to the default class.
- Podman API v4 libpod is assumed (CNI). Netavark-based hosts are not verified.

## Adaptive borrowing

HTB lets a class borrow capacity that other classes leave unused, up to its `ceil`. On Downlink the HTB queue sits behind
the real bottleneck: when a higher class slows down because of radio loss, HTB cannot tell that from idleness. The
`ceil` of each Model class is therefore set dynamically by the QoS Manager (`borrowing.rs`) instead of being left open.

- Only guaranteed capacity that other classes leave unused for a hold time is lent, minus a safety margin, in QoS level order.
- A guaranteed class that reaches its rate, is backlogged or drops lends nothing until the hold time has passed again.
- Lending grows one step per interval. It is withdrawn at once when a higher class is busy again (instantaneous usage of at
  least 70 % of its rate) or drops packets: every lower class then returns to `ceil = rate`.
- A capacity drop of 35 % or more (for example 5G to 4G) restarts every class at `ceil = rate`. A smaller drop (for example
  5G 97 to 80 Mbit) keeps the hold times, scales the ceilings down and trims the total lent capacity to the scaled pool at once.
- On Downlink a class lends only while its usage stays at or below 15 % of its rate (it keeps lending up to 25 %), because
  a slow but not idle class may be backing off after radio loss. Uplink does not apply this limit.
- Before any class has carried traffic (start barrier) nothing is lent.
- Policy caps: the declared `targetBandwidthMbps` plus 6 % packet overhead (the kernel rate counts headers), or the whole budget
  without a target. Deadline may borrow only the rate its deadline needs (`control_mbps` + 6 %) and keeps just its floor once complete.
- The signals are the kernel class counters (bytes, backlog, drops); application observations are not required. The
  controller state follows the Model, not the class slot, and a ceiling counts as applied only after the kernel read back
  the new value. Only the changed classes are written (in place); a failure falls back to the full plan.
- The flow snapshot also reports `lended` and `borrowed` (HTB `tc_htb_xstats`).

### Preempted floor

A class without allocation (Deadline or BestEffort when capacity is short) is not blocked: its HTB rate is at most 8 KB/s
(64 kbit/s, `PREEMPTED_FLOOR_KBIT`). At the former 1 KB/s one full-size segment needed about 1.5 s. In the simulator, a
TCP BBR Deadline flow that stayed there for about 18 s (4G at the start) stayed near 0 Mbit after capacity returned in some
runs (see Measurements). The floor is not a guarantee and is not lent. Whether a class is guaranteed does not depend on its
kernel rate: the Manager passes `guaranteed = allocated_mbps > 0` per class, so a protected class that a tight budget trims
down to the floor rate is still protected.

**Dynamic floor.** A fixed 64 kbit/s floor per class would let many preempted classes take most of a small budget (15
classes use 960 kbit/s of a 1 Mbit budget and left an Emergency class about 103 kbit/s). The floor is therefore reduced:
the per-class floor is `budget x 10 % / number of preempted classes`, limited to 1 KB/s (8 kbit/s,
`PREEMPTED_FLOOR_MIN_KBIT`) .. 8 KB/s (64 kbit/s). **The 10 % is a target, not a hard limit:** the 1 KB/s minimum takes
precedence, so with many preempted classes on a very small budget the floors together exceed it (14 classes on 1 Mbit:
112 kbit/s = 11.2 %, 15 classes: 12.0 %). The floor reaches 8 KB/s from a budget of 2.56 Mbit with 4 preempted classes
(6.4 Mbit with 10), so the default simulator scenario (8 Mbit budget, two preempted classes) is unchanged.
When the budget is still saturated, the floors are paid for by the lowest QoS level first, and within one level in
proportion to what each class can still give up. The order no longer depends on the Model names.
The contract is: a preempted class keeps enough rate for a TCP flow to send and recover, and a higher level may still
lose a small part of its allocation on a saturated budget; it is not guaranteed untouched. With a 1 Mbit budget, one
Emergency class allocated 1 Mbit and 14 preempted classes, Emergency keeps 887 kbit/s (computed in a unit test, not
measured with traffic).

The controller state follows the same transaction rule as the kernel: a new plan is computed on a staged copy of the
controller and becomes active only after the kernel read back every class. A rejected plan (for example a failed
registration) is discarded and leaves the active controller unchanged. This protects the controller state only: classes
or classifiers that were already written to the kernel before the failure are not rolled back; the next apply repairs them.

| | Downlink | Uplink |
|---|---:|---:|
| Hold time | 5 s | 1 s |
| Safety margin | 10 % of the budget | 2 % |
| Step per 250 ms | 2.5 % | 10 % |

These values and the thresholds above (35 % capacity drop, 70 % fast reclaim, 15 / 25 % Downlink idle limit, 75 % headroom
before the next step) are initial estimates, not tuned by measurement. The state is reported as `borrowing` (`state`, `poolKbit`,
`borrowedKbit`) in the policy; the former `workConserving` field no longer exists.

## Measurements (draft)

### Server run through the simulator (single run each)

Wireless capacity 30 Mbit, PER 0 %, Emergency 7, Realtime 15, BestEffort 30 requested (guaranteed 7 / 15 / 7-8).
The Emergency sender was paused for about 35 s and then resumed; class counters were read every second.

| | Downlink | Uplink |
|---|---:|---:|
| All active: Emergency / Realtime / BestEffort (Mbit) | 7.0 / 14.7 / 7.9 | 7.0 / 14.7 / 6.9 |
| All active: total | 29.6 | 28.6 |
| Emergency idle: Emergency / Realtime / BestEffort | 0.0 / 15.7 / 11.0 | 0.0 / 15.6 / 12.3 |
| Emergency idle: total | 26.7 | 27.9 |
| Lent capacity (pool limit) | 4.15 (4.0) Mbit | 6.4 (6.4) Mbit |
| First lending after Emergency went idle | 4 s | 1 s |
| Emergency back to 6.3 Mbit and lending returned to 0 | 1 s | 1 s |

The 1 s values are the sampling resolution. Realtime never exceeded its policy cap (15.9 Mbit).
The remaining idle capacity is the safety margin, not a limit of the kernel.

### PER 0 / 1 / 3 % through the simulator (Downlink)

One lab host, container image with the CLI fallback classifier. 75 s drive, wireless 4G (8 to 25 Mbit) and 5G (50 to 100 Mbit)
alternating 4G, 5G, 4G, 5G with 3 s changes. Emergency 7, Realtime 15 and BestEffort 30 are UDP (rate adaptation on);
Deadline is TCP with 125 MB. The Original branch runs the same workers without QoS. The capacity sequence differs between runs.

Deadline received MB of the QoS branch (125 MB requested), TCP BBR:

| PER | 1 KB/s floor, 2 runs | 8 KB/s floor, 3 runs |
|---|---|---|
| 0 % | 57.1, 0.2 | 122.3, 115.1, 123.0 |
| 1 % | 0.2, 125.0 | 125.0, 106.2, 119.9 |
| 3 % | 59.8, 125.0 | 119.6, 125.0, 92.6 |

With TCP CUBIC and the 1 KB/s floor (2 runs each) Deadline received 120.8 / 120.7, 51.8 / 54.5 and 25.9 / 29.7 MB for 0 / 1 / 3 %.
In the BBR runs that stalled, the QoS Manager had given Deadline tens of Mbit of ceiling after the 4G phase, but the flow
carried almost nothing; the 8 KB/s floor did not reproduce this in 9 runs. A second lab host reported the same stall at 3 %
PER and its recovery with the 8 KB/s floor, including a fixed 4G 15 / 5G 80 Mbit run and Uplink runs. This is not proof:
the runs are few, the capacity sequence is random, and the TCP state (congestion window, retransmission timer) of the
stalled flows was not recorded.

Other classes (same 9 runs): Emergency received more than Original in every run, Realtime in 8 of 9. VideoStream (BestEffort)
received less than Original in every run (about 72 to 74 % less in all three runs at 3 % PER); this is intended preemption, but its size at
3 % PER is large. Deadline completed (125 MB) in only 2 of the 9 runs with the 8 KB/s floor, so **completion is not guaranteed**.

Controlled run (fixed 4G 15 Mbit for the first 18 s, then fixed 5G 80 Mbit, PER 3 %, 3 runs each; the 8 KB/s floor image also
differs from the 1 KB/s image in the guaranteed-class test, so the floor alone is not isolated). Deadline received (QoS, MB):

| TCP | 1 KB/s floor | 8 KB/s floor |
|---|---|---|
| BBR | 0.2, 0.2, 0.2 | 119.5, 119.6, 118.2 |
| CUBIC | 24.0, 27.0, 27.5 | 26.9, 27.3, 27.7 |

With BBR the 1 KB/s floor stalled in all three runs although 5G 80 Mbit was open twice; with the 8 KB/s floor Deadline passed 10 Mbit
within 10 s after the first 5G phase in all three runs. CUBIC is limited by 3 % PER itself and shows no difference.
The 8 KB/s floor is the chosen value.

### Static HTB on a veth pair (single run, before the adaptive controller)

`tc` and a UDP sender, 30 Mbit budget (Emergency 7, Realtime 15 offering 25, BestEffort 3 offering 10), classes selected
through `SO_PRIORITY` (not through the eBPF classifier), `ceil` left open. Emergency is idle in phase A and sends 7 Mbit in phase B.

| Item | PRIO + TBF (before) | HTB + fq_codel |
|---|---:|---:|
| Phase A total throughput | 17.39 Mbit | 28.94 Mbit |
| Phase B total throughput | 24.15 Mbit | 28.94 Mbit |
| Emergency class RTT, phase B (p50 / p99) | 147 / 251 ms | 1.2 / 1.6 ms |
| BestEffort class RTT (p50) | 1000 ms (all probes timed out) | 3.0 - 3.3 ms |

### Not verified

- The thresholds listed under Adaptive borrowing and the 8 KB/s floor were measured only with the simulator runs above
  (few runs per condition, random capacity sequence). A second lab host reported that on a 1 Mbit budget with 15 Models the 14
  preempted floors (896 kbit/s) leave an Emergency class only about 103 kbit/s (about 90 % less than allocated); with 4 to 8
  Models and 5 Mbit or more the effect was below about 11 %. This was not measured here. The dynamic floor (see Preempted floor)
  addresses it; it was checked by unit tests only. The simulator run (8 / 100 Mbit, 4 Models, PER 0 %) does not reach the range
  where the floor drops below 8 KB/s, so it shows no regression but does not exercise the dynamic floor.
- Below 8 KB/s the recovery of a preempted TCP flow is slower. In an isolated two-namespace test (HTB with an fq_codel leaf, a
  1 Mbit budget, a preempted TCP flow at the floor while a higher UDP flow saturated the budget for 10 s, then the ceiling opened
  to 900 kbit/s; receiver-side, 3 runs per condition) a flow at 1 KB/s needed 6 s to reach 300 kbit/s against 1 - 2 s at 8 KB/s,
  and its mean receive rate over the next 18 s was about 20 % lower (641 - 699 against 816 - 874 kbit/s). TCP BBR and CUBIC behaved
  alike, and every run recovered, so the BBR stall seen with the former 1 KB/s floor was not reproduced there. Whether a minimum
  above 1 KB/s is better was not decided.
- The simulator's own `container/Containerfile` builds the QoS Manager without nightly and `bpf-linker`, so it uses the
  fallback classifier; the product `containers/Dockerfile` builds the eBPF classifier. The eBPF classifier was checked with
  root kernel tests (not run in CI) and with three simulator runs (fixed 4G 15 / 5G 80 Mbit, PER 3 %, TCP BBR) of an image
  built with nightly and `bpf-linker`, which reported `ebpf-model-wan-ip` (TCX). CUBIC and other PER values were not run with eBPF.
- The Burst setting (1 / 5 / 10 ms) was not compared; the kernel RTT through the eBPF path was not measured.
- The cause of the BBR stall was not observed on this host. A second lab host recorded `ss -ti` of the stalled flows: with the
  1 KB/s floor the BBR pacing rate stayed at about 7.5 kbit/s for the rest of the run, with the 8 KB/s floor it left that state
  after about 8 s. That matches the explanation (the bandwidth-probing cycle takes about eight times longer at the lower floor),
  but it comes from few runs on another host.
