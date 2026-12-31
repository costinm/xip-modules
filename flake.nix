{
  description = "esp-xip-modules host build dependencies";

  # The other flakes are tool dependencies: ssh-mesh for `mesh-api-gen` (scripts/gen.sh) and dmesh for `dmesh-cli` (talks
  # to a device over UART/USB with the PPP framing, the equivalent of the console over any transport a Linux host has). Nothing of this
  # project is built from, or linked with, ssh-mesh or dmesh.
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    ssh-mesh.url = "github:costinm/ssh-mesh";
    dmesh = {
      url = "github:costinm/dmesh";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    { self, nixpkgs, ssh-mesh, dmesh }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAllSystems = nixpkgs.lib.genAttrs systems;
    in
    {
      packages = forAllSystems (
        system:
        let
          pkgs = import nixpkgs { inherit system; };
        in
        {
          module-tools = pkgs.stdenvNoCC.mkDerivation {
            pname = "xip-module-tools";
            version = "0.1.0";
            src = pkgs.lib.cleanSourceWith {
              src = ./.;
              filter = path: type: !(builtins.elem (baseNameOf path) [ "target" ".git" ]);
            };
            nativeBuildInputs = [ pkgs.makeWrapper ];
            installPhase = ''
              mkdir -p $out/share/esp-xip-modules/{modules,crates} $out/bin
              cp -r tools include $out/share/esp-xip-modules/
              cp -r modules/common $out/share/esp-xip-modules/modules/
              cp -r crates/xip-abi $out/share/esp-xip-modules/crates/
              makeWrapper ${pkgs.python3}/bin/python3 $out/bin/build-mod \
                --add-flags $out/share/esp-xip-modules/tools/build_mod.py \
                --set XIP_TOOL_ROOT $out/share/esp-xip-modules
            '';
          };
          # The service catalogs of this repository's components and modules (scripts/gen.sh), published as
          # <service>/<VERSION>/*. Not checked in: the store build generates them (fixed VERSION for reproducibility)
          # and the dmesh-cli package installs them under share/mesh/schemas, the passive immutable package layout.
          xip-schemas = pkgs.stdenvNoCC.mkDerivation {
            pname = "xip-schemas";
            version = "0.1.0";
            src = pkgs.lib.cleanSourceWith {
              src = ./.;
              filter = path: type: !(builtins.elem (baseNameOf path) [ "target" ".git" ]);
            };
            nativeBuildInputs = [
              pkgs.python3
              pkgs.coreutils
              pkgs.gnugrep
            ] ++ pkgs.lib.optionals (ssh-mesh.packages ? ${system} && (ssh-mesh.packages.${system} ? fval-gen || ssh-mesh.packages.${system} ? mesh-api-gen)) [
              (ssh-mesh.packages.${system}.fval-gen or ssh-mesh.packages.${system}.mesh-api-gen)
            ];
            XIP_RUNTIME_VERSION = "1";
            DMESH_PROTO_DIR = "${dmesh}/proto";
            buildPhase = ''
              runHook preBuild
              scripts/gen.sh --schemas-only
              runHook postBuild
            '';
            installPhase = ''
              runHook preInstall
              mkdir -p $out/share/mesh/schemas
              cp -r target/schemas/. $out/share/mesh/schemas/
              chmod -R u+w $out/share/mesh/schemas
              runHook postInstall
            '';
          };
          # dmesh-cli (crates/dmesh-cli, moved here from DMesh on 2026-10-20): talks to a device over UART/USB with the PPP framing,
          # UDP6 or NAN/NOW. Built from the crates/ workspace (one Cargo.lock); its DMesh libraries are the git dependencies pinned there.
          dmesh-cli = pkgs.rustPlatform.buildRustPackage {
            pname = "dmesh-cli";
            version = "0.1.0";
            src = pkgs.lib.cleanSourceWith {
              src = ./crates;
              # .cargo/config.toml redirects target-dir to this checkout's target/: not wanted in the store build
              filter = path: type: !(builtins.elem (builtins.baseNameOf (toString path)) [ "target" "result" ".cargo" ]);
            };
            cargoBuildFlags = [ "-p" "dmesh-cli" ];
            cargoLock = {
              lockFile = ./crates/Cargo.lock;
              allowBuiltinFetchGit = true;
            };
            nativeBuildInputs = [ pkgs.makeWrapper ];
            doCheck = false;
            # dmesh-server includes ../../lmesh/resources/tools.json, outside its own crate (a DMesh checkout has it; the per-crate vendor
            # directory does not): provide the same file at that relative place.
            preBuild = ''
              mkdir -p "$NIX_BUILD_TOP/cargo-vendor-dir/lmesh/resources"
              cp dmesh-cli/schemas/lmesh/tools.json "$NIX_BUILD_TOP/cargo-vendor-dir/lmesh/resources/tools.json"
            '';
            postInstall = ''
              mkdir -p "$out/share/mesh/schemas/lmesh/1"
              cp dmesh-cli/schemas/lmesh/tools.json "$out/share/mesh/schemas/lmesh/1/tools.json"
              # the service catalogs of this repository's components and modules (scripts/gen.sh): xip-wifi, xip-sys, ...
              # as <service>/<VERSION>/*, the passive package layout.
              cp -r ${self.packages.${system}.xip-schemas}/share/mesh/schemas/. "$out/share/mesh/schemas/"
              chmod -R u+w "$out/share/mesh/schemas"
              wrapProgram "$out/bin/dmesh-cli" --set-default MESH_SCHEMA_DIR "$out/share/mesh/schemas"
            '';
            meta.mainProgram = "dmesh-cli";
          };
          # The DMesh tools: dmesh-cli, DMesh's other host tools (lmesh, mesh-tun, dmeshtui) and ssh-mesh's commands
          # (the `mesh` client in particular). Kept out of `deps` because they build the DMesh and ssh-mesh workspaces.
          # `nix build .#dmesh --out-link ~/opt/esp-dev-dmesh` stages dmesh-cli, lmesh, mesh, etc.
          dmesh = pkgs.symlinkJoin {
            name = "xip-dmesh";
            paths = [ self.packages.${system}.dmesh-cli dmesh.packages.${system}.dmesh ssh-mesh.packages.${system}.ssh-mesh ];
          };
          default = self.packages.${system}.dmesh-cli;
        }
      );
    };
}
