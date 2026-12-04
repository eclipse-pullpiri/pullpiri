/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
//! Let ActionController own QoS lifecycle independently of Web.
use common::spec::artifact::network::qos::binding::ModelRegistration;
use common::spec::artifact::network::qos::types::WanQos;
use common::spec::artifact::package::ModelInfo;
use common::spec::artifact::Network;

// Use a separate node-local QoS service endpoint by default.
fn endpoint() -> String {
    std::env::var("PULLPIRI_QOS_ENDPOINT").unwrap_or_else(|_| "http://127.0.0.1:50093".into())
}

/// Returns the WAN Network a Model is attached to via `resources.network`, if it is `type: wan`.
/// Non-WAN or missing Networks keep the legacy path (no QoS, existing vehicle-network handling).
pub async fn wan_network(model_info: &ModelInfo) -> common::Result<Option<Network>> {
    let Some(name) = model_info.get_resources().get_network() else {
        return Ok(None);
    };
    let Ok(raw) = common::kvstore::get(&format!("Network/{name}")).await else {
        return Ok(None);
    };
    let network: Network = serde_yaml::from_str(&raw)?;
    Ok(network.get_wan()?.is_some().then_some(network))
}

/// Builds one QoS registration per declared WAN direction (Downlink / Uplink).
/// Omitted `wanQoS` is registered as BestEffort Downlink, so omission never lowers priority.
pub fn registrations(
    model_info: &ModelInfo,
    network: &Network,
) -> common::Result<Vec<ModelRegistration>> {
    let Some(wan) = network.get_wan()? else {
        return Ok(Vec::new());
    };
    let qos = model_info
        .get_wan_qos()
        .cloned()
        .unwrap_or_else(WanQos::best_effort);
    let mut result = Vec::new();
    for (direction, flow) in qos.flows() {
        let registration = ModelRegistration {
            model_id: model_info.get_name(),
            node: model_info.get_node(),
            qos: flow,
            direction,
            network: wan.clone(),
        };
        registration.validate()?;
        result.push(registration);
    }
    Ok(result)
}

// Record registration success only after the actual RPC completes.
pub async fn register(registration: &ModelRegistration) -> common::Result<()> {
    let result: common::Result<()> = async {
        let mut client =
            common::qosnetwork::qos_network_connection_client::QosNetworkConnectionClient::connect(
                endpoint(),
            )
            .await?;
        client
            .register_model(common::qosnetwork::ModelRegistration {
                registration_json: serde_json::to_string(registration)?,
            })
            .await?;
        Ok(())
    }
    .await;
    match &result {
        Ok(()) => common::logd!(
            3,
            "QoS RegisterModel ok: {} ({:?})",
            registration.model_id,
            registration.direction
        ),
        Err(e) => common::logd!(
            5,
            "QoS RegisterModel failed: {} ({:?}): {}",
            registration.model_id,
            registration.direction,
            e
        ),
    }
    result
}

// Release reservations and classifiers when a Model terminates.
pub async fn remove(model_id: &str) -> common::Result<()> {
    let mut client =
        common::qosnetwork::qos_network_connection_client::QosNetworkConnectionClient::connect(
            endpoint(),
        )
        .await?;
    client
        .remove_model(common::qosnetwork::ModelRemoval {
            model_id: model_id.into(),
        })
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use common::spec::artifact::package::ModelInfo;
    const BASE: &str = "name: app\nnode: HPC\nresources: {volume: null, network: null}\n";

    const WAN: &str = "apiVersion: v1\nkind: Network\nmetadata: {name: cellular-wan}\nspec: {type: wan, uplink: wwan0, subnet: 10.200.0.0/24, gateway: 10.200.0.1, budgetMbps: 100}\n";

    #[test]
    fn wan_model_registers_declared_or_best_effort_qos() {
        let network: common::spec::artifact::Network = serde_yaml::from_str(WAN).unwrap();
        let base = BASE.replace("network: null", "network: cellular-wan");
        let declared: ModelInfo = serde_yaml::from_str(&format!(
            "{base}wanQoS: {{level: Emergency, targetBandwidthMbps: 7}}\n"
        ))
        .unwrap();
        let r = &super::registrations(&declared, &network).unwrap()[0];
        assert_eq!(
            (
                r.model_id.as_str(),
                r.node.as_str(),
                r.qos.target_bandwidth_mbps
            ),
            ("app", "HPC", Some(7))
        );
        assert_eq!(
            (r.network.name.as_str(), r.direction),
            (
                "cellular-wan",
                common::spec::artifact::network::qos::types::Direction::Downlink
            )
        );
        let up_net: common::spec::artifact::Network = serde_yaml::from_str(
            &WAN.replace("budgetMbps: 100", "budgetMbps: 100, uplinkMbps: 20"),
        )
        .unwrap();
        let both: ModelInfo = serde_yaml::from_str(&format!("{base}wanQoS: {{level: Realtime, downlink: {{targetBandwidthMbps: 7}}, uplink: {{targetBandwidthMbps: 3}}}}\n")).unwrap();
        let regs = super::registrations(&both, &up_net).unwrap();
        assert_eq!(
            regs.iter().map(|r| r.direction).collect::<Vec<_>>(),
            [
                common::spec::artifact::network::qos::types::Direction::Downlink,
                common::spec::artifact::network::qos::types::Direction::Uplink
            ]
        );
        assert!(
            super::registrations(&both, &network).is_err(),
            "uplink QoS needs uplinkMbps"
        );
        let omitted: ModelInfo = serde_yaml::from_str(&base).unwrap();
        let legacy: ModelInfo = serde_yaml::from_str(BASE).unwrap();
        assert!(
            legacy.get_resources().get_network().is_none(),
            "no Network keeps the legacy path"
        );
        let r = &super::registrations(&omitted, &network).unwrap()[0];
        assert_eq!(
            r.qos.level,
            common::spec::artifact::network::qos::types::QosLevel::BestEffort
        );
        let vehicle: common::spec::artifact::Network = serde_yaml::from_str(
            "apiVersion: v1\nkind: Network\nmetadata: {name: net1}\nspec: {dummy: x}\n",
        )
        .unwrap();
        assert!(
            super::registrations(&omitted, &vehicle).unwrap().is_empty(),
            "non-WAN Network keeps the legacy path"
        );
    }
}
