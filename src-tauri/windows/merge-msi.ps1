# AUTEVICO Mediaverse Podcasts - puts the language versions of the Windows Installer package into one package (run by the build on
# Windows after `tauri build`, see .github/workflows/build.yml).
#
# The bundler builds one .msi per language of tauri.conf.json (wix.language), named ..._<culture>.msi. This script takes the English
# one as the base and adds every other language to it as an embedded language transform (a sub-storage named by the language id, e.g.
# "1031", made with the Windows Installer automation like WiGenXfm.vbs of the Windows SDK: the differences of the language version to the
# unchanged English one, applied without validation). The summary property "Template" lists the language ids; Windows
# Installer then applies the transform of the display language of Windows by itself when the package is started. Regional variants of
# a language (e.g. German in Austria, French in Canada, Portuguese in Brazil) get the transform of their language as well.
# The result is ..._x64.msi (without the culture); the language versions and their update signatures are removed (the build signs the
# result again, see build.yml). Test of a language: msiexec /i <package> TRANSFORMS=:1031
#
# Every language version is built from the same compiled sources, but each gets its own random ProductCode; before the transforms are
# made, the ProductCode of the base is written into the others, so that the transforms only change the texts and the language.

$ErrorActionPreference = 'Stop'

# Culture -> language id, plus the ids of regional variants that get the same transform
$langs = [ordered]@{
  'de-DE' = @(1031, 3079, 2055, 4103, 5127); 'da-DK' = @(1030); 'fr-FR' = @(1036, 2060, 3084, 4108, 5132, 6156); 'it-IT' = @(1040, 2064)
  'nl-NL' = @(1043, 2067); 'nb-NO' = @(1044, 2068); 'pt-PT' = @(2070, 1046); 'sv-SE' = @(1053, 2077)
  'es-ES' = @(3082, 1034, 2058, 11274, 9226, 13322, 10250, 20490, 21514); 'pl-PL' = @(1045); 'cs-CZ' = @(1029); 'sk-SK' = @(1051)
}

$msis = @(Get-ChildItem src-tauri/target -Recurse -Filter '*.msi' | Where-Object { $_.FullName -match '\\release\\bundle\\msi\\' -and $_.Name -match '_[a-z]{2}-[A-Z]{2}\.msi$' })
$base = $msis | Where-Object { $_.Name -match '_en-US\.msi$' } | Select-Object -First 1
if (-not $base) { Write-Host 'merge-msi: no language versions of the .msi found - nothing to do'; exit 0 }

# Windows Installer automation (late bound COM: methods and indexed properties through InvokeMember). The arguments are unwrapped from
# PowerShell's PSObject first - COM refuses wrapped values (DISP_E_TYPEMISMATCH).
$installer = New-Object -ComObject WindowsInstaller.Installer
function Plain([object[]]$params) { , @(foreach ($x in $params) { if ($null -ne $x) { $x.PSObject.BaseObject } else { $null } }) }
function Call($obj, [string]$name, [object[]]$params) { $obj.GetType().InvokeMember($name, 'InvokeMethod', $null, $obj, (Plain $params)) }
function GetProp($obj, [string]$name, [object[]]$params) { $obj.GetType().InvokeMember($name, 'GetProperty', $null, $obj, (Plain $params)) }
function SetProp($obj, [string]$name, [object[]]$params) { [void]$obj.GetType().InvokeMember($name, 'SetProperty', $null, $obj, (Plain $params)) }
# Releases COM objects; a database file stays open (locked for the next OpenDatabase) until its database object and every
# view and record of it are released
function Release([object[]]$objs) {
  foreach ($o in $objs) { if ($null -ne $o) { [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($o.PSObject.BaseObject) } }
  [GC]::Collect(); [GC]::WaitForPendingFinalizers(); [GC]::Collect()
}
# (open modes: 0 = read only, 1 = transact)
function ProductCode([string]$path) {
  $db = Call $installer 'OpenDatabase' @($path, 0)
  $view = Call $db 'OpenView' @("SELECT ``Value`` FROM ``Property`` WHERE ``Property``='ProductCode'")
  [void](Call $view 'Execute' @())
  $rec = Call $view 'Fetch' @()
  $code = GetProp $rec 'StringData' @(1)
  [void](Call $view 'Close' @())
  Release @($rec, $view, $db)
  $code
}

$out = [string](Join-Path $base.DirectoryName ($base.Name -replace '_en-US\.msi$', '.msi'))
Copy-Item $base.FullName $out -Force
$code = ProductCode $out
$work = Join-Path $env:RUNNER_TEMP 'msi-merge'
New-Item -ItemType Directory -Force $work | Out-Null
$ids = @(1033)
foreach ($culture in $langs.Keys) {
  $m = $msis | Where-Object { $_.Name -match "_$culture\.msi$" } | Select-Object -First 1
  if (-not $m) { throw "merge-msi: no package for $culture" }
  # (same ProductCode as the base)
  $copy = [string](Join-Path $work "$culture.msi")
  Copy-Item $m.FullName $copy -Force
  $db = Call $installer 'OpenDatabase' @($copy, 1)
  $view = Call $db 'OpenView' @("UPDATE ``Property`` SET ``Value``='$code' WHERE ``Property``='ProductCode'")
  [void](Call $view 'Execute' @())
  [void](Call $view 'Close' @())
  [void](Call $db 'Commit' @())
  Release @($view, $db)
  # (the language transform base -> this language)
  $mst = [string](Join-Path $work "$culture.mst")
  Remove-Item $mst -Force -ErrorAction SilentlyContinue
  $ref = Call $installer 'OpenDatabase' @([string]$base.FullName, 0)
  $db = Call $installer 'OpenDatabase' @($copy, 0)
  if (-not (Call $db 'GenerateTransform' @($ref, $mst))) { throw "merge-msi: no differences for $culture" }
  # (error conditions and validation 0: applied whatever the product's version or code)
  [void](Call $db 'CreateTransformSummaryInfo' @($ref, $mst, 0, 0))
  Release @($db, $ref)
  # (check: the base with the transform must have the language of this version)
  $want = $langs[$culture][0]
  $db = Call $installer 'OpenDatabase' @($out, 0)
  [void](Call $db 'ApplyTransform' @($mst, 0))
  $view = Call $db 'OpenView' @("SELECT ``Value`` FROM ``Property`` WHERE ``Property``='ProductLanguage'")
  [void](Call $view 'Execute' @())
  $rec = Call $view 'Fetch' @()
  $got = GetProp $rec 'StringData' @(1)
  [void](Call $view 'Close' @())
  Release @($rec, $view, $db)
  if ("$got" -ne "$want") { throw "merge-msi: the transform for $culture gives the language $got instead of $want" }
  # (embedded once per language id of this language)
  $db = Call $installer 'OpenDatabase' @($out, 1)
  $view = Call $db 'OpenView' @('SELECT `Name`, `Data` FROM `_Storages`')
  [void](Call $view 'Execute' @())
  foreach ($id in $langs[$culture]) {
    $rec = Call $installer 'CreateRecord' @(2)
    SetProp $rec 'StringData' @(1, "$id")
    [void](Call $rec 'SetStream' @(2, $mst))
    [void](Call $view 'Modify' @(3, $rec))   # 3 = msiViewModifyAssign (like WiSubStg.vbs of the Windows SDK)
    Release @($rec)
    $ids += $id
  }
  [void](Call $view 'Close' @())
  [void](Call $db 'Commit' @())
  Release @($view, $db)
  Write-Host "merge-msi: $culture -> $($langs[$culture] -join ', ')"
}
# Summary property 7 (Template): "<platform>;<language ids>" - Windows Installer chooses the embedded transform from this list
$si = GetProp $installer 'SummaryInformation' @($out, 20)
$platform = (GetProp $si 'Property' @(7)).Split(';')[0]
SetProp $si 'Property' @(7, "$platform;$($ids -join ',')")
[void](Call $si 'Persist' @())
Release @($si)
foreach ($m in $msis) { Remove-Item $m.FullName -Force; Remove-Item "$($m.FullName).sig" -Force -ErrorAction SilentlyContinue }
Write-Host "merge-msi: $out ($($ids.Count) language ids)"
