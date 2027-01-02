//! Magnus bindings for the Ruby extension tier: `Amath::Native` carries
//! the transport queries and the two parse requests as module functions, so
//! the extension hands Ruby the reply JSON without a C bridge in between.
//! Parse semantics stay in the engine; this module only moves bytes.

use magnus::{function, Error, Module, RString, Ruby};

use crate::transport;

fn abi_version() -> u32 {
    transport::ABI_VERSION
}

fn engine_version() -> String {
    transport::engine_version().to_owned()
}

/// The legacy raw-tree reply: the envelope JSON, or a magnus error when the
/// input is not a UTF-8 string.
fn parse_legacy_json(input: RString, decimal: RString) -> Result<String, Error> {
    Ok(transport::legacy_json(
        input.to_string()?.as_str(),
        decimal.to_string()?.as_str(),
    ))
}

/// The strict-policy reply: the artifact's default policy, the one the
/// amath gem's Ruby engine serves.
fn parse_strict_json(input: RString, decimal: RString) -> Result<String, Error> {
    Ok(transport::strict_json(
        input.to_string()?.as_str(),
        decimal.to_string()?.as_str(),
    ))
}

/// The bound-only strict-policy reply: the declared Rust binding output
/// without the raw or canonical trees.
fn parse_bound_json(input: RString, decimal: RString) -> Result<String, Error> {
    Ok(transport::bound_json(
        input.to_string()?.as_str(),
        decimal.to_string()?.as_str(),
    ))
}

/// The typed-model reply: the envelope JSON carrying the portable model.
#[cfg(feature = "models")]
fn parse_model_json(input: RString, decimal: RString) -> Result<String, Error> {
    Ok(transport::model_json(
        input.to_string()?.as_str(),
        decimal.to_string()?.as_str(),
    ))
}

/// The dialect P (`pma`) typed-model reply.
#[cfg(feature = "models")]
fn parse_pma_json(input: RString, decimal: RString) -> Result<String, Error> {
    Ok(transport::pma_json(
        input.to_string()?.as_str(),
        decimal.to_string()?.as_str(),
    ))
}

/// Defines `Amath::Native` on the running Ruby. `rb_define_module`
/// reuses the gem's `Amath` module when it is already defined.
pub fn init(ruby: &Ruby) -> Result<(), Error> {
    let native = ruby.define_module("Amath")?.define_module("Native")?;
    native.define_module_function("abi_version", function!(abi_version, 0))?;
    native.define_module_function("engine_version", function!(engine_version, 0))?;
    native.define_module_function("parse_strict_json", function!(parse_strict_json, 2))?;
    native.define_module_function("parse_bound_json", function!(parse_bound_json, 2))?;
    native.define_module_function("parse_legacy_json", function!(parse_legacy_json, 2))?;
    #[cfg(feature = "models")]
    native.define_module_function("parse_model_json", function!(parse_model_json, 2))?;
    #[cfg(feature = "models")]
    native.define_module_function("parse_pma_json", function!(parse_pma_json, 2))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn queries_match_the_transport() {
        assert_eq!(super::abi_version(), super::transport::ABI_VERSION);
        assert!(!super::engine_version().is_empty());
    }
}
