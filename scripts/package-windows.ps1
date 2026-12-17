# Build both Windows releases from the same checkout.
param(
    [ValidateSet('x86_64-pc-windows-msvc', 'x86_64-pc-windows-gnu')]
    [string]$Target = 'x86_64-pc-windows-msvc',
    [string]$TargetDir = 'target'
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression.FileSystem
Push-Location (Join-Path $PSScriptRoot '..')
try {
    $hostTriple = (rustc -vV | Select-String '^host: ').Line.Substring(6)
    $targetArgs = @()
    $buildDir = $TargetDir
    if ($Target -ne $hostTriple) {
        $targetArgs = @('--target', $Target)
        $buildDir = Join-Path $TargetDir $Target
    }
    $output = New-Item -ItemType Directory -Force -Path 'dist'
    $files = git ls-files -- README.md docs/USER_GUIDE.md docs/WORKFLOWS.md docs/PROGRAM.md docs/DESIGN_HISTORY.md docs/LINUX_PORT.md docs/screenshots/tutorial research/analysis-api/README.md assets/fonts/OFL.txt .github/instructions/rdl-golden.instructions.md examples
    if ($LASTEXITCODE -ne 0) { throw 'Could not list release files.' }
    $files += @(Get-ChildItem -LiteralPath 'src/project_guides' -Filter '*.md' -File | ForEach-Object { "src/project_guides/$($_.Name)" })
    $files += @("docs/RTL_ENGINE.md", "scripts/install-rtl.ps1")
    foreach ($renderer in @('opengl', 'software')) {
        cargo build --locked --release @targetArgs --target-dir $TargetDir --no-default-features --features $renderer
        if ($LASTEXITCODE -ne 0) { throw "Build failed for $renderer." }
        $name = if ($renderer -eq 'opengl') { 'BeyondRTL-Windows-x64' } else { 'BeyondRTL-Windows-x64-Software' }
        $staged = Join-Path $output.FullName ("{0}-{1}.zip" -f $name, [guid]::NewGuid())
        try {
            $zip = [IO.Compression.ZipFile]::Open($staged, 'Create')
            try {
                foreach ($file in $files) {
                    [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, (Resolve-Path $file).Path, $file)
                }
                $exe = (Resolve-Path "$buildDir/release/beyondrtl.exe").Path
                [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $exe, 'BeyondRTL.exe')
            } finally { $zip.Dispose() }
            Move-Item -LiteralPath $staged -Destination (Join-Path $output.FullName "$name.zip") -Force
        } finally {
            if (Test-Path -LiteralPath $staged) { Remove-Item -LiteralPath $staged }
        }
    }
} finally { Pop-Location }
