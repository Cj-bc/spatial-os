class_name WeatherService
extends Node

# Serves spatial:system/weather to the native guests, the same way host/runtime/weather.ts
# does for the browser: places are rounded to 0.1°, Open-Meteo is asked in the background,
# and a guest is always answered at once from the cache.
#
# Godot has no location API on Quest, so "here" comes from the command line or a file:
#   --location=35.68,139.69     (after `--` on the command line)
#   user://weather.cfg           [weather] location="35.68,139.69"
# `--weather=rain` (or any condition) makes the weather up and never touches the network.

const CONDITIONS := ["clear", "partly-cloudy", "cloudy", "fog", "drizzle", "rain", "snow", "thunderstorm"]
const OPEN_METEO := "https://api.open-meteo.com/v1/forecast"
const REFRESH_MS := 10 * 60 * 1000
const RETRY_MS := 60 * 1000
const MAX_PLACES := 32
# Temperature, cloud cover and precipitation of the made-up weather.
const SAMPLES := {
	"clear": [24.0, 0.05, 0.0], "partly-cloudy": [19.0, 0.45, 0.0], "cloudy": [15.0, 0.95, 0.0],
	"fog": [9.0, 1.0, 0.0], "drizzle": [13.0, 0.9, 0.4], "rain": [17.0, 1.0, 3.5],
	"snow": [-2.0, 1.0, 1.5], "thunderstorm": [22.0, 1.0, 9.0],
}

# Tests set this before the scene starts so no guest reaches the network.
static var forced_demo := ""

var here = null # Vector2(latitude, longitude), already rounded
var demo := ""
# Rounded place key -> { "value": PackedByteArray, "at": msec, "busy": bool }
var _cache := {}

func _ready():
	var place := ""
	var config := ConfigFile.new()
	if config.load("user://weather.cfg") == OK:
		place = str(config.get_value("weather", "location", ""))
		demo = str(config.get_value("weather", "demo", ""))
	for arg in OS.get_cmdline_user_args():
		if arg.begins_with("--location="):
			place = arg.trim_prefix("--location=")
		elif arg.begins_with("--weather="):
			demo = arg.trim_prefix("--weather=")
	var parts := place.split(",")
	if parts.size() == 2 and parts[0].is_valid_float() and parts[1].is_valid_float():
		here = round_place(float(parts[0]), float(parts[1]))
	if forced_demo:
		demo = forced_demo
	if not demo in CONDITIONS:
		demo = ""
	if demo and here == null:
		here = round_place(35.68, 139.69)
	print("Spatial OS: weather %s, here %s" % [demo if demo else "live", "set" if here != null else "unknown"])

static func round_place(latitude: float, longitude: float) -> Vector2:
	var lat := clampf(roundf(latitude * 10.0) / 10.0, -90.0, 90.0)
	var lon := fposmod(roundf(longitude * 10.0) / 10.0 + 180.0, 360.0) - 180.0
	return Vector2(lat + 0.0, lon + 0.0)

# option<coordinates>: a tag byte, then two f32 at 4 and 8.
func here_bytes() -> PackedByteArray:
	var out := PackedByteArray()
	out.resize(12)
	if here != null:
		out.encode_u8(0, 1)
		out.encode_float(4, here.x)
		out.encode_float(8, here.y)
	return out

# option<conditions>: a tag byte, then the record at 4, 36 bytes in all.
func at_bytes(latitude: float, longitude: float) -> PackedByteArray:
	var none := PackedByteArray()
	none.resize(36)
	if not is_finite(latitude) or not is_finite(longitude):
		return none
	var place := round_place(latitude, longitude)
	var key := "%.1f,%.1f" % [place.x, place.y]
	var now := Time.get_ticks_msec()
	var entry: Dictionary = _cache.get(key, {})
	if entry.is_empty():
		if _cache.size() >= MAX_PLACES:
			return none
		entry = {"value": PackedByteArray(), "at": -REFRESH_MS, "busy": false}
		_cache[key] = entry
	if demo:
		if entry.value.is_empty():
			entry.value = _sample(place)
	elif not entry.busy:
		var wait := RETRY_MS if entry.value.is_empty() else REFRESH_MS
		if now - entry.at >= wait:
			_fetch(place, entry)
	return entry.value if not entry.value.is_empty() else none

static func condition_from_wmo(code: int) -> String:
	if code == 0: return "clear"
	if code <= 2: return "partly-cloudy"
	if code == 3: return "cloudy"
	if code == 45 or code == 48: return "fog"
	if code >= 51 and code <= 57: return "drizzle"
	if (code >= 61 and code <= 67) or (code >= 80 and code <= 82): return "rain"
	if (code >= 71 and code <= 77) or code == 85 or code == 86: return "snow"
	if code >= 95: return "thunderstorm"
	return "cloudy"

static func encode(condition: String, temperature: float, cloud: float, rain: float,
		wind: float, direction: float, day: bool, offset: int) -> PackedByteArray:
	var out := PackedByteArray()
	out.resize(36)
	out.encode_u8(0, 1)
	out.encode_u8(4, CONDITIONS.find(condition))
	out.encode_float(8, temperature)
	out.encode_float(12, cloud)
	out.encode_float(16, rain)
	out.encode_float(20, wind)
	out.encode_float(24, direction)
	out.encode_u8(28, 1 if day else 0)
	out.encode_s32(32, offset)
	return out

func _sample(place: Vector2) -> PackedByteArray:
	var s: Array = SAMPLES[demo]
	var wobble := roundf(sin(place.x * 12.9898 + place.y * 78.233) * 4.0)
	return encode(demo, s[0] + wobble - roundf(absf(place.x) / 15.0), s[1], s[2], 3.0, 270.0,
			true, int(roundf(place.y / 15.0)) * 3600)

func _fetch(place: Vector2, entry: Dictionary):
	entry.busy = true
	var request := HTTPRequest.new()
	add_child(request)
	request.timeout = 30
	request.request_completed.connect(func(result, status, _headers, body):
		request.queue_free()
		entry.busy = false
		entry.at = Time.get_ticks_msec()
		var value := _parse(body) if result == HTTPRequest.RESULT_SUCCESS and status == 200 else PackedByteArray()
		if value.is_empty():
			push_warning("weather fetch failed %.1f,%.1f (%s, %s)" % [place.x, place.y, result, status])
		else:
			entry.value = value)
	var query := "latitude=%.1f&longitude=%.1f&current=temperature_2m,weather_code,cloud_cover," % [place.x, place.y] \
			+ "precipitation,wind_speed_10m,wind_direction_10m,is_day&wind_speed_unit=ms&timezone=auto"
	if request.request(OPEN_METEO + "?" + query) != OK:
		request.queue_free()
		entry.busy = false
		entry.at = Time.get_ticks_msec()

static func _parse(body: PackedByteArray) -> PackedByteArray:
	var data = JSON.parse_string(body.get_string_from_utf8())
	if typeof(data) != TYPE_DICTIONARY or typeof(data.get("current")) != TYPE_DICTIONARY:
		return PackedByteArray()
	var c: Dictionary = data.current
	for field in ["temperature_2m", "weather_code", "cloud_cover", "precipitation",
			"wind_speed_10m", "wind_direction_10m", "is_day"]:
		if not c.get(field) is float and not c.get(field) is int:
			return PackedByteArray()
	return encode(condition_from_wmo(int(c.weather_code)), c.temperature_2m,
			clampf(c.cloud_cover / 100.0, 0.0, 1.0), maxf(c.precipitation, 0.0),
			maxf(c.wind_speed_10m, 0.0), fposmod(c.wind_direction_10m, 360.0),
			int(c.is_day) == 1, int(data.get("utc_offset_seconds", 0)))

# What the web guest glue needs to serve the weather the same way in the browser.
func settings() -> Dictionary:
	return {"demo": demo, "here": [here.x, here.y] if here != null else null}
