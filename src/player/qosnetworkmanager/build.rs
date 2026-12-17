/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
// Builds the tc eBPF classifiers in `ebpf/` (nightly + bpf-linker, target bpfel-unknown-none) and exposes the
// object to the crate. When the toolchain is missing (or QOS_EBPF_SKIP is set) the crate still builds and the
// manager keeps using the tc/iptables classifiers at run time (`cfg(qos_ebpf)` is simply not set).
use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=ebpf/src");
    println!("cargo:rerun-if-changed=ebpf/Cargo.toml");
    println!("cargo:rerun-if-env-changed=QOS_EBPF_SKIP");
    println!("cargo:rustc-check-cfg=cfg(qos_ebpf)");
    if env::var_os("QOS_EBPF_SKIP").is_some() {
        println!(
            "cargo:warning=QOS_EBPF_SKIP set; eBPF classifiers not built (tc/iptables fallback)"
        );
        return;
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    let target = if env::var("CARGO_CFG_TARGET_ENDIAN").as_deref() == Ok("big") {
        "bpfeb-unknown-none"
    } else {
        "bpfel-unknown-none"
    };
    let target_dir = out.join("ebpf-target");
    let mut cmd = Command::new("rustup");
    cmd.args([
        "run",
        "nightly",
        "cargo",
        "build",
        "--release",
        "--target",
        target,
    ])
    .args([
        "-Z",
        "build-std=core",
        "--manifest-path",
        "ebpf/Cargo.toml",
        "--target-dir",
    ])
    .arg(&target_dir);
    // The host build's flags and compiler wrappers must not leak into the BPF build.
    for key in [
        "RUSTC",
        "RUSTC_WORKSPACE_WRAPPER",
        "RUSTFLAGS",
        "CARGO_ENCODED_RUSTFLAGS",
        "CARGO_BUILD_TARGET",
        "CARGO_TARGET_DIR",
    ] {
        cmd.env_remove(key);
    }
    match cmd.status() {
        Ok(status) if status.success() => {
            let built = target_dir.join(target).join("release").join("qos_classifier");
            fs::copy(&built, out.join("qos_classifier")).expect("copy eBPF object");
            println!("cargo:rustc-cfg=qos_ebpf");
        }
        other => println!(
            "cargo:warning=eBPF classifiers not built ({other:?}); need `rustup toolchain install nightly` and bpf-linker. Using tc/iptables fallback"
        ),
    }
}
