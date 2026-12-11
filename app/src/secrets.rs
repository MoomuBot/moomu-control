//! Tokens live in the operating system's credential store (Windows Credential Manager,
//! macOS Keychain, Secret Service on Linux), never in plain files.
//! Moomu Control keeps only its Moomu sign-in here: Moomu keeps the Kick, Twitch and YouTube
//! sign-ins and lends them.

// Kept from when the app was called Pine, so saved sign-ins survive the rename.
const SERVICE: &str = "app.pine.desktop";
/// Saved by older versions that signed in to StreamElements; removed on start.
const SE_JWT: &str = "streamelements-jwt";
/// Where older versions kept their own Twitch sign-in.
const TWITCH: &str = "twitch-tokens";
const MOOMU: &str = "sylva-token";

fn entry(name: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(SERVICE, name).map_err(|e| format!("credential store unavailable: {e}"))
}

fn read(name: &str) -> Result<Option<String>, String> {
    match entry(name)?.get_password() {
        Ok(v) => Ok(Some(v)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(format!("could not read saved credentials: {e}")),
    }
}

fn write(name: &str, value: &str) -> Result<(), String> {
    entry(name)?
        .set_password(value)
        .map_err(|e| format!("could not save credentials: {e}"))
}

fn delete(name: &str) -> Result<(), String> {
    match entry(name)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(format!("could not remove saved credentials: {e}")),
    }
}

pub fn clear_se_jwt() -> Result<(), String> {
    delete(SE_JWT)
}

pub fn load_moomu() -> Result<Option<String>, String> {
    read(MOOMU)
}

pub fn save_moomu(token: &str) -> Result<(), String> {
    write(MOOMU, token)
}

pub fn clear_moomu() -> Result<(), String> {
    delete(MOOMU)
}

/// Kick, Twitch and YouTube sign-ins that older versions made on this computer, before Moomu
/// kept them. Moomu Control now uses only the sign-ins Moomu lends.
const OLD_SIGN_INS: [&str; 3] = [TWITCH, "kick-tokens", "youtube-tokens"];

/// Removes the sign-ins older versions made on this computer, so a platform that ended one
/// can't warn about it again. Moomu's own sign-in stays. Quiet: an entry that can't be removed
/// is only logged, and is never read again.
pub fn forget_old_sign_ins() {
    for name in OLD_SIGN_INS {
        if let Err(e) = delete(name) {
            log::warn!("{name}: {e}");
        }
    }
}
