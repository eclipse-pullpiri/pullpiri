<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
SPDX-License-Identifier: Apache-2.0
-->

# Installation and initial configuration

## 1. Scope and prerequisites

This example requires a working Linux Pullpiri deployment with the QoS changes in
this branch. It does not install the complete platform, database or NodeAgent.
Use an authorized lab host, back up service/container definitions, and stop all
example workers before changing the deployment.

Required: Node.js 18+, Python 3 with PyYAML 6.x, Podman, systemd, iproute2,
ethtool, and the repository's Rust build dependencies. Kernel network namespaces,
veth, bridge, PRIO, TBF, netem, u32 and matchall classifiers must be available.
BBR must be available if selected in `demo-wireless.yaml`.
The normal Web backend uses Node built-ins; npm installation is not required.
Only optional browser tests require Playwright.

The current checkout is:

```bash
export REPO="$(git rev-parse --show-toplevel)"
export SIM="$REPO/examples/QoSNetworkSimulator"
cd "$SIM"
node --version
python3 -c 'import yaml; print(yaml.__version__)'
```

On another host set REPO to that checkout's absolute path. Install requirements
into the Python interpreter used by DemoControl. For an isolated environment:

```bash
python3 -m venv "$SIM/.venv"
"$SIM/.venv/bin/pip" install -r "$SIM/requirements.txt"
```

The supplied service uses `/usr/bin/python3`; change its ExecStart to the virtual
environment's interpreter if using one. Container workers use their own image.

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

Browser API/SSE requests use the same origin. Internal DemoControl and QoS RPC
endpoints remain loopback-only, on ports 50092 and 50093 respectively.
The Web has **no authentication or TLS**. Restrict port 11832 to authorized lab
clients using the host/network firewall; do not expose it to the Internet.

## 3. Build the workers and QoS executor

```bash
cd "$REPO/src"
cargo build --locked -p actioncontroller --bin qos-network-manager --bin qos-network-client --bin qos-network-plan
cd "$REPO"
sudo podman build -t localhost/pullpiri-qos-worker:v1 \
  -f "$SIM/worker-image/Dockerfile" "$SIM"
sudo podman build -t localhost/pullpiri:qos-tbf \
  -f "$SIM/deploy/Dockerfile.qos-manager" "$REPO"
# DDS Simulator (Publisher/Receiver Pods): separate Cargo workspace
cd "$SIM/ddsSimulator" && cargo build --release
sudo podman build -t localhost/pullpiri-qos-vehicle-dds:v1 -f Dockerfile .
```

The second image contains the node-local executor only. Deploy the branch's
ActionController registration, NodeAgent namespace support and artifact API using
the existing platform procedure; these build commands do not update them.

When replacing the existing QoS manager container, preserve its pod, capabilities,
security configuration, loopback RPC connectivity, environment and mounts:

| Setting | Required value or purpose |
|---|---|
| `PULLPIRI_QOS_NODE` | `/etc/pullpiri/settings.yaml` host.name |
| `PULLPIRI_QOS_NAMESPACES` | `ppq-managed-input` |
| `PULLPIRI_QOS_CAPACITY_FILE` | `/observations/capacity.json` |
| `PULLPIRI_QOS_CONFIG` | `/etc/pullpiri/qos-network.json` (read-only container mount) |
| `/run/netns` bind mount | Authorized namespace access |
| `/etc/pullpiri/settings.yaml:ro` | Node identity and platform settings |
| `/run/pullpiri-qos/network:/observations:ro` | Capacity observation directory |

Grant only required privileges and use the built image when creating the container.

The QoSManager configuration is not a Policy resource. Install this example on the host, mount it read-only in the manager container, and set `PULLPIRI_QOS_CONFIG=/etc/pullpiri/qos-network.json`. Add the environment variable and mount to the existing container definition. Model QoS values remain in Model YAML.

```bash
sudo install -m 644 "$SIM/config/qos-network.json" /etc/pullpiri/qos-network.json
# Container options:
# -e PULLPIRI_QOS_CONFIG=/etc/pullpiri/qos-network.json
# -v /etc/pullpiri/qos-network.json:/etc/pullpiri/qos-network.json:ro
```

## 4. Prepare the isolated lab network

```bash
sudo ip netns list
```

Expected names: `ppq-original-source`, `ppq-managed-source`, `ppq-wireless`,
`ppq-original-input`, `ppq-managed-input`, `ppq-original`, `ppq-managed`, plus the
dedicated DDS path `ppq-vehicle-tx` / `ppq-vehicle-rx` (`10.254.0.0/30`, not shaped).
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
The QoS executor's input-namespace allowlist is separate from the worker allowlist.

QoSManager does not delete non-owned root qdiscs. Use a dedicated interface and check for conflicting queues. No custom kernel module is required.

## 5. Install and start services

Read host.name from `/etc/pullpiri/settings.yaml` (`aovran` on this host).
Run the helper as the login user, not root:

```bash
cd "$SIM"
PULLPIRI_WORKLOAD_NODE=aovran bash systemd/install-services.sh
sudo systemctl restart pullpiri-demo-control.service
systemctl --user restart pullpiri-qos-web.service
sudo systemctl --no-pager status pullpiri-demo-control.service
systemctl --user --no-pager status pullpiri-qos-web.service
curl -fsS http://127.0.0.1:50092/state
curl -fsS http://10.231.178.206:11832/api/state
```

The helper renders paths from its own location. It installs the system DemoControl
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
   launches 16 endpoint Models and three externally managed Pods (wireless Simulator, DDS Publisher, DDS Receiver).
   Required RX is source offered load, not measured goodput or an automatic minimum.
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
8. Stop/Reset before maintenance and confirm no demo workers remain.

CONFIG is browser page-memory state and may reset on reload. `config/web.conf`
is a separate persistent listener configuration.
See [Screens and CONFIG](CONFIGURATION.md) for field explanations and dashboard
interpretation. Distinguish allocation targets from measured RX, and API acceptance
from worker readiness.

## 7. Behavior and limits

The product allocator determines targets; PRIO with per-flow TBF enforces ceilings.
Zero allocation maps to 8kbit/s (1,000 bytes/s), not strict zero. Floors and the
1kbit/s unclassified band are budgeted, so positive targets can be reduced slightly.
Unused-bandwidth borrowing is not provided. One approved interface scope supports up to
15 classified flows; PRIO's last band is reserved for unclassified traffic.
PRIO band order follows registration order, not a separate QoS-level scheduler;
Model priority is expressed by the product's allocation calculation.

Headers, packetization, buffers, loss and retransmissions affect payload goodput.
A 1KB/s floor is neither a TCP window nor a guarantee of one ACK per second.
Wireless zero uses 100% netem loss. Immediate recovery after complete outage is
not guaranteed. This example does not validate real map file contents.

## 8. Tests and troubleshooting

```bash
cd "$SIM"
node test_web_config.js
python3 -m unittest test_demo_config test_demand_reporting test_workload_artifacts \
  test_workload_start test_workload_stop test_yaml_history test_qos_independence
sudo journalctl --no-pager -u pullpiri-demo-control.service -n 100
journalctl --user --no-pager -u pullpiri-qos-web.service -n 100
sudo ip netns exec ppq-managed-input tc -s qdisc show dev out0
```

- EADDRNOTAVAIL: configured IP is not local. EADDRINUSE: another listener uses it.
- Backend unavailable: check loopback 50092, installed paths and PyYAML/interpreter.
- Missing QoS client: build binaries or set absolute `PULLPIRI_QOS_CLIENT`.
- Worker startup error: inspect artifact receipts, NodeAgent logs, image and allowlists.
  HTTP artifact acceptance is not readiness.
- Browser automation requires a separately installed Playwright. Generated captures,
  experimental kernel patches are not included.
