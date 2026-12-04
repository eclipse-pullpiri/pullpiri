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

    /// Returns the validated WAN definition when this Network is `type: wan`.
    /// Other Network types (including legacy `dummy`-only specs) return `Ok(None)`.
    pub fn get_wan(&self) -> Result<Option<WanNetwork>, String> {
        let Some(spec) = &self.spec else {
            return Ok(None);
        };
        if spec.r#type.as_deref() != Some(NETWORK_TYPE_WAN) {
            return Ok(None);
        }
        let wan = WanNetwork {
            name: self.metadata.name.clone(),
            uplink: spec.uplink.clone().ok_or("WAN Network requires uplink")?,
            subnet: spec.subnet.clone().ok_or("WAN Network requires subnet")?,
            gateway: spec.gateway.clone().ok_or("WAN Network requires gateway")?,
            budget_mbps: spec.budget_mbps.ok_or("WAN Network requires budgetMbps")?,
            uplink_mbps: spec.uplink_mbps,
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
    r#type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    uplink: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    subnet: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    gateway: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    budget_mbps: Option<u32>,
    /// Uplink (Model -> Internet) budget; required only when a Model declares uplink QoS.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    uplink_mbps: Option<u32>,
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
    pub uplink: String,
    pub subnet: String,
    pub gateway: String,
    /// Downlink budget.
    pub budget_mbps: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uplink_mbps: Option<u32>,
}

impl WanNetwork {
    pub fn validate(&self) -> Result<(), String> {
        let id = |v: &str| {
            !v.is_empty()
                && v.len() <= 64
                && v.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
        };
        if !id(&self.name) || !id(&self.uplink) {
            return Err("WAN Network name/uplink must be 1..64 safe characters".into());
        }
        let (address, prefix) = self
            .subnet
            .split_once('/')
            .ok_or("WAN subnet must be IPv4 CIDR")?;
        let address: std::net::Ipv4Addr = address
            .parse()
            .map_err(|_| "WAN subnet must be IPv4 CIDR")?;
        let prefix: u32 = prefix.parse().map_err(|_| "WAN subnet prefix invalid")?;
        if !(8..=30).contains(&prefix) {
            return Err("WAN subnet prefix must be 8..30".into());
        }
        let gateway: std::net::Ipv4Addr = self
            .gateway
            .parse()
            .map_err(|_| "WAN gateway must be IPv4")?;
        let mask = u32::MAX << (32 - prefix);
        if u32::from(address) & mask != u32::from(gateway) & mask {
            return Err("WAN gateway must be inside the subnet".into());
        }
        if !(1..=10000).contains(&self.budget_mbps) {
            return Err("WAN budgetMbps must be 1..10000".into());
        }
        if self.uplink_mbps.is_some_and(|v| !(1..=10000).contains(&v)) {
            return Err("WAN uplinkMbps must be 1..10000".into());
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
    fn wan_network_is_parsed_validated_and_legacy_dummy_is_kept() {
        let yaml = "apiVersion: v1\nkind: Network\nmetadata: {name: cellular-wan}\nspec:\n  type: wan\n  uplink: wwan0\n  subnet: 10.200.0.0/24\n  gateway: 10.200.0.1\n  budgetMbps: 100\n";
        let network: Network = serde_yaml::from_str(yaml).unwrap();
        let wan = network.get_wan().unwrap().unwrap();
        assert_eq!(
            (
                wan.name.as_str(),
                wan.uplink.as_str(),
                wan.budget_mbps,
                wan.uplink_mbps
            ),
            ("cellular-wan", "wwan0", 100, None)
        );
        let up: Network = serde_yaml::from_str(
            &yaml.replace("budgetMbps: 100", "budgetMbps: 100\n  uplinkMbps: 20"),
        )
        .unwrap();
        assert_eq!(up.get_wan().unwrap().unwrap().uplink_mbps, Some(20));
        let legacy: Network = serde_yaml::from_str(
            "apiVersion: v1\nkind: Network\nmetadata: {name: net1}\nspec: {dummy: x}\n",
        )
        .unwrap();
        assert!(legacy.get_wan().unwrap().is_none());
        assert_eq!(
            legacy.get_spec().as_ref().unwrap().get_network(),
            &Some("x".to_string())
        );
        for (from, to) in [
            ("  budgetMbps: 100\n", ""),
            ("10.200.0.1", "10.9.0.1"),
            ("/24", "/31"),
            ("budgetMbps: 100", "budgetMbps: 0"),
            ("wwan0", "bad/if"),
            ("budgetMbps: 100", "budgetMbps: 100\n  uplinkMbps: 0"),
        ] {
            let network: Network = serde_yaml::from_str(&yaml.replace(from, to)).unwrap();
            assert!(network.get_wan().is_err(), "{to}");
        }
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
