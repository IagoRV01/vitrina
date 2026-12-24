# Instala target\windows\Vitrina.exe en este PC y la deja en marcha, colgando del Explorador.
# Desde la app de Claude hay que lanzarlo en el panel Terminal: sus otras herramientas ven una
# copia aislada del registro, y lo que arrancan se cierra con ella.
$exe = Join-Path $env:LOCALAPPDATA 'Programs\Vitrina\Vitrina.exe'
$new = Join-Path $PSScriptRoot '..\target\windows\Vitrina.exe'
# sin -Wait: esperaría también a la Vitrina que lanza el instalador, que abre la galería
(Start-Process $new -ArgumentList '--instalar' -PassThru).WaitForExit()
Start-Sleep 1
& $exe ctl quit | Out-Null
for ($i = 0; $i -lt 20 -and (Get-Process Vitrina -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe }); $i++) { Start-Sleep -Milliseconds 250 }
$lnk = Join-Path $env:TEMP 'vitrina-arranque.lnk'
$s = (New-Object -ComObject WScript.Shell).CreateShortcut($lnk); $s.TargetPath = $exe; $s.Arguments = '--daemon'; $s.Save()
explorer.exe $lnk
Start-Sleep 8
Remove-Item $lnk
Get-Process Vitrina -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe } | ForEach-Object { 'Vitrina {0} en marcha (id {1}), RAM {2:N0} MB' -f (Get-Item $exe).VersionInfo.ProductVersion, $_.Id, ($_.PrivateMemorySize64 / 1MB) }
