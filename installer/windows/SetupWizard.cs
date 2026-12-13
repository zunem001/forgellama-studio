using System;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.IO.Compression;
using System.Net;
using System.Reflection;
using System.Text;
using System.Threading;
using System.Windows.Forms;
using Microsoft.Win32;

namespace ForgeLlamaSetup {
    static class Program {
        [STAThread]
        static int Main(string[] args) {
            Application.EnableVisualStyles();
            Application.SetCompatibleTextRenderingDefault(false);

            bool silent = false;
            bool noShortcuts = false;
            bool noLaunch = false;
            bool autoEngine = true;
            string cliDir = null;
            string cliModels = null;

            for (int i = 0; i < args.Length; i++) {
                string a = args[i];
                if (a.Equals("--silent", StringComparison.OrdinalIgnoreCase) || a.Equals("/S", StringComparison.OrdinalIgnoreCase)) silent = true;
                else if (a.Equals("--no-shortcuts", StringComparison.OrdinalIgnoreCase)) noShortcuts = true;
                else if (a.Equals("--no-launch", StringComparison.OrdinalIgnoreCase)) noLaunch = true;
                else if (a.Equals("--no-auto-engine", StringComparison.OrdinalIgnoreCase)) autoEngine = false;
                else if (a.StartsWith("--dir=", StringComparison.OrdinalIgnoreCase)) cliDir = a.Substring(6).Trim('"');
                else if (a.StartsWith("--models-dir=", StringComparison.OrdinalIgnoreCase)) cliModels = a.Substring(13).Trim('"');
            }

            if (silent) {
                string installDir = string.IsNullOrEmpty(cliDir) ? InstallerCore.DefaultInstallDir() : cliDir;
                string modelsDir = string.IsNullOrEmpty(cliModels) ? InstallerCore.DefaultModelsDir() : cliModels;
                try {
                    InstallerCore.RunInstall(installDir, modelsDir, !noShortcuts, !noShortcuts, !noLaunch, autoEngine, null);
                    return 0;
                } catch (Exception ex) {
                    Console.Error.WriteLine("Setup failed: " + ex.Message);
                    return 1;
                }
            }

            Application.Run(new SetupForm(cliDir, cliModels));
            return 0;
        }
    }

    static class InstallerCore {
        public const string AppName = "ForgeLlama Studio";
        public const string Version = "2.1.1";
#if ARM64_BUILD
        public const string ArchLabel = "Windows ARM64";
#else
        public const string ArchLabel = "Windows x64";
#endif
        public const string RegKey = @"Software\Microsoft\Windows\CurrentVersion\Uninstall\ForgeLlamaStudio";
        public const string ProtoKey = @"Software\Classes\forgellama";

        public static bool IsArm64Host() {
            string a1 = Environment.GetEnvironmentVariable("PROCESSOR_ARCHITECTURE") ?? "";
            string a2 = Environment.GetEnvironmentVariable("PROCESSOR_ARCHITEW6432") ?? "";
            return a1.IndexOf("ARM64", StringComparison.OrdinalIgnoreCase) >= 0 ||
                   a2.IndexOf("ARM64", StringComparison.OrdinalIgnoreCase) >= 0;
        }

        public static string DetectHardwareRuntimeSummary(string modelsDir) {
            bool isArm = IsArm64Host();
            string gpuLabel = "";
            string stackLabel = isArm ? "llama.cpp ARM64 Multi-ISA (win-cpu-arm64)" : "llama.cpp CPU Multi-ISA (win-cpu-x64)";
            try {
                ProcessStartInfo psi = new ProcessStartInfo("nvidia-smi", "--query-gpu=name --format=csv,noheader");
                psi.UseShellExecute = false;
                psi.RedirectStandardOutput = true;
                psi.CreateNoWindow = true;
                using (Process p = Process.Start(psi)) {
                    if (p != null) {
                        string line = p.StandardOutput.ReadLine();
                        p.WaitForExit(1800);
                        if (!string.IsNullOrEmpty(line)) {
                            gpuLabel = line.Trim();
                            stackLabel = isArm
                                ? "llama.cpp + NVIDIA CUDA 13.5 ARM64 (RTX Spark / N1X)"
                                : "llama.cpp + NVIDIA CUDA Runtime (cudart + cuBLAS)";
                        }
                    }
                }
            } catch { }

            if (string.IsNullOrEmpty(gpuLabel) && isArm) {
                try {
                    string cpu = (string)Registry.GetValue(@"HKEY_LOCAL_MACHINE\HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString", "") ?? "";
                    if (cpu.IndexOf("Snapdragon", StringComparison.OrdinalIgnoreCase) >= 0 ||
                        cpu.IndexOf("Qualcomm", StringComparison.OrdinalIgnoreCase) >= 0 ||
                        cpu.IndexOf("Oryon", StringComparison.OrdinalIgnoreCase) >= 0) {
                        gpuLabel = "Snapdragon Adreno ARM64";
                        stackLabel = "llama.cpp Adreno OpenCL / Vulkan ARM64";
                    }
                } catch { }
            }

            bool hasExistingServer = !string.IsNullOrEmpty(modelsDir) && File.Exists(Path.Combine(modelsDir, "llama-server.exe"));
            bool hasExistingCudart = !string.IsNullOrEmpty(modelsDir) && Directory.Exists(modelsDir) && Directory.GetFiles(modelsDir, "cublas64_*.dll").Length > 0;

            if (hasExistingServer && (string.IsNullOrEmpty(gpuLabel) || hasExistingCudart || !stackLabel.Contains("CUDA"))) {
                return "✓ Existing llama.cpp runtime detected in " + modelsDir + (string.IsNullOrEmpty(gpuLabel) ? "" : "  ·  " + gpuLabel);
            }
            if (!string.IsNullOrEmpty(gpuLabel)) {
                return "Detected: " + gpuLabel + "  →  " + stackLabel;
            }
            return "Compatible runtime: " + stackLabel + " (auto-selected on launch)";
        }

        public static string DefaultInstallDir() {
            string local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
            return Path.Combine(Path.Combine(local, "Programs"), "ForgeLlama Studio");
        }

        public static string DefaultModelsDir() {
            if (Directory.Exists(@"D:\llama")) return @"D:\llama";
            string home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
            return Path.Combine(Path.Combine(home, "ForgeLlama"), "models");
        }

        public static string GetDriveFreeLabel(string path) {
            try {
                string root = Path.GetPathRoot(Path.GetFullPath(path));
                if (!string.IsNullOrEmpty(root)) {
                    DriveInfo di = new DriveInfo(root);
                    if (di.IsReady) {
                        double freeGB = Math.Round(di.AvailableFreeSpace / 1073741824.0, 1);
                        return string.Format("{0}  {1:F1} GB free", root.TrimEnd('\\'), freeGB);
                    }
                }
            } catch { }
            return "";
        }

        public static void StopRunningStudioInstances(string targetInstallDir) {
            bool isolated = Environment.GetEnvironmentVariable("FORGE_SETUP_ISOLATED") == "1";
            if (isolated) return;
            string normTarget = "";
            try {
                if (!string.IsNullOrEmpty(targetInstallDir)) {
                    normTarget = Path.GetFullPath(targetInstallDir).TrimEnd('\\') + "\\";
                }
            } catch { }
            string normDefault = "";
            try {
                normDefault = Path.GetFullPath(DefaultInstallDir()).TrimEnd('\\') + "\\";
            } catch { }

            if (string.IsNullOrEmpty(normTarget) || string.Equals(normTarget, normDefault, StringComparison.OrdinalIgnoreCase)) {
                int[] ports = new int[] { 18765, 18766, 18767, 27121, 27122 };
                foreach (int port in ports) {
                    try {
                        HttpWebRequest req = (HttpWebRequest)WebRequest.Create("http://127.0.0.1:" + port + "/api/exit");
                        req.Method = "POST";
                        req.Timeout = 500;
                        req.ReadWriteTimeout = 500;
                        req.ContentLength = 0;
                        using (WebResponse resp = req.GetResponse()) { }
                    } catch { }
                }
                Thread.Sleep(300);
            }

            try {
                foreach (Process p in Process.GetProcessesByName("ForgeLlamaStudio")) {
                    try {
                        if (p.HasExited) continue;
                        if (!string.IsNullOrEmpty(normTarget)) {
                            string procPath = "";
                            try { procPath = Path.GetFullPath(p.MainModule.FileName); } catch { }
                            if (!string.IsNullOrEmpty(procPath) && !procPath.StartsWith(normTarget, StringComparison.OrdinalIgnoreCase)) {
                                continue;
                            }
                        }
                        p.Kill();
                        p.WaitForExit(3000);
                    } catch { }
                }
            } catch { }
        }

        public static void LaunchInstalledApp(string installDir) {
            string exePath = Path.Combine(installDir, "ForgeLlamaStudio.exe");
            if (File.Exists(exePath)) {
                ProcessStartInfo psi = new ProcessStartInfo();
                psi.FileName = exePath;
                psi.WorkingDirectory = installDir;
                psi.UseShellExecute = true;
                Process.Start(psi);
            }
        }

        public static void RunInstall(string installDir, string modelsDir, bool desktopShortcut, bool startMenuShortcut, bool launchAfter, bool autoInstallEngine, Action<int, string> onProgress) {
            Action<int, string> report = delegate(int pct, string msg) {
                if (onProgress != null) onProgress(pct, msg);
            };

            report(5, "Closing previous ForgeLlama Studio UI instance...");
            StopRunningStudioInstances(installDir);

            report(10, "Preparing installation directory...");
            Directory.CreateDirectory(installDir);
            if (!string.IsNullOrEmpty(modelsDir)) {
                try { Directory.CreateDirectory(modelsDir); } catch { }
            }

            report(25, "Extracting ForgeLlama Studio binary...");
            Assembly asm = Assembly.GetExecutingAssembly();
            using (Stream res = asm.GetManifestResourceStream("ForgeLlamaPayload.gz")) {
                if (res == null) throw new Exception("Embedded application payload is missing.");
                using (GZipStream gz = new GZipStream(res, CompressionMode.Decompress))
                using (BinaryReader br = new BinaryReader(gz, Encoding.UTF8)) {
                    int fileCount = br.ReadInt32();
                    for (int i = 0; i < fileCount; i++) {
                        int nameLen = br.ReadInt32();
                        byte[] nameBytes = br.ReadBytes(nameLen);
                        string relName = Encoding.UTF8.GetString(nameBytes);
                        long dataLen = br.ReadInt64();
                        string destPath = Path.Combine(installDir, Path.GetFileName(relName));
                        report(30 + (i * 40 / Math.Max(1, fileCount)), "Installing " + Path.GetFileName(relName) + "...");

                        if (File.Exists(destPath)) {
                            try {
                                string bakPath = destPath + ".old";
                                if (File.Exists(bakPath)) File.Delete(bakPath);
                                File.Move(destPath, bakPath);
                            } catch { }
                        }

                        using (FileStream fs = new FileStream(destPath, FileMode.Create, FileAccess.Write, FileShare.None)) {
                            byte[] buf = new byte[65536];
                            long rem = dataLen;
                            while (rem > 0) {
                                int toRead = rem > buf.Length ? buf.Length : (int)rem;
                                int n = br.Read(buf, 0, toRead);
                                if (n <= 0) break;
                                fs.Write(buf, 0, n);
                                rem -= n;
                            }
                        }
                    }
                }
            }

            report(76, "Saving initial configuration...");
            string escapedModelDir = (modelsDir ?? "").Replace("\\", "\\\\").Replace("\"", "\\\"");
            string defaultsJson = "{\n  \"modelDir\": \"" + escapedModelDir + "\",\n  \"autoInstallEngine\": " + (autoInstallEngine ? "true" : "false") + "\n}\n";
            File.WriteAllText(Path.Combine(installDir, "install-defaults.json"), defaultsJson, new UTF8Encoding(false));

            string exePath = Path.Combine(installDir, "ForgeLlamaStudio.exe");
            string uninstPath = Path.Combine(installDir, "Uninstall.exe");
            string icoPath = Path.Combine(installDir, "forgellama.ico");

            bool isolated = Environment.GetEnvironmentVariable("FORGE_SETUP_ISOLATED") == "1";
            if (!isolated) {
                report(84, "Creating shortcuts...");
                if (desktopShortcut) {
                    string desk = Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory);
                    CreateShortcut(Path.Combine(desk, AppName + ".lnk"), exePath, installDir, icoPath, AppName + " — Native Local LLM Workstation");
                }
                if (startMenuShortcut) {
                    string startProg = Environment.GetFolderPath(Environment.SpecialFolder.Programs);
                    string folder = Path.Combine(startProg, AppName);
                    Directory.CreateDirectory(folder);
                    CreateShortcut(Path.Combine(folder, AppName + ".lnk"), exePath, installDir, icoPath, AppName + " — Native Local LLM Workstation");
                    CreateShortcut(Path.Combine(folder, "Uninstall " + AppName + ".lnk"), uninstPath, installDir, icoPath, "Uninstall " + AppName);
                }

                report(92, "Registering in Windows Installed Apps & Wake Protocol...");
                using (RegistryKey key = Registry.CurrentUser.CreateSubKey(RegKey)) {
                    if (key != null) {
                        key.SetValue("DisplayName", AppName);
                        key.SetValue("DisplayVersion", Version);
                        key.SetValue("Publisher", "ForgeLlama Studio");
                        key.SetValue("InstallLocation", installDir);
                        key.SetValue("DisplayIcon", File.Exists(icoPath) ? icoPath : exePath);
                        key.SetValue("UninstallString", "\"" + uninstPath + "\"");
                        key.SetValue("NoModify", 1, RegistryValueKind.DWord);
                        key.SetValue("NoRepair", 1, RegistryValueKind.DWord);
                        key.SetValue("EstimatedSize", 14500, RegistryValueKind.DWord);
                    }
                }
                try {
                    using (RegistryKey pk = Registry.CurrentUser.CreateSubKey(ProtoKey)) {
                        if (pk != null) {
                            pk.SetValue("", "URL:ForgeLlama Studio Protocol");
                            pk.SetValue("URL Protocol", "");
                        }
                    }
                    using (RegistryKey ik = Registry.CurrentUser.CreateSubKey(ProtoKey + @"\DefaultIcon")) {
                        if (ik != null) ik.SetValue("", "\"" + exePath + "\",0");
                    }
                    using (RegistryKey ck = Registry.CurrentUser.CreateSubKey(ProtoKey + @"\shell\open\command")) {
                        if (ck != null) ck.SetValue("", "\"" + exePath + "\" --background-wake \"%1\"");
                    }
                } catch { }
            }

            report(100, "Installation complete!");

            if (launchAfter && onProgress == null) {
                LaunchInstalledApp(installDir);
            }
        }

        private static void CreateShortcut(string lnkPath, string targetPath, string workDir, string iconPath, string desc) {
            try {
                Type t = Type.GetTypeFromProgID("WScript.Shell");
                object shell = Activator.CreateInstance(t);
                object sc = t.InvokeMember("CreateShortcut", BindingFlags.InvokeMethod, null, shell, new object[] { lnkPath });
                Type st = sc.GetType();
                st.InvokeMember("TargetPath", BindingFlags.SetProperty, null, sc, new object[] { targetPath });
                st.InvokeMember("WorkingDirectory", BindingFlags.SetProperty, null, sc, new object[] { workDir });
                st.InvokeMember("Description", BindingFlags.SetProperty, null, sc, new object[] { desc });
                if (File.Exists(iconPath)) {
                    st.InvokeMember("IconLocation", BindingFlags.SetProperty, null, sc, new object[] { iconPath + ",0" });
                }
                st.InvokeMember("Save", BindingFlags.InvokeMethod, null, sc, null);
            } catch { }
        }
    }

    class SetupForm : Form {
        private TextBox _txtInstallDir;
        private TextBox _txtModelsDir;
        private Label _lblInstallFree;
        private Label _lblModelsFree;
        private Label _lblHwDetect;
        private CheckBox _chkAutoEngine;
        private CheckBox _chkDesktop;
        private CheckBox _chkStartMenu;
        private CheckBox _chkLaunch;
        private ProgressBar _progress;
        private Label _lblStatus;
        private Button _btnInstall;
        private Button _btnCancel;
        private bool _done = false;

        public SetupForm(string initialDir, string initialModels) {
            Text = "ForgeLlama Studio Setup";
            Size = new Size(572, 502);
            FormBorderStyle = FormBorderStyle.FixedDialog;
            MaximizeBox = false;
            StartPosition = FormStartPosition.CenterScreen;
            BackColor = Color.FromArgb(11, 13, 19);
            ForeColor = Color.FromArgb(238, 240, 246);
            Font = new Font("Segoe UI", 9.5f);

            try { Icon = Icon.ExtractAssociatedIcon(Application.ExecutablePath); } catch { }

            Panel header = new Panel();
            header.Dock = DockStyle.Top;
            header.Height = 86;
            header.BackColor = Color.FromArgb(14, 18, 29);
            Controls.Add(header);

            int titleX = 24;
            try {
                if (Icon != null) {
                    PictureBox pb = new PictureBox();
                    pb.Image = new Icon(Icon, 48, 48).ToBitmap();
                    pb.SizeMode = PictureBoxSizeMode.Zoom;
                    pb.Location = new Point(22, 19);
                    pb.Size = new Size(46, 46);
                    header.Controls.Add(pb);
                    titleX = 78;
                }
            } catch { }

            Label lblTitle = new Label();
            lblTitle.Text = "FORGELLAMA STUDIO";
            lblTitle.Font = new Font("Segoe UI", 14f, FontStyle.Bold);
            lblTitle.ForeColor = Color.White;
            lblTitle.Location = new Point(titleX, 18);
            lblTitle.AutoSize = true;
            header.Controls.Add(lblTitle);

            Label lblSub = new Label();
            lblSub.Text = "Native Local AI Workstation for llama.cpp  ·  " + InstallerCore.ArchLabel + "  ·  v" + InstallerCore.Version;
            lblSub.Font = new Font("Segoe UI", 9.2f);
            lblSub.ForeColor = Color.FromArgb(148, 163, 184);
            lblSub.Location = new Point(titleX, 48);
            lblSub.AutoSize = true;
            header.Controls.Add(lblSub);

            Panel line = new Panel();
            line.Dock = DockStyle.Bottom;
            line.Height = 1;
            line.BackColor = Color.FromArgb(40, 46, 66);
            header.Controls.Add(line);

            int y = 104;
            Label lblDir = MakeFieldLabel("Install Location (choose any folder on any drive)", 24, y);
            Controls.Add(lblDir);
            _lblInstallFree = MakeFreeLabel(380, y);
            Controls.Add(_lblInstallFree);

            y += 22;
            _txtInstallDir = MakeTextBox(string.IsNullOrEmpty(initialDir) ? InstallerCore.DefaultInstallDir() : initialDir, 24, y, 404);
            _txtInstallDir.TextChanged += delegate { UpdateFreeLabels(); };
            Controls.Add(_txtInstallDir);

            Button btnBrowseInstall = MakeSecondaryBtn("Browse...", 436, y - 1, 92, 28);
            btnBrowseInstall.Click += delegate { PickFolder(_txtInstallDir, "Choose where to install ForgeLlama Studio"); };
            Controls.Add(btnBrowseInstall);

            y += 46;
            Label lblMod = MakeFieldLabel("Models Storage Folder (existing GGUF folder or new path)", 24, y);
            Controls.Add(lblMod);
            _lblModelsFree = MakeFreeLabel(380, y);
            Controls.Add(_lblModelsFree);

            y += 22;
            _txtModelsDir = MakeTextBox(string.IsNullOrEmpty(initialModels) ? InstallerCore.DefaultModelsDir() : initialModels, 24, y, 404);
            _txtModelsDir.TextChanged += delegate { UpdateFreeLabels(); };
            Controls.Add(_txtModelsDir);

            Button btnBrowseModels = MakeSecondaryBtn("Browse...", 436, y - 1, 92, 28);
            btnBrowseModels.Click += delegate { PickFolder(_txtModelsDir, "Choose folder for storing GGUF models"); };
            Controls.Add(btnBrowseModels);

            y += 40;
            Panel hwBox = new Panel();
            hwBox.Location = new Point(24, y);
            hwBox.Size = new Size(504, 34);
            hwBox.BackColor = Color.FromArgb(18, 24, 38);
            Controls.Add(hwBox);

            _lblHwDetect = new Label();
            _lblHwDetect.Text = "Detecting GPU & compatible llama.cpp + CUDA runtime...";
            _lblHwDetect.ForeColor = Color.FromArgb(125, 211, 252);
            _lblHwDetect.Font = new Font("Segoe UI", 8.5f, FontStyle.Bold);
            _lblHwDetect.Location = new Point(10, 8);
            _lblHwDetect.Size = new Size(484, 18);
            hwBox.Controls.Add(_lblHwDetect);

            y += 42;
            _chkAutoEngine = MakeCheck("Auto-install compatible llama.cpp + GPU/CUDA Runtime (cudart) if missing", true, 24, y);
            Controls.Add(_chkAutoEngine);
            y += 26;
            _chkDesktop = MakeCheck("Create Desktop Shortcut (ForgeLlama Studio)", true, 24, y);
            Controls.Add(_chkDesktop);
            y += 26;
            _chkStartMenu = MakeCheck("Create Start Menu Shortcut & Uninstaller", true, 24, y);
            Controls.Add(_chkStartMenu);
            y += 26;
            _chkLaunch = MakeCheck("Launch ForgeLlama Studio when installation completes", true, 24, y);
            Controls.Add(_chkLaunch);

            y += 38;
            _lblStatus = new Label();
            _lblStatus.Text = "Ready to install. No administrator privileges required for user folders.";
            _lblStatus.ForeColor = Color.FromArgb(148, 163, 184);
            _lblStatus.Location = new Point(24, y);
            _lblStatus.Size = new Size(504, 20);
            Controls.Add(_lblStatus);

            y += 22;
            _progress = new ProgressBar();
            _progress.Location = new Point(24, y);
            _progress.Size = new Size(504, 10);
            _progress.Minimum = 0;
            _progress.Maximum = 100;
            Controls.Add(_progress);

            y += 24;
            _btnCancel = MakeSecondaryBtn("Cancel", 306, y, 96, 34);
            _btnCancel.Click += delegate { Close(); };
            Controls.Add(_btnCancel);

            _btnInstall = new Button();
            _btnInstall.Text = "Install";
            _btnInstall.Location = new Point(410, y);
            _btnInstall.Size = new Size(118, 34);
            _btnInstall.FlatStyle = FlatStyle.Flat;
            _btnInstall.FlatAppearance.BorderSize = 0;
            _btnInstall.BackColor = Color.FromArgb(99, 102, 241);
            _btnInstall.ForeColor = Color.White;
            _btnInstall.Font = new Font("Segoe UI", 9.5f, FontStyle.Bold);
            _btnInstall.Cursor = Cursors.Hand;
            _btnInstall.Click += OnInstallClick;
            Controls.Add(_btnInstall);

            UpdateFreeLabels();
            string mdirInit = _txtModelsDir.Text;
            Thread hwThread = new Thread(delegate() {
                string summary = InstallerCore.DetectHardwareRuntimeSummary(mdirInit);
                try {
                    if (!IsDisposed) {
                        BeginInvoke((Action)delegate {
                            _lblHwDetect.Text = summary;
                            if (summary.StartsWith("✓")) _lblHwDetect.ForeColor = Color.FromArgb(52, 211, 153);
                        });
                    }
                } catch { }
            });
            hwThread.IsBackground = true;
            hwThread.Start();
        }

        private Label MakeFieldLabel(string text, int x, int y) {
            Label l = new Label();
            l.Text = text;
            l.ForeColor = Color.FromArgb(203, 213, 225);
            l.Font = new Font("Segoe UI", 9f, FontStyle.Bold);
            l.Location = new Point(x, y);
            l.AutoSize = true;
            return l;
        }

        private Label MakeFreeLabel(int x, int y) {
            Label l = new Label();
            l.ForeColor = Color.FromArgb(52, 211, 153);
            l.Font = new Font("Consolas", 8.5f);
            l.Location = new Point(x, y + 1);
            l.Size = new Size(148, 18);
            l.TextAlign = ContentAlignment.MiddleRight;
            return l;
        }

        private TextBox MakeTextBox(string val, int x, int y, int w) {
            TextBox tb = new TextBox();
            tb.Text = val;
            tb.Location = new Point(x, y);
            tb.Size = new Size(w, 26);
            tb.BackColor = Color.FromArgb(19, 23, 34);
            tb.ForeColor = Color.White;
            tb.BorderStyle = BorderStyle.FixedSingle;
            tb.Font = new Font("Consolas", 9.2f);
            return tb;
        }

        private Button MakeSecondaryBtn(string text, int x, int y, int w, int h) {
            Button b = new Button();
            b.Text = text;
            b.Location = new Point(x, y);
            b.Size = new Size(w, h);
            b.FlatStyle = FlatStyle.Flat;
            b.FlatAppearance.BorderColor = Color.FromArgb(51, 59, 82);
            b.BackColor = Color.FromArgb(23, 27, 40);
            b.ForeColor = Color.FromArgb(226, 232, 240);
            b.Cursor = Cursors.Hand;
            return b;
        }

        private CheckBox MakeCheck(string text, bool chk, int x, int y) {
            CheckBox cb = new CheckBox();
            cb.Text = text;
            cb.Checked = chk;
            cb.Location = new Point(x, y);
            cb.AutoSize = true;
            cb.ForeColor = Color.FromArgb(203, 213, 225);
            return cb;
        }

        private void PickFolder(TextBox target, string desc) {
            using (FolderBrowserDialog fbd = new FolderBrowserDialog()) {
                fbd.Description = desc;
                if (Directory.Exists(target.Text)) fbd.SelectedPath = target.Text;
                if (fbd.ShowDialog(this) == DialogResult.OK) {
                    target.Text = fbd.SelectedPath;
                }
            }
        }

        private void UpdateFreeLabels() {
            _lblInstallFree.Text = InstallerCore.GetDriveFreeLabel(_txtInstallDir.Text);
            _lblModelsFree.Text = InstallerCore.GetDriveFreeLabel(_txtModelsDir.Text);
        }

        private void OnInstallClick(object sender, EventArgs e) {
            if (_done) { Close(); return; }
            string dir = _txtInstallDir.Text.Trim();
            string mdir = _txtModelsDir.Text.Trim();
            if (string.IsNullOrEmpty(dir)) {
                MessageBox.Show(this, "Please select an installation directory.", "ForgeLlama Studio Setup", MessageBoxButtons.OK, MessageBoxIcon.Warning);
                return;
            }
            _btnInstall.Enabled = false;
            _btnCancel.Enabled = false;
            bool desk = _chkDesktop.Checked;
            bool sm = _chkStartMenu.Checked;
            bool launch = _chkLaunch.Checked;
            bool autoEng = _chkAutoEngine.Checked;

            Thread t = new Thread(delegate() {
                try {
                    InstallerCore.RunInstall(dir, mdir, desk, sm, false, autoEng, delegate(int pct, string msg) {
                        BeginInvoke((Action)delegate {
                            _progress.Value = Math.Max(0, Math.Min(100, pct));
                            _lblStatus.Text = msg;
                        });
                    });
                    BeginInvoke((Action)delegate {
                        _done = true;
                        _lblStatus.ForeColor = Color.FromArgb(52, 211, 153);
                        _lblStatus.Text = "ForgeLlama Studio installed cleanly to " + dir;
                        _btnInstall.BackColor = Color.FromArgb(16, 185, 129);
                        _btnInstall.Text = "Finish";
                        _btnInstall.Enabled = true;
                        if (launch) {
                            try {
                                InstallerCore.LaunchInstalledApp(dir);
                            } catch (Exception lex) {
                                MessageBox.Show(this, "ForgeLlama Studio was installed, but could not launch automatically:\n\n" + lex.Message, "ForgeLlama Studio Setup", MessageBoxButtons.OK, MessageBoxIcon.Warning);
                            }
                            Close();
                        }
                    });
                } catch (Exception ex) {
                    BeginInvoke((Action)delegate {
                        _lblStatus.ForeColor = Color.FromArgb(248, 113, 113);
                        _lblStatus.Text = "Error: " + ex.Message;
                        _btnInstall.Enabled = true;
                        _btnCancel.Enabled = true;
                    });
                }
            });
            t.IsBackground = true;
            t.Start();
        }
    }
}
