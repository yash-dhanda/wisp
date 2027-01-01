//! Per-profile network settings: the proxy chosen when a profile is created. Saved in the profile
//! folder as `network` (plain `key=value` lines, no password), with the proxy password kept in the
//! system's secure store: the Keychain on macOS, a private file (`network.secret`) elsewhere.
//!
//! Nothing here ever prints or logs a password, and no error message carries one.

use std::{
    fmt, fs,
    io::{self, Read, Write},
    net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs},
    path::Path,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    None,
    Http,
    Socks5,
}

impl Kind {
    /// The word the sidebar and the `network` file use.
    pub fn word(self) -> &'static str {
        match self {
            Kind::None => "none",
            Kind::Http => "http",
            Kind::Socks5 => "socks5",
        }
    }

    fn from_word(word: &str) -> Option<Self> {
        match word {
            "none" => Some(Kind::None),
            "http" => Some(Kind::Http),
            "socks5" => Some(Kind::Socks5),
            _ => None,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Default)]
pub struct Proxy {
    pub kind: Kind,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub pass: String,
}

/// Debug output hides the password, so a stray `{:?}` can never leak it into a log.
impl fmt::Debug for Proxy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Proxy")
            .field("kind", &self.kind)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("user", &self.user)
            .field("pass", &if self.pass.is_empty() { "" } else { "<hidden>" })
            .finish()
    }
}

impl Proxy {
    /// A proxy that will really be used: a kind, a host and a port.
    pub fn is_on(&self) -> bool {
        self.kind != Kind::None && !self.host.is_empty() && self.port != 0
    }

    /// "socks5 host:1080", what a profile row shows as the tooltip of its proxy mark.
    pub fn label(&self) -> String {
        let host = if self.host.contains(':') { format!("[{}]", self.host) } else { self.host.clone() };
        format!("{} {host}:{}", self.kind.word(), self.port)
    }
}

/// A password of just this character means "keep the stored password" (see `save`).
pub const KEEP: &str = "\u{1}";

/// The file in the profile folder. Its siblings: `network.tmp` while it is being replaced, and on
/// systems without a Keychain `network.secret` (see `secret`).
const FILE: &str = "network";

const INCOMPLETE: &str = "Something is missing from the proxy form.";

/// A file in a profile's folder that says it has a proxy. Written before a proxy is saved, removed
/// only when the user sets the proxy to None (`save` with a proxy that is off). While it is there,
/// the profile never opens without its proxy, even if the proxy's own settings are lost.
pub const LOCK: &str = "proxy_lock";

/// Why a locked profile with no readable proxy does not open.
pub const LOCK_LOST: &str = "This profile has a proxy, but its settings could not be read, so it does not open. Set its proxy again, or choose None in its Network settings to let it go direct.";

/// Whether the profile has a proxy, readable or not. The proxy file says so too: a wisp from before
/// the lock saved only that.
pub fn locked(dir: &Path) -> bool {
    dir.join(LOCK).exists() || dir.join(FILE).exists()
}

/// `load`, for opening a profile: a profile that has the lock but no readable proxy is refused,
/// never opened direct.
pub fn load_checked(dir: &Path) -> Result<Proxy, String> {
    let proxy = load(dir);
    if !proxy.is_on() && locked(dir) {
        return Err(LOCK_LOST.to_string());
    }
    Ok(proxy)
}

/// The profile's saved proxy, password included. `Proxy::default()` (no proxy) when none is saved,
/// or the file is damaged.
pub fn load(dir: &Path) -> Proxy {
    let mut proxy = settings(dir);
    if proxy.is_on() {
        proxy.pass = secret::get(dir).unwrap_or_default();
    }
    proxy
}

/// The same without the password, so it touches no secure store (no Keychain prompt, no cost).
/// A missing or damaged file, or one that fails the checks of `parse_proxy`, means no proxy.
pub fn settings(dir: &Path) -> Proxy {
    let Ok(text) = fs::read_to_string(dir.join(FILE)) else { return Proxy::default() };
    let (mut kind, mut host, mut port, mut user) = ("", "", "", "");
    for line in text.lines() {
        match line.split_once('=') {
            Some(("kind", v)) => kind = v,
            Some(("host", v)) => host = v,
            Some(("port", v)) => port = v,
            Some(("user", v)) => user = v,
            _ => {} // unknown lines are ignored: a newer wisp may have written them
        }
    }
    match parse_proxy(&format!("{kind}\t{host}\t{port}\t{user}\t")) {
        Ok(proxy) if proxy.is_on() => proxy,
        _ => Proxy::default(),
    }
}

/// Whether a password is stored for the profile. Never reads it.
pub fn has_secret(dir: &Path) -> bool {
    secret::has(dir)
}

/// Save the proxy in `dir`; the password goes to the secure store, not the file. A proxy that is
/// off removes what was saved. A password of `KEEP` leaves the stored one as it is.
pub fn save(dir: &Path, proxy: &Proxy) -> io::Result<()> {
    if !proxy.is_on() {
        // The user chose None: the only way a profile's lock comes off.
        forget(dir);
        return match fs::remove_file(dir.join(LOCK)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    // Refuse what `settings` would later read as damaged: that would silently turn the proxy off.
    let fields = format!("{}\t{}\t{}\t{}\t{}", proxy.kind.word(), proxy.host, proxy.port, proxy.user, proxy.pass);
    parse_proxy(&fields).map_err(io::Error::other)?;
    // The lock first: from here on the profile cannot open without a proxy, whatever fails below.
    write_atomic(&dir.join(LOCK), b"", false)?;
    if proxy.pass != KEEP {
        secret::set(dir, &proxy.pass)?; // if the store says no, the old settings stay whole
    }
    let text = format!("kind={}\nhost={}\nport={}\nuser={}\n", proxy.kind.word(), proxy.host, proxy.port, proxy.user);
    write_atomic(&dir.join(FILE), text.as_bytes(), false)
}

/// Remove the profile's saved proxy and its stored password (called when a profile is deleted).
pub fn forget(dir: &Path) {
    secret::delete(dir);
    for file in [FILE, "network.tmp"] {
        let _ = fs::remove_file(dir.join(file));
    }
}

/// Whether saving `new` would give the profile in `dir` another way out. A password of `KEEP` is the
/// stored one. A proxy that cannot be read counts as another.
#[cfg(target_os = "macos")]
pub fn changes(dir: &Path, new: &Proxy) -> bool {
    let Ok(old) = load_checked(dir) else { return true };
    let pass = if new.pass == KEEP { old.pass.clone() } else { new.pass.clone() };
    old != Proxy { pass: if new.kind == Kind::None { String::new() } else { pass }, ..new.clone() }
}

/// Give the profile in `dir` a new id for its site data, which so starts empty (`syncing`). Its proxy
/// password is kept under that id on macOS: it is there under the new one before the old one goes.
#[cfg(any(target_os = "macos", windows))]
pub fn new_store_id(dir: &Path) -> io::Result<()> {
    let id: [u8; 16] = crate::account::random();
    #[cfg(target_os = "macos")]
    let old = {
        let hex = |id: &[u8]| id.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let old = hex(&fs::read(dir.join("store_id")).unwrap_or_default());
        if let Some(pass) = secret::read(secret::service(dir), &old)? {
            secret::write(secret::service(dir), &hex(&id), secret::LABEL, &pass)?;
        }
        crate::stores::made(&id);
        old
    };
    // Windows: the folders in `win::DATA_FILE` are the old id's, and `second_lock` and `settle` go by the
    // first one there. The caller has had them removed (`win::forget`), which keeps its own list.
    match fs::remove_file(dir.join("webview2_data")) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    write_atomic(&dir.join("store_id"), &id, false)?;
    #[cfg(target_os = "macos")]
    secret::remove(secret::service(dir), &old);
    Ok(())
}

/// (macOS) Where the id of the store a profile is moving to is kept until the move is written.
#[cfg(target_os = "macos")]
pub const NEXT_STORE: &str = "store_next";

/// (macOS) A new id for a store the profile in `dir` is about to move to. The profile stays in the one
/// it has until `take_store`, so a move that fails or never ends loses nothing. The new id is kept in
/// the folder meanwhile, so that what was written there can be removed.
#[cfg(target_os = "macos")]
pub fn next_store(dir: &Path) -> io::Result<[u8; 16]> {
    let id: [u8; 16] = crate::account::random();
    write_atomic(&dir.join(NEXT_STORE), &id, false)?;
    crate::stores::made(&id);
    Ok(id)
}

/// (macOS) The logins are written to the store `id`: from now on the profile is in it, with `proxy`,
/// whose password is given in full. Nothing changes when this fails.
#[cfg(target_os = "macos")]
pub fn take_store(dir: &Path, id: [u8; 16], proxy: &Proxy) -> io::Result<()> {
    let hex = |id: &[u8]| id.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let (service, file) = (secret::service(dir), dir.join("store_id"));
    let old = fs::read(&file)?;
    // The password is under both ids until the end: wisp may be killed in between.
    if let Some(pass) = secret::read(service, &hex(&old))? {
        secret::write(service, &hex(&id), secret::LABEL, &pass)?;
    }
    // The id first, so that the store the profile had never has the new proxy.
    let taken = write_atomic(&file, &id, false).and_then(|()| save(dir, proxy));
    if let Err(e) = taken {
        write_atomic(&file, &old, false)?;
        secret::remove(service, &hex(&id));
        return Err(e);
    }
    secret::remove(service, &hex(&old));
    let _ = fs::remove_file(dir.join(NEXT_STORE));
    Ok(())
}

/// (macOS) `proxy` with the stored password where it says `KEEP`. A Keychain that does not give it is
/// an error, not an empty password.
#[cfg(target_os = "macos")]
pub fn with_stored_pass(dir: &Path, mut proxy: Proxy) -> io::Result<Proxy> {
    if proxy.pass == KEEP {
        let id: String = fs::read(dir.join("store_id"))?.iter().map(|b| format!("{b:02x}")).collect();
        let stored = secret::read(secret::service(dir), &id)?.unwrap_or_default();
        proxy.pass = String::from_utf8(stored).map_err(io::Error::other)?;
    }
    Ok(proxy)
}

/// What is in `path`; None: there is no such file. An error means there is one that cannot be read now
/// (another program has it for a moment, too many files are open): never a reason to make a new one.
pub fn read_kept(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let mut tries = 0;
    loop {
        match fs::read(path) {
            Ok(bytes) => return Ok(Some(bytes)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) if tries == 2 => return Err(io::Error::new(e.kind(), format!("{} cannot be read now: {e}", path.file_name().unwrap_or_default().display()))),
            Err(_) => tries += 1,
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// The same for text. Anything that is not text is damaged, and is as good as not there.
pub fn text_kept(path: &Path) -> io::Result<Option<String>> {
    Ok(read_kept(path)?.and_then(|bytes| String::from_utf8(bytes).ok()))
}

/// Write `data` to `path` so a reader sees the old file or the new one, never half of it: write a
/// sibling `.tmp`, then rename it over. `private` makes it readable by the owner only (unix).
pub fn write_atomic(path: &Path, data: &[u8], private: bool) -> io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = std::path::PathBuf::from(tmp);
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        options.mode(0o600);
        // A leftover temp file from a crash keeps its old mode when reopened: set it first.
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = private;
    let written = (|| {
        let mut file = options.open(&tmp)?;
        file.write_all(data)?;
        file.sync_all()?;
        fs::rename(&tmp, path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}

/// The fields the sidebar sends: `name\tkind\thost\tport\tuser\tpass`, kind being none, http or socks5.
pub fn parse(fields: &str) -> Result<(String, Proxy), String> {
    let (name, rest) = fields.split_once('\t').ok_or(INCOMPLETE)?;
    if name.is_empty() {
        return Err("Give the profile a name.".to_string());
    }
    if !crate::valid_name(name) {
        return Err("Names use letters, digits, - and _ only.".to_string());
    }
    Ok((name.to_string(), parse_proxy(rest)?))
}

/// The proxy part of `parse`: `kind\thost\tport\tuser\tpass`. Kind none gives `Proxy::default()`
/// whatever the other fields hold. The errors are for people to read and never contain a field.
pub fn parse_proxy(fields: &str) -> Result<Proxy, String> {
    // The last field takes the rest, so a tab inside the login is caught by its own check.
    let [kind, host, port, user, pass] = fields.splitn(5, '\t').collect::<Vec<_>>()[..] else {
        return Err(INCOMPLETE.to_string());
    };
    let kind = Kind::from_word(kind.trim()).ok_or("Choose None, HTTP or SOCKS5.")?;
    if kind == Kind::None {
        return Ok(Proxy::default());
    }
    let host = host.trim();
    let host = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host); // [::1]
    if host.is_empty() {
        return Err("Enter the proxy host.".to_string());
    }
    if host.len() > 253 {
        return Err("The proxy host is too long.".to_string());
    }
    if host.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("The proxy host cannot contain spaces.".to_string());
    }
    if host.contains(['/', '\\', '@', '?', '#']) {
        return Err("Enter only the host name, like proxy.example.com, without http:// or a path.".to_string());
    }
    let port = port.trim();
    if port.is_empty() {
        return Err("Enter the proxy port.".to_string());
    }
    let port = match port.parse::<u16>() {
        Ok(port) if port != 0 => port,
        _ => return Err("The port must be a number from 1 to 65535.".to_string()),
    };
    for (value, what, limit) in [(user, "username", 256), (pass, "password", 256)] {
        if value.len() > limit {
            return Err(format!("The {what} is too long."));
        }
        if value.contains(['\t', '\n', '\r', '\0']) {
            return Err(format!("The {what} cannot contain tabs or new lines."));
        }
    }
    Ok(Proxy { kind, host: host.to_string(), port, user: user.to_string(), pass: pass.to_string() })
}

// ---- the password -------------------------------------------------------------------------------

/// macOS: a Keychain generic password, service `wisp`, account = the profile's store id in
/// lowercase hex (see `crate::store_id`), so renaming the profile keeps it. Plain FFI to
/// CoreFoundation and Security, which wisp already links.
#[cfg(target_os = "macos")]
pub mod secret {
    use std::{ffi::c_void, fs, io, path::Path, ptr, slice};

    type Ref = *const c_void;

    /// Only the address of CoreFoundation's callback tables is ever used.
    #[repr(C)]
    struct Callbacks([u8; 0]);

    /// The Keychain service: the app's own for its profiles, another one for every test and trial run.
    pub fn service(dir: &Path) -> &'static str {
        if dir.starts_with(crate::data_root()) { "wisp" } else { "wisp-test" }
    }
    pub const LABEL: &str = "Wisp proxy password";
    const UTF8: u32 = 0x0800_0100; // kCFStringEncodingUTF8
    const NOT_FOUND: i32 = -25300; // errSecItemNotFound
    const DUPLICATE: i32 = -25299; // errSecDuplicateItem

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFTypeDictionaryKeyCallBacks: Callbacks;
        static kCFTypeDictionaryValueCallBacks: Callbacks;
        static kCFBooleanTrue: Ref;
        fn CFRelease(object: Ref);
        fn CFStringCreateWithBytes(alloc: Ref, bytes: *const u8, len: isize, encoding: u32, external: u8) -> Ref;
        fn CFDataCreate(alloc: Ref, bytes: *const u8, len: isize) -> Ref;
        fn CFDataGetLength(data: Ref) -> isize;
        fn CFDataGetBytePtr(data: Ref) -> *const u8;
        fn CFDictionaryCreate(
            alloc: Ref,
            keys: *const Ref,
            values: *const Ref,
            count: isize,
            key_callbacks: *const Callbacks,
            value_callbacks: *const Callbacks,
        ) -> Ref;
    }

    #[link(name = "Security", kind = "framework")]
    unsafe extern "C" {
        static kSecClass: Ref;
        static kSecClassGenericPassword: Ref;
        static kSecAttrService: Ref;
        static kSecAttrAccount: Ref;
        static kSecAttrLabel: Ref;
        static kSecValueData: Ref;
        static kSecReturnData: Ref;
        static kSecReturnAttributes: Ref;
        static kSecMatchLimit: Ref;
        static kSecMatchLimitOne: Ref;
        fn SecItemAdd(attributes: Ref, result: *mut Ref) -> i32;
        fn SecItemCopyMatching(query: Ref, result: *mut Ref) -> i32;
        fn SecItemUpdate(query: Ref, changes: Ref) -> i32;
        fn SecItemDelete(query: Ref) -> i32;
    }

    /// A CoreFoundation object this code owns, released when it goes out of scope.
    struct Owned(Ref);

    impl Drop for Owned {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: a non-null reference this code created or was handed at +1, released once.
                unsafe { CFRelease(self.0) };
            }
        }
    }

    fn failed(what: &str, status: i32) -> io::Error {
        io::Error::other(format!("{what} (Keychain error {status})."))
    }

    fn string(text: &str) -> io::Result<Owned> {
        // SAFETY: the bytes are valid for `len`; CoreFoundation copies them.
        let made = Owned(unsafe { CFStringCreateWithBytes(ptr::null(), text.as_ptr(), text.len() as isize, UTF8, 0) });
        if made.0.is_null() { Err(io::Error::other("Out of memory.")) } else { Ok(made) }
    }

    fn data(bytes: &[u8]) -> io::Result<Owned> {
        // SAFETY: as `string`.
        let made = Owned(unsafe { CFDataCreate(ptr::null(), bytes.as_ptr(), bytes.len() as isize) });
        if made.0.is_null() { Err(io::Error::other("Out of memory.")) } else { Ok(made) }
    }

    fn dictionary(pairs: &[(Ref, Ref)]) -> io::Result<Owned> {
        let keys: Vec<Ref> = pairs.iter().map(|p| p.0).collect();
        let values: Vec<Ref> = pairs.iter().map(|p| p.1).collect();
        // SAFETY: both arrays hold `count` valid references, which the dictionary retains; the
        // callback tables are CoreFoundation's own.
        let made = Owned(unsafe {
            CFDictionaryCreate(
                ptr::null(),
                keys.as_ptr(),
                values.as_ptr(),
                pairs.len() as isize,
                &raw const kCFTypeDictionaryKeyCallBacks,
                &raw const kCFTypeDictionaryValueCallBacks,
            )
        });
        if made.0.is_null() { Err(io::Error::other("Out of memory.")) } else { Ok(made) }
    }

    /// The Keychain account of the profile in `dir`: its store id in hex. With `create`, the id is
    /// made if the profile has none yet; without, a profile with no id has no stored password.
    fn account(dir: &Path, create: bool) -> Option<String> {
        let id = if create {
            crate::store_id(dir).ok()?
        } else {
            <[u8; 16]>::try_from(fs::read(dir.join("store_id")).ok()?).ok()?
        };
        Some(id.iter().map(|b| format!("{b:02x}")).collect())
    }

    /// A dictionary naming the item (class, service, account) plus `extra`.
    fn item(service: &str, account: &str, extra: &[(Ref, Ref)]) -> io::Result<Owned> {
        let (service, account) = (string(service)?, string(account)?);
        // SAFETY: reads the constants Security defines.
        let mut pairs = unsafe {
            vec![(kSecClass, kSecClassGenericPassword), (kSecAttrService, service.0), (kSecAttrAccount, account.0)]
        };
        pairs.extend_from_slice(extra);
        dictionary(&pairs) // the dictionary retains the strings, so they may be released after
    }

    pub fn get(dir: &Path) -> Option<String> {
        match read(service(dir), &account(dir, false)?) {
            Ok(bytes) => String::from_utf8(bytes?).ok(),
            Err(e) => {
                eprintln!("wisp: could not read a proxy password from the Keychain: {e}");
                None
            }
        }
    }

    /// The item of `account` in `service`; None when there is none.
    pub fn read(service: &str, account: &str) -> io::Result<Option<Vec<u8>>> {
        // SAFETY: reads constants Security and CoreFoundation define.
        let query = item(service, account, &unsafe { [(kSecReturnData, kCFBooleanTrue), (kSecMatchLimit, kSecMatchLimitOne)] })?;
        let mut found: Ref = ptr::null();
        // SAFETY: the query is a valid dictionary; `found` receives a +1 CFData on success.
        let status = unsafe { SecItemCopyMatching(query.0, &mut found) };
        let found = Owned(found);
        match status {
            0 => {}
            NOT_FOUND => return Ok(None),
            status => return Err(failed("It could not be read", status)),
        }
        // SAFETY: `found` is a CFData, so its pointer is valid for its length while it is held.
        let bytes = unsafe { slice::from_raw_parts(CFDataGetBytePtr(found.0), CFDataGetLength(found.0) as usize) };
        Ok(Some(bytes.to_vec()))
    }

    /// Whether there is a stored password. Asks for attributes only, which the Keychain gives
    /// without asking the user.
    pub fn has(dir: &Path) -> bool {
        let Some(account) = account(dir, false) else { return false };
        // SAFETY: reads constants Security and CoreFoundation define.
        let Ok(query) = item(service(dir), &account, &unsafe { [(kSecReturnAttributes, kCFBooleanTrue), (kSecMatchLimit, kSecMatchLimitOne)] }) else {
            return false;
        };
        let mut found: Ref = ptr::null();
        // SAFETY: as `get`.
        let status = unsafe { SecItemCopyMatching(query.0, &mut found) };
        drop(Owned(found));
        status == 0
    }

    /// Store `pass` (add, or update when there is one already), or remove the item when it is empty.
    pub fn set(dir: &Path, pass: &str) -> io::Result<()> {
        if pass.is_empty() {
            delete(dir);
            return Ok(());
        }
        let account = account(dir, true).ok_or_else(|| io::Error::other("The profile has no store id."))?;
        write(service(dir), &account, LABEL, pass.as_bytes())
    }

    /// Add the item, or change it when there is one already.
    pub fn write(service: &str, account: &str, label: &str, bytes: &[u8]) -> io::Result<()> {
        let (value, label) = (data(bytes)?, string(label)?);
        // SAFETY: reads constants Security defines.
        let add = item(service, account, &unsafe { [(kSecValueData, value.0), (kSecAttrLabel, label.0)] })?;
        // SAFETY: a valid dictionary; no result is asked for.
        match unsafe { SecItemAdd(add.0, ptr::null_mut()) } {
            0 => Ok(()),
            DUPLICATE => {
                let find = item(service, account, &[])?;
                // SAFETY: reads a constant Security defines.
                let change = dictionary(&unsafe { [(kSecValueData, value.0)] })?;
                // SAFETY: both are valid dictionaries.
                match unsafe { SecItemUpdate(find.0, change.0) } {
                    0 => Ok(()),
                    status => Err(failed("Could not update what wisp keeps in the Keychain", status)),
                }
            }
            status => Err(failed("Could not save to the Keychain", status)),
        }
    }

    pub fn delete(dir: &Path) {
        if let Some(account) = account(dir, false) {
            remove(service(dir), &account);
        }
    }

    // For a test: the Keychain keeps what it is asked to remove.
    #[cfg(test)]
    thread_local!(pub static REFUSE_REMOVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

    /// Whether the item is gone.
    pub fn remove(service: &str, account: &str) -> bool {
        let Ok(find) = item(service, account, &[]) else { return false };
        #[cfg(test)]
        if REFUSE_REMOVE.get() {
            return false;
        }
        // SAFETY: a valid dictionary.
        let status = unsafe { SecItemDelete(find.0) };
        if status != 0 && status != NOT_FOUND {
            eprintln!("wisp: could not remove an item from the Keychain (error {status})");
        }
        status == 0 || status == NOT_FOUND
    }
}

/// Other desktops have no Keychain wisp can reach without a new crate: the password sits in
/// `network.secret` next to the settings, readable by its owner only on unix, and in the user's
/// own application-data folder on Windows.
#[cfg(not(target_os = "macos"))]
mod secret {
    use std::{fs, io, path::Path};

    const FILE: &str = "network.secret";

    pub fn get(dir: &Path) -> Option<String> {
        let text = fs::read_to_string(dir.join(FILE)).ok()?;
        // Written without a line ending; one a text editor added is not part of the password.
        Some(text.trim_end_matches(['\r', '\n']).to_string())
    }

    pub fn has(dir: &Path) -> bool {
        dir.join(FILE).is_file()
    }

    pub fn set(dir: &Path, pass: &str) -> io::Result<()> {
        if pass.is_empty() {
            delete(dir);
            return Ok(());
        }
        super::write_atomic(&dir.join(FILE), pass.as_bytes(), true)
    }

    pub fn delete(dir: &Path) {
        for file in [FILE, "network.secret.tmp"] {
            let _ = fs::remove_file(dir.join(file));
        }
    }
}

// ---- testing a proxy ------------------------------------------------------------------------------

/// How long the whole test may take, from the first connection to the answer.
const LIMIT: Duration = Duration::from_secs(6);
/// The public host the test asks the proxy to open a tunnel to.
const TARGET: (&str, u16) = ("example.com", 443);

const UNREACHABLE: &str = "Could not reach the proxy.";
const TOO_SLOW: &str = "The proxy did not answer in time.";
const LOGIN_REJECTED: &str = "The proxy rejected the login.";
const LOGIN_NEEDED: &str = "The proxy asks for a username and password.";
const NO_INTERNET: &str = "The proxy could not open a connection to the internet.";
const HUNG_UP: &str = "The proxy closed the connection without answering.";
const NOT_HTTP: &str = "That does not look like an HTTP proxy. Check the type, host and port.";
const NOT_SOCKS: &str = "That does not look like a SOCKS5 proxy. Check the type, host and port.";

/// Try the proxy: connect, log in and open a tunnel to a public host. Milliseconds taken, or why not.
pub fn test(proxy: &Proxy) -> Result<u32, String> {
    test_within(proxy, LIMIT)
}

fn test_within(proxy: &Proxy, limit: Duration) -> Result<u32, String> {
    if proxy.kind == Kind::None {
        return Err("Choose HTTP or SOCKS5 first.".to_string());
    }
    if proxy.host.is_empty() {
        return Err("Enter the proxy host.".to_string());
    }
    if proxy.port == 0 {
        return Err("The port must be a number from 1 to 65535.".to_string());
    }
    let start = Instant::now();
    let clock = Clock { deadline: start + limit };
    let mut stream = connect(&proxy.host, proxy.port, &clock)?;
    match proxy.kind {
        Kind::Socks5 => drop(socks5_tunnel(&mut stream, proxy, TARGET, &clock)?),
        _ => http_tunnel(&mut stream, proxy, TARGET, &clock)?,
    }
    Ok(u32::try_from(start.elapsed().as_millis()).unwrap_or(u32::MAX).max(1))
}

/// A connection to `host:port` through `proxy`, ready for the first byte to that host. A proxy that is
/// off means straight there, so a caller with a profile uses `load_checked` first. Never falls back
/// from a proxy to a direct connection.
pub fn open(proxy: &Proxy, host: &str, port: u16, limit: Duration) -> Result<TcpStream, String> {
    let clock = Clock { deadline: Instant::now() + limit };
    if proxy.kind == Kind::None {
        return connect(host, port, &clock).map_err(|_| "Could not reach the server.".to_string());
    }
    let mut stream = connect(&proxy.host, proxy.port, &clock)?;
    match proxy.kind {
        Kind::Socks5 => {
            let kind = socks5_tunnel(&mut stream, proxy, (host, port), &clock)?;
            // The address the proxy connects from, which belongs to its answer and not to the host's.
            let mut skip = [0u8; 257];
            let len = match kind {
                1 => 4,
                4 => 16,
                3 => {
                    receive(&mut stream, &mut skip[..1], &clock)?;
                    usize::from(skip[0])
                }
                _ => return Err(NOT_SOCKS.to_string()),
            };
            receive(&mut stream, &mut skip[..len + 2], &clock)?;
        }
        _ => http_tunnel(&mut stream, proxy, (host, port), &clock)?,
    }
    let _ = stream.set_read_timeout(None);
    let _ = stream.set_write_timeout(None);
    Ok(stream)
}

/// A connection to the proxy itself, for a plain `http://` request it forwards (see `relay`).
#[cfg(any(windows, test))]
pub fn reach(proxy: &Proxy, limit: Duration) -> Result<TcpStream, String> {
    connect(&proxy.host, proxy.port, &Clock { deadline: Instant::now() + limit })
}

/// The value of a Basic login header.
pub fn basic(user: &str, pass: &str) -> String {
    format!("Basic {}", base64(format!("{user}:{pass}").as_bytes()))
}

/// One deadline for the whole test, so slow steps add up to the limit and not past it.
struct Clock {
    deadline: Instant,
}

impl Clock {
    fn left(&self) -> Result<Duration, String> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        if left < Duration::from_millis(1) { Err(TOO_SLOW.to_string()) } else { Ok(left) }
    }
}

fn io_fail(e: &io::Error) -> String {
    use io::ErrorKind::*;
    match e.kind() {
        TimedOut | WouldBlock => TOO_SLOW,
        UnexpectedEof | ConnectionReset | ConnectionAborted | BrokenPipe => HUNG_UP,
        _ => UNREACHABLE,
    }
    .to_string()
}

/// Open a connection to the proxy itself. A host name is looked up on a helper thread, since the
/// system's lookup has no timeout of its own.
fn connect(host: &str, port: u16, clock: &Clock) -> Result<TcpStream, String> {
    let addrs: Vec<SocketAddr> = match host.parse::<IpAddr>() {
        Ok(ip) => vec![SocketAddr::new(ip, port)],
        Err(_) => {
            let (tx, rx) = mpsc::channel();
            let name = host.to_string();
            thread::spawn(move || {
                let _ = tx.send((name.as_str(), port).to_socket_addrs().map(Iterator::collect::<Vec<_>>));
            });
            match rx.recv_timeout(clock.left()?) {
                Ok(Ok(addrs)) => addrs,
                Err(mpsc::RecvTimeoutError::Timeout) => return Err(TOO_SLOW.to_string()),
                _ => return Err(UNREACHABLE.to_string()),
            }
        }
    };
    let mut why = UNREACHABLE.to_string();
    for (i, addr) in addrs.iter().enumerate() {
        // Each address gets an equal share of what is left, so a dead one cannot use it all up.
        let share = clock.left()? / u32::try_from(addrs.len() - i).unwrap_or(1);
        match TcpStream::connect_timeout(addr, share.max(Duration::from_millis(1))) {
            Ok(stream) => {
                let _ = stream.set_nodelay(true);
                return Ok(stream);
            }
            Err(e) => why = io_fail(&e),
        }
    }
    Err(why)
}

/// The outcome of giving a socket the time that is left. macOS refuses every socket option (EINVAL)
/// once both directions of a connection are shut, as when a proxy has already reset it. The read or
/// write that follows cannot wait then, and it says what happened, so it is let through.
fn timed(set: io::Result<()>) -> Result<(), String> {
    match set {
        Err(e) if cfg!(target_os = "macos") && e.kind() == io::ErrorKind::InvalidInput => Ok(()),
        set => set.map_err(|e| io_fail(&e)),
    }
}

fn send(stream: &mut TcpStream, bytes: &[u8], clock: &Clock) -> Result<(), String> {
    timed(stream.set_write_timeout(Some(clock.left()?)))?;
    stream.write_all(bytes).map_err(|e| io_fail(&e))
}

/// Read exactly `buf.len()` bytes, within the test's deadline.
fn receive(stream: &mut TcpStream, buf: &mut [u8], clock: &Clock) -> Result<(), String> {
    let mut got = 0;
    while got < buf.len() {
        timed(stream.set_read_timeout(Some(clock.left()?)))?;
        match stream.read(&mut buf[got..]) {
            Ok(0) => return Err(HUNG_UP.to_string()),
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(io_fail(&e)),
        }
    }
    Ok(())
}

/// HTTP: `CONNECT example.com:443`, with Basic login when a user is set; any 2xx status means the
/// proxy opened the tunnel. Its answer is read to the end of its headers and no further.
fn http_tunnel(stream: &mut TcpStream, proxy: &Proxy, to: (&str, u16), clock: &Clock) -> Result<(), String> {
    let target = if to.0.contains(':') { format!("[{}]:{}", to.0, to.1) } else { format!("{}:{}", to.0, to.1) };
    let mut request = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n");
    if !proxy.user.is_empty() {
        request.push_str(&format!("Proxy-Authorization: {}\r\n", basic(&proxy.user, &proxy.pass)));
    }
    request.push_str("\r\n");
    send(stream, request.as_bytes(), clock)?;
    // Byte by byte: what comes after the empty line already belongs to the host. A proxy that says no
    // may hang up without finishing its headers, so its status line is enough.
    let mut buf = [0u8; 8192];
    let mut got = 0;
    while got < buf.len() && !buf[..got].ends_with(b"\r\n\r\n") && !buf[..got].ends_with(b"\n\n") {
        let step = clock.left().and_then(|left| timed(stream.set_read_timeout(Some(left))));
        match step.and_then(|()| stream.read(&mut buf[got..got + 1]).or_else(|e| if e.kind() == io::ErrorKind::Interrupted { Ok(usize::MAX) } else { Err(io_fail(&e)) })) {
            Ok(0) => break,
            Ok(usize::MAX) => {}
            Ok(n) => got += n,
            Err(_) if buf[..got].contains(&b'\n') => break,
            Err(e) => return Err(e),
        }
    }
    if got == 0 {
        return Err(HUNG_UP.to_string());
    }
    let line = String::from_utf8_lossy(&buf[..got]);
    let mut words = line.lines().next().unwrap_or("").split_whitespace();
    let code = match (words.next(), words.next().and_then(|c| c.parse::<u16>().ok())) {
        (Some(version), Some(code)) if version.starts_with("HTTP/") => code,
        _ => return Err(NOT_HTTP.to_string()),
    };
    match code {
        200..=299 => Ok(()),
        407 if proxy.user.is_empty() => Err(LOGIN_NEEDED.to_string()),
        407 => Err(LOGIN_REJECTED.to_string()),
        _ => Err(NO_INTERNET.to_string()),
    }
}

/// SOCKS5 (RFC 1928): offer no login, plus username and password (RFC 1929) when a user is set,
/// then CONNECT to the host name (address type 3), so the proxy does the lookup, or to an address as it
/// is. Returns the type of the address that ends the proxy's answer, still to be read.
fn socks5_tunnel(stream: &mut TcpStream, proxy: &Proxy, to: (&str, u16), clock: &Clock) -> Result<u8, String> {
    let login = !proxy.user.is_empty();
    if login && (proxy.user.len() > 255 || proxy.pass.len() > 255) {
        return Err("A SOCKS5 username and password can be 255 bytes at most.".to_string());
    }
    send(stream, if login { &[5, 2, 0, 2] } else { &[5, 1, 0] }, clock)?;
    let mut choice = [0u8; 2];
    receive(stream, &mut choice, clock)?;
    if choice[0] != 5 {
        return Err(NOT_SOCKS.to_string());
    }
    match choice[1] {
        0 => {}
        2 if login => {
            let mut ask = vec![1, proxy.user.len() as u8];
            ask.extend_from_slice(proxy.user.as_bytes());
            ask.push(proxy.pass.len() as u8);
            ask.extend_from_slice(proxy.pass.as_bytes());
            send(stream, &ask, clock)?;
            let mut answer = [0u8; 2];
            receive(stream, &mut answer, clock)?;
            if answer[0] != 1 {
                return Err(NOT_SOCKS.to_string());
            }
            if answer[1] != 0 {
                return Err(LOGIN_REJECTED.to_string());
            }
        }
        0xFF if login => return Err(LOGIN_REJECTED.to_string()),
        0xFF => return Err(LOGIN_NEEDED.to_string()),
        _ => return Err("The proxy wants a kind of login wisp does not support.".to_string()),
    }
    let mut ask = vec![5, 1, 0];
    match to.0.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => {
            ask.push(1);
            ask.extend_from_slice(&ip.octets());
        }
        Ok(IpAddr::V6(ip)) => {
            ask.push(4);
            ask.extend_from_slice(&ip.octets());
        }
        Err(_) => {
            ask.extend_from_slice(&[3, u8::try_from(to.0.len()).map_err(|_| "That address is too long.")?]);
            ask.extend_from_slice(to.0.as_bytes());
        }
    }
    ask.extend_from_slice(&to.1.to_be_bytes());
    send(stream, &ask, clock)?;
    let mut answer = [0u8; 4]; // version, reply, reserved, address type
    receive(stream, &mut answer, clock)?;
    match (answer[0], answer[1]) {
        (5, 0) => Ok(answer[3]),
        (5, _) => Err(NO_INTERNET.to_string()),
        _ => Err(NOT_SOCKS.to_string()),
    }
}

/// The bytes of standard base64, or None for anything else.
#[cfg(any(windows, test))]
pub fn unbase64(text: &str) -> Option<Vec<u8>> {
    let body = text.trim_end_matches('=');
    if text.len() % 4 != 0 || text.len() - body.len() > 2 {
        return None;
    }
    let (mut out, mut bits, mut held) = (Vec::with_capacity(body.len() / 4 * 3 + 2), 0u32, 0);
    for c in body.bytes() {
        let six = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = bits << 6 | u32::from(six);
        held += 6;
        if held >= 8 {
            held -= 8;
            out.push((bits >> held) as u8);
        }
    }
    Some(out)
}

/// Standard base64 with padding, for the HTTP Basic login.
pub fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ABC[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {

    /// A wisp from before there was a lock saved the proxy file only.
    #[test]
    fn a_proxy_saved_before_the_lock_still_locks_the_profile() {
        let dir = std::env::temp_dir().join(format!("wisp-oldlock-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(FILE), "kind=http\nhost=proxy.example.com\nport=8080\nuser=alice\n").unwrap();
        assert!(crate::sync::Files::new(dir.parent().unwrap()).local(dir.file_name().unwrap().to_str().unwrap()).unwrap().locked, "its record would let another device go direct");
        fs::write(dir.join(FILE), "kind=nonsense\n").unwrap();
        assert_eq!(load_checked(&dir).unwrap_err(), LOCK_LOST, "a damaged one is not a reason to go direct");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_profile_with_a_proxy_never_opens_without_it() {
        let dir = std::env::temp_dir().join(format!("wisp-lock-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        assert!(!load_checked(&dir).unwrap().is_on(), "a profile never given a proxy goes direct");
        let proxy = parse_proxy("http\tproxy.example.com\t8080\t\t").unwrap();
        save(&dir, &proxy).unwrap();
        assert!(dir.join(LOCK).exists(), "saving a proxy locks the profile");
        assert!(load_checked(&dir).unwrap().is_on());
        // The settings file is lost or damaged: refused, not direct.
        fs::write(dir.join(FILE), "kind=nonsense\n").unwrap();
        assert_eq!(load_checked(&dir).unwrap_err(), LOCK_LOST);
        fs::remove_file(dir.join(FILE)).unwrap();
        assert_eq!(load_checked(&dir).unwrap_err(), LOCK_LOST);
        // Only the user's None takes the lock off.
        save(&dir, &Proxy::default()).unwrap();
        assert!(!dir.join(LOCK).exists());
        assert!(!load_checked(&dir).unwrap().is_on());
        let _ = fs::remove_dir_all(&dir);
    }

    use super::*;
    use std::{
        net::TcpListener,
        sync::atomic::{AtomicU32, Ordering},
        thread::JoinHandle,
    };

    fn proxy(kind: Kind, port: u16, user: &str, pass: &str) -> Proxy {
        Proxy { kind, host: "127.0.0.1".into(), port, user: user.into(), pass: pass.into() }
    }

    // ---- parse -----------------------------------------------------------------------------

    #[test]
    fn parse_takes_each_kind() {
        let (name, p) = parse("work\tsocks5\tproxy.example.com\t1080\talice\ts3cret").unwrap();
        assert_eq!(name, "work");
        assert_eq!((p.kind, p.host.as_str(), p.port, p.user.as_str(), p.pass.as_str()), (Kind::Socks5, "proxy.example.com", 1080, "alice", "s3cret"));
        let (_, p) = parse("a-b_2\thttp\t10.0.0.1\t8080\t\t").unwrap();
        assert_eq!((p.kind, p.port, p.user.as_str(), p.pass.as_str()), (Kind::Http, 8080, "", ""));
        assert!(p.is_on());
    }

    #[test]
    fn parse_none_drops_whatever_else_was_typed() {
        let (name, p) = parse("plain\tnone\tleft.over\t99999\tu\tp").unwrap();
        assert_eq!(name, "plain");
        assert_eq!(p, Proxy::default());
        assert!(!p.is_on());
    }

    #[test]
    fn parse_tidies_the_host_and_keeps_a_login_as_typed() {
        let p = parse_proxy("http\t  [::1] \t 3128 \t me \t pw ").unwrap();
        assert_eq!((p.host.as_str(), p.port), ("::1", 3128), "spaces around the host and port, and the brackets of an IPv6 address, go");
        assert_eq!((p.user.as_str(), p.pass.as_str()), (" me ", " pw "), "a login may have spaces");
        assert_eq!(p.label(), "http [::1]:3128");
    }

    #[test]
    fn parse_says_what_is_wrong_in_plain_words() {
        let long = "x".repeat(254);
        let (long_login, bad_name) = ("y".repeat(257), "x".repeat(65));
        let cases: [(&str, &str); 17] = [
            ("work", "Something is missing from the proxy form."),
            ("work\tsocks5\th\t1080\tu", "Something is missing from the proxy form."),
            ("\tnone\t\t\t\t", "Give the profile a name."),
            (&format!("{bad_name}\tnone\t\t\t\t"), "Names use letters, digits, - and _ only."),
            ("a b\tnone\t\t\t\t", "Names use letters, digits, - and _ only."),
            ("a\tsocks4\th\t1\t\t", "Choose None, HTTP or SOCKS5."),
            ("a\thttp\t\t8080\t\t", "Enter the proxy host."),
            ("a\thttp\t   \t8080\t\t", "Enter the proxy host."),
            (&format!("a\thttp\t{long}\t8080\t\t"), "The proxy host is too long."),
            ("a\thttp\tmy proxy\t8080\t\t", "The proxy host cannot contain spaces."),
            ("a\thttp\thttp://proxy.example.com\t8080\t\t", "Enter only the host name, like proxy.example.com, without http:// or a path."),
            ("a\thttp\th\t\t\t", "Enter the proxy port."),
            ("a\thttp\th\t0\t\t", "The port must be a number from 1 to 65535."),
            ("a\thttp\th\t65536\t\t", "The port must be a number from 1 to 65535."),
            ("a\thttp\th\tabc\t\t", "The port must be a number from 1 to 65535."),
            (&format!("a\thttp\th\t1\t{long_login}\t"), "The username is too long."),
            ("a\thttp\th\t1\tu\tp\tq", "The password cannot contain tabs or new lines."),
        ];
        for (fields, want) in cases {
            let got = parse(fields).expect_err(fields);
            assert_eq!(got, want, "{fields:?}");
        }
        assert_eq!(parse("a\thttp\th\t1\tu\tp\nq").unwrap_err(), "The password cannot contain tabs or new lines.");
        assert_eq!(parse("a\thttp\th\t1\tu\n\tp").unwrap_err(), "The username cannot contain tabs or new lines.");
        let p = parse_proxy(&format!("http\th\t65535\t{}\t{}", "u".repeat(256), "p".repeat(256))).unwrap();
        assert_eq!(p.port, 65535, "the edges are fine");
    }

    #[test]
    fn parse_errors_never_repeat_the_fields() {
        for fields in ["a\thttp\t\t1\tsecret-user\tsecret-pass", "a\thttp\th\tsecret-port\tsecret-user\tsecret-pass", "a\thttp\th\t1\tu\tsecret\tpass"] {
            let why = parse(fields).unwrap_err();
            assert!(!why.contains("secret"), "{why}");
        }
    }

    #[test]
    fn debug_hides_the_password() {
        let shown = format!("{:?}", proxy(Kind::Http, 8080, "alice", "hunter2"));
        assert!(shown.contains("alice") && !shown.contains("hunter2"), "{shown}");
    }

    // ---- the saved settings ------------------------------------------------------------------

    /// A profile folder in the temp dir that takes its stored password with it when it goes.
    struct Scratch(std::path::PathBuf);

    impl Scratch {
        fn new() -> Self {
            static N: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!("wisp-network-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Scratch(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            forget(&self.0);
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn nothing_saved_means_no_proxy() {
        let dir = Scratch::new();
        assert_eq!(load(&dir.0), Proxy::default());
        assert!(!has_secret(&dir.0));
        assert_eq!(load(&dir.0.join("missing")), Proxy::default());
    }

    #[test]
    fn a_login_free_proxy_round_trips() {
        let dir = Scratch::new();
        let p = proxy(Kind::Socks5, 1080, "", "");
        save(&dir.0, &p).unwrap();
        assert_eq!(load(&dir.0), p);
        assert_eq!(fs::read_to_string(dir.0.join("network")).unwrap(), "kind=socks5\nhost=127.0.0.1\nport=1080\nuser=\n");
        assert!(!has_secret(&dir.0));
        assert!(!dir.0.join("network.tmp").exists(), "no temp file is left behind");
    }

    #[test]
    fn a_password_round_trips_and_is_never_in_the_file() {
        let dir = Scratch::new();
        let p = proxy(Kind::Http, 3128, "alice", "p@ss=w0rd:with symbols \u{e9}");
        save(&dir.0, &p).unwrap();
        assert_eq!(load(&dir.0), p, "settings and password come back");
        assert!(has_secret(&dir.0));
        assert_eq!(settings(&dir.0).pass, "", "the settings alone carry no password");
        for entry in fs::read_dir(&dir.0).unwrap().flatten() {
            let text = fs::read(entry.path()).unwrap_or_default();
            let is_secret_file = entry.file_name() == "network.secret";
            let held = text.windows(p.pass.len()).any(|w| w == p.pass.as_bytes());
            assert_eq!(held, is_secret_file, "{:?}: only the secret file may hold the password", entry.file_name());
        }
        assert!(fs::read_to_string(dir.0.join("network")).unwrap().contains("user=alice\n"));
    }

    #[test]
    fn saving_again_replaces_the_password_and_empty_removes_it() {
        let dir = Scratch::new();
        save(&dir.0, &proxy(Kind::Http, 1, "u", "one")).unwrap();
        save(&dir.0, &proxy(Kind::Http, 2, "u", "two")).unwrap();
        let p = load(&dir.0);
        assert_eq!((p.port, p.pass.as_str()), (2, "two"));
        save(&dir.0, &proxy(Kind::Http, 2, "u", "")).unwrap();
        assert_eq!(load(&dir.0).pass, "");
        assert!(!has_secret(&dir.0));
    }

    #[test]
    fn the_keep_mark_leaves_the_stored_password_alone() {
        let dir = Scratch::new();
        save(&dir.0, &proxy(Kind::Http, 1, "u", "kept")).unwrap();
        save(&dir.0, &proxy(Kind::Socks5, 9, "u2", KEEP)).unwrap();
        let p = load(&dir.0);
        assert_eq!((p.kind, p.port, p.user.as_str(), p.pass.as_str()), (Kind::Socks5, 9, "u2", "kept"));
    }

    #[test]
    fn turning_the_proxy_off_removes_everything() {
        let dir = Scratch::new();
        save(&dir.0, &proxy(Kind::Http, 1, "u", "pw")).unwrap();
        save(&dir.0, &Proxy::default()).unwrap();
        assert_eq!(load(&dir.0), Proxy::default());
        assert!(!has_secret(&dir.0));
        assert!(!dir.0.join("network").exists());
    }

    #[test]
    fn forget_removes_the_settings_and_the_password() {
        let dir = Scratch::new();
        save(&dir.0, &proxy(Kind::Http, 1, "u", "pw")).unwrap();
        forget(&dir.0);
        assert!(!has_secret(&dir.0) && !dir.0.join("network").exists());
        assert_eq!(load(&dir.0), Proxy::default());
        forget(&dir.0); // twice is fine
    }

    #[test]
    fn save_refuses_what_would_read_back_as_damaged() {
        let dir = Scratch::new();
        for bad in [
            Proxy { host: "two words".into(), ..proxy(Kind::Http, 1, "", "") },
            Proxy { user: "tab\there".into(), ..proxy(Kind::Http, 1, "", "") },
            Proxy { host: "x".repeat(300), ..proxy(Kind::Http, 1, "", "") },
        ] {
            assert!(save(&dir.0, &bad).is_err(), "{bad:?}");
        }
        assert!(!dir.0.join("network").exists());
    }

    #[test]
    fn a_damaged_or_foreign_file_means_no_proxy() {
        let dir = Scratch::new();
        let file = dir.0.join("network");
        let long_host = "h".repeat(300);
        for text in [
            "",
            "garbage",
            "kind=socks5",
            "kind=socks5\nhost=h",
            "kind=socks5\nhost=h\nport=0\n",
            "kind=socks5\nhost=h\nport=70000\n",
            "kind=socks5\nhost=h\nport=ten\n",
            "kind=socks5\nhost=\nport=1080\n",
            "kind=socks4\nhost=h\nport=1080\n",
            "kind=none\nhost=h\nport=1080\n",
            "kind=http\nhost=two words\nport=1\n",
            &format!("kind=http\nhost={long_host}\nport=1\n"),
            "\u{0}\u{1}\u{2}",
        ] {
            fs::write(&file, text).unwrap();
            assert_eq!(settings(&dir.0), Proxy::default(), "{text:?}");
        }
        fs::write(&file, [0xff, 0xfe, 0x00, b'k']).unwrap();
        assert_eq!(settings(&dir.0), Proxy::default(), "not text");
        fs::remove_file(&file).unwrap();
        fs::create_dir(&file).unwrap();
        assert_eq!(settings(&dir.0), Proxy::default(), "a folder where the file should be");
    }

    #[test]
    fn unknown_lines_blank_lines_and_windows_line_ends_are_fine() {
        let dir = Scratch::new();
        fs::write(dir.0.join("network"), "# hi\r\nfuture=thing\r\n\r\nkind=http\r\nhost=proxy.test\r\nport=3128\r\nuser=a=b\r\nmore\r\n").unwrap();
        let p = settings(&dir.0);
        assert_eq!((p.kind, p.host.as_str(), p.port, p.user.as_str()), (Kind::Http, "proxy.test", 3128, "a=b"));
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_secret_file_is_for_the_owner_alone() {
        let dir = Scratch::new();
        save(&dir.0, &proxy(Kind::Http, 1, "u", "pw")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(dir.0.join("network.secret")).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert_eq!(fs::read(dir.0.join("network.secret")).unwrap(), b"pw");
        // A line ending added by a text editor is not part of the password.
        fs::write(dir.0.join("network.secret"), "pw\n").unwrap();
        assert_eq!(load(&dir.0).pass, "pw");
    }

    #[cfg(any(target_os = "macos", windows))]
    #[cfg(target_os = "macos")]
    #[test]
    fn only_another_way_out_counts_as_a_change() {
        let dir = Scratch::new();
        let proxy = Proxy { kind: Kind::Socks5, host: "10.0.0.1".into(), port: 1080, user: "u".into(), pass: "p".into() };
        assert!(!changes(&dir.0, &Proxy::default()), "direct stays direct");
        assert!(changes(&dir.0, &proxy));
        save(&dir.0, &proxy).unwrap();
        assert!(!changes(&dir.0, &proxy));
        assert!(!changes(&dir.0, &Proxy { pass: KEEP.into(), ..proxy.clone() }), "the stored password, kept");
        assert!(changes(&dir.0, &Proxy { pass: "q".into(), ..proxy.clone() }));
        assert!(changes(&dir.0, &Proxy { port: 1081, ..proxy.clone() }));
        assert!(changes(&dir.0, &Proxy::default()), "taking it off");
        forget(&dir.0);
    }

    /// Windows: the folders named there are of the store that is gone. Left in the file, the second
    /// WebRTC lock went into the first of them and not into the profile's new one.
    #[test]
    fn a_profile_whose_site_data_starts_anew_forgets_where_the_old_one_was() {
        let dir = Scratch::new();
        fs::write(dir.0.join("webview2_data"), "C:\\old\\EBWebView\\WV2Profile_00").unwrap();
        new_store_id(&dir.0).unwrap();
        assert!(!dir.0.join("webview2_data").exists());
    }

    #[test]
    fn a_profile_whose_site_data_starts_anew_keeps_its_password() {
        let dir = Scratch::new();
        save(&dir.0, &proxy(Kind::Http, 1, "u", "pw")).unwrap();
        let old = crate::store_id(&dir.0).unwrap();
        new_store_id(&dir.0).unwrap();
        assert_ne!(crate::store_id(&dir.0).unwrap(), old);
        assert_eq!(load_checked(&dir.0).unwrap().pass, "pw");
        #[cfg(target_os = "macos")]
        {
            let old: String = old.iter().map(|b| format!("{b:02x}")).collect();
            assert!(secret::read(secret::service(&dir.0), &old).unwrap().is_none(), "nothing is left under the old id");
        }
        forget(&dir.0);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_profile_stays_in_its_old_store_while_the_new_one_is_written() {
        let dir = Scratch::new();
        let old = crate::store_id(&dir.0).unwrap();
        let next = next_store(&dir.0).unwrap();
        assert_ne!(next, old);
        // wisp ends here: the next start must find the logins where they were.
        assert_eq!(fs::read(dir.0.join("store_id")).unwrap(), old);
        assert_eq!(fs::read(dir.0.join(NEXT_STORE)).unwrap(), next, "kept, so that it can be removed");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_move_takes_the_new_store_with_the_new_proxy() {
        let dir = Scratch::new();
        save(&dir.0, &proxy(Kind::Http, 1, "u", "pw")).unwrap();
        let old = crate::store_id(&dir.0).unwrap();
        let next = next_store(&dir.0).unwrap();
        take_store(&dir.0, next, &proxy(Kind::Http, 2, "u", "new")).unwrap();
        assert_eq!(crate::store_id(&dir.0).unwrap(), next);
        assert_eq!(load_checked(&dir.0).unwrap(), proxy(Kind::Http, 2, "u", "new"));
        assert!(!dir.0.join(NEXT_STORE).exists());
        let old: String = old.iter().map(|b| format!("{b:02x}")).collect();
        assert!(secret::read(secret::service(&dir.0), &old).unwrap().is_none(), "nothing is left under the old id");
        forget(&dir.0);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_proxy_that_cannot_be_saved_leaves_the_profile_in_its_old_store() {
        let dir = Scratch::new();
        save(&dir.0, &proxy(Kind::Http, 1, "u", "pw")).unwrap();
        let old = crate::store_id(&dir.0).unwrap();
        let next = next_store(&dir.0).unwrap();
        fs::create_dir(dir.0.join("network.tmp")).unwrap(); // the settings file cannot be written
        assert!(take_store(&dir.0, next, &proxy(Kind::Http, 2, "u", "new")).is_err());
        assert_eq!(fs::read(dir.0.join("store_id")).unwrap(), old);
        let kept = load_checked(&dir.0).unwrap();
        assert_eq!((kept.port, kept.pass.as_str()), (1, "pw"), "the old way out, whole");
        let next: String = next.iter().map(|b| format!("{b:02x}")).collect();
        assert!(secret::read(secret::service(&dir.0), &next).unwrap().is_none());
        fs::remove_dir(dir.0.join("network.tmp")).unwrap();
        forget(&dir.0);
    }

    #[test]
    fn a_renamed_profile_keeps_its_password() {
        let dir = Scratch::new();
        save(&dir.0, &proxy(Kind::Http, 1, "u", "pw")).unwrap();
        // wisp's own id file is what ties the Keychain item to a profile on macOS.
        #[cfg(target_os = "macos")]
        let _ = crate::store_id(&dir.0).unwrap();
        let moved = dir.0.with_extension("moved");
        let _ = fs::remove_dir_all(&moved);
        fs::rename(&dir.0, &moved).unwrap();
        assert_eq!(load(&moved).pass, "pw");
        fs::rename(&moved, &dir.0).unwrap();
    }

    // ---- the test button -----------------------------------------------------------------------

    /// A one-connection server on 127.0.0.1; `handler` plays the proxy and returns what it saw.
    fn serve<T: Send + 'static>(handler: impl FnOnce(TcpStream) -> T + Send + 'static) -> (u16, JoinHandle<T>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        (port, thread::spawn(move || handler(listener.accept().unwrap().0)))
    }

    fn read_exactly(s: &mut TcpStream, n: usize) -> Vec<u8> {
        let mut buf = vec![0; n];
        let _ = s.read_exact(&mut buf); // a client that gave up leaves zeros, which then fail the checks
        buf
    }

    /// An HTTP proxy that wants `login` (user, password) when given, answers `status` to a good
    /// request, and returns the request line and the login header it was sent.
    fn http_proxy(login: Option<(&'static str, &'static str)>, status: &'static str) -> (u16, JoinHandle<(String, String)>) {
        serve(move |mut s| {
            let mut got = Vec::new();
            let mut byte = [0u8; 1];
            while !got.ends_with(b"\r\n\r\n") && s.read(&mut byte).is_ok_and(|n| n == 1) {
                got.push(byte[0]);
            }
            let text = String::from_utf8_lossy(&got).to_string();
            let line = text.lines().next().unwrap_or("").to_string();
            let sent = text.lines().find_map(|l| l.strip_prefix("Proxy-Authorization: ")).unwrap_or("").to_string();
            let wanted = login.map(|(u, p)| format!("Basic {}", base64(format!("{u}:{p}").as_bytes())));
            let reply = match &wanted {
                Some(w) if *w != sent => "HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic\r\n\r\n",
                _ => status,
            };
            let _ = s.write_all(reply.as_bytes());
            (line, sent)
        })
    }

    const OK: &str = "HTTP/1.1 200 Connection established\r\n\r\n";

    /// A SOCKS5 proxy: wants `login` when given, answers `reply` to the CONNECT, and returns the
    /// host and port it was asked for.
    fn socks_proxy(login: Option<(&'static str, &'static str)>, reply: u8) -> (u16, JoinHandle<String>) {
        serve(move |mut s| {
            let head = read_exactly(&mut s, 2);
            if head[0] != 5 {
                return "not socks".to_string(); // a real server hangs up on a client of another protocol
            }
            let methods = read_exactly(&mut s, head[1] as usize);
            match login {
                Some((user, pass)) if methods.contains(&2) => {
                    let _ = s.write_all(&[5, 2]);
                    let ulen = read_exactly(&mut s, 2)[1] as usize;
                    let got_user = read_exactly(&mut s, ulen);
                    let plen = read_exactly(&mut s, 1)[0] as usize;
                    let got_pass = read_exactly(&mut s, plen);
                    let good = got_user == user.as_bytes() && got_pass == pass.as_bytes();
                    let _ = s.write_all(&[1, u8::from(!good)]);
                    if !good {
                        return "login refused".to_string();
                    }
                }
                Some(_) => {
                    let _ = s.write_all(&[5, 0xFF]);
                    return "no method".to_string();
                }
                None if methods.contains(&0) => {
                    let _ = s.write_all(&[5, 0]);
                }
                None => {
                    let _ = s.write_all(&[5, 0xFF]);
                    return "no method".to_string();
                }
            }
            let ask = read_exactly(&mut s, 5);
            let name = read_exactly(&mut s, ask[4] as usize);
            let port = read_exactly(&mut s, 2);
            let _ = s.write_all(&[5, reply, 0, 1, 0, 0, 0, 0, 0, 0]);
            format!("{:?} atyp {} {}:{}", &ask[..4], ask[3], String::from_utf8_lossy(&name), u16::from_be_bytes([port[0], port[1]]))
        })
    }

    /// A server that accepts and then says nothing until the client hangs up.
    fn silent() -> u16 {
        serve(|mut s| {
            let mut b = [0u8; 64];
            while s.read(&mut b).is_ok_and(|n| n > 0) {}
        })
        .0
    }

    /// A port nobody listens on: a reserved one (tcpmux), which a `bind` to port 0 is never given. A
    /// port picked and released here could be given to another test's server before it is tried.
    const CLOSED_PORT: u16 = 1;

    #[test]
    fn base64_reads_back_and_refuses_what_is_not_base64() {
        for len in 0..70 {
            let bytes: Vec<u8> = (0..len).map(|i| (i * 37 + 250) as u8).collect();
            assert_eq!(unbase64(&base64(&bytes)).as_deref(), Some(&bytes[..]), "{len}");
        }
        for bad in ["Zg", "Zg=", "Z===", "Zm9v!A==", "Zm 9", "=Zm9"] {
            assert_eq!(unbase64(bad), None, "{bad}");
        }
    }

    #[test]
    fn base64_matches_the_known_answers() {
        for (plain, coded) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("user:pass", "dXNlcjpwYXNz"), ("Aladdin:open sesame", "QWxhZGRpbjpvcGVuIHNlc2FtZQ==")] {
            assert_eq!(base64(plain.as_bytes()), coded, "{plain}");
        }
    }

    #[test]
    fn http_proxy_without_a_login_connects() {
        let (port, server) = http_proxy(None, OK);
        let ms = test(&proxy(Kind::Http, port, "", "")).unwrap();
        assert!(ms >= 1);
        let (line, auth) = server.join().unwrap();
        assert_eq!(line, "CONNECT example.com:443 HTTP/1.1");
        assert_eq!(auth, "", "no login header without a user");
    }

    #[test]
    fn http_proxy_with_the_right_login_connects() {
        let (port, server) = http_proxy(Some(("alice", "s3cret")), OK);
        test(&proxy(Kind::Http, port, "alice", "s3cret")).unwrap();
        assert_eq!(server.join().unwrap().1, "Basic YWxpY2U6czNjcmV0");
    }

    #[test]
    fn http_proxy_with_the_wrong_login_says_so() {
        let (port, server) = http_proxy(Some(("alice", "s3cret")), OK);
        assert_eq!(test(&proxy(Kind::Http, port, "alice", "nope")), Err("The proxy rejected the login.".to_string()));
        server.join().unwrap();
    }

    #[test]
    fn http_proxy_that_wants_a_login_when_none_was_given_says_so() {
        let (port, server) = http_proxy(Some(("alice", "s3cret")), OK);
        assert_eq!(test(&proxy(Kind::Http, port, "", "")), Err("The proxy asks for a username and password.".to_string()));
        server.join().unwrap();
    }

    #[test]
    fn http_proxy_that_cannot_reach_the_internet_says_so() {
        for status in ["HTTP/1.1 502 Bad Gateway\r\n\r\n", "HTTP/1.0 403 Forbidden\r\n\r\n", "HTTP/1.1 504 Gateway Timeout\r\n\r\n"] {
            let (port, server) = http_proxy(None, status);
            assert_eq!(test(&proxy(Kind::Http, port, "", "")), Err("The proxy could not open a connection to the internet.".to_string()), "{status}");
            server.join().unwrap();
        }
    }

    #[test]
    fn socks_proxy_without_a_login_connects_to_the_host_name() {
        let (port, server) = socks_proxy(None, 0);
        assert!(test(&proxy(Kind::Socks5, port, "", "")).unwrap() >= 1);
        assert_eq!(server.join().unwrap(), "[5, 1, 0, 3] atyp 3 example.com:443", "the proxy does the name lookup");
    }

    #[test]
    fn socks_proxy_with_the_right_login_connects() {
        let (port, server) = socks_proxy(Some(("alice", "s3cret")), 0);
        test(&proxy(Kind::Socks5, port, "alice", "s3cret")).unwrap();
        assert!(server.join().unwrap().ends_with("example.com:443"));
    }

    #[test]
    fn socks_proxy_with_the_wrong_login_says_so() {
        let (port, server) = socks_proxy(Some(("alice", "s3cret")), 0);
        assert_eq!(test(&proxy(Kind::Socks5, port, "alice", "nope")), Err("The proxy rejected the login.".to_string()));
        assert_eq!(server.join().unwrap(), "login refused");
    }

    #[test]
    fn socks_proxy_that_wants_a_login_when_none_was_given_says_so() {
        let (port, server) = socks_proxy(Some(("alice", "s3cret")), 0);
        assert_eq!(test(&proxy(Kind::Socks5, port, "", "")), Err("The proxy asks for a username and password.".to_string()));
        server.join().unwrap();
    }

    #[test]
    fn socks_proxy_that_refuses_the_connection_says_so() {
        for reply in [1, 2, 4, 5] {
            let (port, server) = socks_proxy(None, reply);
            assert_eq!(test(&proxy(Kind::Socks5, port, "", "")), Err("The proxy could not open a connection to the internet.".to_string()), "reply {reply}");
            server.join().unwrap();
        }
    }

    #[test]
    fn a_login_too_long_for_socks5_is_refused_before_anything_is_sent() {
        let (port, server) = socks_proxy(Some(("a", "b")), 0);
        let why = test(&proxy(Kind::Socks5, port, &"u".repeat(256), "p")).unwrap_err();
        assert_eq!(why, "A SOCKS5 username and password can be 255 bytes at most.");
        drop(server); // never accepted anything useful: leave it to the process exit
    }

    #[test]
    fn nobody_listening_means_could_not_reach_the_proxy() {
        for kind in [Kind::Http, Kind::Socks5] {
            assert_eq!(test(&proxy(kind, CLOSED_PORT, "", "")), Err("Could not reach the proxy.".to_string()), "{kind:?}");
        }
        // A host name goes through the lookup thread before it is connected to.
        let by_name = Proxy { host: "localhost".into(), ..proxy(Kind::Http, CLOSED_PORT, "", "") };
        assert_eq!(test(&by_name), Err("Could not reach the proxy.".to_string()));
    }

    #[test]
    fn a_silent_proxy_times_out() {
        for kind in [Kind::Http, Kind::Socks5] {
            let started = Instant::now();
            let why = test_within(&proxy(kind, silent(), "", ""), Duration::from_millis(300)).unwrap_err();
            assert_eq!(why, "The proxy did not answer in time.", "{kind:?}");
            assert!(started.elapsed() < Duration::from_secs(3), "gave up near the limit, not later");
        }
    }

    #[test]
    fn a_proxy_that_drops_the_connection_is_reported() {
        for kind in [Kind::Http, Kind::Socks5] {
            let (port, _server) = serve(drop); // accepts, then closes at once
            assert_eq!(test(&proxy(kind, port, "", "")), Err("The proxy closed the connection without answering.".to_string()), "{kind:?}");
        }
    }

    #[test]
    fn a_reset_that_arrives_before_the_next_step_is_still_a_hang_up() {
        let (port, server) = serve(|s| {
            let _ = s.peek(&mut [0u8; 1]); // closing with that byte unread resets the connection
        });
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.write_all(b"x").unwrap();
        server.join().unwrap();
        let _ = stream.peek(&mut [0u8; 1]); // returns once the reset is here
        let clock = Clock { deadline: Instant::now() + Duration::from_secs(5) };
        assert_eq!(receive(&mut stream, &mut [0u8; 2], &clock), Err(HUNG_UP.to_string()));
        assert_eq!(send(&mut stream, b"x", &clock), Err(HUNG_UP.to_string()));
    }

    #[test]
    fn the_wrong_kind_of_proxy_is_noticed() {
        // A SOCKS5 proxy sent an HTTP request hangs up on the bad version byte.
        let (port, _server) = socks_proxy(None, 0);
        let why = test(&proxy(Kind::Http, port, "", "")).unwrap_err();
        assert!(why.contains("does not look like an HTTP proxy") || why.contains("closed the connection"), "{why}");
        // An HTTP proxy sent a SOCKS5 greeting answers with text, whose first byte is no SOCKS version.
        let (port, _server) = serve(|mut s| {
            let _ = read_exactly(&mut s, 3);
            let _ = s.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n");
        });
        assert_eq!(test(&proxy(Kind::Socks5, port, "", "")), Err("That does not look like a SOCKS5 proxy. Check the type, host and port.".to_string()));
    }

    #[test]
    fn testing_needs_a_complete_proxy() {
        assert_eq!(test(&Proxy::default()), Err("Choose HTTP or SOCKS5 first.".to_string()));
        assert_eq!(test(&Proxy { host: String::new(), ..proxy(Kind::Http, 1, "", "") }), Err("Enter the proxy host.".to_string()));
        assert_eq!(test(&proxy(Kind::Http, 0, "", "")), Err("The port must be a number from 1 to 65535.".to_string()));
    }

    #[test]
    fn test_failures_never_contain_the_password() {
        let (port, server) = http_proxy(Some(("alice", "hunter2")), OK);
        let why = test(&proxy(Kind::Http, port, "alice", "wrong-hunter3")).unwrap_err();
        assert!(!why.contains("hunter") && !why.contains("alice"), "{why}");
        server.join().unwrap();
    }
}
