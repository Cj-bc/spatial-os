extends RefCounted

# One app instance and the imports its world grants. The Wasm runtime (the
# Wasmi extension, or the browser on the web) links only the interfaces the
# world lists, so a module that imports anything else fails to instantiate.
# Import calls land in the methods below. A String result traps the guest.

const WORLDS := {
	"app": ["surfaces"],
	"timed-app": ["surfaces", "clock"],
	"volume-app": ["surfaces", "volumes"],
	"timed-volume-app": ["surfaces", "clock", "volumes"],
	# A compositor imports nothing.
	"compositor": [],
}
const APPLICATION := "spatial:system/application@0.1.0#"
const TICKER := "spatial:system/ticker@0.1.0#"
const VOLUME_APPLICATION := "spatial:system/volume-application@0.1.0#"
## The largest time a JS Date can hold, in seconds either side of the epoch.
const MAX_DATE_SECONDS := 8_640_000_000_000
## Real offsets lie within ±14 h. Anything wider is a broken host clock.
const MAX_OFFSET_SECONDS := 18 * 3600

var registry
var owner: int
## Has `now_ms()` and `utc_offset(ms)`, like host/runtime/clock.ts.
var clock
## Why the last `open` failed, for callers that keep it.
var problem
var _runtime
# JavaScriptBridge needs a strong reference for the lifetime of the guest.
var _web_callback
# Handles are this instance's own numbers for registry IDs. Another instance's
# handle names nothing here.
var _windows := {}
var _volumes := {}
var _next_handle := 1

func _init(r, o: int, c):
	registry = r
	owner = o
	clock = c

## Instantiates `data` with the imports of `world`. Returns null, or why not.
func open(data: PackedByteArray, world: String):
	if not WORLDS.has(world):
		return "unknown world " + world
	var interfaces: Array = WORLDS[world]
	if data.is_empty():
		return "no module"
	var refused: String
	if OS.has_feature("web"):
		_web_callback = JavaScriptBridge.create_callback(_web_import)
		_runtime = JavaScriptBridge.create_object("SpatialWebGuest", Marshalls.raw_to_base64(data),
				JSON.stringify(interfaces), _web_callback)
		refused = _runtime.problem if _runtime else "no browser runtime"
	else:
		_runtime = ClassDB.instantiate("SpatialGuest")
		refused = _runtime.open(data, PackedStringArray(interfaces), self) if _runtime else "no runtime"
	if refused:
		_runtime = null
		return refused
	var needed := [APPLICATION + "init", APPLICATION + "on-pointer"]
	if world == "compositor":
		needed = ["spatial:system/compositor@0.1.0#frame", "cabi_realloc"]
	if "clock" in interfaces:
		needed.append(TICKER + "tick")
	if "volumes" in interfaces:
		needed.append_array([VOLUME_APPLICATION + "on-volume-pointer", VOLUME_APPLICATION + "on-volume-support"])
	for export_name in needed:
		if not _runtime.has(export_name):
			_runtime = null
			return "does not export " + export_name.get_slice("#", 0)
	return null

## Calls an export with scalar arguments. Returns null, or the trap.
func invoke(export_name: String, args: Array):
	if not _runtime:
		return "stopped"
	var trap: String
	if OS.has_feature("web"):
		# Only the short scalar argument list crosses as JSON. Mesh and pixel
		# buffers travel in the opposite direction as typed arrays.
		trap = _runtime.invoke(export_name, JSON.stringify(args))
	else:
		trap = _runtime.invoke(export_name, args)
	return trap if trap else null

func stop():
	_runtime = null

func has(export_name: String) -> bool:
	return _runtime != null and _runtime.has(export_name)

## Calls an export that takes and returns i32s. Returns the results, or the trap.
func call_values(export_name: String, args: Array):
	if not _runtime:
		return "stopped"
	if OS.has_feature("web"):
		var answer = JSON.parse_string(_runtime.callValues(export_name, JSON.stringify(args)))
		if answer.has("trap"):
			return answer.trap
		return answer.ok.map(func(v): return int(v))
	return _runtime.call_values(export_name, PackedInt32Array(args))

## Bytes of the guest's memory, or why they cannot be read.
func read(ptr: int, length: int):
	if not _runtime:
		return "stopped"
	if OS.has_feature("web"):
		var bytes = _runtime.read(ptr, length)
		if bytes is String:
			return bytes
		return JavaScriptBridge.js_buffer_to_packed_byte_array(bytes)
	return _runtime.read(ptr, length)

## Writes into the guest's memory. Returns null, or why not.
func write(ptr: int, bytes: PackedByteArray):
	if not _runtime:
		return "stopped"
	var refused: String
	if OS.has_feature("web"):
		# Godot refuses to encode nothing, and an empty list has nothing to write.
		if bytes.is_empty():
			return null
		refused = _runtime.write(ptr, Marshalls.raw_to_base64(bytes))
	else:
		refused = _runtime.write(ptr, bytes)
	return refused if refused else null

func window_new(width: int, height: int):
	return _hold(_windows, registry.create(owner, width, height))

func window_update(handle: int, rgba: PackedByteArray):
	if not _windows.has(handle):
		return "unknown window handle"
	return registry.update(owner, _windows[handle], rgba)

func window_drop(handle: int):
	if not _windows.has(handle):
		return "unknown window handle"
	var id: int = _windows[handle]
	_windows.erase(handle)
	# The registry may have dropped it already, with its owner.
	if registry.has_surface(id):
		return registry.release(owner, id)
	return null

func volume_new(x: float, y: float, z: float):
	return _hold(_volumes, registry.create_volume(owner, Vector3(x, y, z)))

func volume_update(handle: int, positions: PackedByteArray, normals: PackedByteArray,
		colors: PackedByteArray, indices: PackedByteArray):
	if not _volumes.has(handle):
		return "unknown volume handle"
	return registry.update_volume(owner, _volumes[handle], positions.to_float32_array(),
			normals.to_float32_array(), colors, indices.to_int32_array())

func volume_set_collider(handle: int, positions: PackedByteArray, indices: PackedByteArray):
	if not _volumes.has(handle):
		return "unknown volume handle"
	return registry.set_collider(owner, _volumes[handle], positions.to_float32_array(), indices.to_int32_array())

func volume_drop(handle: int):
	if not _volumes.has(handle):
		return "unknown volume handle"
	var id: int = _volumes[handle]
	_volumes.erase(handle)
	if registry.has_volume(id):
		return registry.release_volume(owner, id)
	return null

## Seconds since the epoch. Apps only get whole seconds; see the README.
func clock_now() -> int:
	return floori(clock.now_ms() / 1000.0)

func clock_utc_offset(seconds: int, _nanoseconds: int):
	if absi(seconds) > MAX_DATE_SECONDS:
		return "time out of range"
	var offset = clock.utc_offset(seconds * 1000.0)
	if not is_finite(offset) or offset != floorf(offset) or absf(offset) > MAX_OFFSET_SECONDS:
		return "host clock gave an invalid offset"
	return int(offset)

func _hold(handles: Dictionary, id):
	if id is String:
		return id
	var handle := _next_handle
	_next_handle += 1
	handles[handle] = id
	return handle

# The browser runtime cannot read a callback's return value, so the result is
# left on the runtime object, which reads it as soon as the call returns.
func _web_import(args: Array):
	var call_args := []
	for value in args.slice(1):
		call_args.append(JavaScriptBridge.js_buffer_to_packed_byte_array(value)
				if value is JavaScriptObject else value)
	var result = callv(args[0], call_args)
	_runtime.failure = result if result is String else ""
	_runtime.result = 0 if result is String or result == null else result
