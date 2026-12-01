<!--
SPDX-FileCopyrightText: Copyright 2024 LG Electronics Inc.

SPDX-License-Identifier: Apache-2.0
-->

<div align="center">
    <img alt="Shows Pullpiri logo" src="doc/assets/logo/pullpiri_p.png"
        width="50%"
    />
</div>
<br>

# PULLPIRI

[![Build status](https://github.com/eclipse-pullpiri/pullpiri/actions/workflows/build.yml/badge.svg?branch=main)](https://github.com/eclipse-pullpiri/pullpiri/actions/workflows/build.yml)

The main goal of PULLPIRI project is to develop an efficient vehicle service
orchestrator framework to realize the potential benefits of cloud native
technologies for in-vehicle services and applications. In this direction,
PULLPIRI shall ensure the activation of pre-defined use case scenarios or
policies in a well-organized and streamlined fashion depending upon the various
contexts of vehicle status, environment, connected devices and service
requirements. PULLPIRI shall enable the deployment of vehicle scenarios and
policies in short development cycle by reducing the development lead time. In
addition, it provides necessary management framework for the deployment of
micro services as per the requirements of vehicle applications and thus saving
the integration costs, time, and efforts.

## Features

- **Package Service on Cloud**  
: Compose an application by combining services  
: Define service relationships, select execution location  
: Application Model Structure (Redundant Structure, Monitoring, Proxy, Etc.)

- **Service Orchestrator on Vehicle**  
: Execute scenarios depending on vehicle status  
: Determination of Service Transition Time (Start, Stop, Restart, Switching, Etc.)  
: Manager text-defined scenarios and policies (Supports UX updates after release)

## Optional network QoS (this branch)

- [Network QoS guide: priorities, configuration, and backward compatibility](doc/guides/network-qos.md)
- [Validation results and source audit](doc/guides/network-qos.md#validation-results-and-source-audit)
- [QoSNetworkSimulator example](examples/QoSNetworkSimulator/README.md)
- [Example CONFIG and standalone verification](examples/QoSNetworkSimulator/CONFIGURATION.md)

## Out of Scope

The PULLPIRI project does not cover several features, including implementations
for basic controlling services like launch, stop, create, or delete, deployment
or retrieval of workloads from a cloud registry, management of
non-containerized services, and functional areas supported by general container
runtime and systemd.

## Getting started

Refer to [Getting Started](/doc/guides/getting-started.md).

## Development

Refer to [Development](/doc/guides/developments.md).

## License

The [LICENSES](/LICENSES) directory contains all the licenses used by the
PULLPIRI Project.  
Pullpiri itself uses the [Apache-2.0](/LICENSES/Apache-2.0.txt) license.

For detail, refer to [license-readme](/LICENSES/README.md).

## How to Get Involved

To contribute to this project, please review the contribution guidelines and join the conversation.
- [Contribution guidelines](/contribution/guidelines-en.md)
- [Weekly meeting (Microsoft Teams)](https://teams.microsoft.com/meet/46052781724289?p=v7AILMRZryXY01ApNs)

Meeting minutes and announcements are posted here:
- [Meeting minutes (2026)](https://github.com/eclipse-pullpiri/pullpiri/discussions/477)

<!-- markdownlint-disable-file MD033 no-inline-html -->
<!-- markdownlint-disable-file MD041 first-line-heading -->
