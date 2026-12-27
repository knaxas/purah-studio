<#
  Builds the code and puts the finished mod into dist\.
  The name comes from EXL_MODULE_NAME in code/source/program/setting.hpp.

  make can't deal with spaces in the path, so the project gets its own drive letter while building.

  Usage:  .\build.ps1            # build into dist\<ModName>
          .\build.ps1 -Clean     # throw away the old build first
          .\build.ps1 -Deploy    # also copy it to Ryujinx
#>
param([switch]$Clean, [switch]$Deploy)
$ErrorActionPreference = "Stop"

$root     = $PSScriptRoot
$msysBash = "C:\devkitPro\msys2\usr\bin\bash.exe"
$titleId  = "0100F2C0115B6000"
$m = Select-String -Path "$root\code\source\program\setting.hpp" -Pattern '#define EXL_MODULE_NAME "([^"]+)"'
if (-not $m) { throw "EXL_MODULE_NAME not found in setting.hpp" }
$modName  = $m.Matches[0].Groups[1].Value

$used  = (Get-PSDrive -PSProvider FileSystem).Name
$letter = @('X','W','V','U','T','S','R','Q') | Where-Object { $used -notcontains $_ } | Select-Object -First 1
if (-not $letter) { throw "no free drive letter for subst" }

subst "${letter}:" "$root"
try {
    $env:DEVKITPRO = "/opt/devkitpro"
    $env:MSYSTEM = "MSYS"
    $env:CHERE_INVOKING = "1"
    $target = if ($Clean) { "clean all" } else { "all" }
    Push-Location "${letter}:\code"
    try {
        # make and gcc write a lot to stderr, that's not a reason to stop
        $ErrorActionPreference = "Continue"
        & $msysBash -lc "export PATH=/opt/devkitpro/devkitA64/bin:/opt/devkitpro/tools/bin:`$PATH; make -j8 $target 2>&1"
        $code = $LASTEXITCODE
        $ErrorActionPreference = "Stop"
        if ($code -ne 0) { throw "make failed ($code)" }
    } finally { Pop-Location }
} finally {
    subst "${letter}:" /d
}

$dist = Join-Path $root "dist\$modName"
if (Test-Path $dist) { Remove-Item -Recurse -Force $dist }
New-Item -ItemType Directory -Force "$dist\exefs" | Out-Null
Copy-Item "$root\code\deploy\subsdk9", "$root\code\deploy\main.npdm" "$dist\exefs\"
if (Test-Path "$root\romfs") {
    if (Get-ChildItem "$root\romfs" -Recurse -File) { Copy-Item -Recurse "$root\romfs" "$dist\romfs" }
}
Write-Host "Mod assembled in $dist"

if ($Deploy) {
    $ryuMod = Join-Path $env:APPDATA "Ryujinx\mods\contents\$titleId\$modName"
    if (Test-Path $ryuMod) { Remove-Item -Recurse -Force $ryuMod }
    New-Item -ItemType Directory -Force $ryuMod | Out-Null
    Copy-Item -Recurse "$dist\*" $ryuMod
    Write-Host "Deployed to $ryuMod"
}
