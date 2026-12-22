extends StaticBody3D

# wit-bindgen 0.64 core ABI for the bundled single-resource apps only.
const SURFACE = "spatial:system/surfaces@0.1.0."
const VOLUME = "spatial:system/volumes@0.1.0."
const CLOCK = "spatial:system/clock@0.1.0."
const WEATHER = "spatial:system/weather@0.1.0."
const VOLUME_APPS = ["cube", "clock", "terrarium", "sky-window", "globe"]
const TIMED_APPS = ["clock", "terrarium", "sky-window", "globe"]
const WEATHER_APPS = ["terrarium", "sky-window", "globe"]
const APP = "spatial:system/application@0.1.0#"
const EVENT = XRToolsPointerEvent.Type
const PANEL = 0.52
enum Support { FLOATING, RESTING, MOUNTED }

var wasm
# JavaScriptBridge requires a strong reference for the lifetime of the guest.
var web_callback
var volume_size := Vector3.ZERO
var support := Support.FLOATING
var translucent := ShaderMaterial.new()
var display := MeshInstance3D.new()
var shape := CollisionShape3D.new()
var material := ShaderMaterial.new()
var pixels: Vector2i
var image: Image
var texture: ImageTexture
var second := -1
var presses := {}
# Serves the weather apps. Set by the workspace before start().
var weather: WeatherService
# Each app redraws on its tick, and the weather apps' meshes are large. Let only one
# app tick per frame so the redraws do not all land in the same frame.
static var _ticked_frame := -1

func start(app: String) -> bool:
	collision_layer = 1 << 20 # XR Tools pointable
	collision_mask = 0
	add_child(display)
	add_child(shape)
	set_process(app in TIMED_APPS)
	var data := FileAccess.get_file_as_bytes("res://apps/%s.wasm" % app)
	if data.is_empty():
		return false
	if OS.has_feature("web"):
		web_callback = JavaScriptBridge.create_callback(_web_event)
		wasm = JavaScriptBridge.create_object("SpatialWebGuest", app, Marshalls.raw_to_base64(data), web_callback,
				JSON.stringify(weather.settings() if weather else {}))
		if not wasm:
			return false
	elif OS.has_feature("android"):
		wasm = ClassDB.instantiate("SpatialGuest")
		if not wasm or not wasm.open(data, app, self):
			return false
	else:
		wasm = ClassDB.instantiate("Wasm")
		if not wasm or not _load_desktop(data, app):
			return false
	_invoke(APP + "init", [])
	# The clock deliberately has no collider. Its handle is a separate XR target.
	var ready_to_draw := display.mesh != null and (shape.shape != null or app == "clock")
	if ready_to_draw:
		print("Spatial OS: %s ready" % app)
	return ready_to_draw

func _invoke(export_name: String, args: Array):
	if OS.has_feature("web"):
		# Only the short scalar argument list crosses as JSON. Mesh and pixel
		# buffers travel in the opposite direction as typed arrays.
		wasm.invoke(export_name, JSON.stringify(args))
	else:
		wasm.function(export_name, args)

func _web_event(args: Array):
	match args[0]:
		"window": _window(args[1], args[2])
		"volume": _volume(args[1], args[2], args[3])
		"drop": _drop(args[1])
		"pixels": _draw_pixels(JavaScriptBridge.js_buffer_to_packed_byte_array(args[1]))
		"mesh": _draw_mesh(
				JavaScriptBridge.js_buffer_to_packed_byte_array(args[1]),
				JavaScriptBridge.js_buffer_to_packed_byte_array(args[2]),
				JavaScriptBridge.js_buffer_to_packed_byte_array(args[3]),
				JavaScriptBridge.js_buffer_to_packed_byte_array(args[4]),
				int(args[5]))
		"collider": _set_collider(
				JavaScriptBridge.js_buffer_to_packed_byte_array(args[1]),
				JavaScriptBridge.js_buffer_to_packed_byte_array(args[2]))

func _load_desktop(data: PackedByteArray, app: String) -> bool:
	wasm.extensions = []
	var functions := {}
	if app in VOLUME_APPS:
		functions[VOLUME + "[constructor]volume"] = [self, "_volume"]
		functions[VOLUME + "[method]volume.update"] = [self, "_mesh"]
		functions[VOLUME + "[method]volume.set-collider"] = [self, "_collider"]
		functions[VOLUME + "[resource-drop]volume"] = [self, "_drop"]
	else:
		functions[SURFACE + "[constructor]window"] = [self, "_window"]
		functions[SURFACE + "[method]window.update"] = [self, "_update"]
		functions[SURFACE + "[resource-drop]window"] = [self, "_drop"]
	if app in TIMED_APPS:
		functions[CLOCK + "now"] = [self, "_now"]
		functions[CLOCK + "utc-offset"] = [self, "_offset"]
	if app in WEATHER_APPS:
		functions[WEATHER + "here"] = [self, "_here"]
		functions[WEATHER + "at"] = [self, "_at"]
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
	material.shader = preload("res://volume.gdshader")
	translucent.shader = preload("res://volume_clear.gdshader")
	var linear := RenderingServer.get_current_rendering_method() != "gl_compatibility"
	material.set_shader_parameter("linear_output", linear)
	translucent.set_shader_parameter("linear_output", linear)
	# Godot sorts both fading surfaces as transparent. Draw the glow last.
	translucent.render_priority = 1
	return 1

func set_support(next: Support):
	if volume_size == Vector3.ZERO or support == next:
		return
	support = next
	_invoke("spatial:system/volume-application@0.1.0#on-volume-support", [support])

func _vertices(data: PackedByteArray) -> PackedVector3Array:
	return data.to_vector3_array()

# Colliders only. Volume meshes keep the guest's winding and their shaders cull the other side.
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

# A volume's mesh as the guest sent it. Every array goes to Godot whole: the weather apps
# send tens of thousands of vertices, and a GDScript loop over them stalls the frame.
# `split` says how many indices come before the see-through triangles when the caller has
# already put those last, as the web glue and the Android runtime do; -1 means not yet.
func _draw_mesh(p: PackedByteArray, n: PackedByteArray, rgba: PackedByteArray, i: PackedByteArray,
		split := -1):
	var arrays := []
	arrays.resize(Mesh.ARRAY_MAX)
	arrays[Mesh.ARRAY_VERTEX] = p.to_vector3_array()
	# Zero normals mark unlit geometry and cannot be normalized by ArrayMesh.
	if n.size() >= 12 and (n.decode_float(0) != 0 or n.decode_float(4) != 0 or n.decode_float(8) != 0):
		arrays[Mesh.ARRAY_NORMAL] = n.to_vector3_array()
	arrays[Mesh.ARRAY_CUSTOM0] = rgba
	var indices := i.to_int32_array()
	if split < 0:
		var sorted := _put_clear_last(indices, rgba)
		indices = sorted[0]
		split = sorted[1]
	# Opaque dots must write depth before their translucent glow is blended.
	var flags := Mesh.ARRAY_CUSTOM_RGBA8_UNORM << Mesh.ARRAY_FORMAT_CUSTOM0_SHIFT
	var mesh := ArrayMesh.new()
	for batch in [[indices.slice(0, split), material], [indices.slice(split), translucent]]:
		if batch[0].is_empty():
			continue
		arrays[Mesh.ARRAY_INDEX] = batch[0]
		mesh.add_surface_from_arrays(Mesh.PRIMITIVE_TRIANGLES, arrays, [], {}, flags)
		mesh.surface_set_material(mesh.get_surface_count() - 1, batch[1])
	display.mesh = mesh

# Puts the triangles with any see-through corner after the rest, each kept in order, and
# says where they start. The desktop runtime has no faster place to do this.
static func _put_clear_last(indices: PackedInt32Array, rgba: PackedByteArray) -> Array:
	var opaque := PackedInt32Array()
	var blended := PackedInt32Array()
	for j in range(0, indices.size(), 3):
		var a := indices[j]
		var b := indices[j+1]
		var c := indices[j+2]
		if rgba[a * 4 + 3] == 255 and rgba[b * 4 + 3] == 255 and rgba[c * 4 + 3] == 255:
			opaque.append_array([a, b, c])
		else:
			blended.append_array([a, b, c])
	var split := opaque.size()
	opaque.append_array(blended)
	return [opaque, split]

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

# The weather answers are written where the guest asked, as wit-bindgen lays them out.
func _here(ptr):
	wasm.memory.seek(ptr).put_data(here_bytes())

func _at(latitude, longitude, ptr):
	wasm.memory.seek(ptr).put_data(at_bytes(latitude, longitude))

# Android's SpatialGuest copies these into guest memory itself.
func here_bytes() -> PackedByteArray:
	if weather:
		return weather.here_bytes()
	var none := PackedByteArray()
	none.resize(12)
	return none

func at_bytes(latitude: float, longitude: float) -> PackedByteArray:
	if weather:
		return weather.at_bytes(latitude, longitude)
	var none := PackedByteArray()
	none.resize(36)
	return none

func _process(_delta):
	var now := int(Time.get_unix_time_from_system())
	var frame := Engine.get_process_frames()
	if second != now and _ticked_frame != frame:
		second = now
		_ticked_frame = frame
		_invoke("spatial:system/ticker@0.1.0#tick", [])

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
		_invoke(APP + "on-pointer", [id, phase, uv.x * pixels.x, uv.y * pixels.y])
	else:
		var origin := to_local(event.pointer.global_position)
		var d := origin.direction_to(hit)
		_invoke("spatial:system/volume-application@0.1.0#on-volume-pointer",
				[id, phase, origin.x, origin.y, origin.z, d.x, d.y, d.z, 1, hit.x, hit.y, hit.z])
