# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
FROM docker.io/library/python:3.12-slim-bookworm
RUN apt-get update && apt-get install -y --no-install-recommends iproute2 && rm -rf /var/lib/apt/lists/*
COPY traffic_gen.py wireless_network_simulator.py worker_control.py /app/
# Product PodSpec uses /usr/bin/python3; this image owns its runtime.
RUN ln -sf /usr/local/bin/python3 /usr/bin/python3
ENV PYTHONDONTWRITEBYTECODE=1
