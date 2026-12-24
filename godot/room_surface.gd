extends Node3D

# OpenXRFbSceneManager parents each scene to a tracked XRAnchor3D.
# Cache geometry only. Anchor poses can change after relocalization.
var label := ""
var polygon := PackedVector2Array()
var box := AABB()

func setup_scene(entity):
	for semantic in entity.get_semantic_labels():
		match semantic:
			"wall_face":
				label = "wall"
			"table", "desk", "floor":
				label = semantic
		if label != "":
			break
	if label == "":
		return
	if entity.is_component_enabled(entity.COMPONENT_TYPE_BOUNDED_2D):
		# Meta planes use XY with +Z normal. Snap planes use XZ with +Y normal.
		rotation.x = PI / 2
		for vertex in entity.get_boundary_2d():
			polygon.append(Vector2(vertex.x, -vertex.y))
		if polygon.size() < 3:
			var bounds: Rect2 = entity.get_bounding_box_2d()
			if not bounds.has_area():
				return
			polygon = _rectangle(Vector2(bounds.position.x, -bounds.end.y), bounds.size)
	elif label in ["table", "desk"] and entity.is_component_enabled(entity.COMPONENT_TYPE_BOUNDED_3D):
		box = entity.get_bounding_box_3d()
		if not box.has_volume():
			return
	else:
		return
	add_to_group("room_surfaces")

func _rectangle(start: Vector2, size: Vector2) -> PackedVector2Array:
	return PackedVector2Array([start, start + Vector2(size.x, 0), start + size, start + Vector2(0, size.y)])

func plane() -> Dictionary:
	var pose := global_transform
	if box.has_volume():
		# Select the upward face even when the anchor's Z axis is vertical.
		var up := pose.basis.inverse() * Vector3.UP
		var axis := up.abs().max_axis_index()
		var x := (axis + 1) % 3
		var z := (axis + 2) % 3
		var normal := pose.basis[axis] * signf(up[axis])
		pose.origin = pose * box.get_center() + normal * box.size[axis] / 2
		pose.basis = Basis(pose.basis[x], normal, pose.basis[x].cross(normal))
		var size := Vector2(box.size[x], box.size[z])
		polygon = _rectangle(-size / 2, size)
	return {"pose": pose, "polygon": polygon, "label": label}
