# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
"""Bounded Web-owned history of exact outbound artifact YAML, not native state."""
import os
from pathlib import Path
import json
import threading
import time
import uuid
import yaml
from worker_control import write_json

LOCK = threading.RLock()
LIMIT = 100


def record(text):
    documents = [doc for doc in yaml.safe_load_all(text) if isinstance(doc, dict)]
    scenario = next((doc for doc in documents if doc.get('kind') == 'Scenario'), {})
    names = [str((doc.get('metadata') or {}).get('name', doc.get('kind', 'YAML'))) for doc in documents]
    entry = {'id': str(uuid.uuid4()), 'name': str((scenario.get('metadata') or {}).get('name', names[0] if names else 'YAML')) + '.yaml',
        'resources': list(dict.fromkeys(names)), 'action': (scenario.get('spec') or {}).get('action'),
        'submittedUnixMs': int(time.time() * 1000), 'status': 'sending', 'error': None, 'yaml': text}
    with LOCK:
        path = Path(os.environ.get('PULLPIRI_RECEIVER_DIR', '/run/pullpiri/network')) / 'yaml-submissions.json'
        path.parent.mkdir(parents=True, exist_ok=True)
        history = json.loads(path.read_text()) if path.exists() else []
        write_json(path, (history + [entry])[-LIMIT:])
    return path, entry['id']


def finish(receipt, error=None):
    path, identifier = receipt
    with LOCK:
        history = json.loads(path.read_text())
        for entry in history:
            if entry['id'] == identifier:
                entry.update(status='failed' if error else 'accepted', error=error)
        write_json(path, history)


def clear(directory):
    with LOCK:
        write_json(Path(directory) / 'yaml-submissions.json', [])