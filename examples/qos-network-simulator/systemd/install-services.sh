#!/usr/bin/env bash
# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
set -euo pipefail
if [[ $EUID -eq 0 ]]; then echo 'Run as the Web login user; sudo is used only for the system service.' >&2; exit 1; fi
base=$(cd -- "$(dirname -- "$0")/.." && pwd)
node=${PULLPIRI_WORKLOAD_NODE:?Set PULLPIRI_WORKLOAD_NODE to settings.yaml host.name}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
python3 - "$base" "$node" "$tmp" <<'PY'
from pathlib import Path
import sys
base,node,tmp=sys.argv[1:]
if any(c.isspace() for c in base+node):
    raise SystemExit('Installation path and node name must not contain whitespace')
for name in ['pullpiri-qos-web.service','pullpiri-qos-simulator.service']:
    text=(Path(base)/'systemd'/name).read_text()
    text=text.replace('@SIM_DIR@',base)
    text=text.replace('@WORKLOAD_NODE@',node)
    (Path(tmp)/name).write_text(text)
PY
mkdir -p "$HOME/.config/systemd/user"
install -m 644 "$tmp/pullpiri-qos-web.service" "$HOME/.config/systemd/user/"
sudo install -m 644 "$tmp/pullpiri-qos-simulator.service" /etc/systemd/system/
sudo systemctl daemon-reload
systemctl --user daemon-reload
sudo systemctl enable --now pullpiri-qos-simulator.service
systemctl --user enable --now pullpiri-qos-web.service