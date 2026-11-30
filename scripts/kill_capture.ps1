param([string]$Match = "kin_calib_sample")
$procs = Get-CimInstance Win32_Process -Filter "Name = 'python.exe'"
foreach ($p in $procs) {
    if ($p.CommandLine -and $p.CommandLine -like "*$Match*") {
        Stop-Process -Id $p.ProcessId -Force
        Write-Host "killed $($p.ProcessId)"
    }
}
Write-Host "done"
