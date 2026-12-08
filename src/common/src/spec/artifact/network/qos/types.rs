/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
//! Network QoS declaration types shared by Package specs, ActionController and the QoS Manager.
use serde::{Deserialize, Deserializer, Serialize};

// Explicit QoS levels. A Model without QoS is treated as BestEffort.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub enum QosLevel {
    Emergency,
    Realtime,
    Deadline,
    BestEffort,
}

impl QosLevel {
    // Define priority independently of enum declaration order.
    pub fn rank(self) -> u8 {
        match self {
            Self::Emergency => 0,
            Self::Realtime => 1,
            Self::Deadline => 2,
            Self::BestEffort => 3,
        }
    }
}

// Preserve minimum, target ceiling, and TCP port requirements.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ModelQos {
    pub level: QosLevel,
    pub min_bandwidth_mbps: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_bandwidth_mbps: Option<u32>,
    // Finite transfer goal for Deadline (download bytes for Downlink, upload bytes for Uplink).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_bytes: Option<u64>,
}

// Reject invalid YAML and interpret an omitted minimum as no reservation.
impl<'de> Deserialize<'de> for ModelQos {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct Fields {
            level: QosLevel,
            #[serde(default)]
            min_bandwidth_mbps: u32,
            #[serde(default)]
            target_bandwidth_mbps: Option<u32>,
            // Keep this field optional for existing Models.
            #[serde(default, alias = "targetBytes")]
            download_target_bytes: Option<u64>,
        }
        let fields = Fields::deserialize(deserializer)?;
        let qos = Self {
            level: fields.level,
            min_bandwidth_mbps: fields.min_bandwidth_mbps,
            target_bandwidth_mbps: fields.target_bandwidth_mbps,
            target_bytes: fields.download_target_bytes,
        }; // Validate download targets at the same approval boundary.
        qos.validate().map_err(serde::de::Error::custom)?;
        Ok(qos)
    }
}

/// Traffic direction on the WAN link: Downlink (Internet -> Model) or Uplink (Model -> Internet).
#[derive(
    Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord, Hash,
)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    #[default]
    Downlink,
    Uplink,
}

/// `spec.wanQoS` of a `kind: Network`: one level shared by both directions, with per-direction bandwidth.
/// The flat form (`{level, targetBandwidthMbps, downloadTargetBytes}`) is read as Downlink.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WanQos {
    pub level: QosLevel,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub downlink: Option<ModelQos>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uplink: Option<ModelQos>,
}

impl<'de> Deserialize<'de> for WanQos {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct Flow {
            #[serde(default)]
            min_bandwidth_mbps: u32,
            #[serde(default)]
            target_bandwidth_mbps: Option<u32>,
            #[serde(default)]
            download_target_bytes: Option<u64>,
            #[serde(default)]
            upload_target_bytes: Option<u64>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct Fields {
            level: QosLevel,
            #[serde(default)]
            min_bandwidth_mbps: Option<u32>,
            #[serde(default)]
            target_bandwidth_mbps: Option<u32>,
            #[serde(default)]
            download_target_bytes: Option<u64>,
            #[serde(default)]
            downlink: Option<Flow>,
            #[serde(default)]
            uplink: Option<Flow>,
        }
        use serde::de::Error;
        let f = Fields::deserialize(deserializer)?;
        let flat = f.min_bandwidth_mbps.is_some()
            || f.target_bandwidth_mbps.is_some()
            || f.download_target_bytes.is_some();
        if flat && (f.downlink.is_some() || f.uplink.is_some()) {
            return Err(D::Error::custom(
                "wanQoS uses either the flat (downlink) form or downlink/uplink sections, not both",
            ));
        }
        let make = |flow: Flow, direction: Direction| -> Result<ModelQos, D::Error> {
            let target_bytes = match direction {
                Direction::Downlink if flow.upload_target_bytes.is_some() => {
                    return Err(D::Error::custom("downlink uses downloadTargetBytes"))
                }
                Direction::Uplink if flow.download_target_bytes.is_some() => {
                    return Err(D::Error::custom("uplink uses uploadTargetBytes"))
                }
                Direction::Downlink => flow.download_target_bytes,
                Direction::Uplink => flow.upload_target_bytes,
            };
            let qos = ModelQos {
                level: f.level,
                min_bandwidth_mbps: flow.min_bandwidth_mbps,
                target_bandwidth_mbps: flow.target_bandwidth_mbps,
                target_bytes,
            };
            qos.validate().map_err(D::Error::custom)?;
            Ok(qos)
        };
        let mut downlink = f
            .downlink
            .map(|x| make(x, Direction::Downlink))
            .transpose()?;
        let uplink = f.uplink.map(|x| make(x, Direction::Uplink)).transpose()?;
        if downlink.is_none() && uplink.is_none() {
            downlink = Some(make(
                Flow {
                    min_bandwidth_mbps: f.min_bandwidth_mbps.unwrap_or(0),
                    target_bandwidth_mbps: f.target_bandwidth_mbps,
                    download_target_bytes: f.download_target_bytes,
                    upload_target_bytes: None,
                },
                Direction::Downlink,
            )?);
        }
        Ok(WanQos {
            level: f.level,
            downlink,
            uplink,
        })
    }
}

impl WanQos {
    /// BestEffort downlink: used when a WAN Model omits `wanQoS`.
    pub fn best_effort() -> Self {
        WanQos {
            level: QosLevel::BestEffort,
            uplink: None,
            downlink: Some(ModelQos {
                level: QosLevel::BestEffort,
                min_bandwidth_mbps: 0,
                target_bandwidth_mbps: None,
                target_bytes: None,
            }),
        }
    }
    /// Declared flows in Downlink, Uplink order.
    pub fn flows(&self) -> Vec<(Direction, ModelQos)> {
        [
            (Direction::Downlink, &self.downlink),
            (Direction::Uplink, &self.uplink),
        ]
        .into_iter()
        .filter_map(|(d, q)| q.clone().map(|q| (d, q)))
        .collect()
    }
}

impl ModelQos {
    // Reject invalid ports and target ceilings below the minimum.
    pub fn validate(&self) -> Result<(), String> {
        // Reject zero-size finite downloads and bound the approved target.
        if self
            .target_bytes
            .is_some_and(|n| n == 0 || n > 1_000_000_000_000)
        {
            return Err("downloadTargetBytes must be 1..1000000000000".into());
        }
        if self
            .target_bandwidth_mbps
            .is_some_and(|n| n == 0 || n > 1000000 || n < self.min_bandwidth_mbps)
        {
            return Err("Target bandwidth must cover minimum and be 1..1000000 Mbps".into());
        }
        if self.min_bandwidth_mbps > 1_000_000 {
            return Err(
                "minBandwidthMbps must be 0..1000000; omission means no reservation".into(),
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wan_qos_reads_flat_downlink_and_per_direction_sections() {
        let flat: WanQos = serde_yaml::from_str(
            "{level: Deadline, targetBandwidthMbps: 80, downloadTargetBytes: 5}",
        )
        .unwrap();
        assert_eq!(
            flat.flows().iter().map(|(d, _)| *d).collect::<Vec<_>>(),
            [Direction::Downlink]
        );
        assert_eq!(flat.downlink.as_ref().unwrap().target_bytes, Some(5));
        let level_only: WanQos = serde_yaml::from_str("{level: Realtime}").unwrap();
        assert_eq!(level_only.flows().len(), 1);
        let up: WanQos = serde_yaml::from_str(
            "{level: Deadline, uplink: {targetBandwidthMbps: 20, uploadTargetBytes: 9}}",
        )
        .unwrap();
        let flows = up.flows();
        assert_eq!(
            (
                flows.len(),
                flows[0].0,
                flows[0].1.target_bytes,
                flows[0].1.level
            ),
            (1, Direction::Uplink, Some(9), QosLevel::Deadline)
        );
        let both: WanQos = serde_yaml::from_str("{level: Emergency, downlink: {targetBandwidthMbps: 7}, uplink: {targetBandwidthMbps: 3}}").unwrap();
        assert_eq!(both.flows().len(), 2);
        for bad in [
            "{level: Emergency, targetBandwidthMbps: 7, uplink: {targetBandwidthMbps: 3}}",
            "{level: Emergency, uplink: {downloadTargetBytes: 3}}",
            "{level: Emergency, downlink: {uploadTargetBytes: 3}}",
            "{level: Emergency, uplink: {extra: 1}}",
        ] {
            assert!(serde_yaml::from_str::<WanQos>(bad).is_err(), "{bad}");
        }
    }
}
