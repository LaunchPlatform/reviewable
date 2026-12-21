//! Tokenize only the part before the first colon. A label can itself include
//! arrows, JSON, URLs, or more colons.
use super::{Activation, Arrow, Central, Event, Head, Parser, Pending, label};
use regex::Regex;
use std::sync::LazyLock;

static SIGNAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)<<--?>>|--?(?:>>?|x|\)|\|[\\/]|\\\\|//)|(?:[\\/]\||//|\\\\)--?")
        .expect("sequence arrow pattern")
});

pub(super) fn is_signal(text: &str) -> bool {
    SIGNAL.is_match(text)
}

impl<'a> Parser<'a> {
    pub(super) fn message(&mut self, statement: &'a str) -> Option<()> {
        let (actors, text) = statement.split_once(':')?;
        let op = SIGNAL.find(actors)?;
        let left = actors[..op.start()].trim_end();
        let right = actors[op.end()..].trim_start();
        let start = left.strip_suffix("()");
        let end = right.strip_prefix("()");
        let sender = start.unwrap_or(left).trim();
        let from = self.participant(sender)?;
        let (change, receiver) = if right.starts_with(['+', '-']) {
            if start.is_some() {
                return None;
            }
            (Some(right.starts_with('+')), &right[1..])
        } else {
            (None, end.unwrap_or(right))
        };
        let to = self.participant(receiver)?;
        let (mut arrow, reverse) = arrow(op.as_str())?;
        // Reverse only the visual path. Declarations, activations and
        // lifecycle directives always refer to the lexical endpoints.
        let (visual_from, visual_to, at_start, at_end) = if reverse {
            (to, from, end.is_some(), start.is_some())
        } else {
            (from, to, start.is_some(), end.is_some())
        };
        arrow.central = match (at_start, at_end) {
            (true, true) => Central::Both,
            (true, false) => Central::Start,
            (false, true) => Central::End,
            (false, false) => Central::None,
        };
        self.model.events.push(Event::Message {
            from: visual_from,
            to: visual_to,
            label: label(text)?,
            arrow,
            number: self.numbers.next(),
        });
        if let Some(activate) = change {
            let action = if activate {
                Activation::Start(receiver.trim())
            } else {
                Activation::End(sender)
            };
            self.activations.push((self.model.events.len(), action));
        }
        match self.pending.take() {
            Some(Pending::Create(i)) if i != to || from == to => return None,
            Some(Pending::Destroy(id)) => {
                let &i = self.ids.get(id)?;
                if i != from && i != to {
                    return None;
                }
                self.destroyed[i] = true;
                self.model.events.push(Event::Destroy(i));
            }
            _ => {}
        }
        Some(())
    }
}

fn arrow(op: &str) -> Option<(Arrow, bool)> {
    let reverse = op.ends_with('-');
    let head = match op.trim_matches('-') {
        ">" => Head::None,
        ">>" | "<<->>" | "<<-->>" => Head::Filled,
        "x" | "X" => Head::Cross,
        ")" => Head::Open,
        r"|\" | "/|" => Head::Top,
        "|/" | r"\|" => Head::Bottom,
        r"\\" if reverse => Head::BottomStick,
        r"\\" => Head::TopStick,
        "//" if reverse => Head::TopStick,
        "//" => Head::BottomStick,
        _ => return None,
    };
    Some((
        Arrow {
            dashed: op.contains("--"),
            bidirectional: op.starts_with("<<"),
            head,
            central: Central::None,
        },
        reverse,
    ))
}

// Mermaid increments by up to two decimal places, even when numbers are
// temporarily hidden. Store hundredths rather than accumulating floats.
pub(super) struct Numbers {
    pub(super) configured: bool,
    visible: bool,
    current: u64,
    step: u64,
}

impl Default for Numbers {
    fn default() -> Self {
        Self {
            configured: false,
            visible: false,
            current: 100,
            step: 100,
        }
    }
}

impl Numbers {
    pub(super) fn configure(&mut self, rest: &str) -> Option<()> {
        let mut args = rest.split_whitespace();
        self.visible = !rest.eq_ignore_ascii_case("off");
        if self.visible
            && let Some(start) = args.next()
        {
            // Mermaid treats zero as an omitted start or step.
            let current = hundredths(start)?;
            let step = hundredths(args.next().unwrap_or("1"))?;
            if current != 0 {
                self.current = current;
            }
            if step != 0 {
                self.step = step;
            }
            if args.next().is_some() {
                return None;
            }
        }
        Some(())
    }

    fn next(&mut self) -> Option<String> {
        let n = self.current;
        // Both operands start at most u32::MAX * 100 + 99, for at most 512 events.
        self.current += self.step;
        (self.configured || self.visible).then(|| {
            if n.is_multiple_of(100) {
                return (n / 100).to_string();
            }
            format!("{}.{:02}", n / 100, n % 100)
                .trim_end_matches('0')
                .to_owned()
        })
    }
}

fn hundredths(text: &str) -> Option<u64> {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, "0"));
    if fraction.len() > 2
        || fraction.is_empty()
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let integer = if whole.is_empty() {
        0
    } else {
        whole.parse::<u32>().ok()?
    };
    let decimals = fraction.parse::<u64>().ok()?;
    Some(
        u64::from(integer) * 100
            + if fraction.len() == 1 {
                decimals * 10
            } else {
                decimals
            },
    )
}
