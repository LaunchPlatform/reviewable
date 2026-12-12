{ pkgs, ... }:

{
  packages = [
    pkgs.gh
    pkgs.git
    pkgs.gnupg
    pkgs.pkg-config
    pkgs.python3
    pkgs.stdenv.cc
  ];

  languages.rust = {
    enable = true;
    toolchainFile = ./rust-toolchain.toml;
  };

  scripts.release = {
    description = "Create, GPG-sign, verify, and push a Reviewable release tag";
    exec = ''
      exec ${pkgs.bash}/bin/bash "$DEVENV_ROOT/scripts/release.sh" "$@"
    '';
  };

  scripts.sign-release = {
    description = "GPG-sign SHA256SUMS.txt for a GitHub Release and upload SHA256SUMS.txt.asc";
    exec = ''
      exec ${pkgs.bash}/bin/bash "$DEVENV_ROOT/scripts/sign-release.sh" "$@"
    '';
  };

  enterShell = ''
    echo "rustc $(rustc --version)"
    echo "cargo $(cargo --version)"
    echo "cc $(cc --version | head -n 1)"
    echo "git $(git --version)"
    echo "release tools: release, sign-release"
  '';
}
