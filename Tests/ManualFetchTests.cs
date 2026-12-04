using Xunit;

namespace VuluLauncher.Tests
{
    /// <summary>Gömülü tarayıcının yakaladığı adres bekleyen dosyalardan birine mi ait.</summary>
    public class ManualFetchTests
    {
        private static readonly ManualDownload[] Pending =
        {
            new("Folios", "https://www.curseforge.com/minecraft/mc-mods/folios/files/7000001", "mods", "folios-1.2.0.jar", FileId: "7000001"),
            new("Shader", "https://www.curseforge.com/minecraft/shaders/x/files/7000002", "shaderpacks", "Complementary Reimagined r5.zip", FileId: "7000002"),
        };

        [Theory]
        [InlineData("https://www.curseforge.com/api/v1/mods/123/files/7000001/download", "7000001")]
        [InlineData("https://curseforge.com/api/v1/mods/123/files/7000001/download/", "7000001")]
        [InlineData("https://edge.forgecdn.net/files/7000/2/Complementary%20Reimagined%20r5.zip", "7000002")]
        [InlineData("https://mediafilez.forgecdn.net/files/7000/1/FOLIOS-1.2.0.jar", "7000001")]
        public void MatchesPendingFile(string url, string fileId)
        {
            Assert.Equal(fileId, LauncherApp.ManualFetchTarget(Pending, url)?.FileId);
        }

        [Theory]
        [InlineData("https://www.curseforge.com/api/v1/mods/123/files/9999999/download")]   // bekleyen dosya değil
        [InlineData("http://www.curseforge.com/api/v1/mods/123/files/7000001/download")]    // https değil
        [InlineData("https://evil.example/files/7000/1/folios-1.2.0.jar")]                  // başka sunucu
        [InlineData("https://forgecdn.net.evil.example/files/folios-1.2.0.jar")]
        [InlineData("https://edge.forgecdn.net/files/7000/1/other.jar")]
        [InlineData("https://www.curseforge.com/minecraft/mc-mods/folios/files/7000001")]   // sayfa, dosya değil
        public void IgnoresOtherAddresses(string url)
        {
            Assert.Null(LauncherApp.ManualFetchTarget(Pending, url));
        }
    }
}
