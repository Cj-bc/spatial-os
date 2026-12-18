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
