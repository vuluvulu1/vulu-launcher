// Kullanım: dotnet run -- <kök> <sürüm> <kullanıcı> <java> <ramMb> [forge:<v>|neoforge:<v>]
// <kök>/minecraft_core altında CmlLib ile kurar (C# launcher'daki gibi yalnız boyut denetimi) ve argv'yi satır satır yazar.
// Yükleyici verilirse <sürüm> MC sürümüdür; Forge/NeoForge CmlLib.Core.Installer.Forge 2.0.0 ile (C# launcher'daki gibi) kurulur.
using CmlLib.Core;
using CmlLib.Core.Installer.Forge;
using CmlLib.Core.Installer.Forge.Versions;
using CmlLib.Core.Installer.NeoForge;
using CmlLib.Core.Auth;
using CmlLib.Core.FileExtractors;
using CmlLib.Core.ProcessBuilder;

if (args.Length < 5) { Console.Error.WriteLine("kullanım: <kök> <sürüm> <kullanıcı> <java> <ramMb>"); return 2; }
string root = args[0], version = args[1], user = args[2], java = args[3];
int ram = int.Parse(args[4]);
string core = Path.Combine(root, "minecraft_core");

var path = new MinecraftPath(Path.Combine(root, "instances", version))
{
    Assets = Path.Combine(core, "assets"),
    Library = Path.Combine(core, "libraries"),
    Versions = Path.Combine(core, "versions"),
    Runtime = Path.Combine(core, "runtime"),
};
var parameters = MinecraftLauncherParameters.CreateDefault(path, new HttpClient());
var javaExtractor = parameters.FileExtractors?.OfType<JavaFileExtractor>().FirstOrDefault();
if (javaExtractor != null) parameters.FileExtractors!.Remove(javaExtractor);
if (parameters.GameInstaller is CmlLib.Core.Installers.GameInstallerBase installer)
{
    installer.CheckFileSize = true;
    installer.CheckFileChecksum = false;
}
var launcher = new MinecraftLauncher(parameters);

var option = new MLaunchOption
{
    MaximumRamMb = ram,
    Session = MSession.CreateOfflineSession(user),
    JavaPath = java,
    ExtraJvmArguments = MLaunchOption.DefaultExtraJvmArguments
        .Append(MArgument.FromCommandLine("-Duser.language=en -Duser.country=US"))
        .Append(MArgument.FromCommandLine("-Doshi.os.windows.hkeyperfdata=false -Doshi.os.windows.perfproc.disabled=true")),
};
if (args.Length >= 6)
{
    var (loader, lv) = (args[5].Split(':')[0], args[5].Split(':')[1]);
    var opts = new ForgeInstallOptions { JavaPath = java };
    if (loader == "forge")
        version = await new ForgeInstaller(launcher).Install(version, lv, opts);
    else if (loader == "neoforge" && version == "1.20.1")
    {
        // C# launcher'daki LegacyNeoForge.CreateVersion ile aynı
        string full = $"{version}-{lv}";
        var fv = new ForgeVersion(version, lv)
        {
            Files = new[] { new ForgeVersionFile { Type = "installer", DirectUrl = $"https://maven.neoforged.net/releases/net/neoforged/forge/{full}/forge-{full}-installer.jar" } }
        };
        version = await new ForgeInstaller(launcher).Install(fv, opts);
    }
    else if (loader == "neoforge")
        version = await new NeoForgeInstaller(launcher).Install(version, lv, opts);
    else { Console.Error.WriteLine($"bilinmeyen yükleyici: {loader}"); return 2; }
}
var process = await launcher.InstallAndBuildProcessAsync(version, option);
var si = process.StartInfo;
Console.WriteLine(si.FileName);
var list = si.ArgumentList.Count > 0 ? si.ArgumentList.ToList() : Split(si.Arguments);
foreach (var a in list) Console.WriteLine(a);
return 0;

// Windows/.NET komut satırı kuralları (çift tırnak gruplar, \" kaçış).
static List<string> Split(string s)
{
    var res = new List<string>();
    var cur = new System.Text.StringBuilder();
    bool inQ = false, any = false;
    for (int i = 0; i < s.Length; i++)
    {
        char c = s[i];
        if (c == '\\' && i + 1 < s.Length && s[i + 1] == '"') { cur.Append('"'); i++; any = true; }
        else if (c == '"') { inQ = !inQ; any = true; }
        else if (c == ' ' && !inQ) { if (any || cur.Length > 0) { res.Add(cur.ToString()); cur.Clear(); any = false; } }
        else { cur.Append(c); any = true; }
    }
    if (any || cur.Length > 0) res.Add(cur.ToString());
    return res;
}
