/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
//! Restricted Podman API gateway for the QoS Manager.
//! Like a CNI plugin, the QoS Manager may only inspect containers and manage WAN network attachment;
//! container create/start/stop/delete stays with NodeAgent. Every other request is rejected (403).
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::time::Duration;

fn safe(segment: &str) -> bool {
    // Reject path traversal ("..", ".") and names that do not start with an alphanumeric character.
    !segment.is_empty()
        && segment.len() <= 128
        && segment.as_bytes()[0].is_ascii_alphanumeric()
        && segment
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
}

/// Returns true only for the six API calls the QoS Manager needs.
fn allowed(method: &str, target: &str) -> bool {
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

/// `POST /networks/create` may only create a plain bridge network (no macvlan/host drivers or extra options).
fn create_allowed(body: &[u8]) -> bool {
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(body) else {
        return false;
    };
    let Some(map) = v.as_object() else {
        return false;
    };
    let subnets_ok = v["subnets"].as_array().is_some_and(|a| {
        !a.is_empty()
            && a.iter().all(|s| {
                s.as_object()
                    .is_some_and(|m| m.keys().all(|k| k == "subnet" || k == "gateway"))
                    && s["subnet"].is_string()
            })
    });
    map.keys()
        .all(|k| matches!(k.as_str(), "name" | "driver" | "subnets"))
        && v["driver"] == "bridge"
        && v["name"].as_str().is_some_and(safe)
        && subnets_ok
}

fn handle(mut client: UnixStream, upstream: &str) -> Result<(), String> {
    client
        .set_read_timeout(Some(Duration::from_secs(10)))
        .map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    let mut buf = [0u8; 8192];
    let split = loop {
        let n = client.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("Client closed before headers".into());
        }
        raw.extend_from_slice(&buf[..n]);
        if let Some(p) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break p;
        }
        if raw.len() > 65536 {
            return Err("Headers too large".into());
        }
    };
    let head = String::from_utf8_lossy(&raw[..split]).to_string();
    let mut line = head.lines().next().unwrap_or("").split_whitespace();
    let (method, target) = (line.next().unwrap_or(""), line.next().unwrap_or(""));
    let length: usize = head
        .lines()
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.trim().parse().ok())
        .unwrap_or(0);
    if length > 65536 {
        return Err("Body too large".into());
    }
    while raw.len() < split + 4 + length {
        let n = client.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&buf[..n]);
    }
    let body_in = &raw[split + 4..(split + 4 + length).min(raw.len())];
    let create = target
        .split('?')
        .next()
        .unwrap_or("")
        .ends_with("/networks/create");
    if !allowed(method, target) || (create && !create_allowed(body_in)) {
        eprintln!("qos-podman-gateway: rejected {method} {target}");
        let body = "{\"message\":\"Rejected by QoS Podman gateway\"}";
        let _ = write!(client, "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        return Ok(());
    }
    let mut server =
        UnixStream::connect(upstream).map_err(|e| format!("Podman socket unavailable: {e}"))?;
    let body = &raw[split + 4..(split + 4 + length).min(raw.len())];
    write!(server, "{method} {target} HTTP/1.1\r\nHost: d\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len())
        .map_err(|e| e.to_string())?;
    server.write_all(body).map_err(|e| e.to_string())?;
    std::io::copy(&mut server, &mut client).map_err(|e| e.to_string())?;
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::var("PULLPIRI_QOS_GATEWAY_SOCKET")
        .unwrap_or_else(|_| "/run/pullpiri-qos/podman-gateway.sock".into());
    let upstream =
        std::env::var("PODMAN_SOCKET").unwrap_or_else(|_| "/run/podman/podman.sock".into());
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    eprintln!("qos-podman-gateway: {path} -> {upstream}");
    for client in listener.incoming() {
        let Ok(client) = client else { continue };
        let upstream = upstream.clone();
        std::thread::spawn(move || {
            if let Err(e) = handle(client, &upstream) {
                eprintln!("qos-podman-gateway: {e}");
            }
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{allowed, create_allowed};
    #[test]
    fn only_plain_bridge_networks_can_be_created() {
        assert!(create_allowed(br#"{"name":"cellular-wan","driver":"bridge","subnets":[{"subnet":"10.200.0.0/24","gateway":"10.200.0.1"}]}"#));
        for bad in [
            r#"{"name":"x","driver":"macvlan","subnets":[{"subnet":"10.0.0.0/24"}]}"#,
            r#"{"name":"x","driver":"bridge","internal":false,"subnets":[{"subnet":"10.0.0.0/24"}]}"#,
            r#"{"name":"../x","driver":"bridge","subnets":[{"subnet":"10.0.0.0/24"}]}"#,
            r#"{"name":"x","driver":"bridge"}"#,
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
