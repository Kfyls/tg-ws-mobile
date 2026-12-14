# End-to-end тест ядра tg-ws-mobile на телефоне через adb.
# 1) достаёт arm64-бинарник из APK, 2) пушит и запускает на телефоне (порт 1444),
# 3) пробрасывает порт на ПК, 4) шлёт валидный obfs2 init и печатает лог прокси.
param(
    [string]$Adb = "C:\Users\Даниил\Desktop\new\platform-tools\adb.exe",
    [string]$Serial = "192.168.0.123:37255",
    [string]$Apk = "C:\Users\Даниил\Desktop\new\tmp\tg-ws-mobile_android.apk",
    [string]$Secret = "00112233445566778899aabbccddeeff"
)
$ErrorActionPreference = "Stop"

# --- 1. Достаём бинарник из APK ---
Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip = [System.IO.Compression.ZipFile]::OpenRead($Apk)
$entry = $zip.GetEntry("assets/arm64-v8a/tg-ws-mobile")
$bin = "C:\Users\Даниил\Desktop\new\tmp\tg-ws-mobile-arm64"
[System.IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $bin, $true)
$zip.Dispose()
Write-Output "binary extracted: $((Get-Item $bin).Length) bytes"

# --- 2. Пуш и запуск на телефоне ---
& $Adb -s $Serial push $bin /data/local/tmp/tg-ws-mobile | Out-Null
& $Adb -s $Serial shell "chmod 755 /data/local/tmp/tg-ws-mobile; pkill tg-ws-mobile 2>/dev/null; sleep 1; setsid /data/local/tmp/tg-ws-mobile --host 127.0.0.1 --port 1444 --secret $Secret -v </dev/null >/data/local/tmp/tgw.log 2>&1 &" | Out-Null
Start-Sleep 2

# --- 3. Проброс порта ---
& $Adb -s $Serial forward tcp:1444 tcp:1444 | Out-Null

# --- 4. Строим валидный obfs2 init и шлём ---
$sec = New-Object byte[] 16; for($i=0;$i -lt 16;$i++){ $sec[$i] = [Convert]::ToByte($Secret.Substring($i*2,2),16) }
$rnd = [System.Security.Cryptography.RandomNumberGenerator]::Create()
$prekey = New-Object byte[] 32; $rnd.GetBytes($prekey) | Out-Null
$iv = New-Object byte[] 16; $rnd.GetBytes($iv) | Out-Null

$sha = [System.Security.Cryptography.SHA256]::Create()
$decKey = $sha.ComputeHash(($prekey + $sec))

# plaintext init: [8..40]=prekey, [40..56]=iv, [56..60]=EF EF EF EF, [60..62]=dc2 LE
$plain = New-Object byte[] 64
[Array]::Copy($prekey, 0, $plain, 8, 32)
[Array]::Copy($iv, 0, $plain, 40, 16)
$plain[56]=0xEF; $plain[57]=0xEF; $plain[58]=0xEF; $plain[59]=0xEF
$plain[60]=0x02; $plain[61]=0x00

# AES-256-CTR(BE) поверх ECB: keystream = E(iv), E(iv+1), ...
# В obfs2 prekey/iv идут в открытом виде, шифруется только хвост [56..64].
$aes = [System.Security.Cryptography.Aes]::Create()
$aes.Mode = [System.Security.Cryptography.CipherMode]::ECB
$aes.Padding = [System.Security.Cryptography.PaddingMode]::None
$aes.Key = $decKey
$enc = $aes.CreateEncryptor()
$counter = [byte[]]$iv.Clone()
$ks = New-Object byte[] 64
for($blk=0; $blk -lt 4; $blk++){
    $block = $enc.TransformFinalBlock($counter, 0, 16)
    [Array]::Copy($block, 0, $ks, $blk*16, 16)
    for($i=15;$i -ge 0;$i--){ $v=$counter[$i]+1; if($v -gt 255){$v=0}; $counter[$i]=$v; if($counter[$i] -ne 0){break} }
}
$cipher = [byte[]]$plain.Clone()
for($i=56; $i -lt 64; $i++){ $cipher[$i] = $plain[$i] -bxor $ks[$i] }

$client = New-Object System.Net.Sockets.TcpClient("127.0.0.1", 1444)
$stream = $client.GetStream()
$stream.Write($cipher, 0, 64)
Start-Sleep 3
$recv = New-Object byte[] 4096
if($stream.DataAvailable){ $n = $stream.Read($recv,0,4096); Write-Output "server sent $n bytes back" } else { Write-Output "server accepted, no immediate reply (ok for handshake-only)" }
$client.Close()

# --- 5. Лог прокси с телефона ---
Start-Sleep 1
& $Adb -s $Serial shell "cat /data/local/tmp/tgw.log"