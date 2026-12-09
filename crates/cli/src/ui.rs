//! Terminal behaviour every command shares: whether to use colour, how a table is sized
//! when stdout is not a terminal, the "… and N more" line, and what a closed pipe does
//! (`yardmaster config | head` must end quietly, not panic).

use std::ffi::OsStr;
use std::io::IsTerminal;

use comfy_table::{presets::UTF8_FULL_CONDENSED, Cell, Color, ContentArrangement, Table};

/// What a coloured word means. Colour is added only where `color_enabled` says so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    /// Failed, high confidence credential.
    Bad,
    /// Warning, refused, medium confidence.
    Warn,
    /// Emphasis.
    Bold,
}

impl Tone {
    fn code(self) -> &'static str {
        match self {
            Self::Bad => "\u{1b}[31m",
            Self::Warn => "\u{1b}[33m",
            Self::Bold => "\u{1b}[1m",
        }
    }

    fn color(self) -> Option<Color> {
        match self {
            Self::Bad => Some(Color::Red),
            Self::Warn => Some(Color::Yellow),
            Self::Bold => None,
        }
    }
}

const RESET: &str = "\u{1b}[0m";

/// Colour is used only when stdout is a terminal and `NO_COLOR` is unset or empty
/// (<https://no-color.org>). The one place this is decided.
pub(crate) fn color_enabled() -> bool {
    color_policy(
        std::io::stdout().is_terminal(),
        std::env::var_os("NO_COLOR").as_deref(),
    )
}

fn color_policy(is_terminal: bool, no_color: Option<&OsStr>) -> bool {
    is_terminal && no_color.is_none_or(OsStr::is_empty)
}

/// `text` in the tone's colour on a terminal that wants colour, else unchanged.
pub(crate) fn paint(tone: Tone, text: &str) -> String {
    if color_enabled() {
        format!("{}{text}{RESET}", tone.code())
    } else {
        text.to_owned()
    }
}

/// A table cell in the tone's colour when colour is on (the table library only emits
/// the escape codes on a terminal, and never for a cell left uncoloured).
pub(crate) fn cell(text: &str, tone: Option<Tone>) -> Cell {
    let cell = Cell::new(text);
    match tone.and_then(Tone::color) {
        Some(color) if color_enabled() => cell.fg(color),
        _ => cell,
    }
}

/// An empty table in the house style. On a terminal the library measures the window;
/// when stdout is a pipe or a file it does not, so `COLUMNS` (when set) is the width.
pub(crate) fn table() -> Table {
    let mut table = Table::new();
    table
        .load_style(UTF8_FULL_CONDENSED)
        .set_content_arrangement(ContentArrangement::Dynamic);
    let columns = std::env::var("COLUMNS").ok();
    if let Some(width) = fixed_width(std::io::stdout().is_terminal(), columns.as_deref()) {
        table.set_width(width);
    }
    table
}

fn fixed_width(is_terminal: bool, columns: Option<&str>) -> Option<u16> {
    if is_terminal {
        return None;
    }
    columns?.trim().parse().ok().filter(|w| *w > 0)
}

/// `… and 3 more`, `… and 3 more lines`, with ` (hint)` after it when there is one.
/// Every "the rest is not shown" line uses this wording.
pub(crate) fn more(count: usize, noun: &str, hint: &str) -> String {
    let mut out = format!("… and {count} more");
    if !noun.is_empty() {
        out.push(' ');
        out.push_str(noun);
    }
    if !hint.is_empty() {
        out.push_str(" (");
        out.push_str(hint);
        out.push(')');
    }
    out
}

/// The panic message `print!`/`println!` raise when the reader of a pipe has gone.
pub(crate) fn is_broken_pipe_panic(message: &str) -> bool {
    message.contains("failed printing to std")
        && (message.contains("Broken pipe") || message.contains("pipe is being closed"))
}

/// Whether an error is, or wraps, an I/O error for a closed pipe.
pub(crate) fn is_broken_pipe(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|e| e.kind() == std::io::ErrorKind::BrokenPipe)
    })
}

/// Make a closed pipe end the program quietly with exit code 0, as `head` expects.
/// Rust ignores SIGPIPE (resetting it needs `unsafe`, forbidden here), so a write to a
/// closed pipe is an error, and `println!` turns it into a panic: this hook recognises
/// that one panic and exits instead of printing a backtrace. Every other panic still
/// reaches the default hook.
pub(crate) fn exit_quietly_on_closed_pipe() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = info.payload();
        let message = payload
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str));
        if message.is_some_and(is_broken_pipe_panic) {
            std::process::exit(0);
        }
        default(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colour_needs_a_terminal_and_no_no_color() {
        assert!(color_policy(true, None));
        assert!(color_policy(true, Some(OsStr::new(""))));
        assert!(!color_policy(true, Some(OsStr::new("1"))));
        assert!(!color_policy(false, None));
    }

    #[test]
    fn columns_size_a_table_only_off_a_terminal() {
        assert_eq!(fixed_width(false, Some("80")), Some(80));
        assert_eq!(fixed_width(false, Some(" 120 ")), Some(120));
        assert_eq!(fixed_width(false, Some("0")), None);
        assert_eq!(fixed_width(false, Some("wide")), None);
        assert_eq!(fixed_width(false, None), None);
        assert_eq!(fixed_width(true, Some("80")), None);
    }

    #[test]
    fn a_table_off_a_terminal_wraps_at_columns() {
        let mut t = Table::new();
        t.load_style(UTF8_FULL_CONDENSED)
            .set_content_arrangement(ContentArrangement::Dynamic)
            .set_width(40)
            .force_no_tty();
        t.set_header(["A", "B"]);
        t.add_row(["short", &"word ".repeat(30)]);
        assert!(t.to_string().lines().all(|l| l.chars().count() <= 40));
    }

    #[test]
    fn the_rest_line_has_one_wording() {
        assert_eq!(more(3, "", ""), "… and 3 more");
        assert_eq!(
            more(5, "lines", "full text with --json"),
            "… and 5 more lines (full text with --json)"
        );
        assert_eq!(
            more(2, "", "--all shows every one"),
            "… and 2 more (--all shows every one)"
        );
    }

    #[test]
    fn recognises_the_closed_pipe_panic_and_error() {
        assert!(is_broken_pipe_panic(
            "failed printing to stdout: Broken pipe (os error 32)"
        ));
        assert!(!is_broken_pipe_panic("index out of bounds"));
        assert!(!is_broken_pipe_panic(
            "failed printing to stdout: disk full"
        ));
        let pipe = anyhow::Error::new(std::io::Error::from(std::io::ErrorKind::BrokenPipe))
            .context("writing");
        assert!(is_broken_pipe(&pipe));
        assert!(!is_broken_pipe(&anyhow::anyhow!("something else")));
    }
}
