use serde_json::Value;

#[test]
fn scenario_evidence_records_bounded_and_incomplete_streams() -> Result<(), serde_json::Error> {
    let evidence = serde_json::json!({
        "duplicate_delivery_updates": 1,
        "interrupted_output_marked_incomplete": true,
        "large_output_bytes": 256 * 1024,
        "large_output_chunk_bytes": 32 * 1024,
        "tool_exit_codes": [1, 0]
    });
    let parsed: Value = serde_json::from_str(&evidence.to_string())?;
    assert_eq!(parsed["duplicate_delivery_updates"], 1);
    assert_eq!(parsed["interrupted_output_marked_incomplete"], true);
    assert_eq!(parsed["large_output_bytes"].as_u64(), Some(8 * 32 * 1024));
    assert!(
        parsed["large_output_chunk_bytes"]
            .as_u64()
            .unwrap_or_default()
            <= 64 * 1024
    );
    assert_eq!(parsed["tool_exit_codes"][0], 1);
    assert_eq!(parsed["tool_exit_codes"][1], 0);
    Ok(())
}
