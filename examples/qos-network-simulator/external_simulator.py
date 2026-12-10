# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
"""Web-owned simulator lifecycle; no Simulator extension in Pullpiri."""
import json
import subprocess
import simulator_events

# Each external Pod joins only its own namespace; only the radio needs NET_ADMIN for tc.
NAMESPACES = {'simulate': 'ppq-wireless', 'vehicle-receive': 'ppq-vehicle-rx', 'vehicle-publish': 'ppq-vehicle-tx'}
# Comparison TCP workers that are not Pullpiri Models (Original pair and QoS sender).
TCP_NAMESPACES = {'ppq-original-source', 'ppq-original', 'ppq-qos-source'}

def command(*args):
    result = subprocess.run(['podman', *args], capture_output=True, text=True, timeout=60)
    if result.returncode:
        raise RuntimeError(result.stderr.strip())
    return result.stdout

def submit(artifact, action):
    model=artifact['model']; name=model['metadata']['name']
    labels=dict(model['metadata']['annotations'])
    labels['io.pullpiri.annotations.model']=name
    role=labels.get('io.pullpiri.role')
    namespace=NAMESPACES.get(role)
    if role in ('send','receive') and labels.get('io.pullpiri.network-namespace') in TCP_NAMESPACES:
        namespace=labels['io.pullpiri.network-namespace']
    if not namespace or labels.get('io.pullpiri.network-namespace')!=namespace:
        raise ValueError('Only external Simulators and non-Pullpiri comparison workers are supported')
    def execute():
        if action=='terminate':
            # Refuse an unrelated Pod with a colliding name.
            exists=subprocess.run(['podman','pod','exists',name]).returncode==0
            if exists:
                pod=json.loads(command('pod','inspect',name))
                if isinstance(pod,list):pod=pod[0]
                if (pod.get('Labels') or {}).get('io.pullpiri.run')!=labels['io.pullpiri.run']:
                    raise RuntimeError('Simulator Pod ownership mismatch')
                command('pod','rm','--force',name)
            return
        if action!='launch': raise ValueError('Unsupported Simulator action')
        args=['pod','create','--name',name,'--infra=false']
        for k,v in labels.items(): args+=['--label',f'{k}={v}']
        command(*args)
        worker=model['spec']['containers'][0]
        telemetry=next(v['hostPath']['path'] for v in model['spec']['volumes'] if v['name']=='telemetry')
        args=['run','-d','--pod',name,'--name',name+'_worker','--network','ns:/run/netns/'+namespace,
              '--read-only','--security-opt','no-new-privileges','--cap-drop','ALL',
              *(['--cap-add','NET_ADMIN'] if role=='simulate' else []),
              '-v',telemetry+':/telemetry:rw']
        for k,v in labels.items():args+=['--label',f'{k}={v}']
        try: command(*args,worker['image'],*worker['command'],*worker['args'])
        except Exception:
            command('pod','rm','--force',name)
            raise
    return simulator_events.call('SimulatorControl','ExternalSimulator','Simulator'+action.title(),
                            {'run_id':labels['io.pullpiri.run']},execute,lambda _:{'external':True})
