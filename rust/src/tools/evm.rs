// SPDX-License-Identifier: LicenseRef-opencode-pocket-ai-1.0
// Copyright (c) 2026 Tomi Vier (Owner/CEO)

//! EVM tools. Read-only JSON-RPC by default; sending transactions requires
//! explicit approval + EVM_ALLOW_WRITE + a pre-signed raw transaction.
//! Includes Keccak-256 and minimal ABI encoding.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use num_bigint::{BigInt, BigUint};
use num_traits::Zero;
use serde_json::{json, Value};
use tiny_keccak::{Hasher, Keccak};
use tokio_util::sync::CancellationToken;

use crate::agent::guardrails::{check_url, GuardrailPolicy};
use crate::tools::registry::{handler, ToolDefinition};

// ----------------------------------------------------------- Keccak-256 ----

pub fn keccak256(data: &[u8]) -> [u8; 32] {
    let mut hasher = Keccak::v256();
    let mut out = [0u8; 32];
    hasher.update(data);
    hasher.finalize(&mut out);
    out
}

pub fn keccak256_hex(data: &[u8]) -> String {
    format!("0x{}", hex::encode(keccak256(data)))
}

// --------------------------------------------------------- ABI encoding ----

fn strip0x(s: &str) -> &str {
    s.strip_prefix("0x").unwrap_or(s)
}

fn pad32(hex: &str) -> String {
    let h = strip0x(hex);
    format!("{h:0>64}")
}

fn value_str(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn encode_uint(value: &str, bits: u32) -> Result<String, String> {
    let n: BigInt = value.trim().parse().map_err(|_| format!("invalid integer: {value}"))?;
    let n = if n < BigInt::zero() { n + (BigInt::from(1) << bits) } else { n };
    let u = n.to_biguint().ok_or_else(|| "integer conversion failed".to_string())?;
    Ok(pad32(&format!("{u:x}")))
}

pub fn encode_abi_value(abi_type: &str, value: &Value) -> Result<String, String> {
    match abi_type {
        "address" => {
            let raw = value_str(value);
            let a = strip0x(&raw);
            if a.len() != 40 || !a.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(format!("invalid address: {value}"));
            }
            Ok(pad32(a))
        }
        "bool" => {
            let truthy = match value {
                Value::Null => false,
                Value::Bool(b) => *b,
                Value::Number(n) => n.as_f64().unwrap_or(0.0) != 0.0,
                Value::String(s) => !s.is_empty(),
                _ => true,
            };
            Ok(pad32(if truthy { "1" } else { "0" }))
        }
        t if t.starts_with("uint") => {
            let bits = t[4..].parse::<u32>().unwrap_or(256).max(8);
            encode_uint(&value_str(value), bits)
        }
        t if t.starts_with("int") => {
            let bits = t[3..].parse::<u32>().unwrap_or(256).max(8);
            encode_uint(&value_str(value), bits)
        }
        t if t.starts_with("bytes") && t.len() > 5 => {
            let raw = value_str(value);
            let hex = strip0x(&raw);
            let mut out = hex.to_string();
            out.truncate(64);
            while out.len() < 64 {
                out.push('0');
            }
            Ok(out)
        }
        "bytes" | "string" => {
            let data: Vec<u8> = if abi_type == "string" {
                value_str(value).into_bytes()
            } else {
                hex::decode(strip0x(&value_str(value))).map_err(|e| e.to_string())?
            };
            let len = pad32(&format!("{:x}", data.len()));
            let padded_len = data.len().div_ceil(32) * 32;
            let mut body = data;
            body.resize(padded_len, 0);
            Ok(format!("{len}{}", hex::encode(body)))
        }
        other => Err(format!("unsupported ABI type: {other}")),
    }
}

fn split_args(s: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut depth = 0i32;
    let mut cur = String::new();
    for ch in s.chars() {
        match ch {
            '(' | '[' => {
                depth += 1;
                cur.push(ch);
            }
            ')' | ']' => {
                depth -= 1;
                cur.push(ch);
            }
            ',' if depth == 0 => {
                out.push(cur.trim().to_string());
                cur.clear();
            }
            _ => cur.push(ch),
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

/// Encode a full function call: "transfer(address,uint256)" + args -> calldata.
pub fn encode_function_call(signature: &str, args: &[Value]) -> Result<String, String> {
    let open = signature.find('(').ok_or_else(|| format!("invalid function signature: {signature}"))?;
    let close = signature.rfind(')').ok_or_else(|| format!("invalid function signature: {signature}"))?;
    if close < open {
        return Err(format!("invalid function signature: {signature}"));
    }
    let name = signature[..open].trim();
    if name.is_empty() {
        return Err(format!("invalid function signature: {signature}"));
    }
    let types_str = signature[open + 1..close].trim();
    let types: Vec<String> = if types_str.is_empty() { Vec::new() } else { split_args(types_str) };
    if types.len() != args.len() {
        return Err(format!("arg count mismatch: {} vs {}", types.len(), args.len()));
    }
    let canonical = format!("{name}({})", types.join(","));
    let selector = hex::encode(&keccak256(canonical.as_bytes())[..4]);

    let mut heads: Vec<String> = Vec::new();
    let mut tails: Vec<String> = Vec::new();
    let dynamic_base = types.len() * 32;
    let mut tails_len = 0usize;
    for (i, t) in types.iter().enumerate() {
        let enc = encode_abi_value(t, &args[i])?;
        if t == "bytes" || t == "string" {
            heads.push(pad32(&format!("{:x}", dynamic_base + tails_len)));
            tails_len += enc.len() / 2;
            tails.push(enc);
        } else {
            heads.push(enc);
        }
    }
    Ok(format!("0x{selector}{}{}", heads.join(""), tails.join("")))
}

// ------------------------------------------------------------ JSON-RPC -----

const READ_METHODS: [&str; 20] = [
    "eth_chainId", "eth_blockNumber", "eth_getBalance", "eth_getCode", "eth_getStorageAt", "eth_call", "eth_estimateGas",
    "eth_gasPrice", "eth_maxPriorityFeePerGas", "eth_feeHistory", "eth_getTransactionCount", "eth_getTransactionByHash",
    "eth_getTransactionReceipt", "eth_getBlockByNumber", "eth_getBlockByHash", "eth_getLogs", "eth_syncing", "net_version",
    "web3_clientVersion", "eth_callMany",
];
const WRITE_METHODS: [&str; 2] = ["eth_sendRawTransaction", "eth_sendTransaction"];

#[derive(Debug, Clone)]
pub struct EvmConfig {
    pub rpc_url: Option<String>,
    pub chain_id: Option<i64>,
    pub allowed_chains: Vec<i64>,
    pub allow_write: bool,
}

static RPC_ID: AtomicU64 = AtomicU64::new(0);

pub async fn evm_rpc(cfg: &EvmConfig, method: &str, params: Value, policy: &GuardrailPolicy, signal: Option<&CancellationToken>) -> Result<Value, String> {
    let rpc = cfg.rpc_url.as_deref().ok_or_else(|| "EVM_RPC_URL not configured".to_string())?;
    let is_write = WRITE_METHODS.contains(&method);
    if is_write && !cfg.allow_write {
        return Err("EVM writes disabled (EVM_ALLOW_WRITE=0)".into());
    }
    if !READ_METHODS.contains(&method) && !is_write {
        return Err(format!("RPC method not allowed: {method}"));
    }
    let url = check_url(rpc, policy).map_err(|e| e.to_string())?;
    let id = RPC_ID.fetch_add(1, Ordering::Relaxed) + 1;
    let body = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
    let client = reqwest::Client::new();
    let send = client.post(url).json(&body).timeout(Duration::from_secs(60)).send();
    let res = match signal {
        Some(token) => tokio::select! {
            _ = token.cancelled() => return Err("aborted".into()),
            r = send => r,
        },
        None => send.await,
    }
    .map_err(|e| e.to_string())?;
    if !res.status().is_success() {
        return Err(format!("EVM RPC HTTP {}", res.status().as_u16()));
    }
    let payload: Value = res.json().await.map_err(|e| e.to_string())?;
    if let Some(err) = payload.get("error").filter(|e| !e.is_null()) {
        let code = err.get("code").map(|c| c.to_string()).unwrap_or_default();
        let message = err.get("message").and_then(Value::as_str).unwrap_or("unknown");
        return Err(format!("EVM RPC error {code}: {message}"));
    }
    Ok(payload.get("result").cloned().unwrap_or(Value::Null))
}

// ------------------------------------------------------------ units -------

pub fn parse_units(value: &str, decimals: u32) -> Result<BigInt, String> {
    let neg = value.starts_with('-');
    let v = if neg { &value[1..] } else { value };
    let (int_part, frac_part) = v.split_once('.').unwrap_or((v, ""));
    let mut frac = frac_part.to_string();
    frac.truncate(decimals as usize);
    while frac.len() < decimals as usize {
        frac.push('0');
    }
    let digits = format!("{}{}", if int_part.is_empty() { "0" } else { int_part }, frac);
    let n: BigInt = digits.parse().map_err(|_| format!("invalid decimal: {value}"))?;
    Ok(if neg { -n } else { n })
}

pub fn format_units(value: &str, decimals: u32) -> Result<String, String> {
    let n: BigInt = value.parse().map_err(|_| format!("invalid integer: {value}"))?;
    let neg = n < BigInt::zero();
    let abs = if neg { -n } else { n };
    let mut s = abs.to_string();
    let d = decimals as usize;
    if s.len() <= d {
        s = format!("{s:0>width$}", width = d + 1);
    }
    let split = s.len() - d;
    let int_part = &s[..split];
    let frac = s[split..].trim_end_matches('0');
    Ok(format!(
        "{}{}{}",
        if neg { "-" } else { "" },
        if int_part.is_empty() { "0" } else { int_part },
        if frac.is_empty() { String::new() } else { format!(".{frac}") }
    ))
}

// ------------------------------------------------------------- tools -------

async fn check_chain(cfg: &EvmConfig, policy: &GuardrailPolicy) -> Result<(), String> {
    if !cfg.allowed_chains.is_empty() {
        let id_hex = evm_rpc(cfg, "eth_chainId", json!([]), policy, None).await?;
        let id = match id_hex {
            Value::String(s) => i64::from_str_radix(s.trim_start_matches("0x"), 16).unwrap_or(0),
            Value::Number(n) => n.as_i64().unwrap_or(0),
            _ => 0,
        };
        if !cfg.allowed_chains.contains(&id) {
            return Err(format!("chain {id} not in EVM_ALLOWED_CHAINS"));
        }
    }
    Ok(())
}

fn empty_params() -> serde_json::Map<String, Value> {
    json!({ "type": "object", "properties": {}, "additionalProperties": false }).as_object().cloned().unwrap_or_default()
}

pub fn evm_tools(cfg: &EvmConfig, policy: &GuardrailPolicy) -> Vec<ToolDefinition> {
    let mut tools = Vec::new();

    let c = cfg.clone();
    let p = policy.clone();
    tools.push(ToolDefinition {
        name: "evm_chain_id".into(),
        description: "Get the connected EVM chain id.".into(),
        parameters: empty_params(),
        risk: crate::types::RiskLevel::Read,
        timeout_ms: None,
        handler: handler(move |_args, ctx| {
            let c = c.clone();
            let p = p.clone();
            async move { evm_rpc(&c, "eth_chainId", json!([]), &p, Some(&ctx.signal)).await.map(|v| v) }
        }),
    });

    let c = cfg.clone();
    let p = policy.clone();
    tools.push(ToolDefinition {
        name: "evm_block_number".into(),
        description: "Get the latest block number.".into(),
        parameters: empty_params(),
        risk: crate::types::RiskLevel::Read,
        timeout_ms: None,
        handler: handler(move |_args, ctx| {
            let c = c.clone();
            let p = p.clone();
            async move { evm_rpc(&c, "eth_blockNumber", json!([]), &p, Some(&ctx.signal)).await }
        }),
    });

    let c = cfg.clone();
    let p = policy.clone();
    tools.push(ToolDefinition {
        name: "evm_get_balance".into(),
        description: "Get native token balance (wei + human) for an address at a block tag.".into(),
        parameters: json!({
            "type": "object",
            "properties": { "address": { "type": "string" }, "block": { "type": "string" } },
            "required": ["address"], "additionalProperties": false
        }).as_object().cloned().unwrap_or_default(),
        risk: crate::types::RiskLevel::Read,
        timeout_ms: None,
        handler: handler(move |args, ctx| {
            let c = c.clone();
            let p = p.clone();
            async move {
                let address = args.get("address").and_then(Value::as_str).ok_or("address required")?.to_string();
                let block = args.get("block").and_then(Value::as_str).unwrap_or("latest").to_string();
                let wei_hex = evm_rpc(&c, "eth_getBalance", json!([address, block]), &p, Some(&ctx.signal)).await?;
                let hex_str = wei_hex.as_str().unwrap_or("0x0");
                let wei = BigUint::parse_bytes(hex_str.trim_start_matches("0x").as_bytes(), 16).unwrap_or_else(|| BigUint::from(0u8));
                Ok(json!({
                    "address": address,
                    "wei": wei.to_string(),
                    "balance": format_units(&wei.to_string(), 18)?,
                }))
            }
        }),
    });

    let c = cfg.clone();
    let p = policy.clone();
    tools.push(ToolDefinition {
        name: "evm_call".into(),
        description: "eth_call a contract (read-only). Provide to, data (calldata hex), optional from/block.".into(),
        parameters: json!({
            "type": "object",
            "properties": { "to": { "type": "string" }, "data": { "type": "string" }, "from": { "type": "string" }, "block": { "type": "string" } },
            "required": ["to", "data"], "additionalProperties": false
        }).as_object().cloned().unwrap_or_default(),
        risk: crate::types::RiskLevel::Read,
        timeout_ms: None,
        handler: handler(move |args, ctx| {
            let c = c.clone();
            let p = p.clone();
            async move {
                let to = args.get("to").and_then(Value::as_str).ok_or("to required")?;
                let data = args.get("data").and_then(Value::as_str).ok_or("data required")?;
                let mut call = json!({ "to": to, "data": data });
                if let Some(from) = args.get("from").and_then(Value::as_str) {
                    call["from"] = json!(from);
                }
                let block = args.get("block").and_then(Value::as_str).unwrap_or("latest");
                evm_rpc(&c, "eth_call", json!([call, block]), &p, Some(&ctx.signal)).await
            }
        }),
    });

    tools.push(ToolDefinition {
        name: "evm_encode_call".into(),
        description: "Encode EVM calldata from a function signature like \"transfer(address,uint256)\" + args. Returns 0x calldata.".into(),
        parameters: json!({
            "type": "object",
            "properties": { "signature": { "type": "string" }, "args": { "type": "array" } },
            "required": ["signature", "args"], "additionalProperties": false
        }).as_object().cloned().unwrap_or_default(),
        risk: crate::types::RiskLevel::Safe,
        timeout_ms: None,
        handler: handler(|args, _ctx| async move {
            let signature = args.get("signature").and_then(Value::as_str).ok_or("signature required")?;
            let call_args: Vec<Value> = args.get("args").and_then(Value::as_array).cloned().unwrap_or_default();
            encode_function_call(signature, &call_args).map(|s| json!(s))
        }),
    });

    tools.push(ToolDefinition {
        name: "evm_keccak256".into(),
        description: "Compute Keccak-256 of a string or 0x-hex byte string. Returns 0x32-byte hex.".into(),
        parameters: json!({
            "type": "object",
            "properties": { "input": { "type": "string" } },
            "required": ["input"], "additionalProperties": false
        }).as_object().cloned().unwrap_or_default(),
        risk: crate::types::RiskLevel::Safe,
        timeout_ms: None,
        handler: handler(|args, _ctx| async move {
            let s = args.get("input").and_then(Value::as_str).ok_or("input required")?;
            let bytes = if let Some(hex_part) = s.strip_prefix("0x") {
                hex::decode(hex_part).map_err(|e| e.to_string())?
            } else {
                s.as_bytes().to_vec()
            };
            Ok(json!(keccak256_hex(&bytes)))
        }),
    });

    tools.push(ToolDefinition {
        name: "evm_format_units".into(),
        description: "Convert integer base units to a decimal string (e.g. wei -> ether).".into(),
        parameters: json!({
            "type": "object",
            "properties": { "value": { "type": "string" }, "decimals": { "type": "integer", "minimum": 0, "maximum": 77 } },
            "required": ["value"], "additionalProperties": false
        }).as_object().cloned().unwrap_or_default(),
        risk: crate::types::RiskLevel::Safe,
        timeout_ms: None,
        handler: handler(|args, _ctx| async move {
            let value = args.get("value").and_then(Value::as_str).ok_or("value required")?;
            let decimals = args.get("decimals").and_then(Value::as_u64).unwrap_or(18) as u32;
            format_units(value, decimals).map(|s| json!(s))
        }),
    });

    tools.push(ToolDefinition {
        name: "evm_parse_units".into(),
        description: "Convert a decimal string to integer base units (e.g. ether -> wei).".into(),
        parameters: json!({
            "type": "object",
            "properties": { "value": { "type": "string" }, "decimals": { "type": "integer", "minimum": 0, "maximum": 77 } },
            "required": ["value"], "additionalProperties": false
        }).as_object().cloned().unwrap_or_default(),
        risk: crate::types::RiskLevel::Safe,
        timeout_ms: None,
        handler: handler(|args, _ctx| async move {
            let value = args.get("value").and_then(Value::as_str).ok_or("value required")?;
            let decimals = args.get("decimals").and_then(Value::as_u64).unwrap_or(18) as u32;
            parse_units(value, decimals).map(|n| json!(n.to_string()))
        }),
    });

    let c = cfg.clone();
    let p = policy.clone();
    tools.push(ToolDefinition {
        name: "evm_send_raw_transaction".into(),
        description: "Submit a PRE-SIGNED raw transaction. FINANCIAL. Requires approval + EVM_ALLOW_WRITE=1 + chain allowlist check.".into(),
        parameters: json!({
            "type": "object",
            "properties": { "signedTx": { "type": "string" } },
            "required": ["signedTx"], "additionalProperties": false
        }).as_object().cloned().unwrap_or_default(),
        risk: crate::types::RiskLevel::Financial,
        timeout_ms: None,
        handler: handler(move |args, ctx| {
            let c = c.clone();
            let p = p.clone();
            async move {
                if c.rpc_url.is_none() {
                    return Err("EVM_RPC_URL not configured".into());
                }
                if !c.allow_write {
                    return Err("EVM writes disabled (EVM_ALLOW_WRITE=0)".into());
                }
                let signed = args.get("signedTx").and_then(Value::as_str).ok_or("signedTx required")?.to_string();
                let ok = (ctx.request_approval)(
                    "submit EVM transaction".into(),
                    json!({ "signedTxPrefix": format!("{}...", &signed.chars().take(20).collect::<String>()) }),
                ).await;
                if !ok {
                    return Err("approval denied".into());
                }
                check_chain(&c, &p).await?;
                evm_rpc(&c, "eth_sendRawTransaction", json!([signed]), &p, Some(&ctx.signal)).await
            }
        }),
    });

    tools
}
