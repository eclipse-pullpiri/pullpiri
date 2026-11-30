/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
//! Let ActionController own QoS lifecycle independently of Web.
use common::qos_binding::ModelRegistration;
use common::spec::artifact::Model;

// Use a separate node-local QoS service endpoint by default.
fn endpoint() -> String {
    std::env::var("PULLPIRI_QOS_ENDPOINT").unwrap_or_else(|_| "http://127.0.0.1:50093".into())
}

// Validate stored approval before launch and bypass QoS for legacy Models.
pub async fn prepare(model: &Model, node: &str, policy_name: &str) -> common::Result<Option<ModelRegistration>> {
    let Some(qos) = model.get_qos() else { return Ok(None); };
    let network = common::qos_binding::load_network_policy(policy_name, node, qos).await?;
    let registration = ModelRegistration { model_id:model.get_name(), node:node.into(), policy_name:policy_name.into(),
        qos:qos.clone(), network };
    registration.validate()?;
    Ok(Some(registration))
}

// Record registration success only after the actual RPC completes.
pub async fn register(registration: &ModelRegistration) -> common::Result<()> {
    let mut trace=common::runtime_trace::Call::new("ActionController","QosNetworkManager","RegisterModel");
    let mut client = common::qosnetwork::qos_network_connection_client::QosNetworkConnectionClient::connect(endpoint()).await?;
    client.register_model(common::qosnetwork::ModelRegistration {
        registration_json:serde_json::to_string(registration)?,
    }).await?;
    trace.success();
    Ok(())
}

// Release reservations and classifiers when a Model terminates.
pub async fn remove(model_id: &str) -> common::Result<()> {
    let mut client = common::qosnetwork::qos_network_connection_client::QosNetworkConnectionClient::connect(endpoint()).await?;
    client.remove_model(common::qosnetwork::ModelRemoval {model_id:model_id.into()}).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn legacy_model_does_not_require_policy_storage_or_qos_rpc() {
        let model = serde_yaml::from_str("apiVersion: v1\nkind: Model\nmetadata: {name: legacy}\nspec:\n  containers: [{name: app, image: alpine:3.21.3}]\n").unwrap();
        // Invalid identities would fail approval if the optional QoS path were entered.
        assert!(super::prepare(&model, "invalid/node", "invalid/policy").await.unwrap().is_none());
    }
}
