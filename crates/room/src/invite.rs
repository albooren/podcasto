//! `podcasto://join?...` links.

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};

const PREFIX: &str = "podcasto://join?";
/// Everything but RFC 3986 unreserved characters is escaped.
const ESCAPE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// Everything a guest needs to reach and trust the host's room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invite {
    /// `host:port` addresses to try in order.
    pub addrs: Vec<String>,
    pub room_id: String,
    /// Secret that admits the holder to the waiting room.
    pub token: String,
    /// SHA-256 of the host's certificate; the guest refuses any other.
    pub fingerprint: [u8; 32],
    pub title: String,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum InviteError {
    #[error("bu bir Podcasto davet bağlantısı değil")]
    NotAnInvite,
    #[error("davet bağlantısı eksik: {0}")]
    Missing(&'static str),
    #[error("davet bağlantısındaki parmak izi geçersiz")]
    BadFingerprint,
    #[error("davet bağlantısı bozuk")]
    Malformed,
}

fn enc(s: &str) -> String {
    utf8_percent_encode(s, ESCAPE).to_string()
}

impl Invite {
    pub fn to_link(&self) -> String {
        let mut parts: Vec<String> = self.addrs.iter().map(|a| format!("a={}", enc(a))).collect();
        parts.push(format!("r={}", enc(&self.room_id)));
        parts.push(format!("k={}", enc(&self.token)));
        parts.push(format!("f={}", hex::encode(self.fingerprint)));
        parts.push(format!("t={}", enc(&self.title)));
        format!("{PREFIX}{}", parts.join("&"))
    }

    pub fn parse(link: &str) -> Result<Invite, InviteError> {
        let query = link
            .trim()
            .strip_prefix(PREFIX)
            .ok_or(InviteError::NotAnInvite)?;
        let mut addrs = Vec::new();
        let (mut room_id, mut token, mut fingerprint, mut title) = (None, None, None, None);
        for pair in query.split('&').filter(|p| !p.is_empty()) {
            let (key, value) = pair.split_once('=').ok_or(InviteError::Malformed)?;
            let value = percent_decode_str(value)
                .decode_utf8()
                .map_err(|_| InviteError::Malformed)?
                .into_owned();
            match key {
                "a" if !value.is_empty() => addrs.push(value),
                "r" => room_id = Some(value),
                "k" => token = Some(value),
                "f" => fingerprint = Some(value),
                "t" => title = Some(value),
                _ => {}
            }
        }
        if addrs.is_empty() {
            return Err(InviteError::Missing("a"));
        }
        let room_id = room_id
            .filter(|v| !v.is_empty())
            .ok_or(InviteError::Missing("r"))?;
        let token = token
            .filter(|v| !v.is_empty())
            .ok_or(InviteError::Missing("k"))?;
        let fingerprint = fingerprint.ok_or(InviteError::Missing("f"))?;
        let fingerprint: [u8; 32] = hex::decode(fingerprint)
            .ok()
            .and_then(|b| b.try_into().ok())
            .ok_or(InviteError::BadFingerprint)?;
        Ok(Invite {
            addrs,
            room_id,
            token,
            fingerprint,
            title: title.unwrap_or_default(),
        })
    }
}
