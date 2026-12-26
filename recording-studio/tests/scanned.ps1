# What the virus scanner of Windows says about files that people will download. From whoever opens one that it takes for
# harmful, Windows takes the file away, so this has to be known before.
#
#     pwsh tests/scanned.ps1 FILE ...
$ErrorActionPreference = "Stop"
$PSNativeCommandUseErrorActionPreference = $false
$scanner = "$env:ProgramFiles\Windows Defender\MpCmdRun.exe"
$newer = Get-ChildItem "$env:ProgramData\Microsoft\Windows Defender\Platform\*\MpCmdRun.exe" -ErrorAction SilentlyContinue | Sort-Object LastWriteTime | Select-Object -Last 1
if ($newer) { $scanner = $newer.FullName }

function Look($file) {
  # It changes nothing, and looks also where it was told not to, as GitHub tells it on its computers.
  (& $scanner -Scan -ScanType 3 -File $file -DisableRemediation | Out-String).Trim()
}

if (!(Test-Path $scanner)) {
  "::warning::There is no virus scanner on this computer, so nothing is known about the files."
  exit 0
}
& $scanner -SignatureUpdate
if ($LASTEXITCODE) { & $scanner -SignatureUpdate -MMPC }
try { Get-MpComputerStatus | Format-List AMServiceEnabled, AMEngineVersion, AntivirusSignatureVersion, AntivirusSignatureLastUpdated } catch { "$_" }

# Every scanner finds this text, which does nothing and was made to try them. It is put together only here.
$known = Join-Path ([IO.Path]::GetTempPath()) "known.txt"
[IO.File]::WriteAllText($known, 'X5O!P%@AP[4\PZX54(P^)7CC)7}$' + 'EICAR-STANDARD-ANTIVIRUS-TEST-FILE!$H+H*')
$said = Look $known
Remove-Item $known -ErrorAction SilentlyContinue
if ($said -notmatch "EICAR") {
  "::warning::The virus scanner does not work on this computer, so nothing is known about the files."
  $said
  exit 0
}
$wrong = 0
foreach ($file in $args) {
  $said = Look (Resolve-Path $file).Path
  $said
  if ($said -notmatch "found no threats") { $wrong = 1 }
}
exit $wrong
