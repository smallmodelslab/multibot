# Multibot artwork

The approved smooth, closed bot face is preserved in `multibot/reference.png`.
Its black contours were traced at a 50% threshold with Potrace (turd size 4,
optimization tolerance 0.08) and normalized to a 128-unit canvas with an
8-unit margin. The SVGs contain paths only; the face interior is transparent.

`multibot/multibot.icon` is the canonical Icon Composer document. It uses the
family's centered 543% scale and Liquid Glass treatment: black on white in
light mode, white on black in dark mode. `multibot/exports/` contains all seven
flattened images from Icon Composer's All platforms / All appearances export:
default, dark, tinted light/dark, clear light/dark, and watchOS.

Regenerate with `python3 infra/branding/generate.py multibot` at the monorepo
root. This also updates the flat SVGs, the compiled macOS catalog, and
`build/`: the Composer document macOS 26 draws the app's icon from, the ICNS
for older ones, the ICO for Windows and the PNG for Linux.
