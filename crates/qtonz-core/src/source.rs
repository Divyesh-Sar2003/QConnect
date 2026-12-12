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
/// The employee's own Notes to Self: nobody else is in it.
pub const NOTES: &str = "notes";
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
        "notes" => NOTES,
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
        NOTES => "Notes",
        DEPARTMENT => "Department",
        EVERYONE => "Everyone",
        SELECTED => "Selected people",
        _ => "Other",
    }
}

/// What a notification about a message is filed under (`docs/11` §2): the kind of
/// conversation, unless the message is aimed at this employee (they are mentioned,
/// or it answers one of their messages) or is nothing but a file.
pub fn notification_category(
    source: &str,
    mentioned: bool,
    reply_to_me: bool,
    file_only: bool,
) -> &'static str {
    if mentioned {
        "mention"
    } else if reply_to_me {
        "reply"
    } else if file_only {
        "file"
    } else {
        match source {
            DIRECT => "direct",
            GROUP => "group",
            CHANNEL => "channel",
            DEPARTMENT | EVERYONE | SELECTED => "broadcast",
            _ => "direct",
        }
    }
}

/// The words on the popup for a category and the conversation it came from.
pub fn category_label(category: &str, source: &str) -> &'static str {
    match (category, source) {
        ("mention", _) => "Mention",
        ("reply", _) => "Reply",
        ("reaction", _) => "Reaction",
        ("file", _) => "File",
        (_, DIRECT) => "Direct message",
        (_, GROUP) => "Group message",
        (_, CHANNEL) => "Channel message",
        (_, DEPARTMENT) => "Department broadcast",
        (_, EVERYONE) => "Company broadcast",
        (_, SELECTED) => "Broadcast",
        _ => "Message",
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
        // One's own notes are a source of their own, never a direct conversation.
        assert_eq!(of_kind("notes"), NOTES);
        assert_eq!(label(NOTES), "Notes");
        assert_ne!(category_label("direct", NOTES), "Direct message");
        assert!(!notification_title(NOTES, "Asha", None, false).starts_with("Direct"));
        assert_eq!(of_kind("broadcast_all"), EVERYONE);
        assert_eq!(of_kind("broadcast_dept"), DEPARTMENT);
        assert_eq!(of_kind("broadcast_custom"), SELECTED);
        for other in ["", "DM", "Group", "Channel", "direct", "dm "] {
            assert_eq!(of_kind(other), UNKNOWN, "{other:?}");
            assert_ne!(label(of_kind(other)), "Direct");
        }
    }

    #[test]
    fn a_notification_is_filed_by_what_it_is_to_the_reader() {
        assert_eq!(notification_category(DIRECT, false, false, false), "direct");
        assert_eq!(notification_category(GROUP, false, false, false), "group");
        assert_eq!(
            notification_category(CHANNEL, false, false, false),
            "channel"
        );
        for s in [DEPARTMENT, EVERYONE, SELECTED] {
            assert_eq!(notification_category(s, false, false, false), "broadcast");
        }
        // Aimed at the reader: that is the news, wherever it was written.
        assert_eq!(notification_category(GROUP, true, true, true), "mention");
        assert_eq!(notification_category(GROUP, false, true, true), "reply");
        assert_eq!(notification_category(DIRECT, false, false, true), "file");
        assert_eq!(category_label("group", GROUP), "Group message");
        assert_eq!(category_label("channel", CHANNEL), "Channel message");
        assert_eq!(category_label("direct", DIRECT), "Direct message");
        assert_eq!(category_label("broadcast", EVERYONE), "Company broadcast");
        assert_eq!(category_label("reply", GROUP), "Reply");
        // Never a direct message by accident.
        assert_ne!(category_label("group", UNKNOWN), "Direct message");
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
