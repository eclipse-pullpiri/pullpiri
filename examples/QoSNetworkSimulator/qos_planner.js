/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
'use strict';
const {execFile} = require('node:child_process');
const path = require('node:path');

// Invoke the product Rust allocator, not a second JavaScript implementation.
function plan(input) {
  return new Promise((resolve, reject) => {
    const binary = path.join(__dirname, '../../src/target/debug/qos-network-plan');
    const child = execFile(binary, [], {timeout: 10000, maxBuffer: 256 * 1024}, (error, stdout, stderr) => {
      if (error) return reject(new Error(error.code === 'ENOENT'
        ? 'Build qos-network-plan first: cargo build -p actioncontroller --bin qos-network-plan'
        : (stderr.trim() || 'QoS planner failed')));
      try {resolve(JSON.parse(stdout));} catch {reject(new Error('Invalid planner response'));}
    });
    child.stdin.on('error', () => {}); // Early validation/exec failure is reported above.
    child.stdin.end(JSON.stringify(input));
  });
}
module.exports = {plan};