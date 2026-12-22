param([string]$Editor = $(if ($IsWindows) { 'godot_console' } else { 'godot' }))
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/setup.ps1" -Web
$output = "$root/build/godot-web"
New-Item -Type Directory -Force $output | Out-Null
Copy-Item "$project/web_guest.js" $output
Copy-Item "$project/web_depth.js" $output
# WebXR supplies joint poses but cannot query Meta's OpenXR runtime mesh.
# Package Meta's generic-hand models at build time so no CDN is needed in XR.
$hands = "$cache/webxr-hands.tgz"
if (!(Test-Path $hands)) {
    Invoke-WebRequest 'https://registry.npmjs.org/@webxr-input-profiles/assets/-/assets-1.0.20.tgz' -OutFile "$hands.part"
    Move-Item -LiteralPath "$hands.part" -Destination $hands
}
if ((Get-FileHash $hands).Hash -ne '30DF2A2268220FC0D0E034BED1550AABDD7A2500573C5216F64FC70D59C3D91E') {
    throw "Unexpected SHA256 for $hands"
}
New-Item -Type Directory -Force "$project/web_hands" | Out-Null
tar -xzf $hands -C $cache package/LICENSE.md package/dist/profiles/generic-hand
if ($LASTEXITCODE) { throw "Cannot extract $hands" }
Copy-Item "$cache/package/dist/profiles/generic-hand/*.glb" "$project/web_hands/"
Copy-Item "$cache/package/LICENSE.md" "$output/webxr-hands-license.txt"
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
} elseif (!$loader.Contains("$remove;$add")) {
    throw 'Review WebXR input replacement order in the updated Godot template'
}

# Godot 4.8 exposes neither XRSessionInit.depthSensing nor the frame-local
# browser texture in GDScript. Hook only the exported engine's session and
# array texture binding, without replacing WebGL methods on the page.
$request = 'navigator.xr.requestSession(session_mode,session_init)'
$bind = 'GLctx.bindTexture(target,GL.textures[texture])'
if (!$loader.Contains($request) -or !$loader.Contains($bind)) {
    throw 'Review WebXR depth hooks in the updated Godot template'
}
$loader = $loader.Replace($request, 'window.SpatialDepth.request(session_mode,session_init,GodotWebXR)')
$loader = $loader.Replace($bind, 'GLctx.bindTexture(target,target===GLctx.TEXTURE_2D_ARRAY?window.SpatialDepth.resolve(texture,GL.textures[texture]):GL.textures[texture])')
Set-Content "$output/index.js" $loader -NoNewline -Encoding utf8NoBOM
