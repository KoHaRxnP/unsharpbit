use unsharpbit_core::experience::{ActionOutcome, FeatureExperienceModel};
use unsharpbit_core::experience_statistics::{FeatureAssociationReport, FeatureRateEstimate};

// A balanced factorial design varies load and region independently. The
// synthetic outcome depends on load only, so region is a controlled nuisance
// feature rather than a proxy for load.
const REPEATS_PER_CELL: usize = 4;

fn outcome(load: &str) -> ActionOutcome {
    match load {
        "low" => ActionOutcome::Succeeded,
        "high" => ActionOutcome::Failed,
        _ => unreachable!("fixture only uses known load values"),
    }
}

fn main() {
    let mut model = FeatureExperienceModel::new();

    // Every combination is observed equally often. This breaks the perfect
    // correlation present in the observational confounding benchmark.
    for _ in 0..REPEATS_PER_CELL {
        for (load, region) in [
            ("low", "east"),
            ("low", "west"),
            ("high", "east"),
            ("high", "west"),
        ] {
            model
                .record(
                    "deploy",
                    [format!("load={load}"), format!("region={region}")],
                    outcome(load),
                )
                .unwrap();
        }
    }

    println!("feature,successes,failures,rate,lower_95,upper_95");
    for feature in ["load=low", "load=high", "region=east", "region=west"] {
        let evidence = model.evidence_for_action("deploy", [feature.to_owned()]);
        let stats = evidence
            .features
            .first()
            .map(|(_, stats)| stats)
            .expect("factorial design should observe every feature");
        let estimate = FeatureRateEstimate::from_experience(stats)
            .expect("factorial design has decisive outcomes");
        println!(
            "{feature},{},{},{:.3},{:.3},{:.3}",
            estimate.successes,
            estimate.failures,
            estimate.rate,
            estimate.lower_95,
            estimate.upper_95
        );
    }

    println!(
        "design,repeats_per_cell={},total_observations={},feature_pairs={}",
        REPEATS_PER_CELL,
        REPEATS_PER_CELL * 4,
        model.feature_count()
    );

    let report = FeatureAssociationReport::from_evidence(
        &model.all_evidence_for_action("deploy"),
        REPEATS_PER_CELL as u64,
    );
    println!("assessment,{:?}", report.decision);
    for association in report.associations {
        println!(
            "association,feature={},marginal_rate_range={:?}",
            association.feature_name, association.rate_range
        );
    }
}
