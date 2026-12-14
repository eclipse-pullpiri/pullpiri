<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
SPDX-License-Identifier: Apache-2.0
-->

# Installation and initial configuration

## 0. Run in a container (recommended)

The Web and SimulatorControl run in one privileged container. See
[Running with Podman](container/CONTAINER.md) for details and environment variables.

```bash
cd "$SIM/container"
./build-images.sh   # control / qos-manager / vehicle-dds / worker images (root podman)
./run.sh up         # http://localhost:11832
./run.sh down
```

The container is **packaging, not a sandbox.** It uses the host's network namespaces,
`tc`, iptables and Podman, so the host dependencies split as follows.

| Area | Provided by the container (no host install) | Still required on the host |
|---|---|---|
| Software | Node.js, Python 3, PyYAML, iproute2, ethtool, iptables, `podman-remote`, Rust build environment | Podman 4+, root (`sudo`), image build capability |
| Kernel | none | network namespaces, veth, bridge, PRIO, TBF, netem, u32, matchall, (optional) BBR |
| Platform | none | running Pullpiri (apiserver, ActionController, NodeAgent), `systemd/30-runtime-pods.conf` applied, `/etc/pullpiri/settings.yaml` |
| Sockets/paths | none | root Podman socket `/run/podman/podman.sock`, `/run/netns`, `/run/pullpiri-qos`, host journal |
| QoS Manager | image build only | the `pullpiri-qosnetworkmanager` container is started by the platform installer (`PULLPIRI_QOS=on`) |

- Set the Web address with `LISTEN_URL` (default `http://localhost:11832`), not `config/web.conf`.
  Example: `LISTEN_URL=http://10.231.178.206:11832 ./run.sh up`
- It cannot run together with the systemd services (`pullpiri-qos-web`, `pullpiri-qos-simulator`): ports 50092 and 11832 conflict.
  Stop both services before using the container.
- Sections 1-5 below describe the **manual/systemd method** without a container. Section 6 onwards applies to both.


## 1. Scope and prerequisites

This example requires a working Linux Pullpiri deployment with the QoS changes in
this branch. It does not install the complete platform, database or NodeAgent.
Use an authorized lab host, back up service/container definitions, and stop all
example workers before changing the deployment.

Required: Node.js 18+, Python 3 with PyYAML 6.x, Podman, systemd, iproute2,
ethtool, and the repository's Rust build dependencies. Kernel network namespaces,
veth, bridge, PRIO, TBF, netem, u32 and matchall classifiers must be available.
BBR must be available if selected in `simulator-wireless.yaml`.
The normal Web backend uses Node built-ins; npm installation is not required.
Only optional browser tests require Playwright.

The current checkout is:

```bash
export REPO="$(git rev-parse --show-toplevel)"
export SIM="$REPO/examples/qos-network-simulator"
cd "$SIM"
node --version
python3 -c 'import yaml; print(yaml.__version__)'
```

On another host set REPO to that checkout's absolute path. Install requirements
into the Python interpreter used by SimulatorControl. For an isolated environment:

```bash
python3 -m venv "$SIM/.venv"
"$SIM/.venv/bin/pip" install -r "$SIM/requirements.txt"
```

The supplied service uses `/usr/bin/python3`; change its ExecStart to the virtual
environment's interpreter if using one. Container workers use their own image, which contains the Traffic Generator (`traffic_gen.py`, TCP and UDP) and the wireless simulator.

## 2. Configure the Web listening address

Edit `config/web.conf`:

```ini
# Default when listen_url is omitted:
# listen_url=http://localhost:11832
listen_url=http://10.231.178.206:11832
```

This sets the actual listening IP and port. The IP must exist on this host.
For local-only access, comment the active line and uncomment the localhost line.
A comment-only file defaults to localhost:11832; a missing file is an error.
Only one HTTP origin is accepted: no credentials, paths, query strings or fragments.
`PULLPIRI_WEB_CONFIG` selects another config file. The optional CLI `--port`
overrides the port only; the supplied service does not use this override.
Restart the Web service after changing the file.

Browser API/SSE requests use the same origin. Internal SimulatorControl and QoS RPC
endpoints remain loopback-only, on ports 50092 and 50093 respectively.
The Web has **no authentication or TLS**. Restrict port 11832 to authorized lab
clients using the host/network firewall; do not expose it to the Internet.

## 3. Build the workers and QoS executor

```bash
cd "$REPO/src"
cargo build --locked -p qosnetworkmanager --bin qos-network-manager
(cd tools && cargo build --locked -p qos-network-client)
cd "$REPO"
sudo podman build -t localhost/pullpiri-qos-worker:v1 \
  -f "$SIM/worker-image/Dockerfile" "$SIM"
# The repository .dockerignore excludes **/target; copy only the binary into a temporary context
CTX=$(mktemp -d)
mkdir -p "$CTX/src/target/debug"
cp "$REPO"/src/target/debug/qos-network-manager "$CTX/src/target/debug/"
sudo podman build -t localhost/pullpiri:qos-tbf \
  -f "$SIM/deploy/Dockerfile.qos-manager" "$CTX"
rm -rf "$CTX"
# DDS Simulator (Publisher/Receiver Pods): separate Cargo workspace
cd "$SIM/ddsSimulator" && cargo build --release
sudo podman build -t localhost/pullpiri-qos-vehicle-dds:v1 -f Dockerfile .
```

> Note: when `src/common` (spec/QoS types) changes, redeploy **apiserver, filtergateway, actioncontroller and qos-network-manager** together. An older API Server rejects new fields (e.g. `wanQoS.uplink`) and every artifact request fails.

The second image contains the QoS Manager (`qos-network-manager`).
Deploy ActionController and the artifact API with the existing platform procedure; NodeAgent is identical to main.

The QoS Manager runs as one container. It needs the Podman socket; every Podman call passes the allow list in `podman_guard.rs`.

| Container | Settings |
|---|---|
| `pullpiri-qosnetworkmanager` | `--pid=host`, `NET_ADMIN`/`SYS_ADMIN`/`SYS_PTRACE`, `-v /run/podman/podman.sock:/run/podman/podman.sock`, `PULLPIRI_QOS_PODMAN_SOCKET=/run/podman/podman.sock`, `PULLPIRI_QOS_NODE` (settings.yaml host.name), `PULLPIRI_QOS_CAPACITY_FILE=/observations/capacity.json` |

The systemd unit starts and stops this single container.
The WAN is described by the `kind: Network` (`networkType: wan`) documents submitted by the simulator, one per QoS Model; no separate configuration file is used.

## 4. Prepare the isolated lab network

```bash
sudo ip netns list
```

Expected names: `ppq-original-source`, `ppq-qos-source`, `ppq-wireless`,
`ppq-original-input`, `ppq-original`, plus the dedicated DDS path `ppq-vehicle-tx` / `ppq-vehicle-rx`.
The host also gets the simulator modem interface `ppq-wan-net` (10.253.2.254/24), which is the `wanIf` of the generated Network documents, and two FORWARD accept rules for that interface. The WAN bridge subnet is chosen by Podman, so forwarding is allowed per interface.
QoS receiver Models are deployed by Pullpiri and attached to the WAN by the QoS Manager.
If only the DDS path is missing, run `sudo python3 "$SIM/network_lab.py" vehicle-setup`.
If absent, create the lab once:

```bash
sudo python3 "$SIM/network_lab.py" setup
sudo install -d -m 755 /run/pullpiri-qos/network
sudo python3 "$SIM/network_lab.py" status
```

`setup` refuses existing lab namespaces. Do not remove namespaces with live workers.
The script configures only isolated lab devices, not the management interface.
After reboot `/run` namespaces/telemetry must be recreated before a run.
Apply `systemd/30-runtime-pods.conf` to the actual existing NodeAgent service's
drop-in directory during maintenance; verify its namespace allowlist before restart.

QoSManager does not delete non-owned root qdiscs. Use a dedicated interface and check for conflicting queues. No custom kernel module is required.

## 5. Install and start services

Read host.name from `/etc/pullpiri/settings.yaml`. The examples use `node: HPC`; set `PULLPIRI_WORKLOAD_NODE` to the real node name (`aovran` on this host).
Run the helper as the login user, not root:

```bash
cd "$SIM"
PULLPIRI_WORKLOAD_NODE=aovran bash systemd/install-services.sh
sudo systemctl restart pullpiri-qos-simulator.service
systemctl --user restart pullpiri-qos-web.service
sudo systemctl --no-pager status pullpiri-qos-simulator.service
systemctl --user --no-pager status pullpiri-qos-web.service
```

> `pullpiri-qos-simulator` is a **system** service (`sudo systemctl ...`); `pullpiri-qos-web` is a **user** service (`systemctl --user ...`, no sudo). Do not start `server.js` by hand while the user service runs: both bind port 11832.

```bash
curl -fsS http://127.0.0.1:50092/state
curl -fsS http://10.231.178.206:11832/api/state
```

The helper renders paths from its own location. It installs the system SimulatorControl
unit and the user's Web unit, not the platform executor or lab network. Check the
Python interpreter in the installed unit before starting on another host.
An administrator may enable user linger for operation after logout. This does not
automatically recreate namespaces after reboot. Do not run duplicate controllers.

For foreground diagnosis stop the Web user service first, then:

```bash
cd "$SIM"
PULLPIRI_NETWORK_MODE=pullpiri \
PULLPIRI_RECEIVER_DIR=/run/pullpiri-qos/network node server.js
```

## 6. Initial browser settings

1. Open `http://10.231.178.206:11832/`. Reset a finished run and wait for Idle.
2. Open CONFIG and confirm the four Model types are selected: `EmergncyLocation`
   (Emergency, 7 Mbps), `VideoPhone` (Realtime, 15 Mbps), `VideoStream`
   (BestEffort, 30 Mbps) and `ADMapDownload` (Deadline, 80 Mbps). Selecting all four
   starts 16 endpoint workers (4 of them are Models deployed through Pullpiri) and three externally created Pods (wireless Simulator, DDS Publisher, DDS Receiver).
   The max rate is the sender (Download) or vehicle (Upload) offered load, not measured goodput or an automatic minimum.
3. Leave Use YAML Min unchecked for the initial test; checking adds an explicit reservation.
4. A selected Deadline Model requires a positive Download MB. Use 1,000 MB to observe
   recovery before the map download finishes.
5. For a deterministic test set 5G Min=Max=100, 4G Min=Max=8, radio intervals=3s,
   DDS speed Min/Max=100/140 km/h, step=3 km/h, distance=10km and playback=1x. Save settings, then Start.
6. Confirm the default Wireless Coverage is **4G → 5G → 4G → 5G**.
   The 300-second scenario has four 75-second segments, with low-to-high transitions
   at 75 and 225 seconds.
7. Check actual received bytes and TPUT as well as allocations. Kernel `verified`
   does not itself prove traffic recovery. Pause/Resume controls the lab clock.
8. Stop/Reset before maintenance and confirm no simulator workers remain.

CONFIG is browser page-memory state and may reset on reload. `config/web.conf`
is a separate persistent listener configuration.
See [Screens and CONFIG](CONFIGURATION.md) for field explanations and dashboard
interpretation. Distinguish allocation targets from measured RX, and API acceptance
from worker readiness.

## 7. Behavior and limits

The product allocator determines targets; PRIO with per-flow TBF enforces ceilings.
Zero allocation maps to 8kbit/s (1,000 bytes/s), not strict zero. Floors are
budgeted, so positive targets can be reduced slightly. Downlink traffic without QoS uses the
capacity left after classified flows; Uplink keeps a 5% reserve (min 1 Mbps) for unclassified traffic.
Unused-bandwidth borrowing is not provided. One approved interface scope supports up to
15 classified flows; PRIO's last band is reserved for unclassified traffic.
PRIO bands are laid out in QoS level order (Emergency, Realtime, Deadline, BestEffort);
within a level they follow registration order.

Headers, packetization, buffers, loss and retransmissions affect payload goodput.
A 1KB/s floor is neither a TCP window nor a guarantee of one ACK per second.
Wireless zero uses 100% netem loss. Immediate recovery after complete outage is
not guaranteed. This example does not validate real map file contents.

## 8. Tests and troubleshooting

```bash
cd "$SIM"
node test_web_units.js
python3 -m unittest test_simulator_config test_demand_reporting test_workload_artifacts \
  test_workload_start test_workload_stop test_yaml_history test_qos_independence
sudo journalctl --no-pager -u pullpiri-qos-simulator.service -n 100
journalctl --user --no-pager -u pullpiri-qos-web.service -n 100
sudo tc -s qdisc show dev "$(sudo podman network inspect pullpiri-wan-ppq-wan-net --format '{{.NetworkInterface}}')"
```

- EADDRNOTAVAIL: configured IP is not local. EADDRINUSE: another listener uses it.
- Backend unavailable: check loopback 50092, installed paths and PyYAML/interpreter.
- Missing QoS client: build binaries or set absolute `PULLPIRI_QOS_CLIENT`.
- Worker startup error: inspect artifact receipts, NodeAgent logs, image and allowlists.
  HTTP artifact acceptance is not readiness.
- Browser automation requires a separately installed Playwright. Generated captures,
  experimental kernel patches are not included.
