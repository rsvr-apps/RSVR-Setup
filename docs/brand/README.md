# Brand

| File | What |
| --- | --- |
| `rsvr-setup-logo.svg` | Source of truth: the rsvr-apps org avatar's three windows, with a down arrow onto a tray. |
| `rsvr-setup-logo-1024.png` | Rendered with `python tools/render-logo.py docs/brand/rsvr-setup-logo-1024.png crates/rsvr-app/assets/icon.png` (Pillow; also writes the 256 px window icon). |
| `crates/rsvr-app/assets/{rsoverlay,rsplayspace,rsfacetracking}.png` | The apps' logos at 256 px (`tools/make-app-icons.py`, from each repo's `docs/brand/*-logo-1024.png`). |
