//! Text the owner reads and acts on shows in full (REQ-SEC-007): a character
//! that draws nothing, or turns the reading direction, is refused when a text
//! is posted and shown as its code when it is already stored.

use std::borrow::Cow;

/// Draws nothing or changes how the text around it is drawn. Line breaks and
/// tabs are not in here; [`first_hidden`] decides on control characters.
pub fn hidden(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{34f}' | '\u{600}'..='\u{605}' | '\u{61c}' | '\u{6dd}' | '\u{70f}'
        | '\u{890}'..='\u{891}' | '\u{8e2}' | '\u{115f}'..='\u{1160}'
        | '\u{17b4}'..='\u{17b5}' | '\u{180b}'..='\u{180f}'
        | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}'
        | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}'
        | '\u{fff0}'..='\u{fffc}' | '\u{16fe4}' | '\u{110bd}' | '\u{110cd}'
        | '\u{13430}'..='\u{1345f}' | '\u{1bca0}'..='\u{1bca3}'
        | '\u{1d159}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
}

/// The characters an emoji is built on.
fn emoji(c: char) -> bool {
    matches!(c,
        '\u{a9}' | '\u{ae}' | '\u{203c}' | '\u{2049}' | '\u{2122}' | '\u{2139}'
        | '\u{2194}'..='\u{21aa}' | '\u{231a}'..='\u{23ff}' | '\u{24c2}'
        | '\u{25aa}'..='\u{25fe}' | '\u{2600}'..='\u{27bf}' | '\u{2934}'..='\u{2935}'
        | '\u{2b05}'..='\u{2b55}' | '\u{3030}' | '\u{303d}' | '\u{3297}' | '\u{3299}'
        | '\u{1f000}'..='\u{1faff}')
}

/// A letter or mark of a script whose spelling uses the joiners: the Arabic
/// blocks (Persian, Urdu) and the Indic ones.
fn arabic(c: char) -> bool {
    !hidden(c) && matches!(c, '\u{620}'..='\u{6ff}' | '\u{750}'..='\u{77f}' | '\u{8a0}'..='\u{8ff}')
}

fn indic(c: char) -> bool {
    matches!(c, '\u{900}'..='\u{dff}')
}

/// The sign that joins two Indic consonants.
fn virama(c: char) -> bool {
    matches!(
        c,
        '\u{94d}'
            | '\u{9cd}'
            | '\u{a4d}'
            | '\u{acd}'
            | '\u{b4d}'
            | '\u{bcd}'
            | '\u{c4d}'
            | '\u{ccd}'
            | '\u{d4d}'
            | '\u{dca}'
    )
}

/// Each character with whether it must be refused or shown as its code. What
/// joins an emoji or spells a word passes, one at a time and only in its
/// place; line breaks and tabs pass, other control characters do not.
fn marked(s: &str) -> impl Iterator<Item = (char, bool)> + '_ {
    let mut before = ' ';
    let mut joined = false;
    let mut rest = s.chars().peekable();
    std::iter::from_fn(move || {
        let c = rest.next()?;
        let next = rest.peek().copied().unwrap_or(' ');
        let key = before.is_ascii_digit() || before == '#' || before == '*';
        let ok = match c {
            '\u{fe0e}' | '\u{fe0f}' => emoji(before) || (key && next == '\u{20e3}'),
            '\u{200d}' => {
                (emoji(next) && (emoji(before) || (joined && before == '\u{fe0f}')))
                    || (virama(before) && indic(next))
            }
            '\u{200c}' => {
                (arabic(next) && (arabic(before) || before.is_ascii_alphanumeric()))
                    || (indic(before) && indic(next))
            }
            '\n' | '\r' | '\t' => true,
            _ => !hidden(c) && !c.is_control(),
        };
        joined = ok;
        before = c;
        Some((c, !ok))
    })
}

/// The first character of a text that would not show.
pub fn first_hidden(s: &str) -> Option<char> {
    marked(s).find(|(_, bad)| *bad).map(|(c, _)| c)
}

/// The same for a command the owner copies: no exception for emoji, and no
/// space but the plain one.
pub fn first_hidden_in_command(s: &str) -> Option<char> {
    s.chars().find(|c| hidden_in_command(*c))
}

fn hidden_in_command(c: char) -> bool {
    hidden(c) || c.is_control() || (c.is_whitespace() && c != ' ')
}

/// `U+202E`, for a refusal or in place of the character.
pub fn code(c: char) -> String {
    format!("U+{:04X}", c as u32)
}

/// The text with each such character as `[U+202E]`.
pub fn shown(s: &str) -> Cow<'_, str> {
    if first_hidden(s).is_none() {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len() + 16);
    for (c, bad) in marked(s) {
        if bad {
            out.push_str(&format!("[{}]", code(c)));
        } else {
            out.push(c);
        }
    }
    Cow::Owned(out)
}

/// [`shown`] by the rule for commands. A copied command then carries the code
/// and fails visibly.
pub fn shown_command(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if hidden_in_command(c) {
            out.push_str(&format!("[{}]", code(c)));
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // rivet: verifies REQ-SEC-007
    #[test]
    fn what_does_not_show_is_found_and_named_and_ordinary_text_passes() {
        for c in [
            '\u{202e}',
            '\u{2066}',
            '\u{200b}',
            '\u{200d}',
            '\u{e0041}',
            '\u{fe0f}',
            '\u{ad}',
            '\u{feff}',
            '\u{3164}',
            '\u{61c}',
        ] {
            let s = format!("gh pr merge 1{c} --squash");
            assert_eq!(first_hidden(&s), Some(c), "{c:?}");
            assert_eq!(first_hidden_in_command(&s), Some(c), "{c:?}");
            assert_eq!(shown(&s), format!("gh pr merge 1[{}] --squash", code(c)));
            assert_eq!(shown_command(&s), shown(&s));
        }
        for s in [
            "Grüße, ∀x → y, 日本語, שלום, مرحبا",
            "⚠️ ❤️‍🔥 👩‍💻 👍🏽 1️⃣",
            "two\nlines\tand a tab\r\n",
            "ℹ️ Ⓜ️ 🅰️ 🅱️ 🅾️ 🅿️ ✔︎ 🇩🇪 👨‍👩‍👧 🏳️‍🌈 🤷🏽‍♀️",
            "می\u{200c}خواهم API\u{200c}ها",
            "ශ\u{dca}\u{200d}රී, क\u{94d}\u{200d}ष, क\u{94d}\u{200c}ष",
        ] {
            assert_eq!(first_hidden(s), None, "{s}");
            assert_eq!(shown(s), s);
        }
        // only in their place: not behind a space, a mark or a Latin letter
        for s in [
            "a\u{200a}\u{fe0f}",
            "a\u{a0}\u{200d}\u{a0}",
            "e\u{301}\u{fe0f}",
            "a\u{200c}b",
            "می\u{200c}",
            "می\u{200c}\u{200c}خ",
        ] {
            assert!(first_hidden(s).is_some(), "{s:?}");
        }
        assert_eq!(shown("a\u{8}b\u{9b}"), "a[U+0008]b[U+009B]");
        // a row of joining parts is not an emoji
        assert!(first_hidden("⚠\u{fe0f}\u{fe0e}\u{fe0f}").is_some());
        assert!(first_hidden("⚠\u{fe0f}\u{200d}").is_some());
        assert_eq!(first_hidden("a\u{1b}[2J"), Some('\u{1b}'));
        // a command takes none of them, and no space that only looks like one
        for s in ["echo ⚠\u{fe0f}", "rm\u{a0}x", "a\tb", "a\nb"] {
            assert!(first_hidden_in_command(s).is_some(), "{s:?}");
        }
        assert_eq!(shown_command("rm\u{a0}x"), "rm[U+00A0]x");
        assert_eq!(first_hidden_in_command("git push origin fix/größe"), None);
    }
}
