# Read-only: is the instance launch.ps1 started for this port worth driving?
#   pwsh .claude/skills/verify-spatial-os/scripts/doctor.ps1 [-Port 18443]
# Checks the run file, the browser process, the container, that dist/ is not older than the
# newest commit, and then asks drive.ts whether the page is ready. Exits 1 on any failure.
param([int]$Port = 18443)
Set-Location (git rev-parse --show-toplevel)
$bad = @()
$runFile = ".verify/run-$Port.json"
if (-not (Test-Path $runFile)) { Write-Output "no run file ${runFile}: nothing launched on $Port"; exit 1 }
$run = Get-Content $runFile | ConvertFrom-Json

if (-not ($run.edgePid -and (Get-Process -Id $run.edgePid -ErrorAction SilentlyContinue))) { $bad += "browser pid $($run.edgePid) is not running" }
$state = wslc inspect $run.container 2>$null | ConvertFrom-Json -ErrorAction SilentlyContinue
if (-not ($state | Where-Object { $_.State.Running -or $_.State.Status -eq "running" })) { $bad += "container $($run.container) is not running" }

$built = (Get-Item dist/main.js -ErrorAction SilentlyContinue).LastWriteTime
$changed = git log -1 --format=%cI -- components host web wit scripts/build.ts
if (-not $built) { $bad += "dist/main.js missing" }
elseif ($changed -and $built -lt [datetime]$changed) { $bad += "dist/ ($built) is older than the last commit touching the app ($changed): relaunch with -Build" }
$dirty = git status --porcelain -- components host web wit
if ($dirty) { Write-Output "note: uncommitted changes under components/host/web/wit; make sure dist/ was built after them" }

deno run --no-config --allow-net=127.0.0.1 --allow-write=.verify .claude/skills/verify-spatial-os/scripts/drive.ts --cdp $run.cdpPort --port $Port doctor
if ($LASTEXITCODE) { $bad += "page check failed (see JSON above)" }

if ($bad) { $bad | ForEach-Object { Write-Output "FAIL: $_" }; exit 1 }
Write-Output "OK: port $Port is ready to drive"
