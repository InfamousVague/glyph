//! Writes dart/lib/src/core.g.dart, the Dart side of the core. `make` runs it.
fn main() -> std::io::Result<()> {
    let dart = uplink_core::bindings::dart();
    std::fs::write(uplink_core::bindings::DART, &dart)?;
    let refused = uplink_core::bindings::refused(&dart);
    if refused.is_empty() { Ok(()) } else { Err(std::io::Error::other(format!("Dart refuses two of one name: {refused:?}"))) }
}
