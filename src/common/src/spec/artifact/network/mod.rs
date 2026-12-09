/*
* SPDX-FileCopyrightText: Copyright 2024 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
use super::Artifact;
use super::Network;

pub mod qos;

impl Artifact for Network {
    fn get_name(&self) -> String {
        self.metadata.name.clone()
    }
}

impl Network {
    pub fn get_spec(&self) -> &Option<NetworkSpec> {
        &self.spec
    }

    /// WAN QoS declared on this Network (`spec.wanQoS`); `None` means BestEffort for a WAN Network.
    pub fn get_wan_qos(&self) -> Option<qos::types::WanQos> {
        self.spec.as_ref().and_then(|s| s.wan_qos.clone())
    }

    /// Returns the validated WAN link when this Network is `networkType: wan`.
    /// Other Network types (including `dummy`-only specs) return `Ok(None)`.
    /// The link is identified by the WAN interface (`wanIf`), not by the artifact name, so several Networks
    /// (one per Model, each with its own `wanQoS`) can describe the same WAN.
    pub fn get_wan(&self) -> Result<Option<WanNetwork>, String> {
        let Some(spec) = &self.spec else {
            return Ok(None);
        };
        if spec.network_type.as_deref() != Some(NETWORK_TYPE_WAN) {
            if spec.wan_qos.is_some() {
                return Err("wanQoS requires networkType: wan".into());
            }
            return Ok(None);
        }
        let wan_if = spec.wan_if.clone().ok_or("WAN Network requires wanIf")?;
        let wan = WanNetwork {
            // Podman network shared by every Model on this link; Podman picks its addressing.
            name: format!("pullpiri-wan-{wan_if}"),
            wan_if,
        };
        wan.validate()?;
        Ok(Some(wan))
    }
}

const NETWORK_TYPE_WAN: &str = "wan";

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NetworkSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dummy: Option<String>,
    /// `wan` selects a vehicle-external (modem/cellular/Internet) network managed by the QoS Manager.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    network_type: Option<String>,
    /// Modem-side interface that carries the WAN traffic (for example `wwan0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    wan_if: Option<String>,
    /// QoS of the Model that references this Network (level and bandwidth inside the WAN).
    #[serde(default, rename = "wanQoS", skip_serializing_if = "Option::is_none")]
    wan_qos: Option<qos::types::WanQos>,
}

impl NetworkSpec {
    pub fn get_network(&self) -> &Option<String> {
        &self.dummy
    }
}

/// Validated WAN definition passed to the QoS Manager.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WanNetwork {
    pub name: String,
    pub wan_if: String,
}

impl WanNetwork {
    pub fn validate(&self) -> Result<(), String> {
        let id = |v: &str| {
            !v.is_empty()
                && v.len() <= 64
                && v.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
        };
        // Linux interface names are at most 15 characters.
        if !id(&self.name) || !id(&self.wan_if) || self.wan_if.len() > 15 {
            return Err("WAN Network name/wanIf must be safe characters (wanIf at most 15)".into());
        }
        Ok(())
    }
}

//Unit Test Cases
#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::MetaData;

    #[test]
    fn wan_network_is_parsed_validated_and_dummy_is_kept() {
        let yaml = "apiVersion: v1\nkind: Network\nmetadata: {name: my-network-app-receive}\nspec:\n  networkType: wan\n  wanIf: wwan0\n";
        let network: Network = serde_yaml::from_str(yaml).unwrap();
        let wan = network.get_wan().unwrap().unwrap();
        assert_eq!(
            (wan.name.as_str(), wan.wan_if.as_str()),
            ("pullpiri-wan-wwan0", "wwan0")
        );
        // Several Networks (one per Model) with different QoS describe the same link.
        let with_qos: Network = serde_yaml::from_str(&format!(
            "{yaml}  wanQoS: {{level: Realtime, targetBandwidthMbps: 15}}\n"
        ))
        .unwrap();
        assert_eq!(with_qos.get_wan().unwrap().unwrap(), wan);
        assert_eq!(
            with_qos
                .get_wan_qos()
                .unwrap()
                .downlink
                .unwrap()
                .target_bandwidth_mbps,
            Some(15)
        );
        assert!(network.get_wan_qos().is_none());
        // wanQoS on a non-WAN Network is a mistake, not a silent no-op.
        let bad: Network = serde_yaml::from_str(
            "apiVersion: v1\nkind: Network\nmetadata: {name: n}\nspec: {dummy: x, wanQoS: {level: Realtime}}\n",
        )
        .unwrap();
        assert!(bad.get_wan().is_err());
        let dummy: Network = serde_yaml::from_str(
            "apiVersion: v1\nkind: Network\nmetadata: {name: net1}\nspec: {dummy: x}\n",
        )
        .unwrap();
        assert!(dummy.get_wan().unwrap().is_none());
        assert_eq!(
            dummy.get_spec().as_ref().unwrap().get_network(),
            &Some("x".to_string())
        );
        for from_to in [("wwan0", "bad/if"), ("wwan0", "a-very-long-interface")] {
            let network: Network =
                serde_yaml::from_str(&yaml.replace(from_to.0, from_to.1)).unwrap();
            assert!(network.get_wan().is_err(), "{}", from_to.1);
        }
        let missing: Network = serde_yaml::from_str(&yaml.replace("  wanIf: wwan0\n", "")).unwrap();
        assert!(missing.get_wan().is_err());
    }

    // Helper function to create a test Network instance
    fn create_test_network(name: &str, dummy_value: Option<&str>) -> Network {
        Network {
            apiVersion: "v1".to_string(),
            kind: "Network".to_string(),
            metadata: MetaData {
                name: name.to_string(),
                labels: None,
                annotations: None,
            },
            spec: dummy_value.map(|v| NetworkSpec {
                dummy: Some(v.to_string()),
                ..Default::default()
            }),
        }
    }

    #[test]
    fn test_artifact_trait_implementation() {
        let network = create_test_network("test-network", None);

        // Test Artifact trait implementation
        assert_eq!(network.get_name(), "test-network");
    }

    #[test]
    fn test_get_spec_with_spec() {
        let dummy_value = "test-dummy-value";
        let network = create_test_network("test-network", Some(dummy_value));

        // Test get_spec when spec exists
        let spec = network.get_spec();
        assert!(spec.is_some());
        let network_spec = spec.as_ref().unwrap();
        assert_eq!(network_spec.get_network(), &Some(dummy_value.to_string()));
    }

    #[test]
    fn test_get_spec_without_spec() {
        let network = create_test_network("test-network", None);

        // Test get_spec when spec is None
        let spec = network.get_spec();
        assert!(spec.is_none());
    }

    #[test]
    fn test_network_spec_get_network() {
        let dummy_value = "test-dummy-value";
        let network_spec = NetworkSpec {
            dummy: Some(dummy_value.to_string()),
            ..Default::default()
        };

        // Test NetworkSpec's get_network method
        assert_eq!(network_spec.get_network(), &Some(dummy_value.to_string()));
    }

    #[test]
    fn test_network_spec_get_network_none() {
        let network_spec = NetworkSpec {
            dummy: None,
            ..Default::default()
        };

        // Test NetworkSpec's get_network when dummy is None
        assert_eq!(network_spec.get_network(), &None);
    }

    #[test]
    fn test_network_serialization_deserialization() {
        let network = create_test_network("test-network", Some("dummy-value"));

        // Test serialization
        let serialized = serde_json::to_string(&network).unwrap();
        assert!(serialized.contains("test-network"));
        assert!(serialized.contains("dummy-value"));

        // Test deserialization
        let deserialized: Network = serde_json::from_str(&serialized).unwrap();
        assert_eq!(deserialized.metadata.name, "test-network");
        assert_eq!(deserialized.spec.unwrap().dummy.unwrap(), "dummy-value");
    }

    #[test]
    fn test_partial_eq_implementation() {
        let network1 = create_test_network("network1", Some("value1"));
        let network2 = create_test_network("network1", Some("value1"));
        let network3 = create_test_network("network2", Some("value2"));

        // Test equality
        assert_eq!(network1, network2);

        // Test inequality
        assert_ne!(network1, network3);
    }

    #[test]
    fn test_debug_implementation() {
        let network = create_test_network("debug-network", Some("debug-value"));

        // Test Debug implementation (just verify it doesn't panic)
        let debug_output = format!("{:?}", network);
        assert!(debug_output.contains("debug-network"));
        assert!(debug_output.contains("debug-value"));
    }
}
