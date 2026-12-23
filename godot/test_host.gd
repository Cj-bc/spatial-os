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
