//! API key disimpan di keyring platform (Windows Credential Manager / Linux Secret Service).
use crate::error::Result;
use keyring::Entry;

const SERVICE: &str = "zcode";

/// Keyring bisa mengembalikan "tidak ada" bila diakses banyak thread sekaligus
/// (beberapa sesi berjalan paralel), jadi semua akses diserialkan.
static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn locked() -> std::sync::MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn entry(provider_id: &str) -> Result<Entry> {
    Ok(Entry::new(SERVICE, provider_id)?)
}

/// Linux Secret Service bisa terkunci atau belum jalan; dianggap "tidak ada" supaya app tetap jalan.
fn is_absent(e: &keyring::Error) -> bool {
    matches!(e, keyring::Error::NoEntry | keyring::Error::NoStorageAccess(_))
}

pub fn set(provider_id: &str, key: &str) -> Result<()> {
    let _guard = locked();
    entry(provider_id)?.set_password(key)?;
    Ok(())
}

pub fn get(provider_id: &str) -> Result<Option<String>> {
    let _guard = locked();
    match entry(provider_id)?.get_password() {
        Ok(p) => Ok(Some(p)),
        Err(e) if is_absent(&e) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub fn delete(provider_id: &str) -> Result<()> {
    let _guard = locked();
    match entry(provider_id)?.delete_credential() {
        Ok(()) => Ok(()),
        Err(e) if is_absent(&e) => Ok(()),
        Err(e) => Err(e.into()),
    }
}
