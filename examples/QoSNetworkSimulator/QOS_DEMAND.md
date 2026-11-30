<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
SPDX-License-Identifier: Apache-2.0
-->

# Demand-Based QoS Allocation

[한국어](QOS_DEMAND_KR.md)

## Demand, Minimum, Target and Measured RX

These quantities are different:

| Quantity | Meaning |
|---|---|
| Required RX | Source offered-load ceiling, not guaranteed receiver throughput. |
| `targetBandwidthMbps` | Approved Model demand ceiling, populated from Required RX for Managed receivers. |
| `minBandwidthMbps` | Optional minimum request considered within the same QoS level, not a physical guarantee. |
| Allocation | Bandwidth target computed by the product within available capacity. |
| RX | Actual received payload rate, affected by headers, loss and retransmission. |

Using already constrained RX as original demand would hide unsatisfied demand.
DemoControl therefore reports the source's `offered_demand_mbps` along with receiver
bytes and remaining time in a complete `ReportObservations` batch. The product,
not the Web, calculates allocations and Deadline delivery feedback.

## Allocation Order

The order is **Emergency → Realtime → Deadline → BestEffort → None**. Higher-level
demand is processed first. Within a level, declared minima are considered before
remaining demand; shortage is shared proportionally. A lower-level minimum cannot
preempt higher-level demand. Omitting Min or setting it to zero makes no reservation.
CONFIG sends a minimum only when Use YAML Min is selected or
`applications[].minBandwidthMbps` is explicitly supplied.

Deadline derives required rate from remaining bytes and time. Delivery feedback
can compensate losses, within the demand ceiling and residual capacity. Extra
acceleration uses capacity left after other Models' demand. **Completion by the
deadline is not guaranteed.**

For example, assume Emergency demand 7 Mbps, Realtime 15 Mbps, BestEffort 30 Mbps,
and a Deadline transfer with 500 MB and 250 seconds remaining at efficiency 1.0.
Deadline needs 16 Mbps. With 40 Mbps available, targets are Emergency 7, Realtime 15,
Deadline 16 and BestEffort 2 Mbps. With 20 Mbps, targets become 7, 13, 0 and 0 Mbps.
These are illustrative calculations, not promised measured rates.

## Reporting from Other Services

Services must provide their own node-local demand or observation reporter. The
single-demand interface is available for non-Deadline use:

```bash
qos-network-client --report-demand MODEL_ID MBPS
```

Reports are accepted only for registered Models and removed with registration.
Unknown demand is treated as unknown/saturated rather than guessed from RX, with
`demandKnown=false` in demand diagnostics. The single-demand path has no report TTL;
its reporter must update changed or stopped demand. Deadline requires complete
observation batches with progress and time. RPC is loopback-only; authenticated
remote transport and per-Model reporting ACLs are not provided.

See [Deadline Simulation](DEADLINE.md) and the
[product deployment guide](../../doc/guides/network-qos.md#deployment-considerations).