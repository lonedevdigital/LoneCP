.PHONY: dev-ui dev-api build build-linux-amd64 test clean

dev-ui:
	cd web && npm run dev

dev-api:
	cargo run -- serve

build:
	cd web && npm ci --no-audit --no-fund && npm run build
	cargo build --release

build-linux-amd64:
	cd web && npm ci --no-audit --no-fund && npm run build
	cargo build --release --target x86_64-unknown-linux-gnu

test:
	cargo test

clean:
	cargo clean
	rm -rf web/dist/*
