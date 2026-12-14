/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
'use strict';
const fs=require('node:fs');
const path=require('node:path');
function parse(text){
  let value='http://localhost:11832',seen=false;
  for(const raw of text.split(/\r?\n/)){
    const line=raw.trim();if(!line||line.startsWith('#'))continue;
    const match=/^listen_url=(\S+)$/.exec(line);
    if(!match||seen)throw new Error('Expected one listen_url entry');
    value=match[1];seen=true;
  }
  const url=new URL(value);
  if(url.protocol!=='http:'||url.username||url.password||url.pathname!=='/'||url.search||url.hash)
    throw new Error('listen_url must be an HTTP origin');
  const port=Number(url.port||80);
  if(!Number.isInteger(port)||port<1||port>65535)throw new Error('Invalid port');
  return {host:url.hostname,port,url:url.origin};
}
function load(filename=process.env.PULLPIRI_WEB_CONFIG||path.join(__dirname,'config/web.conf')){
  // Container convenience: LISTEN_URL takes precedence over the file (same validation).
  if(process.env.LISTEN_URL)return parse('listen_url='+process.env.LISTEN_URL);
  return parse(fs.readFileSync(filename,'utf8'));
}
module.exports={parse,load};