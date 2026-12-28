# Genera una release limpia de Echoplex (la nativa) en app\Echoplex-<versión>\ (con -Zip, además Echoplex-<versión>-win-x64.zip).
# La versión es la de nativo\app\Cargo.toml. No necesita .NET ni nada instalado: es un solo ejecutable.
#
# El zip lleva dos archivos:
#   Echoplex.exe   el programa entero
#   Echoplex.dll   vacía, solo con el número de versión. Los Echoplex hechos en .NET (hasta la 2.0.5) no aceptan una
#                  actualización sin ella. El programa no la usa y la borra al abrirse después de actualizar.
#
#   .\nativo\publica.ps1          -> la carpeta
#   .\nativo\publica.ps1 -Zip     -> la carpeta y el zip
param([switch]$Zip)

$ErrorActionPreference = 'Stop'
$raiz = Split-Path $PSScriptRoot
$app = Join-Path $PSScriptRoot 'app'
$version = (Select-String -Path (Join-Path $app 'Cargo.toml') -Pattern '^version = "(\d+\.\d+\.\d+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
if (-not $version) { throw 'No se encuentra la versión en nativo\app\Cargo.toml' }
$out = Join-Path $raiz "app\Echoplex-$version"
$zipPath = "$out-win-x64.zip"
if (Test-Path $out) { throw "La release $version ya existe en $out. Sube la versión en nativo\app\Cargo.toml o quita esa carpeta." }

# desde su carpeta: ahí está .cargo\config.toml, que mete dentro la biblioteca de C (sin él haría falta instalar Visual C++)
Push-Location $app
try {
    cargo build --release --locked
    if ($LASTEXITCODE -ne 0) { throw 'La compilación falló' }
    $destino = (cargo metadata --format-version 1 --no-deps --locked | ConvertFrom-Json).target_directory
} finally { Pop-Location }

New-Item -ItemType Directory $out | Out-Null
$exe = Join-Path $out 'Echoplex.exe'
$dll = Join-Path $out 'Echoplex.dll'
Copy-Item (Join-Path $destino 'release\Echoplex.exe') $exe
# con el PowerShell de Windows (5.1) aunque esto lo ejecute el 7, como en GitHub: el 7 la crea sin el número de versión.
# Con sus propios módulos: heredaría los del 7, que no le sirven.
$crea = @"
`$ProgressPreference = 'SilentlyContinue'
`$env:PSModulePath = "`$PSHOME\Modules"
Add-Type -OutputAssembly '$($dll.Replace("'", "''"))' -TypeDefinition '
[assembly: System.Reflection.AssemblyTitle("Echoplex")]
[assembly: System.Reflection.AssemblyVersion("$version.0")]
[assembly: System.Reflection.AssemblyFileVersion("$version.0")]
'
"@
& "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -EncodedCommand ([Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($crea)))
if ($LASTEXITCODE -ne 0 -or -not (Test-Path $dll)) { throw 'No se pudo crear Echoplex.dll' }

# lo mismo que comprueba el actualizador: sin esto se publicaría algo que nadie puede instalar
foreach ($f in $exe, $dll) {
    $v = [Diagnostics.FileVersionInfo]::GetVersionInfo($f)
    $tiene = '{0}.{1}.{2}' -f $v.FileMajorPart, $v.FileMinorPart, $v.FileBuildPart
    if ($tiene -ne $version) { throw "$(Split-Path $f -Leaf) dice ser la versión $tiene y no la $version" }
}
Write-Host "Release lista: $out"
Get-ChildItem $out | Format-Table Name, @{ n = 'KB'; e = { [math]::Round($_.Length / 1KB) } } -AutoSize

if ($Zip) {
    if (Test-Path $zipPath) { Remove-Item $zipPath }
    Compress-Archive -Path (Join-Path $out '*') -DestinationPath $zipPath -CompressionLevel Optimal
    Write-Host ('Zip: {0} ({1:N1} MB)' -f (Split-Path $zipPath -Leaf), ((Get-Item $zipPath).Length / 1MB))
}
