"""Key tokens from the scene file, and the xdotool chord for each one."""

KEY_TO_XDOTOOL: dict[str, str] = {
    "Alt+Z": "alt+z",
    "Ctrl+Shift+Z": "ctrl+shift+z",
    "H": "h",
    "J": "j",
    "K": "k",
    "L": "l",
    "F": "f",
    "Tab": "Tab",
    "Shift+Tab": "shift+Tab",
    "Alt+Left": "alt+Left",
    "Alt+Right": "alt+Right",
}


def xdotool_key(token: str) -> str:
    try:
        return KEY_TO_XDOTOOL[token]
    except KeyError as err:
        known = ", ".join(KEY_TO_XDOTOOL)
        raise KeyError(f"Unknown key {token!r}. Expected one of: {known}") from err
