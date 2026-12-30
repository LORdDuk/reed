mod preflight;
mod schema;
mod script;
pub(crate) use script::{script_marker, validate_transform};
mod transpiler;
pub use preflight::{preview, preview_with_cancel, Preview};

#[cfg(feature = "legado-js")]
pub(crate) mod sandbox;

pub(crate) fn check_enabled(expr: &str) -> crate::Result<()> {
    if expr.is_empty() {
        return Ok(());
    }
    #[cfg(feature = "legado-js")]
    {
        sandbox::compile(expr)
    }
    #[cfg(not(feature = "legado-js"))]
    {
        Err(crate::SourceError::ScriptDisabled)
    }
}
