<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
SPDX-License-Identifier: Apache-2.0
-->

# QoSNetworkSimulator

This example shows how Pullpiri shares limited network bandwidth between Models
with different priorities and download deadlines. Its graphs use real TCP sender and
receiver counters, not synthetic throughput. Vehicle movement and 4G/5G conditions
are emulated; the example does not connect to a physical modem or vehicle.

## Four Model types, not four deployed workers

CONFIG contains four Model types, all enabled by default. Names and priorities are
editable; the table uses the exact default display names from the implementation.

| Default name | Traffic represented | Default QoS level | Required RX | Download |
|---|---|---|---:|---:|
| `EmergncyLocation` | Emergency location updates | Emergency | 7 Mbps | 0 MB: continuous |
| `VideoPhone` | Video call | Realtime | 15 Mbps | 0 MB: continuous |
| `VideoStream` | Video streaming | BestEffort | 30 Mbps | 0 MB: continuous |
| `ADMapDownload` | Map download before arrival | Deadline | 80 Mbps | 500 MB |

Each Model type needs a sender and receiver in each of two comparison branches.
With all four enabled, `4 Model types × 2 branches × 2 endpoints = 16 Models`
are deployed through the artifact API. Three external Simulator Pods (one wireless
Simulator plus a DDS Publisher and DDS Receiver) make **19 experiment workers**. The
example creates these Pods directly; they are not Models submitted to Pullpiri. The DDS
Simulator publishes virtual vehicle speed and destination ETA over a dedicated DDS path
(`10.254.0.0/30`) and Pullpiri uses the received ETA as the Deadline remaining time. Disabling Deploy reduces the endpoint count.

## What is compared?

- **Original** runs the same TCP workers without Model `spec.qos` registration.
- **Managed / Pullpiri** registers receiver Model requirements with the product allocator.
- Both branches use the same radio capacity settings, but independent queues and
  losses. A single run is not proof of improvement or a completion-time guarantee.

For example, at 20 Mbps, Emergency receives a 7-Mbps target and Realtime gets the
remaining 13 Mbps. Deadline and BestEffort can temporarily receive zero targets.
When capacity recovers, the allocator recalculates Deadline demand from remaining
bytes and time. Allocations are targets: loss and retransmission can make measured
receiver throughput lower.

## Demo Screens

The Web is a demonstration of product QoS, not a production deployment component.
The captures below illustrate the dashboard and CONFIG layout. Values shown are
capture-time settings; use the documented defaults and your saved CONFIG for a run.

### Web Dashboard

![QoS demo dashboard comparing Original and Pullpiri](docs/images/overview.png)

Compare Original and Pullpiri receiver throughput, allocation targets and download
progress. The Internal panel shows captured call activity; an allocation target
is not a guarantee of measured throughput or completion time.

### CONFIG Settings

![CONFIG dialog for Model QoS, radio capacity and driving settings](docs/images/configuration.png)

CONFIG selects Model deployment, QoS levels, source ceilings, optional minima,
download sizes and radio/driving conditions. See [Screens and CONFIG](CONFIGURATION.md)
for the meaning of each field. These settings control the demo, not production NIC provisioning.

## Documentation

1. [Installation and initial configuration](INSTALL_RUN.md): prerequisites, builds and first start.
2. [Screens and CONFIG](CONFIGURATION.md): Model settings, branches and graph interpretation.
3. [Product Network QoS](../../doc/guides/network-qos.md): interfaces, allocation examples and limits.
4. [한국어 안내](README_KR.md): Korean walkthroughs, including submitted YAML.

For submitted request details, see [Submitted YAML](YAML_VIEW.md).

The Web listener is configured in `config/web.conf`. Stock-kernel PRIO classification
and per-flow TBF enforce limits; no custom kernel module is needed. A zero allocation
retains a 1,000-bytes/s (8-kbit/s) maintenance floor, so it is not a complete block.
There is no ACK injection or receiver read suspension. The unauthenticated HTTP
interface is intended only for access-controlled lab networks.
