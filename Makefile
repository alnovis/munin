.PHONY: check check-local lint test tools secrets contracts eval

check: check-local
	cargo deny --locked check
	$(MAKE) secrets

check-local: lint test tools

lint:
	cargo fmt --all --check
	cargo clippy --locked --workspace --all-targets --all-features -- -D warnings

test:
	cargo test --locked

tools:
	cargo test --locked -p xtask

secrets:
	cargo xtask secrets

contracts:
	UPDATE_CONTRACTS=1 cargo test --locked --test cli --test mcp _contract

eval:
	cargo test --locked --test eval --release -- --nocapture

.PHONY: mutations
mutations:
	python3 scripts/mutations.py
