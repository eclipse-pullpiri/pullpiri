/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
//! tc classifiers that replace the `tc filter u32` (Downlink) and iptables `CLASSIFY` (Uplink) rules.
//!
//! The HTB qdisc looks at `skb->priority` before it runs its filters: when `TC_H_MAJ(skb->priority)` is its own
//! handle and `<major>:<minor>` is an existing leaf class (`htb_classify()` -> `htb_find()`), the packet is
//! enqueued into that class directly. A priority that names no valid leaf class falls through to the filters
//! and then to the class given by HTB `default` (class `<major>:10`, set in `htb_root()`). The classifier runs
//! at the TCX egress hook (or clsact `cls_bpf` when TCX is not available), which is before the qdisc, so
//! setting `skb->priority` here is enough. Unmatched traffic is left untouched and therefore lands in the
//! default class. The class minor is `slot + 1`; `<major>:10` is reserved for unclassified traffic.
//!
//! * `downlink_egress`  (WAN bridge egress): destination Model WAN IP -> `7a:<slot+1>`.
//! * `uplink_ingress`   (WAN bridge ingress, before the modem SNAT): source Model WAN IP -> `skb->mark`.
//! * `uplink_egress`    (modem egress): `skb->mark` -> `7b:<slot+1>`. Mark, not priority, carries the
//!   decision across forwarding because `ip_forward` rewrites `skb->priority` from the TOS.
//!
//! Map keys are IPv4 addresses in memory (network) byte order; values are the class minor (slot + 1).
#![no_std]
#![no_main]

use aya_ebpf::{
    bindings::__sk_buff,
    macros::{classifier, map},
    maps::HashMap,
    programs::TcContext,
    EbpfContext,
};

// Direct-action "not decided": the packet continues unchanged.
const TC_ACT_UNSPEC: i32 = -1;
const ETH_P_IP_BE: u16 = 0x0800u16.to_be();
const ETHERTYPE_OFFSET: usize = 12;
const IPV4_SRC_OFFSET: usize = 14 + 12;
const IPV4_DST_OFFSET: usize = 14 + 16;

const DOWNLINK_MAJOR: u32 = 0x7a;
const UPLINK_MAJOR: u32 = 0x7b;
// Ownership tag in the high byte of skb->mark; the low 16 bits carry the class minor.
const MARK_TAG: u32 = 0x7b00_0000;
const MARK_TAG_MASK: u32 = 0xff00_0000;
const MINOR_MASK: u32 = 0xffff;

/// Model WAN IP -> class minor, Downlink lane.
#[map]
static DOWNLINK_SLOTS: HashMap<u32, u32> = HashMap::with_max_entries(64, 0);

/// Model WAN IP -> class minor, Uplink lane.
#[map]
static UPLINK_SLOTS: HashMap<u32, u32> = HashMap::with_max_entries(64, 0);

#[inline(always)]
fn skb(ctx: &TcContext) -> *mut __sk_buff {
    ctx.as_ptr().cast()
}

// IPv4 address at `offset` of an Ethernet frame, as stored in the packet (network byte order).
#[inline(always)]
fn ipv4_at(ctx: &TcContext, offset: usize) -> Option<u32> {
    let ethertype: u16 = ctx.load(ETHERTYPE_OFFSET).ok()?;
    if ethertype != ETH_P_IP_BE {
        return None;
    }
    ctx.load::<u32>(offset).ok()
}

#[classifier]
pub fn downlink_egress(ctx: TcContext) -> i32 {
    if let Some(dst) = ipv4_at(&ctx, IPV4_DST_OFFSET) {
        if let Some(minor) = unsafe { DOWNLINK_SLOTS.get(&dst) } {
            unsafe { (*skb(&ctx)).priority = (DOWNLINK_MAJOR << 16) | (*minor & MINOR_MASK) };
        }
    }
    TC_ACT_UNSPEC
}

#[classifier]
pub fn uplink_ingress(ctx: TcContext) -> i32 {
    if let Some(src) = ipv4_at(&ctx, IPV4_SRC_OFFSET) {
        if let Some(minor) = unsafe { UPLINK_SLOTS.get(&src) } {
            unsafe { (*skb(&ctx)).mark = MARK_TAG | (*minor & MINOR_MASK) };
        }
    }
    TC_ACT_UNSPEC
}

#[classifier]
pub fn uplink_egress(ctx: TcContext) -> i32 {
    let mark = unsafe { (*skb(&ctx)).mark };
    if mark & MARK_TAG_MASK == MARK_TAG {
        unsafe { (*skb(&ctx)).priority = (UPLINK_MAJOR << 16) | (mark & MINOR_MASK) };
    }
    TC_ACT_UNSPEC
}

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    loop {}
}

#[link_section = "license"]
#[no_mangle]
static LICENSE: [u8; 4] = *b"GPL\0";
