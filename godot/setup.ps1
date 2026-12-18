# Run after building the four Rust guests in the development container.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$cache = Join-Path $root 'build/godot'
New-Item -Type Directory -Force $cache, "$PSScriptRoot/apps" | Out-Null

function Install-Archive($name, $url, $hash, $paths) {
    $zip = "$cache/$name.zip"
    if (!(Test-Path $zip)) {
        Invoke-WebRequest $url -OutFile "$zip.part"
        Move-Item -LiteralPath "$zip.part" -Destination $zip
    }
    if ((Get-FileHash $zip).Hash -ne $hash) {
        throw "Unexpected SHA256 for $zip"
    }
    tar -xf $zip -C $PSScriptRoot --strip-components 1 @paths
    if ($LASTEXITCODE) { throw "Cannot extract $zip" }
}

$xr = '6366586be10484c7affd21685a279d7d71b74437' # XR Tools 4.5.2
Install-Archive xr "https://codeload.github.com/GodotVR/godot-xr-tools/zip/$xr" `
    '81C65B7ED62749E947F061121930178C0CBE7F8F3261E125E0162A52B496E1CC' `
    @("godot-xr-tools-$xr/addons/godot-xr-tools", "godot-xr-tools-$xr/openxr_action_map.tres")
Install-Archive wasm 'https://github.com/ashtonmeuser/godot-wasm/releases/download/v0.5.0-godot-4/asset-library-wasmtime.zip' `
    '9E4D31C202F28712ED5E4B91535F0FADBD093E4988AD784C9A87EA42B8780934' `
    @('godot-wasm/addons/godot-wasm')

foreach ($app in 'counter', 'color', 'clock', 'cube') {
    Copy-Item "$root/target/wasm32-unknown-unknown/release/$app.wasm" "$PSScriptRoot/apps/"
}
