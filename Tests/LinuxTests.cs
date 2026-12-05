using Xunit;

namespace VuluLauncher.Tests
{
    /// <summary>Linux karşılıkları: bellek okuma ve kısayol argümanları.</summary>
    public class LinuxTests
    {
        [Fact]
        public void ReadsProcMeminfo()
        {
            string file = Path.GetTempFileName();
            try
            {
                File.WriteAllText(file, "MemTotal:       16303248 kB\nMemFree:         1000000 kB\nMemAvailable:    8151624 kB\nSwapTotal:       8388604 kB\nSwapFree:        4194302 kB\n");
                var status = MemoryCheck.ReadLinux(file);
                Assert.NotNull(status);
                Assert.Equal(15.55, status!.TotalGb, 2);
                Assert.Equal(11.77, status.AvailCommitGb, 2);   // kullanılabilir RAM + boş takas
                Assert.Equal(0, status.GrowableGb);
            }
            finally { File.Delete(file); }
        }

        [Fact]
        public void MissingMemAvailableGivesNull()
        {
            string file = Path.GetTempFileName();
            try
            {
                File.WriteAllText(file, "MemTotal: 1000 kB\n");
                Assert.Null(MemoryCheck.ReadLinux(file));
            }
            finally { File.Delete(file); }
        }

        [Fact]
        public void SplitsShortcutArguments()
        {
            Assert.Equal(new[] { "--play", "Benim Paketim" }, VuluShared.LinuxShell.SplitArgs("--play \"Benim Paketim\""));
            Assert.Equal(new[] { "--join", "mc.ornek.com:25565" }, VuluShared.LinuxShell.SplitArgs("  --join   mc.ornek.com:25565 "));
            Assert.Equal(new[] { "--play", "" }, VuluShared.LinuxShell.SplitArgs("--play \"\""));
        }

        [Fact]
        public void GameGetsNvidiaThreadedOptimizationsOff()
        {
            var info = new System.Diagnostics.ProcessStartInfo("java");
            info.Environment.Remove("__GL_THREADED_OPTIMIZATIONS");
            if (System.Environment.GetEnvironmentVariable("__GL_THREADED_OPTIMIZATIONS") != null) return;
            GameLauncher.ApplyLinuxGraphicsWorkarounds(info);
            Assert.Equal("0", info.Environment["__GL_THREADED_OPTIMIZATIONS"]);

            var own = new System.Diagnostics.ProcessStartInfo("java");
            own.Environment["__GL_THREADED_OPTIMIZATIONS"] = "1";
            GameLauncher.ApplyLinuxGraphicsWorkarounds(own);
            Assert.Equal("1", own.Environment["__GL_THREADED_OPTIMIZATIONS"]);
        }

        [Fact]
        public void GameGetsDisplayVariablesFromLauncherStartup()
        {
            string file = Path.GetTempFileName();
            try
            {
                File.WriteAllText(file, "HOME=/home/a\0WAYLAND_DISPLAY=wayland-1\0DISPLAY=:0\0");
                var startup = GameLauncher.ReadStartupEnvironment(file);
                Assert.Equal("wayland-1", startup!["WAYLAND_DISPLAY"]);

                // Gömülü tarayıcının launcher ortamına koyduğu değerler oyuna geçmez
                var info = new System.Diagnostics.ProcessStartInfo("java");
                info.Environment["WAYLAND_DISPLAY"] = "/proc/fake-display-to-prevent-wayland-initialization-by-gtk3";
                info.Environment["GDK_BACKEND"] = "x11";
                GameLauncher.ApplyLinuxGraphicsWorkarounds(info, startup);
                Assert.Equal("wayland-1", info.Environment["WAYLAND_DISPLAY"]);
                Assert.False(info.Environment.ContainsKey("GDK_BACKEND"));
            }
            finally { File.Delete(file); }
        }

        [Fact]
        public void HeadlessJavaIsSkipped()
        {
            string home = Path.Combine(Path.GetTempPath(), "vulu-java-" + Guid.NewGuid().ToString("N"));
            try
            {
                Directory.CreateDirectory(Path.Combine(home, "lib"));
                Assert.False(JavaManager.IsHeadless(home));                 // kitaplık bilgisi yok: dokunma
                File.WriteAllText(Path.Combine(home, "lib", "libawt_headless.so"), "");
                Assert.True(JavaManager.IsHeadless(home));                  // yalnızca ekransız
                File.WriteAllText(Path.Combine(home, "lib", "libawt_xawt.so"), "");
                Assert.False(JavaManager.IsHeadless(home));                 // tam Java
            }
            finally { Directory.Delete(home, true); }
        }
    }
}
