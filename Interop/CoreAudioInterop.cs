using System.Runtime.InteropServices;

namespace NovaBar.Interop;

public sealed class AudioDeviceInfo
{
    public string Id { get; init; } = string.Empty;
    public string Name { get; init; } = string.Empty;
    public bool IsDefault { get; init; }
    public bool IsInput { get; init; }
}

/// <summary>
/// Zero-dependency CoreAudio COM wrapper for Windows master volume, mute,
/// audio output/input device enumeration, and instant default device switching via IPolicyConfig.
/// </summary>
internal static class CoreAudioInterop
{
    private const int EDataFlowRender = 0;
    private const int EDataFlowCapture = 1;
    private const int ERoleConsole = 0;
    private const int ERoleMultimedia = 1;
    private const int ERoleCommunications = 2;
    private const int DEVICE_STATE_ACTIVE = 0x00000001;
    private const uint CLSCTX_ALL = 23;
    private const uint STGM_READ = 0;

    private static readonly object SyncLock = new();
    private static IAudioEndpointVolume? _cachedEndpoint;

    [StructLayout(LayoutKind.Sequential)]
    private struct PROPERTYKEY
    {
        public Guid fmtid;
        public uint pid;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct PROPVARIANT
    {
        public ushort vt;
        public ushort wReserved1;
        public ushort wReserved2;
        public ushort wReserved3;
        public IntPtr p;
        public IntPtr p2;
    }

    private static readonly PROPERTYKEY PKEY_Device_FriendlyName = new()
    {
        fmtid = new Guid("A45C254E-DF1C-4EFD-8020-67D146A850E0"),
        pid = 14
    };

    [DllImport("ole32.dll")]
    private static extern int PropVariantClear(ref PROPVARIANT pvar);

    [ComImport]
    [Guid("BCDE0395-E52F-467C-8E3D-C4579291692E")]
    private class MMDeviceEnumeratorComObject { }

    [ComImport]
    [Guid("870af99c-171d-4f9e-af0d-e63df40c2bc9")]
    private class PolicyConfigClientComObject { }

    [Guid("A95664D2-9614-4F35-A746-DE8DB63617E6")]
    [InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IMMDeviceEnumerator
    {
        int EnumAudioEndpoints(int dataFlow, int dwStateMask, out IMMDeviceCollection ppDevices);
        int GetDefaultAudioEndpoint(int dataFlow, int role, out IMMDevice ppEndpoint);
    }

    [Guid("0BD7A1BE-7A1A-44DB-8397-CC5392387B5E")]
    [InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IMMDeviceCollection
    {
        int GetCount(out uint pcDevices);
        int Item(uint nDevice, out IMMDevice ppDevice);
    }

    [Guid("D666063F-1587-4E43-81F1-B948E807363F")]
    [InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IMMDevice
    {
        int Activate(ref Guid iid, uint dwClsCtx, IntPtr pActivationParams, [MarshalAs(UnmanagedType.IUnknown)] out object ppInterface);
        int OpenPropertyStore(uint stgmAccess, out IPropertyStore ppProperties);
        int GetId([MarshalAs(UnmanagedType.LPWStr)] out string ppstrId);
        int GetState(out uint pdwState);
    }

    [Guid("886d8eeb-8cf2-4446-8d02-cdba1dbdcf99")]
    [InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IPropertyStore
    {
        int GetCount(out uint cProps);
        int GetAt(uint iProp, out PROPERTYKEY pkey);
        int GetValue(ref PROPERTYKEY key, out PROPVARIANT pv);
    }

    [Guid("5CDF2C82-841E-4546-9722-0CF74078229A")]
    [InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IAudioEndpointVolume
    {
        int RegisterControlChangeNotify(IntPtr pNotify);
        int UnregisterControlChangeNotify(IntPtr pNotify);
        int GetChannelCount(out uint pnChannelCount);
        int SetMasterVolumeLevel(float fLevelDB, ref Guid pguidEventContext);
        int SetMasterVolumeLevelScalar(float fLevel, ref Guid pguidEventContext);
        int GetMasterVolumeLevel(out float pfLevelDB);
        int GetMasterVolumeLevelScalar(out float pfLevel);
        int SetChannelVolumeLevel(uint nChannel, float fLevelDB, ref Guid pguidEventContext);
        int SetChannelVolumeLevelScalar(uint nChannel, float fLevel, ref Guid pguidEventContext);
        int GetChannelVolumeLevel(uint nChannel, out float pfLevelDB);
        int GetChannelVolumeLevelScalar(uint nChannel, out float pfLevel);
        int SetMute([MarshalAs(UnmanagedType.Bool)] bool bMute, ref Guid pguidEventContext);
        int GetMute([MarshalAs(UnmanagedType.Bool)] out bool pbMute);
    }

    [Guid("f8679f50-850a-41cf-9c72-430f290290c8")]
    [InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IPolicyConfig
    {
        int GetMixFormat(string pszDeviceName, IntPtr ppFormat);
        int GetDeviceFormat(string pszDeviceName, int bDefault, IntPtr ppFormat);
        int ResetDeviceFormat(string pszDeviceName);
        int SetDeviceFormat(string pszDeviceName, IntPtr pEndpointFormat, IntPtr mixFormat);
        int GetProcessingPeriod(string pszDeviceName, int bDefault, IntPtr pmftDefaultPeriod, IntPtr pmftMinimumPeriod);
        int SetProcessingPeriod(string pszDeviceName, IntPtr pmftPeriod);
        int GetShareMode(string pszDeviceName, IntPtr pMode);
        int SetShareMode(string pszDeviceName, IntPtr mode);
        int GetPropertyValue(string pszDeviceName, int bFxStore, IntPtr key, IntPtr pv);
        int SetPropertyValue(string pszDeviceName, int bFxStore, IntPtr key, IntPtr pv);
        int SetDefaultEndpoint([MarshalAs(UnmanagedType.LPWStr)] string wszDeviceId, int eRole);
        int SetEndpointVisibility([MarshalAs(UnmanagedType.LPWStr)] string wszDeviceId, int bVisible);
    }

    private static IAudioEndpointVolume? EnsureEndpoint()
    {
        if (_cachedEndpoint != null) return _cachedEndpoint;

        IMMDeviceEnumerator? enumerator = null;
        IMMDevice? device = null;
        try
        {
            enumerator = (IMMDeviceEnumerator)new MMDeviceEnumeratorComObject();
            int hr = enumerator.GetDefaultAudioEndpoint(EDataFlowRender, ERoleMultimedia, out device);
            if (hr != 0 || device == null) return null;

            var iid = typeof(IAudioEndpointVolume).GUID;
            hr = device.Activate(ref iid, CLSCTX_ALL, IntPtr.Zero, out object obj);
            if (hr != 0 || obj == null) return null;
            _cachedEndpoint = (IAudioEndpointVolume)obj;
            return _cachedEndpoint;
        }
        catch
        {
            return null;
        }
        finally
        {
            if (device != null) Marshal.ReleaseComObject(device);
            if (enumerator != null) Marshal.ReleaseComObject(enumerator);
        }
    }

    private static void InvalidateCache()
    {
        if (_cachedEndpoint != null)
        {
            try { Marshal.ReleaseComObject(_cachedEndpoint); } catch { }
            _cachedEndpoint = null;
        }
    }

    public static (int Percent, bool IsMuted) GetMasterVolume()
    {
        lock (SyncLock)
        {
            for (int attempt = 0; attempt < 2; attempt++)
            {
                var ep = EnsureEndpoint();
                if (ep == null) return (0, false);
                try
                {
                    if (ep.GetMasterVolumeLevelScalar(out float level) == 0 &&
                        ep.GetMute(out bool muted) == 0)
                    {
                        return ((int)Math.Round(Math.Clamp(level, 0f, 1f) * 100f), muted);
                    }
                    InvalidateCache();
                }
                catch
                {
                    InvalidateCache();
                }
            }
            return (0, false);
        }
    }

    public static void SetMasterVolume(int percent)
    {
        lock (SyncLock)
        {
            var ep = EnsureEndpoint();
            if (ep == null) return;
            try
            {
                Guid ctx = Guid.Empty;
                float scalar = Math.Clamp(percent / 100f, 0f, 1f);
                ep.SetMasterVolumeLevelScalar(scalar, ref ctx);
                if (percent > 0) ep.SetMute(false, ref ctx);
            }
            catch
            {
                InvalidateCache();
            }
        }
    }

    public static void ToggleMute()
    {
        lock (SyncLock)
        {
            var ep = EnsureEndpoint();
            if (ep == null) return;
            try
            {
                Guid ctx = Guid.Empty;
                ep.GetMute(out bool muted);
                ep.SetMute(!muted, ref ctx);
            }
            catch
            {
                InvalidateCache();
            }
        }
    }

    public static List<AudioDeviceInfo> GetAudioDevices(bool inputDevices)
    {
        var list = new List<AudioDeviceInfo>();
        int dataFlow = inputDevices ? EDataFlowCapture : EDataFlowRender;

        IMMDeviceEnumerator? enumerator = null;
        IMMDevice? defaultDevice = null;
        IMMDeviceCollection? collection = null;
        try
        {
            enumerator = (IMMDeviceEnumerator)new MMDeviceEnumeratorComObject();
            string defaultId = string.Empty;
            if (enumerator.GetDefaultAudioEndpoint(dataFlow, ERoleMultimedia, out defaultDevice) == 0 && defaultDevice != null)
            {
                defaultDevice.GetId(out defaultId);
            }

            if (enumerator.EnumAudioEndpoints(dataFlow, DEVICE_STATE_ACTIVE, out collection) != 0 || collection == null)
                return list;

            collection.GetCount(out uint count);
            for (uint i = 0; i < count; i++)
            {
                if (collection.Item(i, out var dev) != 0 || dev == null) continue;
                try
                {
                    dev.GetId(out string id);
                    string name = ReadFriendlyName(dev);
                    if (string.IsNullOrWhiteSpace(name)) name = inputDevices ? $"Mikrofon {i + 1}" : $"Ses Aygıtı {i + 1}";

                    list.Add(new AudioDeviceInfo
                    {
                        Id = id,
                        Name = name,
                        IsDefault = !string.IsNullOrEmpty(defaultId) && id.Equals(defaultId, StringComparison.OrdinalIgnoreCase),
                        IsInput = inputDevices
                    });
                }
                finally
                {
                    Marshal.ReleaseComObject(dev);
                }
            }
        }
        catch { }
        finally
        {
            if (collection != null) Marshal.ReleaseComObject(collection);
            if (defaultDevice != null) Marshal.ReleaseComObject(defaultDevice);
            if (enumerator != null) Marshal.ReleaseComObject(enumerator);
        }

        return list;
    }

    public static bool SetDefaultAudioDevice(string deviceId)
    {
        if (string.IsNullOrWhiteSpace(deviceId)) return false;
        IPolicyConfig? policy = null;
        try
        {
            policy = (IPolicyConfig)new PolicyConfigClientComObject();
            policy.SetDefaultEndpoint(deviceId, ERoleConsole);
            policy.SetDefaultEndpoint(deviceId, ERoleMultimedia);
            policy.SetDefaultEndpoint(deviceId, ERoleCommunications);

            // Reset cached volume endpoint so next read reflects newly selected output device immediately
            lock (SyncLock)
            {
                InvalidateCache();
            }
            return true;
        }
        catch
        {
            return false;
        }
        finally
        {
            if (policy != null) Marshal.ReleaseComObject(policy);
        }
    }

    private static string ReadFriendlyName(IMMDevice dev)
    {
        IPropertyStore? store = null;
        try
        {
            if (dev.OpenPropertyStore(STGM_READ, out store) != 0 || store == null) return string.Empty;
            var key = PKEY_Device_FriendlyName;
            if (store.GetValue(ref key, out var pv) == 0)
            {
                try
                {
                    // VT_LPWSTR = 31
                    if (pv.vt == 31 && pv.p != IntPtr.Zero)
                    {
                        return Marshal.PtrToStringUni(pv.p) ?? string.Empty;
                    }
                }
                finally
                {
                    PropVariantClear(ref pv);
                }
            }
        }
        catch { }
        finally
        {
            if (store != null) Marshal.ReleaseComObject(store);
        }
        return string.Empty;
    }

    public static void Release()
    {
        lock (SyncLock)
        {
            InvalidateCache();
        }
    }
}
