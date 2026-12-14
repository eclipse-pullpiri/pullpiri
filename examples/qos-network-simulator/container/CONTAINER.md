<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
SPDX-License-Identifier: Apache-2.0
-->

# Running QoSNetworkSimulator with Podman

The Web and SimulatorControl run in **one privileged control container**. It is a
packaging convenience, not a sandbox: the container uses the host's network
namespaces, `tc`, iptables and Podman.

## Still required on the host

- Linux, root (`sudo`), Podman 4+, kernel netns/veth/bridge/PRIO/TBF/netem (BBR if selected).
- A running Pullpiri platform (apiserver, ActionController, NodeAgent) with
  `systemd/30-runtime-pods.conf` applied, and `/etc/pullpiri/settings.yaml`.
- The root Podman socket `/run/podman/podman.sock` (`systemctl enable --now podman.socket`).

## Quick start

```bash
cd examples/qos-network-simulator/container
./build-images.sh          # control, qos-manager (localhost/pullpiri:qos-tbf), vehicle-dds, worker
./run.sh up                # creates ppq-* namespaces when missing, starts the container
./run.sh status
# open http://localhost:11832
./run.sh logs
./run.sh down
```

`run.sh` subcommands: `up | down | restart | logs | status | shell | lab-setup | lab-cleanup`.

The QoS Manager container (`pullpiri-qosnetworkmanager`) is still started by the
platform installer (`PULLPIRI_QOS=on`); `build-images.sh` only builds its image.

## Environment variables

| Variable | Default | Meaning |
|---|---|---|
| `PULLPIRI_WORKLOAD_NODE` | `host.name` of settings.yaml | Node name used in generated Packages |
| `LISTEN_URL` | `http://localhost:11832` | Web origin; overrides `config/web.conf` |
| `PPQ_AUTO_SETUP` | `1` (`run.sh`) | Create lab namespaces when missing |
| `PODMAN_SOCKET`, `SETTINGS`, `IMAGE` | see `run.sh` | Host paths / image tag |

The Web has **no authentication**. Keep `localhost` unless the network is access-controlled.

## Podman kube YAML

Edit node name and `LISTEN_URL` in `pullpiri-qos-sim.kube.yaml`, then:

```bash
./run.sh lab-setup
sudo podman kube play pullpiri-qos-sim.kube.yaml
sudo podman kube down pullpiri-qos-sim.kube.yaml
```

Kube YAML cannot set mount propagation, so create the namespaces first
(`lab-setup`) and keep `PPQ_AUTO_SETUP=0`.

## Limits

- Journal trace: the container logs to the host journal (`CONTAINER_NAME=pullpiri-qos-sim`).
  `run.sh` sets `PULLPIRI_QOS_SIM_CONTAINER` so the `simulator` and `web` trace sources read that
  container instead of the systemd units. The QoS Manager and platform sources are unchanged
  (`pullpiri-qosnetworkmanager`, `pullpiri-*` containers). Without the variable the systemd units are read.
- The systemd services `pullpiri-qos-web` / `pullpiri-qos-simulator` are not needed; do not run them with this container (ports 50092/11832). Disable them: `systemctl --user disable pullpiri-qos-web.service`, `sudo systemctl disable pullpiri-qos-simulator.service`.
- After reboot `/run/netns` is cleared; `run.sh up` recreates the namespaces.
- Only the Web/SimulatorControl are containerized; the platform is not.
