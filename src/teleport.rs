use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::{EssentialsError, Location, PlayerId, Result};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TeleportConfig {
    pub warmup_secs: u64,
    pub cooldown_secs: u64,
    pub tpa_timeout_secs: u64,
    pub cancel_on_move: bool,
    pub cancel_on_move_threshold: f64,
    pub safe_teleport: bool,
    pub save_back_on_death: bool,
    pub tpr_min_radius: f64,
    pub tpr_max_radius: f64,
}

impl Default for TeleportConfig {
    fn default() -> Self {
        Self {
            warmup_secs: 0,
            cooldown_secs: 0,
            tpa_timeout_secs: 120,
            cancel_on_move: true,
            cancel_on_move_threshold: 0.25,
            safe_teleport: true,
            save_back_on_death: true,
            tpr_min_radius: 100.0,
            tpr_max_radius: 5000.0,
        }
    }
}

pub trait SafeLocationResolver {
    fn resolve_safe(&self, target: &Location) -> Result<Location>;

    fn highest_safe_y(&self, world: &str, x: f64, z: f64) -> Result<f64> {
        let _ = (world, x, z);
        Err(EssentialsError::InvalidArgument(
            "world height query unavailable".into(),
        ))
    }

    fn lowest_safe_y(&self, world: &str, x: f64, z: f64) -> Result<f64> {
        let _ = (world, x, z);
        Err(EssentialsError::InvalidArgument(
            "world depth query unavailable".into(),
        ))
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct PassthroughSafeResolver;

impl SafeLocationResolver for PassthroughSafeResolver {
    fn resolve_safe(&self, target: &Location) -> Result<Location> {
        Ok(target.clone())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TeleportReason {
    Command,
    Home,
    Warp,
    Spawn,
    Tpa,
    Back,
    Top,
    Bottom,
    Jump,
    Random,
    World,
    Direct,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct TeleportOptions {
    pub bypass_cooldown: bool,
    pub bypass_warmup: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingTeleport {
    pub player: PlayerId,
    pub origin: Location,
    pub destination: Location,
    pub requested_at: u64,
    pub execute_at: u64,
    pub reason: TeleportReason,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TeleportOutcome {
    Executed {
        player: PlayerId,
        from: Location,
        to: Location,
        reason: TeleportReason,
    },
    WarmupStarted {
        player: PlayerId,
        execute_at: u64,
        destination: Location,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum TeleportTickEvent {
    Executed {
        player: PlayerId,
        from: Location,
        to: Location,
        reason: TeleportReason,
    },
    Failed {
        player: PlayerId,
        message: String,
    },
    TpaExpired {
        requester: PlayerId,
        target: PlayerId,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TpaKind {
    ToTarget,
    TargetToRequester,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TpaRequest {
    pub requester: PlayerId,
    pub target: PlayerId,
    pub kind: TpaKind,
    pub created_at: u64,
    pub expires_at: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TpaDispatch {
    Pending(TpaRequest),
    AutoAccepted(TeleportOutcome),
}

#[derive(Debug, Clone)]
pub struct TeleportEngine {
    pub config: TeleportConfig,
    last_teleport_at: BTreeMap<PlayerId, u64>,
    pending_warmups: BTreeMap<PlayerId, PendingTeleport>,
    back_locations: BTreeMap<PlayerId, Location>,
    tpa_requests: Vec<TpaRequest>,
    tp_disabled: HashSet<PlayerId>,
    tp_auto: HashSet<PlayerId>,
}

impl Default for TeleportEngine {
    fn default() -> Self {
        Self::new(TeleportConfig::default())
    }
}

impl TeleportEngine {
    pub fn new(config: TeleportConfig) -> Self {
        Self {
            config,
            last_teleport_at: BTreeMap::new(),
            pending_warmups: BTreeMap::new(),
            back_locations: BTreeMap::new(),
            tpa_requests: Vec::new(),
            tp_disabled: HashSet::new(),
            tp_auto: HashSet::new(),
        }
    }

    pub fn is_tp_enabled(&self, player: PlayerId) -> bool {
        !self.tp_disabled.contains(&player)
    }

    pub fn set_tp_enabled(&mut self, player: PlayerId, enabled: bool) {
        if enabled {
            self.tp_disabled.remove(&player);
        } else {
            self.tp_disabled.insert(player);
        }
    }

    pub fn toggle_tp(&mut self, player: PlayerId) -> bool {
        let next = !self.is_tp_enabled(player);
        self.set_tp_enabled(player, next);
        next
    }

    pub fn is_tp_auto(&self, player: PlayerId) -> bool {
        self.tp_auto.contains(&player)
    }

    pub fn set_tp_auto(&mut self, player: PlayerId, enabled: bool) {
        if enabled {
            self.tp_auto.insert(player);
        } else {
            self.tp_auto.remove(&player);
        }
    }

    pub fn toggle_tp_auto(&mut self, player: PlayerId) -> bool {
        let next = !self.is_tp_auto(player);
        self.set_tp_auto(player, next);
        next
    }

    pub fn back_location(&self, player: PlayerId) -> Option<&Location> {
        self.back_locations.get(&player)
    }

    pub fn set_back_location(&mut self, player: PlayerId, location: Location) {
        self.back_locations.insert(player, location);
    }

    pub fn record_death(&mut self, player: PlayerId, death_location: Location) {
        if self.config.save_back_on_death {
            self.back_locations.insert(player, death_location);
        }
    }

    pub fn pending_warmup(&self, player: PlayerId) -> Option<&PendingTeleport> {
        self.pending_warmups.get(&player)
    }

    pub fn check_cooldown(&self, player: PlayerId, now_secs: u64, bypass: bool) -> Result<()> {
        if bypass || self.config.cooldown_secs == 0 {
            return Ok(());
        }
        if let Some(&last) = self.last_teleport_at.get(&player) {
            let elapsed = now_secs.saturating_sub(last);
            if elapsed < self.config.cooldown_secs {
                return Err(EssentialsError::CooldownActive {
                    remaining_secs: self.config.cooldown_secs - elapsed,
                });
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn request_teleport(
        &mut self,
        player: PlayerId,
        origin: Location,
        destination: Location,
        now_secs: u64,
        options: TeleportOptions,
        reason: TeleportReason,
        resolver: &dyn SafeLocationResolver,
    ) -> Result<TeleportOutcome> {
        self.check_cooldown(player, now_secs, options.bypass_cooldown)?;
        let resolved_dest = if self.config.safe_teleport {
            resolver.resolve_safe(&destination)?
        } else {
            destination
        };

        if !options.bypass_warmup && self.config.warmup_secs > 0 {
            let execute_at = now_secs.saturating_add(self.config.warmup_secs);
            self.pending_warmups.insert(
                player,
                PendingTeleport {
                    player,
                    origin,
                    destination: resolved_dest.clone(),
                    requested_at: now_secs,
                    execute_at,
                    reason,
                },
            );
            return Ok(TeleportOutcome::WarmupStarted {
                player,
                execute_at,
                destination: resolved_dest,
            });
        }

        self.back_locations.insert(player, origin.clone());
        self.last_teleport_at.insert(player, now_secs);
        self.pending_warmups.remove(&player);
        Ok(TeleportOutcome::Executed {
            player,
            from: origin,
            to: resolved_dest,
            reason,
        })
    }

    pub fn on_player_move(&mut self, player: PlayerId, current_pos: &Location) -> bool {
        if !self.config.cancel_on_move {
            return false;
        }
        let should_cancel = match self.pending_warmups.get(&player) {
            Some(pending) => {
                pending.origin.world != current_pos.world
                    || distance_sq(&pending.origin, current_pos)
                        > self.config.cancel_on_move_threshold
                            * self.config.cancel_on_move_threshold
            }
            None => false,
        };
        if should_cancel {
            self.pending_warmups.remove(&player);
            true
        } else {
            false
        }
    }

    pub fn tick(
        &mut self,
        now_secs: u64,
        resolver: &dyn SafeLocationResolver,
    ) -> Vec<TeleportTickEvent> {
        let mut events = Vec::new();

        let due_players: Vec<PlayerId> = self
            .pending_warmups
            .iter()
            .filter(|(_, p)| p.execute_at <= now_secs)
            .map(|(&id, _)| id)
            .collect();

        for player in due_players {
            if let Some(pending) = self.pending_warmups.remove(&player) {
                let target = if self.config.safe_teleport {
                    resolver.resolve_safe(&pending.destination)
                } else {
                    Ok(pending.destination)
                };
                match target {
                    Ok(to) => {
                        self.back_locations.insert(player, pending.origin.clone());
                        self.last_teleport_at.insert(player, now_secs);
                        events.push(TeleportTickEvent::Executed {
                            player,
                            from: pending.origin,
                            to,
                            reason: pending.reason,
                        });
                    }
                    Err(err) => {
                        events.push(TeleportTickEvent::Failed {
                            player,
                            message: err.to_string(),
                        });
                    }
                }
            }
        }

        let mut kept = Vec::with_capacity(self.tpa_requests.len());
        for req in self.tpa_requests.drain(..) {
            if req.expires_at <= now_secs {
                events.push(TeleportTickEvent::TpaExpired {
                    requester: req.requester,
                    target: req.target,
                });
            } else {
                kept.push(req);
            }
        }
        self.tpa_requests = kept;

        events
    }

    pub fn back(
        &mut self,
        player: PlayerId,
        current_location: Location,
        now_secs: u64,
        options: TeleportOptions,
        resolver: &dyn SafeLocationResolver,
    ) -> Result<TeleportOutcome> {
        let dest =
            self.back_locations.get(&player).cloned().ok_or_else(|| {
                EssentialsError::InvalidArgument("no back location recorded".into())
            })?;
        self.request_teleport(
            player,
            current_location,
            dest,
            now_secs,
            options,
            TeleportReason::Back,
            resolver,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn send_tpa(
        &mut self,
        requester: PlayerId,
        target: PlayerId,
        kind: TpaKind,
        requester_loc: Location,
        target_loc: Location,
        now_secs: u64,
        options: TeleportOptions,
        resolver: &dyn SafeLocationResolver,
    ) -> Result<TpaDispatch> {
        if requester == target {
            return Err(EssentialsError::InvalidArgument(
                "cannot send teleport request to yourself".into(),
            ));
        }
        if !self.is_tp_enabled(target) {
            return Err(EssentialsError::PermissionDenied(
                "target has teleportation disabled".into(),
            ));
        }

        if self.is_tp_auto(target) {
            let (mover, origin, dest) = match kind {
                TpaKind::ToTarget => (requester, requester_loc, target_loc),
                TpaKind::TargetToRequester => (target, target_loc, requester_loc),
            };
            let outcome = self.request_teleport(
                mover,
                origin,
                dest,
                now_secs,
                options,
                TeleportReason::Tpa,
                resolver,
            )?;
            return Ok(TpaDispatch::AutoAccepted(outcome));
        }

        self.tpa_requests
            .retain(|r| !(r.requester == requester && r.target == target));
        let req = TpaRequest {
            requester,
            target,
            kind,
            created_at: now_secs,
            expires_at: now_secs.saturating_add(self.config.tpa_timeout_secs),
        };
        self.tpa_requests.push(req.clone());
        Ok(TpaDispatch::Pending(req))
    }

    pub fn send_tpaall(
        &mut self,
        requester: PlayerId,
        targets: &[(PlayerId, Location)],
        requester_loc: &Location,
        now_secs: u64,
        options: TeleportOptions,
        resolver: &dyn SafeLocationResolver,
    ) -> Vec<(PlayerId, Result<TpaDispatch>)> {
        let mut results = Vec::new();
        for (target, target_loc) in targets {
            if *target == requester {
                continue;
            }
            let res = self.send_tpa(
                requester,
                *target,
                TpaKind::TargetToRequester,
                requester_loc.clone(),
                target_loc.clone(),
                now_secs,
                options,
                resolver,
            );
            results.push((*target, res));
        }
        results
    }

    #[allow(clippy::too_many_arguments)]
    pub fn accept_tpa(
        &mut self,
        target: PlayerId,
        requester_filter: Option<PlayerId>,
        requester_loc: Location,
        target_loc: Location,
        now_secs: u64,
        options: TeleportOptions,
        resolver: &dyn SafeLocationResolver,
    ) -> Result<TeleportOutcome> {
        let idx = self
            .tpa_requests
            .iter()
            .rposition(|r| {
                r.target == target
                    && r.expires_at > now_secs
                    && requester_filter.is_none_or(|req| r.requester == req)
            })
            .ok_or_else(|| {
                EssentialsError::InvalidArgument("no pending teleport request found".into())
            })?;
        let req = self.tpa_requests.remove(idx);
        let (mover, origin, dest) = match req.kind {
            TpaKind::ToTarget => (req.requester, requester_loc, target_loc),
            TpaKind::TargetToRequester => (req.target, target_loc, requester_loc),
        };
        self.request_teleport(
            mover,
            origin,
            dest,
            now_secs,
            options,
            TeleportReason::Tpa,
            resolver,
        )
    }

    pub fn deny_tpa(
        &mut self,
        target: PlayerId,
        requester_filter: Option<PlayerId>,
        now_secs: u64,
    ) -> Result<TpaRequest> {
        let idx = self
            .tpa_requests
            .iter()
            .rposition(|r| {
                r.target == target
                    && r.expires_at > now_secs
                    && requester_filter.is_none_or(|req| r.requester == req)
            })
            .ok_or_else(|| {
                EssentialsError::InvalidArgument("no pending teleport request found".into())
            })?;
        Ok(self.tpa_requests.remove(idx))
    }

    pub fn cancel_tpa(&mut self, requester: PlayerId, target_filter: Option<PlayerId>) -> usize {
        let before = self.tpa_requests.len();
        self.tpa_requests
            .retain(|r| !(r.requester == requester && target_filter.is_none_or(|t| r.target == t)));
        before - self.tpa_requests.len()
    }

    pub fn pending_tpa_for(&self, target: PlayerId, now_secs: u64) -> Vec<TpaRequest> {
        self.tpa_requests
            .iter()
            .filter(|r| r.target == target && r.expires_at > now_secs)
            .cloned()
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn tp(
        &mut self,
        mover: PlayerId,
        mover_loc: Location,
        target: PlayerId,
        target_loc: Location,
        override_toggle: bool,
        now_secs: u64,
        options: TeleportOptions,
        resolver: &dyn SafeLocationResolver,
    ) -> Result<TeleportOutcome> {
        if !override_toggle && !self.is_tp_enabled(target) {
            return Err(EssentialsError::PermissionDenied(
                "target has teleportation disabled".into(),
            ));
        }
        self.request_teleport(
            mover,
            mover_loc,
            target_loc,
            now_secs,
            options,
            TeleportReason::Direct,
            resolver,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn tphere(
        &mut self,
        requester_loc: Location,
        target: PlayerId,
        target_loc: Location,
        override_toggle: bool,
        now_secs: u64,
        options: TeleportOptions,
        resolver: &dyn SafeLocationResolver,
    ) -> Result<TeleportOutcome> {
        if !override_toggle && !self.is_tp_enabled(target) {
            return Err(EssentialsError::PermissionDenied(
                "target has teleportation disabled".into(),
            ));
        }
        self.request_teleport(
            target,
            target_loc,
            requester_loc,
            now_secs,
            options,
            TeleportReason::Direct,
            resolver,
        )
    }

    pub fn tpall(
        &mut self,
        destination: &Location,
        players: &[(PlayerId, Location)],
        now_secs: u64,
        options: TeleportOptions,
        resolver: &dyn SafeLocationResolver,
    ) -> Vec<(PlayerId, Result<TeleportOutcome>)> {
        players
            .iter()
            .map(|(player, origin)| {
                let res = self.request_teleport(
                    *player,
                    origin.clone(),
                    destination.clone(),
                    now_secs,
                    options,
                    TeleportReason::Direct,
                    resolver,
                );
                (*player, res)
            })
            .collect()
    }

    pub fn tppos(
        &mut self,
        player: PlayerId,
        origin: Location,
        destination: Location,
        now_secs: u64,
        options: TeleportOptions,
        resolver: &dyn SafeLocationResolver,
    ) -> Result<TeleportOutcome> {
        self.request_teleport(
            player,
            origin,
            destination,
            now_secs,
            options,
            TeleportReason::Command,
            resolver,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn tpr(
        &mut self,
        player: PlayerId,
        origin: Location,
        center: &Location,
        seed: u64,
        now_secs: u64,
        options: TeleportOptions,
        resolver: &dyn SafeLocationResolver,
    ) -> Result<TeleportOutcome> {
        let min_r = self.config.tpr_min_radius.max(0.0);
        let max_r = self.config.tpr_max_radius.max(min_r);
        let (angle_unit, radius_unit) = deterministic_unit_pair(seed);
        let angle = angle_unit * std::f64::consts::TAU;
        let radius = min_r + (max_r - min_r) * radius_unit;
        let x = center.x + radius * angle.cos();
        let z = center.z + radius * angle.sin();
        let y = resolver
            .highest_safe_y(&center.world, x, z)
            .unwrap_or(center.y);
        let candidate = Location::new(center.world.clone(), x, y, z);
        self.request_teleport(
            player,
            origin,
            candidate,
            now_secs,
            options,
            TeleportReason::Random,
            resolver,
        )
    }

    pub fn top(
        &mut self,
        player: PlayerId,
        origin: Location,
        now_secs: u64,
        options: TeleportOptions,
        resolver: &dyn SafeLocationResolver,
    ) -> Result<TeleportOutcome> {
        let top_y = resolver.highest_safe_y(&origin.world, origin.x, origin.z)?;
        let mut dest = origin.clone();
        dest.y = top_y;
        self.request_teleport(
            player,
            origin,
            dest,
            now_secs,
            options,
            TeleportReason::Top,
            resolver,
        )
    }

    pub fn bottom(
        &mut self,
        player: PlayerId,
        origin: Location,
        now_secs: u64,
        options: TeleportOptions,
        resolver: &dyn SafeLocationResolver,
    ) -> Result<TeleportOutcome> {
        let bottom_y = resolver.lowest_safe_y(&origin.world, origin.x, origin.z)?;
        let mut dest = origin.clone();
        dest.y = bottom_y;
        self.request_teleport(
            player,
            origin,
            dest,
            now_secs,
            options,
            TeleportReason::Bottom,
            resolver,
        )
    }

    pub fn jump(
        &mut self,
        player: PlayerId,
        origin: Location,
        target_block: Location,
        now_secs: u64,
        options: TeleportOptions,
        resolver: &dyn SafeLocationResolver,
    ) -> Result<TeleportOutcome> {
        self.request_teleport(
            player,
            origin,
            target_block,
            now_secs,
            options,
            TeleportReason::Jump,
            resolver,
        )
    }

    pub fn world(
        &mut self,
        player: PlayerId,
        origin: Location,
        world_spawn: Location,
        now_secs: u64,
        options: TeleportOptions,
        resolver: &dyn SafeLocationResolver,
    ) -> Result<TeleportOutcome> {
        self.request_teleport(
            player,
            origin,
            world_spawn,
            now_secs,
            options,
            TeleportReason::World,
            resolver,
        )
    }
}

fn distance_sq(a: &Location, b: &Location) -> f64 {
    let dx = a.x - b.x;
    let dy = a.y - b.y;
    let dz = a.z - b.z;
    dx * dx + dy * dy + dz * dz
}

fn deterministic_unit_pair(seed: u64) -> (f64, f64) {
    let mut x = seed ^ 0x9E37_79B9_7F4A_7C15;
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    let a = (x >> 11) as f64 / ((1u64 << 53) as f64);

    let mut y = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    y = (y ^ (y >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    y = (y ^ (y >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    y ^= y >> 31;
    let b = (y >> 11) as f64 / ((1u64 << 53) as f64);
    (a, b)
}
