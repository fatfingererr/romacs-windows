//! Reader for isync's (mbsync 1.4+) per-folder `.mbsyncstate`, used once to adopt
//! a Maildir mbsync kept.
//!
//! Header lines `Key value` up to a blank line (`FarUidValidity`,
//! `NearUidValidity`, `MaxPulledUid`, `MaxPushedUid`, ...), then one line per
//! pair: `farUID nearUID flags`.  The flags may carry a leading status mark
//! (`^ ! ~`).  Local files carry the near UID as `,U=nearUID`.

use super::flags::Flags;

/// One synced pair from the state file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MbsyncEntry {
    pub far: u32,
    pub near: u32,
    pub flags: Flags,
}

/// A parsed `.mbsyncstate`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MbsyncState {
    pub far_uidvalidity: u32,
    /// Highest server UID mbsync has looked at for new messages.
    pub max_pulled: u32,
    /// Highest local (near) UID mbsync has looked at for upload.
    pub max_pushed: u32,
    pub entries: Vec<MbsyncEntry>,
}

/// Parse the text of a `.mbsyncstate`.
///
/// # Errors
/// Returns a description when the header lacks `FarUidValidity` or a line is
/// not in the 1.4+ format.
pub fn parse_mbsync_state(text: &str) -> Result<MbsyncState, String> {
    let mut lines = text.lines();
    let mut far_uidvalidity = None;
    let mut max_pulled = 0;
    let mut max_pushed = 0;
    for line in lines.by_ref() {
        if line.trim().is_empty() {
            break;
        }
        let (key, value) = line
            .split_once(' ')
            .ok_or_else(|| format!("bad header line {line:?}"))?;
        let num = || {
            value
                .trim()
                .parse::<u32>()
                .map_err(|_| format!("bad number in {line:?}"))
        };
        match key {
            "FarUidValidity" => far_uidvalidity = Some(num()?),
            "MaxPulledUid" => max_pulled = num()?,
            "MaxPushedUid" => max_pushed = num()?,
            _ => {}
        }
    }
    let far_uidvalidity = far_uidvalidity.ok_or("no FarUidValidity header (old format?)")?;
    let mut entries = Vec::new();
    for line in lines {
        if line.trim().is_empty() {
            continue;
        }
        let mut parts = line.splitn(3, ' ');
        let mut uid = || {
            parts
                .next()
                .and_then(|p| p.parse::<u32>().ok())
                .ok_or_else(|| format!("bad entry {line:?}"))
        };
        let far = uid()?;
        let near = uid()?;
        let raw_flags = parts.next().unwrap_or("");
        let flags = Flags::from_letters(raw_flags.trim_start_matches(['^', '!', '~', '*']));
        entries.push(MbsyncEntry { far, near, flags });
    }
    Ok(MbsyncState {
        far_uidvalidity,
        max_pulled,
        max_pushed,
        entries,
    })
}

/// The near UID mbsync wrote into a Maildir file name base (`...,U=123`).
#[must_use]
pub fn near_uid_of(base: &str) -> Option<u32> {
    let idx = base.rfind(",U=")?;
    let digits: String = base[idx + 3..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = "FarUidValidity 13\nNearUidValidity 1722078200\nMaxPulledUid 3574\nMaxPushedUid 2005\n\n1 1 S\n7 2 FS\n9 0 \n0 5 \n12 6 ^RS\n";

    #[test]
    fn parses_header_and_pairs() {
        let st = parse_mbsync_state(FIXTURE).expect("parse");
        assert_eq!(st.far_uidvalidity, 13);
        assert_eq!(st.max_pulled, 3574);
        assert_eq!(st.max_pushed, 2005);
        assert_eq!(st.entries.len(), 5);
        assert_eq!(
            st.entries[1],
            MbsyncEntry {
                far: 7,
                near: 2,
                flags: Flags::from_letters("FS")
            }
        );
        assert_eq!(st.entries[2].near, 0);
        assert!(st.entries[2].flags.is_empty());
        assert_eq!(st.entries[4].flags.letters(), "RS");
    }

    #[test]
    fn rejects_state_without_uidvalidity() {
        assert!(parse_mbsync_state("1:2 3:4\n").is_err());
        assert!(parse_mbsync_state("FarUidValidity 1\n\nx y z\n").is_err());
    }

    #[test]
    fn near_uid_from_file_base() {
        assert_eq!(near_uid_of("1722078153.9093_1.zeus,U=17"), Some(17));
        assert_eq!(near_uid_of("1722078153.9093_1.zeus"), None);
    }
}
