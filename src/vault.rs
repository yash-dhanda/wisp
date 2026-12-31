//! Where the account's secrets are kept on this device: the session and the data key. The Keychain on
//! macOS, a file sealed by Windows for this user alone (DPAPI), a file only its owner can read on Linux.
//! Never in a log or an error text.

use crate::{
    account::{Key, Recovery, b64, unb64, valid_token},
    json::{self, Json},
    network,
};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

/// An account that was asked of the server and whose answer has not come.
#[derive(Clone, PartialEq)]
pub struct Draft {
    /// As the server knows it (`account::username`).
    pub user: String,
    pub data: Key,
    pub recovery: Recovery,
}

#[derive(Clone, Default, PartialEq)]
pub struct Secrets {
    /// None: logged out, but profiles that are still here may be locked with `data`.
    pub session: Option<String>,
    /// The key everything of the account is locked with.
    pub data: Option<Key>,
    /// The key of the account before, while what is locked with it is being locked with `data`.
    pub old: Option<Key>,
    /// The recovery code of an account made here, until the user said it is saved.
    pub recovery: Option<Recovery>,
    /// Kept from before an account is asked for: the server can make it and the answer get lost, and
    /// its recovery code is nowhere else.
    pub draft: Option<Draft>,
}

pub struct Vault {
    dir: PathBuf,
}

impl Vault {
    /// `dir` is the account's folder.
    pub fn new(dir: &Path) -> Vault {
        Vault { dir: dir.to_path_buf() }
    }

    /// An error means they are there and cannot be read now, for example because the Keychain is locked.
    pub fn load(&self) -> io::Result<Secrets> {
        let Some(bytes) = store::read(&self.dir)? else { return Ok(Secrets::default()) };
        let all = std::str::from_utf8(&bytes).ok().and_then(json::parse).ok_or_else(|| io::Error::other("What wisp kept there is damaged."))?;
        let bytes = |key: &str| all.get(key).and_then(Json::str).and_then(unb64);
        Ok(Secrets {
            session: all.get("session").and_then(Json::str).filter(|s| valid_token(s)).map(str::to_string),
            data: bytes("data").and_then(|b| b.try_into().ok()),
            old: bytes("old").and_then(|b| b.try_into().ok()),
            recovery: bytes("recovery").and_then(|b| b.try_into().ok()),
            draft: all.get("draft_user").and_then(Json::str).and_then(|user| {
                Some(Draft { user: user.to_string(), data: bytes("draft_data")?.try_into().ok()?, recovery: bytes("draft_recovery")?.try_into().ok()? })
            }),
        })
    }

    pub fn save(&self, secrets: &Secrets) -> io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let all = [("session", secrets.session.clone()), ("data", secrets.data.map(|k| b64(&k))), ("old", secrets.old.map(|k| b64(&k))), ("recovery", secrets.recovery.map(|k| b64(&k)))];
        let draft = secrets.draft.as_ref();
        let draft = [("draft_user", draft.map(|d| d.user.clone())), ("draft_data", draft.map(|d| b64(&d.data))), ("draft_recovery", draft.map(|d| b64(&d.recovery)))];
        // Every value is base64url or a username (a-z, 0-9, . _ -), so none needs escaping.
        let all: Vec<String> = all.into_iter().chain(draft).filter_map(|(key, value)| Some(format!("\"{key}\":\"{}\"", value?))).collect();
        store::write(&self.dir, format!("{{{}}}", all.join(",")).as_bytes())
    }

    pub fn clear(&self) {
        store::remove(&self.dir);
    }
}

#[cfg(target_os = "macos")]
mod store {
    use super::*;
    use network::secret;

    /// Names the Keychain item: random, so two folders never share one.
    const ID: &str = "keychain_id";

    /// None: there is none. An error means there may be one that cannot be read now.
    fn account(dir: &Path) -> io::Result<Option<String>> {
        match fs::read(dir.join(ID)) {
            Ok(id) => Ok(String::from_utf8(id).ok().filter(|id| id.starts_with("account-"))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn read(dir: &Path) -> io::Result<Option<Vec<u8>>> {
        account(dir)?.map_or(Ok(None), |id| secret::read(secret::service(dir), &id))
    }

    pub fn write(dir: &Path, bytes: &[u8]) -> io::Result<()> {
        let id = match account(dir)? {
            Some(id) => id,
            None => {
                let id = format!("account-{}", b64(&crate::account::random::<16>()));
                network::write_atomic(&dir.join(ID), id.as_bytes(), true)?;
                id
            }
        };
        secret::write(secret::service(dir), &id, "Wisp account", bytes)
    }

    pub fn remove(dir: &Path) {
        // An item the Keychain keeps stays named: the next login writes over it, the next logout tries again.
        if let Ok(Some(id)) = account(dir)
            && secret::remove(secret::service(dir), &id)
        {
            let _ = fs::remove_file(dir.join(ID));
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod store {
    use super::*;

    const FILE: &str = "secret";

    pub fn read(dir: &Path) -> io::Result<Option<Vec<u8>>> {
        match fs::read(dir.join(FILE)) {
            Ok(bytes) => lock(&bytes, false).map(Some),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn write(dir: &Path, bytes: &[u8]) -> io::Result<()> {
        network::write_atomic(&dir.join(FILE), &lock(bytes, true)?, true)
    }

    pub fn remove(dir: &Path) {
        let _ = fs::remove_file(dir.join(FILE));
    }

    /// Linux: the file's mode is its lock.
    #[cfg(not(windows))]
    fn lock(bytes: &[u8], _: bool) -> io::Result<Vec<u8>> {
        Ok(bytes.to_vec())
    }

    /// Seals (`shut`) or opens for this Windows user on this computer. Windows shows nothing for it.
    #[cfg(windows)]
    fn lock(bytes: &[u8], shut: bool) -> io::Result<Vec<u8>> {
        use windows::Win32::{
            Foundation::{HLOCAL, LocalFree},
            Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData},
        };
        let given = CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_ptr().cast_mut() };
        let mut made = CRYPT_INTEGER_BLOB::default();
        // SAFETY: `given` points at `bytes` for the length of the call, which only reads it; `made` gets a
        // buffer of `cbData` bytes that is copied, then freed once.
        unsafe {
            if shut {
                CryptProtectData(&given, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut made)?;
            } else {
                CryptUnprotectData(&given, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut made)?;
            }
            let out = std::slice::from_raw_parts(made.pbData, made.cbData as usize).to_vec();
            LocalFree(Some(HLOCAL(made.pbData.cast())));
            Ok(out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account::random;

    #[test]
    fn secrets_come_back_and_go_for_good_and_are_nowhere_in_the_clear() {
        let dir = std::env::temp_dir().join(format!("wisp-vault-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let vault = Vault::new(&dir);
        assert!(vault.load().unwrap() == Secrets::default(), "nothing yet");
        let token = b64(&random::<32>());
        let all = Secrets { session: Some(token.clone()), data: Some(random()), old: Some(random()), recovery: Some(random()), draft: Some(Draft { user: "a.b_c-1".into(), data: random(), recovery: random() }) };
        vault.save(&all).unwrap();
        assert!(Vault::new(&dir).load().unwrap() == all);
        for file in fs::read_dir(&dir).unwrap().flatten() {
            let bytes = fs::read(file.path()).unwrap();
            let there = bytes.windows(token.len()).any(|w| w == token.as_bytes());
            assert!(!there || cfg!(target_os = "linux"), "{:?} has the session in the clear", file.file_name());
            #[cfg(target_os = "linux")]
            {
                use std::os::unix::fs::PermissionsExt;
                assert!(!there || file.metadata().unwrap().permissions().mode() & 0o777 == 0o600);
            }
        }
        let fewer = Secrets { data: all.data, ..Secrets::default() };
        vault.save(&fewer).unwrap();
        assert!(vault.load().unwrap() == fewer);
        vault.clear();
        assert!(vault.load().unwrap() == Secrets::default());
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_id_that_cannot_be_read_is_not_taken_for_logged_out() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("wisp-vault-id-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let vault = Vault::new(&dir);
        let all = Secrets { data: Some(random()), ..Secrets::default() };
        vault.save(&all).unwrap();
        let (file, mode) = (dir.join("keychain_id"), |m| fs::Permissions::from_mode(m));
        let id = fs::read(&file).unwrap();
        fs::set_permissions(&file, mode(0o000)).unwrap();
        let (loaded, saved) = (vault.load(), vault.save(&Secrets::default()));
        vault.clear();
        fs::set_permissions(&file, mode(0o600)).ok();
        let (kept, after) = (fs::read(&file).ok(), vault.load());
        vault.clear();
        // Put back if it was lost, so that the test leaves no item behind.
        fs::write(&file, &id).unwrap();
        vault.clear();
        let _ = fs::remove_dir_all(&dir);
        assert!(loaded.is_err(), "it is there and cannot be read now");
        assert!(saved.is_err(), "and nothing takes its place");
        assert!(kept == Some(id) && after.unwrap() == all);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_key_the_keychain_keeps_is_still_pointed_to() {
        use network::secret::REFUSE_REMOVE;
        let dir = std::env::temp_dir().join(format!("wisp-vault-kept-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let vault = Vault::new(&dir);
        let all = Secrets { data: Some(random()), ..Secrets::default() };
        vault.save(&all).unwrap();
        let id = fs::read(dir.join("keychain_id")).unwrap();
        REFUSE_REMOVE.set(true);
        vault.clear();
        REFUSE_REMOVE.set(false);
        let kept = fs::read(dir.join("keychain_id")).ok();
        // Put back if it was lost, so that the test leaves no item behind.
        fs::write(dir.join("keychain_id"), &id).unwrap();
        vault.clear();
        let gone = !dir.join("keychain_id").exists() && vault.load().unwrap() == Secrets::default();
        let _ = fs::remove_dir_all(&dir);
        assert!(kept == Some(id), "the item is still there, so its name is kept");
        assert!(gone, "and the next time it goes");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn tests_never_use_the_items_of_the_real_wisp() {
        use network::secret::service;
        assert_eq!(service(&crate::data_root().join(".account")), "wisp");
        assert_ne!(service(&std::env::temp_dir().join("x/.account")), "wisp");
        assert_ne!(service(Path::new("")), "wisp");
    }
}
