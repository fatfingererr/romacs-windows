//! The user and group databases from a leaf (`crate::user_db`): each
//! lookup a wait, since NSS can ask a remote directory, sssd or LDAP
//! (L1b §3.1).
use super::Leaf;
use crate::user_db::{self, Account};

impl Leaf<'_> {
    /// UID's account (`user_db::by_uid`).
    pub(crate) fn account_by_uid(&mut self, uid: u32) -> Option<Account> {
        user_db::by_uid(self.vm, uid)
    }

    /// The account of login NAME (`user_db::by_name`).
    pub(crate) fn account_by_name(&mut self, name: &str) -> Option<Account> {
        user_db::by_name(self.vm, name)
    }

    /// UID's password entry, read with a BUFFER of that many bytes.
    pub(crate) fn user_entry(&mut self, uid: u32, buffer: usize) -> std::result::Result<crate::host::Passwd, i32> {
        self.vm.wait("user database", || crate::host::user_by_uid(uid, buffer))
    }

    /// GID's group name, read with a BUFFER of that many bytes.
    pub(crate) fn group_name_of(&mut self, gid: u32, buffer: usize) -> std::result::Result<Vec<u8>, i32> {
        self.vm.wait("group database", || crate::host::group_by_gid(gid, buffer))
    }

    /// The database's user names, or with GROUPS its group names.
    pub(crate) fn account_names_of(&mut self, groups: bool) -> Vec<Vec<u8>> {
        self.vm.wait("user database", || crate::host::account_names(groups))
    }
}
