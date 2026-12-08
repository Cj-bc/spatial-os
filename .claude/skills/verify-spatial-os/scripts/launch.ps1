# Builds the page (optional), serves dist/ from the dev container on its own port, and starts a
# headless Edge with its own profile and DevTools port on that page. Run from the repo root:
#   pwsh .claude/skills/verify-spatial-os/scripts/launch.ps1 [-Port 18443] [-CdpPort 19333] [-Build] [-Query "?compositor=vertical"]
# Writes .verify/run-<Port>.json, which doctor.ps1 and cleanup.ps1 read. Refuses to start if
# that run file exists or either port is taken: run cleanup.ps1 or pick other ports.
param(
  [int]$Port = 18443,
  [int]$CdpPort = 19333,
  [switch]$Build,
  [string]$Query = ""
)
$ErrorActionPreference = "Stop"
Set-Location (git rev-parse --show-toplevel)
New-Item -ItemType Directory -Force .verify | Out-Null
$runFile = ".verify/run-$Port.json"
if (Test-Path $runFile) { throw "$runFile exists: an instance on port $Port may be running. Run cleanup.ps1 -Port $Port first." }
foreach ($p in $Port, $CdpPort) {
  if (Get-NetTCPConnection -LocalPort $p -State Listen -ErrorAction SilentlyContinue) { throw "port $p is already in use" }
}

$mounts = @("-v", "${PWD}:/work", "-v", "spatial-os-cargo:/usr/local/cargo/registry", "-v", "spatial-os-deno:/home/dev/.cache/deno")
if ($Build -or -not (Test-Path dist/main.js)) {
  wslc run --rm @mounts spatial-os-dev deno task build
  if ($LASTEXITCODE) { throw "deno task build failed" }
}

$container = "spatial-os-verify-$Port"
wslc run -d --name $container -p "${Port}:${Port}" -e "PORT=$Port" @mounts spatial-os-dev deno task serve | Out-Null
if ($LASTEXITCODE) { throw "could not start the server container" }
# Record before waiting, so cleanup.ps1 can remove what was started even if the wait fails.
$run = [ordered]@{ port = $Port; cdpPort = $CdpPort; container = $container; edgePid = $null; profile = (Resolve-Path .verify).Path + "\profile-$Port" }
$run | ConvertTo-Json | Set-Content $runFile

$url = "http://localhost:$Port/$Query"
$deadline = (Get-Date).AddSeconds(60)
while ($true) {
  if ((curl.exe -s -o NUL -w "%{http_code}" --max-time 2 "http://127.0.0.1:$Port/main.js") -eq "200") { break }
  if ((Get-Date) -gt $deadline) { wslc logs $container; throw "server on $Port never answered" }
  Start-Sleep -Milliseconds 500
}

$edge = "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe"
if (-not (Test-Path $edge)) { $edge = "$env:ProgramFiles\Google\Chrome\Application\chrome.exe" }
$proc = Start-Process $edge -PassThru -ArgumentList @(
  "--headless=new", "--remote-debugging-port=$CdpPort", "--user-data-dir=$($run.profile)",
  "--use-angle=swiftshader", "--enable-unsafe-swiftshader", "--window-size=1280,800",
  "--no-first-run", "--no-default-browser-check", "--disable-extensions", $url)
$run.edgePid = $proc.Id
$run | ConvertTo-Json | Set-Content $runFile

$deadline = (Get-Date).AddSeconds(30)
while ($true) {
  if ((curl.exe -s -o NUL -w "%{http_code}" --max-time 2 "http://127.0.0.1:$CdpPort/json/version") -eq "200") { break }
  if ((Get-Date) -gt $deadline) { throw "browser DevTools port $CdpPort never opened" }
  Start-Sleep -Milliseconds 500
}
Write-Output "launched: page $url, DevTools 127.0.0.1:$CdpPort, container $container, browser pid $($proc.Id)"
