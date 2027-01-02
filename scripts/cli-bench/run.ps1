# Run under Windows PowerShell 5.1 for the .NET Framework SHA256Cng backend.
$ErrorActionPreference = "Stop"
$dir = Join-Path ([IO.Path]::GetTempPath()) ([Guid]::NewGuid().ToString())
New-Item -ItemType Directory -Path "$dir/src", "$dir/cold" | Out-Null
function Measure-Pass($exe, $mode, $file) {
    $info = New-Object Diagnostics.ProcessStartInfo
    $info.FileName = $exe
    $info.Arguments = "$mode `"$file`""
    $info.UseShellExecute = $false
    $info.RedirectStandardOutput = $true
    $p = [Diagnostics.Process]::Start($info)
    $peak = 0
    while (!$p.WaitForExit(5)) {
        $p.Refresh()
        try { $peak = [Math]::Max([long]$peak, $p.PeakWorkingSet64) } catch [InvalidOperationException] {}
    }
    $line = $p.StandardOutput.ReadToEnd().Trim()
    if ($p.ExitCode -ne 0 -or (!$mode.StartsWith('read') -and !$line.EndsWith($expected))) { throw "Bad result $line" }
    $p.Dispose()
    return (($line -split ' digest=')[0] + " peakKiB=" + [int]($peak/1KB))
}
try {
    Copy-Item "$PSScriptRoot/main.rs" "$dir/src/main.rs"
    Copy-Item "$PSScriptRoot/../../Cargo.lock" "$dir/Cargo.lock"
    @'
[package]
name = "cli-bench"
version = "0.1.0"
edition = "2024"
[dependencies]
sha2 = "=0.10.9"
[features]
software = ["sha2/force-soft"]
[profile.plain]
inherits = "dev"
debug = false
[profile.fast]
inherits = "dev"
debug = false
[profile.fast.package."sha2@0.10"]
opt-level = 3
'@ | Set-Content -Encoding ascii "$dir/Cargo.toml"
    $file = "$dir/fixture.bin"
    $bytes = New-Object byte[] (128MB)
    [Random]::new(42).NextBytes($bytes)
    [IO.File]::WriteAllBytes($file, $bytes)
    $cng = [Security.Cryptography.SHA256Cng]::new()
    $expected = [BitConverter]::ToString($cng.ComputeHash($bytes)).Replace('-','').ToLowerInvariant()
    foreach ($n in 1..3) {
        $watch = [Diagnostics.Stopwatch]::StartNew()
        $null = $cng.ComputeHash($bytes)
        $watch.Stop()
        Write-Output "CNG ms=$($watch.ElapsedMilliseconds)"
    }
    $cng.Dispose()
    foreach ($profile in 'fast','release') {
        $exe = "$dir/target/$profile/cli-bench.exe"
        if ($profile -eq 'fast') {
            cargo build --manifest-path "$dir/Cargo.toml" --profile plain --target-dir "$dir/target"
            if ($LASTEXITCODE) { throw "baseline build failed" }
            Write-Output "$profile unoptimized ram $(Measure-Pass "$dir/target/plain/cli-bench.exe" ram $file)"
        }
        foreach ($features in 'software','default') {
            $flags = @()
            if ($features -eq 'software') { $flags = @('--features','software') }
            cargo build --manifest-path "$dir/Cargo.toml" --profile $profile --target-dir "$dir/target" @flags
            if ($LASTEXITCODE) { throw "build failed" }
            foreach ($run in 1..3) {
                Write-Output "$profile $features ram $(Measure-Pass $exe ram $file)"
            }
        }
        foreach ($n in 1..3) {
            $order = if ($n -eq 2) { 'large','copy' } else { 'copy','large' }
            foreach ($mode in $order) {
                $read = if ($mode -eq 'large') { 'read-large' } else { 'read' }
                $null = robocopy $dir "$dir/cold" fixture.bin /J /R:0 /W:0
                if ($LASTEXITCODE -ge 8) { throw "unbuffered copy failed" }
                $cold = "$dir/cold/fixture.bin"
                Write-Output "$profile $mode cold $(Measure-Pass $exe $mode $cold)"
                Write-Output "$profile $mode warm $(Measure-Pass $exe $mode $cold)"
                Remove-Item -LiteralPath $cold
                $null = robocopy $dir "$dir/cold" fixture.bin /J /R:0 /W:0
                if ($LASTEXITCODE -ge 8) { throw "unbuffered copy failed" }
                Write-Output "$profile $mode read $(Measure-Pass $exe $read $cold)"
                Write-Output "$profile $mode preloaded $(Measure-Pass $exe $mode $cold)"
                Remove-Item -LiteralPath $cold
            }
        }
    }
} finally {
    Remove-Item -LiteralPath $dir -Recurse -Force
}
