# Measures Glint's idle cost while it records: CPU (% of the whole machine) and
# memory (private working set, the "Memory" column in Task Manager) of glint.exe
# plus its children (WebView2, FFmpeg), averaged over -Seconds.
#
# Usage:  powershell -ExecutionPolicy Bypass -File scripts/perf.ps1 [-Seconds 60] [-Id <glint pid>]
param([int]$Seconds = 60, [int]$Id = 0)
$ErrorActionPreference = 'Stop'

if (-not $Id) {
  $p = Get-Process glint -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$env:LOCALAPPDATA\Programs\Glint\*" } | Select-Object -First 1
  if (-not $p) { $p = Get-Process glint | Select-Object -First 1 }
  $Id = $p.Id
}

function Get-Tree([int]$root) {
  $all = Get-CimInstance Win32_Process
  $byId = @{}; foreach ($p in $all) { $byId[[int]$p.ProcessId] = $p }
  $ids = [System.Collections.Generic.List[int]]::new(); $ids.Add($root)
  for ($i = 0; $i -lt $ids.Count; $i++) {
    $parent = $byId[$ids[$i]]
    # Parent PIDs get reused: a real child is never older than its parent.
    foreach ($c in $all | Where-Object { $_.ParentProcessId -eq $ids[$i] -and $_.CreationDate -ge $parent.CreationDate }) {
      $ids.Add([int]$c.ProcessId)
    }
  }
  $ids
}

function Get-CpuTime($ids) {
  $t = 0.0
  foreach ($i in $ids) { $q = Get-Process -Id $i -ErrorAction SilentlyContinue; if ($q) { $t += $q.TotalProcessorTime.TotalSeconds } }
  $t
}

$ids = Get-Tree $Id
$cores = [Environment]::ProcessorCount
$c0 = Get-CpuTime $ids; $t0 = Get-Date
Start-Sleep -Seconds $Seconds
$ids = Get-Tree $Id
$c1 = Get-CpuTime $ids; $t1 = Get-Date
$cpu = ($c1 - $c0) / (($t1 - $t0).TotalSeconds * $cores) * 100

$perf = Get-CimInstance Win32_PerfFormattedData_PerfProc_Process | Where-Object { $ids -contains $_.IDProcess }
$rows = foreach ($r in $perf) {
  [pscustomobject]@{ Name = (Get-Process -Id $r.IDProcess -ErrorAction SilentlyContinue).Name; Id = $r.IDProcess; PrivateMB = [math]::Round($r.WorkingSetPrivate / 1MB, 1) }
}
$rows | Sort-Object PrivateMB -Descending | Format-Table -AutoSize
"CPU over {0} s: {1:N2} % of {2} logical cores" -f $Seconds, $cpu, $cores
"Memory (private working set): {0:N0} MB in {1} processes" -f ($rows | Measure-Object PrivateMB -Sum).Sum, $rows.Count
