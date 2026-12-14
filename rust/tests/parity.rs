// SPDX-License-Identifier: LicenseRef-opencode-pocket-ai-1.0
// Copyright (c) 2026 Tomi Vier (Owner/CEO)

//! Parity smoke tests for the Rust port.

use std::path::Path;

use serde_json::json;

use ai_sol_opencode::agent::guardrails::{check_fs_path, check_sql, is_private_host};
use ai_sol_opencode::agent::scheduler::parse_cron;
use ai_sol_opencode::store::audit::canonical;
use ai_sol_opencode::tools::basic::evaluate_math;
use ai_sol_opencode::tools::evm::{encode_function_call, format_units, keccak256_hex, parse_units};
use ai_sol_opencode::tools::registry::validate_schema;

#[test]
fn math_parser_is_safe_and_correct() {
    assert_eq!(evaluate_math("1 + 2 * 3").unwrap(), 7.0);
    assert_eq!(evaluate_math("2 ^ 3 ^ 2").unwrap(), 512.0);
    assert!((evaluate_math("sqrt(16) + pi").unwrap() - (4.0 + std::f64::consts::PI)).abs() < 1e-12);
    assert!(evaluate_math("__import__('os')").is_err());
}

#[test]
fn keccak_matches_known_vector() {
    assert_eq!(keccak256_hex(b""), "0xc5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470");
}

#[test]
fn abi_selector_matches_transfer() {
    let calldata = encode_function_call(
        "transfer(address,uint256)",
        &[json!("0x000000000000000000000000000000000000dEaD"), json!("1000")],
    )
    .unwrap();
    assert!(calldata.starts_with("0xa9059cbb"));
    assert_eq!(calldata.len(), 2 + 8 + 64 * 2);
}

#[test]
fn units_roundtrip() {
    assert_eq!(parse_units("1.5", 18).unwrap().to_string(), "1500000000000000000");
    assert_eq!(format_units("1500000000000000000", 18).unwrap(), "1.5");
    assert_eq!(format_units("1", 18).unwrap(), "0.000000000000000001");
}

#[test]
fn sql_guard_rejects_mutations() {
    assert!(check_sql("SELECT * FROM tasks", true).is_ok());
    assert!(check_sql("SELECT 1; DROP TABLE tasks", true).is_err());
    assert!(check_sql("DELETE FROM tasks", true).is_err());
}

#[test]
fn ssrf_guard_blocks_private_hosts() {
    assert!(is_private_host("127.0.0.1"));
    assert!(is_private_host("10.1.2.3"));
    assert!(is_private_host("localhost"));
    assert!(is_private_host("::1"));
    assert!(!is_private_host("8.8.8.8"));
    assert!(!is_private_host("example.com"));
}

#[test]
fn fs_sandbox_blocks_traversal() {
    let root = Path::new("/srv/sandbox");
    assert!(check_fs_path(root, "../etc/passwd").is_err());
    assert!(check_fs_path(root, "notes/file.txt").is_ok());
}

#[test]
fn schema_validation_reports_required_and_type() {
    let schema = json!({ "type": "object", "properties": { "a": { "type": "string" } }, "required": ["a"], "additionalProperties": false });
    assert!(!validate_schema(&schema, &json!({ "a": 1 }), "$").is_empty());
    assert!(validate_schema(&schema, &json!({ "a": "ok" }), "$").is_empty());
}

#[test]
fn audit_canonical_is_stable() {
    assert_eq!(canonical(&json!({ "b": 1, "a": 2 })), "{\"a\":2,\"b\":1}");
}

#[test]
fn cron_matcher_fires_on_matching_minute() {
    use chrono::{TimeZone, Utc};
    let matcher = parse_cron("0 * * * *").unwrap();
    assert!(matcher(&Utc.with_ymd_and_hms(2026, 1, 1, 5, 0, 0).unwrap()));
    assert!(!matcher(&Utc.with_ymd_and_hms(2026, 1, 1, 5, 1, 0).unwrap()));
}
