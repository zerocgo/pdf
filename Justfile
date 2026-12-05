set shell := ["bash", "-euo", "pipefail", "-c"]

# Regenerate Go bindings from rust/native/src/lib.rs
gen:
    cargo run --release -p codegen

# Verify generated Go bindings are up to date
gen-check:
    cargo run --release -p codegen
    git diff --exit-code -- pdf_gen.go pdf_abi_test.go

# Format Rust, Go, TOML, and Nix sources
fmt:
    cargo fmt --all
    gofumpt -w .
    tombi format --offline Cargo.toml rust/*/Cargo.toml rust-toolchain.toml rustfmt.toml clippy.toml
    treefmt --no-cache devenv.nix

# Run Rust and Go linters and cross-compilation checks
lint:
    cargo fmt --all --check
    cargo clippy --workspace --all-targets -- -D warnings
    CGO_ENABLED=0 go vet ./...
    CGO_ENABLED=0 golangci-lint run ./...
    CGO_ENABLED=0 GOOS=darwin GOARCH=arm64 go build ./...
    CGO_ENABLED=0 GOOS=windows GOARCH=amd64 go build ./...

# Run Rust tests and build release cdylib
test-rust:
    cargo test --workspace
    cargo build --release -p zerocgo-pdf

# Run Go FFI and ABI contract tests
test-go: test-rust
    SCARF_TEST_LIB="$(realpath target/release/libzerocgo_pdf.so)" CGO_ENABLED=0 go test -v -count=1 ./...

# Run all tests
test: test-go

# Run full repository verification
check: lint test

# Run Go benchmarks against the release shared library
bench:
    cargo build --release -p zerocgo-pdf
    SCARF_TEST_LIB="$(realpath target/release/libzerocgo_pdf.so)" CGO_ENABLED=0 go test -run='^$' -bench=. -benchmem ./...
