# Cube volume

The cube app shows a 30 cm cube with six coloured faces sitting on a dark plate. Clicking a face toggles it between its own colour and near-white; clicking again turns it back.

## Sub-features

- `cube-toggle` a click on a face toggles that face only.
- `cube-plate` the plate under the cube is its drag handle (see drag-panels for the panel equivalent).

## How to get to it (user POV)

- Click the front (purple) face of the cube below the middle panel, or the top (yellow) face.

## Driving it with drive.ts

Preconditions: baseline; no face lit (`volume-colors cube` shows six colours, no `250,250,250`).

- **Baseline.** Run `D volume-colors cube`. Expect 4 vertices each of `230,80,70`, `70,190,110`, `240,200,60`, `90,120,230`, `200,90,220`, `70,200,220`. Screenshot.
- **Toggle front face.** Run `D click-volume cube 0 0 0.15` (+Z face centre). `D volume-colors cube` now has `250,250,250: 4` in place of `200,90,220`. Screenshot shows the front face white.
- **Toggle back.** Run the same click again. The histogram returns to baseline.
- **Top face.** Run `D click-volume cube 0 0.15 0`: `240,200,60` becomes `250,250,250`. Only that face changes.
- **Proof.** Histograms before/after and both screenshots in `.verify/evidence/cube-volume-<ts>/`.

## Gotchas

- Volume-local coordinates are metres from the box centre; the cube's faces are at ±0.15. A point exactly on an edge can hit either face; aim at face centres.
- The volume turns toward the origin about the vertical, so its +Z face is not always screen-facing under `compositor-vertical` (cube at x ≈ 0.9). `click-volume` handles the rotation, but a face pointing away from the camera cannot be clicked.
- The −Y face sits on the plate and faces away from a camera at the origin; it is not clickable on the desktop.
