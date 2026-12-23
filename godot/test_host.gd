extends SceneTree

# Host core without rendering: registry, guests and lifecycle. Every method named
# test_* runs once against fresh objects; a failed check names the test.
const Registry = preload("res://registry.gd")

var failures := []
var current := ""

func _initialize():
	run.call_deferred()

func run():
	for method in get_method_list():
		if method.name.begins_with("test_"):
			current = method.name
			await call(method.name)
	for failure in failures:
		printerr("FAIL ", failure)
	print("host tests: %d failed" % failures.size())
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
