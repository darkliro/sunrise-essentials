//! Permission node resolution with Bukkit-style wildcards and numeric group limits.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Limit {
    Unlimited,
    Amount(u32),
}

impl Limit {
    pub fn is_unlimited(self) -> bool {
        matches!(self, Self::Unlimited)
    }

    pub fn amount(self) -> Option<u32> {
        match self {
            Self::Unlimited => None,
            Self::Amount(amount) => Some(amount),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PermissionResolver {
    nodes: BTreeMap<String, bool>,
    groups: BTreeSet<String>,
}

impl PermissionResolver {
    pub fn from_nodes<I, S>(nodes: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut resolver = Self::default();
        for node in nodes {
            let node = node.into();
            resolver.apply(&node);
        }
        resolver
    }

    /// Applies a node spec; a leading `-` denies the node.
    pub fn apply(&mut self, spec: &str) {
        let spec = spec.trim();
        match spec.strip_prefix('-') {
            Some(denied) => self.deny(denied),
            None => self.grant(spec),
        }
    }

    pub fn grant(&mut self, node: &str) {
        let node = node.trim();
        if !node.is_empty() {
            self.nodes.insert(node.to_string(), true);
        }
    }

    pub fn deny(&mut self, node: &str) {
        let node = node.trim();
        if !node.is_empty() {
            self.nodes.insert(node.to_string(), false);
        }
    }

    pub fn revoke(&mut self, node: &str) -> Option<bool> {
        self.nodes.remove(node.trim())
    }

    pub fn add_group(&mut self, group: &str) {
        let group = group.trim();
        if !group.is_empty() {
            self.groups.insert(group.to_string());
        }
    }

    pub fn remove_group(&mut self, group: &str) -> bool {
        self.groups.remove(group.trim())
    }

    pub fn in_group(&self, group: &str) -> bool {
        self.groups.contains(group.trim())
    }

    pub fn groups(&self) -> impl Iterator<Item = &str> {
        self.groups.iter().map(String::as_str)
    }

    pub fn is_set(&self, node: &str) -> bool {
        self.nodes.contains_key(node.trim())
    }

    /// Explicit nodes win; otherwise the most specific wildcard decides and denies win ties.
    pub fn decision(&self, node: &str) -> Option<bool> {
        let node = node.trim();
        if node.is_empty() {
            return None;
        }
        if let Some(allowed) = self.nodes.get(node) {
            return Some(*allowed);
        }
        let mut best: Option<(usize, bool)> = None;
        for (pattern, allowed) in &self.nodes {
            if !pattern.contains('*') || !wildcard_matches(pattern, node) {
                continue;
            }
            let score = specificity(pattern);
            let wins = match best {
                None => true,
                Some((best_score, best_allowed)) => {
                    score > best_score || (score == best_score && !*allowed && best_allowed)
                }
            };
            if wins {
                best = Some((score, *allowed));
            }
        }
        best.map(|(_, allowed)| allowed)
    }

    pub fn has(&self, node: &str) -> bool {
        self.decision(node).unwrap_or(false)
    }

    pub fn has_all<'a, I>(&self, nodes: I) -> bool
    where
        I: IntoIterator<Item = &'a str>,
    {
        nodes.into_iter().all(|node| self.has(node))
    }

    pub fn has_any<'a, I>(&self, nodes: I) -> bool
    where
        I: IntoIterator<Item = &'a str>,
    {
        nodes.into_iter().any(|node| self.has(node))
    }

    /// Resolves `base.unlimited` or the highest granted numeric suffix (`base.5`).
    pub fn limit(&self, base: &str) -> Option<Limit> {
        let base = base.trim().trim_end_matches('.');
        if base.is_empty() {
            return None;
        }
        if self.has(&format!("{base}.unlimited")) {
            return Some(Limit::Unlimited);
        }
        let prefix = format!("{base}.");
        let mut selected: Option<u32> = None;
        for (node, allowed) in &self.nodes {
            if !*allowed {
                continue;
            }
            let Some(suffix) = node.strip_prefix(&prefix) else {
                continue;
            };
            let Ok(amount) = suffix.parse::<u32>() else {
                continue;
            };
            selected = Some(selected.map_or(amount, |current| current.max(amount)));
        }
        selected.map(Limit::Amount)
    }

    /// Picks the highest configured limit across the player's groups, falling back to `default`.
    pub fn group_limit(&self, base: &str, limits: &BTreeMap<String, u32>) -> Limit {
        if self.has(&format!("{}.unlimited", base.trim().trim_end_matches('.'))) {
            return Limit::Unlimited;
        }
        let mut selected: Option<u32> = None;
        for group in &self.groups {
            if let Some(amount) = limits.get(group) {
                selected = Some(selected.map_or(*amount, |current| current.max(*amount)));
            }
        }
        if let Some(amount) = selected {
            return Limit::Amount(amount);
        }
        let fallback = limits.get("default").copied().unwrap_or(0);
        Limit::Amount(fallback)
    }
}

fn specificity(pattern: &str) -> usize {
    pattern.chars().filter(|ch| *ch != '*').count()
}

fn wildcard_matches(pattern: &str, node: &str) -> bool {
    fn matches_segments(pattern: &[&str], node: &[&str]) -> bool {
        match pattern.split_first() {
            None => node.is_empty(),
            Some((&"*", rest)) => {
                if rest.is_empty() {
                    return true;
                }
                (0..=node.len()).any(|skip| matches_segments(rest, &node[skip..]))
            }
            Some((segment, rest)) => match node.split_first() {
                Some((first, remaining)) if first == segment => matches_segments(rest, remaining),
                _ => false,
            },
        }
    }

    let pattern_segments: Vec<&str> = pattern.split('.').collect();
    let node_segments: Vec<&str> = node.split('.').collect();
    matches_segments(&pattern_segments, &node_segments)
}

impl sunrise_plugin_sdk::permission::PermissionProvider for PermissionResolver {
    fn check_permission(
        &self,
        _player: sunrise_plugin_sdk::identity::PlayerId,
        node: &str,
    ) -> sunrise_plugin_sdk::permission::Tristate {
        self.decision(node).into()
    }
}

#[cfg(test)]
mod sdk_bridge_tests {
    use super::*;
    use sunrise_plugin_sdk::permission::{PermissionProvider, Tristate};

    #[test]
    fn permission_resolver_implements_sdk_provider() {
        let resolver =
            PermissionResolver::from_nodes(["essentials.home", "-essentials.home.other"]);
        let pid = crate::to_sdk_player_id(7);
        assert_eq!(crate::from_sdk_player_id(pid), 7);
        assert_eq!(
            resolver.check_permission(pid, "essentials.home"),
            Tristate::True
        );
        assert_eq!(
            resolver.check_permission(pid, "essentials.home.other"),
            Tristate::False
        );
        assert_eq!(
            resolver.check_permission(pid, "essentials.warp"),
            Tristate::Undefined
        );
    }
}
