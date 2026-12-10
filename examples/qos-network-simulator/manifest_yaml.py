# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
"""Read-only compatibility view for runs started before YAML receipt capture."""
import hashlib
import json
import sys
from workload_artifacts import render


def reconstruct(artifacts):
    entries = []
    for artifact in artifacts:
        text = render(artifact, 'launch')
        name = artifact['scenario']['metadata']['name']
        entries.append({'id': 'manifest-' + hashlib.sha256(text.encode()).hexdigest(),
            'name': name + '.yaml', 'resources': [name], 'action': 'launch',
            'submittedUnixMs': None, 'status': 'reconstructed', 'error': None,
            'source': 'web-manifest-reconstruction', 'yaml': text})
    return entries


if __name__ == '__main__':
    print(json.dumps(reconstruct(json.load(sys.stdin))))