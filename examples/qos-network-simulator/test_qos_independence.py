# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
"""Read-only node service availability without Web, simulator or root."""
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import time
import unittest

BIN = Path(__file__).resolve().parents[2] / 'src/target/debug'
CLIENT_BIN = Path(__file__).resolve().parents[2] / 'src/tools/target/debug'

class IndependenceTests(unittest.TestCase):
    def test_empty_service_without_web_or_simulator(self):
        with socket.socket() as listener:
            listener.bind(('127.0.0.1', 0))
            port = listener.getsockname()[1]
        env = dict(os.environ, PULLPIRI_QOS_LISTEN=f'127.0.0.1:{port}',
                   PULLPIRI_QOS_ENDPOINT=f'http://127.0.0.1:{port}',
                   PULLPIRI_QOS_NODE='HPC', PULLPIRI_QOS_NAMESPACES='test',
                   ROCKSDB_SERVICE_URL='http://127.0.0.1:1')
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        config = Path(directory.name) / 'network.json'
        config.write_text(json.dumps({'namespace':'test','egressInterface':'out0','budgetMbps':100}))
        env['PULLPIRI_QOS_CONFIG'] = str(config)
        server = subprocess.Popen([str(BIN/'qos-network-manager')], env=env,
            stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
        try:
            end = time.monotonic()+5
            while True:
                response = subprocess.run([str(CLIENT_BIN/'qos-network-client')],env=env,capture_output=True,text=True)
                if response.returncode == 0: break
                if time.monotonic()>end: self.fail(response.stderr)
                time.sleep(.05)
            state=json.loads(response.stdout)
            self.assertEqual(state['source'],'pullpiri-qos-network-manager')
            self.assertEqual(state['flows'],[])
            self.assertIsNone(state['policy'])
            self.assertIsNone(state['error'])
        finally:
            server.terminate();server.wait(timeout=5);server.stderr.close()

if __name__=='__main__': unittest.main()