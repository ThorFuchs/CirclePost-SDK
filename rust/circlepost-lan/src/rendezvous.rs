//! Which devices a carrier connects: those that announce the same tag. A tag
//! is public; it carries no label, key or Circle content.

use std::collections::BTreeSet;

use circlepost_core::encoding::base64url;
use sha2::{Digest, Sha256};

/// Characters of a tag.
pub const TAG_LENGTH: usize = 12;

/// The tag of one formation.
pub fn tag_of_formation(formation_id: &str) -> String {
    tag("circle-chat/rendezvous/1", formation_id)
}

/// The tag of a code (CP-PC-001): before the code run the invitee knows only
/// the code's nameplate. The password part never goes into a tag.
pub fn tag_of_nameplate(nameplate: &str) -> String {
    tag("circle-chat/rendezvous/code/1", nameplate)
}

fn tag(domain: &str, value: &str) -> String {
    let mut text = base64url::encode(&Sha256::digest([domain.as_bytes(), &[0], value.as_bytes()].concat()));
    text.truncate(TAG_LENGTH);
    text
}

/// The announced value of these tags.
pub(crate) fn announce(tags: &BTreeSet<String>) -> String {
    tags.iter().map(String::as_str).collect::<Vec<_>>().join(",")
}

/// Whether an announced value has one of these tags.
pub(crate) fn matches(announced: &str, tags: &BTreeSet<String>) -> bool {
    announced.split(',').any(|tag| tags.contains(tag))
}

/// Whether to connect to a device with this announced value. Without a value
/// nobody knows its tags yet: mDNS does not send a record again within a
/// second, so a device that has just started may miss it, and the crate
/// `mdns-sd` does not ask for it. The hello has the tags too and decides.
pub(crate) fn may_match(announced: &str, tags: &BTreeSet<String>) -> bool {
    announced.is_empty() || matches(announced, tags)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_are_those_of_the_apps() {
        // The vector of ChatFormatsTest.kt.
        assert_eq!(tag_of_formation("AAAAAAAAAAAAAAAAAAAAAA"), "DALB3gpdyhT0");
        assert_ne!(tag_of_nameplate("AAAAAAAAAAAAAAAAAAAAAA"), "DALB3gpdyhT0");
        assert_eq!(tag_of_nameplate("123").len(), TAG_LENGTH);
    }

    #[test]
    fn announced_tags_match_only_their_attempt() {
        let set = |tags: &[&str]| tags.iter().map(|t| t.to_string()).collect::<BTreeSet<_>>();
        assert_eq!(announce(&set(&["b", "a"])), "a,b");
        assert!(matches("a,b", &set(&["b"])));
        assert!(!matches("a", &set(&["b"])));
        assert!(!matches("", &set(&["b"])));
        assert!(may_match("", &set(&["b"])));
        assert!(may_match("a,b", &set(&["b"])));
        assert!(!may_match("a", &set(&["b"])));
    }
}
