{
  description = "Standalone ESP-IDF, WASM, RV32 simulator, and Vulkan GPU development environments";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = { self, nixpkgs, rust-overlay }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAllSystems = nixpkgs.lib.genAttrs systems;
      activateLib = ''
        if [ -n "''${BASH_SOURCE:-}" ]; then
            _devenv_self="''${BASH_SOURCE[0]}"
        elif [ -n "''${ZSH_VERSION:-}" ]; then
            _devenv_self="''${(%):-%x}"
        else
            _devenv_self="$0"
        fi
        _devenv_dir="$(cd "$(dirname "$_devenv_self")" && pwd)"
        case "$_devenv_dir" in
            */bin) _devenv_root="''${_devenv_dir%/bin}" ;;
            *) _devenv_root="$_devenv_dir" ;;
        esac
        _devenv_cache="''${XDG_CACHE_HOME:-''${HOME:-/tmp}/.cache}"

        if [ -z "''${_DEVENV_OLD_PATH+x}" ]; then
            _DEVENV_OLD_PATH="''${PATH:-}"
        fi
        _DEVENV_SET_VARS="''${_DEVENV_SET_VARS:-}"

        _devenv_set_default() {
            eval "[ -n \"\''${$1+x}\" ]" && return 0
            export "$1=$2"
            _DEVENV_SET_VARS="''${_DEVENV_SET_VARS:+''${_DEVENV_SET_VARS} }$1"
        }
        _devenv_set() {
            export "$1=$2"
            case " ''${_DEVENV_SET_VARS:-} " in
                *" $1 "*) ;;
                *) _DEVENV_SET_VARS="''${_DEVENV_SET_VARS:+''${_DEVENV_SET_VARS} }$1" ;;
            esac
        }
        _devenv_path_prepend() {
            [ -d "$1" ] || return 0
            local _old="''${PATH:-}" _new="" _part _ifs="$IFS"
            IFS=:
            for _part in $_old; do
                [ -n "$_part" ] || continue
                [ "$_part" = "$1" ] && continue
                _new="''${_new:+''${_new}:}$_part"
            done
            IFS="$_ifs"
            export PATH="$1''${_new:+:''${_new}}"
        }
        _devenv_path_append() {
            [ -d "$1" ] || return 0
            case ":''${PATH:-}:" in
                *":$1:"*) return 0 ;;
            esac
            export PATH="''${PATH:+''${PATH}:}$1"
        }
        case "$_devenv_root" in
            /opt/*) _devenv_set_default OPT /opt ;;
            *) _devenv_set_default OPT "''${HOME:-}/opt" ;;
        esac
      '';
      deactivateFn = envName: ''
        case ":''${DEVENV_ACTIVE:-}:" in
            *:${envName}:*) ;;
            *) DEVENV_ACTIVE="''${DEVENV_ACTIVE:+''${DEVENV_ACTIVE}:}${envName}" ;;
        esac
        export DEVENV_ACTIVE

        deactivate() {
            if [ -n "''${_DEVENV_OLD_PATH+x}" ]; then
                export PATH="$_DEVENV_OLD_PATH"
                unset _DEVENV_OLD_PATH
            fi
            local _v
            for _v in ''${_DEVENV_SET_VARS:-} RUST_DEV ANDROID_DEV ESP_DEV WASM_DEV SIM_DEV GPU_DEV INITOS_DEV RADIO_DEV PYTHON_TOOLS_DEV; do
                unset "$_v" 2>/dev/null || true
            done
            unset _DEVENV_SET_VARS DEVENV_ACTIVE
            hash -r 2>/dev/null || true
            unset -f deactivate
        }

        hash -r 2>/dev/null || true
        unset _devenv_self _devenv_dir _devenv_root _devenv_cache
        unset -f _devenv_set_default _devenv_set _devenv_path_prepend _devenv_path_append
      '';
    in
    {
      packages = forAllSystems (system:
        let
          pkgs = import nixpkgs { inherit system; };

          # ESP-IDF v6.0.2, Python environment, Espressif GCC/GDB toolchains, and the `esp` Rust toolchain as a
          # fixed-output derivation.
          esp-idf = pkgs.stdenvNoCC.mkDerivation {
            name = "esp-idf-6.0.2";
            outputHashMode = "recursive";
            outputHashAlgo = "sha256";
            outputHash = "sha256-lyf0Coyf+U8TPiW5Tv9XY+GujEI/EwsiA1UxfZtGJG8=";
            nativeBuildInputs = [
              pkgs.bashInteractive
              pkgs.cmake
              pkgs.coreutils
              pkgs.curl
              pkgs.espup
              pkgs.findutils
              pkgs.git
              pkgs.gnused
              pkgs.ninja
              pkgs.python3
              pkgs.which
              pkgs.xz
            ];
            dontUnpack = true;
            buildPhase = ''
              runHook preBuild
              export HOME="$TMPDIR/home"
              export IDF_TOOLS_PATH="$out/espressif"
              export RUSTUP_HOME="$out/rustup"
              export CARGO_HOME="$TMPDIR/cargo"
              mkdir -p "$HOME" "$out" "$IDF_TOOLS_PATH" "$RUSTUP_HOME" "$CARGO_HOME"
              git clone --branch v6.0.2 --depth 1 --recursive --jobs 8 \
                https://github.com/espressif/esp-idf.git "$out/esp-idf"
              printf 'v6.0.2\n' > "$out/esp-idf/version.txt"
              find "$out/esp-idf" -name ".git" -exec rm -rf {} +
              "$out/esp-idf/install.sh" esp32,esp32s3,esp32c6
              espup install --targets esp32,esp32s3,esp32c6 --export-file "$out/export-esp.sh"
              cat > "$out/export-esp.sh" <<'EOF'
              export LIBCLANG_PATH="''${XIP_ESP_ROOT:-$HOME/opt/esp-idf}/rustup/toolchains/esp/xtensa-esp32-elf-clang/esp-20.1.1_20250829/esp-clang/lib"
              export PATH="''${XIP_ESP_ROOT:-$HOME/opt/esp-idf}/rustup/toolchains/esp/xtensa-esp-elf/esp-15.2.0_20250920/xtensa-esp-elf/bin:$PATH"
              EOF
              for venv in "$out"/espressif/python_env/idf*_env; do
                real_py="$(readlink -f "$venv/bin/python3")"
                ln -sfn "$real_py" "$venv/bin/python3"
                find "$venv" -name "__pycache__" -exec rm -rf {} +
                sed -i "1s|^#!$out/espressif/python_env/[^/]*/bin/python.*|#!/usr/bin/env python3|" "$venv"/bin/* 2>/dev/null || true
                sed -i "s|$out|\$HOME/opt/esp-idf|g" "$venv/pyvenv.cfg" "$venv"/bin/activate* 2>/dev/null || true
              done
              rm -rf "$out/espressif/dist"
              runHook postBuild
            '';
            dontInstall = true;
          };

          # Host C/ESP build tools (no project sources, no fval-gen).
          esp-host-tools = pkgs.symlinkJoin {
            name = "esp-host-tools";
            paths = with pkgs; [
              bashInteractive
              cmake
              coreutils
              rust-cbindgen
              curl
              findutils
              gawk
              git
              gnugrep
              gnumake
              gnused
              libusb1
              ldproxy
              espup
              espflash
              ninja
              pkg-config
              python3
              stdenv.cc
              unzip
              which
              xz
            ];
            meta.priority = 1;
          };

          # Combined read-only ESP dev environment: host tools + symlinked esp-idf tree.
          esp-dev = pkgs.symlinkJoin {
            name = "esp-dev";
            paths = [ esp-host-tools ];
            postBuild = ''
              ln -s ${esp-idf}/esp-idf "$out/esp-idf"
              ln -s ${esp-idf}/espressif "$out/espressif"
              ln -s ${esp-idf}/rustup "$out/rustup"
              ln -s ${esp-idf}/export-esp.sh "$out/export-esp.sh"
              cat > "$out/bin/activate" <<'EOF'
# Source this file (do not execute): . <devenv>/bin/activate
${activateLib}
_devenv_set ESP_DEV "$_devenv_root"
_devenv_set_default CARGO_HOME "$_devenv_cache/cargo"
_devenv_set RUSTUP_AUTO_INSTALL 0
_devenv_set_default IDF_SKIP_CHECK_SUBMODULES 1
_devenv_set_default IDF_COMPONENT_MANAGER 0
_devenv_set_default ESP_IDF_TOOLS_INSTALL_DIR fromenv

_devenv_path_prepend "$_devenv_root/bin"
_devenv_path_append "$OPT/ssh-mesh/bin"
_devenv_path_append "$OPT/cfs/bin"

if [ -f "$_devenv_root/esp-idf/export.sh" ]; then
    _esp_root="$_devenv_root"
else
    _esp_root="''${XIP_ESP_ROOT:-$OPT/esp-idf}"
fi
_devenv_set XIP_ESP_ROOT "$_esp_root"

if [ -f "$_esp_root/esp-idf/export.sh" ]; then
    _devenv_set IDF_PATH "$_esp_root/esp-idf"
    _devenv_set IDF_TOOLS_PATH "$_esp_root/espressif"
    for _em_venv in "$IDF_TOOLS_PATH"/python_env/idf*_env; do
        if [ -x "$_em_venv/bin/python" ]; then
            _devenv_set IDF_PYTHON_ENV_PATH "$_em_venv"
            _devenv_path_prepend "$_em_venv/bin"
        fi
    done
    . "$IDF_PATH/export.sh" >/dev/null 2>&1
    if [ -n "''${IDF_PYTHON_ENV_PATH:-}" ] && [ -x "$IDF_PYTHON_ENV_PATH/bin/python" ]; then
        _devenv_path_prepend "$IDF_PYTHON_ENV_PATH/bin"
    fi
    if [ -d "$_esp_root/rustup/toolchains/esp/bin" ]; then
        _devenv_set XIP_RUST_ESP_BIN "$_esp_root/rustup/toolchains/esp/bin"
    fi
    for _clang_lib in "$_esp_root"/rustup/toolchains/esp/xtensa-esp32-elf-clang/*/esp-clang/lib/libclang.so; do
        if [ -e "$_clang_lib" ]; then
            _devenv_set LIBCLANG_PATH "''${_clang_lib%/libclang.so}"
            break
        fi
    done
    unset _em_venv _clang_lib
fi
unset _esp_root
${deactivateFn "esp-dev"}
EOF
              chmod 0644 "$out/bin/activate"
              ln -s bin/activate "$out/activate"
            '';
          };

          # Nightly Rust + wasm32/rv32/thumb targets + wasm tooling.
          wasm-dev =
            let
              rpkgs = import nixpkgs { inherit system; overlays = [ rust-overlay.overlays.default ]; };
              rust = rpkgs.rust-bin.nightly.latest.minimal.override {
                extensions = [ "rust-src" "clippy" ];
                targets = [
                  "x86_64-unknown-linux-musl"
                  "wasm32-unknown-unknown"
                  "wasm32v1-none"
                  "wasm32-wasip1"
                  "riscv32imc-unknown-none-elf"
                  "riscv32imac-unknown-none-elf"
                  "thumbv6m-none-eabi"
                ];
              };
            in
            rpkgs.symlinkJoin {
              name = "xip-wasm-dev";
              paths = [ rust rpkgs.binaryen rpkgs.wabt rpkgs.wasm-tools rpkgs.wasmtime rpkgs.gcc ];
              postBuild = ''
                cat > "$out/bin/activate" <<'EOF'
# Source this file (do not execute): . <devenv>/bin/activate
${activateLib}
_devenv_set WASM_DEV "$_devenv_root"
_devenv_set_default CARGO_HOME "$_devenv_cache/cargo"
_devenv_set RUSTUP_AUTO_INSTALL 0

_devenv_path_prepend "$_devenv_root/bin"
${deactivateFn "wasm-dev"}
EOF
                chmod 0644 "$out/bin/activate"
                ln -s bin/activate "$out/activate"
              '';
            };

          # Target-simulation tools (qemu-system-riscv32).
          sim-dev = pkgs.symlinkJoin {
            name = "xip-sim-dev";
            paths = [ pkgs.qemu ];
            postBuild = ''
              cat > "$out/bin/activate" <<'EOF'
# Source this file (do not execute): . <devenv>/bin/activate
${activateLib}
_devenv_set SIM_DEV "$_devenv_root"

_devenv_path_prepend "$_devenv_root/bin"
${deactivateFn "sim-dev"}
EOF
              chmod 0644 "$out/bin/activate"
              ln -s bin/activate "$out/activate"
            '';
          };

          # Vulkan SPIR-V tools, Mesa Lavapipe oracle, validation layers.
          # VK_DRIVER_FILES / VK_ICD_FILENAMES and VK_LAYER_PATH stay unset globally.
          gpu-dev = pkgs.symlinkJoin {
            name = "xip-gpu-dev";
            paths = with pkgs; [
              vulkan-loader
              vulkan-headers
              vulkan-tools
              spirv-tools
              mesa
              vulkan-validation-layers
              python3
              cmake
              ninja
              pkg-config
            ] ++ pkgs.lib.optionals (system == "x86_64-linux") [
              pkgs.intel-gpu-tools
              pkgs.libva-utils
              pkgs.intel-media-driver
            ];
            postBuild = ''
              cat > "$out/bin/activate" <<'EOF'
# Source this file (do not execute): . <devenv>/bin/activate
${activateLib}
_devenv_set GPU_DEV "$_devenv_root"

_devenv_path_prepend "$_devenv_root/bin"
${deactivateFn "gpu-dev"}
EOF
              chmod 0644 "$out/bin/activate"
              ln -s bin/activate "$out/activate"
            '';
          };
        in
        {
          default = esp-dev;
          inherit esp-dev esp-idf esp-host-tools wasm-dev sim-dev gpu-dev;
        }
      );
    };
}
