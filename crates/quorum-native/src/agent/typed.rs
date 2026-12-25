//! What stands in the line of a running program that has not been sent yet.
//! Several requests can bring one line, and the program reads all of it, so
//! the whole line is what somebody has to judge.
use crate::terminal::{typed, types};
use std::collections::HashMap;

/// The end of a line, and the keys that give it up.
const ENDS: [char; 4] = ['\r', '\n', '\u{3}', '\u{4}'];

/// The open line of each program, by the conversation that types into it.
#[derive(Default)]
pub(super) struct Lines(HashMap<(String, u64), String>);

impl Lines {
    /// The same request for the whole line, if the text joins one.
    pub(super) fn whole(&self, thread: &str, command: &str) -> Option<String> {
        let (program, text) = typed(command)?;
        let line = self.0.get(&(thread.to_owned(), program))?;
        // A key by itself is a key, whatever stands in the line.
        let key = text.starts_with(char::is_control) && !text.starts_with(['\r', '\n']);
        (!key).then(|| types(program, &format!("{line}{text}")))
    }

    /// The program gets the text of this request.
    pub(super) fn note(&mut self, thread: &str, command: &str) {
        let Some((program, text)) = typed(command) else {
            return;
        };
        let place = (thread.to_owned(), program);
        let line = self.0.remove(&place).unwrap_or_default() + &text;
        let line = line.rsplit(ENDS).next().unwrap_or_default();
        if !line.is_empty() {
            self.0.insert(place, line.to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_joins_what_stands_in_the_line_already() {
        for (before, text, whole) in [
            (vec!["r"], "m -rf dist\n", Some("rm -rf dist\n")),
            (vec!["r", "m", " "], "x\r", Some("rm x\r")),
            (vec!["ls\nr"], "m 'a b'\n", Some("rm 'a b'\n")),
            (vec!["y"], "\n", Some("y\n")),
            // Nobody can tell what such a key makes of the line.
            (vec!["rx", "\u{7f}"], "m a\n", Some("rx\u{7f}m a\n")),
            (vec!["y\n"], "m x\n", None),
            (vec!["y\r"], "m x\n", None),
            (vec!["r", "\u{3}"], "m x\n", None),
            (vec!["r"], "\u{3}", None),
            (vec![], "y\n", None),
        ] {
            let mut lines = Lines::default();
            for text in before {
                lines.note("t1", &types(5, text));
            }
            let request = types(5, text);
            let expected = whole.map(|text| types(5, text));
            assert_eq!(lines.whole("t1", &request), expected, "{text:?}");
            // Each program has a line of its own.
            assert_eq!(lines.whole("t2", &request), None);
            assert_eq!(lines.whole("t1", &types(6, text)), None);
        }
    }
}
