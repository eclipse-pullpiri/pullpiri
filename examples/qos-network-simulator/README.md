<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
SPDX-License-Identifier: Apache-2.0
-->

# QoSNetworkSimulator

This example shows how Pullpiri shares limited network bandwidth between Models
with different priorities and download deadlines. Its graphs use real sender and
receiver counters (TCP or UDP), not synthetic throughput. Vehicle movement and 4G/5G conditions
are emulated; the example does not connect to a physical modem or vehicle.

## Four Model types, not four deployed workers

CONFIG contains four Model types, all enabled by default. Names and priorities are
editable; the table uses the exact default display names from the implementation.

| Default name | Traffic represented | Default QoS level | Max rate | Download |
|---|---|---|---:|---:|
| `EmergncyLocation` | Emergency location updates | Emergency | 7 Mbps | 0 MB: continuous |
| `VideoPhone` | Video call | Realtime | 15 Mbps | 0 MB: continuous |
| `VideoStream` | Video streaming | BestEffort | 30 Mbps | 0 MB: continuous |
| `ADMapDownload` | Map download before arrival | Deadline | 80 Mbps | 500 MB |

Each Model type needs a sender and receiver in each of two comparison branches.
With all four enabled, `4 Model types × 2 branches × 2 endpoints = 16 workers` are needed. Only four of
them, the vehicle-side Models of the QoS branch (receivers for Download, senders for Upload),
are deployed through the artifact API; SimulatorControl creates the other 12 directly. Three
external Simulator Pods (one wireless Simulator plus a DDS Publisher and DDS Receiver) are also
created directly, making **19 experiment workers**. The DDS
Simulator publishes virtual vehicle speed and destination ETA over a dedicated DDS path
(`10.254.0.0/30`) and Pullpiri uses the received ETA as the Deadline remaining time. Disabling Deploy reduces the endpoint count.

Each Model has a **Traffic Generator** card in CONFIG: protocol (TCP or UDP), TCP congestion
control (BBR, CUBIC, Reno) and the sender max rate. A UDP sender adapts its rate to the
receiver's loss reports (UDP rate adaptation, on by default), like real UDP services; without
it a UDP sender ignores loss and keeps the wireless link full, which QoS cannot protect against.
The generator is `traffic_gen.py`.

## What is compared?

- **Original** runs the same workers without the `wanQoS` of the Network document registration.
- **QoS / Pullpiri** registers receiver Model requirements with the product allocator.
- Both branches use the same radio capacity settings, but independent queues and
  losses. A single run is not proof of improvement or a completion-time guarantee.

For example, at 20 Mbps, Emergency receives a 7-Mbps target and Realtime gets the
remaining 13 Mbps. Deadline and BestEffort can temporarily receive zero targets.
When capacity recovers, the allocator recalculates Deadline demand from remaining
bytes and time. Allocations are targets: loss and retransmission can make measured
receiver throughput lower.

## Simulator Screens

The Web is a demonstration of product QoS, not a production deployment component.
The captures below illustrate the dashboard and CONFIG layout. Values shown are
capture-time settings; use the documented defaults and your saved CONFIG for a run.

### Web Dashboard

![QoS simulator dashboard comparing Original and Pullpiri](docs/images/overview.png)

Compare Original and Pullpiri receiver throughput, allocation targets and download
progress. The Internal panel shows captured call activity; an allocation target
is not a guarantee of measured throughput or completion time.

### CONFIG Settings

![CONFIG dialog for Model QoS, radio capacity and driving settings](docs/images/configuration.png)

CONFIG selects Model deployment, QoS levels, optional minima, download sizes, the
Traffic Generator (protocol, TCP congestion control, max rate) and radio/driving conditions. See [Screens and CONFIG](CONFIGURATION.md)
for the meaning of each field. These settings control the simulator, not production NIC provisioning.

## Documentation

1. [Installation and initial configuration](INSTALL_RUN.md): prerequisites, builds and first start.
   For the Podman container, see [Running with Podman](container/CONTAINER.md).
2. [Screens and CONFIG](CONFIGURATION.md): Model settings, branches and graph interpretation.
3. [Product Network QoS](../../doc/guides/network-qos.md): interfaces, allocation examples and limits.
4. [한국어 안내](README_KO.md): Korean walkthroughs, including submitted YAML.

For submitted request details, see [Submitted YAML](YAML_VIEW.md).

The Web listener is configured in `config/web.conf`. Stock-kernel PRIO classification
and per-flow TBF enforce limits; no custom kernel module is needed. A zero allocation
retains a 1,000-bytes/s (8-kbit/s) maintenance floor, so it is not a complete block.
There is no ACK injection or receiver read suspension. The unauthenticated HTTP
interface is intended only for access-controlled lab networks.
