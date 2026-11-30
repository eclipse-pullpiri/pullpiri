<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
SPDX-License-Identifier: Apache-2.0
-->
# Simulator configuration

## System architecture / data flow

- Browser → `server.js` → DemoControl HTTP `127.0.0.1:50092` → native Scenario/Package/Model pipeline
- Each enabled application: Original / Managed sender-receiver pairs; four applications: 16 endpoint Models + one external radio Pod
- TCP counters + demo clock → `ReportObservations` gRPC `127.0.0.1:50093` → product allocation → UI telemetry
- Network path: sender → wireless TBF/netem → application QoS → receiver

## Interface specification

<a id="screen-walkthrough"></a>

### Screens / defaults

- Dashboard: Original/Managed RX, allocation targets, download progress, submitted YAML and diagnostic activity
- CONFIG: application deployment / priority / offered load / optional Min / download size; radio ranges; driving inputs
- Default map: **500 decimal MB**; sender ceiling: 80 Mbps; other offered loads: 7/15/30 Mbps
- Default route: **4G → 5G → 4G → 5G**; speed: 120 km/h; border: 10 km; playback: 1×; duration: 300 s
- Wireless Coverage: four arrow-connected selectors below Driving scenario; equal route quarters; identical branch capacity settings
- 4G: 8–25 Mbps; 5G: 50–100 Mbps; updates: 3 active seconds; fixed capacity: equal Min/Max
- Screenshots: [dashboard](docs/images/overview.png), [configuration](docs/images/configuration.png); captured layouts, not current-default evidence

| Field | Contract |
|---|---|
| `applications` | Ordered ad/realtime/ivi/deadline entries; at least one enabled |
| `name`, `enabled`, `qosLevel` | Unique 1–32-character name; boolean; product priority |
| `requiredMbps`, `minBandwidthMbps` | Integer 1–100 ceiling; optional 0–ceiling reservation |
| `downloadMB` | Integer 0–1000000; positive for enabled Deadline |
| `radios.4G`, `radios.5G` | Integer Min/Max 0–100 Mbps, interval 1–60 s |
| `speedKmh`, `borderKm` | 10–150 km/h; 0.01–1000 km |
| `wirelessCoverage` | Four `4G`/`5G` entries; all 16 combinations supported |

- Duration: `round(borderKm / speedKmh × 3600 / playbackRate)`; 1–630 seconds; playback 1/5/10
- CONFIG without coverage: compatibility route 5G → 4G → 5G → 4G
- Services/images/install commands: [installation](INSTALL_RUN.md); product contracts: [Network QoS](../../doc/guides/network-qos.md)

## Constraints

- Required RX: offered-load ceiling, not measured goodput; allocation target distinct from actual RX
- Simulated distance/time; no live Navigation/GNSS/ECU feed; platform-specific DDS/SOME/IP/native adapter requirement
- Product `secondsLeft`: remaining demo duration; no future coverage transmission or allocator policy change
- Product feedback: actual byte-delta goodput / allocation EWMA; compensated Deadline demand; diagnostic efficiency/control rate and current-plan risk
- Playback acceleration: route time only; unchanged physical TCP speed; no completion guarantee
- Random loss: 3%; independent branch queues/loss; capacity zero: external 100% loss gate
- Unauthenticated lab HTTP; loopback product RPC; access-controlled lab requirement
- Deployment: updated worker image rebuild + DemoControl restart + browser reload; source update alone insufficient

## Exception handling requirements

- Idle-only setup/deployment; no reset of active user experiments
- Empty deployment, invalid radio bounds, duplicate names, invalid coverage: rejection
- Enabled Deadline without positive download: validation alert
- Worker/counter errors or stale observations: error exposure; no synthetic telemetry replacement
- Verification scope: unit/UI tests separate from real-traffic completion; `standalone_check.py` for authorized idle-lab measurement
- Headless checker prerequisites: stopped Web/DemoControl services; active native API/NodeAgent/QoS services; guaranteed service restoration after failure
- Deployment check, run `00a3e74d-dff8-40d1-9cd0-fb813adca59f`: 500 MB, 300 s, 4G → 5G → 4G → 5G; Original completion 278.925 s; Managed completion 300.502 s; strict deadline miss despite complete final counter
- Measurement evidence: receiver `elapsed_seconds` and completion counters; UI time capped at 300 s, unsuitable as precise completion evidence; one randomized run, no causal A/B improvement claim