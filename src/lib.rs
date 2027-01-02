//! Parse shared PARG artifacts to raw stage trees. No typed model or writer API.
#[cfg(feature = "ffi")]
pub mod ffi;
mod languages;
#[cfg(feature = "python")]
pub mod python;
#[cfg(feature = "ruby")]
pub mod ruby;
#[cfg(any(feature = "python", feature = "ruby"))]
pub(crate) mod transport;
#[cfg(feature = "wasm")]
pub mod wasm;
#[cfg(feature="models")]
#[rustfmt::skip]
pub mod generated;
#[cfg(feature = "models")]
pub mod pma;
mod replay;
#[cfg(feature = "models")]
pub mod typed;
use parsanol::parg::bindings_artifact::PargBindingsArtifact;
use parsanol::{PargArtifact, PargError};
use serde_json::Value;
use std::{
    collections::HashMap,
    fmt,
    sync::{Arc, OnceLock},
};

pub const LANGUAGE: &str = "asciimath";
pub const ENGINE: &str = "parsanol-rust-native/0.20.7";

#[derive(Debug)]
pub enum Error {
    Runtime(PargError),
    UnsupportedDecimal(String),
    NoFormula,
    MissingCapture(&'static str),
    InvalidWrappers(serde_json::Error),
    Resource(&'static str),
}
impl From<PargError> for Error {
    fn from(e: PargError) -> Self {
        Self::Runtime(e)
    }
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Runtime(e) => write!(f, "{e}"),
            Self::UnsupportedDecimal(s) => write!(f, "unsupported decimal marker {s:?}"),
            Self::NoFormula => write!(f, "input has no formula"),
            Self::MissingCapture(s) => write!(f, "artifact lacks capture {s}"),
            Self::InvalidWrappers(e) => write!(f, "invalid wrapper table: {e}"),
            Self::Resource(what) => write!(f, "engine resource unavailable: {what}"),
        }
    }
}
impl std::error::Error for Error {}
impl Error {
    /// UTF-8 byte offset in the preprocessed grammar input; never caller-coordinate remapping.
    ///
    /// AsciiMath has no stage preprocessing (`languages::stage_language("asciimath").preprocess`
    /// is `None`), so for this crate the grammar input is the caller input and this is also the
    /// caller-input UTF-8 byte offset. It is NOT the legacy Plurimath testsuite `error.index`,
    /// which counts characters in Plurimath's own preprocessed text (that facade rewrites
    /// `{:` `:}` `(:` `:)` to U+2112 U+211B U+1455 U+1450, so e.g. `{:a/` fails at byte 3 here
    /// and at character 2 there; both locate the same `/`).
    pub fn byte_offset(&self) -> Option<usize> {
        match self {
            Self::Runtime(PargError::ParseWire { offset, .. }) => Some(*offset),
            _ => None,
        }
    }
}

/// Raw tree slices refer to `parsed_input`, which may differ from the caller input.
#[derive(Debug, Clone)]
pub struct Parsed {
    pub input: String,
    pub parsed_input: String,
    pub decimal: String,
    pub tree: Value,
    /// Declared Rust binding output; a bound JSON map, not a typed Lutaml model.
    pub bound: Value,
}
impl Parsed {
    /// Canonical tagged stage JSON, preserving UTF-8 byte and character offsets.
    pub fn canonical(&self) -> Value {
        let language = languages::stage_language(LANGUAGE);
        let renames = language
            .renames
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect();
        replay::dump_canonical(&self.tree, &self.parsed_input, &renames)
    }
}

/// Reusable verified grammar and declared Rust bindings. Construction checks
/// artifact checksums once per process; every `Parser` is a cheap handle to
/// the process-wide loaded grammar, so parses never rebuild the artifact.
#[derive(Clone)]
pub struct Parser {
    inner: Arc<ParserInner>,
}

struct ParserInner {
    artifact: PargArtifact,
    bindings: PargBindingsArtifact,
    wrappers: Option<HashMap<String, String>>,
}

static SHARED_PARSER: OnceLock<Result<Arc<ParserInner>, ()>> = OnceLock::new();

#[cfg(test)]
static PARSER_LOADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn load_parser() -> Result<ParserInner, Error> {
    #[cfg(test)]
    PARSER_LOADS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let artifact = PargArtifact::from_json(include_str!("../artifacts/asciimath.json"))?;
    let bindings = PargBindingsArtifact::from_json(
        include_str!("../artifacts/asciimath.bindings.rs.json"),
        Some("rs"),
    )?;
    let wrappers = Some(
        serde_json::from_value(
            serde_json::from_str::<Value>(include_str!("../artifacts/asciimath.wrappers.json"))
                .map_err(Error::InvalidWrappers)?["wrappers"]
                .clone(),
        )
        .map_err(Error::InvalidWrappers)?,
    );
    Ok(ParserInner {
        artifact,
        bindings,
        wrappers,
    })
}

/// The parg walker recurses per repetition item, so a long flat sum (the
/// normalized grammar parses a chain as one repetition) can exhaust the
/// host thread's machine stack before the grammar's recursion limit
/// applies — a Ruby gem parses 5,000-term sums natively, and a stack
/// overflow inside a magnus/PyO3 call aborts the host. The parse runs on
/// a dedicated thread with a large stack instead, the parsanol
/// ruby-ffi `compile_program_on_big_stack` precedent. wasm has no thread
/// support and parses inline on its managed stack.
const BIG_STACK: usize = 256 * 1024 * 1024;

pub(crate) fn parse_on_big_stack<T, F>(task: F) -> Result<T, Error>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    #[cfg(target_arch = "wasm32")]
    return Ok(task());
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::thread::Builder::new()
            .stack_size(BIG_STACK)
            .spawn(task)
            .map_err(|_| Error::Resource("cannot start the parse worker"))?
            .join()
            .map_err(|_| Error::Resource("the parse worker panicked"))
    }
}
impl Parser {
    pub fn new() -> Result<Self, Error> {
        let inner = match SHARED_PARSER.get_or_init(|| load_parser().map(Arc::new).map_err(|_| ()))
        {
            Ok(inner) => Arc::clone(inner),
            // Embedded artifacts only fail at load time; reproduce the same
            // deterministic construction error on every call.
            Err(()) => Arc::new(load_parser()?),
        };
        Ok(Self { inner })
    }
    pub fn parse(&self, input: &str) -> Result<Parsed, Error> {
        self.parse_with_decimal(input, ".")
    }
    pub fn parse_with_decimal(&self, input: &str, decimal: &str) -> Result<Parsed, Error> {
        let parser = self.clone();
        let input = input.to_owned();
        let decimal = decimal.to_owned();
        parse_on_big_stack(move || parser.parse_with_decimal_inline(&input, &decimal))
            .and_then(|parsed| parsed)
    }
    pub(crate) fn parse_with_decimal_inline(
        &self,
        input: &str,
        decimal: &str,
    ) -> Result<Parsed, Error> {
        self.parse_with_policy(
            input,
            decimal,
            parsanol::portable::parser::ParserCompatibility::Strict,
        )
    }
    /// Legacy stage policy, preserving the producer's diagnostic boundary.
    /// Error offsets refer to preprocessed input, like the raw Ruby producer.
    pub fn parse_legacy(&self, input: &str) -> Result<Parsed, Error> {
        self.parse_legacy_with_decimal(input, ".")
    }
    pub fn parse_legacy_with_decimal(&self, input: &str, decimal: &str) -> Result<Parsed, Error> {
        let parser = self.clone();
        let input = input.to_owned();
        let decimal = decimal.to_owned();
        parse_on_big_stack(move || parser.parse_legacy_with_decimal_inline(&input, &decimal))
            .and_then(|parsed| parsed)
    }
    pub(crate) fn parse_legacy_with_decimal_inline(
        &self,
        input: &str,
        decimal: &str,
    ) -> Result<Parsed, Error> {
        let native = self.parse_with_policy(
            input,
            decimal,
            parsanol::portable::parser::ParserCompatibility::Strict,
        );
        if matches!(&native, Err(Error::Runtime(PargError::ParseWire { .. }))) {
            let causal = self.parse_with_policy(
                input,
                decimal,
                parsanol::portable::parser::ParserCompatibility::Parslet,
            );
            if matches!(&causal, Err(Error::Runtime(PargError::ParseWire { .. }))) {
                return causal;
            }
        }
        native
    }
    fn parse_with_policy(
        &self,
        input: &str,
        decimal: &str,
        policy: parsanol::portable::parser::ParserCompatibility,
    ) -> Result<Parsed, Error> {
        let lang = languages::stage_language(LANGUAGE);
        let entry = lang
            .decimal_entries
            .iter()
            .find(|(d, _)| *d == decimal)
            .map(|(_, e)| *e)
            .ok_or_else(|| Error::UnsupportedDecimal(decimal.to_string()))?;
        let parsed_input = match lang.preprocess {
            Some(preprocess) => preprocess(input).ok_or(Error::NoFormula)?,
            None => input.to_string(),
        };
        let shape =
            self.inner
                .artifact
                .parse_shape_with_compatibility(entry, &parsed_input, policy)?;
        // Apply authoritative bindings even for the asciimath root mapping.
        let bound = self
            .inner
            .bindings
            .apply(&self.inner.artifact, entry, &shape)?;
        let raw_source = if lang.bindings { &bound } else { &shape };
        let tree = raw_source
            .get(lang.capture)
            .ok_or(Error::MissingCapture(lang.capture))?;
        let unwrapped =
            languages::unwrap(tree, self.inner.wrappers.as_ref().unwrap(), &parsed_input);
        let tree = languages::renest(&unwrapped, &parsed_input);
        Ok(Parsed {
            input: input.to_string(),
            parsed_input,
            decimal: decimal.to_string(),
            tree,
            bound,
        })
    }
}
const _: () = {
    fn assert_send_sync<T: Send + Sync>() {}
    let _ = assert_send_sync::<Parser>;
};

pub fn parse(input: &str) -> Result<Parsed, Error> {
    Parser::new()?.parse(input)
}

/// Parse using the stage producer's explicit legacy raw policy.
pub fn parse_legacy(input: &str) -> Result<Parsed, Error> {
    Parser::new()?.parse_legacy(input)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    #[test]
    fn repeated_parses_reuse_the_process_wide_parser() {
        let parser = Parser::new().unwrap();
        let loads = PARSER_LOADS.load(Ordering::SeqCst);
        assert_eq!(
            loads, 1,
            "the embedded grammar artifact loads once per process"
        );
        assert!(Arc::ptr_eq(&parser.inner, &Parser::new().unwrap().inner));

        let expected = parser.parse_legacy("x + 1").unwrap();
        for _ in 0..3 {
            let legacy = parser.parse_legacy_with_decimal("x + 1", ".").unwrap();
            let fresh = Parser::new().unwrap().parse_legacy("x + 1").unwrap();
            for parsed in [&legacy, &fresh] {
                assert_eq!(parsed.input, expected.input);
                assert_eq!(parsed.parsed_input, expected.parsed_input);
                assert_eq!(parsed.decimal, expected.decimal);
                assert_eq!(parsed.tree, expected.tree);
                assert_eq!(parsed.bound, expected.bound);
            }
        }

        let strict = parser.parse("x + 1").unwrap();
        let free_strict = super::parse("x + 1").unwrap();
        assert_eq!(strict.tree, free_strict.tree);
        assert_eq!(strict.bound, free_strict.bound);
        assert_eq!(super::parse_legacy("x + 1").unwrap().tree, expected.tree);
        assert_eq!(PARSER_LOADS.load(Ordering::SeqCst), loads);
    }
}
