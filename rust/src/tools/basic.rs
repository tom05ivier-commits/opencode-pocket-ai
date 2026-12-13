// SPDX-License-Identifier: LicenseRef-opencode-pocket-ai-1.0
// Copyright (c) 2026 Tomi Vier (Owner/CEO)

//! Basic safe tools. math_evaluate is a real parser, never eval.

use serde_json::{json, Value};
use uuid::Uuid;

use crate::tools::registry::{handler, ToolDefinition};

// ---- safe arithmetic expression parser (recursive descent) ----------------

struct Parser {
    src: Vec<char>,
    pos: usize,
}

impl Parser {
    fn new(src: &str) -> Self {
        Parser { src: src.chars().collect(), pos: 0 }
    }

    fn ws(&mut self) {
        while self.pos < self.src.len() && self.src[self.pos].is_whitespace() {
            self.pos += 1;
        }
    }

    fn peek_char(&mut self) -> Option<char> {
        self.ws();
        self.src.get(self.pos).copied()
    }

    fn eat(&mut self, s: &str) -> bool {
        self.ws();
        let chars: Vec<char> = s.chars().collect();
        if self.pos + chars.len() <= self.src.len() && self.src[self.pos..self.pos + chars.len()] == chars[..] {
            self.pos += chars.len();
            true
        } else {
            false
        }
    }

    fn parse(&mut self) -> Result<f64, String> {
        let v = self.expr()?;
        self.ws();
        if self.pos < self.src.len() {
            return Err(format!("unexpected token at {}", self.pos));
        }
        Ok(v)
    }

    fn expr(&mut self) -> Result<f64, String> {
        let mut v = self.term()?;
        loop {
            if self.eat("+") {
                v += self.term()?;
            } else if self.eat("-") {
                v -= self.term()?;
            } else {
                return Ok(v);
            }
        }
    }

    fn term(&mut self) -> Result<f64, String> {
        let mut v = self.factor()?;
        loop {
            if self.eat("*") {
                v *= self.factor()?;
            } else if self.eat("/") {
                v /= self.factor()?;
            } else if self.eat("%") {
                v %= self.factor()?;
            } else {
                return Ok(v);
            }
        }
    }

    fn factor(&mut self) -> Result<f64, String> {
        let base = self.unary()?;
        if self.eat("^") || self.eat("**") {
            return Ok(base.powf(self.factor()?));
        }
        Ok(base)
    }

    fn unary(&mut self) -> Result<f64, String> {
        if self.eat("-") {
            return Ok(-self.unary()?);
        }
        if self.eat("+") {
            return self.unary();
        }
        self.atom()
    }

    fn atom(&mut self) -> Result<f64, String> {
        self.ws();
        if self.eat("(") {
            let v = self.expr()?;
            if !self.eat(")") {
                return Err("missing )".into());
            }
            return Ok(v);
        }
        let Some(c) = self.peek_char() else { return Err(format!("unexpected character at {}", self.pos)) };
        if c.is_ascii_digit() || c == '.' {
            let start = self.pos;
            while self.pos < self.src.len() && (self.src[self.pos].is_ascii_digit() || self.src[self.pos] == '.') {
                self.pos += 1;
            }
            if self.pos < self.src.len() && (self.src[self.pos] == 'e' || self.src[self.pos] == 'E') {
                self.pos += 1;
                if self.pos < self.src.len() && (self.src[self.pos] == '+' || self.src[self.pos] == '-') {
                    self.pos += 1;
                }
                while self.pos < self.src.len() && self.src[self.pos].is_ascii_digit() {
                    self.pos += 1;
                }
            }
            let text: String = self.src[start..self.pos].iter().collect();
            return text.parse::<f64>().map_err(|_| format!("invalid number: {text}"));
        }
        if c.is_alphabetic() || c == '_' {
            let start = self.pos;
            while self.pos < self.src.len() && (self.src[self.pos].is_alphanumeric() || self.src[self.pos] == '_') {
                self.pos += 1;
            }
            let name: String = self.src[start..self.pos].iter().collect();
            if self.eat("(") {
                let mut args: Vec<f64> = Vec::new();
                if self.peek_char() != Some(')') {
                    args.push(self.expr()?);
                    while self.eat(",") {
                        args.push(self.expr()?);
                    }
                }
                if !self.eat(")") {
                    return Err("missing )".into());
                }
                return call_func(&name, &args).ok_or_else(|| format!("unknown function: {name}"));
            }
            return match name.as_str() {
                "pi" => Ok(std::f64::consts::PI),
                "e" => Ok(std::f64::consts::E),
                "tau" => Ok(std::f64::consts::TAU),
                _ => Err(format!("unknown identifier: {name}")),
            };
        }
        Err(format!("unexpected token: {c}"))
    }
}

fn arg(a: &[f64], i: usize) -> f64 {
    a.get(i).copied().unwrap_or(f64::NAN)
}

fn call_func(name: &str, a: &[f64]) -> Option<f64> {
    Some(match name {
        "abs" => arg(a, 0).abs(),
        "sqrt" => arg(a, 0).sqrt(),
        "cbrt" => arg(a, 0).cbrt(),
        "sin" => arg(a, 0).sin(),
        "cos" => arg(a, 0).cos(),
        "tan" => arg(a, 0).tan(),
        "asin" => arg(a, 0).asin(),
        "acos" => arg(a, 0).acos(),
        "atan" => arg(a, 0).atan(),
        "atan2" => arg(a, 0).atan2(arg(a, 1)),
        "exp" => arg(a, 0).exp(),
        "log" => arg(a, 0).ln(),
        "log2" => arg(a, 0).log2(),
        "log10" => arg(a, 0).log10(),
        "pow" => arg(a, 0).powf(arg(a, 1)),
        "min" => a.iter().copied().fold(f64::INFINITY, f64::min),
        "max" => a.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        "floor" => arg(a, 0).floor(),
        "ceil" => arg(a, 0).ceil(),
        "round" => arg(a, 0).round(),
        "trunc" => arg(a, 0).trunc(),
        "sign" => arg(a, 0).signum(),
        "hypot" => arg(a, 0).hypot(arg(a, 1)),
        _ => return None,
    })
}

pub fn evaluate_math(expr: &str) -> Result<f64, String> {
    let v = Parser::new(expr).parse()?;
    if !v.is_finite() {
        return Err("result is not finite".into());
    }
    Ok(v)
}

// ---- tools ----------------------------------------------------------------

fn empty_object() -> Value {
    json!({ "type": "object", "properties": {}, "additionalProperties": false })
}

pub fn basic_tools() -> Vec<ToolDefinition> {
    vec![
        ToolDefinition {
            name: "echo".into(),
            description: "Return the provided text unchanged. Useful for testing.".into(),
            parameters: json!({ "type": "object", "properties": { "text": { "type": "string" } }, "required": ["text"], "additionalProperties": false }).as_object().cloned().unwrap_or_default(),
            risk: crate::types::RiskLevel::Safe,
            timeout_ms: None,
            handler: handler(|args, _ctx| async move {
                Ok(json!(args.get("text").and_then(Value::as_str).unwrap_or("")))
            }),
        },
        ToolDefinition {
            name: "now".into(),
            description: "Current time. Returns ISO-8601 UTC string and epoch milliseconds.".into(),
            parameters: empty_object().as_object().cloned().unwrap_or_default(),
            risk: crate::types::RiskLevel::Safe,
            timeout_ms: None,
            handler: handler(|_args, _ctx| async move {
                let now = chrono::Utc::now();
                Ok(json!({
                    "iso": now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                    "epochMs": now.timestamp_millis(),
                }))
            }),
        },
        ToolDefinition {
            name: "uuid".into(),
            description: "Generate a random UUID v4.".into(),
            parameters: empty_object().as_object().cloned().unwrap_or_default(),
            risk: crate::types::RiskLevel::Safe,
            timeout_ms: None,
            handler: handler(|_args, _ctx| async move { Ok(json!(Uuid::new_v4().to_string())) }),
        },
        ToolDefinition {
            name: "random_int".into(),
            description: "Cryptographically secure random integer in [min, max].".into(),
            parameters: json!({ "type": "object", "properties": { "min": { "type": "integer" }, "max": { "type": "integer" } }, "required": ["min", "max"], "additionalProperties": false }).as_object().cloned().unwrap_or_default(),
            risk: crate::types::RiskLevel::Safe,
            timeout_ms: None,
            handler: handler(|args, _ctx| async move {
                let min = args.get("min").and_then(Value::as_i64).ok_or("min required")?;
                let max = args.get("max").and_then(Value::as_i64).ok_or("max required")?;
                if min > max {
                    return Err("invalid range".into());
                }
                use rand::Rng;
                let mut rng = rand::thread_rng();
                Ok(json!(rng.gen_range(min..=max)))
            }),
        },
        ToolDefinition {
            name: "sleep".into(),
            description: "Wait N milliseconds (max 30000). Useful for pacing.".into(),
            parameters: json!({ "type": "object", "properties": { "ms": { "type": "integer", "minimum": 0, "maximum": 30000 } }, "required": ["ms"], "additionalProperties": false }).as_object().cloned().unwrap_or_default(),
            risk: crate::types::RiskLevel::Safe,
            timeout_ms: Some(35_000),
            handler: handler(|args, _ctx| async move {
                let ms = args.get("ms").and_then(Value::as_u64).ok_or("ms required")?.min(30_000);
                tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
                Ok(json!({ "sleptMs": ms }))
            }),
        },
        ToolDefinition {
            name: "math_evaluate".into(),
            description: "Evaluate an arithmetic expression safely. Operators + - * / % ^, parens, functions (sqrt, sin, cos, tan, abs, min, max, pow, log, exp, floor, ceil, round, ...), constants pi, e, tau. No eval().".into(),
            parameters: json!({ "type": "object", "properties": { "expression": { "type": "string" } }, "required": ["expression"], "additionalProperties": false }).as_object().cloned().unwrap_or_default(),
            risk: crate::types::RiskLevel::Safe,
            timeout_ms: None,
            handler: handler(|args, _ctx| async move {
                let expr = args.get("expression").and_then(Value::as_str).ok_or("expression required")?;
                Ok(json!(evaluate_math(expr)?))
            }),
        },
        ToolDefinition {
            name: "json_parse".into(),
            description: "Parse a JSON string and return the value.".into(),
            parameters: json!({ "type": "object", "properties": { "text": { "type": "string" } }, "required": ["text"], "additionalProperties": false }).as_object().cloned().unwrap_or_default(),
            risk: crate::types::RiskLevel::Safe,
            timeout_ms: None,
            handler: handler(|args, _ctx| async move {
                let text = args.get("text").and_then(Value::as_str).ok_or("text required")?;
                serde_json::from_str::<Value>(text).map_err(|e| e.to_string())
            }),
        },
    ]
}
