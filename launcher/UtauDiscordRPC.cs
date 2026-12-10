using System;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Threading;
using System.Windows.Forms;
using Microsoft.Win32;

namespace UtauDiscordRPC
{
    static class Program
    {
        private const string MutexName = "Local\\UtauDiscordRPC_Tray_SingleInstance_v1";

        [STAThread]
        static void Main(string[] args)
        {
            bool stopOnly = false;
            bool launchUtau = false;

            foreach (string arg in args)
            {
                if (string.Equals(arg, "--stop", StringComparison.OrdinalIgnoreCase)) stopOnly = true;
                if (string.Equals(arg, "--launch-utau", StringComparison.OrdinalIgnoreCase)) launchUtau = true;
            }

            if (stopOnly)
            {
                StopExistingInstances();
                return;
            }

            if (launchUtau)
            {
                TryLaunchUtau();
            }

            bool createdNew;
            using (var mutex = new Mutex(true, MutexName, out createdNew))
            {
                if (!createdNew)
                {
                    // Already running in the tray
                    return;
                }

                Application.EnableVisualStyles();
                Application.SetCompatibleTextRenderingDefault(false);
                Application.Run(new TrayAppContext());
            }
        }

        private static string GetDataDir()
        {
            string appData = Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData);
            string dir = Path.Combine(appData, "UtauDiscordRPC");
            try { Directory.CreateDirectory(dir); } catch { }
            return dir;
        }

        internal static void TryLaunchUtau()
        {
            try
            {
                var running = Process.GetProcessesByName("pake-utau");
                if (running != null && running.Length > 0) return;

                string utauExe = @"C:\Program Files\Utau\pake-utau.exe";
                if (File.Exists(utauExe))
                {
                    Process.Start(new ProcessStartInfo
                    {
                        FileName = utauExe,
                        UseShellExecute = true
                    });
                }
            }
            catch { }
        }

        private static void KillProcessTree(int pid)
        {
            try
            {
                var psi = new ProcessStartInfo
                {
                    FileName = "taskkill.exe",
                    Arguments = "/PID " + pid + " /T /F",
                    CreateNoWindow = true,
                    UseShellExecute = false
                };
                using (var p = Process.Start(psi))
                {
                    if (p != null) p.WaitForExit(3000);
                }
            }
            catch { }
        }

        private static void StopExistingInstances()
        {
            int selfPid = Process.GetCurrentProcess().Id;

            // Stop any running tray launcher processes
            try
            {
                foreach (var proc in Process.GetProcessesByName("UtauDiscordRPC"))
                {
                    if (proc.Id != selfPid)
                    {
                        KillProcessTree(proc.Id);
                    }
                }
            }
            catch { }

            // Stop Node RPC PID if recorded
            try
            {
                string pidFile = Path.Combine(GetDataDir(), "utau-rpc.pid");
                if (File.Exists(pidFile))
                {
                    int nodePid;
                    if (int.TryParse(File.ReadAllText(pidFile).Trim(), out nodePid) && nodePid > 0)
                    {
                        KillProcessTree(nodePid);
                    }
                    try { File.Delete(pidFile); } catch { }
                }
            }
            catch { }

            // Clean up AGY priority override flag so Agy RPC can resume
            try
            {
                string userProfile = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
                string overrideFile = Path.Combine(userProfile, ".gemini", "agy-discord-rpc", "priority-override.json");
                if (File.Exists(overrideFile))
                {
                    File.Delete(overrideFile);
                }
            }
            catch { }
        }
    }

    sealed class TrayAppContext : ApplicationContext
    {
        private readonly string _installDir;
        private readonly string _dataDir;
        private readonly NotifyIcon _trayIcon;
        private readonly System.Windows.Forms.Timer _watchTimer;
        private Process _nodeProc;
        private bool _exiting;
        private DateTime _lastStartAttempt = DateTime.MinValue;

        public TrayAppContext()
        {
            _installDir = AppDomain.CurrentDomain.BaseDirectory;
            _dataDir = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "UtauDiscordRPC");
            try { Directory.CreateDirectory(_dataDir); } catch { }

            Icon appIcon = SystemIcons.Application;
            try
            {
                Icon extracted = Icon.ExtractAssociatedIcon(Application.ExecutablePath);
                if (extracted != null) appIcon = extracted;
            }
            catch { }

            var menu = new ContextMenuStrip();

            var titleItem = new ToolStripMenuItem("Utau Discord RPC")
            {
                Enabled = false
            };
            menu.Items.Add(titleItem);
            menu.Items.Add(new ToolStripSeparator());

            menu.Items.Add("Open Utau", null, (s, e) => Program.TryLaunchUtau());
            menu.Items.Add("Edit Config (config.json)", null, (s, e) => OpenFileInNotepad(Path.Combine(_dataDir, "config.json")));
            menu.Items.Add("View Log (utau-rpc.log)", null, (s, e) => OpenFileInNotepad(Path.Combine(_dataDir, "utau-rpc.log")));
            menu.Items.Add("Restart RPC", null, (s, e) => RestartNode());
            menu.Items.Add(new ToolStripSeparator());
            menu.Items.Add("Exit", null, (s, e) => ShutdownAndExit());

            _trayIcon = new NotifyIcon
            {
                Icon = appIcon,
                Text = "Utau Discord Rich Presence",
                ContextMenuStrip = menu,
                Visible = true
            };
            _trayIcon.DoubleClick += (s, e) => Program.TryLaunchUtau();

            SystemEvents.SessionEnding += OnSessionEnding;

            StartNode();

            _watchTimer = new System.Windows.Forms.Timer { Interval = 5000 };
            _watchTimer.Tick += (s, e) =>
            {
                if (_exiting) return;
                if (_nodeProc == null || _nodeProc.HasExited)
                {
                    if ((DateTime.UtcNow - _lastStartAttempt).TotalSeconds >= 5)
                    {
                        StartNode();
                    }
                }
            };
            _watchTimer.Start();
        }

        private string FindNodeExe()
        {
            string[] candidates = new[]
            {
                Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles), "nodejs", "node.exe"),
                Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFilesX86), "nodejs", "node.exe"),
                Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Programs", "nodejs", "node.exe")
            };

            foreach (string c in candidates)
            {
                if (File.Exists(c)) return c;
            }

            return "node.exe";
        }

        private void StartNode()
        {
            _lastStartAttempt = DateTime.UtcNow;
            string scriptPath = Path.Combine(_installDir, "src", "index.js");
            if (!File.Exists(scriptPath))
            {
                MessageBox.Show(
                    "Could not find src\\index.js in:\n" + _installDir,
                    "Utau Discord RPC",
                    MessageBoxButtons.OK,
                    MessageBoxIcon.Error
                );
                return;
            }

            try
            {
                var psi = new ProcessStartInfo
                {
                    FileName = FindNodeExe(),
                    Arguments = "\"" + scriptPath + "\" --data-dir \"" + _dataDir + "\"",
                    WorkingDirectory = _installDir,
                    CreateNoWindow = true,
                    UseShellExecute = false
                };
                _nodeProc = Process.Start(psi);
            }
            catch (Exception ex)
            {
                MessageBox.Show(
                    "Failed to start Node.js for Utau Discord RPC:\n" + ex.Message + "\n\nPlease make sure Node.js is installed.",
                    "Utau Discord RPC",
                    MessageBoxButtons.OK,
                    MessageBoxIcon.Error
                );
            }
        }

        private void StopNode()
        {
            if (_nodeProc != null)
            {
                try
                {
                    if (!_nodeProc.HasExited)
                    {
                        var psi = new ProcessStartInfo
                        {
                            FileName = "taskkill.exe",
                            Arguments = "/PID " + _nodeProc.Id + " /T /F",
                            CreateNoWindow = true,
                            UseShellExecute = false
                        };
                        using (var p = Process.Start(psi))
                        {
                            if (p != null) p.WaitForExit(3000);
                        }
                    }
                }
                catch { }
                try { _nodeProc.Dispose(); } catch { }
                _nodeProc = null;
            }

            // Clean up PID and AGY priority override file on clean exit
            try
            {
                string pidFile = Path.Combine(_dataDir, "utau-rpc.pid");
                if (File.Exists(pidFile)) File.Delete(pidFile);
            }
            catch { }

            try
            {
                string userProfile = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
                string overrideFile = Path.Combine(userProfile, ".gemini", "agy-discord-rpc", "priority-override.json");
                if (File.Exists(overrideFile)) File.Delete(overrideFile);
            }
            catch { }
        }

        private void RestartNode()
        {
            StopNode();
            StartNode();
        }

        private void OpenFileInNotepad(string filePath)
        {
            try
            {
                if (!File.Exists(filePath))
                {
                    string bundled = Path.Combine(_installDir, Path.GetFileName(filePath));
                    if (File.Exists(bundled))
                    {
                        File.Copy(bundled, filePath, false);
                    }
                    else
                    {
                        File.WriteAllText(filePath, "");
                    }
                }
                Process.Start(new ProcessStartInfo
                {
                    FileName = "notepad.exe",
                    Arguments = "\"" + filePath + "\"",
                    UseShellExecute = true
                });
            }
            catch { }
        }

        private void OnSessionEnding(object sender, SessionEndingEventArgs e)
        {
            ShutdownAndExit();
        }

        private void ShutdownAndExit()
        {
            if (_exiting) return;
            _exiting = true;
            try { _watchTimer.Stop(); } catch { }
            try { SystemEvents.SessionEnding -= OnSessionEnding; } catch { }
            StopNode();
            try
            {
                _trayIcon.Visible = false;
                _trayIcon.Dispose();
            }
            catch { }
            ExitThread();
        }
    }
}
