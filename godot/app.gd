extends StaticBody3D

# One surface or volume of the host's registry, drawn where its handle puts it,
# with a collider XR Tools can pick. Input on it goes to the owning app through
# the host. The Wasm compositor takes over placement and picking later.
const EVENT = XRToolsPointerEvent.Type
const PANEL = 0.52
## The host's Support, in the order of the WIT enum.
enum Support { FLOATING, RESTING, MOUNTED }

var host
var surface_id := 0
var volume_id := 0
var volume_size := Vector3.ZERO
var support := Support.FLOATING
var translucent := ShaderMaterial.new()
var display := MeshInstance3D.new()
var shape := CollisionShape3D.new()
var material := ShaderMaterial.new()
var pixels: Vector2i
var image: Image
var texture: ImageTexture
var presses := {}
var _version := -1
var _collider := PackedInt32Array()

func _init():
	collision_layer = 1 << 20 # XR Tools pointable
	collision_mask = 0
	add_child(display)
	add_child(shape)

func show_surface(h, id: int):
	host = h
	surface_id = id
	var surface = host.registry.get_surface(id)
	pixels = Vector2i(surface.width, surface.height)
	var quad := QuadMesh.new()
	quad.size = Vector2.ONE * PANEL
	display.mesh = quad
	var box := BoxShape3D.new()
	box.size = Vector3(PANEL, PANEL, 0.01)
	shape.shape = box
	refresh()

func show_volume(h, id: int):
	host = h
	volume_id = id
	volume_size = host.registry.get_volume(id).size
	material.shader = preload("res://volume.gdshader")
	translucent.shader = preload("res://translucent.gdshader")
	# Godot sorts both fading surfaces as transparent. Draw the glow last.
	translucent.render_priority = 1
	refresh()

## Draws what the app last sent, if it changed.
func refresh():
	if surface_id:
		var surface = host.registry.get_surface(surface_id)
		if surface and surface.version != _version:
			_version = surface.version
			_draw_pixels(surface.pixels)
	else:
		var volume = host.registry.get_volume(volume_id)
		if not volume:
			return
		if volume.version != _version:
			_version = volume.version
			_draw_mesh(volume)
		if volume.collider_indices != _collider:
			_collider = volume.collider_indices
			_set_collider(volume)

func _draw_pixels(rgba: PackedByteArray):
	image = Image.create_from_data(pixels.x, pixels.y, false, Image.FORMAT_RGBA8, rgba)
	if texture:
		texture.update(image)
	else:
		texture = ImageTexture.create_from_image(image)
		var panel := ShaderMaterial.new()
		panel.shader = preload("res://panel.gdshader")
		panel.set_shader_parameter("pixels", texture)
		display.material_override = panel

func set_support(next: Support):
	if not volume_id or support == next:
		return
	support = next
	host.tell_supports({volume_id: next})
	refresh()

func _vertices(values: PackedFloat32Array) -> PackedVector3Array:
	var result := PackedVector3Array()
	for i in range(0, values.size(), 3):
		result.append(Vector3(values[i], values[i+1], values[i+2]))
	return result

func _indices(indices: PackedInt32Array) -> PackedInt32Array:
	# The guest uses counterclockwise triangles. Godot faces clockwise.
	indices = indices.duplicate()
	# Keep the guest's draw order for overlapping translucent triangles.
	for j in range(0, indices.size(), 3):
		var first := indices[j]
		indices[j] = indices[j+2]
		indices[j+2] = first
	return indices

func _draw_mesh(volume):
	if volume.indices.is_empty():
		display.mesh = null
		return
	var arrays := []
	arrays.resize(Mesh.ARRAY_MAX)
	arrays[Mesh.ARRAY_VERTEX] = _vertices(volume.positions)
	# Zero normals mark unlit geometry and cannot be normalized by ArrayMesh.
	var normals := _vertices(volume.normals)
	if normals[0] != Vector3.ZERO:
		arrays[Mesh.ARRAY_NORMAL] = normals

	var rgba: PackedByteArray = volume.colors
	var colors := PackedColorArray()
	var srgb := RenderingServer.get_current_rendering_method() == "gl_compatibility"
	for j in range(0, rgba.size(), 4):
		var color := Color8(rgba[j], rgba[j+1], rgba[j+2], rgba[j+3])
		colors.append(color if srgb else color.srgb_to_linear())
	arrays[Mesh.ARRAY_COLOR] = colors
	# Opaque dots must write depth before their translucent glow is blended.
	var indices := _indices(volume.indices)
	var opaque := PackedInt32Array()
	var blended := PackedInt32Array()
	for j in range(0, indices.size(), 3):
		var a := indices[j]
		var b := indices[j+1]
		var c := indices[j+2]
		var batch := opaque if colors[a].a == 1 and colors[b].a == 1 and colors[c].a == 1 else blended
		batch.append(a)
		batch.append(b)
		batch.append(c)
	var mesh := ArrayMesh.new()
	for batch in [opaque, blended]:
		if batch.is_empty():
			continue
		arrays[Mesh.ARRAY_INDEX] = batch
		mesh.add_surface_from_arrays(Mesh.PRIMITIVE_TRIANGLES, arrays)
		mesh.surface_set_material(mesh.get_surface_count() - 1, material if batch == opaque else translucent)
	display.mesh = mesh

func _set_collider(volume):
	var vertices := _vertices(volume.collider_positions)
	var faces := PackedVector3Array()
	for index in _indices(volume.collider_indices):
		faces.append(vertices[index])
	var collider := ConcavePolygonShape3D.new()
	collider.set_faces(faces)
	shape.shape = collider

func pointer_event(event: XRToolsPointerEvent):
	var id: int = event.pointer.get_meta("pointer_id")
	var phase := 0
	match event.event_type:
		EVENT.PRESSED:
			presses[id] = true
			phase = 1
		EVENT.RELEASED, EVENT.EXITED:
			if not presses.erase(id):
				return
			phase = 2 if event.event_type == EVENT.RELEASED else 3
		EVENT.MOVED:
			if not presses.has(id):
				return
		_:
			return
	var hit := to_local(event.position)
	if surface_id:
		var uv := Vector2(hit.x, -hit.y) / PANEL + Vector2.ONE * 0.5
		host.deliver(surface_id, id, phase, uv * Vector2(pixels))
	else:
		var origin := to_local(event.pointer.global_position)
		host.deliver_volume(volume_id, id, phase, origin, origin.direction_to(hit), hit)
	refresh()
