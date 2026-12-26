//! How the debugger's values, threads and lines read, the same in both adapters: what the gem sends, without what
//! nobody reads (object addresses, runs of spaces, a path where a name will do).

use lenz_content::theme::{mix, readable, Palette};

/// The ground of the line the program is stopped on: the theme's accent, the colour of the arrow beside it.
pub fn execution_ground(p: &Palette) -> u32 { mix(p.bg, p.accent, 0.18) }

/// The ground of a line with a breakpoint, quiet: the mark beside it says it.
pub fn breakpoint_ground(p: &Palette) -> u32 { mix(p.bg, p.error, 0.08) }

/// The colour of the values shown after a line: between the dim text and the accent, read on both grounds.
pub fn inline_value_color(p: &Palette) -> u32 {
    let ground = execution_ground(p);
    readable(mix(p.ink(ground).secondary, p.accent, 0.35), ground, p.fg, 4.5)
}

/// `value` on one line as it is read: a run of blanks is one space, and an object's address goes
/// (`#<Order:0x00007f15 @id=1>` reads `#<Order @id=1>`). Copy Value still copies the whole value.
pub fn plain_value(value: &str) -> String { plain_start(value, usize::MAX) }

/// The start of [`plain_value`], at most `max` characters: a row reads no more of a long value than it shows.
fn plain_start(value: &str, max: usize) -> String {
    let mut out = String::with_capacity(value.len().min(256));
    let mut rest = value;
    let mut chars = rest.chars();
    let mut count = 0;
    while let Some(c) = chars.next().filter(|_| count < max) {
        if c.is_whitespace() {
            out.push(' ');
            count += 1;
            rest = rest.trim_start();
            chars = rest.chars();
            continue;
        }
        if let Some(address) = rest.strip_prefix(":0x") {
            let after = address.trim_start_matches(|c: char| c.is_ascii_hexdigit());
            // An address of a pointer's length, not a symbol or a hash's `a:0x1f`.
            if address.len() - after.len() >= 8 { rest = after; chars = rest.chars(); continue }
        }
        out.push(c);
        count += 1;
        rest = chars.as_str();
    }
    out
}

/// [`plain_value`] in at most `max` characters; one that is cut says so before its closing mark (`["a", "b…]`).
pub fn brief_value(value: &str, max: usize) -> String {
    let plain = plain_start(value, max.saturating_add(1));
    if plain.chars().count() <= max { return plain }
    let close = match plain.chars().next() { Some('"') => "\"", Some('[') => "]", Some('{') => "}", Some('#') if plain.starts_with("#<") => ">", _ => "" };
    let kept: String = plain.chars().take(max.saturating_sub(1 + close.len())).collect();
    format!("{}…{close}", kept.trim_end())
}

/// The type to show before a value, where the value does not say it: not `{Integer} 12`, `{Array} [1]` or
/// `{Order} #<Order …>`.
pub fn shown_type<'a>(kind: Option<&'a str>, value: &str) -> Option<&'a str> {
    let kind = kind.filter(|k| !k.is_empty() && *k != "error")?;
    let said = match kind {
        "NilClass" | "TrueClass" | "FalseClass" | "Integer" | "Float" | "String" | "Symbol" => true,
        "Array" => value.starts_with('['),
        "Hash" => value.starts_with('{'),
        _ => value.strip_prefix("#<").and_then(|v| v.strip_prefix(kind)).is_some_and(|v| !v.starts_with(|c: char| c.is_alphanumeric() || c == '_')),
    };
    (!said).then_some(kind)
}

/// Whether `value` is a number and nothing else: a time (`2026-10-04 12:00:00`) or a duration (`5 minutes`) is an object.
pub(super) fn is_number(value: &str) -> bool { value.parse::<f64>().is_ok() }

/// The colour the editor gives a literal like `value`, or none (an object, a list).
pub fn value_color(value: &str, p: &Palette) -> Option<u32> {
    match value {
        "nil" | "true" | "false" => Some(p.syntax.keyword),
        _ if value.starts_with(['"', ':']) => Some(p.syntax.string),
        _ if is_number(value) => Some(p.syntax.number),
        _ => None,
    }
}

/// A thread's name as it reads: the gem names one without a name by its place (`#1 /srv/shop/bin/shop.rb:8:in
/// '<main>'`), of which the main thread reads `#1 main` and another `#3 worker.rb:12`.
pub fn thread_label(name: &str) -> String {
    let (number, place) = match name.split_once(' ') { Some((n, rest)) if n.starts_with('#') => (Some(n), rest), _ => (None, name) };
    if !place.starts_with('/') { return name.to_owned() }
    let place = if place.contains("<main>") { "main" } else {
        let file = place.rsplit('/').find(|part| part.contains(':')).unwrap_or(place);
        file.split(":in ").next().unwrap_or(file)
    };
    match number { Some(n) => format!("{n} {place}"), None => place.to_owned() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_read_on_one_line_without_addresses_and_say_when_they_are_cut() {
        assert_eq!(plain_value("#<Order:0x00007f154aca7bd0 @id=1,\n  @book=#<Book:0x00007f154aca7b08>>"), "#<Order @id=1, @book=#<Book>>");
        assert_eq!(plain_value("{a: :b, c:0x1f}"), "{a: :b, c:0x1f}", "a short number is no address");
        assert_eq!(brief_value("[\"The Little Schemer      2\"]", 40), "[\"The Little Schemer 2\"]");
        assert_eq!(brief_value("\"abcdefghij\"", 8), "\"abcde…\"");
        assert_eq!(brief_value("[1, 2, 3, 4]", 8), "[1, 2,…]");
        assert_eq!(brief_value("#<Order:0x00007f154aca7bd0 @id=1, @lines=[]>", 14), "#<Order @id=…>");
        assert_eq!(plain_start(&"ab  ".repeat(100_000), 6), "ab ab ", "a long value is read no further than it shows");
        assert_eq!((brief_value("", 5), brief_value("été été", 5)), (String::new(), "été…".to_owned()));
    }

    #[test]
    fn a_type_shows_only_where_the_value_does_not_say_it() {
        for (kind, value) in [("Integer", "12"), ("NilClass", "nil"), ("Array", "[1]"), ("Hash", "{}"), ("Order", "#<Order:0x00007f154aca7bd0>"), ("error", "NameError")] {
            assert_eq!(shown_type(Some(kind), value), None, "{kind} {value}");
        }
        assert_eq!(shown_type(Some("Order"), "#<OrderLine>"), Some("Order"), "another class's name");
        assert_eq!(shown_type(Some("Time"), "2026-10-04 12:00:00"), Some("Time"));
        assert_eq!(shown_type(None, "1"), None);
    }

    #[test]
    fn a_number_is_only_a_number() {
        for value in ["12", "-3", "24.720000000000002", "1.0e+20", "Infinity"] { assert!(is_number(value), "{value}"); }
        for value in ["2026-10-04 12:00:00 +0200", "5 minutes", "(1/2)", "", "\"12\"", "nil"] { assert!(!is_number(value), "{value}"); }
    }

    #[test]
    fn threads_are_named_by_what_they_are() {
        assert_eq!(thread_label("#1 /srv/shop/bin/shop.rb:8:in '<main>'"), "#1 main");
        assert_eq!(thread_label("#3 /srv/shop/lib/worker.rb:12:in 'Shop#run'"), "#3 worker.rb:12");
        assert_eq!((thread_label("#4 mailer"), thread_label("main")), ("#4 mailer".into(), "main".into()));
    }

    #[test]
    fn the_stopped_line_and_its_values_read_in_every_theme() {
        for entry in lenz_content::theme::builtin_entries() {
            let p = &entry.palette;
            // As far as the theme's own text reads on its own ground.
            let own = lenz_content::theme::contrast(p.fg, p.bg);
            for (what, color, least) in [("text", p.fg, (own * 0.7).min(4.5)), ("values", inline_value_color(p), (own * 0.7).min(4.0))] {
                for ground in [execution_ground(p), breakpoint_ground(p), p.bg] {
                    let c = lenz_content::theme::contrast(color, ground);
                    assert!(c >= least, "{}: {what} {c:.1}", entry.label);
                }
            }
            let c = lenz_content::theme::contrast(execution_ground(p), p.bg);
            assert!(c >= 1.1, "{}: the stopped line shows, {c:.2}", entry.label);
        }
    }
}
