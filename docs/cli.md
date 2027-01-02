# Launch Reviewable from a terminal

After installing Reviewable, you can optionally install the `revw` shell command so you can launch the GUI directly from any terminal (similar to `code` or `cursor`):

```bash
revw                # open Reviewable in the current folder
revw /path/to/repo  # open Reviewable in another folder
revw --wait         # keep the terminal attached until the window closes
```

## Installing or uninstalling `revw`

- **From the app**: Choose **Project → Manage CLI** to open **Shell command (revw)**. Ctrl/Cmd-click or middle-click to open it in a new tab. Choose **Install 'revw'** (or **Uninstall 'revw'**).
- **From a terminal**: Run `reviewable --install-cli` (or `reviewable --uninstall-cli` / `reviewable --cli-status`). On macOS this is `/Applications/Reviewable.app/Contents/MacOS/reviewable --install-cli`.
- **Windows installer**: You can also enable the optional **Install optional 'revw' shell command** checkbox during setup.

Install locations:

- **macOS**: `/usr/local/bin/revw` (prompts for administrator authorization only if `/usr/local/bin` is not writable).
- **Linux**: `~/.local/bin/revw` (no root required; the CLI page shows the `PATH` export line if `~/.local/bin` is not yet on `PATH`).
- **Windows (CMD, PowerShell, Git Bash, and WSL)**: `%LOCALAPPDATA%\Reviewable\bin\revw.cmd` alongside a POSIX `revw` shim (or `{app}\bin` when selected in the installer) and adds that folder to `PATH`. Running `revw` from a **WSL** terminal converts the current Linux or `/mnt/...` directory with `wslpath -w` and opens the Windows Reviewable GUI directly on that folder (no separate install inside WSL required as long as WSL inherits Windows `PATH`). If you instead install the Linux `.deb`/`.rpm` package inside WSL2 (WSLg), use the Linux install path (`~/.local/bin/revw`).

Reviewable marks its launcher script and refuses to overwrite or remove an existing unmanaged `revw` binary on `PATH`.
