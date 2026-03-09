# radial-menu

Menu radial para Linux (GTK Layer Shell) controlado desde el boton gesture/workspaces de un Logitech MX Master, con soporte de acciones por JSON y feedback haptico via D-Bus.

<p align="center">
  <img src="assets/img1.png" alt="im1" width="280" />
  <img src="assets/img2.png" alt="im2" width="280" />
  <img src="assets/img3.png" alt="im3" width="280" />
</p>

## Estructura del proyecto

```text
src/
  main.rs                 # UI del menu radial (GTK overlay)
  radial_config.rs        # Modelos, carga de config, tema y monitor targeting
  radial_actions.rs       # Resolucion y ejecucion de acciones del menu
  bin/
    mx_action_ring.rs     # Listener de evdev, passthrough y lanzador del overlay
packaging/
  systemd/
    mx-action-ring.service
  udev/
    99-radial-menu.rules
scripts/
  install-system.sh
start.sh                  # Script de arranque (debug/release)
```

## Requisitos

### Dependencias de sistema

Instala (nombres Debian/Ubuntu/Pop!\_OS, ajusta para tu distro):

```bash
sudo apt update
sudo apt install -y \
  build-essential pkg-config libgtk-3-dev \
  libx11-dev libudev-dev xdotool xdg-utils x11-xserver-utils
```

### Rust

```bash
curl https://sh.rustup.rs -sSf | sh
source "$HOME/.cargo/env"
rustup default stable
```

## Compilacion

### Debug

```bash
cargo build --bins
```

### Release

```bash
cargo build --release --bins
```

## Ejecucion

### Opcion recomendada

```bash
./start.sh
```

### Opciones del script

```bash
./start.sh --release
./start.sh --debug
```

El binario `mx_action_ring` queda escuchando eventos del raton y lanza `radial-menu` cuando corresponde.

### Editor visual de configuracion

```bash
cargo run --bin radial-menu-config
```

La ventana muestra preview en vivo a la izquierda y edicion completa de menu/tema/acciones a la derecha.

## Instalacion en el sistema

### Opcion automatica (recomendada)

```bash
./scripts/install-system.sh
```

La instalacion crea lanzadores solo para `radial-menu` y `radial-menu-config`. `mx_action_ring` se instala como servicio de usuario y no aparece en el menu de aplicaciones.
Si existia un lanzador antiguo del servicio, el instalador lo elimina automaticamente.
Si vienes de una version anterior que lo instalo como servicio de sistema, el instalador tambien deshabilita y elimina `/etc/systemd/system/mx-action-ring.service` para evitar errores de display y dobles instancias.

Variantes utiles:

```bash
./scripts/install-system.sh --skip-udev
./scripts/install-system.sh --skip-service
```

### Opcion manual

### 1) Copiar binarios a una ruta comun del sistema

```bash
cargo build --release --bins
sudo install -m 0755 target/release/mx_action_ring /usr/local/bin/mx_action_ring
sudo install -m 0755 target/release/radial-menu /usr/local/bin/radial-menu
sudo install -m 0755 target/release/radial-menu-config /usr/local/bin/radial-menu-config
```

### 2) Permisos para input/uinput

`mx_action_ring` necesita leer `/dev/input/event*` y escribir en `/dev/uinput`.

Opcion A (recomendada): grupo `input` + `uinput`.

```bash
sudo usermod -aG input "$USER"
sudo usermod -aG uinput "$USER"
```

Si `uinput` no existe como grupo en tu distro, instala la regla incluida en el repo:

```bash
sudo install -m 0644 packaging/udev/99-radial-menu.rules /etc/udev/rules.d/99-radial-menu.rules
sudo udevadm control --reload-rules
sudo udevadm trigger
```

Cierra sesion y vuelve a entrar para aplicar grupos.

### 3) Servicio systemd de usuario

Instala el servicio de usuario incluido en el repo:

```bash
mkdir -p "$HOME/.config/systemd/user"
install -m 0644 packaging/systemd/mx-action-ring.service "$HOME/.config/systemd/user/mx-action-ring.service"
```

Activa:

```bash
systemctl --user daemon-reload
systemctl --user import-environment DISPLAY WAYLAND_DISPLAY XAUTHORITY XDG_RUNTIME_DIR DBUS_SESSION_BUS_ADDRESS XDG_CURRENT_DESKTOP XDG_SESSION_TYPE
systemctl --user enable --now mx-action-ring.service
```

Ver logs:

```bash
journalctl --user -u mx-action-ring.service -f
```

## Configuracion del menu

Edita `~/.config/radial-menu/menu-config.json` para:

- definir nodos y submenus
- configurar acciones (`command`, `file`, `uri`, `hotkey`, `macro`, `redirect`, `close`)
- ajustar tema y parametros de interaccion

Si el archivo no existe, se genera automaticamente con valores por defecto al iniciar `radial-menu`.
Si existe un `menu-config.json` antiguo en el directorio de ejecucion, se usa una vez y se migra a `~/.config/radial-menu/menu-config.json`.

## Notas de entorno

- En sesiones COSMIC/Wayland, el overlay sincroniza el centro segun puntero local de ventana para evitar coordenadas globales obsoletas.
- El evento gesture (`BTN_BACK`/`0x116`) se filtra para que no llegue a las apps durante el uso del anillo.

## Desarrollo

Validar compilacion:

```bash
cargo check --bins
```

Formatear:

```bash
cargo fmt
```

Lint opcional:

```bash
cargo clippy --bins
```
