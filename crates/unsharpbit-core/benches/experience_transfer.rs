use unsharpbit_core::experience::{ActionOutcome, ExperienceModel, FeatureExperienceModel};
use unsharpbit_core::{Action, Fact};

const HELD_OUT_CASES: usize = 1_000;

fn action(name: &str) -> Action {
    Action::new(name, std::iter::empty::<String>(), [Fact::inferred("goal")])
}

fn context(load: &str) -> Vec<String> {
    vec![format!("load={load}")]
}

// Controlled environment: fast succeeds only under low load. Safe has a
// 50% success rate under low load and succeeds under high load. The low-load
// training outcomes below use a fixed alternating sequence, making this a
// reproducible stochastic-policy fixture rather than a real-world claim.
fn succeeds(action_name: &str, load: &str, attempt: usize) -> bool {
    match (action_name, load) {
        ("fast", "low") | ("safe", "high") => true,
        ("fast", "high") => false,
        ("safe", "low") => attempt.is_multiple_of(2),
        _ => false,
    }
}

fn main() {
    let actions = [action("safe"), action("fast")];
    let mut global = ExperienceModel::new();
    let mut exact = ExperienceModel::new();
    let mut features = FeatureExperienceModel::new();

    // Training contains only low-load cases. The fast action is consistently
    // successful; safe has mixed outcomes, so the global model prefers fast.
    for attempt in 0..4 {
        let fast_outcome = ActionOutcome::Succeeded;
        let safe_outcome = if succeeds("safe", "low", attempt) {
            ActionOutcome::Succeeded
        } else {
            ActionOutcome::Failed
        };
        global.record("fast", fast_outcome).unwrap();
        global.record("safe", safe_outcome).unwrap();
        exact
            .record_in_context("fast", context("low"), fast_outcome)
            .unwrap();
        exact
            .record_in_context("safe", context("low"), safe_outcome)
            .unwrap();
        let region = if attempt.is_multiple_of(2) { "east" } else { "west" };
        let observed = [
            "network=stable".to_owned(),
            format!("region={region}"),
        ];
        features
            .record("fast", observed.clone(), fast_outcome)
            .unwrap();
        features
            .record("safe", observed, safe_outcome)
            .unwrap();
    }

    let fixed_choice = &actions[0];
    let global_order = global.order_actions(&actions);
    let exact_order = exact.order_actions_in_context(&actions, context("high"));
    let global_choice = &global_order[0];
    let exact_choice = &exact_order[0];

    let mut fixed_successes = 0;
    let mut global_successes = 0;
    let mut exact_successes = 0;
    for _ in 0..HELD_OUT_CASES {
        fixed_successes += usize::from(succeeds(&fixed_choice.name, "high", 0));
        global_successes += usize::from(succeeds(&global_choice.name, "high", 0));
        exact_successes += usize::from(succeeds(&exact_choice.name, "high", 0));
    }

    println!("policy,training_contexts,held_out_cases,selected_action,successes,success_rate");
    // The held-out state shares one observed feature with training but has
    // a new region. These are evidence records, not an automatically chosen
    // action ranking or causal attribution.
    let held_out_features = ["network=stable".to_owned(), "region=north".to_owned()];
    for action_name in ["fast", "safe"] {
        let evidence = features.evidence_for_action(action_name, held_out_features.clone());
        for (feature, stats) in evidence.features {
            println!(
                "feature-evidence,2,1,{action_name},{},{:.3}",
                feature,
                stats.successes as f64 / stats.attempts as f64
            );
        }
    }

    for (name, selected, successes) in [
        ("fixed-order", fixed_choice.name.as_str(), fixed_successes),
        (
            "global-experience",
            global_choice.name.as_str(),
            global_successes,
        ),
        ("exact-context", exact_choice.name.as_str(), exact_successes),
    ] {
        println!(
            "{name},1,{HELD_OUT_CASES},{selected},{successes},{:.3}",
            successes as f64 / HELD_OUT_CASES as f64
        );
    }
}
