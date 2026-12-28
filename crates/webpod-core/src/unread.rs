//! Unread counts from page titles, the convention most web apps follow:
//! `(3) WhatsApp`, `(12) Instagram`, `Inbox (4) - mail`, `(99+) Chat`.

/// The first parenthesised number in `title`, or 0.
pub fn from_title(title: &str) -> u32 {
    let mut rest = title;
    while let Some(open) = rest.find('(') {
        let inner = &rest[open + 1..];
        let digits: String = inner.chars().take_while(|c| c.is_ascii_digit()).collect();
        let after = inner[digits.len()..].trim_start_matches('+');
        if !digits.is_empty() && after.starts_with(')') {
            return digits.parse().unwrap_or(u32::MAX);
        }
        rest = inner;
    }
    0
}

/// Dock/sidebar badge text for a count; empty means no badge.
pub fn badge(count: u32) -> String {
    match count {
        0 => String::new(),
        1..=999 => count.to_string(),
        _ => "999+".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles() {
        assert_eq!(from_title("(3) WhatsApp"), 3);
        assert_eq!(from_title("(12) Instagram"), 12);
        assert_eq!(from_title("Inbox (4) - me@example.com"), 4);
        assert_eq!(from_title("(99+) Chat"), 99);
        assert_eq!(from_title("WhatsApp"), 0);
        assert_eq!(from_title("Notes (draft) (2)"), 2);
        assert_eq!(from_title("f(x) = (a)"), 0);
        assert_eq!(from_title("(3"), 0);
        assert_eq!(from_title(""), 0);
    }

    #[test]
    fn badges() {
        assert_eq!(badge(0), "");
        assert_eq!(badge(7), "7");
        assert_eq!(badge(5000), "999+");
    }
}
