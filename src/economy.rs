use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{EssentialsError, MoneyCents, PlayerId, Result};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EconomyConfig {
    pub currency_symbol: String,
    pub currency_singular: String,
    pub currency_plural: String,
    pub starting_balance: MoneyCents,
    pub min_balance: MoneyCents,
    pub max_balance: MoneyCents,
    pub min_pay_amount: MoneyCents,
}

impl Default for EconomyConfig {
    fn default() -> Self {
        Self {
            currency_symbol: "$".to_string(),
            currency_singular: "dollar".to_string(),
            currency_plural: "dollars".to_string(),
            starting_balance: 0,
            min_balance: 0,
            max_balance: 1_000_000_000_000,
            min_pay_amount: 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EcoAction {
    Give,
    Take,
    Set,
    Reset,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BaltopEntry {
    pub player: PlayerId,
    pub balance: MoneyCents,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EconomyLedger {
    config: EconomyConfig,
    balances: BTreeMap<PlayerId, MoneyCents>,
    pay_disabled: BTreeSet<PlayerId>,
}

impl EconomyLedger {
    pub fn new(config: EconomyConfig) -> Self {
        Self {
            config,
            balances: BTreeMap::new(),
            pay_disabled: BTreeSet::new(),
        }
    }

    pub fn config(&self) -> &EconomyConfig {
        &self.config
    }

    pub fn format_money(&self, cents: MoneyCents) -> String {
        let sign = if cents < 0 { "-" } else { "" };
        let abs = cents.unsigned_abs();
        let whole = abs / 100;
        let frac = abs % 100;
        format!("{sign}{}{whole}.{frac:02}", self.config.currency_symbol)
    }

    pub fn has_account(&self, player: PlayerId) -> bool {
        self.balances.contains_key(&player)
    }

    pub fn create_account(&mut self, player: PlayerId) -> bool {
        if self.balances.contains_key(&player) {
            return false;
        }
        let initial = self
            .config
            .starting_balance
            .clamp(self.config.min_balance, self.config.max_balance);
        self.balances.insert(player, initial);
        true
    }

    pub fn balance(&self, player: PlayerId) -> MoneyCents {
        self.balances
            .get(&player)
            .copied()
            .unwrap_or(self.config.starting_balance)
    }

    pub fn set_balance(&mut self, player: PlayerId, amount: MoneyCents) -> Result<MoneyCents> {
        if amount < self.config.min_balance || amount > self.config.max_balance {
            return Err(EssentialsError::InvalidArgument(format!(
                "balance {amount} out of allowed range {}..={}",
                self.config.min_balance, self.config.max_balance
            )));
        }
        self.balances.insert(player, amount);
        Ok(amount)
    }

    pub fn deposit(&mut self, player: PlayerId, amount: MoneyCents) -> Result<MoneyCents> {
        if amount <= 0 {
            return Err(EssentialsError::InvalidArgument(
                "deposit amount must be positive".to_string(),
            ));
        }
        let current = self.balance(player);
        let next = current
            .checked_add(amount)
            .ok_or_else(|| EssentialsError::InvalidArgument("balance overflow".to_string()))?;
        if next > self.config.max_balance {
            return Err(EssentialsError::InvalidArgument(format!(
                "deposit exceeds max balance {}",
                self.config.max_balance
            )));
        }
        self.balances.insert(player, next);
        Ok(next)
    }

    pub fn withdraw(&mut self, player: PlayerId, amount: MoneyCents) -> Result<MoneyCents> {
        if amount <= 0 {
            return Err(EssentialsError::InvalidArgument(
                "withdraw amount must be positive".to_string(),
            ));
        }
        let current = self.balance(player);
        let next = current
            .checked_sub(amount)
            .ok_or_else(|| EssentialsError::InvalidArgument("balance underflow".to_string()))?;
        if next < self.config.min_balance {
            return Err(EssentialsError::InsufficientFunds {
                required: amount,
                available: current - self.config.min_balance,
            });
        }
        self.balances.insert(player, next);
        Ok(next)
    }

    pub fn reset_balance(&mut self, player: PlayerId) -> Result<MoneyCents> {
        let initial = self
            .config
            .starting_balance
            .clamp(self.config.min_balance, self.config.max_balance);
        self.balances.insert(player, initial);
        Ok(initial)
    }

    pub fn toggle_pay(&mut self, player: PlayerId) -> bool {
        if !self.pay_disabled.remove(&player) {
            self.pay_disabled.insert(player);
            false
        } else {
            true
        }
    }

    pub fn is_pay_enabled(&self, player: PlayerId) -> bool {
        !self.pay_disabled.contains(&player)
    }

    pub fn cmd_bal(&self, target: PlayerId) -> MoneyCents {
        self.balance(target)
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
        if amount < self.config.min_pay_amount {
            return Err(EssentialsError::InvalidArgument(format!(
                "minimum payment is {}",
                self.format_money(self.config.min_pay_amount)
            )));
        }
        if !self.is_pay_enabled(to) {
            return Err(EssentialsError::PermissionDenied(
                "recipient has payments disabled".to_string(),
            ));
        }
        let sender_bal = self.balance(from);
        let receiver_bal = self.balance(to);
        let next_sender = sender_bal
            .checked_sub(amount)
            .ok_or_else(|| EssentialsError::InvalidArgument("balance underflow".to_string()))?;
        if next_sender < self.config.min_balance {
            return Err(EssentialsError::InsufficientFunds {
                required: amount,
                available: sender_bal - self.config.min_balance,
            });
        }
        let next_receiver = receiver_bal
            .checked_add(amount)
            .ok_or_else(|| EssentialsError::InvalidArgument("balance overflow".to_string()))?;
        if next_receiver > self.config.max_balance {
            return Err(EssentialsError::InvalidArgument(format!(
                "payment exceeds recipient max balance {}",
                self.config.max_balance
            )));
        }
        self.balances.insert(from, next_sender);
        self.balances.insert(to, next_receiver);
        Ok((next_sender, next_receiver))
    }

    pub fn cmd_eco(
        &mut self,
        action: EcoAction,
        target: PlayerId,
        amount: Option<MoneyCents>,
    ) -> Result<MoneyCents> {
        match action {
            EcoAction::Give => {
                let amt = amount.ok_or_else(|| {
                    EssentialsError::InvalidArgument("eco give requires an amount".to_string())
                })?;
                self.deposit(target, amt)
            }
            EcoAction::Take => {
                let amt = amount.ok_or_else(|| {
                    EssentialsError::InvalidArgument("eco take requires an amount".to_string())
                })?;
                self.withdraw(target, amt)
            }
            EcoAction::Set => {
                let amt = amount.ok_or_else(|| {
                    EssentialsError::InvalidArgument("eco set requires an amount".to_string())
                })?;
                self.set_balance(target, amt)
            }
            EcoAction::Reset => self.reset_balance(target),
        }
    }

    pub fn cmd_baltop(&self, page: usize, page_size: usize) -> Vec<BaltopEntry> {
        if page == 0 || page_size == 0 {
            return Vec::new();
        }
        let mut entries: Vec<BaltopEntry> = self
            .balances
            .iter()
            .map(|(&player, &balance)| BaltopEntry { player, balance })
            .collect();
        entries.sort_by(|a, b| {
            b.balance
                .cmp(&a.balance)
                .then_with(|| a.player.cmp(&b.player))
        });
        let start = (page - 1).saturating_mul(page_size);
        entries.into_iter().skip(start).take(page_size).collect()
    }

    pub fn known_players(&self) -> Vec<PlayerId> {
        self.balances.keys().copied().collect()
    }
}
