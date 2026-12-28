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
    exec = ''exec cargo run --bin reviewable -- "$@"'';
  };

  scripts.storybook = {
    description = "Build and launch the component storybook";
    exec = ''exec cargo run --features storybook --bin storybook -- "$@"'';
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

  enterTest = lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
    python3 - <<'PYTHON'
    import ctypes
    import os
    if "${lib.getLib pkgs.wayland}/lib" not in os.environ.get("LD_LIBRARY_PATH", "").split(":"):
        raise SystemExit("The shell did not export the Wayland library path")
    for library in ("libwayland-client.so.0", "libxkbcommon.so.0", "libX11.so.6"):
        ctypes.CDLL(library)
    PYTHON
  '';

  enterShell = ''
    ${lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
      # winit loads the display backend at runtime, including under cargo run.
      gui_libs="${linuxGuiLibs}"
      if [ -d /run/opengl-driver/lib ]; then
        gui_libs="$gui_libs:/run/opengl-driver/lib"
      fi
      case "''${LD_LIBRARY_PATH-}:" in
        "$gui_libs:"*) ;;
        *) export LD_LIBRARY_PATH="$gui_libs''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" ;;
      esac
      unset gui_libs
    ''}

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
