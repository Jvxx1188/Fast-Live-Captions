# Downloads the speech model, unpacks the dictionary and builds the app.
# Needs Rust (https://rustup.rs) and the Visual Studio C++ build tools. From the project folder:
#   powershell -ExecutionPolicy Bypass -File setup.ps1
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$root = $PSScriptRoot
$model = Join-Path $root 'models\parakeet-v3'
$source = 'https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models'
$name = 'sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8'
$hashes = @{
    'encoder.int8.onnx' = '269c3819b33395c9a85b68afa6378d76cb52ccb2f38cb9e657285c23e0a1ebe8'
    'decoder.int8.onnx' = '0222a86147299d4dee90edf95b6d13827edb42ad8b7c9cf0b2582f030937c0b5'
    'joiner.int8.onnx'  = 'cbd02f3696e9944970111fb439d9c3fd365a80374565f13f2b9c7007d253fc98'
    'tokens.txt'        = 'd58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d'
    'silero_vad.onnx'   = '9e2449e1087496d8d4caba907f23e0bd3f78d91fa552479bb9c23ac09cbb1fd6'
}
function Test-Model {
    foreach ($f in $hashes.Keys) {
        $p = Join-Path $model $f
        if (-not (Test-Path $p) -or (Get-FileHash $p -Algorithm SHA256).Hash -ne $hashes[$f]) { return $false }
    }
    return $true
}

if (-not (Test-Model)) {
    Write-Host 'Downloading the speech model (about 480 MB)...'
    New-Item -ItemType Directory -Force $model | Out-Null
    $archive = Join-Path $model 'model.tar.bz2'
    Invoke-WebRequest "$source/$name.tar.bz2" -OutFile $archive -UseBasicParsing
    & "$env:SystemRoot\System32\tar.exe" -xjf $archive -C $model --strip-components=1
    if ($LASTEXITCODE -ne 0) { throw 'Could not unpack the speech model.' }
    Remove-Item $archive
    Invoke-WebRequest "$source/silero_vad.onnx" -OutFile (Join-Path $model 'silero_vad.onnx') -UseBasicParsing
    if (-not (Test-Model)) { throw 'The downloaded model does not match the expected files.' }
}

if (-not (Test-Path (Join-Path $root 'dictionary\dictionary.tsv'))) {
    Expand-Archive (Join-Path $root 'dictionary\dictionary.zip') (Join-Path $root 'dictionary')
}

Write-Host 'Building...'
Push-Location (Join-Path $root 'app')
try {
    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw 'The build failed.' }
} finally { Pop-Location }
Copy-Item (Join-Path $root 'app\target\release\livecaptions.exe') (Join-Path $root 'Fast Live Captions.exe') -Force
Write-Host 'Done. Open "Fast Live Captions.exe".'
