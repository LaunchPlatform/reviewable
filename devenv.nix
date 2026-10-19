{ pkgs, ... }:

{
  packages = [
    pkgs.git
    pkgs.pkg-config
    pkgs.stdenv.cc
  ];

  languages.rust = {
    enable = true;
    channel = "1.99.1";
    components = [
      "rustc"
      "cargo"
      "clippy"
      "rustfmt"
    ];
  };

  enterShell = ''
    echo "rustc $(rustc --version)"
    echo "cargo $(cargo --version)"
    echo "cc $(cc --version | head -n 1)"
    echo "git $(git --version)"
  '';
}
