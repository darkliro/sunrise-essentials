use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use sunrise_vault::{Economy, EconomyResponse, PlayerRef};
use uuid::Uuid;

use crate::economy::{BaltopEntry, EcoAction, EconomyLedger};
use crate::{EssentialsError, MoneyCents, PlayerId, Result};

pub fn player_id_from_ref(player: &PlayerRef) -> PlayerId {
    player.uuid.as_u128()
}

pub fn player_ref_from_id(player: PlayerId) -> PlayerRef {
    PlayerRef::by_uuid(Uuid::from_u128(player))
}

pub fn cents_to_f64(cents: MoneyCents) -> f64 {
    cents as f64 / 100.0
}

pub fn f64_to_cents(amount: f64) -> Result<MoneyCents> {
    if !amount.is_finite() {
        return Err(EssentialsError::InvalidArgument(
            "amount must be finite".to_string(),
        ));
    }
    Ok((amount * 100.0).round() as MoneyCents)
}

pub struct VaultEconomyBridge {
    ledger: Arc<RwLock<EconomyLedger>>,
    enabled: AtomicBool,
}

impl VaultEconomyBridge {
    pub fn new(ledger: Arc<RwLock<EconomyLedger>>) -> Self {
        Self {
            ledger,
            enabled: AtomicBool::new(true),
        }
    }

    pub fn ledger(&self) -> &Arc<RwLock<EconomyLedger>> {
        &self.ledger
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::SeqCst);
    }
}

impl Economy for VaultEconomyBridge {
    fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::SeqCst)
    }

    fn name(&self) -> &str {
        "SunriseEssentials"
    }

    fn fractional_digits(&self) -> i32 {
        2
    }

    fn format(&self, amount: f64) -> String {
        let cents = f64_to_cents(amount).unwrap_or(0);
        match self.ledger.read() {
            Ok(guard) => guard.format_money(cents),
            Err(_) => format!("${amount:.2}"),
        }
    }

    fn currency_name_plural(&self) -> &str {
        "dollars"
    }

    fn currency_name_singular(&self) -> &str {
        "dollar"
    }

    fn has_account(&self, player: &PlayerRef, _world: Option<&str>) -> bool {
        let id = player_id_from_ref(player);
        self.ledger
            .read()
            .map(|guard| guard.has_account(id))
            .unwrap_or(false)
    }

    fn create_player_account(&self, player: &PlayerRef, _world: Option<&str>) -> bool {
        let id = player_id_from_ref(player);
        self.ledger
            .write()
            .map(|mut guard| guard.create_account(id))
            .unwrap_or(false)
    }

    fn get_balance(&self, player: &PlayerRef, _world: Option<&str>) -> f64 {
        let id = player_id_from_ref(player);
        self.ledger
            .read()
            .map(|guard| cents_to_f64(guard.balance(id)))
            .unwrap_or(0.0)
    }

    fn withdraw_player(
        &self,
        player: &PlayerRef,
        _world: Option<&str>,
        amount: f64,
    ) -> EconomyResponse {
        if !self.is_enabled() {
            return EconomyResponse::failure(amount, 0.0, "Economy provider is disabled");
        }
        let cents = match f64_to_cents(amount) {
            Ok(c) if c > 0 => c,
            _ => {
                let bal = self.get_balance(player, None);
                return EconomyResponse::failure(amount, bal, "Withdraw amount must be positive");
            }
        };
        let id = player_id_from_ref(player);
        let mut guard = match self.ledger.write() {
            Ok(g) => g,
            Err(_) => return EconomyResponse::failure(amount, 0.0, "Economy ledger lock poisoned"),
        };
        match guard.withdraw(id, cents) {
            Ok(next) => EconomyResponse::success(cents_to_f64(cents), cents_to_f64(next)),
            Err(err) => {
                let bal = cents_to_f64(guard.balance(id));
                EconomyResponse::failure(amount, bal, err.to_string())
            }
        }
    }

    fn deposit_player(
        &self,
        player: &PlayerRef,
        _world: Option<&str>,
        amount: f64,
    ) -> EconomyResponse {
        if !self.is_enabled() {
            return EconomyResponse::failure(amount, 0.0, "Economy provider is disabled");
        }
        let cents = match f64_to_cents(amount) {
            Ok(c) if c > 0 => c,
            _ => {
                let bal = self.get_balance(player, None);
                return EconomyResponse::failure(amount, bal, "Deposit amount must be positive");
            }
        };
        let id = player_id_from_ref(player);
        let mut guard = match self.ledger.write() {
            Ok(g) => g,
            Err(_) => return EconomyResponse::failure(amount, 0.0, "Economy ledger lock poisoned"),
        };
        match guard.deposit(id, cents) {
            Ok(next) => EconomyResponse::success(cents_to_f64(cents), cents_to_f64(next)),
            Err(err) => {
                let bal = cents_to_f64(guard.balance(id));
                EconomyResponse::failure(amount, bal, err.to_string())
            }
        }
    }
}

pub struct VaultEconomyService {
    economy: Arc<dyn Economy>,
    starting_balance: MoneyCents,
    min_pay_amount: MoneyCents,
    known_players: BTreeSet<PlayerId>,
    pay_disabled: BTreeSet<PlayerId>,
}

impl VaultEconomyService {
    pub fn new(economy: Arc<dyn Economy>, starting_balance: MoneyCents) -> Self {
        Self {
            economy,
            starting_balance,
            min_pay_amount: 1,
            known_players: BTreeSet::new(),
            pay_disabled: BTreeSet::new(),
        }
    }

    pub fn economy(&self) -> &Arc<dyn Economy> {
        &self.economy
    }

    pub fn track_player(&mut self, player: PlayerId) {
        self.known_players.insert(player);
        let pref = player_ref_from_id(player);
        if !self.economy.has_account(&pref, None) {
            self.economy.create_player_account(&pref, None);
        }
    }

    pub fn toggle_pay(&mut self, player: PlayerId) -> bool {
        if !self.pay_disabled.remove(&player) {
            self.pay_disabled.insert(player);
            false
        } else {
            true
        }
    }

    pub fn cmd_bal(&mut self, target: PlayerId) -> Result<MoneyCents> {
        self.track_player(target);
        let pref = player_ref_from_id(target);
        f64_to_cents(self.economy.get_balance(&pref, None))
    }

    pub fn cmd_pay(
        &mut self,
        from: PlayerId,
        to: PlayerId,
        amount: MoneyCents,
    ) -> Result<(MoneyCents, MoneyCents)> {
        if from == to {
            return Err(EssentialsError::InvalidArgument(
                "cannot pay yourself".to_string(),
            ));
        }
        if amount < self.min_pay_amount {
            return Err(EssentialsError::InvalidArgument(
                "payment amount below minimum".to_string(),
            ));
        }
        if self.pay_disabled.contains(&to) {
            return Err(EssentialsError::PermissionDenied(
                "recipient has payments disabled".to_string(),
            ));
        }
        self.track_player(from);
        self.track_player(to);

        let from_ref = player_ref_from_id(from);
        let to_ref = player_ref_from_id(to);
        let amount_f64 = cents_to_f64(amount);

        let available = f64_to_cents(self.economy.get_balance(&from_ref, None))?;
        if available < amount {
            return Err(EssentialsError::InsufficientFunds {
                required: amount,
                available,
            });
        }

        let withdraw = self.economy.withdraw_player(&from_ref, None, amount_f64);
        if !withdraw.transaction_success() {
            return Err(EssentialsError::InvalidArgument(
                withdraw
                    .error_message
                    .unwrap_or_else(|| "withdraw failed".to_string()),
            ));
        }

        let deposit = self.economy.deposit_player(&to_ref, None, amount_f64);
        if !deposit.transaction_success() {
            // Roll back sender withdrawal if recipient deposit fails.
            let _ = self.economy.deposit_player(&from_ref, None, amount_f64);
            return Err(EssentialsError::InvalidArgument(
                deposit
                    .error_message
                    .unwrap_or_else(|| "deposit failed".to_string()),
            ));
        }

        Ok((
            f64_to_cents(withdraw.balance)?,
            f64_to_cents(deposit.balance)?,
        ))
    }

    pub fn cmd_eco(
        &mut self,
        action: EcoAction,
        target: PlayerId,
        amount: Option<MoneyCents>,
    ) -> Result<MoneyCents> {
        self.track_player(target);
        let pref = player_ref_from_id(target);
        match action {
            EcoAction::Give => {
                let amt = amount.ok_or_else(|| {
                    EssentialsError::InvalidArgument("eco give requires an amount".to_string())
                })?;
                if amt <= 0 {
                    return Err(EssentialsError::InvalidArgument(
                        "eco give amount must be positive".to_string(),
                    ));
                }
                let resp = self.economy.deposit_player(&pref, None, cents_to_f64(amt));
                let bal = resp
                    .into_result()
                    .map_err(EssentialsError::InvalidArgument)?;
                f64_to_cents(bal)
            }
            EcoAction::Take => {
                let amt = amount.ok_or_else(|| {
                    EssentialsError::InvalidArgument("eco take requires an amount".to_string())
                })?;
                if amt <= 0 {
                    return Err(EssentialsError::InvalidArgument(
                        "eco take amount must be positive".to_string(),
                    ));
                }
                let available = f64_to_cents(self.economy.get_balance(&pref, None))?;
                if available < amt {
                    return Err(EssentialsError::InsufficientFunds {
                        required: amt,
                        available,
                    });
                }
                let resp = self.economy.withdraw_player(&pref, None, cents_to_f64(amt));
                let bal = resp
                    .into_result()
                    .map_err(EssentialsError::InvalidArgument)?;
                f64_to_cents(bal)
            }
            EcoAction::Set => {
                let target_bal = amount.ok_or_else(|| {
                    EssentialsError::InvalidArgument("eco set requires an amount".to_string())
                })?;
                self.set_via_vault(&pref, target_bal)
            }
            EcoAction::Reset => self.set_via_vault(&pref, self.starting_balance),
        }
    }

    fn set_via_vault(&self, pref: &PlayerRef, target_bal: MoneyCents) -> Result<MoneyCents> {
        let current = f64_to_cents(self.economy.get_balance(pref, None))?;
        let delta = target_bal - current;
        if delta > 0 {
            let resp = self.economy.deposit_player(pref, None, cents_to_f64(delta));
            let bal = resp
                .into_result()
                .map_err(EssentialsError::InvalidArgument)?;
            f64_to_cents(bal)
        } else if delta < 0 {
            let resp = self
                .economy
                .withdraw_player(pref, None, cents_to_f64(-delta));
            let bal = resp
                .into_result()
                .map_err(EssentialsError::InvalidArgument)?;
            f64_to_cents(bal)
        } else {
            Ok(current)
        }
    }

    pub fn cmd_baltop(&self, page: usize, page_size: usize) -> Vec<BaltopEntry> {
        if page == 0 || page_size == 0 {
            return Vec::new();
        }
        let mut entries: Vec<BaltopEntry> = self
            .known_players
            .iter()
            .filter_map(|&player| {
                let pref = player_ref_from_id(player);
                let balance = f64_to_cents(self.economy.get_balance(&pref, None)).ok()?;
                Some(BaltopEntry { player, balance })
            })
            .collect();
        entries.sort_by(|a, b| {
            b.balance
                .cmp(&a.balance)
                .then_with(|| a.player.cmp(&b.player))
        });
        let start = (page - 1).saturating_mul(page_size);
        entries.into_iter().skip(start).take(page_size).collect()
    }
}
