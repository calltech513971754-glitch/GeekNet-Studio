# Makes a computer of GitHub one that somebody has used before. Edge asks whoever opens it for the first time about itself,
# and on some of these computers Windows lets no program hear a microphone.
$ErrorActionPreference = "Stop"
New-Item HKLM:\SOFTWARE\Policies\Microsoft\Edge -Force | Out-Null
Set-ItemProperty HKLM:\SOFTWARE\Policies\Microsoft\Edge HideFirstRunExperience 1 -Type DWord
$microphone = "SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone"
foreach ($place in "HKLM:\$microphone", "HKCU:\$microphone", "HKCU:\$microphone\NonPackaged") {
  if (!(Test-Path $place)) { New-Item $place -Force | Out-Null }
  "$place was: $((Get-ItemProperty $place).Value)"
  Set-ItemProperty $place Value Allow
}
