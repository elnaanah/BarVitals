using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Drawing.Text;
using System.Globalization;
using System.IO;
using System.Net.NetworkInformation;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Windows.Forms;
using Microsoft.Win32;

sealed class BarVitals : Form
{
    delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);

    // User32 / GDI32 / Shell32 / Kernel32 / IPHelper
    [DllImport("user32.dll")] static extern bool SetProcessDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindow(string cls, string title);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern uint RegisterWindowMessage(string lpString);
    [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr parent, EnumWindowsProc lpEnumFunc, IntPtr lParam);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr hWnd, StringBuilder sb, int maxCount);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hWnd, out RECT r);
    [DllImport("user32.dll")] static extern uint GetDpiForWindow(IntPtr hWnd);
    [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr hWnd, IntPtr insertAfter, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")] static extern bool IsWindow(IntPtr hWnd);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] static extern bool IsIconic(IntPtr hWnd);
    [DllImport("user32.dll")] static extern IntPtr GetWindow(IntPtr hWnd, uint uCmd);
    [DllImport("user32.dll", EntryPoint = "SetWindowLongPtr")] static extern IntPtr SetWindowLongPtr64(IntPtr hWnd, int nIndex, IntPtr dwNewLong);
    [DllImport("user32.dll", EntryPoint = "GetWindowLongPtr")] static extern IntPtr GetWindowLongPtr64(IntPtr hWnd, int nIndex);
    [DllImport("user32.dll", EntryPoint = "SetWindowLong")] static extern IntPtr SetWindowLong32(IntPtr hWnd, int nIndex, IntPtr dwNewLong);
    [DllImport("user32.dll", EntryPoint = "GetWindowLong")] static extern IntPtr GetWindowLong32(IntPtr hWnd, int nIndex);
    [DllImport("user32.dll", SetLastError = true)] static extern bool UpdateLayeredWindow(
        IntPtr hwnd, IntPtr hdcDst, ref POINT pptDst, ref SIZE psize,
        IntPtr hdcSrc, ref POINT pptSrc, int crKey, ref BLENDFUNCTION pblend, uint dwFlags);
    [DllImport("user32.dll")] static extern IntPtr GetDC(IntPtr hWnd);
    [DllImport("user32.dll")] static extern int ReleaseDC(IntPtr hWnd, IntPtr hDC);
    [DllImport("gdi32.dll")] static extern IntPtr CreateCompatibleDC(IntPtr hDC);
    [DllImport("gdi32.dll")] static extern bool DeleteDC(IntPtr hDC);
    [DllImport("gdi32.dll")] static extern IntPtr SelectObject(IntPtr hDC, IntPtr hObject);
    [DllImport("gdi32.dll")] static extern bool DeleteObject(IntPtr hObject);
    [DllImport("gdi32.dll")] static extern IntPtr CreateDIBSection(
        IntPtr hdc, ref BITMAPINFO pbmi, uint iUsage, out IntPtr ppvBits, IntPtr hSection, uint dwOffset);
    [DllImport("shell32.dll")] static extern int SHQueryUserNotificationState(out int pquns);
    [DllImport("iphlpapi.dll")] static extern uint GetIfEntry2(ref MIB_IF_ROW2 row);
    [DllImport("kernel32.dll")] static extern bool GetSystemTimes(out long idle, out long kernel, out long user);
    [DllImport("kernel32.dll")] static extern bool GlobalMemoryStatusEx(ref MEMORYSTATUSEX status);
    [DllImport("kernel32.dll")] static extern ulong GetTickCount64();
    [DllImport("kernel32.dll")] static extern IntPtr GetCurrentProcess();
    [DllImport("kernel32.dll")] static extern bool SetProcessWorkingSetSize(IntPtr hProcess, IntPtr minSize, IntPtr maxSize);
    [DllImport("kernel32.dll")] static extern bool SetProcessInformation(
        IntPtr hProcess, int processInformationClass, ref PROCESS_POWER_THROTTLING_STATE info, int infoSize);

    // Native PDH (CPU / ACPI Thermal Zone — zero admin, zero kernel drivers)
    [DllImport("pdh.dll", CharSet = CharSet.Unicode)]
    static extern uint PdhOpenQuery(string szDataSource, IntPtr dwUserData, out IntPtr phQuery);
    [DllImport("pdh.dll", CharSet = CharSet.Unicode)]
    static extern uint PdhAddEnglishCounter(IntPtr hQuery, string szFullCounterPath, IntPtr dwUserData, out IntPtr phCounter);
    [DllImport("pdh.dll", CharSet = CharSet.Unicode)]
    static extern uint PdhExpandWildCardPathW(string szDataSource, string szWildCardPath, char[] mszExpandedPathList, ref uint pcchPathListLength, uint dwFlags);
    [DllImport("pdh.dll")]
    static extern uint PdhCollectQueryData(IntPtr hQuery);
    [DllImport("pdh.dll")]
    static extern uint PdhGetFormattedCounterValue(IntPtr hCounter, uint dwFormat, out uint lpdwType, out PDH_FMT_COUNTERVALUE pValue);
    [DllImport("pdh.dll")]
    static extern uint PdhCloseQuery(IntPtr hQuery);

    // Native WDDM D3DKMT (GPU Temperature — same official kernel API as Task Manager, zero NVML/NVAPI dependency)
    [DllImport("gdi32.dll")] static extern int D3DKMTEnumAdapters2(ref D3DKMT_ENUMADAPTERS2 arg);
    [DllImport("gdi32.dll")] static extern int D3DKMTOpenAdapterFromLuid(ref D3DKMT_OPENADAPTERFROMLUID arg);
    [DllImport("gdi32.dll")] static extern int D3DKMTQueryAdapterInfo(ref D3DKMT_QUERYADAPTERINFO arg);
    [DllImport("gdi32.dll")] static extern int D3DKMTCloseAdapter(ref D3DKMT_CLOSEADAPTER arg);

    // Native CfgMgr32 (PCI D0/D3 power state check — pure kernel memory read so we NEVER wake a sleeping dGPU)
    [DllImport("cfgmgr32.dll", CharSet = CharSet.Unicode)]
    static extern uint CM_Get_Device_ID_List_SizeW(out uint pulLen, string pszFilter, uint ulFlags);
    [DllImport("cfgmgr32.dll", CharSet = CharSet.Unicode)]
    static extern uint CM_Get_Device_ID_ListW(string pszFilter, char[] Buffer, uint BufferLen, uint ulFlags);
    [DllImport("cfgmgr32.dll", CharSet = CharSet.Unicode)]
    static extern uint CM_Locate_DevNodeW(out uint pdnDevInst, string pDeviceID, uint ulFlags);
    [DllImport("cfgmgr32.dll", CharSet = CharSet.Unicode)]
    static extern uint CM_Get_DevNode_PropertyW(
        uint dnDevInst, ref DEVPROPKEY PropertyKey, out uint PropertyType,
        byte[] PropertyBuffer, ref uint PropertyBufferSize, uint ulFlags);

    [StructLayout(LayoutKind.Sequential)] struct RECT { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] struct POINT { public int X, Y; public POINT(int x, int y) { X = x; Y = y; } }
    [StructLayout(LayoutKind.Sequential)] struct SIZE { public int CX, CY; public SIZE(int cx, int cy) { CX = cx; CY = cy; } }
    [StructLayout(LayoutKind.Sequential, Pack = 1)]
    struct BLENDFUNCTION { public byte BlendOp, BlendFlags, SourceConstantAlpha, AlphaFormat; }

    [StructLayout(LayoutKind.Sequential)]
    struct BITMAPINFOHEADER
    {
        public uint biSize;
        public int biWidth, biHeight;
        public ushort biPlanes, biBitCount;
        public uint biCompression, biSizeImage;
        public int biXPelsPerMeter, biYPelsPerMeter;
        public uint biClrUsed, biClrImportant;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct BITMAPINFO { public BITMAPINFOHEADER bmiHeader; public uint bmiColors; }

    [StructLayout(LayoutKind.Sequential)]
    struct PROCESS_POWER_THROTTLING_STATE
    {
        public uint Version;
        public uint ControlMask;
        public uint StateMask;
    }

    [StructLayout(LayoutKind.Explicit, Size = 1352)]
    struct MIB_IF_ROW2
    {
        [FieldOffset(0)]    public ulong InterfaceLuid;
        [FieldOffset(8)]    public uint InterfaceIndex;
        [FieldOffset(1208)] public ulong InOctets;
        [FieldOffset(1280)] public ulong OutOctets;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct MEMORYSTATUSEX
    {
        public uint dwLength;
        public uint dwMemoryLoad;
        public ulong ullTotalPhys;
        public ulong ullAvailPhys;
        public ulong ullTotalPageFile;
        public ulong ullAvailPageFile;
        public ulong ullTotalVirtual;
        public ulong ullAvailVirtual;
        public ulong ullAvailExtendedVirtual;
    }

    [StructLayout(LayoutKind.Explicit)]
    struct PDH_FMT_COUNTERVALUE
    {
        [FieldOffset(0)] public uint CStatus;
        [FieldOffset(8)] public double doubleValue;
    }

    [StructLayout(LayoutKind.Sequential)] struct DEVPROPKEY { public Guid fmtid; public uint pid; }
    [StructLayout(LayoutKind.Sequential)] struct LUID { public uint LowPart; public int HighPart; }
    [StructLayout(LayoutKind.Sequential)] struct D3DKMT_ADAPTERINFO { public uint hAdapter; public LUID AdapterLuid; public uint NumOfSources; public int bPresentMoveRegionsPreferred; }
    [StructLayout(LayoutKind.Sequential)] struct D3DKMT_ENUMADAPTERS2 { public uint NumAdapters; public IntPtr pAdapters; }
    [StructLayout(LayoutKind.Sequential)] struct D3DKMT_OPENADAPTERFROMLUID { public LUID AdapterLuid; public uint hAdapter; }
    [StructLayout(LayoutKind.Sequential)] struct D3DKMT_CLOSEADAPTER { public uint hAdapter; }
    [StructLayout(LayoutKind.Sequential)] struct D3DKMT_QUERYADAPTERINFO { public uint hAdapter; public uint Type; public IntPtr pPrivateDriverData; public uint PrivateDriverDataSize; }

    [StructLayout(LayoutKind.Sequential)]
    struct D3DKMT_ADAPTER_PERFDATA
    {
        public uint PhysicalAdapterIndex;
        public ulong MemoryFrequency;
        public ulong MaxMemoryFrequency;
        public ulong MaxMemoryFrequencyOC;
        public ulong MemoryBandwidth;
        public ulong PCIEBandwidth;
        public uint FanRPM;
        public uint Power;
        public uint Temperature; // deci-Celsius (10 = 1.0 C)
        public byte PowerStateOverride;
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct D3DKMT_ADAPTERREGISTRYINFO
    {
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 260)] public string AdapterString;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 260)] public string BiosString;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 260)] public string DacType;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 260)] public string ChipType;
    }

    enum TileKind { Cpu = 0, Ram = 1, Temp = 2, Net = 3, Disk = 4 }
    struct ActiveTile { public TileKind Kind; public float X, W; }

    const string RunKeyPath = @"Software\Microsoft\Windows\CurrentVersion\Run";
    const string AppKeyPath = @"Software\BarVitals";
    const string AppRegFull = @"HKEY_CURRENT_USER\Software\BarVitals";
    const string ThemeRegFull = @"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

    const int GWLP_HWNDPARENT = -8;
    const int GWL_STYLE = -16;
    const int WM_ERASEBKGND = 0x0014;
    const int WM_MOUSEACTIVATE = 0x0021;
    const int MA_NOACTIVATE = 3;
    const uint GW_HWNDPREV = 3;

    const byte AC_SRC_OVER = 0x00;
    const byte AC_SRC_ALPHA = 0x01;
    const uint ULW_ALPHA = 0x02;

    static readonly IntPtr HWND_TOPMOST = new IntPtr(-1);
    const uint SWP_NOSIZE = 0x0001;
    const uint SWP_NOMOVE = 0x0002;
    const uint SWP_NOACTIVATE = 0x0010;
    const uint SWP_SHOWWINDOW = 0x0040;

    const int QUNS_BUSY = 2;
    const int QUNS_RUNNING_D3D_FULL_SCREEN = 3;
    const int QUNS_PRESENTATION_MODE = 4;

    const uint PDH_FMT_DOUBLE = 0x00000200;
    const uint PDH_MORE_DATA = 0x800007D2;
    const uint CM_GETIDLIST_FILTER_PRESENT_CLASS = 0x00000300;
    const string DISPLAY_CLASS_GUID = "{4d36e968-e325-11ce-bfc1-08002be10318}";
    static readonly DEVPROPKEY DEVPKEY_Device_PowerData = new DEVPROPKEY
    {
        fmtid = new Guid("a45c254e-df1c-4efd-8020-67d146a850e0"),
        pid = 32
    };

    const int IdleIntervalMs = 2000;
    const int HoverIntervalMs = 1000;
    const int BarDipHeight = 40;

    readonly uint wmTaskbarCreated;
    IntPtr boundTrayHwnd = IntPtr.Zero;
    IntPtr cachedStartHwnd = IntPtr.Zero;
    Rectangle cachedScreenBounds = Rectangle.Empty;

    uint[] netIfIndices = new uint[0];
    volatile bool netCacheDirty = true;
    bool vpnActive;
    ulong sessionRxBytes, sessionTxBytes;
    string cachedTopApps = "";
    double lastTopAppsTime = -10.0;

    // Thermal sensor handles & reusable buffers (zero per-tick allocations)
    IntPtr pdhQuery = IntPtr.Zero;
    IntPtr pdhTempCounter = IntPtr.Zero;
    bool pdhHighPrecision;
    bool cpuTempValid;
    double cpuTempC;

    bool gpuFound;
    bool gpuTempValid;
    bool gpuSleeping;
    LUID gpuLuid;
    uint gpuDevInst;
    bool gpuHasPowerNode;
    string gpuAdapterName = "";
    double gpuTempC;
    readonly byte[] powerPropBuf = new byte[128];
    IntPtr d3dPerfBuf = IntPtr.Zero;
    int d3dPerfSize;

    long lastIdle, lastTotal;
    ulong lastRx, lastTx;
    double cpuPct, ramPct, ramUsedGb, ramTotalGb, downBps, upBps, prevNetTime;
    double diskFreeGb, diskTotalGb, diskUsedPct;

    readonly Stopwatch clock = Stopwatch.StartNew();
    readonly System.Windows.Forms.Timer sampleTimer = new System.Windows.Forms.Timer();
    readonly ToolTip tip = new ToolTip();
    readonly StringBuilder classBuf = new StringBuilder(64);

    readonly string valueFontName;
    readonly string textFontName;
    readonly string smallFontName;
    readonly string sysDriveRoot;
    readonly string sysDriveLabel;

    // Persistent GDI/DIB surface & cached drawing resources
    IntPtr memDc = IntPtr.Zero;
    IntPtr dibBitmap = IntPtr.Zero;
    IntPtr oldDibBitmap = IntPtr.Zero;
    Bitmap surfaceBmp;
    Graphics surfaceG;
    int surfW, surfH;

    Font fVal, fLbl, fNet, fTempVal, fTip;
    float fontScale = -1f;
    float tipFontScale = -1f;

    SolidBrush bInk, bMuted, bHit;
    Pen pTrack;
    bool? cachedBrushTheme;

    string lastRenderKey;

    readonly ActiveTile[] activeTiles = new ActiveTile[5];
    int activeTileCount;
    int totalDipWidth;

    int sampleTicks;
    bool lightTheme = true;
    bool snoozed;
    bool pausedForSession;
    bool trimmedOnce;
    int hoveredTile = -1;
    int pressedTile = -1;
    float scale = 1f;
    int curPxLeft, curPxTop, curPxWidth, curPxHeight;
    DateTime snoozeUntil = DateTime.MinValue;

    ToolStripMenuItem miAutoStart, miCompact, miShowTemp, miShowDisk, miGlassPill;

    static IntPtr SetWindowOwner(IntPtr hWnd, IntPtr owner)
    {
        return IntPtr.Size == 8
            ? SetWindowLongPtr64(hWnd, GWLP_HWNDPARENT, owner)
            : SetWindowLong32(hWnd, GWLP_HWNDPARENT, owner);
    }

    static IntPtr GetWindowOwner(IntPtr hWnd)
    {
        return IntPtr.Size == 8
            ? GetWindowLongPtr64(hWnd, GWLP_HWNDPARENT)
            : GetWindowLong32(hWnd, GWLP_HWNDPARENT);
    }

    static long GetWindowStyle(IntPtr hWnd)
    {
        return IntPtr.Size == 8
            ? GetWindowLongPtr64(hWnd, GWL_STYLE).ToInt64()
            : GetWindowLong32(hWnd, GWL_STYLE).ToInt64();
    }

    static void EnableEfficiencyMode()
    {
        try
        {
            using (var proc = Process.GetCurrentProcess())
                proc.PriorityClass = ProcessPriorityClass.BelowNormal;
        }
        catch { }

        try
        {
            var state = new PROCESS_POWER_THROTTLING_STATE
            {
                Version = 1,
                ControlMask = 1, // PROCESS_POWER_THROTTLING_EXECUTION_SPEED (EcoQoS)
                StateMask = 1
            };
            SetProcessInformation(GetCurrentProcess(), 4, ref state, Marshal.SizeOf(state));
        }
        catch { }
    }

    static void TrimWorkingSet()
    {
        try { SetProcessWorkingSetSize(GetCurrentProcess(), new IntPtr(-1), new IntPtr(-1)); }
        catch { }
    }

    static string PickFont(params string[] candidates)
    {
        foreach (string name in candidates)
        {
            try
            {
                using (var f = new FontFamily(name))
                    if (string.Equals(f.Name, name, StringComparison.OrdinalIgnoreCase)) return name;
            }
            catch { }
        }
        return "Segoe UI";
    }

    protected override bool ShowWithoutActivation { get { return true; } }

    protected override CreateParams CreateParams
    {
        get
        {
            var cp = base.CreateParams;
            // WS_EX_TOOLWINDOW (0x80) | WS_EX_TOPMOST (0x8) | WS_EX_LAYERED (0x80000) | WS_EX_NOACTIVATE (0x08000000)
            cp.ExStyle |= 0x08080088;
            return cp;
        }
    }

    [STAThread]
    static void Main()
    {
        bool createdNew;
        using (var mutex = new Mutex(true, @"Local\BarVitals.SingleInstance", out createdNew))
        {
            if (!createdNew) return;
            EnableEfficiencyMode();
            try { SetProcessDpiAwarenessContext(new IntPtr(-4)); } catch { }
            Application.EnableVisualStyles();
            Application.SetCompatibleTextRenderingDefault(false);
            using (var form = new BarVitals())
            {
                form.FormClosed += (s, e) => Application.ExitThread();
                Application.Run();
            }
        }
    }

    BarVitals()
    {
        wmTaskbarCreated = RegisterWindowMessage("TaskbarCreated");

        valueFontName = PickFont("Segoe UI Variable Text Semibold", "Segoe UI Semibold", "Segoe UI");
        textFontName = PickFont("Segoe UI Variable Text", "Segoe UI");
        smallFontName = PickFont("Segoe UI Variable Small", "Segoe UI Variable Text", "Segoe UI");

        string root = Path.GetPathRoot(Environment.SystemDirectory);
        sysDriveRoot = string.IsNullOrEmpty(root) ? @"C:\" : root;
        sysDriveLabel = sysDriveRoot.TrimEnd('\\');

        FormBorderStyle = FormBorderStyle.None;
        ShowInTaskbar = false;
        StartPosition = FormStartPosition.Manual;
        AutoScaleMode = AutoScaleMode.None;
        Text = "BarVitals";
        Cursor = Cursors.Default;

        tip.InitialDelay = 450;
        tip.ReshowDelay = 200;
        tip.AutoPopDelay = 12000;
        tip.ShowAlways = true;
        tip.OwnerDraw = true;
        tip.Popup += OnTipPopup;
        tip.Draw += OnTipDraw;

        BuildContextMenu();

        MouseMove += OnMouseMoveTile;
        MouseLeave += (s, e) =>
        {
            if (hoveredTile != -1 || pressedTile != -1)
            {
                hoveredTile = -1;
                pressedTile = -1;
                if (!snoozed && !pausedForSession) sampleTimer.Interval = IdleIntervalMs;
                RenderLayered(false);
            }
        };
        MouseDown += (s, e) =>
        {
            if (e.Button == MouseButtons.Left)
            {
                int t = HitTestTile(e.X);
                if (t != pressedTile)
                {
                    pressedTile = t;
                    RenderLayered(false);
                }
            }
        };
        MouseUp += (s, e) =>
        {
            int wasPressed = pressedTile;
            if (pressedTile != -1)
            {
                pressedTile = -1;
                RenderLayered(false);
            }
            if (e.Button == MouseButtons.Left && wasPressed >= 0 && wasPressed == HitTestTile(e.X) && wasPressed < activeTileCount)
                HandleTileClick(activeTiles[wasPressed].Kind);
            else if (e.Button == MouseButtons.Middle)
                SafeStart("resmon.exe");
        };

        SystemEvents.UserPreferenceChanged += OnUserPreferenceChanged;
        SystemEvents.DisplaySettingsChanged += OnDisplaySettingsChanged;
        SystemEvents.SessionSwitch += OnSessionSwitch;
        SystemEvents.PowerModeChanged += OnPowerModeChanged;
        NetworkChange.NetworkAddressChanged += OnNetworkChanged;
        NetworkChange.NetworkAvailabilityChanged += OnNetworkChanged;

        d3dPerfSize = Marshal.SizeOf(typeof(D3DKMT_ADAPTER_PERFDATA));
        d3dPerfBuf = Marshal.AllocHGlobal(d3dPerfSize);

        ReadTheme();
        InitThermalSensors();
        RefreshDisk();
        SampleMetrics();
        SampleTemperatures();

        sampleTimer.Interval = 50;
        sampleTimer.Tick += (s, e) =>
        {
            if (pausedForSession) return;
            if (snoozed)
            {
                if (DateTime.UtcNow < snoozeUntil) return;
                snoozed = false;
            }
            sampleTimer.Interval = hoveredTile >= 0 ? HoverIntervalMs : IdleIntervalMs;
            SampleTick();
            if (!trimmedOnce && sampleTicks >= 2)
            {
                trimmedOnce = true;
                GC.Collect(GC.MaxGeneration, GCCollectionMode.Optimized, false);
                TrimWorkingSet();
            }
        };
        sampleTimer.Start();
    }

    // --- Thermal Sensor Discovery & Polling (Zero-Admin, Zero-WMI, Zero-dGPU-Wake) ---

    void InitThermalSensors()
    {
        InitCpuPdhThermal();
        InitGpuThermalDiscovery();
    }

    void CloseCpuPdhThermal()
    {
        if (pdhQuery != IntPtr.Zero)
        {
            try { PdhCloseQuery(pdhQuery); } catch { }
            pdhQuery = IntPtr.Zero;
            pdhTempCounter = IntPtr.Zero;
        }
    }

    static string ExpandFirstPdhCounter(string wildcardPath)
    {
        uint len = 0;
        uint st = PdhExpandWildCardPathW(null, wildcardPath, null, ref len, 0);
        if ((st != 0 && st != PDH_MORE_DATA) || len < 2) return null;
        char[] buf = new char[len];
        st = PdhExpandWildCardPathW(null, wildcardPath, buf, ref len, 0);
        if (st != 0) return null;
        int nul = Array.IndexOf(buf, '\0');
        return nul > 0 ? new string(buf, 0, nul) : null;
    }

    void InitCpuPdhThermal()
    {
        CloseCpuPdhThermal();
        try
        {
            if (PdhOpenQuery(null, IntPtr.Zero, out pdhQuery) != 0)
            {
                pdhQuery = IntPtr.Zero;
                return;
            }

            string path = ExpandFirstPdhCounter(@"\Thermal Zone Information(*)\High Precision Temperature");
            if (!string.IsNullOrEmpty(path) && PdhAddEnglishCounter(pdhQuery, path, IntPtr.Zero, out pdhTempCounter) == 0)
            {
                pdhHighPrecision = true;
                return;
            }

            path = ExpandFirstPdhCounter(@"\Thermal Zone Information(*)\Temperature");
            if (!string.IsNullOrEmpty(path) && PdhAddEnglishCounter(pdhQuery, path, IntPtr.Zero, out pdhTempCounter) == 0)
            {
                pdhHighPrecision = false;
                return;
            }

            CloseCpuPdhThermal();
        }
        catch
        {
            CloseCpuPdhThermal();
        }
    }

    void InitGpuThermalDiscovery()
    {
        gpuFound = false;
        gpuHasPowerNode = false;
        gpuDevInst = 0;
        gpuAdapterName = "";

        try
        {
            var enumArg = new D3DKMT_ENUMADAPTERS2();
            if (D3DKMTEnumAdapters2(ref enumArg) != 0 || enumArg.NumAdapters == 0) return;

            int elemSize = Marshal.SizeOf(typeof(D3DKMT_ADAPTERINFO));
            IntPtr buf = Marshal.AllocHGlobal(elemSize * (int)enumArg.NumAdapters);
            int regSize = Marshal.SizeOf(typeof(D3DKMT_ADAPTERREGISTRYINFO));
            IntPtr regPtr = Marshal.AllocHGlobal(regSize);

            LUID fallbackLuid = new LUID();
            string fallbackName = "";
            bool hasFallback = false;

            try
            {
                enumArg.pAdapters = buf;
                if (D3DKMTEnumAdapters2(ref enumArg) == 0)
                {
                    for (int i = 0; i < enumArg.NumAdapters; i++)
                    {
                        var info = (D3DKMT_ADAPTERINFO)Marshal.PtrToStructure(IntPtr.Add(buf, i * elemSize), typeof(D3DKMT_ADAPTERINFO));
                        string name = "";

                        var qReg = new D3DKMT_QUERYADAPTERINFO
                        {
                            hAdapter = info.hAdapter,
                            Type = 8, // KMTQAITYPE_ADAPTERREGISTRYINFO
                            pPrivateDriverData = regPtr,
                            PrivateDriverDataSize = (uint)regSize
                        };
                        if (D3DKMTQueryAdapterInfo(ref qReg) == 0)
                        {
                            var reg = (D3DKMT_ADAPTERREGISTRYINFO)Marshal.PtrToStructure(regPtr, typeof(D3DKMT_ADAPTERREGISTRYINFO));
                            name = (reg.AdapterString ?? "").Trim();
                        }

                        bool isDiscrete = name.IndexOf("NVIDIA", StringComparison.OrdinalIgnoreCase) >= 0 ||
                                          name.IndexOf("Radeon RX", StringComparison.OrdinalIgnoreCase) >= 0 ||
                                          name.IndexOf("Arc", StringComparison.OrdinalIgnoreCase) >= 0;

                        if (isDiscrete && !gpuFound)
                        {
                            gpuLuid = info.AdapterLuid;
                            gpuAdapterName = name;
                            gpuFound = true;
                        }
                        else if (!hasFallback && name.Length > 0 && name.IndexOf("Basic Render", StringComparison.OrdinalIgnoreCase) < 0)
                        {
                            // Test if integrated GPU actually reports temperature > 0
                            Marshal.WriteInt32(d3dPerfBuf, 0, 0);
                            var qPerf = new D3DKMT_QUERYADAPTERINFO
                            {
                                hAdapter = info.hAdapter,
                                Type = 62, // KMTQAITYPE_ADAPTERPERFDATA
                                pPrivateDriverData = d3dPerfBuf,
                                PrivateDriverDataSize = (uint)d3dPerfSize
                            };
                            if (D3DKMTQueryAdapterInfo(ref qPerf) == 0)
                            {
                                var perf = (D3DKMT_ADAPTER_PERFDATA)Marshal.PtrToStructure(d3dPerfBuf, typeof(D3DKMT_ADAPTER_PERFDATA));
                                if (perf.Temperature > 0)
                                {
                                    fallbackLuid = info.AdapterLuid;
                                    fallbackName = name;
                                    hasFallback = true;
                                }
                            }
                        }

                        var cl = new D3DKMT_CLOSEADAPTER { hAdapter = info.hAdapter };
                        D3DKMTCloseAdapter(ref cl);
                    }
                }
            }
            finally
            {
                Marshal.FreeHGlobal(regPtr);
                Marshal.FreeHGlobal(buf);
            }

            if (!gpuFound && hasFallback)
            {
                gpuLuid = fallbackLuid;
                gpuAdapterName = fallbackName;
                gpuFound = true;
            }

            if (gpuFound)
            {
                string venHint = gpuAdapterName.IndexOf("NVIDIA", StringComparison.OrdinalIgnoreCase) >= 0 ? "VEN_10DE"
                    : (gpuAdapterName.IndexOf("AMD", StringComparison.OrdinalIgnoreCase) >= 0 || gpuAdapterName.IndexOf("Radeon", StringComparison.OrdinalIgnoreCase) >= 0 ? "VEN_1002"
                    : "VEN_8086");
                LocateGpuDevNode(venHint);
            }
        }
        catch { }
    }

    void LocateGpuDevNode(string vendorToken)
    {
        try
        {
            uint len;
            if (CM_Get_Device_ID_List_SizeW(out len, DISPLAY_CLASS_GUID, CM_GETIDLIST_FILTER_PRESENT_CLASS) != 0 || len == 0)
                return;
            char[] buf = new char[len];
            if (CM_Get_Device_ID_ListW(DISPLAY_CLASS_GUID, buf, len, CM_GETIDLIST_FILTER_PRESENT_CLASS) != 0)
                return;

            string all = new string(buf);
            foreach (string id in all.Split(new[] { '\0' }, StringSplitOptions.RemoveEmptyEntries))
            {
                if (id.IndexOf(vendorToken, StringComparison.OrdinalIgnoreCase) >= 0)
                {
                    uint devInst;
                    if (CM_Locate_DevNodeW(out devInst, id, 0) == 0)
                    {
                        gpuDevInst = devInst;
                        gpuHasPowerNode = true;
                        return;
                    }
                }
            }
        }
        catch { }
    }

    bool IsGpuAwakeInD0()
    {
        if (!gpuHasPowerNode) return true;
        uint propType;
        uint bufSize = (uint)powerPropBuf.Length;
        var key = DEVPKEY_Device_PowerData;
        if (CM_Get_DevNode_PropertyW(gpuDevInst, ref key, out propType, powerPropBuf, ref bufSize, 0) == 0 && bufSize >= 8)
        {
            int state = BitConverter.ToInt32(powerPropBuf, 4);
            // PowerDeviceD0 == 1; D1=2, D2=3, D3=4 (sleeping)
            return state == 1;
        }
        return true;
    }

    void SampleTemperatures()
    {
        // 1. CPU / ACPI Thermal Zone via persistent PDH query
        if (pdhQuery != IntPtr.Zero && pdhTempCounter != IntPtr.Zero)
        {
            try
            {
                if (PdhCollectQueryData(pdhQuery) == 0)
                {
                    uint cType;
                    PDH_FMT_COUNTERVALUE val;
                    if (PdhGetFormattedCounterValue(pdhTempCounter, PDH_FMT_DOUBLE, out cType, out val) == 0 && val.CStatus == 0)
                    {
                        double c = pdhHighPrecision
                            ? (val.doubleValue / 10.0) - 273.15
                            : val.doubleValue - 273.15;
                        if (c > 5.0 && c < 125.0)
                        {
                            cpuTempC = c;
                            cpuTempValid = true;
                        }
                    }
                }
            }
            catch { }
        }

        // 2. GPU Temperature via D3DKMT (strictly guarded by D0 power-state check so we NEVER wake sleeping dGPU)
        if (gpuFound && d3dPerfBuf != IntPtr.Zero)
        {
            if (!IsGpuAwakeInD0())
            {
                gpuSleeping = true;
                gpuTempValid = false;
                return;
            }

            gpuSleeping = false;
            try
            {
                var open = new D3DKMT_OPENADAPTERFROMLUID { AdapterLuid = gpuLuid };
                if (D3DKMTOpenAdapterFromLuid(ref open) == 0)
                {
                    try
                    {
                        Marshal.WriteInt32(d3dPerfBuf, 0, 0); // PhysicalAdapterIndex = 0
                        var q = new D3DKMT_QUERYADAPTERINFO
                        {
                            hAdapter = open.hAdapter,
                            Type = 62, // KMTQAITYPE_ADAPTERPERFDATA
                            pPrivateDriverData = d3dPerfBuf,
                            PrivateDriverDataSize = (uint)d3dPerfSize
                        };
                        if (D3DKMTQueryAdapterInfo(ref q) == 0)
                        {
                            var perf = (D3DKMT_ADAPTER_PERFDATA)Marshal.PtrToStructure(d3dPerfBuf, typeof(D3DKMT_ADAPTER_PERFDATA));
                            double c = perf.Temperature / 10.0;
                            if (c > 5.0 && c < 125.0)
                            {
                                gpuTempC = c;
                                gpuTempValid = true;
                            }
                        }
                    }
                    finally
                    {
                        var cl = new D3DKMT_CLOSEADAPTER { hAdapter = open.hAdapter };
                        D3DKMTCloseAdapter(ref cl);
                    }
                }
            }
            catch { }
        }
    }

    static string ShortGpuName(string fullName)
    {
        if (string.IsNullOrEmpty(fullName)) return "GPU";
        return fullName
            .Replace("NVIDIA GeForce ", "")
            .Replace(" Laptop GPU", "")
            .Replace("AMD Radeon ", "")
            .Trim();
    }

    // --- System Events ---

    void OnNetworkChanged(object sender, EventArgs e)
    {
        netCacheDirty = true;
    }

    void OnSessionSwitch(object sender, SessionSwitchEventArgs e)
    {
        if (IsDisposed || !IsHandleCreated) return;
        if (e.Reason == SessionSwitchReason.SessionLock || e.Reason == SessionSwitchReason.ConsoleDisconnect)
        {
            pausedForSession = true;
            BeginInvoke((Action)(() => sampleTimer.Stop()));
        }
        else if (e.Reason == SessionSwitchReason.SessionUnlock || e.Reason == SessionSwitchReason.ConsoleConnect)
        {
            pausedForSession = false;
            prevNetTime = 0;
            BeginInvoke((Action)(() =>
            {
                sampleTimer.Interval = 250;
                sampleTimer.Start();
            }));
        }
    }

    void OnPowerModeChanged(object sender, PowerModeChangedEventArgs e)
    {
        if (IsDisposed || !IsHandleCreated) return;
        if (e.Mode == PowerModes.Suspend)
        {
            pausedForSession = true;
            BeginInvoke((Action)(() => sampleTimer.Stop()));
        }
        else if (e.Mode == PowerModes.Resume)
        {
            pausedForSession = false;
            netCacheDirty = true;
            prevNetTime = 0;
            BeginInvoke((Action)(() =>
            {
                InitGpuThermalDiscovery();
                sampleTimer.Interval = 500;
                sampleTimer.Start();
            }));
        }
    }

    int HitTestTile(int pxX)
    {
        float dipX = pxX / (scale > 0 ? scale : 1f);
        for (int i = 0; i < activeTileCount; i++)
            if (dipX >= activeTiles[i].X && dipX <= activeTiles[i].X + activeTiles[i].W) return i;
        return -1;
    }

    void OnMouseMoveTile(object sender, MouseEventArgs e)
    {
        int t = HitTestTile(e.X);
        if (t != hoveredTile)
        {
            bool entering = hoveredTile == -1 && t >= 0;
            hoveredTile = t;
            if (entering)
            {
                UpdateTooltip();
                if (!snoozed && !pausedForSession) sampleTimer.Interval = HoverIntervalMs;
            }
            RenderLayered(false);
        }
    }

    static void HandleTileClick(TileKind kind)
    {
        switch (kind)
        {
            case TileKind.Cpu:
            case TileKind.Ram:
            case TileKind.Temp:
                SafeStart("taskmgr.exe");
                break;
            case TileKind.Net:
                SafeStart("ms-settings:network-status");
                break;
            case TileKind.Disk:
                SafeStart("explorer.exe", "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}");
                break;
        }
    }

    protected override void OnHandleCreated(EventArgs e)
    {
        base.OnHandleCreated(e);
        BindOwnerToTaskbar(FindWindow("Shell_TrayWnd", null));
    }

    protected override void OnPaintBackground(PaintEventArgs e) { }

    protected override void WndProc(ref Message m)
    {
        if (m.Msg == WM_ERASEBKGND) { m.Result = new IntPtr(1); return; }
        if (m.Msg == WM_MOUSEACTIVATE) { m.Result = new IntPtr(MA_NOACTIVATE); return; }
        if (wmTaskbarCreated != 0 && m.Msg == (int)wmTaskbarCreated)
        {
            boundTrayHwnd = IntPtr.Zero;
            cachedStartHwnd = IntPtr.Zero;
            cachedScreenBounds = Rectangle.Empty;
            PlaceAndRender(true);
        }
        base.WndProc(ref m);
    }

    void DisposeSurface()
    {
        if (surfaceG != null) { surfaceG.Dispose(); surfaceG = null; }
        if (surfaceBmp != null) { surfaceBmp.Dispose(); surfaceBmp = null; }
        if (memDc != IntPtr.Zero)
        {
            if (oldDibBitmap != IntPtr.Zero) { SelectObject(memDc, oldDibBitmap); oldDibBitmap = IntPtr.Zero; }
            DeleteDC(memDc);
            memDc = IntPtr.Zero;
        }
        if (dibBitmap != IntPtr.Zero) { DeleteObject(dibBitmap); dibBitmap = IntPtr.Zero; }
        surfW = 0; surfH = 0;
    }

    void DisposeCachedResources()
    {
        if (fVal != null) { fVal.Dispose(); fVal = null; }
        if (fLbl != null) { fLbl.Dispose(); fLbl = null; }
        if (fNet != null) { fNet.Dispose(); fNet = null; }
        if (fTempVal != null) { fTempVal.Dispose(); fTempVal = null; }
        if (fTip != null) { fTip.Dispose(); fTip = null; }
        if (bInk != null) { bInk.Dispose(); bInk = null; }
        if (bMuted != null) { bMuted.Dispose(); bMuted = null; }
        if (bHit != null) { bHit.Dispose(); bHit = null; }
        if (pTrack != null) { pTrack.Dispose(); pTrack = null; }
    }

    protected override void Dispose(bool disposing)
    {
        if (disposing)
        {
            SystemEvents.UserPreferenceChanged -= OnUserPreferenceChanged;
            SystemEvents.DisplaySettingsChanged -= OnDisplaySettingsChanged;
            SystemEvents.SessionSwitch -= OnSessionSwitch;
            SystemEvents.PowerModeChanged -= OnPowerModeChanged;
            NetworkChange.NetworkAddressChanged -= OnNetworkChanged;
            NetworkChange.NetworkAvailabilityChanged -= OnNetworkChanged;
            sampleTimer.Dispose();
            tip.Dispose();
            DisposeCachedResources();
        }
        CloseCpuPdhThermal();
        if (d3dPerfBuf != IntPtr.Zero) { Marshal.FreeHGlobal(d3dPerfBuf); d3dPerfBuf = IntPtr.Zero; }
        DisposeSurface();
        base.Dispose(disposing);
    }

    void OnUserPreferenceChanged(object sender, UserPreferenceChangedEventArgs e)
    {
        if (IsDisposed || !IsHandleCreated) return;
        BeginInvoke((Action)(() => { ReadTheme(); RenderLayered(true); }));
    }

    void OnDisplaySettingsChanged(object sender, EventArgs e)
    {
        if (IsDisposed || !IsHandleCreated) return;
        cachedStartHwnd = IntPtr.Zero;
        cachedScreenBounds = Rectangle.Empty;
        BeginInvoke((Action)(() =>
        {
            InitGpuThermalDiscovery();
            PlaceAndRender(true);
        }));
    }

    void BindOwnerToTaskbar(IntPtr tray)
    {
        if (!IsHandleCreated || tray == IntPtr.Zero) return;
        if (boundTrayHwnd == tray && GetWindowOwner(Handle) == tray) return;
        SetWindowOwner(Handle, tray);
        boundTrayHwnd = tray;
    }

    void BuildContextMenu()
    {
        bool ar = string.Equals(CultureInfo.CurrentUICulture.TwoLetterISOLanguageName, "ar", StringComparison.OrdinalIgnoreCase);
        var menu = new ContextMenuStrip { RightToLeft = ar ? RightToLeft.Yes : RightToLeft.No };

        menu.Items.Add(ar ? "فتح إدارة المهام" : "Open Task Manager", null, (s, e) => SafeStart("taskmgr.exe"));
        menu.Items.Add(ar ? "مراقب الموارد" : "Resource Monitor", null, (s, e) => SafeStart("resmon.exe"));
        menu.Items.Add(ar ? "إعدادات الشبكة" : "Network Settings", null, (s, e) => SafeStart("ms-settings:network-status"));
        menu.Items.Add(ar ? "إعدادات التخزين" : "Storage Settings", null, (s, e) => SafeStart("ms-settings:storagesense"));
        menu.Items.Add(new ToolStripSeparator());

        miShowTemp = new ToolStripMenuItem(ar ? "عرض الحرارة (CPU / GPU)" : "Show Temperatures (CPU / GPU)")
        {
            CheckOnClick = true,
            Checked = ReadRegInt(AppRegFull, "ShowTemp", 1) != 0
        };
        miShowTemp.Click += (s, e) =>
        {
            WriteRegInt(AppKeyPath, "ShowTemp", miShowTemp.Checked ? 1 : 0);
            if (miShowTemp.Checked) SampleTemperatures();
            PlaceAndRender(true);
        };
        menu.Items.Add(miShowTemp);

        miShowDisk = new ToolStripMenuItem(ar ? ("عرض مساحة القرص " + sysDriveLabel) : ("Show System Drive (" + sysDriveLabel + ")"))
        {
            CheckOnClick = true,
            Checked = ReadRegInt(AppRegFull, "ShowDisk", 1) != 0
        };
        miShowDisk.Click += (s, e) =>
        {
            WriteRegInt(AppKeyPath, "ShowDisk", miShowDisk.Checked ? 1 : 0);
            PlaceAndRender(true);
        };
        menu.Items.Add(miShowDisk);

        miCompact = new ToolStripMenuItem(ar ? "وضع مختصر (CPU و RAM فقط)" : "Compact Mode (CPU & RAM only)")
        {
            CheckOnClick = true,
            Checked = ReadRegInt(AppRegFull, "Compact", 0) != 0
        };
        miCompact.Click += (s, e) =>
        {
            WriteRegInt(AppKeyPath, "Compact", miCompact.Checked ? 1 : 0);
            PlaceAndRender(true);
        };
        menu.Items.Add(miCompact);

        miGlassPill = new ToolStripMenuItem(ar ? "خلفية زجاجية خفيفة" : "Subtle Glass Pill Background")
        {
            CheckOnClick = true,
            Checked = ReadRegInt(AppRegFull, "GlassPill", 0) != 0
        };
        miGlassPill.Click += (s, e) =>
        {
            WriteRegInt(AppKeyPath, "GlassPill", miGlassPill.Checked ? 1 : 0);
            RenderLayered(true);
        };
        menu.Items.Add(miGlassPill);

        miAutoStart = new ToolStripMenuItem(ar ? "تشغيل تلقائي عند بدء ويندوز" : "Start Automatically with Windows")
        {
            CheckOnClick = true,
            Checked = IsAutoStartEnabled()
        };
        miAutoStart.Click += (s, e) => SetAutoStart(miAutoStart.Checked);
        menu.Items.Add(miAutoStart);

        menu.Items.Add(new ToolStripSeparator());
        menu.Items.Add(ar ? "إخفاء لمدة دقيقة" : "Hide for 1 Minute", null, (s, e) =>
        {
            snoozed = true;
            snoozeUntil = DateTime.UtcNow.AddMinutes(1);
            Hide();
        });
        menu.Items.Add(ar ? "خروج" : "Exit", null, (s, e) => Application.Exit());

        ContextMenuStrip = menu;
    }

    static int ReadRegInt(string fullKey, string valueName, int defaultValue)
    {
        try
        {
            object val = Registry.GetValue(fullKey, valueName, defaultValue);
            if (val == null) return defaultValue;
            return Convert.ToInt32(val, CultureInfo.InvariantCulture);
        }
        catch { return defaultValue; }
    }

    static void WriteRegInt(string subKey, string valueName, int value)
    {
        try
        {
            using (var key = Registry.CurrentUser.CreateSubKey(subKey))
                if (key != null) key.SetValue(valueName, value, RegistryValueKind.DWord);
        }
        catch { }
    }

    static bool IsAutoStartEnabled()
    {
        try
        {
            using (var key = Registry.CurrentUser.OpenSubKey(RunKeyPath, false))
                return key != null && key.GetValue("BarVitals") != null;
        }
        catch { return false; }
    }

    static void SetAutoStart(bool enable)
    {
        try
        {
            using (var key = Registry.CurrentUser.CreateSubKey(RunKeyPath))
            {
                if (key == null) return;
                if (enable) key.SetValue("BarVitals", "\"" + Application.ExecutablePath + "\"");
                else key.DeleteValue("BarVitals", false);
            }
        }
        catch { }
    }

    static void SafeStart(string target, string args = null)
    {
        try
        {
            var psi = new ProcessStartInfo(target) { UseShellExecute = true };
            if (!string.IsNullOrEmpty(args)) psi.Arguments = args;
            Process.Start(psi);
        }
        catch { }
    }

    void ReadTheme()
    {
        lightTheme = ReadRegInt(ThemeRegFull, "SystemUsesLightTheme", 1) != 0;
    }

    int MeasureStartButtonLeft(IntPtr tray, RECT bar, float dpiScale)
    {
        if (cachedStartHwnd != IntPtr.Zero && IsWindow(cachedStartHwnd))
        {
            RECT r;
            if (GetWindowRect(cachedStartHwnd, out r) && r.Right > r.Left && r.Left > bar.Left)
                return r.Left;
        }

        int startLeft = -1;
        int rebarLeft = -1;
        IntPtr foundStart = IntPtr.Zero;
        EnumChildWindows(tray, (h, l) =>
        {
            classBuf.Clear();
            GetClassName(h, classBuf, classBuf.Capacity);
            string cls = classBuf.ToString();
            if (cls == "Start")
            {
                RECT r;
                if (GetWindowRect(h, out r) && r.Right > r.Left)
                {
                    startLeft = r.Left;
                    foundStart = h;
                }
            }
            else if (cls == "ReBarWindow32")
            {
                RECT r;
                if (GetWindowRect(h, out r) && r.Right > r.Left)
                    rebarLeft = r.Left;
            }
            return startLeft < 0;
        }, IntPtr.Zero);

        if (foundStart != IntPtr.Zero) cachedStartHwnd = foundStart;
        if (startLeft > bar.Left) return startLeft;
        if (rebarLeft > bar.Left) return Math.Max(bar.Left, rebarLeft - (int)Math.Round(56 * dpiScale));
        return bar.Left + (bar.Right - bar.Left) / 3;
    }

    void RefreshDisk()
    {
        try
        {
            var di = new DriveInfo(sysDriveRoot);
            if (di.IsReady && di.TotalSize > 0)
            {
                const double gb = 1024.0 * 1024.0 * 1024.0;
                diskFreeGb = di.AvailableFreeSpace / gb;
                diskTotalGb = di.TotalSize / gb;
                diskUsedPct = Math.Max(0, Math.Min(100, (1.0 - (double)di.AvailableFreeSpace / di.TotalSize) * 100.0));
            }
        }
        catch { }
    }

    void RefreshNetInterfaces()
    {
        netCacheDirty = false;
        var list = new List<uint>(2);
        bool hasVpn = false;
        try
        {
            foreach (var nic in NetworkInterface.GetAllNetworkInterfaces())
            {
                if (nic.OperationalStatus != OperationalStatus.Up) continue;
                string desc = nic.Description ?? "";
                string name = nic.Name ?? "";

                if (name.IndexOf("Proton", StringComparison.OrdinalIgnoreCase) >= 0 ||
                    name.IndexOf("WireGuard", StringComparison.OrdinalIgnoreCase) >= 0 ||
                    name.IndexOf("Tailscale", StringComparison.OrdinalIgnoreCase) >= 0 ||
                    desc.IndexOf("WireGuard", StringComparison.OrdinalIgnoreCase) >= 0 ||
                    desc.IndexOf("OpenVPN", StringComparison.OrdinalIgnoreCase) >= 0 ||
                    desc.IndexOf("VPN", StringComparison.OrdinalIgnoreCase) >= 0)
                    hasVpn = true;

                if (nic.NetworkInterfaceType != NetworkInterfaceType.Wireless80211 &&
                    nic.NetworkInterfaceType != NetworkInterfaceType.Ethernet) continue;
                if (desc.IndexOf("Virtual", StringComparison.OrdinalIgnoreCase) >= 0 ||
                    desc.IndexOf("Hyper-V", StringComparison.OrdinalIgnoreCase) >= 0 ||
                    desc.IndexOf("Loopback", StringComparison.OrdinalIgnoreCase) >= 0 ||
                    desc.IndexOf("Bluetooth", StringComparison.OrdinalIgnoreCase) >= 0 ||
                    desc.IndexOf("VMware", StringComparison.OrdinalIgnoreCase) >= 0 ||
                    desc.IndexOf("VirtualBox", StringComparison.OrdinalIgnoreCase) >= 0 ||
                    name.IndexOf("vEthernet", StringComparison.OrdinalIgnoreCase) >= 0)
                    continue;
                var ip4 = nic.GetIPProperties().GetIPv4Properties();
                if (ip4 != null && ip4.Index > 0)
                    list.Add((uint)ip4.Index);
            }
        }
        catch { }
        netIfIndices = list.ToArray();
        vpnActive = hasVpn;
        prevNetTime = 0;
    }

    void SampleMetrics()
    {
        long idle, kernel, user;
        if (GetSystemTimes(out idle, out kernel, out user))
        {
            long total = kernel + user;
            if (lastTotal > 0 && total > lastTotal)
            {
                double diffTotal = total - lastTotal;
                double diffIdle = idle - lastIdle;
                cpuPct = Math.Max(0, Math.Min(100, 100.0 * (1.0 - diffIdle / diffTotal)));
            }
            lastIdle = idle;
            lastTotal = total;
        }

        var mem = new MEMORYSTATUSEX { dwLength = (uint)Marshal.SizeOf(typeof(MEMORYSTATUSEX)) };
        if (GlobalMemoryStatusEx(ref mem) && mem.ullTotalPhys > 0)
        {
            const double gb = 1024.0 * 1024.0 * 1024.0;
            ramPct = mem.dwMemoryLoad;
            ramTotalGb = mem.ullTotalPhys / gb;
            ramUsedGb = (mem.ullTotalPhys - mem.ullAvailPhys) / gb;
        }

        if (netCacheDirty) RefreshNetInterfaces();

        double now = clock.Elapsed.TotalSeconds;
        ulong rx = 0, tx = 0;
        bool anyFailed = false;
        for (int i = 0; i < netIfIndices.Length; i++)
        {
            var row = new MIB_IF_ROW2 { InterfaceIndex = netIfIndices[i] };
            if (GetIfEntry2(ref row) == 0)
            {
                rx += row.InOctets;
                tx += row.OutOctets;
            }
            else
            {
                anyFailed = true;
            }
        }
        if (anyFailed) netCacheDirty = true;

        if (prevNetTime > 0 && now > prevNetTime && rx >= lastRx && tx >= lastTx)
        {
            double dt = now - prevNetTime;
            ulong dRx = rx - lastRx;
            ulong dTx = tx - lastTx;
            downBps = dRx / dt;
            upBps = dTx / dt;
            sessionRxBytes += dRx;
            sessionTxBytes += dTx;
        }
        else if (netIfIndices.Length == 0)
        {
            downBps = 0;
            upBps = 0;
        }
        lastRx = rx;
        lastTx = tx;
        prevNetTime = now;
    }

    void SampleTick()
    {
        sampleTicks++;
        if (sampleTicks % 6 == 0) ReadTheme();
        if (sampleTicks % 15 == 0) RefreshDisk();
        if (sampleTicks % 30 == 0) netCacheDirty = true;

        SampleMetrics();

        // Poll temperatures every 2nd tick (4s idle / 2s hover) only when enabled or hovered
        bool needTemp = (miShowTemp == null || miShowTemp.Checked) || hoveredTile >= 0;
        if (needTemp && (sampleTicks % 2 == 0))
            SampleTemperatures();

        if (hoveredTile >= 0) UpdateTooltip();
        PlaceAndRender(false);
    }

    static string FormatBytes(ulong bytes)
    {
        double kb = bytes / 1024.0;
        if (kb < 1024.0) return kb.ToString("F0", CultureInfo.InvariantCulture) + " KB";
        double mb = kb / 1024.0;
        if (mb < 1024.0) return mb.ToString(mb >= 100 ? "F0" : "F1", CultureInfo.InvariantCulture) + " MB";
        double gb = mb / 1024.0;
        return gb.ToString("F2", CultureInfo.InvariantCulture) + " GB";
    }

    Font GetTipFont()
    {
        float s = scale > 0 ? scale : 1f;
        if (fTip == null || Math.Abs(tipFontScale - s) > 0.001f)
        {
            if (fTip != null) fTip.Dispose();
            fTip = new Font(textFontName, 12f * s, FontStyle.Regular, GraphicsUnit.Pixel);
            tipFontScale = s;
        }
        return fTip;
    }

    void OnTipPopup(object sender, PopupEventArgs e)
    {
        string text = tip.GetToolTip(e.AssociatedControl);
        if (string.IsNullOrEmpty(text)) return;
        float s = scale > 0 ? scale : 1f;
        int padX = (int)Math.Round(12 * s);
        int padY = (int)Math.Round(9 * s);
        int labelColW = (int)Math.Round(66 * s);
        int rowGap = (int)Math.Round(3 * s);
        Font font = GetTipFont();
        string[] lines = text.Split('\n');
        int maxW = 0;
        int totalH = 0;
        for (int i = 0; i < lines.Length; i++)
        {
            string line = lines[i];
            int tab = line.IndexOf('\t');
            Size sz;
            if (tab >= 0)
            {
                string val = line.Substring(tab + 1);
                sz = TextRenderer.MeasureText(val, font, Size.Empty, TextFormatFlags.Left | TextFormatFlags.NoPrefix);
                maxW = Math.Max(maxW, labelColW + sz.Width);
            }
            else
            {
                sz = TextRenderer.MeasureText(line, font, Size.Empty, TextFormatFlags.Left | TextFormatFlags.NoPrefix);
                maxW = Math.Max(maxW, sz.Width);
                if (i == lines.Length - 1) totalH += (int)Math.Round(6 * s);
            }
            totalH += sz.Height + (i < lines.Length - 1 ? rowGap : 0);
        }
        e.ToolTipSize = new Size(maxW + padX * 2, totalH + padY * 2);
    }

    void OnTipDraw(object sender, DrawToolTipEventArgs e)
    {
        float s = scale > 0 ? scale : 1f;
        Color bg = lightTheme ? Color.FromArgb(249, 249, 249) : Color.FromArgb(40, 40, 40);
        Color border = lightTheme ? Color.FromArgb(208, 208, 208) : Color.FromArgb(72, 72, 72);
        Color fg = lightTheme ? Color.FromArgb(26, 26, 26) : Color.FromArgb(244, 244, 244);
        Color muted = lightTheme ? Color.FromArgb(105, 105, 105) : Color.FromArgb(166, 166, 166);
        Color sep = lightTheme ? Color.FromArgb(224, 224, 224) : Color.FromArgb(62, 62, 62);

        using (var br = new SolidBrush(bg))
            e.Graphics.FillRectangle(br, e.Bounds);
        using (var pen = new Pen(border, 1f))
            e.Graphics.DrawRectangle(pen, e.Bounds.X, e.Bounds.Y, e.Bounds.Width - 1, e.Bounds.Height - 1);

        int padX = (int)Math.Round(12 * s);
        int padY = (int)Math.Round(9 * s);
        int labelColW = (int)Math.Round(66 * s);
        int rowGap = (int)Math.Round(3 * s);
        Font font = GetTipFont();
        string[] lines = (e.ToolTipText ?? "").Split('\n');
        int y = e.Bounds.Y + padY;

        for (int i = 0; i < lines.Length; i++)
        {
            string line = lines[i];
            int tab = line.IndexOf('\t');
            if (tab >= 0)
            {
                string lbl = line.Substring(0, tab);
                string val = line.Substring(tab + 1);
                Size sz = TextRenderer.MeasureText(val, font, Size.Empty, TextFormatFlags.Left | TextFormatFlags.NoPrefix);
                TextRenderer.DrawText(e.Graphics, lbl, font, new Point(e.Bounds.X + padX, y), muted, TextFormatFlags.Left | TextFormatFlags.NoPrefix);
                TextRenderer.DrawText(e.Graphics, val, font, new Point(e.Bounds.X + padX + labelColW, y), fg, TextFormatFlags.Left | TextFormatFlags.NoPrefix);
                y += sz.Height + rowGap;
            }
            else
            {
                if (i == lines.Length - 1)
                {
                    int sepY = y + (int)Math.Round(2 * s);
                    using (var sp = new Pen(sep, 1f))
                        e.Graphics.DrawLine(sp, e.Bounds.X + padX, sepY, e.Bounds.Right - padX, sepY);
                    y += (int)Math.Round(6 * s);
                }
                Size sz = TextRenderer.MeasureText(line, font, Size.Empty, TextFormatFlags.Left | TextFormatFlags.NoPrefix);
                TextRenderer.DrawText(e.Graphics, line, font, new Point(e.Bounds.X + padX, y), muted, TextFormatFlags.Left | TextFormatFlags.NoPrefix);
                y += sz.Height + rowGap;
            }
        }
    }

    string GetTopRamApps()
    {
        double now = clock.Elapsed.TotalSeconds;
        if (now - lastTopAppsTime < 4.0 && cachedTopApps.Length > 0) return cachedTopApps;
        lastTopAppsTime = now;

        var totals = new Dictionary<string, long>(StringComparer.OrdinalIgnoreCase);
        try
        {
            var procs = Process.GetProcesses();
            for (int i = 0; i < procs.Length; i++)
            {
                var p = procs[i];
                try
                {
                    string n = p.ProcessName;
                    if (string.Equals(n, "Idle", StringComparison.OrdinalIgnoreCase) ||
                        string.Equals(n, "System", StringComparison.OrdinalIgnoreCase) ||
                        string.Equals(n, "svchost", StringComparison.OrdinalIgnoreCase) ||
                        string.Equals(n, "Memory Compression", StringComparison.OrdinalIgnoreCase) ||
                        string.Equals(n, "Registry", StringComparison.OrdinalIgnoreCase))
                        continue;

                    long ws = p.WorkingSet64;
                    long prev;
                    totals[n] = totals.TryGetValue(n, out prev) ? (prev + ws) : ws;
                }
                catch { }
                finally { p.Dispose(); }
            }
        }
        catch { }

        var list = new List<KeyValuePair<string, long>>(totals);
        list.Sort((a, b) => b.Value.CompareTo(a.Value));

        var sb = new StringBuilder(96);
        int take = Math.Min(3, list.Count);
        for (int i = 0; i < take; i++)
        {
            if (i > 0) sb.Append("  •  ");
            string name = list[i].Key;
            if (name.Length > 16) name = name.Substring(0, 15) + "…";
            sb.Append(name).Append(' ').Append(FormatBytes((ulong)Math.Max(0, list[i].Value)));
        }
        cachedTopApps = sb.ToString();
        return cachedTopApps;
    }

    void UpdateTooltip()
    {
        var sb = new StringBuilder(256);

        // 1. Exact RAM in GB (taskbar only shows %)
        double ramFreeGb = Math.Max(0, ramTotalGb - ramUsedGb);
        sb.AppendFormat(CultureInfo.InvariantCulture,
            "RAM\t{0:F1} / {1:F1} GB  ({2:F1} GB free)\n",
            ramUsedGb, ramTotalGb, ramFreeGb);

        // 2. Top 3 apps using memory right now (computed lazily on hover only)
        string topApps = GetTopRamApps();
        if (topApps.Length > 0)
            sb.AppendFormat(CultureInfo.InvariantCulture, "Top\t{0}\n", topApps);

        // 3. Other local fixed drives (C: is already on the taskbar)
        bool hasOtherDisk = false;
        try
        {
            const double gb = 1024.0 * 1024.0 * 1024.0;
            foreach (var d in DriveInfo.GetDrives())
            {
                if (d.DriveType != DriveType.Fixed || !d.IsReady || d.TotalSize <= 0) continue;
                if (string.Equals(d.Name, sysDriveRoot, StringComparison.OrdinalIgnoreCase)) continue;
                double free = d.AvailableFreeSpace / gb;
                double tot = d.TotalSize / gb;
                if (!hasOtherDisk)
                {
                    sb.Append("Disks\t");
                    hasOtherDisk = true;
                }
                else
                {
                    sb.Append("  •  ");
                }
                sb.AppendFormat(CultureInfo.InvariantCulture,
                    "{0} {1:F1} / {2:F1} GB free", d.Name.TrimEnd('\\'), free, tot);
            }
            if (hasOtherDisk) sb.Append('\n');
        }
        catch { }

        // 4. Session total traffic + Uptime (+ VPN / GPU Sleep only when relevant)
        var up = TimeSpan.FromMilliseconds(GetTickCount64());
        string upText = up.Days > 0
            ? string.Format(CultureInfo.InvariantCulture, "{0}d {1}h {2}m", up.Days, up.Hours, up.Minutes)
            : string.Format(CultureInfo.InvariantCulture, "{0}h {1}m", up.Hours, up.Minutes);

        sb.AppendFormat(CultureInfo.InvariantCulture,
            "Session\t↓ {0}  ↑ {1}  •  Up {2}",
            FormatBytes(sessionRxBytes), FormatBytes(sessionTxBytes), upText);
        if (vpnActive) sb.Append("  •  VPN");
        if (gpuFound && gpuSleeping) sb.Append("  •  GPU Sleep");

        string text = sb.ToString();
        if (tip.GetToolTip(this) != text) tip.SetToolTip(this, text);
    }

    bool IsTrueFullscreenActive(IntPtr tray, Rectangle screenBounds)
    {
        int state;
        if (SHQueryUserNotificationState(out state) == 0)
        {
            if (state == QUNS_BUSY || state == QUNS_RUNNING_D3D_FULL_SCREEN || state == QUNS_PRESENTATION_MODE)
                return true;
        }

        IntPtr fg = GetForegroundWindow();
        if (fg == IntPtr.Zero || fg == tray || !IsWindowVisible(fg) || IsIconic(fg)) return false;

        classBuf.Clear();
        GetClassName(fg, classBuf, classBuf.Capacity);
        string cls = classBuf.ToString();
        if (cls == "Progman" || cls == "WorkerW" ||
            cls == "Shell_TrayWnd" || cls == "Shell_SecondaryTrayWnd" ||
            cls == "Windows.UI.Core.CoreWindow" || cls == "NotifyIconOverflowWindow" ||
            cls == "XamlExplorerHostIslandWindow" || cls == "MultitaskingViewFrame" ||
            cls == "Shell_InputSwitchTopLevelWindow" || cls == "ForegroundStaging")
            return false;

        RECT fgRect;
        if (!GetWindowRect(fg, out fgRect)) return false;
        bool coversAll = fgRect.Left <= screenBounds.Left &&
                         fgRect.Top <= screenBounds.Top &&
                         fgRect.Right >= screenBounds.Right &&
                         fgRect.Bottom >= screenBounds.Bottom;
        if (!coversAll) return false;

        long style = GetWindowStyle(fg);
        bool hasCaption = (style & 0x00C00000L) == 0x00C00000L;
        return !hasCaption;
    }

    bool IsAboveWindow(IntPtr target)
    {
        if (!IsHandleCreated || target == IntPtr.Zero) return false;
        IntPtr cur = GetWindow(target, GW_HWNDPREV);
        int guard = 0;
        while (cur != IntPtr.Zero && guard++ < 64)
        {
            if (cur == Handle) return true;
            cur = GetWindow(cur, GW_HWNDPREV);
        }
        return false;
    }

    void ComputeDynamicLayout(int roomDip)
    {
        activeTileCount = 0;
        totalDipWidth = 0;

        bool compact = miCompact != null && miCompact.Checked;
        bool showTemp = (miShowTemp == null || miShowTemp.Checked) && (cpuTempValid || gpuFound);
        bool showDisk = miShowDisk == null || miShowDisk.Checked;

        // Minimum pair: CPU (76) + gap (2) + RAM (76) = 154 DIP
        if (roomDip < 154) return;

        float x = 0f;
        AddActiveTile(TileKind.Cpu, ref x, 76f);
        AddActiveTile(TileKind.Ram, ref x, 76f);

        if (!compact)
        {
            // Priority order: TEMP -> NET -> DISK C:
            if (showTemp && (x + 2f + 84f) <= roomDip)
                AddActiveTile(TileKind.Temp, ref x, 84f);

            if ((x + 2f + 92f) <= roomDip)
                AddActiveTile(TileKind.Net, ref x, 92f);

            if (showDisk && (x + 2f + 84f) <= roomDip)
                AddActiveTile(TileKind.Disk, ref x, 84f);
        }

        totalDipWidth = (int)Math.Ceiling(x);
    }

    void AddActiveTile(TileKind kind, ref float x, float w)
    {
        if (activeTileCount > 0) x += 2f;
        activeTiles[activeTileCount++] = new ActiveTile { Kind = kind, X = x, W = w };
        x += w;
    }

    bool HasTile(TileKind kind)
    {
        for (int i = 0; i < activeTileCount; i++)
            if (activeTiles[i].Kind == kind) return true;
        return false;
    }

    void PlaceAndRender(bool forceRender)
    {
        if (snoozed) return;
        IntPtr tray = FindWindow("Shell_TrayWnd", null);
        RECT bar;
        if (tray == IntPtr.Zero || !IsWindowVisible(tray) || !GetWindowRect(tray, out bar))
        {
            if (Visible) Hide();
            return;
        }

        uint dpi = GetDpiForWindow(tray);
        scale = dpi > 0 ? dpi / 96f : 1f;
        if (cachedScreenBounds.IsEmpty) cachedScreenBounds = Screen.FromHandle(tray).Bounds;
        var screen = cachedScreenBounds;

        int barHeight = bar.Bottom - bar.Top;
        bool taskbarCollapsed = barHeight < (int)(32 * scale) || bar.Top >= screen.Bottom - (int)(24 * scale);
        if (taskbarCollapsed || IsTrueFullscreenActive(tray, screen))
        {
            if (Visible) Hide();
            return;
        }

        int sx = MeasureStartButtonLeft(tray, bar, scale);
        int roomDip = (int)((sx - bar.Left) / scale) - 18;
        ComputeDynamicLayout(roomDip);

        if (activeTileCount == 0 || totalDipWidth <= 0)
        {
            if (Visible) Hide();
            return;
        }

        if (hoveredTile >= activeTileCount) hoveredTile = -1;
        if (pressedTile >= activeTileCount) pressedTile = -1;

        curPxWidth = (int)Math.Round(totalDipWidth * scale);
        curPxHeight = Math.Min(barHeight - (int)Math.Round(6 * scale), (int)Math.Round(BarDipHeight * scale));
        curPxLeft = bar.Left + (int)Math.Round(8 * scale);
        curPxTop = bar.Top + (barHeight - curPxHeight) / 2;

        if (!IsHandleCreated) CreateHandle();
        BindOwnerToTaskbar(tray);

        RenderLayered(forceRender || !Visible);

        if (!Visible)
        {
            Show();
            BindOwnerToTaskbar(tray);
            SetWindowPos(Handle, HWND_TOPMOST, curPxLeft, curPxTop, curPxWidth, curPxHeight, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
        else if ((ContextMenuStrip == null || !ContextMenuStrip.Visible) && !IsAboveWindow(tray))
        {
            SetWindowPos(Handle, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }

    void EnsureSurface(int w, int h)
    {
        if (surfW == w && surfH == h && surfaceG != null && memDc != IntPtr.Zero) return;
        DisposeSurface();

        IntPtr screenDc = GetDC(IntPtr.Zero);
        try
        {
            memDc = CreateCompatibleDC(screenDc);
            var bmi = new BITMAPINFO();
            bmi.bmiHeader.biSize = (uint)Marshal.SizeOf(typeof(BITMAPINFOHEADER));
            bmi.bmiHeader.biWidth = w;
            bmi.bmiHeader.biHeight = -h;
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = 0;

            IntPtr bits;
            dibBitmap = CreateDIBSection(screenDc, ref bmi, 0, out bits, IntPtr.Zero, 0);
            oldDibBitmap = SelectObject(memDc, dibBitmap);

            surfaceBmp = new Bitmap(w, h, w * 4, PixelFormat.Format32bppPArgb, bits);
            surfaceG = Graphics.FromImage(surfaceBmp);
            surfaceG.SmoothingMode = SmoothingMode.AntiAlias;
            surfaceG.PixelOffsetMode = PixelOffsetMode.HighQuality;
            surfaceG.CompositingQuality = CompositingQuality.HighQuality;
            surfaceG.TextRenderingHint = TextRenderingHint.AntiAliasGridFit;
            surfW = w;
            surfH = h;
        }
        finally
        {
            ReleaseDC(IntPtr.Zero, screenDc);
        }
    }

    void EnsureCachedResources()
    {
        if (Math.Abs(fontScale - scale) > 0.001f || fVal == null)
        {
            if (fVal != null) fVal.Dispose();
            if (fLbl != null) fLbl.Dispose();
            if (fNet != null) fNet.Dispose();
            if (fTempVal != null) fTempVal.Dispose();
            fVal = new Font(valueFontName, 12f, FontStyle.Regular, GraphicsUnit.Pixel);
            fLbl = new Font(smallFontName, 9.5f, FontStyle.Regular, GraphicsUnit.Pixel);
            fNet = new Font(textFontName, 11.5f, FontStyle.Regular, GraphicsUnit.Pixel);
            fTempVal = new Font(valueFontName, 11.5f, FontStyle.Regular, GraphicsUnit.Pixel);
            fontScale = scale;
        }

        if (cachedBrushTheme != lightTheme || bInk == null)
        {
            if (bInk != null) bInk.Dispose();
            if (bMuted != null) bMuted.Dispose();
            if (bHit != null) bHit.Dispose();
            if (pTrack != null) pTrack.Dispose();
            bInk = new SolidBrush(lightTheme ? Color.FromArgb(232, 20, 20, 20) : Color.FromArgb(246, 255, 255, 255));
            bMuted = new SolidBrush(lightTheme ? Color.FromArgb(162, 24, 24, 24) : Color.FromArgb(172, 255, 255, 255));
            bHit = new SolidBrush(Color.FromArgb(1, 255, 255, 255));
            pTrack = new Pen(lightTheme ? Color.FromArgb(30, 0, 0, 0) : Color.FromArgb(38, 255, 255, 255), 2.2f);
            cachedBrushTheme = lightTheme;
        }
    }

    static GraphicsPath RoundedRect(float x, float y, float w, float h, float r)
    {
        float d = r * 2f;
        var path = new GraphicsPath();
        path.AddArc(x, y, d, d, 180, 90);
        path.AddArc(x + w - d, y, d, d, 270, 90);
        path.AddArc(x + w - d, y + h - d, d, d, 0, 90);
        path.AddArc(x, y + h - d, d, d, 90, 90);
        path.CloseFigure();
        return path;
    }

    static string FormatRate(double bps)
    {
        double kb = bps / 1024.0;
        if (kb < 1024.0)
            return kb.ToString(kb >= 100 || kb < 0.05 ? "0" : "0.0", CultureInfo.InvariantCulture) + " KB/s";
        double mb = kb / 1024.0;
        return mb.ToString(mb >= 100 ? "0" : "0.0", CultureInfo.InvariantCulture) + " MB/s";
    }

    static Color AccentForUsage(double pct, Color normal, bool light)
    {
        if (pct >= 90) return light ? Color.FromArgb(240, 196, 43, 28) : Color.FromArgb(255, 255, 118, 118);
        if (pct >= 75) return light ? Color.FromArgb(240, 196, 108, 0) : Color.FromArgb(255, 255, 192, 67);
        return normal;
    }

    static Color AccentForTemp(double tempC, bool isGpu, bool light)
    {
        double hot = isGpu ? 82.0 : 85.0;
        double warm = isGpu ? 70.0 : 72.0;
        if (tempC >= hot) return light ? Color.FromArgb(245, 196, 43, 28) : Color.FromArgb(255, 255, 118, 118);
        if (tempC >= warm) return light ? Color.FromArgb(245, 196, 108, 0) : Color.FromArgb(255, 255, 192, 67);
        return light ? Color.FromArgb(235, 0, 103, 192) : Color.FromArgb(255, 96, 205, 255);
    }

    void RenderLayered(bool force)
    {
        if (!IsHandleCreated || curPxWidth <= 0 || curPxHeight <= 0 || activeTileCount == 0) return;

        string cpuStr = cpuPct.ToString("0", CultureInfo.InvariantCulture) + "%";
        string ramStr = ramPct.ToString("0", CultureInfo.InvariantCulture) + "%";
        bool hasTemp = HasTile(TileKind.Temp);
        bool hasNet = HasTile(TileKind.Net);
        bool hasDisk = HasTile(TileKind.Disk);

        string cpuTStr = hasTemp ? (cpuTempValid ? Math.Round(cpuTempC).ToString("0", CultureInfo.InvariantCulture) + "°" : "--") : "";
        string gpuTStr = hasTemp ? (gpuSleeping ? "—" : (gpuTempValid ? Math.Round(gpuTempC).ToString("0", CultureInfo.InvariantCulture) + "°" : "--")) : "";
        string downStr = hasNet ? FormatRate(downBps) : "";
        string upStr = hasNet ? FormatRate(upBps) : "";
        string diskStr = hasDisk
            ? (diskFreeGb >= 100
                ? diskFreeGb.ToString("0", CultureInfo.InvariantCulture) + " GB"
                : diskFreeGb.ToString("0.0", CultureInfo.InvariantCulture) + " GB")
            : "";
        bool glass = miGlassPill != null && miGlassPill.Checked;

        string layoutSig = string.Concat(
            activeTileCount.ToString(CultureInfo.InvariantCulture),
            hasTemp ? "T" : "", hasNet ? "N" : "", hasDisk ? "D" : "");

        string renderKey = string.Concat(
            cpuStr, "|", ramStr, "|", cpuTStr, ",", gpuTStr, "|", downStr, "|", upStr, "|", diskStr, "|",
            ((int)diskUsedPct).ToString(CultureInfo.InvariantCulture), "|",
            hoveredTile.ToString(CultureInfo.InvariantCulture), "|",
            pressedTile.ToString(CultureInfo.InvariantCulture), "|",
            lightTheme ? "L" : "D", glass ? "G" : "T", layoutSig, "|",
            curPxLeft.ToString(CultureInfo.InvariantCulture), ",",
            curPxTop.ToString(CultureInfo.InvariantCulture), ",",
            curPxWidth.ToString(CultureInfo.InvariantCulture), "x",
            curPxHeight.ToString(CultureInfo.InvariantCulture));

        if (!force && renderKey == lastRenderKey) return;
        lastRenderKey = renderKey;

        EnsureSurface(curPxWidth, curPxHeight);
        EnsureCachedResources();

        var g = surfaceG;
        g.ResetTransform();
        g.Clear(Color.Transparent);
        g.ScaleTransform(scale, scale);

        float dipH = curPxHeight / scale;
        float dipW = curPxWidth / scale;

        // Invisible 1/255 alpha hit-test surface
        g.FillRectangle(bHit, 0, 0, dipW, dipH);

        if (glass)
        {
            using (var pill = RoundedRect(0.5f, 0.5f, dipW - 1f, dipH - 1f, 5f))
            using (var fill = new SolidBrush(lightTheme ? Color.FromArgb(110, 255, 255, 255) : Color.FromArgb(18, 255, 255, 255)))
            using (var border = new Pen(lightTheme ? Color.FromArgb(20, 0, 0, 0) : Color.FromArgb(24, 255, 255, 255), 1f))
            {
                g.FillPath(fill, pill);
                g.DrawPath(border, pill);
            }
        }

        if (hoveredTile >= 0 && hoveredTile < activeTileCount)
        {
            bool pressed = pressedTile == hoveredTile;
            var tr = activeTiles[hoveredTile];
            Color plateFill = lightTheme
                ? (pressed ? Color.FromArgb(115, 245, 247, 250) : Color.FromArgb(158, 255, 255, 255))
                : (pressed ? Color.FromArgb(14, 255, 255, 255) : Color.FromArgb(24, 255, 255, 255));
            Color plateBorder = lightTheme
                ? (pressed ? Color.FromArgb(26, 0, 0, 0) : Color.FromArgb(20, 0, 0, 0))
                : (pressed ? Color.FromArgb(16, 255, 255, 255) : Color.FromArgb(24, 255, 255, 255));

            using (var plate = RoundedRect(tr.X + 0.5f, 0.5f, tr.W - 1f, dipH - 1f, 4f))
            using (var fb = new SolidBrush(plateFill))
            using (var bp = new Pen(plateBorder, 1f))
            {
                g.FillPath(fb, plate);
                g.DrawPath(bp, plate);
            }
        }

        Color cpuCol = lightTheme ? Color.FromArgb(235, 0, 103, 192) : Color.FromArgb(255, 96, 205, 255);
        Color ramCol = lightTheme ? Color.FromArgb(235, 15, 123, 108) : Color.FromArgb(255, 76, 194, 176);
        Color downCol = lightTheme ? Color.FromArgb(235, 16, 124, 16) : Color.FromArgb(255, 108, 203, 95);
        Color upCol = lightTheme ? Color.FromArgb(235, 0, 103, 192) : Color.FromArgb(255, 96, 205, 255);
        Color diskCol = lightTheme ? Color.FromArgb(235, 91, 95, 199) : Color.FromArgb(255, 166, 169, 255);

        for (int i = 0; i < activeTileCount; i++)
        {
            var tile = activeTiles[i];
            switch (tile.Kind)
            {
                case TileKind.Cpu:
                    DrawRingTile(g, tile.X + 7f, dipH, "CPU", cpuStr, cpuPct,
                        AccentForUsage(cpuPct, cpuCol, lightTheme), pTrack, fLbl, fVal, bMuted, bInk);
                    break;

                case TileKind.Ram:
                    DrawRingTile(g, tile.X + 7f, dipH, "RAM", ramStr, ramPct,
                        AccentForUsage(ramPct, ramCol, lightTheme), pTrack, fLbl, fVal, bMuted, bInk);
                    break;

                case TileKind.Temp:
                    DrawTempTile(g, tile.X + 7f, dipH, cpuTStr, gpuTStr);
                    break;

                case TileKind.Net:
                {
                    float nx = tile.X + 9f;
                    float topY = (dipH - 29f) / 2f;
                    DrawArrow(g, nx + 2f, topY + 7.5f, true, downCol);
                    g.DrawString(downStr, fNet, bInk, nx + 9f, topY);

                    DrawArrow(g, nx + 2f, topY + 22f, false, upCol);
                    g.DrawString(upStr, fNet, bInk, nx + 9f, topY + 14.5f);
                    break;
                }

                case TileKind.Disk:
                    DrawRingTile(g, tile.X + 7f, dipH, "SSD " + sysDriveLabel, diskStr, diskUsedPct,
                        AccentForUsage(diskUsedPct, diskCol, lightTheme), pTrack, fLbl, fVal, bMuted, bInk);
                    break;
            }
        }

        IntPtr screenDc = GetDC(IntPtr.Zero);
        try
        {
            var size = new SIZE(curPxWidth, curPxHeight);
            var ptSrc = new POINT(0, 0);
            var ptDst = new POINT(curPxLeft, curPxTop);
            var blend = new BLENDFUNCTION
            {
                BlendOp = AC_SRC_OVER,
                BlendFlags = 0,
                SourceConstantAlpha = 255,
                AlphaFormat = AC_SRC_ALPHA
            };
            UpdateLayeredWindow(Handle, screenDc, ref ptDst, ref size, memDc, ref ptSrc, 0, ref blend, ULW_ALPHA);
        }
        finally
        {
            ReleaseDC(IntPtr.Zero, screenDc);
        }
    }

    void DrawTempTile(Graphics g, float x, float dipH, string cpuTStr, string gpuTStr)
    {
        double peak = 0;
        bool peakIsGpu = false;
        if (cpuTempValid) peak = cpuTempC;
        if (gpuTempValid && !gpuSleeping && gpuTempC > peak) { peak = gpuTempC; peakIsGpu = true; }
        Color thermCol = AccentForTemp(peak > 0 ? peak : 45.0, peakIsGpu, lightTheme);

        // Sleek Fluent vector thermometer icon (left side, centered vertically)
        float iconCenterX = x + 5.5f;
        float iconTop = (dipH - 20f) / 2f;
        DrawThermometer(g, iconCenterX, iconTop, peak > 0 ? peak : 45.0, thermCol);

        float tx = x + 16f;
        float topY = (dipH - 29f) / 2f;

        // Row 1: CPU Temp
        g.DrawString("CPU", fLbl, bMuted, tx, topY + 2f);
        Brush cpuValBrush = bInk;
        SolidBrush tempCpuWarn = null;
        if (cpuTempValid && cpuTempC >= 72.0)
        {
            tempCpuWarn = new SolidBrush(AccentForTemp(cpuTempC, false, lightTheme));
            cpuValBrush = tempCpuWarn;
        }
        g.DrawString(cpuTStr, fTempVal, cpuValBrush, tx + 24f, topY);
        if (tempCpuWarn != null) tempCpuWarn.Dispose();

        // Row 2: GPU Temp (or subtle dash when dGPU is sleeping in D3)
        g.DrawString("GPU", fLbl, bMuted, tx, topY + 16.5f);
        Brush gpuValBrush = (gpuSleeping || !gpuTempValid) ? bMuted : bInk;
        SolidBrush tempGpuWarn = null;
        if (gpuTempValid && !gpuSleeping && gpuTempC >= 70.0)
        {
            tempGpuWarn = new SolidBrush(AccentForTemp(gpuTempC, true, lightTheme));
            gpuValBrush = tempGpuWarn;
        }
        g.DrawString(gpuTStr, fTempVal, gpuValBrush, tx + 24f, topY + 14.5f);
        if (tempGpuWarn != null) tempGpuWarn.Dispose();
    }

    void DrawThermometer(Graphics g, float cx, float topY, double tempC, Color fillCol)
    {
        Color outline = lightTheme ? Color.FromArgb(145, 24, 24, 24) : Color.FromArgb(165, 255, 255, 255);
        float fillFrac = (float)Math.Max(0.18, Math.Min(1.0, (tempC - 25.0) / 70.0));

        // Outer glass stem + bulb
        using (var pen = new Pen(outline, 1.35f) { StartCap = LineCap.Round, EndCap = LineCap.Round })
        {
            g.DrawLine(pen, cx - 2.1f, topY + 2.5f, cx - 2.1f, topY + 12.2f);
            g.DrawLine(pen, cx + 2.1f, topY + 2.5f, cx + 2.1f, topY + 12.2f);
            g.DrawArc(pen, cx - 2.1f, topY + 0.4f, 4.2f, 4.2f, 180f, 180f);
            g.DrawArc(pen, cx - 4.0f, topY + 11.4f, 8.0f, 8.0f, -55f, 290f);
        }

        // Mercury column + bulb fill
        float colTop = topY + 12.5f - (fillFrac * 9.5f);
        using (var fb = new SolidBrush(fillCol))
        using (var mp = new Pen(fillCol, 2.0f) { StartCap = LineCap.Round, EndCap = LineCap.Round })
        {
            g.DrawLine(mp, cx, colTop, cx, topY + 14.8f);
            g.FillEllipse(fb, cx - 2.5f, topY + 12.9f, 5.0f, 5.0f);
        }
    }

    static void DrawRingTile(Graphics g, float x, float dipH, string label, string value, double pct,
        Color accent, Pen trackPen, Font lblFont, Font valFont, Brush mutedBrush, Brush inkBrush)
    {
        const float ringSize = 20f;
        float ringY = (dipH - ringSize) / 2f;
        g.DrawEllipse(trackPen, x, ringY, ringSize, ringSize);

        float sweep = (float)(Math.Max(0, Math.Min(100, pct)) * 3.6);
        if (sweep > 1f)
        {
            using (var pen = new Pen(accent, 2.3f) { StartCap = LineCap.Round, EndCap = LineCap.Round })
                g.DrawArc(pen, x, ringY, ringSize, ringSize, -90f, sweep);
        }

        float tx = x + 25f;
        float topY = (dipH - 28f) / 2f;
        g.DrawString(label, lblFont, mutedBrush, tx, topY);
        g.DrawString(value, valFont, inkBrush, tx, topY + 11.5f);
    }

    static void DrawArrow(Graphics g, float cx, float cy, bool down, Color color)
    {
        float d = down ? 1f : -1f;
        using (var pen = new Pen(color, 1.5f) { StartCap = LineCap.Round, EndCap = LineCap.Round, LineJoin = LineJoin.Round })
        {
            g.DrawLine(pen, cx, cy - d * 3.8f, cx, cy + d * 3.8f);
            g.DrawLines(pen, new[]
            {
                new PointF(cx - 2.8f, cy + d * 0.9f),
                new PointF(cx, cy + d * 3.8f),
                new PointF(cx + 2.8f, cy + d * 0.9f)
            });
        }
    }
}
