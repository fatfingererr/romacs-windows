//! The user database as GNU editfns.c sees it: getuid/geteuid and
//! getpwuid/getpwnam through the C library (so NSS sources count).
pub(crate) struct Account {
    pub name: String,
    pub gecos: String,
    /// pw_dir, absent when the entry has none.
    pub home: Option<String>,
}

pub(crate) fn real_uid() -> u32 {
    crate::host::uid()
}

pub(crate) fn effective_uid() -> u32 {
    crate::host::euid()
}

pub(crate) fn real_gid() -> u32 {
    crate::host::gid()
}

pub(crate) fn effective_gid() -> u32 {
    crate::host::egid()
}

const BUFFER: usize = 16 * 1024;

fn account(entry: crate::host::Passwd) -> Account {
    let text = |bytes: Vec<u8>| String::from_utf8_lossy(&bytes).into_owned();
    Account { name: entry.name.map(text).unwrap_or_default(), gecos: text(entry.gecos), home: entry.dir.map(text) }
}

/// UID's account, looked up in a wait: NSS can ask a remote directory
/// (sssd, LDAP), L1b §3.1.
pub(crate) fn by_uid(vm: &mut crate::Vm, uid: u32) -> Option<Account> {
    vm.wait("user database", || crate::host::user_by_uid(uid, BUFFER).ok().map(account))
}

/// The account of login NAME, looked up in a wait, as `by_uid`'s.
pub(crate) fn by_name(vm: &mut crate::Vm, name: &str) -> Option<Account> {
    let name = std::ffi::CString::new(name).ok()?;
    vm.wait("user database", || crate::host::user_by_name(&name, BUFFER).ok().map(account))
}
