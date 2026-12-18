extends StaticBody3D

# wit-bindgen 0.64 core ABI for the bundled single-resource apps only.
const SURFACE = "spatial:system/surfaces@0.1.0."
const VOLUME = "spatial:system/volumes@0.1.0."
const CLOCK = "spatial:system/clock@0.1.0."
const APP = "spatial:system/application@0.1.0#"
const EVENT = XRToolsPointerEvent.Type
const PANEL = 0.52
enum Support { FLOATING, RESTING, MOUNTED }

var wasm
var volume_size := Vector3.ZERO
var support := Support.FLOATING
var translucent: StandardMaterial3D
var display := MeshInstance3D.new()
var shape := CollisionShape3D.new()
var material := StandardMaterial3D.new()
var pixels: Vector2i
var image: Image
var texture: ImageTexture
var second := -1
var presses := {}

func start(app: String) -> bool:
	collision_layer = 1 << 20 # XR Tools pointable
	collision_mask = 0
	add_child(display)
	add_child(shape)
	material.shading_mode = BaseMaterial3D.SHADING_MODE_UNSHADED
	set_process(app == "clock")
	var data := FileAccess.get_file_as_bytes("res://apps/%s.wasm" % app)
	if data.is_empty():
		return false
	# Only one of the two extension classes exists on each platform.
	if OS.has_feature("android"):
		wasm = ClassDB.instantiate("SpatialGuest")
		if not wasm or not wasm.open(data, app, self):
			return false
	else:
		wasm = ClassDB.instantiate("Wasm")
		if not wasm or not _load_desktop(data, app):
			return false
	wasm.function(APP + "init", [])
	# The clock deliberately has no collider. Its handle is a separate XR target.
	var ready_to_draw := display.mesh != null and (shape.shape != null or app == "clock")
	if ready_to_draw:
		print("Spatial OS: %s ready" % app)
	return ready_to_draw

func _load_desktop(data: PackedByteArray, app: String) -> bool:
	wasm.extensions = []
	var functions := {}
	if app in ["cube", "clock"]:
		functions[VOLUME + "[constructor]volume"] = [self, "_volume"]
		functions[VOLUME + "[method]volume.update"] = [self, "_mesh"]
		functions[VOLUME + "[method]volume.set-collider"] = [self, "_collider"]
		functions[VOLUME + "[resource-drop]volume"] = [self, "_drop"]
	else:
		functions[SURFACE + "[constructor]window"] = [self, "_window"]
		functions[SURFACE + "[method]window.update"] = [self, "_update"]
		functions[SURFACE + "[resource-drop]window"] = [self, "_drop"]
	if app == "clock":
		functions[CLOCK + "now"] = [self, "_now"]
		functions[CLOCK + "utc-offset"] = [self, "_offset"]
	return wasm.load(data, {"functions": functions}) == OK

func _drop(_id):
	queue_free()

func _window(w, h):
	pixels = Vector2i(w, h)
	var quad := QuadMesh.new()
	quad.size = Vector2.ONE * PANEL
	display.mesh = quad
	var box := BoxShape3D.new()
	box.size = Vector3(PANEL, PANEL, 0.01)
	shape.shape = box
	return 1

func _bytes(ptr, count) -> PackedByteArray:
	return wasm.memory.seek(ptr).get_data(count)[1]

func _update(_id, ptr, count):
	_draw_pixels(_bytes(ptr, count))

func _draw_pixels(rgba: PackedByteArray):
	if rgba.size() != pixels.x * pixels.y * 4:
		return
	image = Image.create_from_data(pixels.x, pixels.y, false, Image.FORMAT_RGBA8, rgba)
	if texture:
		texture.update(image)
	else:
		texture = ImageTexture.create_from_image(image)
		var panel := ShaderMaterial.new()
		panel.shader = preload("res://panel.gdshader")
		panel.set_shader_parameter("pixels", texture)
		display.material_override = panel

func _volume(x, y, z):
	volume_size = Vector3(x, y, z)
	material.vertex_color_use_as_albedo = true
	material.vertex_color_is_srgb = true
	translucent = material.duplicate()
	translucent.transparency = BaseMaterial3D.TRANSPARENCY_ALPHA
	translucent.depth_draw_mode = BaseMaterial3D.DEPTH_DRAW_DISABLED
	return 1

func set_support(next: Support):
	if volume_size == Vector3.ZERO or support == next:
		return
	support = next
	wasm.function("spatial:system/volume-application@0.1.0#on-volume-support", [support])

func _vertices(data: PackedByteArray) -> PackedVector3Array:
	var values := data.to_float32_array()
	var result := PackedVector3Array()
	for i in range(0, values.size(), 3):
		result.append(Vector3(values[i], values[i+1], values[i+2]))
	return result

func _indices(data: PackedByteArray) -> PackedInt32Array:
	# The guest uses counterclockwise triangles. Godot faces clockwise.
	var indices := data.to_int32_array()
	# Keep the guest's draw order for overlapping translucent triangles.
	for j in range(0, indices.size(), 3):
		var first := indices[j]
		indices[j] = indices[j+2]
		indices[j+2] = first
	return indices

func _mesh(_id, p, pn, n, nn, c, cn, i, ni):
	_draw_mesh(_bytes(p, pn * 4), _bytes(n, nn * 4), _bytes(c, cn), _bytes(i, ni * 4))

func _draw_mesh(p: PackedByteArray, n: PackedByteArray, rgba: PackedByteArray, i: PackedByteArray):
	var arrays := []
	arrays.resize(Mesh.ARRAY_MAX)
	arrays[Mesh.ARRAY_VERTEX] = _vertices(p)
	# Zero normals mark unlit geometry and cannot be normalized by ArrayMesh.
	var normals := _vertices(n)
	if normals[0] != Vector3.ZERO:
		arrays[Mesh.ARRAY_NORMAL] = normals

	var colors := PackedColorArray()
	for j in range(0, rgba.size(), 4):
		colors.append(Color8(rgba[j], rgba[j+1], rgba[j+2], rgba[j+3]))
	arrays[Mesh.ARRAY_COLOR] = colors
	# Opaque dots must write depth before their translucent glow is blended.
	var indices := _indices(i)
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

func _collider(_id, p, pn, i, ni):
	_set_collider(_bytes(p, pn * 4), _bytes(i, ni * 4))

func _set_collider(p: PackedByteArray, i: PackedByteArray):
	var vertices := _vertices(p)
	var faces := PackedVector3Array()
	for index in _indices(i):
		faces.append(vertices[index])
	var collider := ConcavePolygonShape3D.new()
	collider.set_faces(faces)
	shape.shape = collider

func _now(ptr):
	# datetime is an aligned s64 followed by a u32. Match the web clock's resolution.
	wasm.memory.seek(ptr)
	wasm.memory.put_64(int(Time.get_unix_time_from_system()))
	wasm.memory.put_u32(0)

func _offset(_seconds, _ns):
	return Time.get_time_zone_from_system().bias * 60

func _process(_delta):
	var now := int(Time.get_unix_time_from_system())
	if second != now:
		second = now
		wasm.function("spatial:system/ticker@0.1.0#tick", [])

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
	if texture:
		var uv := Vector2(hit.x, -hit.y) / PANEL + Vector2.ONE * 0.5
		wasm.function(APP + "on-pointer", [id, phase, uv.x * pixels.x, uv.y * pixels.y])
	else:
		var origin := to_local(event.pointer.global_position)
		var d := origin.direction_to(hit)
		wasm.function("spatial:system/volume-application@0.1.0#on-volume-pointer",
				[id, phase, origin.x, origin.y, origin.z, d.x, d.y, d.z, 1, hit.x, hit.y, hit.z])
