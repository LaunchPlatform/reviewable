use super::{Central, Event, Frame, Head, Kind, Side, parse};

#[test]
fn shorthand_activation_is_on_the_receiver_but_deactivation_on_the_sender() {
    let model = parse(
        "sequenceDiagram
    actor C as Caller
    C->>+Server Process: Start
    activate Server Process
    Server Process-->>-Server Process: Handle
    Server Process-->>-C: Complete",
        &|| false,
    )
    .expect("two nested calls");
    assert_eq!(model.participants[0].kind, Kind::Actor);
    assert_eq!(model.participants[1].label.text, "Server Process");
    assert!(matches!(
        model.events.as_slice(),
        [
            Event::Message { from: 0, to: 1, .. },
            Event::Activate(1),
            Event::Activate(1),
            Event::Message { from: 1, to: 1, .. },
            Event::Deactivate(1),
            Event::Message { from: 1, to: 0, .. },
            Event::Deactivate(1)
        ]
    ));
}

#[test]
fn an_escaped_semicolon_cannot_split_a_label_or_a_comment_into_more_events() {
    let model = parse(
        "sequenceDiagram; A->>B: a#59;b<br />#35;42: #9829;
    %% B->>A: ignored; A-xB: also ignored
    note over B,A: foo #amp; bar;B-)A: ok",
        &|| false,
    )
    .expect("entities and comments");
    assert!(matches!(model.events.as_slice(), [
        Event::Message {label,..},
        Event::Note {first:0,last:1,side:Side::Over,label:note},
        Event::Message {from:1,to:0,..}
    ] if label.text == "a;b\n#42: ♥" && note.text == "foo & bar"));
}

#[test]
fn grouping_and_lifecycle_keep_positions_and_event_order() {
    let model = parse(
        r#"sequenceDiagram
    box rgba(11, 22, 33, .5) Services
    participant API@{"type":"boundary","alias":"Internal"} as External
    participant Store@{type: database}
    end
    create actor B as Agent
    API->>B: Wake
    destroy B
    B-xStore: Last request"#,
        &|| false,
    )
    .expect("create and destroy");
    let group = &model.groups[0];
    assert_eq!(
        (group.first, group.last, group.label.text.as_str()),
        (0, 1, "Services")
    );
    assert_eq!(group.color.expect("group fill").a(), 128);
    assert_eq!(model.participants[0].kind, Kind::Boundary);
    assert_eq!(model.participants[0].label.text, "External");
    assert_eq!(model.participants[1].kind, Kind::Database);
    assert!(matches!(
        model.events.as_slice(),
        [
            Event::Create(2),
            Event::Message { from: 0, to: 2, .. },
            Event::Message { from: 2, to: 1, .. },
            Event::Destroy(2)
        ]
    ));
}

#[test]
fn numbering_ignores_notes_and_branches_but_counts_hidden_messages() {
    let model = parse(
        "sequenceDiagram
    autonumber 3 .25
    alt Pass
    A->>B: First
    else Retry
    Note left of B: Recovered
    autonumber off
    A->B: Second
    autonumber
    B-->>A: Third
    end",
        &|| false,
    )
    .expect("numbered branches");
    assert!(matches!(model.events.as_slice(), [
        Event::Start{kind:Frame::Alt,..},Event::Message{number:Some(first),..},
        Event::Branch{keyword:"else",..}, Event::Note{side:Side::Left,..},
        Event::Message{number:None,..},Event::Message{number:Some(last),..}, Event::End
    ] if first == "3" && last == "3.5"));
}

#[test]
fn unknown_syntax_or_invalid_state_discards_the_whole_result() {
    for bad in [
        "unsupported",
        "->>B: empty",
        "B>>>A: typo",
        "B--->A: extra",
        "A->>B->>C: chain",
        "A->>B",
        "A->>++B: typo",
        "note over A,B,C: Too many",
        "end",
        "loop Open",
        "alt A; and B; end",
        "opt A; else B; end",
        "box Red; A->B: inside; end",
        "participant B@{type: unknown}",
        "create actor C; C->>A: wrong",
        "create actor B; A->>B: duplicate",
        "destroy A",
        "destroy B; A->>C: missed",
        "destroy B; B-xA: quit; A->B: late",
        "deactivate A",
        "A->>-B: inactive",
        "link A: bad @ javascript:alert(1)",
        "links A: {\"bad\":\"file:///etc/hosts\"}",
        "rect invalid; A->B: wrong; end",
    ] {
        let source = format!("sequenceDiagram\nA->B: First\n{bad}");
        assert!(
            parse(&source, &|| false).is_none(),
            "partial diagram for {bad}"
        );
    }
}

#[test]
fn cancellation_and_limits_apply_inside_the_document() {
    let checks = std::cell::Cell::new(0);
    let source = format!("sequenceDiagram\n{}", "A->B: call\n".repeat(30));
    assert!(
        parse(&source, &|| {
            checks.set(checks.get() + 1);
            checks.get() > 5
        })
        .is_none()
    );
    assert!(checks.get() > 5);
    for excess in [
        "A->B: x\n".repeat(513),
        format!("{}A->B: x\n{}", "loop\n".repeat(25), "end\n".repeat(25)),
        "activate A\n".repeat(17),
        (0..65).fold(String::new(), |mut s, n| {
            use std::fmt::Write as _;
            writeln!(&mut s, "participant P{n}").expect("format declaration");
            s
        }),
    ] {
        assert!(parse(&format!("sequenceDiagram\n{excess}"), &|| false).is_none());
    }
}

#[test]
fn reverse_half_heads_do_not_reverse_lifeline_order_or_lose_endpoint_markers() {
    let model = parse(
        r"sequenceDiagram
    A()/|--B: response
    A<<->>()B: request
    B()-\\()A: ack",
        &|| false,
    )
    .expect("extended arrows");
    assert_eq!(model.participants[0].label.text, "A");
    assert!(matches!(model.events.as_slice(),[
        Event::Message {from:1,to:0,arrow:first,..},
        Event::Message {from:0,to:1,arrow:second,..},
        Event::Message {from:1,to:0,arrow:last,..}
    ] if first.head == Head::Top && first.dashed && first.central == Central::End
        && second.bidirectional && second.central == Central::End
        && last.head == Head::TopStick && last.central == Central::Both));
}

#[test]
fn directives_do_not_become_comments_and_links_stay_with_their_actor() {
    let model = parse(
        r#"---
title: Build
config:
  sequence:
    mirrorActors: false
---
%%{init: {"sequence": {"showSequenceNumbers": true}}}%%
sequenceDiagram
    participant A
    link A: Overview @ https://example.org/a
    links A: {"Details": "https://example.org/a?x=42"}
    A-xB: Stop"#,
        &|| false,
    )
    .expect("metadata");
    assert_eq!(model.title, "Build");
    assert!(!model.mirror);
    assert_eq!(
        model.participants[0].links[1].1,
        "https://example.org/a?x=42"
    );
    assert!(matches!(model.events.as_slice(),[Event::Message {number:Some(n),..}] if n=="1"));
    assert!(
        parse(
            "%%{init: {\"sequence\": {\"unknown\": false}}}%%\nsequenceDiagram\nA->B: call",
            &|| false
        )
        .is_none()
    );
}

#[test]
fn multiline_theme_settings_do_not_obscure_sequence_configuration() {
    let model = parse(
        r#"%%{init: {
        "sequence": {"mirrorActors":false},
        "themeVariables": {"actorBkg":"royalblue","actorTextColor":"white"}
    }}%%
    sequenceDiagram
        participant reader
        participant repo
        reader->>repo: fetch"#,
        &|| false,
    )
    .expect("theme independent sequence");
    assert!(!model.mirror);
    assert!(
        matches!(model.events.as_slice(),[Event::Message{from:0,to:1,label,..}] if label.text=="fetch")
    );
}

#[test]
fn explicit_wrap_overrides_are_preserved_separately_from_text() {
    let model = parse(
        "%%{init:{'sequence':{'wrap':true}}}%%
    sequenceDiagram
    A->>B:nowrap: literal
    note left of A:wrap: shorter
    B->>A: inherited",
        &|| false,
    )
    .expect("wrapped labels");
    assert!(model.wrap);
    assert!(matches!(model.events.as_slice(),[
        Event::Message {label:a,..}, Event::Note{label:b,..}, Event::Message{label:c,..}
    ] if a.wrap==Some(false) && a.text=="literal" && b.wrap==Some(true) && b.text=="shorter" && c.wrap.is_none()));
}

#[test]
fn percent_inside_text_is_literal_but_a_comment_after_a_separator_ends_the_line() {
    let m = parse(
        "sequenceDiagram
    participant A as Client %% staging
    A->>B: Ready %% really?;B->>A: Done; %% ignore; B-xA: false
    Note over A: Progress 99%%",
        &|| false,
    )
    .expect("percent signs");
    assert_eq!(m.participants[0].label.text, "Client %% staging");
    assert!(matches!(m.events.as_slice(),[
       Event::Message{label:a,..},Event::Message{label:b,..},Event::Note{label:c,..}
    ] if a.text=="Ready %% really?" && b.text=="Done" && c.text=="Progress 99%%"));
}

#[test]
fn named_entities_and_implicit_email_identifiers_survive_tokenization() {
    let m = parse(
        "sequenceDiagram
    from@example.com->>User: Retry #infin; times #rarr; #9829;",
        &|| false,
    )
    .expect("receipt");
    assert_eq!(m.participants[0].label.text, "from@example.com");
    assert!(
        matches!(m.events.as_slice(),[Event::Message{label,..}] if label.text=="Retry ∞ times → ♥")
    );
}

#[test]
fn zero_number_arguments_keep_the_previous_start_or_increment() {
    let m = parse(
        "sequenceDiagram
    autonumber 0 .25
    A->B: First
    autonumber 0 0
    B->A: Second",
        &|| false,
    )
    .expect("preserve increments");
    assert!(matches!(m.events.as_slice(),[
        Event::Message{number:Some(a),..},Event::Message{number:Some(b),..}
    ] if a=="1" && b=="1.25"));
}

#[test]
fn multiword_ids_do_not_absorb_a_distinct_alias_or_link_sender() {
    let m = parse(
        "sequenceDiagram
    participant Server Process as Worker
    participant link
    link ->> Server Process: Start",
        &|| false,
    )
    .expect("multiword and reserved names");
    assert_eq!(m.participants[0].label.text, "Server Process as Worker");
    assert_eq!(m.participants[2].label.text, "Server Process");
    assert!(matches!(
        m.events.as_slice(),
        [Event::Message { from: 1, to: 2, .. }]
    ));
}

#[test]
fn html_prefix_does_not_steal_a_mermaid_statement_separator() {
    let m = parse("sequenceDiagram\nA->B: &amp; C->D: second", &|| false).expect("two messages");
    assert!(matches!(m.events.as_slice(),[
        Event::Message {from:0,to:1,label:a,..},Event::Message {from:2,to:3,label:b,..}
    ] if a.text=="&amp" && b.text=="second"));
}

#[test]
fn destroy_is_not_an_implicit_declaration_and_redeclarations_keep_the_first_symbol() {
    let m = parse(
        "sequenceDiagram
        actor A
        participant A
        destroy C
        B-xC: retire",
        &|| false,
    )
    .expect("destruction with implicit endpoints");
    assert_eq!(m.participants[0].kind, Kind::Actor);
    assert_eq!(m.participants[1].label.text, "B");
    assert!(matches!(
        m.events.as_slice(),
        [Event::Message { from: 1, to: 2, .. }, Event::Destroy(2)]
    ));
}

#[test]
fn accessibility_metadata_does_not_create_messages_from_semicolons() {
    let m = parse(
        "sequenceDiagram
    accTitle:Transfer;A-xB: ignored
    accDescr : Overview;B->>A: ignored
    accDescr{
       B->>A: ignored
    }
    X->>Y: Send",
        &|| false,
    )
    .expect("accessibility fields");
    assert_eq!(m.participants[0].label.text, "X");
    assert!(matches!(
        m.events.as_slice(),
        [Event::Message { from: 0, to: 1, .. }]
    ));
}

#[test]
fn reverse_heads_do_not_reverse_activation_or_creation_operands() {
    let m = parse(
        "sequenceDiagram
    A/|-+B: start
    B->>-A: stop
    create participant C
    A/|--+C: birth
    C//- -A: done",
        &|| false,
    )
    .expect("activation and creation use lexical endpoints");
    assert!(matches!(
        m.events.as_slice(),
        [
            Event::Message { from: 1, to: 0, .. },
            Event::Activate(1),
            Event::Message { from: 1, to: 0, .. },
            Event::Deactivate(1),
            Event::Create(2),
            Event::Message { from: 2, to: 0, .. },
            Event::Activate(2),
            Event::Message { from: 0, to: 2, .. },
            Event::Deactivate(2)
        ]
    ));
    assert!(
        parse(
            "sequenceDiagram\ncreate participant C\nC/|-A: birth",
            &|| false
        )
        .is_none()
    );
}

#[test]
fn early_activations_preserve_first_declaration_order_and_stack_identity() {
    let m = parse(
        "sequenceDiagram
    activate B
    A->B: hello
    B->>-A: ready",
        &|| false,
    )
    .expect("activation before first message");
    assert_eq!(m.participants[0].label.text, "A");
    assert!(matches!(
        m.events.as_slice(),
        [
            Event::Activate(1),
            Event::Message { from: 0, to: 1, .. },
            Event::Message { from: 1, to: 0, .. },
            Event::Deactivate(1)
        ]
    ));
    assert!(parse("sequenceDiagram\nactivate B\nA->C: hello", &|| false).is_none());
}

#[test]
fn configured_numbering_stays_visible_after_autonumber_off() {
    let m = parse(
        r#"%%{init: {"sequence": {"showSequenceNumbers":true}}}%%
    sequenceDiagram
    A->B: x
    autonumber off
    B->A: y"#,
        &|| false,
    )
    .expect("configured numbering");
    assert!(matches!(m.events.as_slice(),[
        Event::Message{number:Some(a),..},Event::Message{number:Some(b),..}
    ] if a=="1" && b=="2"));
}

#[test]
fn hash_in_a_lane_id_cannot_start_a_comment_or_change_activation_targets() {
    let model = parse(
        "sequenceDiagram
    A->>B: test
    participant A#1 as Bob; B->>A: ping
    activate A#1
    Note over A#1,B: private
    A#1->>-B: done
    participant A#2 ; B->>A#2: ping",
        &|| false,
    )
    .expect("distinct ids containing hashes");
    assert_eq!(model.participants[2].label.text, "Bob");
    assert_eq!(model.participants[3].label.text, "A#2");
    assert!(matches!(
        model.events.as_slice(),
        [
            Event::Message { from: 0, to: 1, .. },
            Event::Message { from: 1, to: 0, .. },
            Event::Activate(2),
            Event::Note {
                first: 1,
                last: 2,
                ..
            },
            Event::Message { from: 2, to: 1, .. },
            Event::Deactivate(2),
            Event::Message { from: 1, to: 3, .. }
        ]
    ));
}

#[test]
fn hashes_in_labels_still_hide_the_rest_of_the_physical_line() {
    let model = parse(
        "sequenceDiagram
    participant A#1 as Bob # note; B->A: hidden
    A#1->B: visible # comment; B->A: hidden",
        &|| false,
    )
    .expect("hash comments");
    assert_eq!(model.participants[0].label.text, "Bob");
    assert!(
        matches!(model.events.as_slice(),[Event::Message{from:0,to:1,label,..}] if label.text=="visible")
    );
}

#[test]
fn ambiguous_inline_directives_and_percent_in_ids_cannot_hide_or_insert_messages() {
    for source in [
        r#"A->>B: test; %%{init:{"theme":"dark"}}%%; B->>A: pass"#,
        "A->>B: test\nA%%->>B: bogus; B->>A: ping",
    ] {
        assert!(
            parse(&format!("sequenceDiagram\n{source}"), &|| false).is_none(),
            "{source}"
        );
    }
}

#[test]
fn init_directives_apply_to_the_entire_diagram() {
    let model = parse(
        r#"sequenceDiagram
    A->B: first
    %%{init: {"sequence": {"showSequenceNumbers":true}}}%%
    B->A: second"#,
        &|| false,
    )
    .expect("diagram-level settings");
    assert!(matches!(model.events.as_slice(),[
        Event::Message{number:Some(a),..},Event::Message{number:Some(b),..}
    ] if a=="1" && b=="2"));
}
