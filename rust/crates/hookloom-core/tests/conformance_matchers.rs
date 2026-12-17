//! Conformance test executing every matcher case in `test/conformance/matchers.json`.

use hookloom_core::{Harness, matches_matcher};
use serde_json::Value;

const MATCHERS_JSON: &str = include_str!("../../../../test/conformance/matchers.json");

#[test]
fn conformance_matchers_corpus() -> Result<(), Box<dyn std::error::Error>> {
    let cases = serde_json::from_str::<Value>(MATCHERS_JSON)?
        .as_array()
        .cloned()
        .ok_or("test/conformance/matchers.json must be a JSON array")?;

    assert!(
        !cases.is_empty(),
        "matcher conformance corpus must not be empty"
    );

    let mut executed = 0usize;
    for (idx, item) in cases.iter().enumerate() {
        let obj = item
            .as_object()
            .ok_or_else(|| format!("case {idx} must be a JSON object"))?;
        let harness_str = obj
            .get("harness")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("case {idx} missing harness"))?;
        let harness = Harness::parse(harness_str)
            .ok_or_else(|| format!("case {idx} unknown harness {harness_str:?}"))?;
        let event = obj
            .get("event")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("case {idx} missing event"))?;
        let matcher = obj
            .get("matcher")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("case {idx} missing matcher"))?;
        let expected = obj
            .get("expected")
            .and_then(Value::as_bool)
            .ok_or_else(|| format!("case {idx} missing expected boolean"))?;
        let why = obj
            .get("why")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("case {idx} missing why"))?;
        let raw_values = obj
            .get("values")
            .and_then(Value::as_array)
            .ok_or_else(|| format!("case {idx} missing values array"))?;
        let mut owned_values = Vec::with_capacity(raw_values.len());
        for (v_idx, val) in raw_values.iter().enumerate() {
            let s = val
                .as_str()
                .ok_or_else(|| format!("case {idx} value[{v_idx}] must be string"))?;
            owned_values.push(s.to_owned());
        }
        let refs: Vec<&str> = owned_values.iter().map(String::as_str).collect();

        let actual = matches_matcher(harness, event, matcher, &refs)?;
        assert_eq!(
            actual, expected,
            "case {idx} ({harness}/{event} matcher={matcher:?} values={owned_values:?}): {why}"
        );
        executed += 1;
    }

    assert_eq!(executed, cases.len(), "every conformance case must execute");
    Ok(())
}
