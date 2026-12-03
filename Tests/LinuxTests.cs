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
    }
}
