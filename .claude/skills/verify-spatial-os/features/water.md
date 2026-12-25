# Water

The water app shows a brass tap in a 2 m box. Its water falls onto the surfaces of the room, spreads over them and runs off their edges. Clicking the tap closes or opens it, and dragging it moves the stream. On the desktop the only room is the made-up one of `?room=demo`: a floor, a back wall and a table.

## Sub-features

- `water-flow` water covers the table and, after about 8 s, runs off to the floor.
- `water-tap` a click on the tap closes or opens it; its wheel is blue while open and red while closed.
- `water-dry` water left after closing the tap is gone within 10 s.
- `water-no-room` without `?room=demo` the water collects at the bottom of the box, below the picture.

## How to get to it (user POV)

- Open the page with `?room=demo`, pick `water` in the "App to add" menu and press **Add**. It does not start with the page.

## Driving it with drive.ts

Preconditions: baseline, launched with `-Query "?room=demo"`.

- **Add.** Run `D add water`. `D state` shows a volume of `water` 2 m wide at (0, −0.33, −1.4). Wait 10 s and take a screenshot: the table is mostly blue and drops fall off its edges.
- **Close.** Run `D click-volume water 0 0.55 -0.3`. In `D volume-colors water` the wheel's `60,150,240` becomes `200,70,60`. A screenshot shows no stream.
- **Dry.** Wait 11 s. `volume-colors` has only two colours left, the wheel's and the brass `205,160,75`.
- **Open.** The same click again. `60,150,240` is back, and so is the stream.
- **Proof.** Histograms and screenshots of each step in `.verify/evidence/water-<ts>/`.

## Gotchas

- `click-volume` aims at a point of the box; the tap is at (0, 0.55, −0.35) only until it is dragged.
- The colours of the water itself change with its speed, so count only the tap's.
- Software rendering runs at 20 to 30 frames a second here; that says nothing about a headset.
