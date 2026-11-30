<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
SPDX-License-Identifier: Apache-2.0
-->

# Network QoS Reference

[Network QoS guide](network-qos.md) · [한국어](network-qos-reference_KO.md)

This reference covers reporting contracts, environment variables and failure behavior for integrators and operators.

## Observations and Configuration

- `ReportObservations`: JSON batch with `sequence`, `observedUnixMs`, `paused`, `applications`
- Model observation fields: `modelId`, `offeredMbps`, `receivedBytes`, `secondsLeft`; complete coverage of registered Models
- Deadline remaining bytes: approved `downloadTargetBytes` minus actual `receivedBytes`; completion demand: 0
- Delivery feedback: cumulative byte deltas over ≥1-second windows; 3-second time-constant EWMA of goodput/allocation; efficiency range 0.5–1.0; initial value 1.0
- Compensated demand: `requiredMbps / deliveryEfficiency`, bounded by offered/approved ceiling; priority over BestEffort only for compensated demand; capacity release as delivery recovers
- Diagnostics: `controlMbps`, `recentGoodputMbps`, `deliveryEfficiency`, `atRisk`; current-plan risk: estimated delivered allocation below required rate or expired deadline
- Default loopback endpoint: `127.0.0.1:50093`; lifecycle owner: ActionController; reporting CLI: `qos-network-client --report-observations` via stdin
- `PULLPIRI_QOS_LISTEN` / `PULLPIRI_QOS_ENDPOINT`: service bind / client destination
- `PULLPIRI_QOS_NODE` / `PULLPIRI_QOS_NAMESPACES`: node identity / approved namespaces
- `PULLPIRI_QOS_CAPACITY_FILE`: optional `capacityMbps`, `observedUnixMs`; absent file configuration: QoSManager budget
- `PULLPIRI_NAMESPACE_ALLOWLIST`: separate NodeAgent namespace approval

## Supported Scope

- One approved scope, at most 15 distinct IPv4 TCP destination-port flows per executor
- Existing namespace/interfaces and QoSManager configuration required; shaping on egress interface only
- Capacity capped by QoSManager budget; kernel planning minimum 1 Mbps
- Zero payload allocation: 1,000 bytes/s maintenance floor per flow, not strict zero; default leaf: 1 kbit/s; all kernel rates within budget
- No throughput, completion-time, immediate TCP recovery or safety-certification guarantee
- No persistent registration replay, authenticated remote reporting or Model-level reporting ACL
- QoS declaration changes through terminate/relaunch; no update/rollback reconciliation
- Unchanged YAML `spec.containers` / `spec.volumes`; no YAML `spec.pod` nesting; internal Rust access through `model.spec.pod` or `get_podspec()`
- Platform-specific Navigation / ECU adapter required: DDS, SOME/IP or native API; map-needed checkpoint ETA as `secondsLeft`; routing outside allocator
- No built-in future-coverage prediction; speed-only distance estimate dependent on initial route distance

## Validation and Error Handling

- Invalid manager configuration, node, namespace, classifier or registration: rejection; registration failure: workload rollback
- Running observations older than 5 seconds: last verified settings retained, error exposure
- Capacity timestamp older than 5 seconds or over 1 second in future: rejection
- Duplicate/incomplete observations, invalid values or progress exceeding approved download target: rejection
- Feedback sampling: pause baseline reset; allocation below 0.1 Mbps excluded from efficiency learning; gap over 5 seconds or counter reversal: feedback reset; ≤2× correction bound
- Stops, rerouting, destination changes, missing/stale vehicle signals: adapter-owned validity handling; no dedicated route-validity field
- Unregistered traffic in a dedicated managed scope: restricted default leaf, no automatic Model classification
