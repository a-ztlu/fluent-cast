<#
.SYNOPSIS
Compiles GPUI 0.3.0 D3D11 HLSL shaders into `.cso` bytecode using Windows's
built-in `d3dcompiler_47.dll`, allowing `--release` builds without installing
the Windows SDK (`fxc.exe`).

.EXAMPLE
pwsh -NoProfile -File .\scripts\compile-d3d11-shaders.ps1
#>
param(
    [string]$HlslPath = "",
    [string]$OutDir = ""
)

$ErrorActionPreference = "Stop"

$RepoRoot = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $OutDir = Join-Path $RepoRoot ".shaders\d3d11"
}

if ([string]::IsNullOrWhiteSpace($HlslPath)) {
    $CargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE ".cargo" }
    $RegistrySrc = Join-Path $CargoHome "registry\src"
    $Found = Get-ChildItem -Path $RegistrySrc -Filter "gpui_renderer_d3d11-0.3.0" -Directory -Recurse -ErrorAction SilentlyContinue |
        Select-Object -First 1
    if (-not $Found) {
        throw "Could not find gpui_renderer_d3d11-0.3.0 under $RegistrySrc. Run 'cargo fetch' first or pass -HlslPath."
    }
    $HlslPath = Join-Path $Found.FullName "src\shaders.hlsl"
}

if (-not (Test-Path $HlslPath)) {
    throw "HLSL source not found: $HlslPath"
}

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

$Source = @"
using System;
using System.IO;
using System.Runtime.InteropServices;

public static class D3D11ShaderCompiler
{
    private const uint D3DCOMPILE_OPTIMIZATION_LEVEL3 = 1u << 15; // 0x8000, matches fxc.exe /O3
    private static readonly IntPtr D3D_COMPILE_STANDARD_FILE_INCLUDE = new IntPtr(1);

    [DllImport("d3dcompiler_47.dll", CallingConvention = CallingConvention.StdCall, CharSet = CharSet.Unicode)]
    private static extern int D3DCompileFromFile(
        string pFileName,
        IntPtr pDefines,
        IntPtr pInclude,
        [MarshalAs(UnmanagedType.LPStr)] string pEntrypoint,
        [MarshalAs(UnmanagedType.LPStr)] string pTarget,
        uint Flags1,
        uint Flags2,
        out IntPtr ppCode,
        out IntPtr ppErrorMsgs);

    [UnmanagedFunctionPointer(CallingConvention.StdCall)]
    private delegate uint ReleaseDelegate(IntPtr self);

    [UnmanagedFunctionPointer(CallingConvention.StdCall)]
    private delegate IntPtr GetBufferPointerDelegate(IntPtr self);

    [UnmanagedFunctionPointer(CallingConvention.StdCall)]
    private delegate UIntPtr GetBufferSizeDelegate(IntPtr self);

    private static byte[] ReadAndReleaseBlob(IntPtr blob)
    {
        if (blob == IntPtr.Zero) return null;
        try
        {
            IntPtr vtbl = Marshal.ReadIntPtr(blob);
            IntPtr getPtrAddr = Marshal.ReadIntPtr(vtbl, 3 * IntPtr.Size);
            IntPtr getSizeAddr = Marshal.ReadIntPtr(vtbl, 4 * IntPtr.Size);
            var getPtr = Marshal.GetDelegateForFunctionPointer<GetBufferPointerDelegate>(getPtrAddr);
            var getSize = Marshal.GetDelegateForFunctionPointer<GetBufferSizeDelegate>(getSizeAddr);
            IntPtr dataPtr = getPtr(blob);
            ulong length = getSize(blob).ToUInt64();
            byte[] bytes = new byte[length];
            if (length > 0)
            {
                Marshal.Copy(dataPtr, bytes, 0, (int)length);
            }
            return bytes;
        }
        finally
        {
            IntPtr vtbl = Marshal.ReadIntPtr(blob);
            IntPtr releaseAddr = Marshal.ReadIntPtr(vtbl, 2 * IntPtr.Size);
            var release = Marshal.GetDelegateForFunctionPointer<ReleaseDelegate>(releaseAddr);
            release(blob);
        }
    }

    public static int CompileToFile(string hlslPath, string entryPoint, string targetProfile, string outputPath)
    {
        IntPtr codeBlob;
        IntPtr errorBlob;
        int hr = D3DCompileFromFile(
            hlslPath,
            IntPtr.Zero,
            D3D_COMPILE_STANDARD_FILE_INCLUDE,
            entryPoint,
            targetProfile,
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            out codeBlob,
            out errorBlob);

        byte[] errBytes = ReadAndReleaseBlob(errorBlob);
        if (errBytes != null && errBytes.Length > 0)
        {
            string msg = System.Text.Encoding.UTF8.GetString(errBytes).Trim();
            if (!string.IsNullOrEmpty(msg))
            {
                Console.Error.WriteLine($"[{entryPoint}] {msg}");
            }
        }

        byte[] codeBytes = ReadAndReleaseBlob(codeBlob);
        if (hr < 0)
        {
            throw new InvalidOperationException($"D3DCompileFromFile failed for {entryPoint} ({targetProfile}): HRESULT 0x{hr:X8}");
        }
        if (codeBytes == null || codeBytes.Length < 4 ||
            codeBytes[0] != (byte)'D' || codeBytes[1] != (byte)'X' ||
            codeBytes[2] != (byte)'B' || codeBytes[3] != (byte)'C')
        {
            throw new InvalidOperationException($"Compiled output for {entryPoint} is missing DXBC header.");
        }

        File.WriteAllBytes(outputPath, codeBytes);
        return codeBytes.Length;
    }
}
"@

Add-Type -TypeDefinition $Source

$Modules = @(
    "quad",
    "opaque_quad",
    "shadow",
    "path_tile",
    "underline",
    "monochrome_sprite",
    "subpixel_sprite",
    "polychrome_sprite"
)

$Stages = @(
    @{ Entry = "vertex"; Suffix = "vs"; Profile = "vs_4_1" },
    @{ Entry = "fragment"; Suffix = "ps"; Profile = "ps_4_1" }
)

Write-Host "Compiling GPUI D3D11 shaders from $HlslPath -> $OutDir"
$Count = 0
foreach ($mod in $Modules) {
    foreach ($stage in $Stages) {
        $entryPoint = "${mod}_$($stage.Entry)"
        $outFile = Join-Path $OutDir "${mod}_$($stage.Suffix).cso"
        $len = [D3D11ShaderCompiler]::CompileToFile($HlslPath, $entryPoint, $stage.Profile, $outFile)
        Write-Host ("  OK  {0,-28} ({1}, {2,6} bytes)" -f (Split-Path -Leaf $outFile), $stage.Profile, $len)
        $Count++
    }
}
Write-Host "Compiled $Count shader objects successfully."
