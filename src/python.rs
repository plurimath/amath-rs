//! PyO3 bindings for the CPython extension tier: the `_latexmath_native`
//! module carries the transport queries and the two parse requests, so the
//! interpreter receives the reply JSON without a C bridge in between.
//! Parse semantics stay in the engine; this module only moves bytes.

use pyo3::prelude::*;

use crate::transport;

/// The legacy raw-tree reply: the envelope JSON.
#[pyfunction]
fn parse_legacy_json(input: &str, decimal: &str) -> String {
    transport::legacy_json(input, decimal)
}

/// The typed-model reply: the envelope JSON carrying the portable model.
#[cfg(feature = "models")]
/// The strict-policy reply: the artifact's default policy (the package's
/// parse_raw / parse_grammar surface).
#[pyfunction]
fn parse_strict_json(input: &str, decimal: &str) -> String {
    transport::strict_json(input, decimal)
}

#[pyfunction]
fn parse_model_json(input: &str, decimal: &str) -> String {
    transport::model_json(input, decimal)
}

/// The dialect P (`pma`) typed-model reply.
#[cfg(feature = "models")]
#[pyfunction]
fn parse_pma_json(input: &str, decimal: &str) -> String {
    transport::pma_json(input, decimal)
}

/// The transport queries, mirroring the magnus tier's module functions.
#[pyfunction]
fn abi_version() -> u32 {
    transport::ABI_VERSION
}

#[pyfunction]
fn engine_version() -> String {
    transport::engine_version().to_owned()
}

/// Defines the transport functions on the extension's module, the way the
/// magnus tier defines `Amath::Native`.
pub fn init(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_wrapped(wrap_pyfunction!(abi_version))?;
    module.add_wrapped(wrap_pyfunction!(engine_version))?;
    module.add_wrapped(wrap_pyfunction!(parse_strict_json))?;
    module.add_wrapped(wrap_pyfunction!(parse_legacy_json))?;
    #[cfg(feature = "models")]
    module.add_wrapped(wrap_pyfunction!(parse_model_json))?;
    #[cfg(feature = "models")]
    module.add_wrapped(wrap_pyfunction!(parse_pma_json))?;
    Ok(())
}
