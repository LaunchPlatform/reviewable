//! Offline contract tests for CLI dispatch.
use reviewable_ai::{
    Backend, Billing, Capabilities, CliModelChoice, CliProvider, CliSession, VerifiedTurn,
    cli_backend,
};
use std::sync::atomic::{AtomicBool, Ordering};

fn choice() -> CliModelChoice {
    CliModelChoice {
        provider: CliProvider::Codex,
        account: "account-a".into(),
        model: "review".into(),
    }
}

enum Action {
    Continue,
    Cancel,
}

struct Fake {
    capabilities: Capabilities,
    action: Action,
}

fn eligible() -> Fake {
    Fake {
        capabilities: Capabilities {
            provider: CliProvider::Codex,
            account: "account-a".into(),
            billing: Billing::Subscription,
            models: vec!["other".into(), "review".into()],
        },
        action: Action::Continue,
    }
}

impl CliSession for Fake {
    fn discover(&mut self, cancel: &AtomicBool) -> Result<Capabilities, &'static str> {
        if matches!(self.action, Action::Cancel) {
            cancel.store(true, Ordering::Relaxed);
        }
        Ok(Capabilities {
            provider: self.capabilities.provider,
            billing: self.capabilities.billing,
            account: self.capabilities.account.clone(),
            models: self.capabilities.models.clone(),
        })
    }

    fn turn(
        self,
        request: VerifiedTurn<'_>,
        _: &AtomicBool,
        mut update: impl FnMut(&str),
    ) -> Result<String, &'static str> {
        update(request.model());
        update(request.prompt());
        update("one");
        update(" two");
        Ok("one two".into())
    }
}

#[test]
fn sends_exact_choice_and_forwards_stream() {
    let mut chunks = Vec::new();
    let reply = cli_backend(&choice(), eligible()).answer(
        "confirmed excerpt",
        &AtomicBool::new(false),
        |text| chunks.push(text.to_owned()),
    );
    assert_eq!(chunks, ["review", "confirmed excerpt", "one", " two"]);
    assert_eq!(reply.as_deref(), Ok("one two"));
}

#[test]
fn rejects_changed_destination_or_billing_before_disclosure() {
    let changes: [fn(&mut Capabilities); 5] = [
        |c| c.provider = CliProvider::GrokBuild,
        |c| c.account = "account-b".into(),
        |c| c.models.retain(|m| m != "review"),
        |c| c.billing = Billing::ApiKey,
        |c| c.billing = Billing::Unknown,
    ];
    for change in changes {
        let mut session = eligible();
        change(&mut session.capabilities);
        let result = cli_backend(&choice(), session).answer(
            "must never reach turn",
            &AtomicBool::new(false),
            |_| panic!("unexpected output"),
        );
        assert!(result.is_err(), "stale confirmation must fail");
    }
}

#[test]
fn cancellation_during_discovery_stops_before_turn() {
    let mut session = eligible();
    session.action = Action::Cancel;
    let result = cli_backend(&choice(), session).answer(
        "must never reach turn",
        &AtomicBool::new(false),
        |_| panic!("unexpected output"),
    );
    assert_eq!(result, Err("Cancelled"));
}

#[test]
fn offline_choice_keeps_the_simulated_code_response() {
    let reply = reviewable_ai::Simulation
        .answer("Show a code example", &AtomicBool::new(false), |_| {
            panic!("simulation should deliver a single completed answer")
        })
        .unwrap();
    assert!(reply.contains("```rust"), "expected a Markdown code sample");
}

#[test]
fn cancelling_mid_stream_discards_late_chunks_and_completion() {
    let cancel = AtomicBool::new(false);
    let mut chunks = Vec::new();
    let result = cli_backend(&choice(), eligible()).answer("excerpt", &cancel, |text| {
        chunks.push(text.to_owned());
        cancel.store(true, Ordering::Relaxed);
    });
    assert_eq!(chunks, ["review"]);
    assert_eq!(result, Err("Cancelled"));
}
