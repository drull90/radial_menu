#!/usr/bin/env bash
set -euo pipefail

INSTALL_UDEV=true
ENABLE_SERVICE=true
BIN_DIR="/usr/local/bin"
SYSTEMD_USER_DIR="$HOME/.config/systemd/user"
SYSTEMD_USER_SERVICE="$SYSTEMD_USER_DIR/mx-action-ring.service"
LEGACY_SYSTEMD_SERVICE="/etc/systemd/system/mx-action-ring.service"

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

usage() {
  cat <<'EOF'
Uso:
  ./scripts/install-system.sh [opciones]

Opciones:
  --skip-udev      No instala regla udev
  --skip-service   No habilita/inicia el servicio systemd --user
  -h, --help       Muestra esta ayuda
EOF
}

for arg in "$@"; do
  case "$arg" in
    --skip-udev)
      INSTALL_UDEV=false
      ;;
    --skip-service)
      ENABLE_SERVICE=false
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
  echo "Error: cargo no esta instalado o no esta en PATH." >&2
  exit 1
fi

if ! command -v systemctl >/dev/null 2>&1; then
  echo "Error: systemctl no esta disponible en el sistema." >&2
  exit 1
fi

if [[ ! -w "$BIN_DIR" ]] && ! command -v sudo >/dev/null 2>&1; then
  echo "Error: se necesita sudo para instalar binarios en $BIN_DIR." >&2
  exit 1
fi

cd "$REPO_ROOT"

echo "[1/5] Compilando binarios..."
cargo build --release --bins
BUILD_DIR="target/release"

install_bin() {
  local source_path="$1"
  local target_path="$2"

  if [[ -w "$BIN_DIR" ]]; then
    install -m 0755 "$source_path" "$target_path"
  else
    sudo install -m 0755 "$source_path" "$target_path"
  fi
}

echo "[2/5] Instalando binarios en $BIN_DIR..."
install_bin "$BUILD_DIR/mx_action_ring" "$BIN_DIR/mx_action_ring"
install_bin "$BUILD_DIR/radial-menu" "$BIN_DIR/radial-menu"
install_bin "$BUILD_DIR/radial-menu-config" "$BIN_DIR/radial-menu-config"

echo "[3/5] Instalando servicio systemd..."
mkdir -p "$SYSTEMD_USER_DIR"
install -m 0644 \
  "$REPO_ROOT/packaging/systemd/mx-action-ring.service" \
  "$SYSTEMD_USER_SERVICE"

if [[ -e "$LEGACY_SYSTEMD_SERVICE" ]]; then
  if command -v sudo >/dev/null 2>&1; then
    echo "Detectado servicio legado en /etc/systemd/system; migrando a servicio de usuario..."
    sudo systemctl disable --now mx-action-ring.service >/dev/null 2>&1 || true
    sudo rm -f "$LEGACY_SYSTEMD_SERVICE"
    sudo systemctl daemon-reload
  else
    echo "Aviso: existe $LEGACY_SYSTEMD_SERVICE. Eliminelo con sudo para evitar dos instancias."
  fi
fi

systemctl --user daemon-reload
if [[ "$ENABLE_SERVICE" == true ]]; then
  systemctl --user import-environment \
    DISPLAY \
    WAYLAND_DISPLAY \
    XAUTHORITY \
    XDG_RUNTIME_DIR \
    DBUS_SESSION_BUS_ADDRESS \
    XDG_CURRENT_DESKTOP \
    XDG_SESSION_TYPE || true
  systemctl --user enable --now mx-action-ring.service
  echo "Servicio habilitado y reiniciado: mx-action-ring.service"
else
  echo "Servicio instalado, pero no habilitado (--skip-service)."
fi

if [[ "$INSTALL_UDEV" == true ]]; then
  echo "[4/5] Instalando regla udev (requiere sudo)..."
  sudo install -m 0644 \
    "$REPO_ROOT/packaging/udev/99-radial-menu.rules" \
    "/etc/udev/rules.d/99-radial-menu.rules"
  sudo udevadm control --reload-rules
  sudo udevadm trigger
else
  echo "[4/5] Regla udev omitida (--skip-udev)."
fi

echo "[5/5] Instalando iconos y creando entradas en el menú de aplicaciones (usuario)..."
mkdir -p "$HOME/.local/share/icons" "$HOME/.local/share/applications"
install -m 0644 "$REPO_ROOT/assets/radial_config.png" "$HOME/.local/share/icons/radial_config.png" || true
rm -f \
  "$HOME/.local/share/applications/radial-action.desktop" \
  "$HOME/.local/share/icons/radial_actions.png"

cat > "$HOME/.local/share/applications/radial-menu.desktop" <<EOF
[Desktop Entry]
Name=Radial Menu
Comment=Mostrar el menú radial
Exec=$BIN_DIR/radial-menu
Icon=$HOME/.local/share/icons/radial_config.png
Terminal=false
Type=Application
Categories=Utility;
EOF

cat > "$HOME/.local/share/applications/radial-menu-config.desktop" <<EOF
[Desktop Entry]
Name=Radial Menu Config
Comment=Editar la configuracion del menu radial
Exec=$BIN_DIR/radial-menu-config
Icon=$HOME/.local/share/icons/radial_config.png
Terminal=false
Type=Application
Categories=Settings;Utility;
EOF

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$HOME/.local/share/applications" || true
fi

echo "[5/5] Instalacion finalizada."
echo
if [[ "$INSTALL_UDEV" == true ]]; then
  echo "Importante: cierra sesion y vuelve a entrar para refrescar grupos/permisos de input/uinput si aplica."
fi
echo "Servicio de usuario instalado. Ver logs: journalctl --user -u mx-action-ring.service -f"
