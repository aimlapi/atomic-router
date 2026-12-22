//! Settings snapshot source (D102); `store` implements `SettingsSource` and the
//! composition root injects it into `provider_host`.

use std::collections::BTreeMap;

/// One plugin's effective settings at snapshot time: name → value text
/// (operator value else default; unset omitted).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SettingsSnapshot {
    values: BTreeMap<String, String>,
}

impl SettingsSnapshot {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, name: impl Into<String>, value: impl Into<String>) {
        self.values.insert(name.into(), value.into());
    }

    /// The value text for `name`, if set or defaulted.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }

    pub fn contains(&self, name: &str) -> bool {
        self.values.contains_key(name)
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    pub fn len(&self) -> usize {
        self.values.len()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.values
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
    }
}

impl FromIterator<(String, String)> for SettingsSnapshot {
    fn from_iter<I: IntoIterator<Item = (String, String)>>(iter: I) -> Self {
        Self {
            values: iter.into_iter().collect(),
        }
    }
}

/// Source of per-plugin settings snapshots (D102).
pub trait SettingsSource: Send + Sync {
    fn snapshot(&self, plugin_key: &str) -> SettingsSnapshot;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_holds_values_and_omits_unset() {
        let mut snapshot = SettingsSnapshot::new();
        snapshot.insert("api_key", "secret");
        assert_eq!(snapshot.get("api_key"), Some("secret"));
        assert_eq!(snapshot.get("behavior"), None);
        assert!(!snapshot.contains("behavior"));
        assert_eq!(snapshot.len(), 1);
        assert_eq!(
            snapshot.iter().collect::<Vec<_>>(),
            vec![("api_key", "secret")]
        );
    }
}
