//! The binding transport shared by the magnus (Ruby) and PyO3 (Python)
//! bindings: one envelope builder per request, so every host sees the same
//! JSON for the same input. A reply is always a JSON object; `ok` is false
//! when the engine refused the input, and `error` then names the category,
//! the message and the offsets the producer reports. The C ABI (`ffi`)
//! keeps its own v1 reply unchanged.
//!
//! AsciiMath has no stage preprocessing, so the grammar input is the caller
//! input and one byte offset addresses both; `parse_legacy_json` keeps the
//! legacy policy's entry point and envelope shape it shares with latexmath.
use serde_json::{json, Value};

pub const ABI_VERSION: u32 = 1;

/// The raw-tree boundary: `text` is the grammar input, `tree` the canonical
/// tagged raw tree whose slice offsets address `text`, `bound` the declared
/// Rust binding output. The parse, the envelope build and the parsed tree's
/// recursive Drop all run on the engine's big-stack worker; only the reply
/// String crosses back to the host thread. The two policies are the two
/// parse entries the hosts name: `strict_json` is the artifact's default
/// policy (the amath gem's Ruby engine), `legacy_json` the stage policy
/// with its Parslet reparse on refusal (the producer's diagnostic
/// boundary, amath-py's parse_legacy_raw).
fn raw_json(input: &str, decimal: &str, policy: Policy) -> String {
    let parser = match crate::Parser::new() {
        Ok(parser) => parser,
        Err(error) => return error_envelope(&error).to_string(),
    };
    let input = input.to_owned();
    let decimal = decimal.to_owned();
    crate::parse_on_big_stack(move || {
        let parsed = match policy {
            Policy::Strict => parser.parse_with_decimal_inline(&input, &decimal),
            Policy::Legacy => parser.parse_legacy_with_decimal_inline(&input, &decimal),
        };
        match parsed {
            Ok(parsed) => json!({
                "abi_version": ABI_VERSION,
                "ok": true,
                "input": parsed.input,
                "text": parsed.parsed_input,
                "decimal": parsed.decimal,
                "tree": parsed.canonical(),
                "legacy_tree": parsed.tree,
                "bound": parsed.bound,
            }),
            Err(error) => error_envelope(&error),
        }
        .to_string()
    })
    .unwrap_or_else(|_| internal_error().to_string())
}

/// The parse policy a host names explicitly.
#[derive(Clone, Copy)]
enum Policy {
    Strict,
    Legacy,
}

pub fn strict_json(input: &str, decimal: &str) -> String {
    raw_json(input, decimal, Policy::Strict)
}

pub fn legacy_json(input: &str, decimal: &str) -> String {
    raw_json(input, decimal, Policy::Legacy)
}

/// The bound-only strict-policy boundary: `bound` is the same declared Rust
/// binding output `strict_json` reports, without the raw or canonical trees.
/// Hosts reading only the binding output (the amath gem's native
/// `parse_bound` and `parse_model`) skip canonicalising the tree and
/// serialising it on every parse; refusals keep the error envelope shape.
pub fn bound_json(input: &str, decimal: &str) -> String {
    let parser = match crate::Parser::new() {
        Ok(parser) => parser,
        Err(error) => return error_envelope(&error).to_string(),
    };
    let input = input.to_owned();
    let decimal = decimal.to_owned();
    crate::parse_on_big_stack(move || {
        match parser.parse_with_decimal_inline(&input, &decimal) {
            Ok(parsed) => json!({
                "abi_version": ABI_VERSION,
                "ok": true,
                "bound": parsed.bound,
            }),
            Err(error) => error_envelope(&error),
        }
        .to_string()
    })
    .unwrap_or_else(|_| internal_error().to_string())
}

/// The typed model as the declared portable JSON of the generated codec.
#[cfg(feature = "models")]
pub fn model_json(input: &str, decimal: &str) -> String {
    let parser = match crate::Parser::new() {
        Ok(parser) => parser,
        Err(error) => return error_envelope(&error).to_string(),
    };
    let input = input.to_owned();
    let decimal = decimal.to_owned();
    crate::parse_on_big_stack(move || model_reply(&parser, &input, &decimal).to_string())
        .unwrap_or_else(|_| internal_error().to_string())
}

#[cfg(feature = "models")]
fn model_reply(parser: &crate::Parser, input: &str, decimal: &str) -> Value {
    match parser.parse_model(input, decimal) {
        Ok(model) => match crate::typed::to_portable_json(&model) {
            Ok(model) => json!({
                "abi_version": ABI_VERSION,
                "ok": true,
                "model": serde_json::from_str::<Value>(&model).expect("generated JSON codec"),
            }),
            Err(e) => model_error(&e.to_string()),
        },
        Err(e) => match e {
            crate::typed::ModelError::Parse(error) => error_envelope(&error),
            error @ crate::typed::ModelError::Codec(_) => model_error(&error.to_string()),
        },
    }
}

/// The dialect P (`pma`) typed model; explicit, never selected implicitly.
#[cfg(feature = "models")]
pub fn pma_json(input: &str, decimal: &str) -> String {
    let input = input.to_owned();
    let decimal = decimal.to_owned();
    crate::parse_on_big_stack(move || {
        match crate::pma::parse_model(&input, &decimal) {
            Ok(model) => match crate::pma::to_portable_json(&model) {
                Ok(model) => json!({
                    "abi_version": ABI_VERSION,
                    "ok": true,
                    "model": serde_json::from_str::<Value>(&model).expect("generated JSON codec"),
                }),
                Err(e) => model_error(&e.to_string()),
            },
            Err(e) => pma_error_envelope(&e),
        }
        .to_string()
    })
    .unwrap_or_else(|_| internal_error().to_string())
}

pub fn engine_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// A refusal in the envelope every host decodes the same way.
pub fn error_envelope(error: &crate::Error) -> Value {
    let resource = match error {
        crate::Error::Runtime(parsanol::parg::PargError::RecursionLimitExceeded {
            depth,
            max_depth,
        }) => Some(("recursion_limit", *depth, *max_depth)),
        crate::Error::Runtime(parsanol::parg::PargError::CallDepthLimitExceeded {
            depth,
            max_depth,
        }) => Some(("call_depth_limit", *depth, *max_depth)),
        _ => None,
    };
    if let Some((category, depth, max_depth)) = resource {
        return json!({"abi_version":ABI_VERSION,"ok":false,"error":{"category":category,"depth":depth,"max_depth":max_depth,"message":error.to_string(),"byte_offset":null,"offset_source":"preprocessed_input"}});
    }
    let (category, offset) = match error {
        crate::Error::UnsupportedDecimal(_) => ("invalid_argument", None),
        _ => ("parse_error", error.byte_offset()),
    };
    json!({"abi_version":ABI_VERSION,"ok":false,"error":{"category":category,"message":error.to_string(),"byte_offset":offset,"grammar_byte_offset":offset,"offset_source":"preprocessed_input"}})
}

#[cfg(feature = "models")]
fn pma_error_envelope(error: &crate::pma::PmaError) -> Value {
    match error {
        crate::pma::PmaError::Refused(refusal) => json!({
            "abi_version": ABI_VERSION,
            "ok": false,
            "error": {
                "category": refusal.category,
                "message": error.to_string(),
                "byte_offset": refusal.byte_offset,
                "grammar_byte_offset": refusal.byte_offset,
                "offset_source": "preprocessed_input",
            }
        }),
        crate::pma::PmaError::UnsupportedDecimal(_) => {
            json!({"abi_version":ABI_VERSION,"ok":false,"error":{"category":"invalid_argument","message":error.to_string(),"byte_offset":null,"offset_source":"preprocessed_input"}})
        }
        crate::pma::PmaError::Resource(_) => {
            json!({"abi_version":ABI_VERSION,"ok":false,"error":{"category":"recursion_limit","message":error.to_string(),"byte_offset":null,"offset_source":"preprocessed_input"}})
        }
        other => model_error(&other.to_string()),
    }
}

#[cfg(feature = "models")]
fn model_error(message: &str) -> Value {
    json!({"abi_version":ABI_VERSION,"ok":false,"error":{"category":"model_error","message":message,"byte_offset":null,"offset_source":"preprocessed_input"}})
}

fn internal_error() -> Value {
    json!({"abi_version":ABI_VERSION,"ok":false,"error":{"category":"internal_error","message":"native operation panicked"}})
}

#[cfg(test)]
mod tests {
    use super::*;

    // Both policies answer the same envelope shape; the legacy policy
    // reparses refusals with Parslet memo decisions, so only refusals can
    // part, never acceptance of valid input.
    #[test]
    fn both_policies_parse_valid_input_identically() {
        for input in ["a+b", "x^2", "1,5"] {
            let strict: Value = serde_json::from_str(&strict_json(input, ".")).unwrap();
            let legacy: Value = serde_json::from_str(&legacy_json(input, ".")).unwrap();
            assert_eq!(strict["ok"], true, "{input}");
            assert_eq!(legacy["legacy_tree"], strict["legacy_tree"], "{input}");
        }
    }

    #[test]
    fn legacy_reply_carries_the_raw_boundary() {
        let reply: Value = serde_json::from_str(&legacy_json("a+b", ".")).unwrap();
        assert_eq!(reply["abi_version"], ABI_VERSION);
        assert_eq!(reply["ok"], true);
        assert_eq!(reply["text"], "a+b");
    }

    #[test]
    fn bound_reply_carries_only_the_binding_output() {
        for input in ["a+b", "x^2", "sinh x_1.5"] {
            let strict: Value = serde_json::from_str(&strict_json(input, ".")).unwrap();
            let bound: Value = serde_json::from_str(&bound_json(input, ".")).unwrap();
            assert_eq!(bound["abi_version"], ABI_VERSION);
            assert_eq!(bound["ok"], true);
            assert_eq!(bound["bound"], strict["bound"], "{input}");
            assert!(bound.get("tree").is_none(), "{input}");
            assert!(bound.get("legacy_tree").is_none(), "{input}");
        }
    }

    #[test]
    fn bound_refusals_match_strict_refusals() {
        for input in ["a/", "x"] {
            let strict: Value = serde_json::from_str(&strict_json(input, ";")).unwrap();
            let bound: Value = serde_json::from_str(&bound_json(input, ";")).unwrap();
            assert_eq!(bound["ok"], strict["ok"], "{input}");
            assert_eq!(bound["error"], strict["error"], "{input}");
        }
    }

    #[test]
    fn legacy_refusal_reports_the_byte_offset() {
        // The dialect L grammar is permissive enough to parse many odd
        // inputs; a refusal needs input no rule covers at all.
        let reply: Value = serde_json::from_str(&legacy_json("a/", ".")).unwrap();
        assert_eq!(reply["ok"], false);
        assert_eq!(reply["error"]["category"], "parse_error");
        assert!(reply["error"]["byte_offset"].is_u64());
    }

    #[test]
    fn an_unsupported_decimal_is_an_invalid_argument() {
        let reply: Value = serde_json::from_str(&legacy_json("a", ";")).unwrap();
        assert_eq!(reply["ok"], false);
        assert_eq!(reply["error"]["category"], "invalid_argument");
    }

    #[cfg(feature = "models")]
    #[test]
    fn model_reply_carries_the_portable_model() {
        let reply: Value = serde_json::from_str(&model_json("a+b", ".")).unwrap();
        assert_eq!(reply["ok"], true);
        assert!(reply["model"].is_object());
    }

    #[cfg(feature = "models")]
    #[test]
    fn pma_reply_carries_the_pma_model() {
        let reply: Value = serde_json::from_str(&pma_json("ustd(1.230, 0.004)", ".")).unwrap();
        assert_eq!(reply["ok"], true);
        assert!(reply["model"].is_object());
    }

    #[cfg(feature = "models")]
    #[test]
    fn a_pma_refusal_names_its_category() {
        let reply: Value = serde_json::from_str(&pma_json("x", ".")).unwrap();
        assert_eq!(reply["ok"], false);
        assert_eq!(reply["error"]["category"], "no-production");
        assert!(reply["error"]["byte_offset"].is_u64());
    }

    #[cfg(feature = "models")]
    #[test]
    fn pma_decimal_is_an_invalid_argument() {
        let reply: Value = serde_json::from_str(&pma_json("x", ",")).unwrap();
        assert_eq!(reply["ok"], false);
        assert_eq!(reply["error"]["category"], "invalid_argument");
    }

    // A long flat sum parses as one repetition, so its length costs stack
    // on the walker: 1,000 terms already overflow an 8 MiB host thread
    // without the worker, and the debug-build parse is quadratic in the
    // term count, so the 5,000-term contract stays with the Ruby gem's
    // release-profile suite. The reply is asserted as text because its
    // canonical tree nests deeper than a host thread can drop a
    // materialized Value on.
    #[test]
    fn a_long_flat_sum_parses_on_the_big_stack_worker() {
        let input = std::iter::repeat_n("x", 1000)
            .collect::<Vec<_>>()
            .join(" + ");
        let reply = legacy_json(&input, ".");
        assert!(reply.contains(r#""ok":true"#), "{}", &reply[..80]);
        assert!(reply.contains(r#""text":"x + x"#));
    }
}
