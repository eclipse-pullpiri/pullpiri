<!--
SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
SPDX-License-Identifier: Apache-2.0
-->

# Submitted YAML

[한국어](YAML_VIEW_KO.md)

## Open a Request

Select **API Server** in Overview, then open **Internal**. YAML name buttons appear
in the request list. Select one to open its content in a dialog; use Close or Esc
to dismiss it. **Refresh YAML list** reloads recent entries without overwriting an
already open request when telemetry updates.

## Count Models and Requests Separately

The example has four Model types: `EmergncyLocation`, `VideoPhone`, `VideoStream`
and `ADMapDownload`. With all selected, each type has a sender and receiver in
Original and QoS, but only the QoS-branch Model of each type is launched through Pullpiri: **4 Model launch requests**.
Each request contains four YAML documents: Scenario, Network, Package and Model. The number of
documents does not depend on the number of Model types. Terminate requests are recorded separately.

Three external Simulator Pods (wireless, DDS publisher, DDS receiver) are created
directly by the example, as are the other 12 sender/receiver workers, making 19 experiment workers. They are not submitted to the artifact API. A reconstructed
Simulator manifest is therefore not evidence of an API request. Selecting fewer
Model types reduces the number of endpoint requests.

## Locate QoS Requirements

Only the QoS-branch vehicle-side Models (receivers for Download, senders for Upload) declare the Network
document `spec.wanQoS`. Original workers and the other endpoints do not. No QoS Policy document or Package policy reference is created. WAN scope comes from the
`kind: Network` (`networkType: wan`) document sent with each QoS Model.

Color highlighting helps locate relevant fields without changing stored or sent
YAML. A receive-demand annotation alone does not enable QoS. For Deadline Models,
the declaration expresses a completion target: **completion by the deadline is
not guaranteed**.

## Distinguish Receipts from Reconstruction

- `launch` / `terminate` identifies the requested lifecycle action.
- `sending`, `accepted` and `failed` describe transmission/API acceptance.
- `accepted` is not proof of Pod readiness, internal stored state or actual traffic.
- If no outbound text was captured, the Web can reconstruct YAML from the current
  manifest and labels it separately. It cannot recover exact submitted text,
  acceptance or submission time. Already cleaned-up Models may be absent.

## Storage and Access

Exact outbound YAML is retained in `PULLPIRI_RECEIVER_DIR/yaml-submissions.json`,
up to 100 entries. The code default is `/run/pullpiri/network/yaml-submissions.json`;
check the service environment for the deployed directory. Successful Reset clears
the view and SimulatorControl's stored receipts. `/run` may be cleared on reboot.
The Web is unauthenticated and stores complete request content: restrict access
to trusted lab clients. YAML inspection is provided by the Web and SimulatorControl.