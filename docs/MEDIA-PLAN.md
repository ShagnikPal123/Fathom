# Media plan: real screenshots and GIFs

The README currently uses original SVG illustrations (`assets/*-dark.svg` and `assets/*-light.svg`). The concept mock is labelled as a mock. Once the tray app (M4) runs on the Windows PC, capture the real thing and swap it in. Do not add an image to the README until the file exists.

## Capture rules
- Windows 11, 1920x1080 or larger, dark theme, 100% scaling for the cleanest result (also capture one at 150% to prove DPI handling).
- Hide personal items: taskbar pins, notifications, browser tabs, file paths with a username.
- GIFs: 12-15 fps, under 8 MB each, 960 px wide, 6-12 seconds, loop. Add a one-line caption under each in the README.
- Never speed up a clip without saying "sped up 2x" in the caption. Show the real on-screen timer or the pill's ms readout where possible.
- Tools: ScreenToGif or ffmpeg (gdigrab) for GIFs; the Windows Snipping Tool for stills. Fathom's own pill and cursor overlay are excluded from model screenshots, so record with an external recorder.

## Shot list (filename in `assets/media/`, replaces, caption)

| # | File | Type | What to show | Replaces | Needs |
|---|---|---|---|---|---|
| 1 | `hero-demo.gif` | GIF | Say or type "open notes and type hello". Notepad appears, text types itself, and the user's real cursor visibly does not move. | Hero scene | M3 + M4 pill |
| 2 | `pill-and-stop.png` | PNG | The floating status pill mid-task with the Stop button | `concept-mock.svg` | M4 |
| 3 | `instant-open.gif` | GIF | "open cratee" (typo) launches Crate; show the ms readout | speed card | M3 |
| 4 | `no-cursor-theft.gif` | GIF | Split screen: user typing in one app while Fathom types in another | how-it-works | M2 |
| 5 | `habits.gif` | GIF | "open my tunes", confirm Crate once, next time it just opens | highlights card 4 | M3 habit memory |
| 6 | `approval-prompt.png` | PNG | The approval card before a risky action (send or delete) | safety table | M4 |
| 7 | `two-monitors.gif` | GIF | "Put Notepad on my second screen, left half" with the target highlight | highlights card 6 | M2 + M4 overlay |
| 8 | `setup-model.png` | PNG | First-run setup, model step | roadmap | M4 |
| 9 | `tray-menu.png` | PNG | Tray menu with Setup, Kill, Quit | roadmap | M4 |
| 10 | `voice-wake.gif` | GIF | "Hey Fathom, open notes" | highlights card 7 | M6 |
| 11 | `claude-mcp.png` | PNG | Claude calling Fathom through MCP | highlights card 8 | M5 |
| 12 | `mac.png` | PNG | The Mac build | highlights card 9 | M7 |

## Social preview
`assets/social-preview.png` (1280x640) is ready to upload under GitHub repo Settings > General > Social preview. It is a render of the hero on its navy background (the README SVGs themselves are transparent and ship in `-dark` and `-light` variants to match GitHub's themes).

## Regenerating the art
Assets are plain SVG written to stay readable at any size and labelled with words and shapes, not colour alone (the owner is colour blind). Edit the SVG directly, or ask for the generator script to be added to the repo if the art will change often.
