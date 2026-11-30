/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
'use strict';
const assert=require('node:assert/strict');
const {parse,load}=require('./web_config');
assert.deepEqual(parse('# listen_url=http://elsewhere:1\n'),{host:'localhost',port:11832,url:'http://localhost:11832'});
assert.equal(load().url,'http://10.231.178.206:11832');
for(const text of ['other=x','listen_url=https://localhost:11832','listen_url=http://a/a','listen_url=http://a\nlisten_url=http://b','listen_url=http://u:p@a'])assert.throws(()=>parse(text));
console.log('PASS: web configuration defaults, configured URL, validation');