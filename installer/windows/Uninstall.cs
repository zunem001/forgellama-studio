using System;
using System.Diagnostics;
using System.IO;
using System.Windows.Forms;
using Microsoft.Win32;

namespace ForgeLlamaUninstall {
    static class Program {
        const string AppName = "ForgeLlama Studio";
        const string RegKey = @"Software\Microsoft\Windows\CurrentVersion\Uninstall\ForgeLlamaStudio";

        [STAThread]
        static void Main(string[] args) {
            bool silent = false;
            for (int i = 0; i < args.Length; i++) {
                if (args[i].Equals("--silent", StringComparison.OrdinalIgnoreCase) || args[i].Equals("/S", StringComparison.OrdinalIgnoreCase)) silent = true;
            }
            if (!silent) {
                DialogResult res = MessageBox.Show(
                    "Remove ForgeLlama Studio from this computer?\n\nYour downloaded GGUF models will NOT be deleted.",
                    "Uninstall " + AppName,
                    MessageBoxButtons.YesNo,
                    MessageBoxIcon.Question);
                if (res != DialogResult.Yes) return;
            }

            try {
                foreach (Process p in Process.GetProcessesByName("ForgeLlamaStudio")) {
                    try { p.Kill(); p.WaitForExit(2000); } catch { }
                }
            } catch { }

            string installDir = AppDomain.CurrentDomain.BaseDirectory;
            try {
                string desk = Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory);
                string deskLnk = Path.Combine(desk, AppName + ".lnk");
                if (File.Exists(deskLnk)) File.Delete(deskLnk);

                string startFolder = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Programs), AppName);
                if (Directory.Exists(startFolder)) Directory.Delete(startFolder, true);
            } catch { }

            try { Registry.CurrentUser.DeleteSubKeyTree(RegKey, false); } catch { }
            try { Registry.CurrentUser.DeleteSubKeyTree(@"Software\Classes\forgellama", false); } catch { }

            foreach (string fn in new string[] { "ForgeLlamaStudio.exe", "forgellama.ico", "install-defaults.json" }) {
                try {
                    string fp = Path.Combine(installDir, fn);
                    if (File.Exists(fp)) File.Delete(fp);
                } catch { }
            }

            // Schedule self-cleanup of Uninstall.exe and empty folder
            try {
                string cleanCmd = "/C ping 127.0.0.1 -n 2 > nul & del /F /Q \"" + Path.Combine(installDir, "Uninstall.exe") + "\" & rmdir \"" + installDir.TrimEnd('\\') + "\"";
                ProcessStartInfo psi = new ProcessStartInfo("cmd.exe", cleanCmd);
                psi.CreateNoWindow = true;
                psi.UseShellExecute = false;
                Process.Start(psi);
            } catch { }

            if (!silent) {
                MessageBox.Show(AppName + " has been uninstalled.\nYour downloaded models were kept safe.", AppName, MessageBoxButtons.OK, MessageBoxIcon.Information);
            }
        }
    }
}
