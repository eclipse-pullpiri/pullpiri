/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
//! Provide observation and state commands without exposing workload lifecycle control.
// Use the async runtime for node-local RPC calls.
#[tokio::main]
async fn main()->Result<(),Box<dyn std::error::Error>> {
    let endpoint=std::env::var("PULLPIRI_QOS_ENDPOINT").unwrap_or_else(|_|"http://127.0.0.1:50093".into());
    let uri:tonic::transport::Uri=endpoint.parse()?;
    // Restrict endpoints to loopback until authenticated remote transport is available.
    if !matches!(uri.host(),Some("127.0.0.1"|"localhost"|"[::1]")) || uri.scheme_str()!=Some("http") {return Err("Loopback QoS endpoint required".into());}
    let mut c=common::qosnetwork::qos_network_connection_client::QosNetworkConnectionClient::connect(endpoint).await?;
    let args:Vec<String>=std::env::args().skip(1).collect();
    // Allow state queries and explicit demand reports, not lifecycle bypasses.
    let state=if args.is_empty() {
        c.get_state(common::qosnetwork::StateRequest{}).await?.into_inner()
    // Read raw observations from stdin rather than command-line arguments.
    } else if args.len()==1 && args[0]=="--report-observations" {
        use std::io::Read;
        let mut raw=String::new();
        std::io::stdin().take(65537).read_to_string(&mut raw)?;
        if raw.len()>65536 {return Err("Observation batch exceeds 64 KiB".into());}
        let _:common::qos_observation::ObservationBatch=serde_json::from_str(&raw)?;
        c.report_observations(common::qosnetwork::ObservationBatch{json:raw}).await?.into_inner()
    } else if args.len()==3 && args[0]=="--report-demand" {
        c.report_demand(common::qosnetwork::DemandReport{model_id:args[1].clone(),demand_mbps:args[2].parse()?}).await?.into_inner()
    } else { return Err("Usage: qos-network-client [--report-observations | --report-demand MODEL MBPS]".into()); }; // Retain single-demand compatibility; Deadline requires observation batches.
    println!("{}",state.json);
    Ok(())
}
