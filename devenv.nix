{ pkgs, lib, ... }:
let
  linuxGuiLibs = lib.makeLibraryPath (
    with pkgs;
    [
      fontconfig
      libdecor
      libglvnd
      libx11
      libxcursor
      libxi
      libxkbcommon
      libxrandr
      vulkan-loader
      wayland
    ]
  );
  guiCommand = args: ''
    ${lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
      gui_libs="${linuxGuiLibs}"
      if [ -d /run/opengl-driver/lib ]; then
        gui_libs="$gui_libs:/run/opengl-driver/lib"
      fi
      export LD_LIBRARY_PATH="$gui_libs''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    ''}
    exec cargo run ${args} -- "$@"
  '';
in
{
  packages = [
    pkgs.gh
    pkgs.git
    pkgs.gnupg
    pkgs.pkg-config
    pkgs.python3
    pkgs.samply
    pkgs.stdenv.cc
  ];

  languages.rust = {
    enable = true;
    toolchainFile = ./rust-toolchain.toml;
  };

  scripts.run = {
    description = "Build and launch Reviewable";
    exec = guiCommand "--bin reviewable";
  };

  scripts.storybook = {
    description = "Build and launch the component storybook";
    exec = guiCommand "--features storybook --bin storybook";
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
    # devenv evaluates stdout as shell code during zsh reloads.
    {
      echo "rustc $(rustc --version)"
      echo "cargo $(cargo --version)"
      echo "cc $(cc --version | head -n 1)"
      echo "git $(git --version)"
      echo "run: run /path/to/repo"
      echo "storybook --list"
      echo "release tools: release, sign-release"
    } >&2
  '';
}
