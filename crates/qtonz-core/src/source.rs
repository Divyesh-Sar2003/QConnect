//! Where a message came from, as shown to the user: the one place that turns a stored
//! conversation kind into a source. Lists, headers, search results and notifications
//! all use it, so a group message cannot be presented as a direct one in one place
//! and as a group message in another.

/// One person to one person.
pub const DIRECT: &str = "direct";
/// A group with a member list.
pub const GROUP: &str = "group";
/// A department channel: everyone the directory lists in one department.
pub const CHANNEL: &str = "channel";
/// A broadcast to one or more departments.
pub const DEPARTMENT: &str = "department";
/// A broadcast to the whole organization.
pub const EVERYONE: &str = "everyone";
/// A broadcast to chosen people.
pub const SELECTED: &str = "selected";
/// A kind this build does not know (written by a newer build). It is shown as
/// "Other" and never as a direct message.
pub const UNKNOWN: &str = "unknown";

/// The source for a stored conversation kind. Only `dm` is ever direct: anything
/// unrecognized is [`UNKNOWN`]. No conversation of a broadcast kind exists until the
/// broadcast modules are built.
pub fn of_kind(kind: &str) -> &'static str {
    match kind {
        "dm" => DIRECT,
        "group" => GROUP,
        "channel" => CHANNEL,
        "broadcast_dept" => DEPARTMENT,
        "broadcast_all" => EVERYONE,
        "broadcast_custom" => SELECTED,
        _ => UNKNOWN,
    }
}

/// Short label for a source, as on the badges.
pub fn label(source: &str) -> &'static str {
    match source {
        DIRECT => "Direct",
        GROUP => "Group",
        CHANNEL => "Channel",
        DEPARTMENT => "Department",
        EVERYONE => "Everyone",
        SELECTED => "Selected people",
        _ => "Other",
    }
}

/// Title of a desktop notification. `place` is the group name (or, later, the
/// department names); `mentioned` is true when this employee is mentioned.
pub fn notification_title(
    source: &str,
    sender: &str,
    place: Option<&str>,
    mentioned: bool,
) -> String {
    let place = place.map(str::trim).filter(|p| !p.is_empty());
    match (source, place) {
        (DIRECT, _) => format!("Direct message from {sender}"),
        (GROUP | CHANNEL, Some(g)) if mentioned => format!("{sender} mentioned you in {g}"),
        (GROUP | CHANNEL, Some(g)) => format!("New message in {g}"),
        (CHANNEL, None) if mentioned => format!("{sender} mentioned you in a department channel"),
        (CHANNEL, None) => "New message in a department channel".to_string(),
        (GROUP, None) if mentioned => format!("{sender} mentioned you in a group"),
        (GROUP, None) => "New group message".to_string(),
        (DEPARTMENT, Some(d)) => format!("New department broadcast to {d} from {sender}"),
        (DEPARTMENT, None) => format!("New department broadcast from {sender}"),
        (EVERYONE, _) => format!("New company broadcast from {sender}"),
        (SELECTED, _) => format!("New broadcast from {sender}"),
        _ => format!("New message from {sender}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_dm_is_direct() {
        assert_eq!(of_kind("dm"), DIRECT);
        assert_eq!(of_kind("group"), GROUP);
        assert_eq!(of_kind("channel"), CHANNEL);
        assert_eq!(label(CHANNEL), "Channel");
        assert_eq!(of_kind("broadcast_all"), EVERYONE);
        assert_eq!(of_kind("broadcast_dept"), DEPARTMENT);
        assert_eq!(of_kind("broadcast_custom"), SELECTED);
        for other in ["", "DM", "Group", "Channel", "direct", "dm "] {
            assert_eq!(of_kind(other), UNKNOWN, "{other:?}");
            assert_ne!(label(of_kind(other)), "Direct");
        }
    }

    #[test]
    fn notification_titles_name_the_source() {
        assert_eq!(
            notification_title(DIRECT, "Asha", None, false),
            "Direct message from Asha"
        );
        assert_eq!(
            notification_title(GROUP, "Asha", Some("Android Development"), false),
            "New message in Android Development"
        );
        assert_eq!(
            notification_title(GROUP, "Asha", Some("Design"), true),
            "Asha mentioned you in Design"
        );
        // A group whose name has not arrived is still announced as a group.
        assert_eq!(
            notification_title(GROUP, "Asha", Some("  "), false),
            "New group message"
        );
        assert_eq!(
            notification_title(EVERYONE, "Admin", None, false),
            "New company broadcast from Admin"
        );
        assert_eq!(
            notification_title(CHANNEL, "Asha", Some("Releases"), false),
            "New message in Releases"
        );
        for s in [GROUP, CHANNEL, DEPARTMENT, EVERYONE, SELECTED, UNKNOWN] {
            for place in [None, Some("X")] {
                for m in [false, true] {
                    assert!(!notification_title(s, "Asha", place, m).starts_with("Direct"));
                }
            }
        }
    }
}
