extends SceneTree

# Host core without rendering: registry, guests and lifecycle. Every method named
# test_* runs once against fresh objects; a failed check names the test.
const Registry = preload("res://registry.gd")
const Guest = preload("res://guest.gd")
const INIT := "spatial:system/application@0.1.0#init"
const TICK := "spatial:system/ticker@0.1.0#tick"
## 2026-12-07T00:00:00Z
const DEC_7 := 1_796_601_600_000

## A clock the test moves by hand. `ms` is UTC; `offset` is seconds east of UTC.
class FakeClock:
	var ms: float
	var offset: float
	func _init(at: float, east := 0.0):
		ms = at
		offset = east
	func now_ms() -> float:
		return ms
	func utc_offset(_at_ms: float) -> float:
		return offset

var failures := []
var current := ""

func _initialize():
	run.call_deferred()

func run():
	var ran := 0
	for method in get_method_list():
		if method.name.begins_with("test_"):
			current = method.name
			await call(method.name)
			ran += 1
	for failure in failures:
		printerr("FAIL ", failure)
	print("host tests: %d run, %d failed" % [ran, failures.size()])
	quit(1 if failures else 0)

func check(ok: bool, what: String):
	if not ok:
		failures.append("%s: %s" % [current, what])

func fails(result, containing := "") -> bool:
	return result is String and (containing.is_empty() or result.contains(containing))

func test_registry_enforces_sizes_quotas_and_ownership():
	var r := Registry.new()
	var a := r.new_owner()
	var b := r.new_owner()
	check(fails(r.create(a, 0, 10)), "zero width")
	check(fails(r.create(a, Registry.MAX_DIMENSION + 1, 10)), "too wide")
	var id = r.create(a, 2, 2)
	check(id is int, "a surface")
	check(fails(r.update(a, id, PackedByteArray([0, 0, 0]))), "short update")
	var bytes := PackedByteArray()
	bytes.resize(16)
	check(fails(r.update(b, id, bytes)), "someone else's update")
	check(fails(r.release(b, id)), "someone else's release")
	bytes.fill(7)
	check(r.update(a, id, bytes) == null, "a good update")
	bytes.fill(9)
	check(r.get_surface(id).pixels[0] == 7, "the registry keeps its own copy")
	check(r.get_surface(id).version == 1, "an update bumps the version")

	for i in range(1, Registry.MAX_SURFACES_PER_OWNER):
		r.create(a, 1, 1)
	check(fails(r.create(a, 1, 1), "for this component"), "per-owner quota")
	while r.surfaces().size() < Registry.MAX_SURFACES:
		r.create(r.new_owner(), 1, 1)
	check(fails(r.create(r.new_owner(), 1, 1), "too many surfaces"), "total quota")
	r.release_owner(a)
	check(r.owned_by(a).is_empty(), "released with its owner")
	check(r.create(b, 1, 1) > id, "IDs are not reused")

func box_mesh(h: float) -> Dictionary:
	return {
		"positions": PackedFloat32Array([-h, -h, h, h, -h, h, 0, h, h]),
		"normals": PackedFloat32Array([0, 0, 1, 0, 0, 1, 0, 0, 1]),
		"colors": PackedByteArray([255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255]),
		"indices": PackedInt32Array([0, 1, 2]),
	}

func update_with(r, owner, id, mesh: Dictionary, changes := {}):
	var m := mesh.merged(changes, true)
	return r.update_volume(owner, id, m.positions, m.normals, m.colors, m.indices)

func test_registry_checks_volume_sizes_meshes_colliders_quotas_and_ownership():
	var r := Registry.new()
	var a := r.new_owner()
	var b := r.new_owner()
	var size := Vector3(0.2, 0.2, 0.2)
	check(fails(r.create_volume(a, Vector3(0.2, 0, 0.2))), "flat box")
	check(fails(r.create_volume(a, Vector3(0.2, 0.2, Registry.MAX_VOLUME_SIZE + 1))), "huge box")
	check(fails(r.create_volume(a, Vector3(NAN, 0.2, 0.2))), "NaN box")
	var surface = r.create(a, 1, 1)
	var id = r.create_volume(a, size)
	check(id > surface, "surfaces and volumes share one ID space")
	check(r.get_surface(id) == null, "a volume is not a surface")

	var good := box_mesh(0.1)
	check(update_with(r, a, id, good) == null, "a good mesh")
	check(r.get_volume(id).version == 1, "an update bumps the version")

	var nine := PackedFloat32Array()
	nine.resize(9)
	var nan_normals := nine.duplicate()
	nan_normals.fill(NAN)
	var outside := nine.duplicate()
	outside.fill(1)
	var too_fine := PackedInt32Array()
	too_fine.resize(3 * (Registry.MAX_COLLIDER_TRIANGLES + 1))
	var bad := {
		"vertex outside the box": update_with(r, a, id, good, {"positions": PackedFloat32Array([0.2, 0, 0, 0, 0, 0, 0, 0, 0])}),
		"NaN vertex": update_with(r, a, id, good, {"positions": PackedFloat32Array([NAN, 0, 0, 0, 0, 0, 0, 0, 0])}),
		"partial vertex": update_with(r, a, id, good, {"positions": PackedFloat32Array([0, 0, 0, 0, 0, 0, 0, 0])}),
		"index past the end": update_with(r, a, id, good, {"indices": PackedInt32Array([0, 1, 3])}),
		"negative index": update_with(r, a, id, good, {"indices": PackedInt32Array([0, 1, -1])}),
		"partial triangle": update_with(r, a, id, good, {"indices": PackedInt32Array([0, 1])}),
		"too few normals": update_with(r, a, id, good, {"normals": PackedFloat32Array([0, 0, 1, 0, 0, 1])}),
		"NaN normal": update_with(r, a, id, good, {"normals": nan_normals}),
		"too few colors": update_with(r, a, id, good, {"colors": PackedByteArray([1, 2, 3, 4, 5, 6, 7, 8])}),
		"someone else's volume": update_with(r, b, id, good),
		"collider outside the box": r.set_collider(a, id, outside, PackedInt32Array([0, 1, 2])),
		"collider too fine": r.set_collider(a, id, nine, too_fine),
		"someone else's collider": r.set_collider(b, id, good.positions, good.indices),
		"someone else's release": r.release_volume(b, id),
	}
	for what in bad:
		check(fails(bad[what]), what)
	check(r.get_volume(id).version == 1, "a rejected update changes nothing")
	check(r.set_collider(a, id, good.positions, good.indices) == null, "a good collider")
	check(r.get_volume(id).collider_indices == good.indices, "the collider is kept")

	r.create_volume(a, size)
	check(fails(r.create_volume(a, size), "for this component"), "per-owner quota")
	while r.volumes().size() < Registry.MAX_VOLUMES:
		r.create_volume(r.new_owner(), size)
	check(fails(r.create_volume(r.new_owner(), size), "too many volumes"), "total quota")
	r.release_owner(a)
	check(r.volumes_owned_by(a).is_empty(), "volumes released with their owner")
	check(r.owned_by(a).is_empty(), "surfaces released with their owner")

func wasm(app: String) -> PackedByteArray:
	var bundled := "res://apps/%s.wasm" % app
	if FileAccess.file_exists(bundled):
		return FileAccess.get_file_as_bytes(bundled)
	return FileAccess.get_file_as_bytes("res://test_apps/%s.wasm" % app)

## A guest for a new owner, opened for `world`. The result of `open` is in `problem`.
func open(r, app: String, world := "app", clock = FakeClock.new(DEC_7)) -> Guest:
	var guest := Guest.new(r, r.new_owner(), clock)
	guest.problem = guest.open(wasm(app), world)
	return guest

func test_a_window_app_draws_into_its_own_window():
	var r := Registry.new()
	var counter := open(r, "counter")
	check(counter.problem == null, "opens: %s" % counter.problem)
	check(counter.invoke(INIT, []) == null, "init runs")
	var owned := r.owned_by(counter.owner)
	check(owned.size() == 1 and owned[0].version > 0, "one window, drawn")

func test_a_component_with_an_unauthorized_import_does_not_instantiate():
	var r := Registry.new()
	check(fails(open(r, "rogue").problem, "test:fixtures/steal"), "rogue refused")

func test_the_clock_interface_is_granted_only_to_timed_launches():
	var r := Registry.new()
	check(fails(open(r, "clock").problem, "spatial:system/"), "clock as a plain app")
	# The clock also needs volumes, which a timed-app launch does not grant.
	check(fails(open(r, "clock", "timed-app").problem, "spatial:system/volumes"), "clock as timed-app")
	# And the wall clock, which a volume-app launch does not grant.
	check(fails(open(r, "clock", "volume-app").problem, "spatial:system/clock"), "clock as volume-app")
	# A plain app launched as timed-app has no ticker to call.
	check(fails(open(r, "counter", "timed-app").problem, "spatial:system/ticker"), "counter as timed-app")
	check(open(r, "clock", "timed-volume-app").problem == null, "clock as timed-volume-app")

func test_the_volumes_interface_is_granted_only_to_volume_launches():
	var r := Registry.new()
	check(fails(open(r, "cube").problem, "spatial:system/volumes"), "cube as a plain app")
	# A plain app launched as volume-app has no handler for volume events.
	check(fails(open(r, "counter", "volume-app").problem, "spatial:system/volume-application"),
			"counter as volume-app")
	check(open(r, "cube", "volume-app").problem == null, "cube as volume-app")
	check(r.volumes().is_empty() and r.surfaces().is_empty(), "nothing was created")

func test_a_refused_import_call_traps_the_guest():
	var r := Registry.new()
	var liar := open(r, "liar")
	check(liar.problem == null, "opens")
	# Its init sends 3 bytes for a 16x16 window.
	check(fails(liar.invoke(INIT, [])), "init traps")
	check(r.owned_by(liar.owner)[0].version == 0, "the window was not drawn")

func test_one_instances_handles_are_useless_to_another():
	var r := Registry.new()
	var counter := open(r, "counter")
	counter.invoke(INIT, [])
	var other := Guest.new(r, r.new_owner(), FakeClock.new(DEC_7))
	var pixels := PackedByteArray()
	pixels.resize(256 * 256 * 4)
	var version: int = r.owned_by(counter.owner)[0].version
	check(fails(other.window_update(1, pixels)), "update through a handle it never got")
	check(fails(other.window_drop(1)), "drop through a handle it never got")
	check(r.owned_by(counter.owner)[0].version == version, "the window is untouched")

func test_dropping_a_window_releases_it():
	var r := Registry.new()
	var guest := Guest.new(r, r.new_owner(), FakeClock.new(DEC_7))
	var handle = guest.window_new(2, 2)
	check(r.surfaces().size() == 1, "created")
	check(guest.window_drop(handle) == null and r.surfaces().is_empty(), "released")
	check(fails(guest.window_drop(handle)), "a handle drops once")

func test_the_clock_app_shows_local_time():
	var dots := func(clock) -> PackedFloat32Array:
		var r := Registry.new()
		var guest := open(r, "clock", "timed-volume-app", clock)
		guest.invoke(INIT, [])
		return r.volumes_owned_by(guest.owner)[0].positions
	# 00:00 UTC seen from UTC+9 is the same wall time as 09:00 UTC seen from UTC.
	var tokyo: PackedFloat32Array = dots.call(FakeClock.new(DEC_7, 9 * 3600))
	var utc: PackedFloat32Array = dots.call(FakeClock.new(DEC_7 + 9 * 3600 * 1000, 0))
	var midnight: PackedFloat32Array = dots.call(FakeClock.new(DEC_7, 0))
	check(not tokyo.is_empty() and tokyo == utc, "the offset is applied")
	check(tokyo != midnight, "and it matters")

func test_the_clock_binding_gives_whole_seconds_and_rejects_times_it_cannot_represent():
	var r := Registry.new()
	var guest := Guest.new(r, r.new_owner(), FakeClock.new(DEC_7 + 999, 3600))
	check(guest.clock_now() == DEC_7 / 1000, "whole seconds")
	check(guest.clock_utc_offset(DEC_7 / 1000, 0) == 3600, "the offset")
	check(fails(guest.clock_utc_offset(1 << 62, 0)), "a time past what the host can represent")
	var broken := Guest.new(r, r.new_owner(), FakeClock.new(0, 0.5))
	check(fails(broken.clock_utc_offset(0, 0)), "a fractional offset")

const Host = preload("res://host.gd")
const PLUS := Vector2(128, 192)
enum Phase { MOVE, DOWN, UP, CANCEL }

## Font cells lit in the counter's digit color: "0" lights 12, "1" lights 8.
func digit_cells(pixels: PackedByteArray) -> float:
	var n := 0
	for i in range(0, pixels.size(), 4):
		if pixels[i] == 240 and pixels[i + 1] == 240 and pixels[i + 2] == 240:
			n += 1
	return n / 144.0

class Recorder:
	var faults := []
	var changes := 0
	func fault(who: String, _problem: String):
		faults.append(who)
	func changed():
		changes += 1

func boot(clock = FakeClock.new(DEC_7)) -> Array:
	var host := Host.new(clock)
	var seen := Recorder.new()
	host.fault.connect(seen.fault)
	host.changed.connect(seen.changed)
	return [host, seen]

func surface_of(host, owner: int):
	return host.registry.owned_by(owner)[0]

func click(host, owner: int, at: Vector2, pointer := 1):
	var id: int = surface_of(host, owner).id
	host.deliver(id, pointer, Phase.DOWN, at)
	host.deliver(id, pointer, Phase.UP, at)

func test_launched_apps_start_at_the_next_frame_and_take_clicks():
	var booted := boot()
	var host: Host = booted[0]
	var seen: Recorder = booted[1]
	var counter = host.launch("counter", wasm("counter"))
	var color = host.launch("color", wasm("color"))
	check(counter is int and color is int, "launched")
	check(host.registry.surfaces().is_empty(), "not before the frame")
	host.begin_frame()
	check(seen.changes == 1, "one change")
	host.begin_frame()
	check(seen.changes == 1, "a frame with no lifecycle change reports none")
	check(digit_cells(surface_of(host, counter).pixels) == 12, "counter shows 0")
	var color_version: int = surface_of(host, color).version
	click(host, counter, PLUS)
	check(digit_cells(surface_of(host, counter).pixels) == 8, "counter shows 1")
	check(surface_of(host, color).version == color_version, "the color app saw nothing")

	var third = host.launch("counter", wasm("counter"))
	host.begin_frame()
	check(seen.changes == 2, "the third launch is a change")
	check(host.apps().map(func(a): return a.name) == ["counter", "color", "counter"], "in launch order")
	click(host, third, PLUS)
	check(digit_cells(surface_of(host, third).pixels) == 8, "the new counter shows 1")
	check(seen.faults.is_empty(), "no faults")

func test_a_launch_refused_by_its_world_leaves_nothing_behind():
	var host: Host = boot()[0]
	check(fails(host.launch("rogue", wasm("rogue")), "test:fixtures/steal"), "rogue")
	check(fails(host.launch("cube", wasm("cube")), "spatial:system/volumes"), "cube as a plain app")
	host.begin_frame()
	check(host.apps().is_empty() and host.registry.surfaces().is_empty(), "nothing started")

func test_an_invalid_surface_update_terminates_only_the_offending_app():
	var booted := boot()
	var host: Host = booted[0]
	var seen: Recorder = booted[1]
	var counter = host.launch("counter", wasm("counter"))
	var liar = host.launch("liar", wasm("liar"))
	host.begin_frame() # liar's init sends 3 bytes for a 16x16 surface
	check(seen.faults == ["liar"], "liar faulted: %s" % [seen.faults])
	host.begin_frame() # termination applies here
	check(host.registry.owned_by(liar).is_empty(), "its window is released")
	check(host.apps().map(func(a): return a.name) == ["counter"], "only the counter is left")
	click(host, counter, PLUS)
	check(digit_cells(surface_of(host, counter).pixels) == 8, "the counter still works")

func test_terminating_an_app_releases_what_it_owns_at_the_next_frame():
	var host: Host = boot()[0]
	var counter = host.launch("counter", wasm("counter"))
	var cube = host.launch("cube", wasm("cube"), "volume-app")
	host.begin_frame()
	host.terminate(cube)
	check(host.registry.volumes().size() == 1, "not before the frame")
	host.begin_frame()
	check(host.registry.volumes().is_empty(), "its volume is released")
	check(host.apps().map(func(a): return a.owner) == [counter], "the counter is left")

func test_apps_past_the_surface_limit_fault_alone_and_the_others_keep_running():
	var booted := boot()
	var host: Host = booted[0]
	var seen: Recorder = booted[1]
	var counter = host.launch("counter", wasm("counter"))
	for i in Registry.MAX_SURFACES:
		host.launch("color", wasm("color"))
	host.begin_frame()
	check(seen.faults == ["color"], "only the one that found no room: %s" % [seen.faults])
	host.begin_frame()
	check(host.apps().size() == Registry.MAX_SURFACES, "the rest run")
	click(host, counter, PLUS)
	check(digit_cells(surface_of(host, counter).pixels) == 8, "the counter still works")

func test_the_clock_app_redraws_once_each_new_second_and_not_in_between():
	var clock := FakeClock.new(DEC_7 + 100)
	var booted := boot(clock)
	var host: Host = booted[0]
	var owner = host.launch("clock", wasm("clock"), "timed-volume-app")
	host.begin_frame()
	var volume = host.registry.volumes_owned_by(owner)[0]
	var v0: int = volume.version
	var p0: PackedFloat32Array = volume.positions
	clock.ms += 800
	host.begin_frame()
	check(volume.version == v0, "same second, no tick")
	clock.ms += 200
	host.begin_frame()
	check(volume.version == v0 + 1, "the next second ticks once")
	check(volume.positions != p0, "the seconds changed")
	host.begin_frame()
	check(volume.version == v0 + 1, "and not again")
	check(booted[1].faults.is_empty(), "no faults")

func test_a_volumes_app_is_told_when_what_holds_it_up_changes_and_only_then():
	var host: Host = boot()[0]
	var owner = host.launch("clock", wasm("clock"), "timed-volume-app")
	host.begin_frame()
	var volume = host.registry.volumes_owned_by(owner)[0]
	# Dots of the shadow are the black vertices; the text is never black.
	var shadow := func() -> int:
		var n := 0
		for i in range(0, volume.colors.size(), 4):
			if volume.colors[i] + volume.colors[i + 1] + volume.colors[i + 2] == 0:
				n += 1
		return n
	var v0: int = volume.version
	check(shadow.call() == 0, "floating: no shadow")
	host.tell_supports({volume.id: Host.Support.FLOATING})
	check(volume.version == v0, "a volume starts floating, so that is no change")
	host.tell_supports({volume.id: Host.Support.RESTING})
	check(volume.version == v0 + 1, "told once")
	check(shadow.call() > 0, "resting on a surface, it casts a shadow")
	host.tell_supports({volume.id: Host.Support.RESTING})
	check(volume.version == v0 + 1, "and not told again while it stays there")
	host.tell_supports({volume.id: Host.Support.MOUNTED})
	check(volume.version == v0 + 2 and shadow.call() == 0, "on a wall: no shadow")

func test_cancelling_presses_ends_the_open_ones_once():
	var host: Host = boot()[0]
	var counter = host.launch("counter", wasm("counter"))
	host.begin_frame()
	var surface = surface_of(host, counter)
	var before: PackedByteArray = surface.pixels
	host.deliver(surface.id, 1, Phase.DOWN, PLUS)
	check(surface.pixels != before, "the button shows pressed")
	host.cancel_presses()
	check(surface.pixels == before, "released by the cancel")
	# Presses that ended normally are not cancelled again.
	click(host, counter, PLUS)
	var clicked: int = surface.version
	host.cancel_presses()
	check(surface.version == clicked, "nothing was delivered")

func test_a_terminated_app_is_not_sent_a_cancel():
	var booted := boot()
	var host: Host = booted[0]
	var counter = host.launch("counter", wasm("counter"))
	var cube = host.launch("cube", wasm("cube"), "volume-app")
	host.begin_frame()
	host.deliver(surface_of(host, counter).id, 1, Phase.DOWN, PLUS)
	var volume = host.registry.volumes_owned_by(cube)[0]
	host.deliver_volume(volume.id, 2, Phase.DOWN, Vector3.BACK, Vector3.FORWARD, Vector3(0, 0, 0.15))
	host.terminate(counter)
	host.terminate(cube)
	host.begin_frame()
	host.cancel_presses()
	check(booted[1].faults.is_empty(), "no faults")

# --- The compositor: frame() through the canonical ABI, and its checks ---

const SpatialCompositor = preload("res://compositor.gd")

func ev(pointer: int, phase: int, ray = null) -> Dictionary:
	return {"pointer_id": pointer, "phase": phase, "ray": ray}

func ray(origin: Vector3, direction: Vector3) -> Dictionary:
	return {"origin": origin, "direction": direction}

func a_result(r, surface_id: int, volume_id: int) -> Dictionary:
	var v3 := Vector3(0, 0, -2)
	var turn := Quaternion.IDENTITY
	return {
		"quads": [{"surface_id": surface_id, "center": v3, "orientation": turn, "width": 1.0, "height": 1.0}],
		"deliveries": [{"surface_id": surface_id, "event": {"pointer_id": 1, "phase": Phase.DOWN, "x": 1.0, "y": 1.0}}],
		"cursors": [],
		"focus": null,
		"decorations": [{"center": v3, "orientation": turn, "width": 1.0, "height": 0.1, "kind": 0, "style": 1, "opacity": 1.0}],
		"volumes": [{"volume_id": volume_id, "center": v3, "orientation": turn, "scale": 1.0, "support": 0}],
		"volume_deliveries": [{"volume_id": volume_id, "event": {"pointer_id": 1, "phase": Phase.DOWN,
				"origin": v3, "direction": Vector3(1, 0, -2), "point": v3}}],
		"dismissals": [],
	}

## `result` with the first entry of `list` changed by `changes`, or replaced by `entries`.
func altered(result: Dictionary, list: String, changes = {}, entries = null) -> Dictionary:
	var copy := result.duplicate(true)
	if entries != null:
		copy[list] = entries
	elif list == "focus":
		copy.focus = changes
	else:
		var first: Dictionary = copy[list][0]
		for key in changes:
			if first.has(key):
				first[key] = changes[key]
			else:
				first.event[key] = changes[key]
	return copy

func test_compositor_output_is_validated_before_use():
	var r := Registry.new()
	var id: int = r.create(r.new_owner(), 4, 4)
	var vol: int = r.create_volume(r.new_owner(), Vector3(0.3, 0.3, 0.3))
	var ok := a_result(r, id, vol)
	var input := [ev(1, Phase.DOWN)]
	check(SpatialCompositor.validate(ok, r, input) is Dictionary, "a good frame passes: %s" % [SpatialCompositor.validate(ok, r, input)])
	var focused = SpatialCompositor.validate(altered(ok, "focus", vol), r, input)
	check(focused is Dictionary and focused.frame.focus.id == vol, "a volume can have focus")
	# A frame of four strips around every panel the registry can hold, a four-strip snap
	# guide and a two-strip resize corner for every pointer, and a plate under every volume.
	var most := 4 * Registry.MAX_SURFACES + 6 * SpatialCompositor.MAX_POINTERS + Registry.MAX_VOLUMES
	var handle: Dictionary = ok.decorations[0]
	var many := []
	for i in most:
		many.append(handle)
	check(SpatialCompositor.validate(altered(ok, "decorations", {}, many), r, input) is Dictionary, "the most decorations")
	# The 0.3 m cube may be drawn as large as the limit allows, and as small as wanted.
	var largest := Registry.MAX_PLACED_SIZE / 0.3
	check(SpatialCompositor.validate(altered(ok, "volumes", {"scale": largest * 0.999}), r, input) is Dictionary, "largest")
	check(SpatialCompositor.validate(altered(ok, "volumes", {"scale": 0.01}), r, input) is Dictionary, "smallest")
	var dismissing = SpatialCompositor.validate(altered(ok, "dismissals", {}, [id, vol]), r, input)
	check(dismissing is Dictionary and dismissing.dismissed.size() == 2, "dismissals name owners")

	var nan3 := Vector3(NAN, 0, -2)
	var bad := {
		"unknown surface": altered(ok, "quads", {"surface_id": 99}),
		"duplicate quad": altered(ok, "quads", {}, [ok.quads[0], ok.quads[0]]),
		"NaN center": altered(ok, "quads", {"center": nan3}),
		"zero width": altered(ok, "quads", {"width": 0.0}),
		"huge quad": altered(ok, "quads", {"height": 1e6}),
		"delivery to unknown surface": altered(ok, "deliveries", {"surface_id": 99}),
		"delivery for absent pointer": altered(ok, "deliveries", {"pointer_id": 5}),
		"too many deliveries": altered(ok, "deliveries", {}, [ok.deliveries[0], ok.deliveries[0], ok.deliveries[0]]),
		"Infinite coordinates": altered(ok, "deliveries", {"x": INF}),
		"unknown focus": altered(ok, "focus", 99),
		"quad rotation that scales": altered(ok, "quads", {"orientation": Quaternion(0, 0, 0, 2)}),
		"quad rotation of zero": altered(ok, "quads", {"orientation": Quaternion(0, 0, 0, 0)}),
		"quad rotation with NaN": altered(ok, "quads", {"orientation": Quaternion(NAN, 0, 0, 1)}),
		"decoration rotation that scales": altered(ok, "decorations", {"orientation": Quaternion(0, 0, 0, 2)}),
		"decoration rotation with Infinity": altered(ok, "decorations", {"orientation": Quaternion(0, INF, 0, 1)}),
		"NaN decoration": altered(ok, "decorations", {"center": nan3}),
		"NaN decoration opacity": altered(ok, "decorations", {"opacity": NAN}),
		"decoration opacity above 1": altered(ok, "decorations", {"opacity": 1.5}),
		"negative decoration opacity": altered(ok, "decorations", {"opacity": -0.1}),
		"zero-size decoration": altered(ok, "decorations", {"height": 0.0}),
		"huge decoration": altered(ok, "decorations", {"width": 1e6}),
		"unknown decoration kind": altered(ok, "decorations", {"kind": 6}),
		"unknown decoration style": altered(ok, "decorations", {"style": 4}),
		"too many decorations": altered(ok, "decorations", {}, many + [handle]),
		"unknown volume": altered(ok, "volumes", {"volume_id": 99}),
		"a surface placed as a volume": altered(ok, "volumes", {"volume_id": id}),
		"duplicate volume": altered(ok, "volumes", {}, [ok.volumes[0], ok.volumes[0]]),
		"NaN volume center": altered(ok, "volumes", {"center": nan3}),
		"volume rotation that scales": altered(ok, "volumes", {"orientation": Quaternion(0, 0, 0, 2)}),
		"volume scale of zero": altered(ok, "volumes", {"scale": 0.0}),
		"unknown volume support": altered(ok, "volumes", {"support": 3}),
		"negative volume scale": altered(ok, "volumes", {"scale": -1.0}),
		"NaN volume scale": altered(ok, "volumes", {"scale": NAN}),
		"volume scaled past the limit": altered(ok, "volumes", {"scale": largest * 1.01}),
		"volume delivery to unknown volume": altered(ok, "volume_deliveries", {"volume_id": 99}),
		"volume delivery to a surface": altered(ok, "volume_deliveries", {"volume_id": id}),
		"volume delivery for absent pointer": altered(ok, "volume_deliveries", {"pointer_id": 5}),
		"too many volume deliveries": altered(ok, "volume_deliveries", {},
				[ok.volume_deliveries[0], ok.volume_deliveries[0], ok.volume_deliveries[0]]),
		"NaN volume ray": altered(ok, "volume_deliveries", {"origin": nan3}),
		"Infinite volume point": altered(ok, "volume_deliveries", {"point": Vector3(INF, 0, 0)}),
		"dismissal of an unknown surface": altered(ok, "dismissals", {}, [99]),
		"NaN cursor": altered(ok, "cursors", {}, [{"pointer_id": 1, "ray": ray(Vector3.ZERO, nan3),
				"end": Vector3.ZERO, "hit": false}]),
	}
	var dismissals := []
	for i in Registry.MAX_SURFACES + Registry.MAX_VOLUMES + 1:
		dismissals.append(id)
	bad["too many dismissals"] = altered(ok, "dismissals", {}, dismissals)
	for what in bad:
		check(fails(SpatialCompositor.validate(bad[what], r, input)), what)

# Booted like the TypeScript tests: a compositor, the counter and the color app.
func boot_with(compositor := "compositor") -> Dictionary:
	var booted := boot()
	var host: Host = booted[0]
	check(host.use_compositor(compositor, wasm(compositor)) == null, "the compositor opens")
	var counter = host.launch("counter", wasm("counter"))
	var color = host.launch("color", wasm("color"))
	return {"host": host, "seen": booted[1], "counter": counter, "color": color, "first": host.frame([])}

func quad_of(frame: Dictionary, host, owner: int) -> Dictionary:
	var id: int = surface_of(host, owner).id
	for entry in frame.quads:
		if entry.surface.id == id:
			return entry.quad
	return {}

## A ray from the origin to pixel `at` of a surface, using the quad the compositor drew.
func ray_to(frame: Dictionary, host, owner: int, at: Vector2) -> Dictionary:
	var s = surface_of(host, owner)
	var quad := quad_of(frame, host, owner)
	# Panels are turned to face the origin, so measure along the panel's own axes.
	var turn: Quaternion = quad.orientation
	var dx: float = (at.x / s.width - 0.5) * quad.width
	var dy: float = (0.5 - at.y / s.height) * quad.height
	return ray(Vector3.ZERO, quad.center + turn * Vector3.RIGHT * dx + turn * Vector3.UP * dy)

func test_both_apps_draw_and_a_click_reaches_only_the_app_under_the_pointer():
	var b := boot_with()
	var host: Host = b.host
	check(b.first.quads.size() == 2, "two quads")
	check(digit_cells(surface_of(host, b.counter).pixels) == 12, "counter shows 0")
	var color_version: int = surface_of(host, b.color).version
	var at := ray_to(b.first, host, b.counter, PLUS)
	host.frame([ev(1, Phase.DOWN, at), ev(1, Phase.UP, at)])
	check(digit_cells(surface_of(host, b.counter).pixels) == 8, "counter shows 1")
	check(surface_of(host, b.color).version == color_version, "the color app saw nothing")
	check(b.seen.faults.is_empty(), "no faults: %s" % [b.seen.faults])

func test_down_and_up_in_separate_frames_still_click():
	var b := boot_with()
	var at := ray_to(b.first, b.host, b.counter, PLUS)
	b.host.frame([ev(1, Phase.DOWN, at)])
	b.host.frame([ev(1, Phase.MOVE, at)])
	b.host.frame([ev(1, Phase.UP, at)])
	check(digit_cells(surface_of(b.host, b.counter).pixels) == 8, "counter shows 1")

func test_dragging_off_the_button_before_release_does_not_click():
	var b := boot_with()
	b.host.frame([ev(1, Phase.DOWN, ray_to(b.first, b.host, b.counter, PLUS))])
	b.host.frame([ev(1, Phase.UP, ray_to(b.first, b.host, b.color, PLUS))])
	check(digit_cells(surface_of(b.host, b.counter).pixels) == 12, "no click")

func test_simultaneous_pointers_do_not_interfere():
	var b := boot_with()
	var host: Host = b.host
	var a := ray_to(b.first, host, b.counter, PLUS)
	var c := ray_to(b.first, host, b.color, Vector2(157, 212))
	host.frame([ev(1, Phase.DOWN, a), ev(2, Phase.DOWN, c)])
	host.frame([ev(1, Phase.MOVE, c), ev(2, Phase.MOVE, a)]) # each drags across the other's panel
	host.frame([ev(2, Phase.UP, c), ev(1, Phase.UP, a)])
	check(digit_cells(surface_of(host, b.counter).pixels) == 8, "counter shows 1")
	var px: PackedByteArray = surface_of(host, b.color).pixels
	var i := (80 * 256 + 128) * 4
	check(px.slice(i, i + 4) == PackedByteArray([70, 120, 240, 255]), "the swatch turned blue")

## The middle of the top strip of a panel's 4 cm frame.
func frame_top(q: Dictionary) -> Vector3:
	return q.center + q.orientation * Vector3.UP * (q.height / 2 + 0.02)

func test_dragging_a_handle_moves_one_panel_along_the_ray_and_the_apps_see_nothing():
	var b := boot_with()
	var host: Host = b.host
	var counter_before := quad_of(b.first, host, b.counter)
	var color_before := quad_of(b.first, host, b.color)
	var handle := frame_top(counter_before)
	var to := ray(Vector3.ZERO, handle + Vector3(0.4, 0.3, 0))
	var offset: Vector3 = handle - counter_before.center
	var versions := [surface_of(host, b.counter).version, surface_of(host, b.color).version]
	host.frame([ev(1, Phase.DOWN, ray(Vector3.ZERO, handle))])
	var moved: Dictionary = host.frame([ev(1, Phase.MOVE, to), ev(1, Phase.UP, to)])
	var now := quad_of(moved, host, b.counter)
	var grabbed: Vector3 = now.center + offset
	check(grabbed.distance_to(to.direction.normalized() * handle.length()) < 1e-3,
			"on the ray at the distance it was grabbed")
	check(quad_of(moved, host, b.color).center == color_before.center, "the other panel stayed put")
	check([surface_of(host, b.counter).version, surface_of(host, b.color).version] == versions, "no app saw input")
	var normal: Vector3 = now.orientation * Vector3.BACK
	check(normal.distance_to(-now.center.normalized()) < 1e-4, "it faces the origin")
	var at := ray_to(moved, host, b.counter, PLUS)
	host.frame([ev(2, Phase.DOWN, at), ev(2, Phase.UP, at)])
	check(digit_cells(surface_of(host, b.counter).pixels) == 8, "a click on the moved panel lands")

func test_pulling_a_panels_corner_enlarges_it_and_clicks_still_land():
	var b := boot_with()
	var host: Host = b.host
	var before := quad_of(b.first, host, b.counter)
	var turn: Quaternion = before.orientation
	var corner := func(k: float) -> Dictionary:
		return ray(Vector3.ZERO, before.center + turn * Vector3(k * before.width / 2 + 0.02, k * before.height / 2 + 0.02, 0))
	var version: int = surface_of(host, b.counter).version
	var hover: Dictionary = host.frame([ev(1, Phase.MOVE, corner.call(1.0))])
	check(hover.decorations.filter(func(d): return d.kind == SpatialCompositor.Decoration.HANDLE_ACTIVE).size() == 1,
			"the corner lights up under the pointer")
	host.frame([ev(1, Phase.DOWN, corner.call(1.0))])
	var grown: Dictionary = host.frame([ev(1, Phase.MOVE, corner.call(2.0)), ev(1, Phase.UP, corner.call(2.0))])
	var after := quad_of(grown, host, b.counter)
	check(absf(after.width - 2 * before.width) < 1e-3 and absf(after.height - 2 * before.height) < 1e-3, "twice the size")
	check(after.center == before.center, "it grew about its center")
	check(surface_of(host, b.counter).version == version, "the app saw no input")
	var at := ray_to(grown, host, b.counter, PLUS)
	host.frame([ev(2, Phase.DOWN, at), ev(2, Phase.UP, at)])
	check(digit_cells(surface_of(host, b.counter).pixels) == 8, "a click on the larger panel lands")

func test_walls_given_to_the_host_reach_the_compositor():
	var b := boot_with()
	var host: Host = b.host
	var panel := quad_of(b.first, host, b.counter)
	# A wall 10 cm behind the counter's panel, facing the viewer.
	var wall := {"id": 1, "kind": SpatialCompositor.PlaneKind.WALL, "center": Vector3(0, 0, panel.center.z - 0.1),
			"orientation": Quaternion.IDENTITY, "width": 4.0, "height": 3.0}
	var grab := ray(Vector3.ZERO, frame_top(panel))
	host.frame([ev(1, Phase.DOWN, grab)], [wall])
	var held: Dictionary = host.frame([ev(1, Phase.MOVE, grab)], [wall])
	check(held.decorations.filter(func(d): return d.kind == SpatialCompositor.Decoration.SNAP_GUIDE).size() == 1,
			"a guide shows on the wall")
	host.frame([ev(1, Phase.UP, grab)], [wall])
	var after := quad_of(host.frame([], [wall]), host, b.counter)
	check(absf(after.center.z - (wall.center.z + 0.01)) < 1e-4, "stuck to the wall: %s" % after.center.z)

func test_a_replacement_compositor_changes_placement_with_the_same_host():
	var side := boot_with("compositor")
	var stacked := boot_with("compositor-vertical")
	var centers := func(f): return f.quads.map(func(q): return q.quad.center)
	check(centers.call(side.first) != centers.call(stacked.first), "placed differently")
	check(stacked.first.quads.all(func(q): return q.quad.center.x == 0), "stacked in one column")
	var at := ray_to(stacked.first, stacked.host, stacked.counter, PLUS)
	stacked.host.frame([ev(1, Phase.DOWN, at), ev(1, Phase.UP, at)])
	check(digit_cells(surface_of(stacked.host, stacked.counter).pixels) == 8, "clicks land")

func test_a_compositor_replaced_while_running_takes_over_at_the_next_frame():
	var b := boot_with()
	var host: Host = b.host
	check(b.seen.changes == 1, "one change")
	check(host.use_compositor("compositor-vertical", wasm("compositor-vertical")) == null, "it opens")
	check(host.compositor_name == "compositor", "not before the frame")
	var stacked: Dictionary = host.frame([])
	check(host.compositor_name == "compositor-vertical", "after it")
	check(b.seen.changes == 2, "a change")
	check(stacked.quads.all(func(q): return q.quad.center.x == 0), "stacked in one column")
	var at := ray_to(stacked, host, b.counter, PLUS)
	host.frame([ev(1, Phase.DOWN, at), ev(1, Phase.UP, at)])
	check(digit_cells(surface_of(host, b.counter).pixels) == 8, "clicks land")

func test_replacing_the_compositor_cancels_the_presses_the_old_one_left_open():
	var b := boot_with()
	var host: Host = b.host
	var before: PackedByteArray = surface_of(host, b.counter).pixels
	var at := ray_to(b.first, host, b.counter, PLUS)
	host.frame([ev(1, Phase.DOWN, at)])
	check(surface_of(host, b.counter).pixels != before, "the button shows pressed")
	host.use_compositor("compositor", wasm("compositor"))
	host.frame([ev(1, Phase.MOVE, at)])
	check(surface_of(host, b.counter).pixels == before, "released by the cancel")
	host.frame([ev(1, Phase.UP, at)])
	check(digit_cells(surface_of(host, b.counter).pixels) == 12, "the up after it is no click")

func test_terminating_an_app_takes_its_surfaces_out_of_the_frame():
	var b := boot_with()
	b.host.terminate(b.counter)
	var frame: Dictionary = b.host.frame([])
	check(frame.quads.map(func(q): return q.surface.owner) == [b.color], "only the color panel")

func test_an_app_launched_while_running_gets_its_own_spot():
	var b := boot_with()
	var third = b.host.launch("counter", wasm("counter"))
	var frame: Dictionary = b.host.frame([])
	var centers: Array = frame.quads.map(func(q): return q.quad.center)
	for i in centers.size():
		for j in range(i + 1, centers.size()):
			check(centers[i].distance_to(centers[j]) >= 0.8, "panels do not overlap")
	var at := ray_to(frame, b.host, third, PLUS)
	b.host.frame([ev(1, Phase.DOWN, at), ev(1, Phase.UP, at)])
	check(digit_cells(surface_of(b.host, third).pixels) == 8, "the new counter shows 1")

func boot_cube() -> Dictionary:
	var booted := boot()
	var host: Host = booted[0]
	host.use_compositor("compositor", wasm("compositor"))
	var cube = host.launch("cube", wasm("cube"), "volume-app")
	return {"host": host, "cube": cube, "first": host.frame([]), "seen": booted[1]}

func test_a_click_on_the_cubes_collider_reaches_the_cube_which_repaints_that_face():
	var b := boot_cube()
	var host: Host = b.host
	check(b.first.volumes.size() == 1, "one volume placed")
	var volume = b.first.volumes[0].volume
	var placement: Dictionary = b.first.volumes[0].placement
	check(volume.owner == b.cube, "the cube's")
	var before: PackedByteArray = volume.colors
	var at := ray(Vector3.ZERO, placement.center)
	var down: Dictionary = host.frame([ev(1, Phase.DOWN, at)])
	check(down.focus == volume, "the cube has focus")
	host.frame([ev(1, Phase.UP, at)])
	check(volume.version == 2, "the cube drew again")
	var changed := 0
	for i in before.size():
		if volume.colors[i] != before[i]:
			changed += 1
	check(changed == 4 * 3, "four corners of one face, red green and blue: %d" % changed)

func test_two_hands_on_the_cubes_plate_scale_it_by_how_far_apart_they_move():
	var b := boot_cube()
	var host: Host = b.host
	var volume = b.first.volumes[0].volume
	var placement: Dictionary = b.first.volumes[0].placement
	var side: float = volume.size.x
	var turn: Quaternion = placement.orientation
	var right := turn * Vector3.RIGHT
	var up := turn * Vector3.UP
	var front := turn * Vector3.BACK
	# Two spots on the rim of the plate, 1 cm under the box.
	var out := side / 2 + 0.02
	var spot := func(sideways: float) -> Vector3:
		return placement.center + front * out + right * sideways - up * (side / 2 + 0.01)
	var spots := [spot.call(0.0), spot.call(-out)]
	var hands := [Vector3(0.2, -0.3, -0.4), Vector3(-0.2, -0.3, -0.4)]
	host.frame([ev(1, Phase.DOWN, ray(hands[0], spots[0] - hands[0]))])
	host.frame([ev(2, Phase.DOWN, ray(hands[1], spots[1] - hands[1]))])
	var half: Vector3 = (spots[1] - spots[0]) / 2
	var apart := [ray(hands[0] - half, spots[0] - hands[0]), ray(hands[1] + half, spots[1] - hands[1])]
	var grown: Dictionary = host.frame([ev(1, Phase.MOVE, apart[0]), ev(2, Phase.MOVE, apart[1])])
	var scale: float = grown.volumes[0].placement.scale
	check(absf(scale - 2) < 1e-3, "scale %s" % scale)
	host.frame([ev(1, Phase.UP, apart[0]), ev(2, Phase.UP, apart[1])])
	check(volume.version == 1, "the cube saw no input")
	check(host.frame([]).volumes[0].placement.scale == scale, "it keeps its size")

func test_a_volume_pulled_larger_by_its_plates_corner_is_drawn_scaled_and_still_takes_clicks():
	var b := boot_cube()
	var host: Host = b.host
	var volume = b.first.volumes[0].volume
	var placement: Dictionary = b.first.volumes[0].placement
	check(placement.scale == 1, "drawn at its own size")
	var side: float = volume.size.x
	var turn: Quaternion = placement.orientation
	# The middle of the plate's rim at its front-right corner, for the cube `k` times as
	# large. The plate lies 1 cm under the box and stays put while the box grows up from it.
	var corner := func(k: float) -> Dictionary:
		var out := k * side / 2 + 0.02
		return ray(Vector3.ZERO, placement.center + turn * (Vector3(out, 0, out) - Vector3.UP * (side / 2 + 0.01)))
	host.frame([ev(1, Phase.DOWN, corner.call(1.0))])
	var grown: Dictionary = host.frame([ev(1, Phase.MOVE, corner.call(2.0)), ev(1, Phase.UP, corner.call(2.0))])
	var after: Dictionary = grown.volumes[0].placement
	check(absf(after.scale - 2) < 1e-3, "scale %s" % after.scale)
	check(absf(after.center.y - (placement.center.y + side / 2)) < 1e-3, "it grew up from its plate")
	check(volume.version == 1, "the cube saw no input")
	var at := ray(Vector3.ZERO, after.center)
	host.frame([ev(2, Phase.DOWN, at)])
	host.frame([ev(2, Phase.UP, at)])
	check(volume.version == 2, "a click on the larger cube reaches it")

func test_a_compositor_that_traps_draws_nothing_and_the_apps_keep_running():
	var b := boot_with()
	var host: Host = b.host
	# A compositor with no instance behind it fails every call, as a trapped one does.
	host._compositor.guest = Guest.new(null, 0, null)
	var frame: Dictionary = host.frame([])
	check(frame.quads.is_empty(), "nothing drawn")
	check(b.seen.faults == ["compositor"], "the compositor faulted: %s" % [b.seen.faults])
	check(host.apps().size() == 2, "the apps run on")

# --- Input: the queue that orders a frame's input, with a grace period for lost tracking ---

const InputQueue = preload("res://input_queue.gd")

func phases(events: Array) -> Array:
	return events.map(func(e): return "%d:%s" % [e.pointer_id, ["move", "down", "up", "cancel"][e.phase]])

func forward() -> Dictionary:
	return ray(Vector3.ZERO, Vector3.FORWARD)

func test_the_input_queue_keeps_edge_order_then_pose_samples_and_drops_stale_ups():
	var q := InputQueue.new()
	q.sample(1, forward())
	q.down(1, forward())
	q.up(1, forward())
	q.down(2, forward())
	q.up(3, forward()) # never went down
	check(phases(q.drain()) == ["1:down", "1:up", "2:down", "1:move"], "edges first, then samples")
	q.remove(2)
	q.up(2, forward())
	check(phases(q.drain()) == ["2:cancel"], "removal cancels and the later up is stale")
	check(q.drain().is_empty(), "drained")

func test_a_pressed_pointer_that_loses_tracking_is_held_for_a_grace_period_then_cancelled():
	var q := InputQueue.new()
	q.down(1, forward())
	q.drain()
	q.lose(1, 1000)
	q.expire(1000 + InputQueue.GRACE_MS - 1)
	check(q.drain().is_empty(), "still held inside the grace period")
	q.expire(1000 + InputQueue.GRACE_MS)
	check(phases(q.drain()) == ["1:cancel"], "cancelled after it")

func test_losing_a_pointer_again_each_frame_does_not_extend_the_grace_period():
	var q := InputQueue.new()
	q.down(1, forward())
	q.drain()
	for t in range(1000, 1000 + InputQueue.GRACE_MS, 100):
		q.lose(1, t)
	q.expire(1000 + InputQueue.GRACE_MS)
	check(phases(q.drain()) == ["1:cancel"], "cancelled on time")

func test_a_pointer_whose_tracking_returns_in_time_keeps_its_press():
	var q := InputQueue.new()
	q.down(1, forward())
	q.drain()
	q.lose(1, 1000)
	q.sample(1, forward())
	q.expire(1000 + InputQueue.GRACE_MS * 10)
	check(phases(q.drain()) == ["1:move"], "tracked again")
	q.up(1, forward())
	check(phases(q.drain()) == ["1:up"], "the press survived the loss")

func test_a_pointer_that_is_not_pressed_is_dropped_at_once_when_tracking_is_lost():
	var q := InputQueue.new()
	q.sample(1, forward())
	q.drain()
	q.lose(1, 1000)
	check(phases(q.drain()) == ["1:cancel"], "dropped")

func test_a_release_while_tracking_is_lost_is_delivered_and_then_the_pointer_is_forgotten():
	var q := InputQueue.new()
	q.down(1, forward())
	q.lose(1, 1000)
	q.up(1)
	check(phases(q.drain()) == ["1:down", "1:up", "1:cancel"], "released, then forgotten")

func test_removal_cancels_capture_and_the_later_stale_up_is_suppressed():
	var b := boot_with()
	var host: Host = b.host
	var before: PackedByteArray = surface_of(host, b.counter).pixels
	var q := InputQueue.new()
	var at := ray_to(b.first, host, b.counter, PLUS)
	q.down(1, at)
	host.frame(q.drain())
	check(surface_of(host, b.counter).pixels != before, "the button shows pressed")
	q.remove(1)
	host.frame(q.drain())
	q.up(1, at)
	host.frame(q.drain())
	check(surface_of(host, b.counter).pixels == before, "no click, button released")

# --- Room planes as the compositor's WIT planes ---

const Room = preload("res://room.gd")

func rect(x0: float, x1: float, z0: float, z1: float) -> PackedVector2Array:
	return PackedVector2Array([Vector2(x0, z0), Vector2(x1, z0), Vector2(x1, z1), Vector2(x0, z1)])

func test_a_room_wall_becomes_a_plane_centered_on_its_polygon_facing_along_its_normal():
	# A wall 3 m ahead whose normal (its own +Y) points back at the viewer.
	var pose := Transform3D(Basis(Vector3.RIGHT, Vector3.BACK, Vector3.DOWN), Vector3(0, 1, -3))
	# Off-center along its own z, which runs downward here.
	var p := Room.plane(7, pose, rect(-2, 2, -1, 2), "wall")
	check(p.id == 7 and p.kind == SpatialCompositor.PlaneKind.WALL, "a wall")
	check(p.center.is_equal_approx(Vector3(0, 0.5, -3)), "center %s" % p.center)
	check(is_equal_approx(p.width, 4) and is_equal_approx(p.height, 3), "%s x %s" % [p.width, p.height])
	check((p.orientation * Vector3.BACK).is_equal_approx(Vector3.BACK), "it faces along the normal")
	check((p.orientation * Vector3.RIGHT).is_equal_approx(Vector3.RIGHT), "width along the plane's x")
	check(is_equal_approx(p.orientation.length(), 1), "a unit quaternion")

func test_a_room_floor_faces_up():
	var pose := Transform3D(Basis.IDENTITY, Vector3(0, -1.5, 0))
	var p := Room.plane(1, pose, rect(-1, 1, -2, 2), "floor")
	check(p.kind == SpatialCompositor.PlaneKind.FLOOR, "a floor")
	check((p.orientation * Vector3.BACK).is_equal_approx(Vector3.UP), "facing up")
	check(is_equal_approx(p.width, 2) and is_equal_approx(p.height, 4), "%s x %s" % [p.width, p.height])

func test_room_plane_kinds_come_from_the_label_or_failing_that_from_the_normal():
	var level := Transform3D.IDENTITY
	var upright := Transform3D(Basis(Vector3.RIGHT, Vector3.BACK, Vector3.DOWN), Vector3.ZERO)
	var kind := func(pose, label): return Room.plane(1, pose, rect(0, 1, 0, 1), label).kind
	check(kind.call(upright, "wall") == SpatialCompositor.PlaneKind.WALL, "wall")
	check(kind.call(level, "ceiling") == SpatialCompositor.PlaneKind.CEILING, "ceiling")
	check(kind.call(level, "table") == SpatialCompositor.PlaneKind.OTHER, "a table is a level surface, not a floor")
	check(kind.call(upright, "door") == SpatialCompositor.PlaneKind.OTHER, "a labelled door is not a wall")
	check(kind.call(upright, "") == SpatialCompositor.PlaneKind.WALL, "an unlabelled upright plane")
	check(kind.call(level, "") == SpatialCompositor.PlaneKind.OTHER, "an unlabelled level plane")
