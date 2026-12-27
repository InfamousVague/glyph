# After any change: the Dart side written again, and the core's own tests.
.PHONY: core dart check
core:
	cargo run --quiet --bin bindings
	cargo test --quiet

# Asked from Dart, by the library Dart builds.
dart:
	cd dart && dart pub get && dart analyze --fatal-infos && dart test

# The rest of what CI looks at.
check:
	cargo fmt --check
	cargo clippy --quiet --locked --all-targets --all-features -- -D warnings
