/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
//! Priority-protected adaptive borrowing for the HTB classes.
//!
//! HTB lets a class borrow capacity that other classes leave unused, up to its `ceil`. That is work-conserving,
//! but on Downlink the HTB queue sits behind the wireless bottleneck: when a higher class slows down because of
//! radio loss (TCP back-off), HTB sees idle capacity and lower classes would refill the radio queue. The `ceil`
//! of a class is therefore set dynamically instead of being left open:
//!
//! * A class may only borrow the guaranteed capacity that other classes have left unused for a hold time
//!   ("calm" slack), minus a safety margin. The pool is handed out in QoS level order.
//! * A guaranteed class that reaches its rate, is backlogged or drops is "hungry" and lends nothing until the
//!   hold time has passed without it being hungry again (fast reclaim, slow release).
//! * A class that needs more than its rate (backlog or drops, or it sits at its ceiling) is raised by one step per
//!   interval (slow increase). A class that does not need more returns to its rate.
//! * A new plan, or a capacity drop of more than 10 %, restarts in the protected state (`ceil = rate`).
//!
//! The signals are the kernel class counters only; application observations are not required.
use crate::Direction;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Usage above the guaranteed rate (kbit/s) that still counts as actively borrowing.
/// Kept below 100 kbit/s so a recovering adaptive flow (e.g. 0.1 Mbps UDP) is not dropped back to the floor.
const ACTIVE_BORROW_KBIT: f64 = 25.0;
/// A ceiling change smaller than this share of the budget (and 100 kbit/s) is not written to the kernel.
const CHANGE_PERCENT: u64 = 3;
const CHANGE_MIN_KBIT: u64 = 100;
/// Instantaneous usage (percent of the rate) that reclaims at once. Experimental value, tune with measurements.
const FAST_RECLAIM_PERCENT: f64 = 70.0;
/// Budget drop (percent) treated as a severe regime change (e.g. 5G -> 4G handover) that resets borrowing.
/// Smaller within-radio fluctuations (e.g. 5G 97 -> 80 Mbps) scale existing ceilings smoothly instead of resetting.
const SEVERE_DROP_PERCENT: u64 = 35;
/// Usage share (percent of current ceil) that triggers the next headroom ramp step before hitting drops.
const HEADROOM_RAMP_PERCENT: f64 = 75.0;

/// Kernel counters of one HTB class (`tc -s class`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ClassStat {
    pub bytes: u64,
    pub backlog: u64,
    pub drops: u64,
    pub overlimits: u64,
    /// HTB xstats: packets this class lent to children / borrowed from its parent (`tc_htb_xstats`).
    pub lended: u64,
    pub borrowed: u64,
}

/// A ceiling that the controller wants but the kernel has not confirmed yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ClassChange {
    pub class: String,
    pub rate_kbit: u64,
    pub ceil_kbit: u64,
    pub prio: u32,
}

/// Planned class: guaranteed `rate`, policy ceiling `cap` (kbit/s), QoS level rank (0 = highest),
/// and whether the allocator granted a positive share (`allocated_mbps > 0.0`) vs a preempted floor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ClassInfo {
    pub class: String,
    pub model: String,
    pub rank: u8,
    pub rate_kbit: u64,
    pub cap_kbit: u64,
    pub guaranteed: bool,
}

impl ClassInfo {
    fn guaranteed(&self) -> bool {
        self.guaranteed
    }
}

/// Direction specific tuning. Downlink is behind the radio bottleneck and borrows conservatively;
/// Uplink shapes before the modem and borrows quickly.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Tuning {
    hungry_hold: Duration,
    margin_permille: u64,
    step_permille: u64,
    interval: Duration,
    /// A guaranteed class lends only while its usage stays at or below this share (permille) of its rate.
    /// Downlink: the radio bottleneck is upstream of HTB, so a class that is slow but not idle may be backing
    /// off after radio loss and is not treated as idle. Experimental value, tune with PER measurements.
    idle_enter_permille: u64,
    /// Once lending, a class keeps lending until its usage exceeds this share (hysteresis against flapping).
    idle_exit_permille: u64,
}

impl Tuning {
    pub(crate) fn new(direction: Direction) -> Self {
        match direction {
            Direction::Downlink => Tuning {
                hungry_hold: Duration::from_secs(5),
                margin_permille: 100,
                step_permille: 25,
                interval: Duration::from_millis(250),
                idle_enter_permille: 150,
                idle_exit_permille: 250,
            },
            Direction::Uplink => Tuning {
                hungry_hold: Duration::from_secs(1),
                margin_permille: 20,
                step_permille: 100,
                interval: Duration::from_millis(250),
                idle_enter_permille: 1000,
                idle_exit_permille: 1000,
            },
        }
    }
}

#[derive(Clone)]
struct Track {
    model: String,
    /// Currently counted as idle (may lend), with hysteresis.
    lending: bool,
    /// Ceiling confirmed in the kernel (0 = not confirmed yet). A difference to `ceil_kbit` is retried.
    applied_kbit: u64,
    bytes: Option<u64>,
    drops: u64,
    usage_kbit: f64,
    hungry_until: Instant,
    ceil_kbit: u64,
}

#[derive(Clone)]
pub(crate) struct Controller {
    tuning: Tuning,
    infos: Vec<ClassInfo>,
    tracks: BTreeMap<String, Track>,
    budget_kbit: u64,
    last_sample: Option<Instant>,
    traffic_seen: bool,
    pool_kbit: u64,
    borrowed_kbit: u64,
}

impl Controller {
    pub(crate) fn new(direction: Direction) -> Self {
        Controller {
            tuning: Tuning::new(direction),
            infos: Vec::new(),
            tracks: BTreeMap::new(),
            budget_kbit: 0,
            last_sample: None,
            traffic_seen: false,
            pool_kbit: 0,
            borrowed_kbit: 0,
        }
    }

    /// Install the classes of a new kernel plan. Known classes keep their state; new ones start protected.
    pub(crate) fn plan(&mut self, now: Instant, budget_kbit: u64, infos: Vec<ClassInfo>) {
        let hold_until = now + self.tuning.hungry_hold;
        let reset = self.budget_kbit > 0
            && budget_kbit * 100 <= self.budget_kbit * (100 - SEVERE_DROP_PERCENT);
        let mut tracks = BTreeMap::new();
        // State follows the model, not the slot: slots are compacted when models come and go.
        let mut old: Vec<(String, Track)> = std::mem::take(&mut self.tracks).into_iter().collect();
        for info in &infos {
            let found = old.iter().position(|(_, t)| t.model == info.model);
            let track = match found.map(|i| old.swap_remove(i)) {
                Some((class, mut t)) if !reset => {
                    if class != info.class {
                        // Counters belong to the old kernel class: new baseline, protected start.
                        t.bytes = None;
                        t.drops = 0;
                        t.usage_kbit = 0.0;
                        t.ceil_kbit = info.rate_kbit;
                        t.applied_kbit = 0;
                        t.hungry_until = hold_until;
                    } else if self.budget_kbit > 0
                        && budget_kbit < self.budget_kbit
                        && t.ceil_kbit > info.rate_kbit
                    {
                        // Within-radio jitter (e.g. 5G 97 -> 80 Mbps): scale ceiling down proportionally
                        // instead of snapping to the 8 kbit/s floor and wiping out hold timers.
                        t.ceil_kbit = (u128::from(t.ceil_kbit) * u128::from(budget_kbit)
                            / u128::from(self.budget_kbit))
                            as u64;
                    }
                    t.ceil_kbit = t
                        .ceil_kbit
                        .clamp(info.rate_kbit, info.cap_kbit.max(info.rate_kbit));
                    t
                }
                Some((_, mut t)) => {
                    t.ceil_kbit = info.rate_kbit;
                    t.lending = false;
                    t.hungry_until = hold_until;
                    t.bytes = None;
                    t.drops = 0;
                    t
                }
                None => Track {
                    model: info.model.clone(),
                    lending: false,
                    applied_kbit: 0,
                    bytes: None,
                    drops: 0,
                    usage_kbit: 0.0,
                    hungry_until: hold_until,
                    ceil_kbit: info.rate_kbit,
                },
            };
            tracks.insert(info.class.clone(), track);
        }
        // A smaller budget shrinks the pool at least in proportion. Scaling each ceiling is only a first step:
        // trim the total borrowed capacity to the scaled pool, lowest QoS level first, so the limit holds
        // right after the plan and not only after the next sample.
        if !reset && self.budget_kbit > 0 && budget_kbit < self.budget_kbit {
            let allowed = (u128::from(self.pool_kbit) * u128::from(budget_kbit)
                / u128::from(self.budget_kbit)) as u64;
            let mut order: Vec<&ClassInfo> = infos.iter().collect();
            order.sort_by_key(|i| std::cmp::Reverse(i.rank));
            let mut total: u64 = infos
                .iter()
                .filter_map(|i| {
                    tracks
                        .get(&i.class)
                        .map(|t| t.ceil_kbit.saturating_sub(i.rate_kbit))
                })
                .sum();
            for info in order {
                if total <= allowed {
                    break;
                }
                if let Some(t) = tracks.get_mut(&info.class) {
                    let extra = t.ceil_kbit.saturating_sub(info.rate_kbit);
                    let cut = extra.min(total - allowed);
                    t.ceil_kbit -= cut;
                    total -= cut;
                }
            }
            self.pool_kbit = allowed;
            self.borrowed_kbit = total;
        }
        self.tracks = tracks;
        self.infos = infos;
        self.budget_kbit = budget_kbit;
        if reset {
            self.last_sample = None;
            self.pool_kbit = 0;
            self.borrowed_kbit = 0;
        }
    }

    /// Ceiling (kbit/s) currently granted to the class.
    pub(crate) fn ceil(&self, class: &str) -> Option<u64> {
        self.tracks.get(class).map(|t| t.ceil_kbit)
    }

    /// The kernel has confirmed the current ceilings.
    pub(crate) fn commit(&mut self) {
        for t in self.tracks.values_mut() {
            t.applied_kbit = t.ceil_kbit;
        }
    }

    /// Ceilings the kernel has not confirmed yet, with the rate and priority needed to write them.
    pub(crate) fn pending_changes(&self) -> Vec<ClassChange> {
        self.infos
            .iter()
            .filter_map(|i| {
                let t = self.tracks.get(&i.class)?;
                (t.applied_kbit != t.ceil_kbit).then(|| ClassChange {
                    class: i.class.clone(),
                    rate_kbit: i.rate_kbit,
                    ceil_kbit: t.ceil_kbit,
                    prio: u32::from(i.rank),
                })
            })
            .collect()
    }

    /// The kernel confirmed `ceil_kbit` for `class` (ignored when the controller moved on meanwhile).
    pub(crate) fn mark_applied(&mut self, class: &str, ceil_kbit: u64) {
        if let Some(t) = self.tracks.get_mut(class) {
            if t.ceil_kbit == ceil_kbit {
                t.applied_kbit = ceil_kbit;
            }
        }
    }

    /// A ceiling is not confirmed in the kernel yet (for example the last apply failed).
    pub(crate) fn pending(&self) -> bool {
        self.tracks.values().any(|t| t.applied_kbit != t.ceil_kbit)
    }

    pub(crate) fn state(&self) -> &'static str {
        if self.borrowed_kbit > 0 {
            "borrowing"
        } else if self.pool_kbit > 0 {
            "probing"
        } else {
            "protected"
        }
    }

    /// Feed one counter sample. Returns true when a ceiling changed and the kernel plan must be applied again.
    pub(crate) fn observe(&mut self, now: Instant, stats: &BTreeMap<String, ClassStat>) -> bool {
        let Some(last) = self.last_sample else {
            for info in &self.infos {
                if let (Some(stat), Some(t)) =
                    (stats.get(&info.class), self.tracks.get_mut(&info.class))
                {
                    t.bytes = Some(stat.bytes);
                    t.drops = stat.drops;
                }
            }
            self.last_sample = Some(now);
            return false;
        };
        let elapsed = now.saturating_duration_since(last);
        if elapsed < self.tuning.interval {
            return false;
        }
        let secs = elapsed.as_secs_f64();
        let step = (self.budget_kbit * self.tuning.step_permille / 1000).max(50);
        let margin = self.budget_kbit * self.tuning.margin_permille / 1000;
        // The smallest ceiling change worth a kernel update. It must stay below one ramp step, otherwise every step
        // after the first one is dropped (the dropped value is not remembered, so the ramp would never advance).
        let threshold = (self.budget_kbit * CHANGE_PERCENT / 100)
            .max(CHANGE_MIN_KBIT)
            .min(step / 2)
            .max(1);

        // 1) Measure usage and hunger of every class.
        let mut limited: BTreeMap<String, bool> = BTreeMap::new();
        let mut active_borrow: BTreeMap<String, bool> = BTreeMap::new();
        // Highest-priority guaranteed class that dropped packets in this sample.
        let mut drop_rank: Option<u8> = None;
        for info in &self.infos {
            let (Some(stat), Some(t)) = (stats.get(&info.class), self.tracks.get_mut(&info.class))
            else {
                continue;
            };
            let inst = t.bytes.map_or(0.0, |prev| {
                stat.bytes.saturating_sub(prev) as f64 * 8.0 / 1000.0 / secs
            });
            t.usage_kbit = 0.5 * t.usage_kbit + 0.5 * inst;
            let dropped = stat.drops.saturating_sub(t.drops) > 0;
            t.bytes = Some(stat.bytes);
            t.drops = stat.drops;
            let backlogged = stat.backlog > 0 || dropped;
            let share = if t.lending {
                self.tuning.idle_exit_permille
            } else {
                self.tuning.idle_enter_permille
            };
            t.lending = t.usage_kbit * 1000.0 <= (info.rate_kbit * share) as f64;
            if !self.traffic_seen && (inst >= ACTIVE_BORROW_KBIT || backlogged) {
                self.traffic_seen = true;
            }
            if info.guaranteed() && dropped {
                drop_rank = Some(drop_rank.map_or(info.rank, |r| r.min(info.rank)));
            }
            if info.guaranteed()
                && (backlogged
                    || t.usage_kbit >= 0.9 * info.rate_kbit as f64
                    || inst >= FAST_RECLAIM_PERCENT / 100.0 * info.rate_kbit as f64)
            {
                t.hungry_until = now + self.tuning.hungry_hold;
            }
            let headroom_kbit = HEADROOM_RAMP_PERCENT / 100.0 * t.ceil_kbit as f64;
            let at_ceiling = t.ceil_kbit > info.rate_kbit
                && (t.usage_kbit >= headroom_kbit || inst >= headroom_kbit);
            limited.insert(info.class.clone(), backlogged || at_ceiling);
            let floor_active = info.rate_kbit as f64 + ACTIVE_BORROW_KBIT;
            active_borrow.insert(
                info.class.clone(),
                t.usage_kbit > floor_active || inst > floor_active,
            );
        }

        // Before any flow starts transmitting (e.g. startup barrier), keep guaranteed classes held so
        // pre-traffic silence does not open borrowing on the first active tick.
        if !self.traffic_seen {
            let hold_until = now + self.tuning.hungry_hold;
            for info in &self.infos {
                if info.guaranteed() {
                    if let Some(t) = self.tracks.get_mut(&info.class) {
                        t.hungry_until = hold_until;
                    }
                }
            }
        }

        // 2) Pool: guaranteed capacity that calm classes leave unused, minus the safety margin.
        let slack: u64 = self
            .infos
            .iter()
            .filter(|i| i.guaranteed())
            .filter_map(|i| self.tracks.get(&i.class).map(|t| (i, t)))
            .filter(|(_, t)| now >= t.hungry_until && t.lending)
            .map(|(i, t)| i.rate_kbit.saturating_sub(t.usage_kbit as u64))
            .sum();
        let pool = slack.saturating_sub(margin);

        // 3) Hand the pool out in QoS level order to the classes that need more than their rate.
        let mut order: Vec<usize> = (0..self.infos.len()).collect();
        order.sort_by_key(|&i| self.infos[i].rank);
        let mut remaining = pool;
        let mut changed = false;
        let mut borrowed = 0;
        for index in order {
            let info = &self.infos[index];
            let Some(t) = self.tracks.get_mut(&info.class) else {
                continue;
            };
            let cap_extra = info.cap_kbit.saturating_sub(info.rate_kbit);
            let cur_extra = t.ceil_kbit.saturating_sub(info.rate_kbit);
            let wants_more = limited.get(&info.class).copied().unwrap_or(false);
            let is_borrowing = active_borrow.get(&info.class).copied().unwrap_or(false);
            // A higher class dropped packets: lower classes give their borrowed capacity back.
            let want = if drop_rank.is_some_and(|r| info.rank > r) {
                0
            } else if wants_more {
                cur_extra + step
            } else if is_borrowing {
                cur_extra
            } else {
                0
            };
            let extra = want.min(cap_extra).min(remaining);
            remaining -= extra;
            let target = info.rate_kbit + extra;
            // Leaving or returning to the floor and reaching the policy cap are always written, however small.
            let at_limit = target == info.rate_kbit || target == info.rate_kbit + cap_extra;
            // Reclaiming is never delayed by the change threshold, so the pool is not exceeded.
            if target != t.ceil_kbit
                && (at_limit || target < t.ceil_kbit || target.abs_diff(t.ceil_kbit) >= threshold)
            {
                t.ceil_kbit = target;
                changed = true;
            }
            borrowed += t.ceil_kbit.saturating_sub(info.rate_kbit);
        }
        self.pool_kbit = pool;
        self.borrowed_kbit = borrowed;
        self.last_sample = Some(now);
        changed
    }

    fn summary(&self) -> Value {
        json!({"policy":"priority-protected-adaptive","state":self.state(),
            "poolKbit":self.pool_kbit,"borrowedKbit":self.borrowed_kbit})
    }
}

// One controller per shaped device, shared by the kernel plan (`tc::apply`) and the measurement tick.
// A new plan is first computed on a staged copy and only becomes the active controller once the kernel has
// confirmed it (`commit`); a failed apply discards it, so a rejected registration never leaves state behind.
#[derive(Default)]
struct Entry {
    active: Option<Controller>,
    staged: Option<Controller>,
}

static REGISTRY: Mutex<BTreeMap<String, Entry>> = Mutex::new(BTreeMap::new());

fn registry() -> std::sync::MutexGuard<'static, BTreeMap<String, Entry>> {
    REGISTRY.lock().unwrap_or_else(|e| e.into_inner())
}

/// Compute the plan on a staged copy of the device's controller; nothing is active until `commit`.
pub(crate) fn plan(device: &str, direction: Direction, budget_kbit: u64, infos: Vec<ClassInfo>) {
    let mut registry = registry();
    let entry = registry.entry(device.to_string()).or_default();
    let mut next = entry
        .active
        .clone()
        .unwrap_or_else(|| Controller::new(direction));
    next.plan(Instant::now(), budget_kbit, infos);
    entry.staged = Some(next);
}

/// Throw away a staged plan the kernel did not accept.
pub(crate) fn discard(device: &str) {
    let mut registry = registry();
    if let Some(e) = registry.get_mut(device) {
        e.staged = None;
        if e.active.is_none() {
            registry.remove(device);
        }
    }
}

/// Ceiling of a class in the staged plan if there is one, otherwise in the active controller.
pub(crate) fn ceil(device: &str, class: &str) -> Option<u64> {
    registry().get(device).and_then(|e| {
        e.staged
            .as_ref()
            .or(e.active.as_ref())
            .and_then(|c| c.ceil(class))
    })
}

pub(crate) fn observe(device: &str, stats: &BTreeMap<String, ClassStat>) -> bool {
    registry()
        .get_mut(device)
        .and_then(|e| e.active.as_mut())
        .is_some_and(|c| c.observe(Instant::now(), stats) || c.pending())
}

pub(crate) fn pending_changes(device: &str) -> Vec<ClassChange> {
    registry()
        .get(device)
        .and_then(|e| e.active.as_ref())
        .map_or_else(Vec::new, Controller::pending_changes)
}

pub(crate) fn mark_applied(device: &str, class: &str, ceil_kbit: u64) {
    if let Some(c) = registry().get_mut(device).and_then(|e| e.active.as_mut()) {
        c.mark_applied(class, ceil_kbit);
    }
}

/// The kernel confirmed the staged plan: it becomes the active controller and its ceilings count as applied.
pub(crate) fn commit(device: &str) {
    if let Some(e) = registry().get_mut(device) {
        if let Some(staged) = e.staged.take() {
            e.active = Some(staged);
        }
        if let Some(c) = e.active.as_mut() {
            c.commit();
        }
    }
}

pub(crate) fn summary(device: &str) -> Value {
    registry().get(device).map_or(Value::Null, |e| {
        e.staged
            .as_ref()
            .or(e.active.as_ref())
            .map_or(Value::Null, Controller::summary)
    })
}

pub(crate) fn release(device: &str) {
    registry().remove(device);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(class: &str, rank: u8, rate: u64, cap: u64) -> ClassInfo {
        ClassInfo {
            class: class.into(),
            model: format!("m{class}"),
            rank,
            rate_kbit: rate,
            cap_kbit: cap,
            guaranteed: rate > crate::tc::PREEMPTED_FLOOR_KBIT,
        }
    }
    fn stat(bytes: u64, backlog: u64, drops: u64) -> ClassStat {
        ClassStat {
            bytes,
            backlog,
            drops,
            overlimits: 0,
            ..ClassStat::default()
        }
    }
    // 15 Mbit budget: Emergency 7 and Realtime 8 guaranteed, Deadline and BestEffort preempted (8 kbit floor).
    fn setup(direction: Direction) -> (Controller, Instant) {
        let t0 = Instant::now();
        let mut c = Controller::new(direction);
        c.plan(
            t0,
            15_000,
            vec![
                info("7a:1", 0, 7_000, 7_000),
                info("7a:2", 1, 8_000, 15_000),
                info("7a:3", 2, 64, 15_000),
                info("7a:4", 3, 64, 15_000),
            ],
        );
        (c, t0)
    }
    // kbit/s per class -> bytes accumulated over `secs`.
    fn feed(
        c: &mut Controller,
        at: Instant,
        total: &mut [u64; 4],
        kbit: [u64; 4],
        backlog: [u64; 4],
        secs: f64,
    ) -> bool {
        let mut map = BTreeMap::new();
        for i in 0..4 {
            total[i] += (kbit[i] as f64 * 1000.0 / 8.0 * secs) as u64;
            map.insert(format!("7a:{}", i + 1), stat(total[i], backlog[i], 0));
        }
        c.observe(at, &map)
    }
    fn run(
        c: &mut Controller,
        t0: Instant,
        total: &mut [u64; 4],
        from: f64,
        to: f64,
        kbit: [u64; 4],
        backlog: [u64; 4],
    ) {
        let mut s = from;
        while s < to {
            feed(
                c,
                t0 + Duration::from_secs_f64(s),
                total,
                kbit,
                backlog,
                0.25,
            );
            s += 0.25;
        }
    }

    #[test]
    fn protected_at_first_and_while_higher_classes_use_their_rate() {
        let (mut c, t0) = setup(Direction::Downlink);
        assert_eq!(c.ceil("7a:3"), Some(64));
        let mut total = [0u64; 4];
        // Emergency and Realtime run at their rate, lower classes are backlogged: nothing may be borrowed.
        run(
            &mut c,
            t0,
            &mut total,
            0.0,
            20.0,
            [7_000, 8_000, 64, 64],
            [0, 0, 100_000, 100_000],
        );
        assert_eq!(c.ceil("7a:3"), Some(64));
        assert_eq!(c.ceil("7a:4"), Some(64));
        assert_eq!(c.state(), "protected");
    }

    #[test]
    fn calm_slack_is_lent_slowly_and_reclaimed_immediately() {
        let (mut c, t0) = setup(Direction::Downlink);
        let mut total = [0u64; 4];
        // Emergency idle: after the hold time Deadline borrows step by step, never above the safety margin.
        run(
            &mut c,
            t0,
            &mut total,
            0.0,
            12.0,
            [100, 8_000, 800, 800],
            [0, 0, 100_000, 100_000],
        );
        let lent = c.ceil("7a:3").unwrap() + c.ceil("7a:4").unwrap() - 128;
        assert!(lent > 0, "idle Emergency capacity is lent");
        assert!(
            lent <= 7_000 - 1_500,
            "lent {lent} stays within slack minus margin"
        );
        assert!(c.ceil("7a:2").unwrap() >= 8_000);
        // Emergency returns at its rate: the pool closes at once and the lower classes fall back to their floor.
        let mut reclaimed = None;
        let mut s = 12.0;
        while s < 20.0 {
            feed(
                &mut c,
                t0 + Duration::from_secs_f64(s),
                &mut total,
                [7_000, 8_000, 800, 800],
                [0, 0, 100_000, 100_000],
                0.25,
            );
            if reclaimed.is_none() && c.ceil("7a:3") == Some(64) && c.ceil("7a:4") == Some(64) {
                reclaimed = Some(s - 12.0);
            }
            s += 0.25;
        }
        let took = reclaimed.expect("borrowing is reclaimed");
        assert!(took <= 1.0, "reclaimed after {took}s");
    }

    #[test]
    fn backed_off_higher_class_is_not_mistaken_for_idle() {
        let (mut c, t0) = setup(Direction::Downlink);
        let mut total = [0u64; 4];
        // Realtime shows backlog (its queue is not empty) although it sends little: it keeps its capacity.
        run(
            &mut c,
            t0,
            &mut total,
            0.0,
            20.0,
            [100, 3_000, 800, 800],
            [0, 50_000, 100_000, 100_000],
        );
        assert_eq!(
            c.ceil("7a:2"),
            Some(8_000).map(|r| c.ceil("7a:2").unwrap().max(r))
        );
        // Only Emergency (idle) may lend; Realtime's 8 Mbit stay out of the pool.
        let lent = c.ceil("7a:3").unwrap() + c.ceil("7a:4").unwrap() - 128;
        assert!(lent <= 7_000 - 1_500, "lent {lent}");
    }

    #[test]
    fn uplink_lends_faster_than_downlink() {
        let (mut down, t0) = setup(Direction::Downlink);
        let (mut up, _) = setup(Direction::Uplink);
        let (mut a, mut b) = ([0u64; 4], [0u64; 4]);
        run(
            &mut down,
            t0,
            &mut a,
            0.0,
            3.0,
            [100, 8_000, 800, 800],
            [0, 0, 100_000, 100_000],
        );
        run(
            &mut up,
            t0,
            &mut b,
            0.0,
            3.0,
            [100, 8_000, 800, 800],
            [0, 0, 100_000, 100_000],
        );
        let lent = |c: &Controller| c.ceil("7a:3").unwrap() + c.ceil("7a:4").unwrap() - 128;
        assert_eq!(lent(&down), 0, "Downlink still holds its hold time");
        assert!(lent(&up) > 0, "Uplink already lends");
    }

    #[test]
    fn capacity_drop_restarts_protected_and_a_class_never_exceeds_its_cap() {
        let (mut c, t0) = setup(Direction::Uplink);
        let mut total = [0u64; 4];
        run(
            &mut c,
            t0,
            &mut total,
            0.0,
            20.0,
            [100, 8_000, 3_000, 3_000],
            [0, 0, 100_000, 100_000],
        );
        assert!(c.ceil("7a:3").unwrap() > 64);
        assert!(c.ceil("7a:3").unwrap() <= 15_000);
        c.plan(
            t0 + Duration::from_secs(20),
            8_000,
            vec![
                info("7a:1", 0, 7_000, 7_000),
                info("7a:2", 1, 992, 8_000),
                info("7a:3", 2, 64, 8_000),
                info("7a:4", 3, 64, 8_000),
            ],
        );
        assert_eq!(c.ceil("7a:3"), Some(64));
        assert_eq!(c.ceil("7a:4"), Some(64));
    }

    // Saturated TCP-like senders behind HTB: throughput = min(offered, ceil), backlog while offered > ceil.
    fn follow(
        c: &mut Controller,
        t0: Instant,
        total: &mut Vec<u64>,
        from: f64,
        to: f64,
        offered: &[u64],
    ) {
        let mut s = from;
        while s < to {
            let mut map = BTreeMap::new();
            for (i, offer) in offered.iter().enumerate() {
                let class = format!("7a:{}", i + 1);
                let ceil = c.ceil(&class).unwrap();
                total[i] += ((*offer).min(ceil) as f64 * 1000.0 / 8.0 * 0.25) as u64;
                let backlog = if *offer > ceil { 100_000 } else { 0 };
                map.insert(class, stat(total[i], backlog, 0));
            }
            c.observe(t0 + Duration::from_secs_f64(s), &map);
            s += 0.25;
        }
    }
    // 30 Mbit budget as in the simulator: Emergency 7, Realtime 15 (cap 15.9), BestEffort 8 guaranteed (cap 30).
    fn simulator_plan(direction: Direction) -> (Controller, Instant) {
        let t0 = Instant::now();
        let mut c = Controller::new(direction);
        c.plan(
            t0,
            30_000,
            vec![
                info("7a:1", 0, 7_000, 7_420),
                info("7a:2", 1, 15_000, 15_900),
                info("7a:3", 3, 8_000, 30_000),
            ],
        );
        (c, t0)
    }

    #[test]
    fn lending_keeps_ramping_until_the_pool_is_used_and_is_reclaimed_at_once() {
        for direction in [Direction::Downlink, Direction::Uplink] {
            let (mut c, t0) = simulator_plan(direction);
            let mut total = vec![0u64; 3];
            // Emergency idle, Realtime and BestEffort want more than their rate.
            follow(&mut c, t0, &mut total, 0.0, 30.0, &[100, 25_000, 30_000]);
            let lent = (c.ceil("7a:2").unwrap() - 15_000) + (c.ceil("7a:3").unwrap() - 8_000);
            assert!(
                lent >= 3_500,
                "{direction:?}: lent only {lent} kbit of the idle Emergency capacity"
            );
            assert_eq!(
                c.ceil("7a:2"),
                Some(15_900),
                "Realtime is raised to its policy cap"
            );
            assert!(
                c.ceil("7a:3").unwrap() > 8_000 + 1_500,
                "BestEffort keeps ramping"
            );
            // Emergency returns at its rate: the pool closes and both borrowers fall back to their rate.
            let mut s = 30.0;
            let mut back = None;
            while s < 40.0 && back.is_none() {
                follow(
                    &mut c,
                    t0,
                    &mut total,
                    s,
                    s + 0.25,
                    &[7_000, 25_000, 30_000],
                );
                s += 0.25;
                if c.ceil("7a:2") == Some(15_000) && c.ceil("7a:3") == Some(8_000) {
                    back = Some(s - 30.0);
                }
            }
            let took = back.expect("borrowing is reclaimed");
            assert!(took <= 1.0, "{direction:?}: reclaimed after {took}s");
        }
    }

    // Idle Emergency, busy Realtime: Deadline and BestEffort borrow Emergency's capacity.
    fn borrowing_controller() -> (Controller, Instant, [u64; 4]) {
        let (mut c, t0) = setup(Direction::Downlink);
        let mut total = [0u64; 4];
        run(
            &mut c,
            t0,
            &mut total,
            0.0,
            12.0,
            [100, 8_000, 800, 800],
            [0, 0, 100_000, 100_000],
        );
        (c, t0, total)
    }

    #[test]
    fn slot_reused_by_another_model_starts_protected() {
        let (mut c, t0, _) = borrowing_controller();
        assert!(c.ceil("7a:3").unwrap() > 64, "the old model borrowed");
        // The Deadline model is removed: BestEffort is compacted into slot 7a:3.
        c.plan(
            t0 + Duration::from_secs(12),
            15_000,
            vec![
                info("7a:1", 0, 7_000, 7_000),
                info("7a:2", 1, 8_000, 15_000),
                ClassInfo {
                    class: "7a:3".into(),
                    model: "m7a:4".into(),
                    rank: 3,
                    rate_kbit: 64,
                    cap_kbit: 15_000,
                    guaranteed: false,
                },
            ],
        );
        assert_eq!(c.ceil("7a:3"), Some(64), "no borrowing state is inherited");
        assert_eq!(c.ceil("7a:4"), None);
    }

    #[test]
    fn higher_class_drops_reclaim_lower_borrowing_at_once() {
        let (mut c, t0, mut total) = borrowing_controller();
        assert!(c.ceil("7a:3").unwrap() > 64);
        let mut drops = 0;
        let mut reclaimed = None;
        let mut s = 12.0;
        while s < 16.0 {
            drops += 5;
            let mut map = BTreeMap::new();
            for i in 0..4 {
                total[i] += (1_000.0 / 8.0 * 0.25 * [100, 8_000, 800, 800][i] as f64) as u64;
                let d = if i == 1 { drops } else { 0 };
                map.insert(format!("7a:{}", i + 1), stat(total[i], 0, d));
            }
            c.observe(t0 + Duration::from_secs_f64(s), &map);
            if reclaimed.is_none() && c.ceil("7a:3") == Some(64) && c.ceil("7a:4") == Some(64) {
                reclaimed = Some(s - 12.0);
            }
            s += 0.25;
        }
        let took = reclaimed.expect("lower classes give the capacity back");
        assert!(took <= 0.5, "reclaimed after {took}s");
    }

    #[test]
    fn unconfirmed_ceiling_is_retried_until_committed() {
        let (mut c, _, _) = borrowing_controller();
        assert!(c.pending(), "a changed ceiling is not applied yet");
        c.commit();
        assert!(!c.pending());
    }

    #[test]
    fn downlink_does_not_lend_from_a_slow_but_active_class() {
        let (mut c, t0) = setup(Direction::Downlink);
        let mut total = [0u64; 4];
        // Emergency sends 3 Mbit of 7: it may be backing off after radio loss, so it is not idle.
        run(
            &mut c,
            t0,
            &mut total,
            0.0,
            20.0,
            [3_000, 8_000, 800, 800],
            [0, 0, 100_000, 100_000],
        );
        assert_eq!(c.ceil("7a:3"), Some(64));
        assert_eq!(c.ceil("7a:4"), Some(64));
    }

    #[test]
    fn pending_changes_list_only_unconfirmed_ceilings() {
        let (mut c, _, _) = borrowing_controller();
        let pending = c.pending_changes();
        assert!(!pending.is_empty());
        let first = pending[0].clone();
        c.mark_applied(&first.class, first.ceil_kbit);
        assert!(c.pending_changes().iter().all(|p| p.class != first.class));
        // A stale confirmation for an older ceiling does not count.
        c.mark_applied(&first.class, first.ceil_kbit + 1);
        c.commit();
        assert!(c.pending_changes().is_empty());
    }

    #[test]
    fn within_radio_jitter_scales_ceiling_without_resetting_hold() {
        let t0 = Instant::now();
        let mut c = Controller::new(Direction::Downlink);
        // 5G 97 Mbps: Deadline allocated 75M but using only 4M (calm), BestEffort at 64 kbit/s floor.
        let plan_at = |dl: u64| {
            vec![
                info("7a:1", 0, 7_000, 7_420),
                info("7a:2", 1, 15_000, 15_900),
                info("7a:3", 2, dl, dl),
                info("7a:4", 3, 64, 31_800),
            ]
        };
        c.plan(t0, 97_000, plan_at(75_000));
        let mut total = [0u64; 4];
        run(
            &mut c,
            t0,
            &mut total,
            0.0,
            10.0,
            [7_000, 15_000, 4_000, 4_000],
            [0, 0, 0, 100_000],
        );
        let before = c.ceil("7a:4").unwrap();
        assert!(before > 2_000, "BestEffort borrowed on 5G: {before}");
        // 5G jitter: 97 -> 80 Mbps (-17.5%) must scale smoothly, NOT snap to 64 kbit/s.
        c.plan(t0 + Duration::from_secs(10), 80_000, plan_at(58_000));
        let scaled = c.ceil("7a:4").unwrap();
        assert!(
            scaled > 1_000 && scaled < before,
            "jitter scales ceil smoothly ({before} -> {scaled})"
        );
        // Severe handover: 80 -> 15 Mbps (-81%) resets back to protected 64 kbit/s floor.
        c.plan(
            t0 + Duration::from_secs(11),
            15_000,
            vec![
                info("7a:1", 0, 7_000, 7_420),
                info("7a:2", 1, 7_983, 15_000),
                info("7a:3", 2, 64, 14_134),
                info("7a:4", 3, 64, 15_000),
            ],
        );
        assert_eq!(c.ceil("7a:4"), Some(64));
    }

    #[test]
    fn startup_silence_before_traffic_does_not_open_borrowing() {
        let (mut c, t0) = setup(Direction::Downlink);
        let mut total = [0u64; 4];
        // 10 s of total silence (startup barrier): must stay protected and never open pool.
        run(
            &mut c,
            t0,
            &mut total,
            0.0,
            10.0,
            [0, 0, 0, 0],
            [0, 0, 0, 0],
        );
        assert_eq!(c.state(), "protected");
        assert_eq!(c.ceil("7a:3"), Some(64));
        assert_eq!(c.ceil("7a:4"), Some(64));
    }

    #[test]
    fn recovering_low_rate_flow_keeps_ceiling_and_ramps_on_headroom() {
        let t0 = Instant::now();
        let mut c = Controller::new(Direction::Downlink);
        c.plan(
            t0,
            80_000,
            vec![
                info("7a:1", 0, 7_000, 7_420),
                info("7a:2", 1, 15_000, 15_900),
                info("7a:3", 2, 58_000, 58_000),
                info("7a:4", 3, 64, 31_800),
            ],
        );
        let mut total = [0u64; 4];
        // First 6 s: Deadline calm at 3M, BestEffort pinned at 64 kbit/s with backlog -> opens 1 step (~2 Mbps).
        run(
            &mut c,
            t0,
            &mut total,
            0.0,
            6.0,
            [7_000, 15_000, 3_000, 64],
            [0, 0, 0, 50_000],
        );
        let opened = c.ceil("7a:4").unwrap();
        assert!(opened >= 2_000, "opened first step: {opened}");
        // Next tick: backlog drains, recovering UDP sends only 100 kbit/s -> must NOT snap back to 64 kbit/s.
        feed(
            &mut c,
            t0 + Duration::from_secs_f64(6.0),
            &mut total,
            [7_000, 15_000, 3_000, 100],
            [0, 0, 0, 0],
            0.25,
        );
        assert_eq!(
            c.ceil("7a:4"),
            Some(opened),
            "100 kbit/s recovering flow keeps its ceiling"
        );
        // Once it climbs to 80% of opened ceiling without backlog, headroom triggers the next ramp step.
        let probe = (opened as f64 * 0.80) as u64;
        feed(
            &mut c,
            t0 + Duration::from_secs_f64(6.25),
            &mut total,
            [7_000, 15_000, 3_000, probe],
            [0, 0, 0, 0],
            0.25,
        );
        assert!(
            c.ceil("7a:4").unwrap() > opened,
            "headroom ramps ceiling before hitting drops"
        );
    }

    fn same_infos() -> Vec<ClassInfo> {
        vec![
            info("7a:1", 0, 7_000, 7_000),
            info("7a:2", 1, 8_000, 15_000),
            info("7a:3", 2, 64, 15_000),
            info("7a:4", 3, 64, 15_000),
        ]
    }

    #[test]
    fn a_budget_drop_of_exactly_the_severe_limit_resets_borrowing() {
        let (mut c, t0, _) = borrowing_controller();
        assert!(c.ceil("7a:3").unwrap() > 64, "the class borrowed");
        // 15_000 -> 9_750 is exactly -35 %: the limit is inclusive.
        c.plan(t0 + Duration::from_secs(12), 9_750, same_infos());
        assert_eq!(c.ceil("7a:3"), Some(64));
        assert_eq!(c.ceil("7a:4"), Some(64));
    }

    #[test]
    fn a_smaller_budget_trims_borrowing_to_the_scaled_pool_at_once() {
        let (mut c, t0, _) = borrowing_controller();
        let extra = |c: &Controller| -> u64 {
            c.infos
                .iter()
                .map(|i| c.ceil(&i.class).unwrap().saturating_sub(i.rate_kbit))
                .sum()
        };
        let pool = c.pool_kbit;
        assert!(extra(&c) > 0 && pool > 0, "borrowing before the drop");
        // -20 %: below the severe limit, so no reset, but the total must follow the smaller pool.
        c.plan(t0 + Duration::from_secs(12), 12_000, same_infos());
        let allowed = c.pool_kbit;
        assert!(allowed < pool, "pool scaled down ({pool} -> {allowed})");
        assert!(
            extra(&c) <= allowed,
            "borrowed {} stays within the scaled pool {allowed}",
            extra(&c)
        );
    }

    #[test]
    fn idle_detection_has_hysteresis_between_enter_and_exit() {
        // A class that is lending keeps lending at 20 % usage (exit limit 25 %).
        let (mut c, t0) = setup(Direction::Downlink);
        let mut total = [0u64; 4];
        run(
            &mut c,
            t0,
            &mut total,
            0.0,
            3.0,
            [700, 8_000, 800, 800],
            [0, 0, 0, 0],
        );
        assert!(c.tracks["7a:1"].lending, "10 % usage lends");
        run(
            &mut c,
            t0,
            &mut total,
            3.0,
            8.0,
            [1_400, 8_000, 800, 800],
            [0, 0, 0, 0],
        );
        assert!(c.tracks["7a:1"].lending, "20 % keeps lending");
        // A class that stopped lending does not start again at 20 % (enter limit 15 %).
        let (mut c, t0) = setup(Direction::Downlink);
        let mut total = [0u64; 4];
        run(
            &mut c,
            t0,
            &mut total,
            0.0,
            5.0,
            [2_800, 8_000, 800, 800],
            [0, 0, 0, 0],
        );
        assert!(!c.tracks["7a:1"].lending, "40 % does not lend");
        run(
            &mut c,
            t0,
            &mut total,
            5.0,
            10.0,
            [1_400, 8_000, 800, 800],
            [0, 0, 0, 0],
        );
        assert!(!c.tracks["7a:1"].lending, "20 % does not start lending");
    }

    #[test]
    fn a_staged_plan_is_not_active_until_the_kernel_confirmed_it() {
        let dev = "test-stage-commit";
        let infos = same_infos();
        plan(dev, Direction::Downlink, 15_000, infos);
        // Staged: visible to the apply that is in progress, but not to the measurement tick.
        assert_eq!(ceil(dev, "7a:1"), Some(7_000));
        assert!(pending_changes(dev).is_empty(), "nothing is active yet");
        assert!(!observe(dev, &BTreeMap::new()));
        commit(dev);
        assert_eq!(ceil(dev, "7a:1"), Some(7_000));
        assert!(
            pending_changes(dev).is_empty(),
            "committed ceilings are applied"
        );
        release(dev);
        assert_eq!(ceil(dev, "7a:1"), None);
    }

    #[test]
    fn a_rejected_plan_leaves_the_active_controller_untouched() {
        let dev = "test-stage-discard";
        plan(dev, Direction::Downlink, 15_000, same_infos());
        commit(dev);
        // A new Model whose registration the kernel rejects.
        let mut bigger = same_infos();
        bigger.push(info("7a:5", 3, 64, 15_000));
        plan(dev, Direction::Downlink, 15_000, bigger);
        assert_eq!(ceil(dev, "7a:5"), Some(64), "the apply in progress sees it");
        discard(dev);
        assert_eq!(ceil(dev, "7a:5"), None, "the rejected class is gone");
        assert_eq!(ceil(dev, "7a:1"), Some(7_000), "the old plan is intact");
        // A failed first plan leaves nothing behind.
        let fresh = "test-stage-first";
        plan(fresh, Direction::Uplink, 15_000, same_infos());
        discard(fresh);
        assert_eq!(ceil(fresh, "7a:1"), None);
        assert!(summary(fresh).is_null());
        release(dev);
    }

    #[test]
    fn guaranteed_flag_separates_allocated_floor_rate_from_preempted_class() {
        // Under tight budgets (e.g. 1 Mbit with 15 models), a guaranteed class may be trimmed down to the
        // 64 kbit/s kernel rate while still holding allocated_mbps > 0.0. Its drops must still reclaim lower
        // borrowing rather than being ignored as a preempted floor.
        let t0 = Instant::now();
        let mut c = Controller::new(Direction::Uplink);
        c.plan(
            t0,
            1_000,
            vec![
                ClassInfo {
                    class: "7b:1".into(),
                    model: "em1".into(),
                    rank: 0,
                    rate_kbit: 103,
                    cap_kbit: 1_000,
                    guaranteed: true,
                },
                ClassInfo {
                    class: "7b:2".into(),
                    model: "em2".into(),
                    rank: 0,
                    rate_kbit: 64,
                    cap_kbit: 1_000,
                    guaranteed: true,
                },
                ClassInfo {
                    class: "7b:3".into(),
                    model: "be".into(),
                    rank: 3,
                    rate_kbit: 64,
                    cap_kbit: 1_000,
                    guaranteed: false,
                },
            ],
        );
        // Prime traffic_seen with em1 and em2 idle while be is backlogged so be borrows.
        let mut total = [0u64; 3];
        let mut step =
            |c: &mut Controller, t: f64, kbps: [u64; 3], backlog: [u64; 3], drops: [u64; 3]| {
                let mut map = BTreeMap::new();
                for i in 0..3 {
                    total[i] += (kbps[i] as f64 * 1_000.0 / 8.0 * 0.25) as u64;
                    map.insert(
                        format!("7b:{}", i + 1),
                        stat(total[i], backlog[i], drops[i]),
                    );
                }
                c.observe(t0 + Duration::from_secs_f64(t), &map);
            };
        let mut t = 0.0;
        while t < 3.0 {
            step(&mut c, t, [0, 0, 100], [0, 0, 2000], [0, 0, 0]);
            t += 0.25;
        }
        assert!(c.ceil("7b:3").unwrap() > 64, "be borrowed idle slack");
        // Now em2 (rate_kbit == 64, guaranteed == true) experiences drops -> must reclaim be's borrowing.
        step(&mut c, t, [0, 64, 100], [0, 0, 2000], [0, 3, 0]);
        assert_eq!(
            c.ceil("7b:3"),
            Some(64),
            "drops on an allocated class trimmed to 64 kbit/s must still reclaim lower borrowing"
        );
    }
}
