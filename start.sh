#!/usr/bin/env bash
set -euo pipefail

MODE="release"

usage() {
	cat <<'EOF'
Uso:
	./start.sh [--debug] [--release]

Opciones:
	--debug     Ejecuta sin optimizaciones
	--release   Ejecuta con optimizaciones (por defecto)
EOF
}

for arg in "$@"; do
	case "$arg" in
		--debug)
			MODE="debug"
			;;
		--release)
			MODE="release"
			;;
		-h|--help)
			usage
			exit 0
			;;
		*)
			echo "Argumento no reconocido: $arg" >&2
			usage
			exit 1
			;;
	esac
done

if ! command -v cargo >/dev/null 2>&1; then
	echo "cargo no esta instalado o no esta en PATH" >&2
	exit 1
fi

if [[ "$MODE" == "release" ]]; then
	cargo build --release --bins
	exec cargo run --release --bin mx_action_ring
else
	cargo build --bins
	exec cargo run --bin mx_action_ring
fi