# Makes the release .zip. Run it after setup.ps1.
param([Parameter(Mandatory)][string]$Version)
$ErrorActionPreference = 'Stop'
$name = "Fast-Live-Captions-$Version-windows-x64"
$out = Join-Path $PSScriptRoot 'package'
$dir = Join-Path $out 'Fast Live Captions'
if (Test-Path $out) { Remove-Item $out -Recurse -Force }
New-Item -ItemType Directory -Force "$dir\dictionary", "$dir\models" | Out-Null
Copy-Item "$PSScriptRoot\Fast Live Captions.exe", "$PSScriptRoot\GUIDE.txt" $dir
Copy-Item "$PSScriptRoot\licenses" $dir -Recurse
Copy-Item "$PSScriptRoot\dictionary\dictionary.tsv" "$dir\dictionary"
New-Item -ItemType Directory "$dir\models\parakeet-v3" | Out-Null
foreach ($f in 'encoder.int8.onnx', 'decoder.int8.onnx', 'joiner.int8.onnx', 'tokens.txt', 'silero_vad.onnx') {
    Copy-Item "$PSScriptRoot\models\parakeet-v3\$f" "$dir\models\parakeet-v3"
}
& "$env:SystemRoot\System32\tar.exe" -a -cf "$out\$name.zip" -C $out 'Fast Live Captions'
if ($LASTEXITCODE -ne 0) { throw 'Could not make the zip.' }
$h = (Get-FileHash "$out\$name.zip" -Algorithm SHA256).Hash.ToLower()
"$h  $name.zip" | Out-File "$out\$name.zip.sha256" -Encoding ascii
