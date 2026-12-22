# Run after building the four Rust guests in the development container.
param([switch]$Web)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$cache = Join-Path $root 'build/godot'
$project = $PSScriptRoot
if ($Web) {
    # Isolate the web import cache and keep native GDExtensions out of the pack.
    $project = "$root/build/godot-web-project"
    New-Item -Type Directory -Force $project | Out-Null
    Get-ChildItem -File "$PSScriptRoot/*" -Exclude '*.ps1','openxr_action_map.tres' |
        Copy-Item -Destination $project
}
New-Item -Type Directory -Force $cache, "$project/apps" | Out-Null

function Install-Archive($name, $url, $hash, $paths) {
    $zip = "$cache/$name.zip"
    if (!(Test-Path $zip)) {
        Invoke-WebRequest $url -OutFile "$zip.part"
        Move-Item -LiteralPath "$zip.part" -Destination $zip
    }
    if ((Get-FileHash $zip).Hash -ne $hash) {
        throw "Unexpected SHA256 for $zip"
    }
    if ($Web) {
        # GNU tar cannot extract ZIP archives on the Ubuntu runner.
        [System.IO.Compression.ZipFile]::ExtractToDirectory($zip, "$cache/$name", $true)
        foreach ($path in $paths) {
            $dest = Join-Path $project ($path.Split('/', 2)[1])
            New-Item -Type Directory -Force (Split-Path $dest) | Out-Null
            Copy-Item "$cache/$name/$path" (Split-Path $dest) -Recurse -Force
        }
    } else {
        tar -xf $zip -C $project --strip-components 1 @paths
        if ($LASTEXITCODE) { throw "Cannot extract $zip" }
    }
}

$xr = '6366586be10484c7affd21685a279d7d71b74437' # XR Tools 4.5.2
Install-Archive xr "https://codeload.github.com/GodotVR/godot-xr-tools/zip/$xr" `
    '81C65B7ED62749E947F061121930178C0CBE7F8F3261E125E0162A52B496E1CC' `
    @("godot-xr-tools-$xr/addons/godot-xr-tools", "godot-xr-tools-$xr/openxr_action_map.tres")
if (!$Web) {
    Install-Archive wasm 'https://github.com/ashtonmeuser/godot-wasm/releases/download/v0.5.0-godot-4/asset-library-wasmtime.zip' `
        '9E4D31C202F28712ED5E4B91535F0FADBD093E4988AD784C9A87EA42B8780934' `
        @('godot-wasm/addons/godot-wasm')
}

# Cargo names a library after its crate with hyphens turned into underscores.
foreach ($app in 'counter', 'color', 'clock', 'cube', 'terrarium', 'sky-window', 'globe') {
    Copy-Item "$root/target/wasm32-unknown-unknown/release/$($app -replace '-', '_').wasm" "$project/apps/$app.wasm"
}
