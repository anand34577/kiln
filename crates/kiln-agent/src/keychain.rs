//! API keys in the system's own store: Credential Manager on Windows, Keychain
//! on macOS, the Secret Service on Linux. Calls can block; keep them off the
//! interface thread.

use keyring::{Entry, Error};

use crate::{AgentError, ProviderConfig, Result};

const SERVICE: &str = "kiln";

/// The address is part of the name, so pointing a provider at another server
/// never sends it the old key.
fn entry(provider: &ProviderConfig) -> std::result::Result<Entry, Error> {
    Entry::new(SERVICE, &format!("{} {}", provider.id, provider.base_url))
}

fn unavailable(error: Error) -> AgentError {
    AgentError::Config(format!("the system keychain did not answer: {error}"))
}

pub fn read(provider: &ProviderConfig) -> Option<String> {
    entry(provider).ok()?.get_password().ok()
}

pub fn store(provider: &ProviderConfig, key: &str) -> Result<()> {
    if !provider.is_private() {
        return Err(AgentError::Config(
            "this address uses plain http, so the key would cross the network unprotected. Use https."
                .into(),
        ));
    }
    let entry = entry(provider).map_err(unavailable)?;
    entry.set_password(key.trim()).map_err(unavailable)
}

/// Forget the key. Nothing stored is fine too.
pub fn remove(provider: &ProviderConfig) -> Result<()> {
    match entry(provider).and_then(|entry| entry.delete_credential()) {
        Ok(()) | Err(Error::NoEntry) => Ok(()),
        Err(error) => Err(unavailable(error)),
    }
}

/// Writes to the real keychain, so it runs only when asked for:
/// `cargo test -p kiln-agent keychain -- --ignored`
#[test]
#[ignore = "uses the system keychain"]
fn a_key_is_stored_read_and_removed() {
    let provider = ProviderConfig {
        id: format!("kiln-test-{}", std::process::id()),
        base_url: "https://example.invalid".into(),
        ..Default::default()
    };
    assert_eq!(read(&provider), None);
    store(&provider, " secret\n").unwrap();
    let moved = ProviderConfig {
        base_url: "https://elsewhere.invalid".into(),
        ..provider.clone()
    };
    let found = (read(&provider), read(&moved));
    remove(&provider).unwrap();
    assert_eq!(found, (Some("secret".into()), None));
    assert_eq!(read(&provider), None);
    remove(&provider).unwrap();
}
