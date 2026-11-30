<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
SPDX-License-Identifier: Apache-2.0
-->
# Network QoS

- [한국어](network-qos_KO.md)

## System architecture / data flow

- Model / Package / stored Policy → ActionController approval → workload launch → `RegisterModel` → node-local QoS Manager
- Application observations → `ReportObservations` → required-rate calculation → allocation → Linux PRIO / per-flow TBF / destination-port filters
- Termination → `RemoveModel` → flow removal; final registration removal → root cleanup
- External responsibilities: existing network topology, offered-load/progress reporting, optional capacity provider

## Interface specification

### Model / Policy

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
---
apiVersion: v1
kind: Policy
metadata: {name: vehicle-network}
spec:
  placement:
    availableNodes: [HPC]
  procedure:
    type: network-qos
    strategy: ""
    trigger: {resourceThreshold: null, deadlineMissThreshold: null}
  networkQos:
    namespace: vehicle-input
    ingressInterface: in0
    egressInterface: out0
    budgetMbps: 100
    maxMinimumMbps: 100
```

- Example image: application-supplied image; Package responsibility: stored Policy and target-node selection
- `procedure.strategy: ""`: required field with an empty string; no strategy selection in network-QoS execution; omission/null invalid for the shared string schema
- Actual controls: Model `qos.level` for ordering, demand/progress for requested rates, Policy `networkQos` for approved scope and budget; no algorithm change from renaming the strategy string alone
- Separate PolicyManager fault path: `stop` support in the deadline-miss handler; empty strategy unsupported for fault actions; existing placement-policy service independent of QoS image packaging
- `minBandwidthMbps`: optional within-level reservation, default 0; lower-level minima without preemption of higher-level demand
- `targetBandwidthMbps`: optional approved demand ceiling; unknown demand without a ceiling: saturated demand
- Explicit `None`: lowest managed level; omitted `spec.qos`: registration bypass

### Allocation

- Processing order: **Emergency → Realtime → Deadline → BestEffort → None**; higher-level demand satisfied before allocation to the next level
- Priority meaning: order of bandwidth allocation under contention, not fixed percentages or automatic packet-latency guarantees

| Level | Allocation rule |
|---|---|
| Emergency | First access to capacity, up to demand |
| Realtime | Remaining capacity after Emergency |
| Deadline | Delivery-efficiency-compensated required rate before BestEffort; optional acceleration after all other application demand |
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

### Observations / settings

- `ReportObservations`: JSON batch with `sequence`, `observedUnixMs`, `paused`, `applications`
- Application fields: `modelId`, `offeredMbps`, `receivedBytes`, `secondsLeft`; complete coverage of registered Models
- Deadline remaining bytes: approved `downloadTargetBytes` minus actual `receivedBytes`; completion demand: 0
- Delivery feedback: cumulative byte deltas over ≥1-second windows; 3-second time-constant EWMA of goodput/allocation; efficiency range 0.5–1.0; initial value 1.0
- Compensated demand: `requiredMbps / deliveryEfficiency`, bounded by offered/approved ceiling; priority over BestEffort only for compensated demand; capacity release as delivery recovers
- Diagnostics: `controlMbps`, `recentGoodputMbps`, `deliveryEfficiency`, `atRisk`; current-plan risk: estimated delivered allocation below required rate or expired deadline
- Default loopback endpoint: `127.0.0.1:50093`; lifecycle owner: ActionController; reporting CLI: `qos-network-client --report-observations` via stdin
- `PULLPIRI_QOS_LISTEN` / `PULLPIRI_QOS_ENDPOINT`: service bind / client destination
- `PULLPIRI_QOS_NODE` / `PULLPIRI_QOS_NAMESPACES`: node identity / approved namespaces
- `PULLPIRI_QOS_CAPACITY_FILE`: optional `capacityMbps`, `observedUnixMs`; absent file configuration: Policy budget
- `PULLPIRI_NAMESPACE_ALLOWLIST`: separate NodeAgent namespace approval

## Constraints

- One approved scope, at most 15 distinct IPv4 TCP destination-port flows per executor
- Existing namespace/interfaces and stored-Policy services required; shaping on egress interface only
- Capacity capped by Policy budget; kernel planning minimum 1 Mbps
- Zero payload allocation: 1,000 bytes/s maintenance floor per flow, not strict zero; default leaf: 1 kbit/s; all kernel rates within budget
- No throughput, completion-time, immediate TCP recovery or safety-certification guarantee
- No persistent registration replay, authenticated remote reporting or application-level reporting ACL
- QoS declaration changes through terminate/relaunch; no update/rollback reconciliation
- Unchanged YAML `spec.containers` / `spec.volumes`; no YAML `spec.pod` nesting; internal Rust access through `model.spec.pod` or `get_podspec()`
- Platform-specific Navigation / ECU adapter required: DDS, SOME/IP or native API; map-needed checkpoint ETA as `secondsLeft`; routing outside allocator
- No built-in future-coverage prediction; speed-only distance estimate dependent on initial route distance

## Exception handling requirements

- Invalid Policy, node, namespace, classifier or registration: rejection; registration failure: workload rollback
- Running observations older than 5 seconds: last verified settings retained, error exposure
- Capacity timestamp older than 5 seconds or over 1 second in future: rejection
- Duplicate/incomplete observations, invalid values or progress exceeding approved download target: rejection
- Feedback sampling: pause baseline reset; allocation below 0.1 Mbps excluded from efficiency learning; gap over 5 seconds or counter reversal: feedback reset; ≤2× correction bound
- Stops, rerouting, destination changes, missing/stale vehicle signals: adapter-owned validity handling; no dedicated route-validity field
- Unregistered traffic in a dedicated managed scope: restricted default leaf, no automatic application classification