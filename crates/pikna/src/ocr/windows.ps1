# Pikna text recognition through the OCR engine that ships with Windows (Windows.Media.Ocr).
#
# Needs Windows PowerShell 5.1 (System32\WindowsPowerShell\v1.0\powershell.exe): PowerShell 7 runs on a
# .NET without the WinRT projection and cannot see Windows.Media.Ocr.
# The script is ASCII only on purpose: it travels as -EncodedCommand, whose length is limited.
#
# Input (environment variables, so quotes, spaces and non-ASCII paths cannot get in the way):
#   PIKNA_OCR_IMAGES  paths of the images to read, one per line (PNG)
#   PIKNA_OCR_LANGS   wanted languages (BCP-47, comma separated); empty = the languages of the user's profile
#   PIKNA_OCR_LIST    1 = only list the recognition languages that are installed
# An engine reads one language at a time, so every wanted language that is installed gets its own pass over
# each image (at most MaxEngines of them, in the order given); the Rust side merges the passes.
# Output (stdout, UTF-8 without BOM, one record per line, fields separated by a tab; see ocr/protocol.rs):
#   langs <tag> <name>                 an installed language (PIKNA_OCR_LIST)
#   lang <tag> <name>                  a language that was used (one record per pass, in pass order)
#   line <image> <x> <y> <w> <h> <pass> <text>
#   word <x> <y> <w> <h> <text>        a word of the line just above, with its own box (one record per word)
#   error <nolang|other> <message>
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$utf8 = New-Object System.Text.UTF8Encoding $false
$invariant = [Globalization.CultureInfo]::InvariantCulture
$out = New-Object System.Text.StringBuilder

function Emit([string]$kind, [string[]]$fields) {
    [void]$out.Append($kind)
    foreach ($f in $fields) {
        $clean = ([string]$f) -replace '[\t\r\n]+', ' '
        [void]$out.Append("`t").Append($clean)
    }
    [void]$out.Append("`n")
}

function Flush([int]$code) {
    $bytes = $utf8.GetBytes($out.ToString())
    $stream = [Console]::OpenStandardOutput()
    $stream.Write($bytes, 0, $bytes.Length)
    $stream.Flush()
    exit $code
}

try {
    Add-Type -AssemblyName System.Runtime.WindowsRuntime
    $null = [Windows.Media.Ocr.OcrEngine, Windows.Foundation, ContentType = WindowsRuntime]
    $null = [Windows.Globalization.Language, Windows.Globalization, ContentType = WindowsRuntime]
    $null = [Windows.Storage.StorageFile, Windows.Storage, ContentType = WindowsRuntime]
    $null = [Windows.Storage.FileAccessMode, Windows.Storage, ContentType = WindowsRuntime]
    $null = [Windows.Storage.Streams.IRandomAccessStream, Windows.Storage.Streams, ContentType = WindowsRuntime]
    $null = [Windows.Graphics.Imaging.BitmapDecoder, Windows.Graphics, ContentType = WindowsRuntime]
    $null = [Windows.Graphics.Imaging.SoftwareBitmap, Windows.Graphics, ContentType = WindowsRuntime]
    $null = [Windows.Graphics.Imaging.BitmapPixelFormat, Windows.Graphics, ContentType = WindowsRuntime]
    $null = [Windows.Graphics.Imaging.BitmapAlphaMode, Windows.Graphics, ContentType = WindowsRuntime]

    $available = @([Windows.Media.Ocr.OcrEngine]::AvailableRecognizerLanguages)

    if ($env:PIKNA_OCR_LIST -eq '1') {
        foreach ($l in $available) { Emit 'langs' @($l.LanguageTag, $l.DisplayName) }
        Flush 0
    }

    # "zh" matches zh-Hans-CN and so does "zh-Hans"; "zh-Hant" does not match zh-Hans-CN
    function Same-Language([string]$want, [string]$have) {
        $w = $want.ToLowerInvariant()
        $h = $have.ToLowerInvariant()
        return ($h -eq $w) -or $h.StartsWith($w + '-') -or $w.StartsWith($h + '-')
    }

    $MaxEngines = 3
    $wanted = @()
    if ($env:PIKNA_OCR_LANGS) {
        $wanted = @($env:PIKNA_OCR_LANGS.Split(',') | ForEach-Object { $_.Trim() } | Where-Object { $_ })
    }
    # no language named: the languages of the user's profile, in the order the user keeps them
    $tags = $wanted
    if ($wanted.Count -eq 0) {
        $tags = @()
        try {
            $null = [Windows.System.UserProfile.GlobalizationPreferences, Windows.System.UserProfile, ContentType = WindowsRuntime]
            $tags = @([Windows.System.UserProfile.GlobalizationPreferences]::Languages)
        } catch {
            $tags = @()
        }
    }
    $engines = New-Object System.Collections.ArrayList
    $seen = @{}
    foreach ($tag in $tags) {
        if ($engines.Count -ge $MaxEngines) { break }
        $hit = $available | Where-Object { Same-Language $tag $_.LanguageTag } | Select-Object -First 1
        if (-not $hit) { continue }
        $made = [Windows.Media.Ocr.OcrEngine]::TryCreateFromLanguage($hit)
        if (-not $made) { continue }
        $key = $made.RecognizerLanguage.LanguageTag
        if ($seen.ContainsKey($key)) { continue }
        $seen[$key] = $true
        [void]$engines.Add($made)
    }
    if ($engines.Count -eq 0 -and $wanted.Count -eq 0) {
        $made = [Windows.Media.Ocr.OcrEngine]::TryCreateFromUserProfileLanguages()
        if (-not $made -and $available.Count -gt 0) {
            $made = [Windows.Media.Ocr.OcrEngine]::TryCreateFromLanguage($available[0])
        }
        if ($made) { [void]$engines.Add($made) }
    }
    if ($engines.Count -eq 0) {
        Emit 'error' @('nolang', (($available | ForEach-Object { $_.LanguageTag }) -join ','))
        Flush 1
    }
    foreach ($engine in $engines) {
        Emit 'lang' @($engine.RecognizerLanguage.LanguageTag, $engine.RecognizerLanguage.DisplayName)
    }

    $asTaskGeneric = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
            $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and
            $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1'
        })[0]
    function Await($operation, $resultType) {
        $task = $asTaskGeneric.MakeGenericMethod($resultType).Invoke($null, @($operation))
        [void]$task.Wait(-1)
        return $task.Result
    }

    $paths = @($env:PIKNA_OCR_IMAGES -split "`n" | ForEach-Object { $_.Trim() } | Where-Object { $_ })
    for ($i = 0; $i -lt $paths.Count; $i++) {
        $stream = $null
        $bitmap = $null
        try {
            $file = Await ([Windows.Storage.StorageFile]::GetFileFromPathAsync($paths[$i])) ([Windows.Storage.StorageFile])
            $stream = Await ($file.OpenAsync([Windows.Storage.FileAccessMode]::Read)) ([Windows.Storage.Streams.IRandomAccessStream])
            $decoder = Await ([Windows.Graphics.Imaging.BitmapDecoder]::CreateAsync($stream)) ([Windows.Graphics.Imaging.BitmapDecoder])
            $bitmap = Await ($decoder.GetSoftwareBitmapAsync(
                    [Windows.Graphics.Imaging.BitmapPixelFormat]::Bgra8,
                    [Windows.Graphics.Imaging.BitmapAlphaMode]::Premultiplied)) ([Windows.Graphics.Imaging.SoftwareBitmap])
            for ($pass = 0; $pass -lt $engines.Count; $pass++) {
                $result = Await ($engines[$pass].RecognizeAsync($bitmap)) ([Windows.Media.Ocr.OcrResult])
                foreach ($line in $result.Lines) {
                    $words = @($line.Words)
                    if ($words.Count -eq 0) { continue }
                    $left = [double]::MaxValue; $top = [double]::MaxValue; $right = 0.0; $bottom = 0.0
                    foreach ($word in $words) {
                        $r = $word.BoundingRect
                        if ($r.X -lt $left) { $left = $r.X }
                        if ($r.Y -lt $top) { $top = $r.Y }
                        if (($r.X + $r.Width) -gt $right) { $right = $r.X + $r.Width }
                        if (($r.Y + $r.Height) -gt $bottom) { $bottom = $r.Y + $r.Height }
                    }
                    Emit 'line' @($i,
                        $left.ToString('0.#', $invariant), $top.ToString('0.#', $invariant),
                        ($right - $left).ToString('0.#', $invariant), ($bottom - $top).ToString('0.#', $invariant),
                        $pass, $line.Text)
                    foreach ($word in $words) {
                        $r = $word.BoundingRect
                        Emit 'word' @(
                            $r.X.ToString('0.#', $invariant), $r.Y.ToString('0.#', $invariant),
                            $r.Width.ToString('0.#', $invariant), $r.Height.ToString('0.#', $invariant),
                            $word.Text)
                    }
                }
            }
        } finally {
            if ($bitmap) { $bitmap.Dispose() }
            if ($stream) { $stream.Dispose() }
        }
    }
    Flush 0
} catch {
    Emit 'error' @('other', $_.Exception.Message)
    Flush 1
}
