# PowerShell 7, from the repository root. Keep Rust and its dependencies in wslc.
param([string]$Ndk = $env:ANDROID_NDK_HOME, [switch]$Install)
$ErrorActionPreference = 'Stop'
if (!$Ndk -or !(Test-Path "$Ndk/toolchains/llvm/prebuilt/windows-x86_64/bin/clang.exe")) {
    throw 'Pass -Ndk with the Android NDK directory (tested with r27c).'
}
if ((Resolve-Path .).Path -ne (Split-Path $PSScriptRoot)) { throw 'Run from repository root' }

if ($Install) {
    # -d only accepts a single USB device. Pin its serial across the build.
    $serial = adb -d get-serialno
    if ($LASTEXITCODE -or !$serial) { throw 'Connect one Quest over USB and approve USB debugging.' }
    $model = adb -s $serial shell getprop ro.product.model
    if ($LASTEXITCODE -or $model -notmatch 'Quest') { throw "Expected a Quest, found $model" }
}

# Join explicitly so a Windows Git checkout cannot pass CRLF to the Linux shell.
$commands = @(
    'cargo build --locked --release --target wasm32-unknown-unknown -p counter -p color -p clock -p cube -p compositor -p compositor-mobile'
    'cargo build --locked --release --target wasm32-unknown-unknown -p compositor --features vertical --target-dir target/vertical'
    'cp target/vertical/wasm32-unknown-unknown/release/compositor.wasm target/wasm32-unknown-unknown/release/compositor_vertical.wasm'
    'cd native'
    'rustup target add aarch64-linux-android'
    'cargo rustc --locked --target aarch64-linux-android --release --crate-type staticlib'
)
wslc run --rm -v "${PWD}:/work" -v spatial-os-cargo:/usr/local/cargo/registry spatial-os-dev sh -ec ($commands -join "`n")
if ($LASTEXITCODE) { throw 'Rust build failed' }

. "$PSScriptRoot/setup.ps1"
Install-Archive vendors 'https://github.com/GodotVR/godot_openxr_vendors/releases/download/5.2.1-stable/godotopenxrvendorsaddon.zip' `
    'FEEAC18CAE3274B007607DDD032BDF4AAF3F1F60CBA13619B7D7E02019DEE2F8' @('asset/addons')

# Only the final link needs a local NDK. godot/spatial_runtime.gdextension names this path.
$bin="$ndk/toolchains/llvm/prebuilt/windows-x86_64/bin"
$lib="godot/bin/android/libspatial_runtime.so"
New-Item -ItemType Directory -Force (Split-Path $lib) | Out-Null
& "$bin/clang.exe" --target=aarch64-linux-android26 -shared '-Wl,-z,defs' '-Wl,-z,max-page-size=16384' '-Wl,--gc-sections' '-Wl,-u,spatial_runtime_init' '-Wl,-soname,libspatial_runtime.so' -s -o $lib native/target/aarch64-linux-android/release/libspatial_runtime.a -ldl -lm -llog -lunwind
if ($LASTEXITCODE) {throw 'NDK link failed'}
if (!(& "$bin/llvm-nm.exe" -D $lib | Select-String spatial_runtime_init)) { throw 'Entry symbol missing' }

$template = "$cache/templates/android_source.zip"
if (!(Test-Path $template)) {
    New-Item -Type Directory -Force "$cache/templates" | Out-Null
    $installed = "$env:APPDATA/Godot/export_templates/4.8.stable/android_source.zip"
    if (Test-Path $installed) {
        Copy-Item $installed $template
    } else {
        Invoke-WebRequest 'https://github.com/godotengine/godot-builds/releases/download/4.8-stable/Godot_v4.8-stable_export_templates.tpz' -OutFile "$cache/templates.tpz"
        tar -xf "$cache/templates.tpz" -C $cache templates/android_source.zip
        if ($LASTEXITCODE) { throw 'Cannot extract Gradle template' }
    }
}
if ((Get-FileHash $template).Hash -ne '2080FCFD2CE973B4BF3553CAF114EE4B5BE013983CD82CA3DDD89A9D09305BE1') {
    throw 'Unexpected Godot 4.8 Android template hash'
}

godot_console --headless --xr-mode off --path godot --import
if ($LASTEXITCODE) { throw 'Import failed' }
$gradle = @()
if (!(Test-Path godot/android/build/build.gradle)) { $gradle += '--install-android-build-template' }
godot_console --headless --xr-mode off --path godot @gradle --export-debug Quest
if ($LASTEXITCODE) { throw 'Quest export failed' }
$files = tar -tf build/spatial-os.apk
foreach ($path in 'lib/arm64-v8a/libspatial_runtime.so','lib/arm64-v8a/libgodotopenxrvendors.so',
        'assets/apps/clock.wasm','assets/apps/color.wasm','assets/apps/counter.wasm','assets/apps/cube.wasm') {
    if ($path -notin $files) { throw "APK missing $path" }
}
Write-Output 'Built build/spatial-os.apk'

if ($Install) {
    adb -s $serial install -r build/spatial-os.apk
    if ($LASTEXITCODE) { throw 'Quest installation failed' }
    $package = adb -s $serial shell pm path jp.cjbc.spatialos
    if ($LASTEXITCODE -or $package -notmatch '^package:') { throw 'Could not verify installation' }
    Write-Output "Installed jp.cjbc.spatialos on $model"
}
