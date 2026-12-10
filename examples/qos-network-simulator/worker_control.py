# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
"""External simulator worker pause acknowledgement and atomic telemetry."""
import json
import os
from pathlib import Path
import time


def write_json(path, value):
    path = Path(path)
    temporary = path.with_name(path.name + f'.{os.getpid()}.tmp')
    temporary.write_text(json.dumps(value))
    os.replace(temporary, path)


class Clock:
    def __init__(self, marker, worker, start_gate=None):
        self.marker = Path(marker)
        self.ack = Path(str(marker) + '.' + worker + '.ack')
        self.elapsed = 0.0
        self.last = time.monotonic()
        self.start_gate = Path(start_gate) if start_gate else None

    def update(self, before_ack=None):
        now = time.monotonic()
        paused = self.marker.exists()
        if paused:
            if before_ack is not None and not self.ack.exists():
                before_ack()
            self.ack.touch()
        else:
            self.ack.unlink(missing_ok=True)
            if not self.start_gate or not self.start_gate.exists():
                self.elapsed += now - self.last
        self.last = now
        return paused or bool(self.start_gate and self.start_gate.exists())
