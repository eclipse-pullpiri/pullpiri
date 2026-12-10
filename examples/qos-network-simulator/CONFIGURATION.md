<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
SPDX-License-Identifier: Apache-2.0
-->

# Simulator configuration

[한국어 화면 안내](CONFIGURATION_KO.md)

This example runs four Model types: emergency location updates, a video call,
video streaming and a map download. Each has a sender and receiver in both an
Original branch and a QoS branch. The vehicle-side QoS Models (receivers for Download,
senders for Upload) declare QoS requirements; Original workers do not. With all Models selected, this means **16 endpoint
workers, of which only 4 are submitted to Pullpiri through the artifact API, plus three externally created Pods** (radio + DDS publisher/receiver),
not four total deployed Models. Disabling a Model removes all four of its endpoints.

The radio emulator controls the network conditions, while the product Rust allocator
decides how to share capacity. The Web displays their counters and results; it does
not implement a second allocation algorithm. Installation commands and prerequisites
are in the [installation guide](INSTALL_RUN.md).

## System architecture / data flow

- Browser → `server.js` → SimulatorControl HTTP `127.0.0.1:50092` → native Scenario/Package/Model pipeline
- Each enabled Model type: Original / QoS sender-receiver pairs; four Model types: 16 endpoint workers (4 deployed by Pullpiri, 12 created directly) + three external Pods (radio, DDS publisher, DDS receiver)
- DDS vehicle path: DDS Publisher Pod (`ppq-vehicle-tx`) → dedicated veth `10.254.0.0/30` → DDS Receiver Pod (`ppq-vehicle-rx`, FilterGateway VehicleManager)
- Traffic counters + DDS ETA → `ReportObservations` gRPC `127.0.0.1:50093` → product allocation → UI telemetry
- Network path: sender → wireless TBF/netem → Model QoS → receiver

## Interface specification

<a id="screen-walkthrough"></a>

### Screens / defaults

- Dashboard: Original/QoS RX, allocation targets, download progress, submitted YAML and diagnostic activity
- CONFIG: Model deployment / priority / optional Min / download size; Traffic Generator (protocol, TCP congestion, max rate); radio ranges; driving inputs
- Default map: **500 decimal MB**; sender ceiling: 80 Mbps; other offered loads: 7/15/30 Mbps
- Default route: **4G → 5G → 4G → 5G**; speed: 100–140 km/h, ±3 km/h per second (average 120); border: 10 km; playback: 1×; duration: 300 s
- Wireless Coverage: four arrow-connected selectors below Driving scenario; equal route quarters; identical branch capacity settings
- 4G: 8–25 Mbps; 5G: 50–100 Mbps; updates: 3 active seconds; fixed capacity: equal Min/Max
- Screenshots: [dashboard](docs/images/overview.png), [configuration](docs/images/configuration.png); captured layouts, not current-default evidence

### Set up the four Model types

Open CONFIG while the experiment is Idle. The default names are `EmergncyLocation`,
`VideoPhone`, `VideoStream` and `ADMapDownload`. Their levels are Emergency, Realtime,
BestEffort and Deadline respectively. Their default source ceilings are 7, 15, 30 and
80 Mbps. The first three send continuously; the map download has a 500-decimal-MB target.

**Deploy** selects the Model's endpoints in both branches. **Use YAML Min** adds an explicit `minBandwidthMbps`
reservation within the selected priority level. Leaving it unchecked does not
reserve the max rate automatically. **Download (MB)** is a byte target: zero means
continuous traffic, but an enabled Deadline Model must have a positive target.

### Traffic Generator

The **Traffic Generator** box under the Model cards has one card per Model. It sets how
the sender produces traffic; it does not change the QoS Level.

| Field | Meaning |
|---|---|
| Protocol | `TCP` or `UDP`. QoS classifies by Model IP, so both are controlled. A UDP sender never slows down by itself: packets above the QoS limit are dropped, and the loss shows up as lower received traffic. |
| TCP Congestion | BBR, CUBIC or Reno. Disabled when the protocol is UDP. |
| UDP rate adaptation | UDP only, on by default. The receiver reports its loss every 100 ms and the sender lowers its rate (and raises it again when loss stops), never above the max rate, like real UDP services such as QUIC or RTP video. Off: the sender keeps a fixed rate and ignores loss. |
| Sender max rate (Download) / Vehicle max TX rate (Upload) | The most the sender can send. For TCP it is the offered-load ceiling; for UDP it is the application bit rate. It is also passed to the QoS Model's `targetBandwidthMbps`. It is not a guaranteed receiver rate. |

Downlink QoS shapes traffic after the wireless link, so it relies on the sender slowing down
when packets are dropped. TCP does this by itself. A UDP sender that ignores loss (rate
adaptation off) keeps the narrow wireless link full and starves the Models of every
level, including Emergency and Realtime, so QoS cannot protect them.

A Deadline Model must use TCP, because UDP has no retransmission and the byte target
may never be reached. CONFIG rejects Deadline with UDP. Saved settings without these
fields are read as TCP with BBR. A Model that is not deployed has a dimmed card.

On a small window the CONFIG dialog scrolls vertically inside the dialog; it fits
without scrolling at full desktop height.

Save settings configures the next run. It does not update running Models. Stop and
reset the experiment before trying another configuration. Page reload can restore
CONFIG defaults; `config/web.conf` is a separate persistent listener setting.

### Understand radio and driving settings

Set radio Min and Max equal for a fixed capacity, or use a range to vary capacity
at the configured interval. Wireless Coverage has four selectors for equal route
quarters. The default is **4G → 5G → 4G → 5G**, with 4G at 8–25 Mbps and 5G at
50–100 Mbps. Both branches receive the same capacity settings, but use independent
queues and losses, so individual TCP results can differ.

At an average 120 km/h over 10 km with 1× playback, the run lasts about 300 seconds: 75 seconds per
segment, with low-to-high transitions at 75 and 225 seconds. Playback acceleration
shortens real time without accelerating TCP; an unchanged download target therefore
has less time to finish.

Driving uses the **DDS Simulator**. Every second the DDS Publisher Pod changes speed
between Min and Max, never more than **Speed step** from the previous second, steering
the average toward (Min+Max)/2; Min equal to Max gives a fixed speed. It publishes
`VehicleSpeed` (km/h) and `DestinationEta` (real driving seconds) over a dedicated DDS
path (`10.254.0.0/30`) separate from the lab network. The DDS Receiver Pod receives them
with the existing FilterGateway DDS code. Pullpiri uses ETA ÷ playback rate as the Deadline
`secondsLeft`; the dashboard ETA (marked `· DDS`) shows the same value. ETA older than
5 s is rejected. These are virtual vehicle signals, not a live vehicle.

### Read the dashboard without confusing targets and measurements

First confirm worker readiness, then compare the radio capacity, allocation target
and actual RX/TPUT. API `accepted` means a request was accepted, not that a Pod is
ready. Kernel `verified` means the read-back configuration matches the plan, not
that the target throughput was achieved. Headers, loss and retransmission can make
actual payload throughput lower than the allocation.

For Deadline, inspect actual received bytes and remaining time. `atRisk` diagnoses
insufficient expected delivery under the current plan; it does not predict certain
failure or guarantee success when clear. Finished marks the end of the run and is
not proof that every download completed on time. Precise completion checks use
receiver completion counters and `elapsed_seconds`, not the capped UI clock.

Internal / Trace visualizes captured call-boundary events. Missing events alone
do not establish a service failure. Submitted YAML is also distinct from manifest
reconstruction: reconstructed data is not proof of an accepted API request.

### Configuration JSON reference

| Field | Contract |
|---|---|
| `applications` | Ordered ad/realtime/ivi/deadline entries; at least one enabled |
| `name`, `enabled`, `qosLevel` | Unique 1–32-character name; boolean; product priority |
| `requiredMbps`, `minBandwidthMbps` | Integer 1–100 ceiling; optional 0–ceiling reservation |
| `downloadMB` | Integer 0–1000000; positive for enabled Deadline |
| `radios.4G`, `radios.5G` | Integer Min/Max 0–100 Mbps, interval 1–60 s |
| `speedMinKmh`, `speedMaxKmh`, `speedStepKmh`, `borderKm` | 10–150 km/h with Min ≤ Max; step 0.1–30 km/h; 0.01–1000 km. A legacy `speedKmh` becomes Min = Max |
| `wirelessCoverage` | Four `4G`/`5G` entries; all 16 combinations supported |

- Duration: `round(borderKm / ((speedMinKmh + speedMaxKmh) / 2) × 3600 / playbackRate)`; 1–630 seconds; Web offers 1×/5×, backend also accepts 10×
- CONFIG without coverage: compatibility route 5G → 4G → 5G → 4G
- Services/images/install commands: [installation](INSTALL_RUN.md); product contracts: [Network QoS](../../doc/guides/network-qos.md)

## Constraints

- Sender max rate / Vehicle max TX rate: offered-load ceiling, not measured goodput; allocation target distinct from actual RX
- Virtual vehicle speed/ETA from the DDS Simulator; no live Navigation/GNSS/ECU feed; platform-specific DDS/SOME/IP/native adapter requirement
- Product `secondsLeft`: DDS `DestinationEta` ÷ playback rate, rejected when older than 5 s; no future coverage transmission or allocator policy change
- Product feedback: actual byte-delta goodput / allocation EWMA; compensated Deadline demand; diagnostic efficiency/control rate and current-plan risk
- Playback acceleration: route time only; unchanged physical TCP speed; no completion guarantee
- Random loss: 3%; independent branch queues/loss; capacity zero: external 100% loss gate
- Unauthenticated lab HTTP; loopback product RPC; access-controlled lab requirement
- Deployment: updated worker image rebuild + SimulatorControl restart + browser reload; source update alone insufficient

## Exception handling requirements

- Idle-only setup/deployment; no reset of active user experiments
- Empty deployment, invalid radio bounds, duplicate names, invalid coverage: rejection
- Enabled Deadline without positive download: validation alert
- Worker/counter errors or stale observations: error exposure; no synthetic telemetry replacement
- Verification scope: unit/UI tests are separate from real-traffic completion; measure real traffic with a 1x run from the Web UI
- Completion evidence must use receiver `elapsed_seconds` and completion counters. A complete final byte counter can still represent a missed deadline if completion occurred after the time limit. A single randomized run cannot establish causal A/B improvement.
