# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
"""Structured events at external simulator boundaries, independent of product QoS."""
import contextvars
import itertools
import json
import re
import threading
import time
import uuid

INSTANCE = 'simulator-' + uuid.uuid4().hex
START = time.monotonic()
SEQUENCE = itertools.count(1)
OPERATIONS = itertools.count(1)
LOCK = threading.Lock()
CONTEXT = contextvars.ContextVar('simulator_trace', default=None)


def emit(context, source, target, operation, phase, event, payload, began=None):
    with LOCK:
        sequence = next(SEQUENCE)
        value = {'type': 'pullpiri.simulator.event', 'schema_version': 1, 'producer': 'simulator',
            'event_id': f'{INSTANCE}:{sequence}', 'process_instance_id': INSTANCE,
            'correlation_id': context['correlation'], 'parent_correlation_id': context['parent'],
            'sequence': sequence, 'timestamp_unix_ms': int(time.time() * 1000),
            'monotonic_ms': int((time.monotonic() - START) * 1000), 'from': source, 'to': target,
            'operation': operation, 'phase': phase, 'event': event,
            'level': 'ERROR' if phase == 'error' else 'OK' if phase == 'return' else 'INFO',
            'duration_ms': (time.monotonic() - began) * 1000 if began is not None else None,
            'payload': payload}
        print('PULLPIRI_QOS_SIM_EVENT ' + json.dumps(value, allow_nan=False), flush=True)


def context(parent=None, started_ms=None):
    if parent is not None and not re.fullmatch(r'[A-Za-z0-9:_-]{1,160}', parent):
        raise ValueError('Invalid parent correlation identifier')
    now = int(time.time() * 1000)
    began = int(started_ms) if started_ms is not None else now
    if not now - 300_000 <= began <= now + 1000:
        raise ValueError('Invalid trace command timestamp')
    return {'correlation': f'{INSTANCE}-op-{next(OPERATIONS)}', 'parent': parent, 'started_ms': began}


def command(action, data, function, parent=None, started_ms=None):
    current = context(parent, started_ms)
    token = CONTEXT.set(current)
    began = time.monotonic()
    emit(current, 'SimulatorControl', 'SimulatorControl', 'SimulatorCommand', 'request', 'CommandReceived', {'action': action, **data})
    try:
        result = function()
        emit(current, 'SimulatorControl', 'SimulatorControl', 'SimulatorCommand', 'return', 'CommandSucceeded',
             {'action': action, 'status': result['status']}, began)
        return result
    except Exception as error:
        emit(current, 'SimulatorControl', 'SimulatorControl', 'SimulatorCommand', 'error', 'CommandFailed',
             {'action': action, 'error_type': type(error).__name__}, began)
        raise
    finally:
        CONTEXT.reset(token)


def call(source, target, operation, data, function, summary=lambda _: {}):
    current = CONTEXT.get() or context()
    token = CONTEXT.set(current)
    began = time.monotonic()
    emit(current, source, target, operation, 'request', 'CallStarted', data)
    try:
        result = function()
        emit(current, target, source, operation, 'return', 'CallSucceeded', {**data, **summary(result)}, began)
        return result
    except Exception as error:
        emit(current, target, source, operation, 'error', 'CallFailed', {**data, 'error_type': type(error).__name__}, began)
        raise
    finally:
        CONTEXT.reset(token)
