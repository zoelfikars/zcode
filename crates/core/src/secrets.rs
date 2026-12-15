//! API key disimpan di Windows Credential Manager, bukan di SQLite / JSON.
use crate::error::Result;
use keyring::Entry;

const SERVICE: &str = "zcode";

fn entry(provider_id: &str) -> Result<Entry> {
    Ok(Entry::new(SERVICE, provider_id)?)
}

pub fn set(provider_id: &str, key: &str) -> Result<()> {
    entry(provider_id)?.set_password(key)?;
    Ok(())
}

pub fn get(provider_id: &str) -> Result<Option<String>> {
    match entry(provider_id)?.get_password() {
        Ok(p) => Ok(Some(p)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub fn delete(provider_id: &str) -> Result<()> {
    match entry(provider_id)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(e.into()),
    }
}
