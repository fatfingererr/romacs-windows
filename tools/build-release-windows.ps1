# Build the Windows release programs that tools/package-release-windows packs.  doc/windows-build.org says what it needs.
#
#   powershell -ExecutionPolicy Bypass -File tools\build-release-windows.ps1 [-Drive R:] [-Jobs N] [-Cargo "ARG ..."]
#
# It is Cargo's own release build of romacs-vm-gui and romacs-mcp, with what Windows needs round it:
# - FreeType 2, which Windows does not bring, made from the freetype-sys package's own sources with /MT, once for each
#   version of it and recipe, into target\windows-freetype-VERSION-RECIPE, and found there by pkg-config;
# - the hybrid C runtime, which .cargo/config.toml sets for every Windows build: Microsoft's compiler runtime linked in
#   (+crt-static; FreeType's /MT and Cargo's own C parts follow it), the Universal CRT Windows's own (ucrt.lib); so nothing
#   may replace that file's flags (RUSTFLAGS, CARGO_ENCODED_RUSTFLAGS), and this script's own are joined to them (--config);
# - neutral paths: the checkout is the drive DRIVE while it builds, and rustc names Cargo's and its own folders `cargo' and
#   `rust', so that no program names the folder of who built it;
# - MSYS2 last on PATH, for jemalloc's configure; its link.exe must not come before Microsoft's.
# It installs nothing, and changes nothing outside target but the drive, which it takes away again. Run it with -File: it
# changes its own process's environment.
param([string]$Drive='R:',[int]$Jobs=1,[string]$Msys='C:\msys64',[string]$Cargo)
$ErrorActionPreference='Stop'; $repo=(Resolve-Path "$PSScriptRoot\..").Path; $triple='x86_64-pc-windows-msvc'

function Import-Msvc {
  $where="${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
  if (-not (Test-Path $where)) { throw 'Visual Studio Build Tools with C++ are needed: no vswhere.exe' }
  $root=& $where -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
  if (-not $root) { throw 'the Build Tools have no C++ tools for x64' }
  cmd /c "`"$root\VC\Auxiliary\Build\vcvars64.bat`" >nul 2>nul && set" | % { if ($_ -match '^([^=]+)=(.*)$') { Set-Item "env:$($Matches[1])" $Matches[2] } }
}

function Find-Dumpbin {
  # MSVC's dumpbin, which reads the program's machine code with the PDB beside it.
  $where="${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
  $root=& $where -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
  $tool=Get-ChildItem "$root\VC\Tools\MSVC\*\bin\Hostx64\x64\dumpbin.exe" -EA SilentlyContinue | Sort-Object FullName | Select-Object -Last 1
  if (-not $tool) { throw 'no dumpbin.exe in the Build Tools: the dispatch of the program cannot be read' }
  $tool.FullName
}

function Build-FreeType {
  # The C++ tools' environment for this step alone: Cargo's C parts find their compiler by themselves, as when the release was built.
  $before=@{}; Get-ChildItem env: | % { $before[$_.Name]=$_.Value }; Import-Msvc; cmd /c 'cl.exe 2>&1' | Select-Object -First 1
  $meta=cargo metadata --format-version 1 --locked --offline --filter-platform $triple | Out-String | ConvertFrom-Json
  $package=$meta.packages | ? { $_.name -eq 'freetype-sys' } | Select-Object -First 1; $from=Split-Path $package.manifest_path
  New-Item -ItemType Directory -Force "$freetype\obj","$freetype\lib\pkgconfig","$freetype\include" | Out-Null
  Copy-Item -Recurse -Force "$from\freetype2\include\*" "$freetype\include\"
  # The files the package's own build script compiles.
  $list=[regex]::Match((Get-Content "$from\build.rs" -Raw),'"freetype2/src",\s*&\[(.*?)\]','Singleline').Groups[1].Value
  $files=[regex]::Matches($list,'"([a-z0-9]+/[a-z0-9]+)"') | % { $_.Groups[1].Value }; if ($files.Count -lt 30) { throw "freetype-sys's list of files was not understood" }
  foreach ($file in $files) {
    & cl.exe /nologo /c /O2 /MT /W0 /DFT2_BUILD_LIBRARY "/I$from\freetype2\include" "$from\freetype2\src\$file.c" "/Fo$freetype\obj\$(Split-Path $file -Leaf).obj" | Out-Null
    if ($LASTEXITCODE) { throw "cl failed on $file" } }
  & lib.exe /nologo "/OUT:$freetype\lib\freetype.lib" "$freetype\obj\*.obj"; if ($LASTEXITCODE) { throw 'lib failed' }
  Remove-Item -Recurse -Force "$freetype\obj"
  Get-ChildItem env: | ? { -not $before.ContainsKey($_.Name) } | % { Remove-Item "env:$($_.Name)" }; $before.GetEnumerator() | % { Set-Item "env:$($_.Key)" $_.Value }
  # 26.1.20 is libtool's number of FreeType 2.13.2, which the package's build script asks for.
  [IO.File]::WriteAllText("$freetype\lib\pkgconfig\freetype2.pc","prefix=`${pcfiledir}/../..`nName: FreeType 2`nDescription: made by tools/build-release-windows.ps1`nVersion: 26.1.20`nLibs: -L`${prefix}/lib -lfreetype`nCflags: -I`${prefix}/include`n")
}

# FreeType's folder is named for what it is made of: freetype-sys's version and checksum in Cargo.lock, and Build-FreeType's own
# text. A changed package or recipe makes a new library; an old one is never taken for it.
$lock=[regex]::Match((Get-Content "$repo\Cargo.lock" -Raw),'name = "freetype-sys"\r?\nversion = "([^"]+)"\r?\nsource = "[^"]*"\r?\nchecksum = "([0-9a-f]{64})"')
if (-not $lock.Success) { throw 'Cargo.lock names no freetype-sys of a registry' }
$recipe=[Security.Cryptography.SHA256]::Create().ComputeHash([Text.Encoding]::UTF8.GetBytes("$($lock.Groups[1].Value) $($lock.Groups[2].Value)`n$(${function:Build-FreeType})"))
$freetype="$repo\target\windows-freetype-$($lock.Groups[1].Value)-$(([BitConverter]::ToString($recipe) -replace '-','').Substring(0,12).ToLower())"

foreach ($tool in 'cargo','rustc') { if (-not (Get-Command $tool -EA SilentlyContinue)) { throw "$tool is not on PATH" } }
foreach ($tool in "$Msys\usr\bin\sh.exe","$Msys\ucrt64\bin\mingw32-make.exe","$Msys\ucrt64\bin\pkg-config.exe") { if (-not (Test-Path $tool)) { throw "$tool is needed (doc/windows-build.org)" } }
Push-Location $repo; $mapped=$false
try {
  if (-not (Test-Path "$freetype\lib\freetype.lib") -or -not (Test-Path "$freetype\lib\pkgconfig\freetype2.pc")) { Build-FreeType }
  $env:Path=((($env:Path -split ';' | ? { $_ -and $_ -notmatch 'msys64|\\Git\\(usr\\bin|mingw64|bin)' })+"$Msys\ucrt64\bin","$Msys\usr\bin") | Select-Object -Unique) -join ';'
  # A VCINSTALLDIR left set (an old Visual Studio's, kept in the user's environment) makes rustc and cc take link.exe and
  # cl.exe from PATH, where MSYS2's coreutils link comes: without it they ask vswhere for the Build Tools.
  $env:VCINSTALLDIR=$null
  $env:PKG_CONFIG="$Msys\ucrt64\bin\pkg-config.exe"; $env:PKG_CONFIG_PATH=$null; $env:PKG_CONFIG_LIBDIR="$freetype\lib\pkgconfig"; $env:JEMALLOC_OVERRIDE=$null; $env:CARGO_INCREMENTAL='0'
  # Line tables in the PDB (not in the program): every function named, as the dispatch reading needs; the code is the same.
  $env:CARGO_PROFILE_RELEASE_DEBUG='line-tables-only'
  if (& $env:PKG_CONFIG --modversion freetype2) { } else { throw 'pkg-config does not find the FreeType just made' }
  $home_=if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$env:USERPROFILE\.cargo" }; $rust=(& rustc --print sysroot).Trim()
  # target.TRIPLE.rustflags, which Cargo joins to .cargo/config.toml's; each flag a TOML string, so a path may have spaces.
  $flags=@("--remap-path-prefix=$home_=cargo","--remap-path-prefix=$rust=rust","--remap-path-prefix=$repo=romacs","--remap-path-prefix=$Drive\=romacs\")
  $config="$repo\target\build-release-windows.toml"; New-Item -ItemType Directory -Force (Split-Path $config) | Out-Null
  $toml=($flags | % { '"' + $_.Replace('\','\\').Replace('"','\"').Replace([string][char]127,'\u007F') + '"' }) -join ', '
  [IO.File]::WriteAllText($config, "[target.$triple]`nrustflags = [$toml]`n")
  $env:RUSTFLAGS=$null; $env:CARGO_ENCODED_RUSTFLAGS=$null; $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS=$null
  if (Test-Path "$Drive\") { throw "$Drive is taken: name another with -Drive" }
  subst $Drive $repo; if ($LASTEXITCODE) { throw "subst $Drive failed" }; $mapped=$true
  Set-Location "$Drive\"; $env:PKG_CONFIG_LIBDIR="$Drive\target\$(Split-Path $freetype -Leaf)\lib\pkgconfig"; $env:CARGO_TARGET_DIR="$Drive\target"
  $words=if ($Cargo) { $Cargo -split ' ' } else { 'build','--release','--locked','--jobs',"$Jobs",'--target',$triple,'-p','romacs-vm-gui','-p','romacs-mcp','--bins' }
  # A +TOOLCHAIN word must stay first.
  $first=@($words | Select-Object -First 1 | ? { $_ -like '+*' }); $words=@($words | Select-Object -Skip $first.Count)
  # The tree built: read before and after, so a checkout that changed meanwhile gets no stamp.
  $built=(git rev-parse 'HEAD^{tree}') + $(if (git status --porcelain) { ' with changes' } else { '' })
  & cargo @first --config $config @words; $code=$LASTEXITCODE
  if (-not $code -and -not $Cargo) {
    # The engine's dispatch, read from the program just built (crates/romacs-vm/src/threaded/dispatch_windows_tests.rs):
    # its kept frames metered by ticks and within the room above the native floor. Only a release that passes gets
    # dispatch-verified.txt: its program's SHA-256 first, the tree built, each program's SHA-256 (`program NAME HEX`), then
    # the reading's report; tools/package-release-windows packages no other.
    $exe="$Drive\target\$triple\release\romacs-vm-gui.exe"; $stamp="$Drive\target\$triple\release\dispatch-verified.txt"
    Remove-Item -Force $stamp -EA SilentlyContinue; $env:ROMACS_DUMPBIN=Find-Dumpbin; $env:ROMACS_DISPATCH_BINARY=$exe
    $hash=(Get-FileHash $exe -Algorithm SHA256).Hash.ToLower(); $tree=(git rev-parse 'HEAD^{tree}') + $(if (git status --porcelain) { ' with changes' } else { '' })
    # The reading's own build is a test build of the engine (its layout checked against the program read), under cmd so
    # that cargo's progress on stderr is not taken for PowerShell's errors.
    $test="cargo $($first -join ' ') --config `"$config`" test --locked --jobs $Jobs --target $triple -p romacs-vm --lib threaded::dispatch_tests::windows::every_windows_dispatch_is_bounded -- --exact --ignored --nocapture 2>&1"
    $said=cmd /c $test | Out-String; $code=$LASTEXITCODE; $said
    $programs=('romacs-agent-host.exe','romacs-mcp.exe','romacs-vm-gui.exe' | % { "program $_ " + (Get-FileHash "$Drive\target\$triple\release\$_" -Algorithm SHA256).Hash.ToLower() }) -join "`n"
    if ($tree -ne $built) { if (-not $code) { $code=1 }; "the checkout changed while it built ($built, now $tree): no stamp written, so no package" }
    elseif (-not $code -and $said -match 'test result: ok\. 1 passed' -and $hash -eq (Get-FileHash $exe -Algorithm SHA256).Hash.ToLower()) { [IO.File]::WriteAllText($stamp, "sha256 $hash`ntree $tree`n$programs`n$said") }
    else { if (-not $code) { $code=1 }; 'the dispatch reading failed or did not run: no stamp written, so no package' }
  }
} finally { Set-Location $env:SystemDrive\; if ($mapped) { subst $Drive /d }; Pop-Location }
if (-not $code -and $words[0] -eq 'build' -and -not $Cargo) { "programs: target\$triple\release, their dispatch verified; next: python tools/package-release-windows --check target/$triple/release, then NAME target/$triple/release OUT" }
exit $code
