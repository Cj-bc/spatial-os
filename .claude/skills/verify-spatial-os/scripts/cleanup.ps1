# Stops what launch.ps1 started for one port: the browser process tree it recorded, the server
# container it named, and the throwaway browser profile. Evidence under .verify/evidence/ stays.
#   pwsh .claude/skills/verify-spatial-os/scripts/cleanup.ps1 [-Port 18443]
param([int]$Port = 18443)
Set-Location (git rev-parse --show-toplevel)
$runFile = ".verify/run-$Port.json"
if (-not (Test-Path $runFile)) { Write-Output "nothing recorded for port $Port"; exit 0 }
$run = Get-Content $runFile | ConvertFrom-Json

if ($run.edgePid) {
  # Only the tree under the PID launch.ps1 started, never every msedge.exe.
  taskkill /T /F /PID $run.edgePid 2>&1 | Out-Null
}
wslc remove -f $run.container 2>&1 | Out-Null
Start-Sleep -Milliseconds 500
if ($run.profile -and (Test-Path $run.profile)) { Remove-Item -Recurse -Force $run.profile -ErrorAction SilentlyContinue }
Remove-Item $runFile
Write-Output "cleaned up port $Port (container $($run.container), browser pid $($run.edgePid)); evidence kept in .verify/evidence/"
