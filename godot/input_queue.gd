extends RefCounted

# Orders raw input for one frame, after host/hardware/input.ts. Edges (down, up,
# cancel) keep their arrival order and come before the frame's pose samples, so
# a press and release between frames survive. Events are spatial-event
# Dictionaries: pointer_id, phase and ray (origin and direction, or null).

enum Phase { MOVE, DOWN, UP, CANCEL }
## How long a pressed pointer waits for its tracking to come back before it is cancelled.
const GRACE_MS := 1500

var _edges := []
var _samples := {}
var _pressed := {}
var _known := {}
# Pressed pointers whose tracking is lost, with the time it was lost.
var _lost := {}

func down(pointer: int, ray = null):
	_known[pointer] = true
	_pressed[pointer] = true
	_edges.append({"pointer_id": pointer, "phase": Phase.DOWN, "ray": ray})

## An up with no matching down (after a cancel, say) is stale and dropped.
func up(pointer: int, ray = null):
	if not _pressed.erase(pointer):
		return
	_edges.append({"pointer_id": pointer, "phase": Phase.UP, "ray": ray})
	# Nothing left to hold for a pointer that is not tracked: forget it after the release.
	if _lost.has(pointer):
		remove(pointer)

## The pointer's pose this frame. Only the latest sample per pointer is kept.
func sample(pointer: int, ray: Dictionary):
	_known[pointer] = true
	_lost.erase(pointer)
	_samples[pointer] = ray

## Tracking lost (a hand left the cameras' view, say). A pressed pointer is held at
## its last pose until tracking returns or GRACE_MS passes; an unpressed one has
## nothing to hold.
func lose(pointer: int, now_ms: float):
	if _pressed.has(pointer):
		if not _lost.has(pointer):
			_lost[pointer] = now_ms
	else:
		remove(pointer)

## Cancels the pointers that have been lost for the whole grace period.
func expire(now_ms: float):
	for pointer in _lost.keys():
		if now_ms - _lost[pointer] >= GRACE_MS:
			remove(pointer)

func is_pressed(pointer: int) -> bool:
	return _pressed.has(pointer)

## Source removed for good: cancel any press and forget the pointer.
func remove(pointer: int):
	if not _known.erase(pointer):
		return
	_pressed.erase(pointer)
	_lost.erase(pointer)
	_samples.erase(pointer)
	_edges.append({"pointer_id": pointer, "phase": Phase.CANCEL, "ray": null})

func remove_all():
	for pointer in _known.keys():
		remove(pointer)

func drain() -> Array:
	var events := _edges
	for pointer in _samples:
		events.append({"pointer_id": pointer, "phase": Phase.MOVE, "ray": _samples[pointer]})
	_edges = []
	_samples.clear()
	return events
