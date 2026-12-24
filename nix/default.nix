# The BetterSPICE package set (used by ../flake.nix, ../default.nix and the overlay).
#
#   betterspice-wasm     the engine compiled to WebAssembly (crates/bs-wasm, wasm-bindgen, wasm-opt)
#   betterspice-ui       the Preact UI built with Vite (ui/, the WASM engine inside)
#   betterspice          the Tauri 2 desktop app + the bspice CLI, ngspice from nixpkgs (libngspice)
#   betterspice-models   the vendor model library (from the Model library zip, see models.nix)
#   betterspice-full     betterspice with the model library wired in (BSPICE_MODELS)
{ pkgs }:
let
  inherit (pkgs) lib callPackage;
  version = "1.3.0";
  sources = import ./source.nix { inherit lib; };

  # the CLI must match the wasm-bindgen crate version Cargo.lock pins (=0.2.129, crates/bs-wasm/Cargo.toml)
  wasm-bindgen-cli = pkgs.wasm-bindgen-cli_0_2_129 or (callPackage ./wasm-bindgen-cli.nix { });

  betterspice-wasm = callPackage ./wasm.nix {
    inherit version wasm-bindgen-cli;
    src = sources.wasm;
  };
  betterspice-ui = callPackage ./ui.nix {
    inherit version betterspice-wasm;
    src = sources.ui;
  };
  betterspice = callPackage ./package.nix {
    inherit version betterspice-ui;
    src = sources.rust;
  };
  betterspice-models = callPackage ./models.nix { };
  betterspice-full = callPackage ./full.nix { inherit betterspice betterspice-models; };
in
{
  inherit
    betterspice
    betterspice-full
    betterspice-models
    betterspice-ui
    betterspice-wasm
    ;
}
