//! Stage33 control records. Neither an overview nor association is a grant.
pub const CONFIGURE: u64 = 1;
pub const WIFI_ON: u64 = 2;
pub const WIFI_OFF: u64 = 3;
pub const ETHERNET: u64 = 0;
pub const WIFI: u64 = 1;
pub const OFFLINE: u64 = 0;
pub const NO_SERVICE: u64 = 1;
pub const NO_LINK: u64 = 2;
pub const ADDRESSING: u64 = 3;
pub const CONFIGURED: u64 = 4;
/// DHCP did not acquire an address in 30 seconds; Apply starts a new attempt.
pub const CONFIGURATION_FAILED: u64 = 5;
/// OUTBOUND_REQUEST data: purpose length, data class (1 metadata, 2 user data),
/// redaction (1 none needed, 2 applied), optional HTTP scheme, 124 UTF-8 purpose
/// bytes, then the DNS or site name. All padding must be zero. No data itself is sent.
pub const PURPOSE_BYTES: usize = 124;
/// The panel offers a revocable, process-session permission for this exact HTTP origin.
pub const SITE_HTTP: u8 = 1;
pub const SITE_HTTPS: u8 = 2;
pub const TRANSFER_BYTES: u64 = 1 << 20;
pub const SITE_TRANSFER_BYTES: u64 = 8 << 20;
/// The budget of a connection without a limit of bytes or time, see `lasting`.
pub const LASTING: u64 = u64::MAX;
pub const ALLOW_SITE: u64 = 2;
pub const ACTIVE_SITE: u64 = 3;
/// Grant outbound access to this application instance until revocation or exit.
pub const ALLOW_APPLICATION: u64 = 4;
pub const ACTIVE_APPLICATION: u64 = 5;
/// An OUTBOUND_REQUEST receipt covered by an existing session; policy still issues each handle.
pub const SESSION_COVERS_REQUEST: u64 = 1;
pub const SITE_ROW_START: usize = 8;
/// Saved applications have rows even while the corresponding process is closed.
pub const SAVED_ROW_START: usize = 16;
pub const SAVED_APPLICATIONS: usize = 16;
/// These application permissions belong to the computer across user sessions.
pub const SHARED_ROW_START: usize = SAVED_ROW_START + SAVED_APPLICATIONS;
pub const SHARED_APPLICATIONS: usize = 40;
pub const OUTBOUND_ROWS: usize = SHARED_ROW_START + SHARED_APPLICATIONS;
/// Explicit physical decision for the authenticated package ID and publisher.
pub const ALLOW_REMEMBERED: u64 = 6;
pub const ACTIVE_REMEMBERED: u64 = 7;
/// Transient row while a protected OSAIFS transaction commits.
pub const SAVING_PERMISSION: u64 = 8;
pub const SAVE_FAILED: u64 = 9;
/// A persistent refusal. The entry stays visible so access can be restored.
pub const BLOCKED: u64 = 10;

/// Where a request leads. The broker decides it from the address and from the
/// subnet of this computer and overwrites what the application wrote here. A
/// permission for one place never covers the other. Looking up a name counts
/// as the internet, whatever address it returns.
pub const SCOPE: usize = 383;
pub const SCOPE_INTERNET: u8 = 1;
pub const SCOPE_LOCAL: u8 = 2;
pub fn local(m: &super::Message) -> bool {
    m.data[SCOPE] == SCOPE_LOCAL
}

/// In `flags` of the reply to OUTBOUND_LIST, once: the person opened the panel
/// from a notification about an application that waits for permission.
pub const SHOW_PERMISSIONS: u64 = 1;
/// Another OUTBOUND_LIST reply bit. The panel can offer changes to shared
/// permissions. The system checks the session again when making the change.
pub const CAN_MANAGE_SHARED: u64 = 2;
/// One compact slot in OUTBOUND_LIST. An empty slot has ID zero.
pub const LIST_ENTRY: usize = 9;
pub const LIST_BYTES: usize = LIST_ENTRY * OUTBOUND_ROWS;
const _: () = assert!(LIST_BYTES <= super::PAYLOAD);
pub fn list_entry(m: &super::Message, slot: usize) -> Option<(u64, u8)> {
    if m.operation != super::op::OUTBOUND_LIST
        // Earlier systems return only the individual, session and personal rows.
        || (m.length != LIST_BYTES as u64 && m.length != (SHARED_ROW_START * LIST_ENTRY) as u64)
        || slot >= OUTBOUND_ROWS
        || slot >= m.length as usize / LIST_ENTRY
    {
        return None;
    }
    let at = slot * LIST_ENTRY;
    let id = u64::from_le_bytes(m.data[at..at + 8].try_into().ok()?);
    (id != 0).then_some((id, m.data[at + 8]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{op, Message};

    #[test]
    fn shared_rows_follow_the_personal_directory_and_respect_its_wire_length() {
        let mut list = Message::new(op::OUTBOUND_LIST);
        list.flags = SHOW_PERMISSIONS | CAN_MANAGE_SHARED;
        list.length = LIST_BYTES as u64;
        let last = OUTBOUND_ROWS - 1;
        for slot in [SHARED_ROW_START - 1, SHARED_ROW_START, last] {
            let at = slot * LIST_ENTRY;
            list.data[at..at + 8].copy_from_slice(&42u64.to_le_bytes());
            list.data[at + 8] = BLOCKED as u8;
        }
        let mut list = Message::decode(&list.encode()).unwrap();
        assert_eq!(list_entry(&list, last), Some((42, BLOCKED as u8)));
        assert_eq!(list_entry(&list, OUTBOUND_ROWS), None);
        list.length = (SHARED_ROW_START * LIST_ENTRY) as u64;
        assert!(list_entry(&list, SHARED_ROW_START - 1).is_some());
        assert_eq!(list_entry(&list, SHARED_ROW_START), None);
        list.length += 1;
        assert_eq!(list_entry(&list, SHARED_ROW_START - 1), None);
    }
}

pub fn site_name(m: &super::Message) -> Option<&[u8]> {
    if !matches!(m.data[3], SITE_HTTP | SITE_HTTPS) || !(1..=65535).contains(&m.port) {
        return None;
    }
    let name = m.data.get(128..usize::try_from(m.length).ok()?)?;
    (name.len() <= 253 && super::hostname(name)).then_some(name)
}

/// Whether an intent asks for a lasting connection.
pub fn is_lasting(m: &super::Message) -> bool {
    m.budget == LASTING && m.kind == super::kind::TCP && site_name(m).is_some()
}

/// Turn a TCP intent for a named site (`for_site`) into one for a connection
/// that lasts until either side closes it, such as a web socket or the download
/// of a large file. The application needs `permission::LONG_CONNECTIONS` beside
/// `INTERNET`, and the person consents as for any other connection to the site.
///
/// The granted handle has no limit of bytes and its operations may name the
/// deadline `u64::MAX`. One RECEIVE may wait on it while SEND, STATUS or CLOSE
/// run, so a silent connection needs no polling: the system wakes the main
/// thread when an operation on the handle is complete. The handle ends with the
/// process, with a withdrawn consent and with a change of the network. A POLL of
/// its operations then returns STALE or a result other than zero.
///
/// `LASTING_PER_APPLICATION` and `LASTING_SLOTS` bound their number. The request
/// beyond them is answered with LIMIT.
pub fn lasting(m: &mut super::Message) -> Result<(), i64> {
    if m.operation != super::op::OUTBOUND_REQUEST
        || m.kind != super::kind::TCP
        || site_name(m).is_none()
    {
        return Err(super::error::INVALID);
    }
    m.budget = LASTING;
    Ok(())
}

/// The larger byte ceiling applies only to a TCP request for a named HTTP origin.
pub fn within_transfer_budget(m: &super::Message) -> bool {
    if is_lasting(m) {
        return true;
    }
    let ceiling = if m.kind == super::kind::TCP && site_name(m).is_some() {
        SITE_TRANSFER_BYTES
    } else {
        TRANSFER_BYTES
    };
    (1..=ceiling).contains(&m.budget)
}

/// Annotate a DNS or TCP intent with the canonical browser host, scheme and port.
/// The broker checks a named TCP address against a completed resolver request.
pub fn for_site(m: &mut super::Message, name: &str, port: u16, secure: bool) -> Result<(), i64> {
    if m.operation != super::op::OUTBOUND_REQUEST
        || port == 0
        || !super::hostname(name.as_bytes())
        || !matches!(m.kind, super::kind::TCP | super::kind::DNS)
        || (m.kind == super::kind::TCP && m.port != u64::from(port))
        || (m.kind == super::kind::DNS
            && m.data.get(128..m.length as usize) != Some(name.as_bytes()))
    {
        return Err(super::error::INVALID);
    }
    m.data[3] = if secure { SITE_HTTPS } else { SITE_HTTP };
    m.port = u64::from(port);
    m.length = 128 + name.len() as u64;
    m.data[128..m.length as usize].copy_from_slice(name.as_bytes());
    Ok(())
}

pub fn intent(m: &super::Message) -> bool {
    let n = m.data[0] as usize;
    if !(1..=PURPOSE_BYTES).contains(&n)
        || !(1..=2).contains(&m.data[1])
        || !(1..=2).contains(&m.data[2])
        || m.data[3] > SITE_HTTPS
        || m.length < 128
        || m.length > 381
        || m.data[4 + n..128].iter().any(|v| *v != 0)
        || core::str::from_utf8(&m.data[4..4 + n]).is_err()
        || m.data[4..4 + n].iter().any(|b| *b < 32)
    {
        return false;
    }
    if m.data[3] != 0 {
        return site_name(m).is_some()
            && match m.kind {
                super::kind::DNS => m.address == 0 && m.budget <= 16,
                super::kind::TCP => super::unicast(m.address),
                _ => false,
            };
    }
    if m.kind == super::kind::DNS {
        m.address == 0
            && m.port == 0
            && m.budget <= 16
            && super::hostname(&m.data[128..m.length as usize])
    } else {
        matches!(m.kind, super::kind::UDP | super::kind::TCP)
            && m.length == 128
            && super::unicast(m.address)
            && (1..=65535).contains(&m.port)
    }
}

/// Shared preflight for UI and privileged configuration. Does not grant access.
pub fn configuration(m: &super::Message) -> bool {
    if m.address > 1 || m.flags > 2 || m.length != 16 || m.data[5..8] != [0; 3] {
        return false;
    }
    if m.flags != super::mode::STATIC {
        return m.data[..16] == [0; 16];
    }
    let ip = super::ipv4(m.data[..4].try_into().unwrap());
    let gateway = super::ipv4(m.data[8..12].try_into().unwrap());
    let dns = super::ipv4(m.data[12..16].try_into().unwrap());
    if !super::unicast(ip)
        || !(1..=30).contains(&m.data[4])
        || gateway != 0 && !super::unicast(gateway)
        || dns != 0 && !super::unicast(dns)
    {
        return false;
    }
    let mask = u32::MAX << (32 - m.data[4]);
    let host = ip as u32 & !mask;
    host != 0
        && host != !mask
        && (gateway == 0
            || gateway != ip
                && ((gateway as u32 ^ ip as u32) & mask) == 0
                && gateway as u32 & !mask != 0
                && gateway as u32 & !mask != !mask)
}
#[derive(Clone, Copy)]
pub enum DataClass {
    Metadata = 1,
    UserData = 2,
}
#[derive(Clone, Copy)]
pub enum Redaction {
    NotNeeded = 1,
    Applied = 2,
}
pub enum Destination<'a> {
    Tcp([u8; 4], u16),
    Udp([u8; 4], u16),
    Dns(&'a str),
}
/// Build a copy-only consent intent. Approval and application instance binding
/// happen in the kernel/policyd, never from caller-supplied owner or package IDs.
pub fn outbound(
    destination: Destination<'_>,
    purpose: &str,
    data: DataClass,
    redaction: Redaction,
    deadline: u64,
    budget: u64,
) -> Result<super::Message, i64> {
    use super::{error, kind, op, Message};
    if purpose.len() > PURPOSE_BYTES {
        return Err(error::INVALID);
    }
    let mut m = Message::new(op::OUTBOUND_REQUEST);
    m.deadline = deadline;
    m.budget = budget;
    m.length = 128;
    m.data[0] = purpose.len() as u8;
    m.data[1] = data as u8;
    m.data[2] = redaction as u8;
    m.data[4..4 + purpose.len()].copy_from_slice(purpose.as_bytes());
    match destination {
        Destination::Tcp(ip, port) | Destination::Udp(ip, port) => {
            m.kind = if matches!(destination, Destination::Tcp(..)) {
                kind::TCP
            } else {
                kind::UDP
            };
            m.address = super::ipv4(ip);
            m.port = u64::from(port);
        }
        Destination::Dns(name) => {
            if name.len() > 253 || budget > 16 {
                return Err(error::INVALID);
            }
            m.kind = kind::DNS;
            m.data[128..128 + name.len()].copy_from_slice(name.as_bytes());
            m.length += name.len() as u64;
        }
    }
    if !intent(&m) || !within_transfer_budget(&m) {
        return Err(error::INVALID);
    }
    Ok(m)
}
