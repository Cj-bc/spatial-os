extends StaticBody3D

var held_by: Node3D
var local_grab: Vector3
var distance: float

func _ready():
	collision_layer = 1 << 20
	collision_mask = 0
	var box := BoxShape3D.new()
	box.size = Vector3(0.24, 0.045, 0.025)
	var shape := CollisionShape3D.new()
	shape.shape = box
	add_child(shape)
	var bar := MeshInstance3D.new()
	var mesh := BoxMesh.new()
	mesh.size = box.size
	bar.mesh = mesh
	var material := StandardMaterial3D.new()
	material.shading_mode = BaseMaterial3D.SHADING_MODE_UNSHADED
	material.albedo_color = Color("78bfff")
	bar.material_override = material
	add_child(bar)
	set_process(false)

func pointer_event(event: XRToolsPointerEvent):
	match event.event_type:
		XRToolsPointerEvent.Type.PRESSED:
			if held_by:
				return
			held_by = event.pointer
			local_grab = get_parent().to_local(event.position)
			distance = held_by.global_position.distance_to(event.position)
			set_process(true)
		XRToolsPointerEvent.Type.RELEASED:
			if held_by == event.pointer:
				_release()

func _release():
	held_by = null
	set_process(false)

func _process(_delta):
	# XR Tools captures the target until release. Keep the grab distance even
	# when the pointer moves faster than the physics collider can follow it.
	if not is_instance_valid(held_by) or not held_by.enabled:
		_release()
		return
	var grab := held_by.to_global(Vector3.FORWARD * distance)
	var body := get_parent_node_3d()
	body.global_position = grab - body.global_basis * local_grab
