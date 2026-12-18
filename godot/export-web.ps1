param([string]$Editor = $(if ($IsWindows) { 'godot_console' } else { 'godot' }))
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/setup.ps1" -Web
$output = "$root/build/godot-web"
New-Item -Type Directory -Force $output | Out-Null
Copy-Item "$project/web_guest.js" $output
& $Editor --headless --xr-mode off --path $project --import
if ($LASTEXITCODE) { throw 'Godot Web import failed' }
& $Editor --headless --xr-mode off --path $project --export-release Web "$output/index.html"
if ($LASTEXITCODE) { throw 'Godot Web export failed' }
foreach ($file in 'index.html', 'index.js', 'index.wasm', 'index.pck', 'web_guest.js') {
    if (!(Get-Item "$output/$file").Length) { throw "Missing or empty $file" }
}

# Godot 4.8 assigns a hand and its controller the same input slot. When both
# change in one inputsourceschange, removing the old device last clears the
# replacement too. Fix the exported loader for both the ZIP and hosted build.
$loader = Get-Content -Raw "$output/index.js"
$add = 'evt.added.forEach(GodotWebXR.addInputSource)'
$remove = 'evt.removed.forEach(GodotWebXR.removeInputSource)'
if ($loader.Contains("$add;$remove")) {
    $loader = $loader.Replace("$add;$remove", "$remove;$add")
    Set-Content "$output/index.js" $loader -NoNewline -Encoding utf8NoBOM
} elseif (!$loader.Contains("$remove;$add")) {
    throw 'Review WebXR input replacement order in the updated Godot template'
}
