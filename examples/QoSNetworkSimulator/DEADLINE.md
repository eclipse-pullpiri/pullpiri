<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
SPDX-License-Identifier: Apache-2.0
-->

# Deadline Simulation

[한국어](DEADLINE_KR.md)

## Overview

The example has four Model types: emergency location, video call, video streaming
and map download. The first three transfer continuously by default. `ADMapDownload`
instead aims to receive 500 decimal MB before the simulated drive ends. Progress
comes from actual received TCP bytes, not real map content or file integrity checks.

**Deadline is a completion target. Completion by the deadline is not guaranteed.**
It does not reserve a fixed 80 Mbps. The allocator recalculates the required rate
from remaining bytes and time. For example, 500 MB over 250 seconds requires
16 Mbps before accounting for delivery losses. Delivery feedback can raise the
control demand, but allocation is still limited by the approved ceiling and the
capacity left after Emergency and Realtime.

## Configure a Run

In CONFIG, select Deploy for the map Model, keep QoS Level set to Deadline, and
enter a positive Download (MB). The default is 500 MB with an 80-Mbps source ceiling.
Zero MB means continuous transfer for other levels and is invalid for Deadline.

The default coverage is **4G → 5G → 4G → 5G**. Each selector represents one equal
quarter of the route. At 120 km/h, 10 km and 1× playback, the run lasts 300 seconds:
75 seconds per segment. Default capacity ranges are 8–25 Mbps for 4G and 50–100 Mbps
for 5G, updated every three active seconds. Set Min equal to Max for fixed capacity.
Playback acceleration reduces available real time; it does not accelerate TCP.

## How Reconciliation Works

1. CONFIG requirements are declared in the Managed receiver Model's `spec.qos`.
2. ActionController validates the requirements and registers the running Model.
3. DemoControl reports `modelId`, `offeredMbps`, `receivedBytes` and `secondsLeft`
   through `qos-network-client --report-observations` to the node-local RPC.
4. The product calculates remaining bytes, required rate and delivery correction,
   then applies per-flow kernel limits. The Web does not calculate the allocation.

Required rate is remaining bytes × 8 ÷ max(remaining seconds, 0.5) ÷ 1,000,000.
Delivery efficiency uses byte-delta samples at least one second apart and a
three-second-time-constant EWMA, bounded to 0.5–1.0. Compensation is therefore at
most twice the required rate before applying demand and capacity caps. Required
Deadline demand precedes BestEffort; additional acceleration uses otherwise idle
capacity only after other Models' demand has been met.

## Interpret Results

`atRisk` indicates insufficient expected delivery under the current allocation or
an expired deadline. It is not a prediction of guaranteed failure or success.
Inspect receiver completion bytes together with `elapsed_seconds`: a full byte
counter after the time limit is still a missed deadline. The capped Web clock and
Finished status alone are not precise completion evidence. One randomized run is
not proof that either comparison branch performs better.

Missing or stale counters, mismatched run IDs and invalid targets are errors, not
zero demand. Pause resets feedback baselines; long sampling gaps also reset feedback.
The example does not send future coverage predictions to the product. Real vehicle
use requires a platform adapter for validated Navigation/GNSS/ECU signals, including
stops, rerouting and stale inputs. Deploy updates only when the experiment is idle.

See [Screens and CONFIG](CONFIGURATION.md), [Demand Allocation](QOS_DEMAND.md) and
the [product reference](../../doc/guides/network-qos-reference.md).