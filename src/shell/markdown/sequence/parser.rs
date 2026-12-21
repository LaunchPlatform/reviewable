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

#[derive(Default)]
struct Life {
    depth: u8,
    destroyed: bool,
}

enum Pending {
    Create(usize),
    Destroy(usize),
}

struct Parser<'a> {
    model: Model,
    ids: HashMap<&'a str, usize>,
    life: Vec<Life>,
    frames: Vec<Frame>,
    group: Option<Group>,
    pending: Option<Pending>,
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
        life: vec![],
        frames: vec![],
        group: None,
        pending: None,
        numbers: message::Numbers::default(),
    };
    let mut lines = source.trim_start().lines().peekable();
    if lines.next_if(|line| line.trim() == "---").is_some() {
        parser.frontmatter(&mut lines)?;
    }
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
        if header && word(line).0.eq_ignore_ascii_case("accDescr") && word(line).1.starts_with('{')
        {
            let mut part = word(line).1;
            while !part.contains('}') {
                part = lines.next()?;
            }
            if !part.split_once('}')?.1.trim().is_empty() {
                return None;
            }
            continue;
        }
        for statement in syntax::statements(line) {
            if cancelled() {
                return None;
            }
            if header {
                parser.statement(statement)?;
                if parser.model.events.len() > MAX_EVENTS {
                    return None;
                }
            } else if statement.eq_ignore_ascii_case("sequenceDiagram") {
                header = true;
            } else {
                return None;
            }
        }
    }
    (parser.frames.is_empty()
        && parser.group.is_none()
        && parser.pending.is_none()
        && !parser.ids.is_empty())
    .then_some(parser.model)
}

impl<'a> Parser<'a> {
    fn participant(&mut self, id: &'a str) -> Option<usize> {
        let id = id.trim();
        if let Some(&i) = self.ids.get(id) {
            return (!self.life[i].destroyed).then_some(i);
        }
        if self.ids.len() >= MAX_PARTICIPANTS
            || id.is_empty()
            || id.contains(['<', '>', ':', ',', '+', '|'])
            || id.contains("@{")
            || id.starts_with('-')
            || id.ends_with('-')
            || id.contains("()")
            || message::is_signal(id)
        {
            return None;
        }
        let index = self.ids.len();
        self.ids.insert(id, index);
        self.life.push(Life::default());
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
        let i = self.participant(id)?;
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
                self.pending = Some(Pending::Destroy(self.participant(rest)?));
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
                let i = self.participant(rest)?;
                if keyword == "activate" {
                    self.activate(i)?;
                } else {
                    self.deactivate(i)?;
                }
            }
            "autonumber" => self.numbers.configure(rest)?,
            "title" | "title:" => self.model.title = label(rest)?.text,
            "acctitle:" | "accdescr:" => {} // Accessibility metadata has no visible counterpart.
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

    fn activate(&mut self, i: usize) -> Option<()> {
        let depth = &mut self.life[i].depth;
        if *depth >= 16 {
            return None;
        }
        *depth += 1;
        self.model.events.push(Event::Activate(i));
        Some(())
    }

    fn deactivate(&mut self, i: usize) -> Option<()> {
        let depth = &mut self.life[i].depth;
        *depth = depth.checked_sub(1)?;
        self.model.events.push(Event::Deactivate(i));
        Some(())
    }
}
