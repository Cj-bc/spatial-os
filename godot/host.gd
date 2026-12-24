extends RefCounted

# Trusted host runtime, after host/runtime/host.ts. Launches apps with the
# imports of their world, applies lifecycle changes at the start of a frame,
# ticks timed apps, delivers input to the owning app, and contains an app that
# traps or is refused by stopping that app alone.

const Registry = preload("res://registry.gd")
const Guest = preload("res://guest.gd")
const SpatialCompositor = preload("res://compositor.gd")
const APPLICATION := "spatial:system/application@0.1.0#"
const TICK := "spatial:system/ticker@0.1.0#tick"
const VOLUME_APPLICATION := "spatial:system/volume-application@0.1.0#"
enum Phase { MOVE, DOWN, UP, CANCEL }
## What holds a volume up, in the order of the WIT enum.
enum Support { FLOATING, RESTING, MOUNTED }

## A component misbehaved. The host has already contained it.
signal fault(who: String, problem: String)
## Apps started or stopped, or the compositor was replaced, at the start of this frame.
signal changed

## What a frame draws when the compositor fails: nothing.
const EMPTY_FRAME := {"quads": [], "volumes": [], "cursors": [], "focus": null, "decorations": []}

class App:
	var name: String
	var owner: int
	var guest
	var timed: bool

## The wall clock timed apps read, from the system.
class SystemClock:
	func now_ms() -> float:
		return Time.get_unix_time_from_system() * 1000.0
	func utc_offset(_at_ms: float) -> float:
		# The bias is in minutes east of UTC, for now rather than at `_at_ms`.
		return Time.get_time_zone_from_system().bias * 60.0

## Presses delivered and not yet ended, by pointer and then by owner, with the
## last event each owner got for it.
class Presses:
	var _open := {}

	func track(owner: int, pointer: int, phase: int, last: Array):
		var owners: Dictionary = _open.get(pointer, {})
		if phase == Phase.DOWN:
			owners[owner] = last
			_open[pointer] = owners
		elif phase == Phase.MOVE:
			if owners.has(owner):
				owners[owner] = last
		else:
			owners.erase(owner)
		if owners.is_empty():
			_open.erase(pointer)

	func forget(owner: int):
		for pointer in _open.keys():
			_open[pointer].erase(owner)
			if _open[pointer].is_empty():
				_open.erase(pointer)

	## Every open press as [owner, last event], which are then forgotten.
	func drain() -> Array:
		var open := []
		for owners in _open.values():
			for owner in owners:
				open.append([owner, owners[owner]])
		_open.clear()
		return open

var registry := Registry.new()
var clock
## Name of the compositor in use. A replacement shows here once it has taken over.
var compositor_name := ""
var _compositor
var _apps := {}
# Lifecycle changes wait for the next frame so no component sees them mid-frame.
var _lifecycle: Array[Callable] = []
# Presses delivered and not ended, on panels and on volumes, so they can be
# cancelled when what tracks them goes away.
var _pressed := Presses.new()
var _pressed_volumes := Presses.new()
# The wall-clock second of the last tick. Timed apps are ticked when it changes.
var _last_second: int
# What each volume's app was last told holds it up. A volume missing here is floating.
var _supports := {}

func _init(c = SystemClock.new()):
	clock = c
	_last_second = _second()

## Instantiates an app now; it is initialized at the start of the next frame.
## Returns its owner ID, or why it could not start. Only the interfaces of
## `world` are linked, so a module that imports others is refused.
func launch(app_name: String, data: PackedByteArray, world := "app"):
	var owner: int = registry.new_owner()
	var guest := Guest.new(registry, owner, clock)
	var refused = guest.open(data, world)
	if refused:
		registry.release_owner(owner)
		return "%s %s" % [app_name, refused]
	var app := App.new()
	app.name = app_name
	app.owner = owner
	app.guest = guest
	app.timed = "clock" in Guest.WORLDS[world]
	_lifecycle.append(func():
		_apps[owner] = app
		_guard(app, APPLICATION + "init", []))
	return owner

## Instantiates a compositor now. The first one is used at once; a replacement
## takes over at the start of the next frame. It starts with none of the old
## one's state, so panels go back to its initial layout, and apps get a cancel
## for every press the old compositor had delivered and not ended. Returns null,
## or why the compositor could not start.
func use_compositor(compositor: String, data: PackedByteArray):
	var next := SpatialCompositor.new()
	var refused = next.open(data)
	if refused:
		return "%s %s" % [compositor, refused]
	if not _compositor:
		_compositor = next
		compositor_name = compositor
		return null
	_lifecycle.append(func():
		_compositor = next
		compositor_name = compositor
		cancel_presses())
	return null

## One frame: lifecycle, ticks, compositor, validation, delivery. Returns what to
## draw, as SpatialCompositor.validate's `frame`. `planes` are the room's surfaces as the
## backend knows them; `context` has `time` in milliseconds and `screen`, if any.
func frame(input: Array, planes := [], context := {}) -> Dictionary:
	begin_frame()
	if not _compositor:
		return EMPTY_FRAME
	var events := input.slice(0, SpatialCompositor.MAX_EVENTS_PER_FRAME)
	var surfaces := registry.surfaces().map(func(s): return {"id": s.id, "width": s.width, "height": s.height})
	# The compositor sees each volume's box and collider, never what it draws.
	var volumes := registry.volumes().map(func(v): return {"id": v.id, "size": v.size,
			"collider_positions": v.collider_positions, "collider_indices": v.collider_indices})
	var when := {"time": context.get("time", float(Time.get_ticks_usec()) / 1000.0), "screen": context.get("screen")}
	var result = _compositor.frame(surfaces, volumes, events, planes.slice(0, SpatialCompositor.MAX_PLANES), when)
	var checked = result if result is String else SpatialCompositor.validate(result, registry, events)
	if checked is String:
		fault.emit(compositor_name, checked)
		return EMPTY_FRAME
	for d in checked.deliveries:
		var e: Dictionary = d.event
		_send(d.owner, [e.pointer_id, e.phase, e.x, e.y])
	for d in checked.volume_deliveries:
		var e: Dictionary = d.event
		_send_volume(d.owner, _volume_event(e.pointer_id, e.phase, e.origin, e.direction, e.point))
	var placed := {}
	for entry in checked.frame.volumes:
		placed[entry.volume.id] = entry.placement.support
	tell_supports(placed)
	for owner in checked.dismissed:
		terminate(owner)
	return checked.frame

## Stops an app at the start of the next frame and releases everything it owns.
func terminate(owner: int):
	_lifecycle.append(func():
		var app: App = _apps.get(owner)
		_apps.erase(owner)
		_pressed.forget(owner)
		_pressed_volumes.forget(owner)
		if app:
			app.guest.stop()
		registry.release_owner(owner))

func apps() -> Array:
	return _apps.values()

## The start of a frame: lifecycle changes, then ticks.
func begin_frame():
	var changes := _lifecycle.duplicate()
	_lifecycle.clear()
	for change in changes:
		change.call()
	if changes:
		changed.emit()
	_tick()

## Sends a pointer event at pixel `at` of a surface to the app that owns it.
func deliver(surface_id: int, pointer: int, phase: int, at: Vector2):
	var surface = registry.get_surface(surface_id)
	if not surface:
		return
	_send(surface.owner, [pointer, phase, float(at.x), float(at.y)])

## Sends a pointer event to the app that owns a volume, in the volume's own
## coordinates. `point` is where the ray meets its collider, or null.
func deliver_volume(volume_id: int, pointer: int, phase: int, origin: Vector3, direction: Vector3, point = null):
	var volume = registry.get_volume(volume_id)
	if not volume:
		return
	_send_volume(volume.owner, _volume_event(pointer, phase, origin, direction, point))

# on-pointer's flattened arguments: pointer-id, phase, x, y.
func _send(owner: int, event: Array):
	_pressed.track(owner, event[0], event[1], event)
	var app: App = _apps.get(owner)
	if app:
		_guard(app, APPLICATION + "on-pointer", event)

# on-volume-pointer's flattened arguments: pointer-id, phase, the ray's origin and
# direction, then the option<vec3> point as a flag and three floats.
func _volume_event(pointer: int, phase: int, origin: Vector3, direction: Vector3, point) -> Array:
	var hit: Vector3 = point if point is Vector3 else Vector3.ZERO
	return [pointer, phase, origin.x, origin.y, origin.z, direction.x, direction.y, direction.z,
			1 if point is Vector3 else 0, hit.x, hit.y, hit.z]

func _send_volume(owner: int, event: Array):
	_pressed_volumes.track(owner, event[0], event[1], event)
	var app: App = _apps.get(owner)
	if app:
		_guard(app, VOLUME_APPLICATION + "on-volume-pointer", event)

## Tells each volume's app when what holds its volume up has changed since it
## was last told. `placed` maps volume IDs to a Support. A volume starts
## floating, so one that is never set down is never told.
func tell_supports(placed: Dictionary):
	for id in _supports.keys():
		if not registry.has_volume(id):
			_supports.erase(id)
	for id in placed:
		var volume = registry.get_volume(id)
		if not volume or _supports.get(id, Support.FLOATING) == placed[id]:
			continue
		_supports[id] = placed[id]
		var app: App = _apps.get(volume.owner)
		if app:
			_guard(app, VOLUME_APPLICATION + "on-volume-support", [placed[id]])

## Ends every open press, on a panel or a volume, with a cancel where it was last seen.
func cancel_presses():
	for open in _pressed.drain():
		var app: App = _apps.get(open[0])
		var event: Array = open[1].duplicate()
		event[1] = Phase.CANCEL
		if app:
			_guard(app, APPLICATION + "on-pointer", event)
	for open in _pressed_volumes.drain():
		var app: App = _apps.get(open[0])
		var event: Array = open[1].duplicate()
		event[1] = Phase.CANCEL
		if app:
			_guard(app, VOLUME_APPLICATION + "on-volume-pointer", event)

func _second() -> int:
	return floori(clock.now_ms() / 1000.0)

# Ticks every timed app once if the wall-clock second has changed since the last tick.
func _tick():
	var second := _second()
	if second == _last_second:
		return
	_last_second = second
	for app in _apps.values():
		if app.timed:
			_guard(app, TICK, [])

# Calls into an app; a trap or refused import terminates that app only.
func _guard(app: App, export_name: String, args: Array):
	var trap = app.guest.invoke(export_name, args)
	if trap:
		fault.emit(app.name, trap)
		terminate(app.owner)
