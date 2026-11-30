<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
SPDX-License-Identifier: Apache-2.0
-->

# Network QoS

> **Deadline · completion target:** bandwidth is adjusted toward a completion deadline. **Completion by the deadline is not guaranteed.**

- [한국어](network-qos_KO.md)

## Overview

When Models share a link whose capacity drops, not all requests can be met.
Network QoS reads Model priorities and download deadlines, chooses allocation
targets, and applies per-flow limits through the Linux kernel. These are control
targets, not guarantees of actual throughput or packet latency.

The [Simulator example](../../examples/QoSNetworkSimulator/README.md) compares
**four Model types**: emergency location, video call, video streaming and map
download. Enabling all four deploys 16 sender/receiver Models across Original and
Managed branches, plus one externally created wireless Simulator Pod. Four is the
example's Model-type count, not the product's maximum supported Model count.

## How It Works

- Model / Package → ActionController QoS validation → workload launch → `RegisterModel` → node-local QoS Manager
- Model observations → `ReportObservations` → required-rate calculation → allocation → Linux PRIO / per-flow TBF / destination-port filters
- Termination → `RemoveModel` → flow removal; final registration removal → root cleanup
- External responsibilities: existing network topology, offered-load/progress reporting, optional capacity provider

The Model declares requirements; ActionController owns registration and
removal around workload lifecycle. An external reporter supplies offered demand,
received bytes and remaining time. QoS Manager calculates targets within the
operator's network budget and applies kernel settings. The Web observes these
results rather than making the product's allocation decisions.

## Configuration

### Model and QoS Manager

```yaml
apiVersion: v1
kind: Model
metadata: {name: map-download}
spec:
  qos:
    level: Deadline
    destinationPort: 23104
    targetBandwidthMbps: 80
    downloadTargetBytes: 500000000
  containers:
    - {name: app, image: example.org/map-downloader:1}
```

This YAML illustrates the field layout, not a ready-to-run workload: replace the
`example.org` image and prepare the namespace, network path and observation reporter.
`destinationPort` identifies the TCP flow. `targetBandwidthMbps: 80` caps demand;
it does not reserve 80 Mbps. `downloadTargetBytes` specifies the 500-MB goal.
Containers remain under `spec.containers`, without a new `spec.pod` wrapper.

- Model `spec.qos` supplies Model requirements; no QoS Policy document, Package policy reference or storage key is created.
- Existing PolicyManager placement and fault handling remain unchanged.
- QoSManager loads and validates operator-owned network configuration from `PULLPIRI_QOS_CONFIG` at startup. RPC callers cannot override it.

```json
{"namespace":"ppq-managed-input","egressInterface":"out0","budgetMbps":100}
```

- `minBandwidthMbps`: optional within-level reservation, default 0; lower-level minima without preemption of higher-level demand
- `targetBandwidthMbps`: optional approved demand ceiling; unknown demand without a ceiling: saturated demand
- Explicit `None`: lowest managed level; omitted `spec.qos`: registration bypass

## Bandwidth Allocation

Think of the algorithm as satisfying higher levels first and passing the remainder
down. With 20 Mbps available, Emergency demand of 7 Mbps receives a 7-Mbps target
and Realtime demand of 15 Mbps receives 13 Mbps. Lower-level minima cannot take
capacity ahead of these requests.

- Processing order: **Emergency → Realtime → Deadline → BestEffort → None**; higher-level demand satisfied before allocation to the next level
- Priority meaning: order of bandwidth allocation under contention, not fixed percentages or automatic packet-latency guarantees

| Level | Allocation rule |
|---|---|
| Emergency | First access to capacity, up to demand |
| Realtime | Remaining capacity after Emergency |
| Deadline | Delivery-efficiency-compensated required rate before BestEffort; optional acceleration after all other Model demand |
| BestEffort | Remaining capacity after higher-level demand |
| None | Remaining capacity after BestEffort |

- Emergency / Realtime: demand capped by offered/approved ceiling; zero lower-level targets possible when higher-level demand consumes the budget
- Deadline: remaining bytes / remaining time followed by delivery-efficiency correction; no unconditional request for the entire 80-Mbps ceiling; compensating demand ahead of BestEffort, additional acceleration only from otherwise unused capacity
- BestEffort: residual-capacity use rather than fixed reservation; temporary reduction during Deadline catch-up, capacity return as compensated demand decreases or download completes
- Same-level allocation: declared minima first, remaining capacity proportional to remaining demand; proportional minimum reduction under shortage; no lower-level minimum ahead of higher-level demand
- Same-level example without minima: demands 10/30 Mbps and 20-Mbps available capacity → allocations 5/15 Mbps
- Explicit None / omitted QoS: managed lowest-level flow / unregistered flow; no automatic equivalence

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
The current implementation identifies IPv4 TCP destination-port flows within one approved
node-local network scope. Prepare namespaces and interfaces in advance. Change QoS
declarations by terminating and relaunching the Model. Throughput, latency, deadline
compliance and safety certification are not guaranteed.

## Further Reading

- [Integration and Operations Reference](network-qos-reference.md): observation contracts, environment variables, supported scope and error handling.
- [Simulator walkthrough](../../examples/QoSNetworkSimulator/README.md): installation, running the example and reading its dashboard.

## Deployment Considerations

### Limitation

QoS currently supports node-local operation only. Master-to-Slave QoS registration
and automatic provisioning of Slave network interfaces/settings are not implemented;
each node requires prior network configuration. Multi-node QoS integration is planned
for the next version.

### Separate the Demo from the Service

The Web, DemoControl, wireless Simulator and comparison workers demonstrate QoS;
they are **not required production components**. Deploy the QoS-enabled Pullpiri
common modules, ActionController and NodeAgent, the separate `qos-network-manager`
process, actual workload Models and a trusted observation reporter instead.

The current QoS RPC supports loopback only. ActionController's QoS client and the
reporter must reach the Manager through a shared host-local loopback arrangement.
Containers have different `127.0.0.1` endpoints unless they share the appropriate
network namespace. Do not assume authenticated remote-node transport or automatic
multi-node QoS routing is implemented.

### Select the Network Interface and Scope

Prepare an operator-owned JSON file and select it with `PULLPIRI_QOS_CONFIG`.
This example must be adapted to a **previously provisioned network**:

```json
{
  "namespace": "service-net",
  "egressInterface": "qos-out0",
  "budgetMbps": 100
}
```

| Field | Deployment meaning |
|---|---|
| `namespace` | Existing network namespace entered through `ip netns exec`. The configuration does not create it. |
| `egressInterface` | Egress interface **inside that namespace** on which limits are applied. Managed packets must actually traverse this direction. |
| `budgetMbps` | Operator-approved total allocation ceiling, not automatic physical-link or available-bandwidth measurement. |

Design the packet path before choosing an interface. Receiver traffic requires an
appropriate upstream egress control point, such as a routed/veth path; this code
does not automatically redirect arbitrary host ingress or provision networking.
Do not copy the demo's `ppq-managed-input` / `out0` names into a service deployment.

### Configure Services and Permissions

Example service environment values follow. The Package placement node must match
the actual node identity supplied as `PULLPIRI_QOS_NODE`.

```ini
# qos-network-manager service
PULLPIRI_QOS_CONFIG=/etc/pullpiri/qos-network.json
PULLPIRI_QOS_NODE=vehicle-node-01
PULLPIRI_QOS_NAMESPACES=service-net
PULLPIRI_QOS_LISTEN=127.0.0.1:50093

# ActionController and observation reporter
PULLPIRI_QOS_ENDPOINT=http://127.0.0.1:50093
```

For container deployment, mount configuration read-only, provide access to the
intended `/run/netns`, install `ip` and `tc`, and validate the privileges needed
for namespace entry and queue management under the chosen runtime/security policy.
Do not grant unrestricted privileged access simply to suppress errors. Use a
dedicated control point rather than competing with another qdisc owner or sharing
management/safety-critical interfaces. Validate conflicts and recovery first.
Configuration is loaded at startup; apply changes during maintenance after
cleaning up affected workloads.

Running Models in a selected namespace separately requires NodeAgent's
`PULLPIRI_NAMESPACE_ALLOWLIST` and the Model metadata annotation
`io.pullpiri.network-namespace`. Workload and shaping namespaces can differ
depending on the packet path. Manager configuration does not connect workloads
to the network automatically.

### Supply Real Observations and Capacity

Replace demo CONFIG and the simulated clock with actual offered demand, cumulative
received bytes and remaining business time. Deadline needs an approved download
target and a valid `secondsLeft` for the real completion requirement. Provide a
node-local reporter independent of the Web and refresh complete
`ReportObservations` batches covering registered Models.

If `PULLPIRI_QOS_CAPACITY_FILE` is configured, a trusted external provider must
refresh `capacityMbps` and `observedUnixMs`. Without it, the Manager uses the JSON
budget; it does not measure wireless capacity automatically. Observations older
than five seconds are rejected and values are capped by the budget. The kernel
plan retains a positive minimum budget, so capacity zero is not a complete block.
Link-disconnection handling and vehicle-signal validation belong to the deployment.

### Validate Before Deployment

- One network scope and at most 15 distinct IPv4 TCP destination-port flows are supported per Manager. Do not assume UDP, automatic application classification or multi-interface management.
- Verify workload readiness, actual packet paths, classifiers, kernel readback and receiver counters together. `verified` alone is not throughput evidence.
- Exercise rollback after registration failure, queue cleanup on termination and Model re-registration after Manager restart. Persistent registration replay is not provided.
- Monitor observation loss, link degradation, process failures and network conflicts. Define recovery procedures and assess whether retaining the last configuration on stale observations is safe for the actual service.
- Authenticated remote control, throughput/latency guarantees and safety certification are not provided. **Completion by the Deadline is not guaranteed.** Do not treat the demo deployment as a validated production design.
