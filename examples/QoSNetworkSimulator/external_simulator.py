# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
"""Web-owned simulator lifecycle; no Simulator extension in Pullpiri."""
import json
import subprocess
import demo_events

def command(*args):
    result = subprocess.run(['podman', *args], capture_output=True, text=True, timeout=60)
    if result.returncode:
        raise RuntimeError(result.stderr.strip())
    return result.stdout

def submit(artifact, action):
    model=artifact['model']; name=model['metadata']['name']
    labels=dict(model['metadata']['annotations'])
    labels['io.pullpiri.annotations.model']=name
    if labels.get('io.pullpiri.role')!='simulate' or labels.get('io.pullpiri.network-namespace')!='ppq-wireless':
        raise ValueError('Only the external wireless Simulator is supported')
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
        args=['run','-d','--pod',name,'--name',name+'_worker','--network','ns:/run/netns/ppq-wireless',
              '--read-only','--security-opt','no-new-privileges','--cap-drop','ALL','--cap-add','NET_ADMIN',
              '-v',telemetry+':/telemetry:rw']
        for k,v in labels.items():args+=['--label',f'{k}={v}']
        try: command(*args,worker['image'],*worker['command'],*worker['args'])
        except Exception:
            command('pod','rm','--force',name)
            raise
    return demo_events.call('DemoControl','ExternalSimulator','Simulator'+action.title(),
                            {'run_id':labels['io.pullpiri.run']},execute,lambda _:{'external':True})
