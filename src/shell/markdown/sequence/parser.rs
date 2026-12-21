//! All-or-nothing sequence grammar. A message refers to lifelines by first
//! appearance, even when a later declaration supplies a display name.
use egui::Color32;

#[cfg(test)]
mod tests;

#[derive(Debug)]
pub(crate) struct Model {
    pub(crate) participants: Vec<Participant>,
    pub(crate) groups: Vec<Group>,
    pub(crate) events: Vec<Event>,
    pub(crate) title: String,
    pub(crate) mirror: bool,
    pub(crate) wrap: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Label {
    pub(crate) text: String,
    pub(crate) wrap: Option<bool>,
}

impl std::ops::Deref for Label {
    type Target = str;

    fn deref(&self) -> &str {
        &self.text
    }
}

#[derive(Debug)]
pub(crate) struct Participant {
    pub(crate) label: Label,
    pub(crate) kind: Kind,
    pub(crate) links: Vec<(String, String)>,
}

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub(crate) enum Kind {
    Participant,
    Actor,
    Boundary,
    Control,
    Entity,
    Database,
    Collections,
    Queue,
}

#[derive(Debug)]
pub(crate) struct Group {
    pub(crate) first: usize,
    pub(crate) last: usize,
    pub(crate) label: Label,
    pub(crate) color: Option<Color32>,
}

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub(crate) enum Frame {
    Loop,
    Alt,
    Opt,
    Par,
    Critical,
    Break,
    Rect,
}

impl Frame {
    pub(crate) fn keyword(self) -> &'static str {
        match self {
            Self::Loop => "loop",
            Self::Alt => "alt",
            Self::Opt => "opt",
            Self::Par => "par",
            Self::Critical => "critical",
            Self::Break => "break",
            Self::Rect => "rect",
        }
    }
}

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub(crate) enum Side {
    Left,
    Right,
    Over,
}

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub(crate) struct Arrow {
    pub(crate) dashed: bool,
    pub(crate) bidirectional: bool,
    pub(crate) head: Head,
    pub(crate) central: Central,
}

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub(crate) enum Head {
    None,
    Filled,
    Cross,
    Open,
    Top,
    Bottom,
    TopStick,
    BottomStick,
}

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub(crate) enum Central {
    None,
    Start,
    End,
    Both,
}

#[derive(Debug)]
pub(crate) enum Event {
    Message {
        from: usize,
        to: usize,
        label: Label,
        arrow: Arrow,
        number: Option<String>,
    },
    Activate(usize),
    Deactivate(usize),
    Create(usize),
    Destroy(usize),
    Note {
        first: usize,
        last: usize,
        side: Side,
        label: Label,
    },
    Start {
        kind: Frame,
        label: Label,
        color: Option<Color32>,
    },
    Branch {
        keyword: &'static str,
        label: Label,
    },
    End,
}

mod config;
mod message;
mod syntax;

use std::collections::HashMap;
use syntax::{label, word};

const MAX_PARTICIPANTS: usize = 64;
const MAX_EVENTS: usize = 512;

enum Activation<'a> {
    Start(&'a str),
    End(&'a str),
}

enum Pending<'a> {
    Create(usize),
    Destroy(&'a str),
}

struct Parser<'a> {
    model: Model,
    ids: HashMap<&'a str, usize>,
    destroyed: [bool; MAX_PARTICIPANTS],
    activations: Vec<(usize, Activation<'a>)>,
    frames: Vec<Frame>,
    group: Option<Group>,
    pending: Option<Pending<'a>>,
    numbers: message::Numbers,
}

pub(super) fn parse(source: &str, cancelled: &impl Fn() -> bool) -> Option<Model> {
    if source.len() > 32 * 1024 || cancelled() {
        return None;
    }
    let mut parser = Parser {
        model: Model {
            participants: vec![],
            groups: vec![],
            events: vec![],
            title: String::new(),
            mirror: true,
            wrap: false,
        },
        ids: HashMap::new(),
        destroyed: [false; MAX_PARTICIPANTS],
        activations: vec![],
        frames: vec![],
        group: None,
        pending: None,
        numbers: message::Numbers::default(),
    };
    let mut lines = source.trim_start().lines().peekable();
    if lines.next_if(|line| line.trim() == "---").is_some() {
        parser.frontmatter(&mut lines)?;
    }
    // Mermaid applies init settings to the entire diagram, including earlier
    // messages. Collect borrowed statements while processing the directives.
    let mut statements = Vec::new();
    let mut header = false;
    while let Some(line) = lines.next() {
        if cancelled() {
            return None;
        }
        let line = line.trim();
        if line.starts_with("%%{") {
            parser.directive(line, &mut lines)?;
            continue;
        }
        if line.contains("%%{") {
            // Inline directives can be followed by more messages on this line.
            return None;
        }
        if header && syntax::accessibility(line, &mut lines)? {
            continue;
        }
        for statement in syntax::statements(line) {
            if cancelled() {
                return None;
            }
            if header {
                statements.push(statement);
            } else if statement.eq_ignore_ascii_case("sequenceDiagram") {
                header = true;
            } else {
                return None;
            }
        }
    }
    for statement in statements {
        if cancelled() {
            return None;
        }
        parser.statement(statement)?;
        if parser.model.events.len() + parser.activations.len() > MAX_EVENTS {
            return None;
        }
    }
    if !parser.frames.is_empty()
        || parser.group.is_some()
        || parser.pending.is_some()
        || parser.ids.is_empty()
    {
        return None;
    }
    parser.resolve_activations()?;
    Some(parser.model)
}

impl<'a> Parser<'a> {
    fn participant(&mut self, id: &'a str) -> Option<usize> {
        let id = id.trim();
        if let Some(&i) = self.ids.get(id) {
            return (!self.destroyed[i]).then_some(i);
        }
        if self.ids.len() >= MAX_PARTICIPANTS
            || id.is_empty()
            || id.contains(['<', '>', ':', ',', '+', '|'])
            || id.contains("@{")
            || id.contains("%%")
            || id.starts_with('-')
            || id.ends_with('-')
            || id.contains("()")
            || message::is_signal(id)
        {
            return None;
        }
        let index = self.ids.len();
        self.ids.insert(id, index);
        self.model.participants.push(Participant {
            label: label(id)?,
            kind: Kind::Participant,
            links: vec![],
        });
        Some(index)
    }

    fn declare(&mut self, keyword: &str, rest: &'a str) -> Option<usize> {
        let (id, kind, alias) = syntax::declaration(keyword, rest)?;
        if self.group.is_some() && self.ids.contains_key(id) {
            return None;
        }
        let next = self.ids.len();
        let i = self.participant(id)?;
        if i < next && alias.is_none() {
            return Some(i);
        }
        let actor = &mut self.model.participants[i];
        actor.kind = kind;
        if let Some(alias) = alias {
            actor.label = alias;
        }
        Some(i)
    }

    fn statement(&mut self, statement: &'a str) -> Option<()> {
        if self.pending.is_some() {
            return self.message(statement);
        }
        let (keyword, rest) = word(statement);
        let keyword = keyword.to_ascii_lowercase();
        if matches!(keyword.as_str(), "participant" | "actor") {
            self.declare(&keyword, rest)?;
            return Some(());
        }
        if let Some(mut group) = self.group.take() {
            if keyword != "end" || !rest.is_empty() || self.ids.len() == group.first {
                return None;
            }
            group.last = self.ids.len() - 1;
            self.model.groups.push(group);
            return Some(());
        }
        match keyword.as_str() {
            "create" => {
                let (what, actor) = word(rest);
                let next = self.ids.len();
                let i = self.declare(&what.to_ascii_lowercase(), actor)?;
                if i != next {
                    return None;
                }
                self.pending = Some(Pending::Create(i));
                self.model.events.push(Event::Create(i));
            }
            "destroy" => {
                // The following message, not this directive, determines
                // the order of any previously unseen participants.
                self.pending = Some(Pending::Destroy(rest));
            }
            "box" => {
                let (color, title) = syntax::color_prefix(rest);
                self.group = Some(Group {
                    first: self.ids.len(),
                    last: self.ids.len(),
                    color,
                    label: label(title)?,
                });
            }
            "activate" | "deactivate" => {
                if self.ids.get(rest).is_some_and(|&i| self.destroyed[i]) {
                    return None;
                }
                let change = if keyword == "activate" {
                    Activation::Start(rest)
                } else {
                    Activation::End(rest)
                };
                self.activations.push((self.model.events.len(), change));
            }
            "autonumber" => self.numbers.configure(rest)?,
            "title" | "title:" => self.model.title = label(rest)?.text,
            "note" => self.note(rest)?,
            "link" | "links" => {
                let (id, links) = rest.split_once(':')?;
                if message::is_signal(id) {
                    return self.message(statement);
                }
                let i = self.participant(id)?;
                syntax::links(&mut self.model.participants[i], &keyword, links)?;
            }
            "end" if rest.is_empty() => {
                self.frames.pop()?;
                self.model.events.push(Event::End);
            }
            "else" | "and" | "option" => {
                let keyword = match (self.frames.last()?, keyword.as_str()) {
                    (Frame::Alt, "else") => "else",
                    (Frame::Par, "and") => "and",
                    (Frame::Critical, "option") => "option",
                    _ => return None,
                };
                self.model.events.push(Event::Branch {
                    keyword,
                    label: label(rest)?,
                });
            }
            _ => {
                return self.frame_or_message(&keyword, rest, statement);
            }
        }
        Some(())
    }

    fn frame_or_message(&mut self, keyword: &str, rest: &str, statement: &'a str) -> Option<()> {
        let kinds = [
            Frame::Loop,
            Frame::Alt,
            Frame::Opt,
            Frame::Par,
            Frame::Critical,
            Frame::Break,
            Frame::Rect,
        ];
        let Some(kind) = kinds.into_iter().find(|k| k.keyword() == keyword) else {
            return self.message(statement);
        };
        if self.frames.len() >= 24 {
            return None;
        }
        self.frames.push(kind);
        let (color, label) = if kind == Frame::Rect {
            let (fill, tail) = syntax::color_prefix(rest);
            if !tail.is_empty() {
                return None;
            }
            (Some(fill?), Label::default())
        } else {
            (None, label(rest)?)
        };
        self.model.events.push(Event::Start { kind, label, color });
        Some(())
    }

    fn note(&mut self, rest: &'a str) -> Option<()> {
        let (placement, message) = rest.split_once(':')?;
        let (side, actors) = word(placement);
        let (side, actors) = match side.to_ascii_lowercase().as_str() {
            "over" => (Side::Over, actors),
            "left" | "right" => {
                let (of, id) = word(actors);
                if !of.eq_ignore_ascii_case("of") {
                    return None;
                }
                (
                    if side.eq_ignore_ascii_case("left") {
                        Side::Left
                    } else {
                        Side::Right
                    },
                    id,
                )
            }
            _ => return None,
        };
        let (a, b) = if side == Side::Over {
            actors.split_once(',').unwrap_or((actors, actors))
        } else {
            (actors, actors)
        };
        let first = self.participant(a)?;
        let last = self.participant(b)?;
        self.model.events.push(Event::Note {
            first: first.min(last),
            last: first.max(last),
            side,
            label: label(message)?,
        });
        Some(())
    }

    // Unlike notes and messages, an activation can reference a lane before
    // its declaration, without determining its order. Resolve all changes
    // together so shorthand and explicit commands share one stack per lane.
    fn resolve_activations(&mut self) -> Option<()> {
        if self.activations.is_empty() {
            return Some(());
        }
        let mut depth = [0u8; MAX_PARTICIPANTS];
        let mut rest = std::mem::take(&mut self.model.events).into_iter();
        let mut events = Vec::with_capacity(rest.len() + self.activations.len());
        let mut previous = 0;
        for &(position, ref change) in &self.activations {
            events.extend(rest.by_ref().take(position - previous));
            previous = position;
            events.push(match change {
                Activation::Start(name) => {
                    let &i = self.ids.get(name)?;
                    if depth[i] >= 16 {
                        return None;
                    }
                    depth[i] += 1;
                    Event::Activate(i)
                }
                Activation::End(name) => {
                    let &i = self.ids.get(name)?;
                    depth[i] = depth[i].checked_sub(1)?;
                    Event::Deactivate(i)
                }
            });
        }
        events.extend(rest);
        self.model.events = events;
        Some(())
    }
}
