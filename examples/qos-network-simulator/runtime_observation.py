# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
"""Bounded read-only runtime observations; these are not captured RPC events."""
import subprocess
import time

COMPONENTS = ['apiserver','filtergateway','actioncontroller','statemanager','policymanager',
              'resourcemanager','monitoringserver','settingsservice','logservice','rocksdbservice','qosnetworkmanager']

def run(args):
    result=subprocess.run(args,capture_output=True,text=True,timeout=3)
    if result.returncode:
        raise RuntimeError(result.stderr.strip()[:200] or 'Observation failed')
    return result.stdout+result.stderr

def collect():
    nodes=[]
    for component in COMPONENTS:
        name='pullpiri-'+component
        item={'name':component,'source':'podman inspect/logs','observedUnixMs':int(time.time()*1000)}
        try:
            item['status']=run(['podman','inspect','--format','{{.State.Status}}',name]).strip()
            # Container logs are raw observations; never infer inter-node calls.
            item['logs']=run(['podman','logs','--tail','3',name])[-3000:]
        except (RuntimeError,subprocess.TimeoutExpired) as error:
            item.update(status='Unavailable',error=str(error)[:200],logs='')
        nodes.append(item)
    for name,unit,user in [('SimulatorControl','pullpiri-qos-simulator.service',False),
                            ('NodeAgent','pullpiri-nodeagent.service',False),
                            ('WebServer','pullpiri-web.service',True)]:
        args=['journalctl','--no-pager','-n','3','-o','cat']
        args += ['_SYSTEMD_USER_UNIT='+unit] if user else ['-u',unit]
        try: nodes.append({'name':name,'source':'journald','status':'Log observation','logs':run(args)[-3000:]})
        except (RuntimeError,subprocess.TimeoutExpired) as error:
            nodes.append({'name':name,'status':'Unavailable','source':'journald','error':str(error)[:200]})
    return nodes