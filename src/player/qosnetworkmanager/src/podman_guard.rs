/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
//! Allow list for the Podman API. Like a CNI plugin, the QoS Manager may only inspect containers and
//! manage WAN network attachment; container create/start/stop/delete stays with NodeAgent.
//! Every request is checked here before it is sent, and everything else is refused.

pub(crate) fn safe(segment: &str) -> bool {
    // Reject path traversal ("..", ".") and names that do not start with an alphanumeric character.
    !segment.is_empty()
        && segment.len() <= 128
        && segment.as_bytes()[0].is_ascii_alphanumeric()
        && segment
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
}

/// Returns true only for the six API calls the QoS Manager needs.
pub(crate) fn allowed(method: &str, target: &str) -> bool {
    let path = target.split('?').next().unwrap_or("");
    let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    // Expect /v<version>/libpod/<resource>/...
    if parts.len() < 3 || !parts[0].starts_with('v') || parts[1] != "libpod" {
        return false;
    }
    match (method, &parts[2..]) {
        ("GET", ["containers", "json"]) => true,
        ("GET", ["containers", id, "json"]) => safe(id),
        ("GET", ["networks", name, "json"]) => safe(name),
        ("POST", ["networks", "create"]) => true,
        ("POST", ["networks", name, "connect" | "disconnect"]) => safe(name),
        _ => false,
    }
}

/// `POST /networks/create` may only create a network by name with a `bridge`, `macvlan` or `ipvlan` driver.
/// macvlan/ipvlan also carry their parent interface as `network_interface`; bridge must not. No subnets and
/// no other options are accepted: Podman picks the addressing and the manager reads the gateway back.
///
/// Tested on Podman 4.9.3 (CNI backend) through this API on the target host: creating macvlan and ipvlan
/// networks (parent given as `network_interface`) returned 200 and the networks could be inspected, like bridge.
/// The `host` driver is rejected by Podman itself (HTTP 500 "unsupported driver host"), so it is not listed.
/// Only network creation was tested; attaching Models to a macvlan/ipvlan network and shaping traffic on it
/// were not.
pub(crate) fn create_allowed(body: &[u8]) -> bool {
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(body) else {
        return false;
    };
    let Some(map) = v.as_object() else {
        return false;
    };
    let parent = map.get("network_interface");
    let driver_ok = match v["driver"].as_str() {
        Some("bridge") => parent.is_none(),
        Some("macvlan" | "ipvlan") => parent.and_then(|p| p.as_str()).is_some_and(safe),
        _ => false,
    };
    map.keys()
        .all(|k| matches!(k.as_str(), "name" | "driver" | "network_interface"))
        && driver_ok
        && v["name"].as_str().is_some_and(safe)
}

#[cfg(test)]
mod tests {
    use super::{allowed, create_allowed};
    #[test]
    fn networks_are_created_by_name_with_an_allowed_driver_only() {
        for ok in [
            r#"{"name":"pullpiri-wan-wwan0","driver":"bridge"}"#,
            r#"{"name":"wan-mv","driver":"macvlan","network_interface":"eth0"}"#,
            r#"{"name":"wan-iv","driver":"ipvlan","network_interface":"eth0"}"#,
        ] {
            assert!(create_allowed(ok.as_bytes()), "{ok}");
        }
        for bad in [
            r#"{"name":"x","driver":"host"}"#,
            r#"{"name":"x","driver":"macvlan"}"#,
            r#"{"name":"x","driver":"macvlan","network_interface":"../eth0"}"#,
            r#"{"name":"x","driver":"bridge","network_interface":"eth0"}"#,
            r#"{"name":"x","driver":"macvlan","network_interface":"eth0","subnets":[{"subnet":"10.0.0.0/24"}]}"#,
            r#"{"name":"x","driver":"bridge","internal":false}"#,
            r#"{"name":"../x","driver":"bridge"}"#,
            r#"{"name":"x","driver":"bridge","subnets":[{"subnet":"10.0.0.0/24"}]}"#,
            r#"{"name":"x"}"#,
            "not json",
        ] {
            assert!(!create_allowed(bad.as_bytes()), "{bad}");
        }
    }
    #[test]
    fn only_inspection_and_wan_attachment_are_allowed() {
        for (m, t) in [
            ("GET", "/v4.0.0/libpod/containers/json?filters=x"),
            ("GET", "/v4.0.0/libpod/containers/abc123/json"),
            ("GET", "/v4.0.0/libpod/networks/cellular-wan/json"),
            ("POST", "/v4.0.0/libpod/networks/create"),
            ("POST", "/v4.0.0/libpod/networks/cellular-wan/connect"),
            ("POST", "/v4.0.0/libpod/networks/cellular-wan/disconnect"),
        ] {
            assert!(allowed(m, t), "{m} {t}");
        }
        for (m, t) in [
            ("POST", "/v4.0.0/libpod/containers/create"),
            ("POST", "/v4.0.0/libpod/containers/abc/start"),
            ("POST", "/v4.0.0/libpod/containers/abc/stop"),
            ("DELETE", "/v4.0.0/libpod/containers/abc"),
            ("POST", "/v4.0.0/libpod/containers/abc/exec"),
            ("DELETE", "/v4.0.0/libpod/networks/cellular-wan"),
            ("GET", "/v4.0.0/libpod/networks/../json"),
            ("POST", "/v4.0.0/libpod/pods/create"),
            ("GET", "/_ping"),
        ] {
            assert!(!allowed(m, t), "{m} {t}");
        }
    }
}
