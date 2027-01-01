// Loaded by install.ps1 in Windows PowerShell 5.1 and PowerShell 7.
// Keep this source compatible with the .NET Framework C# 5 compiler.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.IO.Compression;
using System.Linq;
using System.Runtime.InteropServices;
using System.Runtime.Serialization;
using System.Runtime.Serialization.Json;
using System.Security.Cryptography;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading;
using System.Xml;

public sealed class WheelInstaller
{
    public const string CurrentVersion = "0.4.9";
    const string Product = "ResolveWheel/windows-v1";
    // Original ZIPs did not include a version in their receipts. Match the
    // installed image, never a directory name or the archive's filename.
    static readonly Dictionary<string, string> Images = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase) {
        {"9C80909DC0425E73DDB0BF43E1F29AAB019A97536E157FDF568BE7416A98B11E", "0.1.0"},
        {"2715EFE9F49B359E28F54E86548ACD5447481BAC17C1AB1D23BC83308C121911", "0.2.0"},
        {"90240B3B8EE676B219A8148F98CD0E1AE52A7F2D52EF113910724EDA376E4FD7", "0.2.1"},
        {"AAC8DF649D0C2A4041F48769F6D92F18AF4FD47C468754B186ED8312419AD3C5", "0.3.0"},
        {"7D59602B4F0B4CA0B94C75A3D4574F33BC17F698BD955E790D8BD1BA6B0A327A", "0.4.0"},
        {"34590703CEEC0B0D1E767F31076639BCD73CA3D8A9BC1EA45446D5BA79F63007", "0.4.1"},
        {"B25EC080999C553E725D76DD5A268F171F3A1DA9AF0F55A3B750CDF83380047B", "0.4.2"},
        {"E7AA177209EE860AF13F24702D8FA3C8BD80338AA7D1CC2A5277040E8474A1E5", "0.4.3"},
        {"981CCCB00E24292FDD47A855ABEAF9F3FC07ACB77BFBDEAA703AE147DF4587C0", "0.4.4"},
        {"657E9AC3B6AB666BB4C4BB8BC2D5923A64E91EFDF2E49412CE563FD13C9E9BFA", "0.4.4"},
        {"01BECA51517FB31DB3E6B5CDDAFE1517A639D3ECA13874DFF233FEB570B1FF50", "0.4.5"},
        {"46EF53407E11784EF7B47D6F78E81418E1C845183E282097F85756E9E3F177DA", "0.4.6"},
        {"B6B4980793B1C5F9FC98E8E9F43D89218507794DC4BEC22189154E8198874926", "0.4.7"},
        {"2AB9B2E77E19B9F257EE8DBFE8451783CBCB2030B0327E7DC80930E5ECAD28D9", "0.4.8"}
    };

    // Permit only intact release archives. Read just the five or seven product
    // files, never extract arbitrary entries or execute an old installer.
    static readonly Dictionary<string, string> Archives = new Dictionary<string, string> {
        {"AE29FCCF8E3B72C2527210BCF501B6D132FF65E2F7807A9189BE3C0E6624FCF5", "0.1.0"},
        {"3B5CADE4CE647887A28BB6A069570EEF088E481E964888B6513E0209137EE7DA", "0.2.0"},
        {"BDF9D4184DA596C3A3BEAF17F8482B40EC4ACA867D00693A4571C7302551209F", "0.2.1"},
        {"C2123950424D445373A3F79B97E21D54AFD7E21B630450717AF4AA4AF3D10D29", "0.3.0"},
        {"234CC2A829E6F8255710EE2701FFE04F03128FB55F2FD1877FA34A4F549AAC36", "0.4.0"},
        {"046F917FA1734C9A5CA6F98889659F5995256F5B5BAF878F5F9E95F2ACEF51D0", "0.4.1"},
        {"D6367C9AE20167BA40404589E7BF85653832D5C74FD2CF8947DFDDC0735E35D5", "0.4.2"},
        {"1FD16C36EB4A6639EC53369C54228B1C9EEA77729760C2738D13A4B1AFF1B13A", "0.4.3"},
        {"1E879E46E1289DF87F62BFFA63BB44CFE6B3CC086B54E36EFD6C41FB9693BC01", "0.4.4"},
        {"E4081303E7F9F45C54BC37F781C7AF598A9C22F93A1FEECCBD370837903558DD", "0.4.4"},
        {"ADE33471A2254B622B26A222459F38D87EB1FA2548C8B9C7A39D93B5155DAD63", "0.4.5"},
        {"58CBE12C1BD0FF28F38CB701BFD811A7819275D84F92FD3AA69FA6B02081C0D4", "0.4.6"},
        {"EBE8624156E4D03A98EB43E2BC8FE3B7E9AA9DC33662016EB8669A2AC321490F", "0.4.7"},
        {"44A237525AD24C19A25FF9363ADEF781C3EB05F79F796A3BB2DAF633BD14FFC7", "0.4.8"}
    };

    [DataContract]
    sealed class Manifest {
        [DataMember] public string product = Product;
        [DataMember(EmitDefaultValue=false)] public string version;
        [DataMember] public Hashes hashes = new Hashes();
        [DataMember(EmitDefaultValue=false)] public string originalFolder;
        [DataMember(EmitDefaultValue=false)] public string originalHash;
        [DataMember(EmitDefaultValue=false)] public string compatibleHash;
    }

    [DataContract]
    sealed class Hashes {
        [DataMember] public string wheel { get; set; }
        [DataMember] public string bridge { get; set; }
        [DataMember(EmitDefaultValue=false)] public string templates { get; set; }
        [DataMember(EmitDefaultValue=false)] public string insert { get; set; }
        [DataMember] public string start { get; set; }
        [DataMember] public string options { get; set; }
        [DataMember] public string startup { get; set; }

        public string Get(string id) { return (string)typeof(Hashes).GetProperty(id).GetValue(this, null); }
        public void Set(string id, string hash) { typeof(Hashes).GetProperty(id).SetValue(this, hash, null); }
    }

    // All paths come from here. Neither receipts nor archives supply destinations.
    static readonly Dictionary<string, string> Sources = new Dictionary<string, string> {
        {"wheel", "target/release/ResolveWheel.exe"}, {"bridge", "bridge/resolve.py"},
        {"templates", "bridge/templates.py"}, {"insert", "bridge/insert.py"},
        {"start", "bridge/Utility/ResolveWheel Start.py"},
        {"options", "bridge/Utility/ResolveWheel Settings.py"},
        {"startup", "bridge/ResolveWheel.scriptlib"}
    };
    static bool Module(string id) { return id == "templates" || id == "insert"; }
    static bool Five(string version) { return new Version(version) < new Version(0, 4, 0); }

    readonly string app = Path.Combine(UserRoot("LOCALAPPDATA"), "ResolveWheel");
    readonly string scripts = Path.Combine(UserRoot("APPDATA"), @"Blackmagic Design\DaVinci Resolve\Support\Fusion\Scripts");
    readonly Action<string> log;
    string Receipt { get { return Path.Combine(app, "install.manifest.json"); } }
    string Modules { get { return Path.Combine(app, "install.modules.sha256"); } }
    string Exe { get { return Path.Combine(app, "ResolveWheel.exe"); } }

    WheelInstaller(Action<string> output) { log = output; }

    static string UserRoot(string key) {
        string path = Environment.GetEnvironmentVariable(key);
        if (String.IsNullOrWhiteSpace(path) || !Regex.IsMatch(path, @"^(?:[A-Za-z]:[\\/]|\\\\[^\\]+\\[^\\]+)"))
            throw new IOException("无法确定当前用户的完整目录，请检查 " + key);
        return Path.GetFullPath(path);
    }

    string Destination(string id) {
        if (id == "wheel") return Exe;
        string src = Sources[id].Replace('/', '\\');
        if (Module(id) || id == "bridge") return Path.Combine(app, src);
        return Path.Combine(scripts, src.Substring("bridge/".Length));
    }

    static string Hex(byte[] bytes) { return BitConverter.ToString(bytes).Replace("-", ""); }
    static string Hash(byte[] bytes) {
        using (var sha = SHA256.Create()) return Hex(sha.ComputeHash(bytes));
    }
    static FileAttributes? Attributes(string path) {
        try { return File.GetAttributes(path); }
        catch (FileNotFoundException) { return null; }
        catch (DirectoryNotFoundException) { return null; }
    }
    static string FileHash(string path) {
        var attrs = Attributes(path);
        if (attrs == null) return null;
        if ((attrs.Value & (FileAttributes.Directory | FileAttributes.ReparsePoint)) != 0)
            throw new IOException("Refusing to change a directory or link: " + path);
        using (var file = File.OpenRead(path))
        using (var sha = SHA256.Create()) return Hex(sha.ComputeHash(file));
    }
    static void CheckDirectory(string path) {
        var attrs = Attributes(path);
        if (attrs.HasValue && (attrs.Value & (FileAttributes.ReparsePoint | FileAttributes.Directory)) != FileAttributes.Directory)
            throw new IOException("需要普通文件夹，请检查路径 " + path);
    }
    static bool ValidHash(string hash) {
        return hash != null && Regex.IsMatch(hash, @"\A[0-9a-fA-F]{64}\z");
    }
    static byte[] Serialize(Manifest manifest) {
        using (var buffer = new MemoryStream()) {
            new DataContractJsonSerializer(typeof(Manifest)).WriteObject(buffer, manifest);
            return buffer.ToArray();
        }
    }

    Manifest ReadManifest() {
        Manifest m;
        using (var stream = new MemoryStream(Encoding.UTF8.GetBytes(File.ReadAllText(Receipt, Encoding.UTF8))))
            m = (Manifest)new DataContractJsonSerializer(typeof(Manifest)).ReadObject(stream);
        if (m == null || m.product != Product || m.hashes == null ||
            (m.version != null && !Regex.IsMatch(m.version, @"\A[0-9]{1,5}\.[0-9]{1,5}\.[0-9]{1,5}\z")))
            throw new IOException("Unrecognized manifest: " + Receipt);
        bool five = m.hashes.templates == null && m.hashes.insert == null;
        foreach (string id in Sources.Keys) {
            if (five && Module(id)) continue;
            string hash = m.hashes.Get(id);
            if (!ValidHash(hash)) throw new IOException("Incomplete manifest: " + Receipt);
            m.hashes.Set(id, hash.ToUpperInvariant());
        }
        return m;
    }
    static string VersionOf(Manifest m) {
        string version;
        return m.version ?? (Images.TryGetValue(m.hashes.wheel, out version) ? version : "旧版");
    }
    // A pre-0.4.0 script rewrites the receipt with only five entries when
    // installed over a newer release. Keep independent evidence of ownership
    // for the other two modules. Never infer ownership from their content.
    static string ModuleRecord(Hashes hashes) {
        return Product + "\n" + hashes.templates + "\n" + hashes.insert + "\n";
    }
    void ReadModuleRecord(Manifest previous) {
        string[] lines = File.ReadAllLines(Modules, Encoding.UTF8);
        if (lines.Length != 3 || lines[0] != Product || !ValidHash(lines[1]) || !ValidHash(lines[2]))
            throw new IOException("无法确认模块记录，请检查 " + Modules);
        string known;
        if (previous.version == null && previous.hashes.templates == null &&
            Images.TryGetValue(previous.hashes.wheel, out known) && Five(known) &&
            FileHash(Exe) == previous.hashes.wheel) {
            previous.hashes.templates = lines[1].ToUpperInvariant();
            previous.hashes.insert = lines[2].ToUpperInvariant();
        }
    }

    public static void Execute(string root, string packagePath, bool uninstall, Action<string> output) {
        var engine = new WheelInstaller(output);
        if (!String.IsNullOrEmpty(packagePath)) {
            if (uninstall) throw new ArgumentException("卸载时请勿指定安装包。");
            using (var stream = File.OpenRead(packagePath))
            using (var sha = SHA256.Create()) {
                string version;
                if (stream.Length > 16 * 1024 * 1024 || !Archives.TryGetValue(Hex(sha.ComputeHash(stream)), out version))
                    throw new InvalidDataException("无法识别旧版安装包，请选择原始、未修改的轮盘 ZIP 文件。");
                stream.Position = 0;
                using (var zip = new ZipArchive(stream, ZipArchiveMode.Read)) {
                    engine.Run(version, path => {
                        using (var input = zip.GetEntry(path).Open())
                        using (var data = new MemoryStream()) {
                            input.CopyTo(data);
                            return data.ToArray();
                        }
                    }, false);
                }
            }
            return;
        }
        engine.Run(CurrentVersion, path => {
            string source = Path.Combine(root, path.Replace('/', '\\'));
            string hash = FileHash(source);
            if (hash == null) throw new IOException("Missing install source: " + source);
            byte[] data = File.ReadAllBytes(source);
            if (Hash(data) != hash) throw new IOException("安装源文件已变化，请重试。 " + source);
            return data;
        }, uninstall);
    }

    sealed class Change {
        public string Path, Before, After, Stage, Backup;
        public byte[] Data;
        public Change(string path, string before, byte[] data) {
            Path = path;
            Before = before;
            After = data == null ? null : Hash(data);
            Data = data;
        }
    }

    void Run(string version, Func<string, byte[]> load, bool uninstall) {
        if (!Environment.Is64BitOperatingSystem) throw new PlatformNotSupportedException("轮盘需要 64 位 Windows。");
        string key = DirectoryKey(app);
        bool created;
        using (var mutex = new Mutex(false, @"Local\ResolveWheel.Setup." + key, out created)) {
            if (!created) throw new IOException("另一个安装程序正在运行，请稍后重试。");
            Install(version, load, uninstall, key);
        }
    }

    void Install(string version, Func<string, byte[]> load, bool uninstall, string key) {
        CheckDirectory(app);
        CheckDirectory(Path.Combine(app, "bridge"));
        CheckDirectory(scripts);
        CheckDirectory(Path.Combine(scripts, "Utility"));
        string receiptHash = FileHash(Receipt);
        if (receiptHash == null && uninstall) { log("No managed ResolveWheel installation found."); return; }
        var previous = receiptHash == null ? new Manifest() : ReadManifest();
        string old = receiptHash == null ? null : VersionOf(previous);
        string moduleHash = FileHash(Modules);
        if (moduleHash != null) ReadModuleRecord(previous);
        bool five = Five(version);
        var target = new Manifest { version = version };
        var changes = new List<Change>();
        bool keepReceipt = false;
        foreach (var entry in Sources) {
            string id = entry.Key;
            string path = Destination(id);
            string prior = previous.hashes.Get(id);
            bool remove = uninstall || (five && Module(id));
            if (remove && prior == null) continue;
            string before = FileHash(path);
            if (before != null && before != prior) {
                if (!uninstall) throw new IOException("Preserved unmanaged or modified file: " + path);
                keepReceipt = true;
                log("保留已修改的文件  " + path);
                continue;
            }
            var change = new Change(path, before, remove ? null : load(entry.Value));
            target.hashes.Set(id, change.After);
            if (before != change.After) changes.Add(change);
        }
        bool filesChanged = changes.Count > 0;
        bool writeReceipt = !keepReceipt && (uninstall || filesChanged || previous.version != version ||
            previous.hashes.templates != target.hashes.templates || previous.hashes.insert != target.hashes.insert);
        if (!keepReceipt) {
            var modules = new Change(Modules, moduleHash, uninstall || five ? null :
                                     Encoding.UTF8.GetBytes(ModuleRecord(target.hashes)));
            if (modules.Before != modules.After) changes.Add(modules);
        }
        if (changes.Count == 0 && !writeReceipt) {
            log(uninstall ? "保留已修改的文件和安装清单。" : "Already installed and verified: " + version + "  " + app);
            return;
        }
        Version installed;
        if (uninstall) log("卸载轮盘 " + old + "，保留个人文件。");
        else if (Version.TryParse(old, out installed)) {
            int direction = new Version(version).CompareTo(installed);
            log((direction > 0 ? "升级 " : direction < 0 ? "降级 " : "修复 ") + old + " → " + version);
        } else log((old == null ? "安装 " : "旧版 → ") + version);

        // Stage the program before stopping a running copy. Only snapshot
        // settings after the running service has finished in-flight saves.
        bool restart = false, committed = false;
        try {
            foreach (var change in changes) Stage(change);
            using (var signal = new EventWaitHandle(false, EventResetMode.ManualReset, @"Local\ResolveWheel.Install." + key)) {
                try {
                    if (filesChanged && previous.hashes.wheel != null && FileHash(Exe) == previous.hashes.wheel)
                        StopRunning(signal, previous, ref restart);
                    if (filesChanged && !uninstall) {
                        var config = PrepareSettings(previous, target, BackupSettings(old));
                        if (config != null) {
                            changes.Add(config);
                            Stage(config);
                        }
                    }
                    if (writeReceipt) {
                        var receipt = new Change(Receipt, receiptHash, uninstall ? null : Serialize(target));
                        changes.Add(receipt);
                        Stage(receipt);
                    }
                    if (FileHash(Receipt) != receiptHash) throw new IOException("安装清单已变化，请重试。");
                    Apply(changes, ref restart);
                    committed = true;
                } finally { signal.Reset(); }
            }
        } finally {
            foreach (var change in changes) {
                RemoveTemp(change.Stage);
                if (committed) RemoveTemp(change.Backup);
            }
            if (restart && (!uninstall || !committed)) Restart(committed ? target.hashes.wheel : previous.hashes.wheel);
        }
        log(uninstall ? "已卸载未修改的程序文件，个人设置及备份已保留。" : "已验证安装  " + version);
    }

    static void Stage(Change change) {
        string dir = Path.GetDirectoryName(change.Path);
        Directory.CreateDirectory(dir);
        string prefix = Path.Combine(dir, ".rw-" + Guid.NewGuid().ToString("N"));
        change.Backup = prefix + ".bak";
        if (change.Data == null) return;
        string temp = prefix + ".tmp";
        using (var stream = new FileStream(temp, FileMode.CreateNew, FileAccess.Write)) {
            change.Stage = temp;
            stream.Write(change.Data, 0, change.Data.Length);
        }
        if (FileHash(change.Stage) != change.After) throw new IOException("暂存校验失败 " + change.Path);
    }

    void Apply(List<Change> changes, ref bool restart) {
        var completed = new Stack<Change>();
        try {
            foreach (var c in changes) {
                if (FileHash(c.Path) != c.Before) throw new IOException("安装期间文件发生变化 " + c.Path);
                if (c.Data == null) File.Move(c.Path, c.Backup);
                else if (c.Before == null) File.Move(c.Stage, c.Path);
                else File.Replace(c.Stage, c.Path, c.Backup);
                completed.Push(c);
                if (FileHash(c.Path) != c.After) throw new IOException("安装校验失败 " + c.Path);
                log((c.Data == null ? "已移除  " : "已校验  ") + c.Path);
            }
        } catch {
            foreach (var c in completed) {
                try {
                    if (FileHash(c.Path) != c.After) throw new IOException("文件已被其他程序修改");
                    if (c.Before == null) File.Delete(c.Path);
                    else if (c.Data == null) File.Move(c.Backup, c.Path);
                    else File.Replace(c.Backup, c.Path, null);
                    if (FileHash(c.Path) != c.Before) throw new IOException("文件校验失败");
                } catch (Exception error) {
                    restart = false;
                    log("无法自动还原，请核对 " + c.Path + " 和 " + c.Backup + "  " + error.Message);
                }
            }
            throw;
        }
    }

    void RemoveTemp(string path) {
        if (path == null) return;
        try { File.Delete(path); }
        catch (Exception e) { log("文件仍在使用，已保留 " + path + "  " + e.Message); }
    }

    string BackupSettings(string old) {
        string root = Path.Combine(app, "backups");
        string folder = Path.Combine(root, DateTime.Now.ToString("yyyyMMdd-HHmmss") + "-" +
                                     (old ?? "local") + "-" + Guid.NewGuid().ToString("N").Substring(0, 8));
        bool saved = false;
        foreach (string name in new[] {"settings.json", "keyboard.txt"}) {
            string path = Path.Combine(app, name);
            string hash = FileHash(path);
            if (hash == null) continue;
            CheckDirectory(root);
            CheckDirectory(folder);
            Directory.CreateDirectory(folder);
            string backup = Path.Combine(folder, name);
            File.Copy(path, backup, false);
            if (FileHash(backup) != hash || FileHash(path) != hash)
                throw new IOException("配置备份校验失败，请保存设置后重试。");
            saved = true;
        }
        if (saved) log("配置已备份至  " + folder);
        return saved ? folder : null;
    }

    // Historical readers reject newer fields and action IDs. Keep the exact
    // original in the verified backup and record both hashes. A user's edits
    // to either copy always take priority over automatic restoration.
    Change PrepareSettings(Manifest previous, Manifest target, string folder) {
        var version = new Version(target.version);
        bool legacy = version < new Version(0, 4, 8);
        if (folder == null || (!legacy && previous.compatibleHash == null)) return null;
        string source = Path.Combine(folder, "settings.json");
        string before = FileHash(source);
        if (before == null) return null;
        if (previous.compatibleHash != null) {
            if (previous.compatibleHash == before && ValidHash(previous.originalHash) &&
                Regex.IsMatch(previous.originalFolder ?? "", @"\A[0-9]{8}-[0-9]{6}-(?:[0-9]{1,5}\.[0-9]{1,5}\.[0-9]{1,5}|local|旧版)-[a-f0-9]{8}\z")) {
                string saved = Path.Combine(app, "backups", previous.originalFolder);
                CheckDirectory(saved);
                string original = Path.Combine(saved, "settings.json");
                if (FileHash(original) == previous.originalHash) source = original;
            }
            if (Path.GetDirectoryName(source) == folder)
                log("兼容设置或原备份有变化，保留当前设置。如需旧布局，请查看 backups。");
        }
        byte[] full = File.ReadAllBytes(source);
        string fullHash = Hash(full);
        if (fullHash != (Path.GetDirectoryName(source) == folder ? before : previous.originalHash))
            throw new IOException("设置备份已变化，请重试。");
        byte[] data = legacy ? ForLegacy(full, version) : full;
        var change = new Change(Path.Combine(app, "settings.json"), before, data);
        if (change.After != fullHash) {
            target.originalFolder = Path.GetFileName(Path.GetDirectoryName(source));
            target.originalHash = fullHash;
            target.compatibleHash = change.After;
            log("已为旧版准备兼容设置。暂时移除不支持的设置和动作，原配置保存在备份中。");
        } else if (before != change.After) log("兼容设置未改动，准备还原完整配置。");
        return before == change.After ? null : change;
    }

    static byte[] ForLegacy(byte[] original, Version version) {
        var document = new XmlDocument { PreserveWhitespace = true, XmlResolver = null };
        using (var reader = JsonReaderWriterFactory.CreateJsonReader(original, XmlDictionaryReaderQuotas.Max))
            document.Load(reader);
        var config = document.DocumentElement;
        // 0.4.0 through 0.4.7 support all slot types, but reject the theme field.
        bool changed = config["theme"] != null;
        if (changed) config.RemoveChild(config["theme"]);
        if (version < new Version(0, 4, 0) && ConvertLegacySlots(config, version)) changed = true;
        if (!changed) return original;
        using (var stream = new MemoryStream()) {
            using (var writer = JsonReaderWriterFactory.CreateJsonWriter(stream, Encoding.UTF8, false))
                document.WriteTo(writer);
            return stream.ToArray();
        }
    }

    static bool ConvertLegacySlots(XmlElement config, Version version) {
        if (config["version"] == null || config["version"].InnerText != "1" || config["layouts"] == null)
            throw new InvalidDataException("无法识别设置格式，已取消切换到旧版本。");
        bool text = version >= new Version(0, 2, 0);
        bool effects = version >= new Version(0, 3, 0);
        bool changed = false;
        if (!text) {
            foreach (string name in new[] {"aliases", "snippets"}) {
                if (config[name] == null) continue;
                config.RemoveChild(config[name]);
                changed = true;
            }
        }
        foreach (XmlElement page in config["layouts"].ChildNodes) {
            var aliases = config["aliases"] == null ? null : config["aliases"][page.Name];
            if (page.ChildNodes.Count != 24 || (aliases != null && aliases.ChildNodes.Count != 24))
                throw new InvalidDataException("配置的格子数量无效，已取消切换到旧版本。");
            for (int i = 0; i < 24; i++) {
                var slot = page.ChildNodes[i];
                string id = slot.InnerText;
                if (!id.StartsWith("template:", StringComparison.Ordinal) &&
                    (effects || !id.StartsWith("effect:", StringComparison.Ordinal)) &&
                    (text || !id.StartsWith("text:", StringComparison.Ordinal))) continue;
                slot.InnerText = "";
                if (aliases != null) aliases.ChildNodes[i].InnerText = "";
                changed = true;
            }
        }
        return changed;
    }

    // Runtime coordination follows the same directory normalization as src/install.rs.
    static string DirectoryKey(string directory) {
        string path = Regex.Replace(Path.GetFullPath(directory).TrimEnd('\\', '/'), "[A-Z]", m => m.Value.ToLowerInvariant());
        if (path.StartsWith(@"\\?\unc\", StringComparison.Ordinal)) path = @"\\" + path.Substring(8);
        else if (path.StartsWith(@"\\?\", StringComparison.Ordinal)) path = path.Substring(4);
        return Hash(Encoding.UTF8.GetBytes(path)).ToLowerInvariant();
    }

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string cls, string title);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out int pid);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] static extern bool PostThreadMessageW(uint thread, uint msg, UIntPtr w, IntPtr l);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
    static extern bool QueryFullProcessImageName(IntPtr process, uint flags, StringBuilder path, ref int length);

    static IntPtr Surface(Process process) {
        IntPtr window = IntPtr.Zero;
        while ((window = FindWindowEx(IntPtr.Zero, window, "ResolveWheel.Surface", "ResolveWheel")) != IntPtr.Zero) {
            int owner;
            GetWindowThreadProcessId(window, out owner);
            if (owner == process.Id && !process.HasExited) return window;
        }
        return IntPtr.Zero;
    }

    List<Process> Running() {
        int session;
        using (var self = Process.GetCurrentProcess()) session = self.SessionId;
        var found = new List<Process>();
        // Query the mapped image directly. MainModule.FileName can throw on a
        // concurrent exit and keeps reporting the original name for an old
        // settings service whose image was already moved to a .rw-*.bak.
        var path = new StringBuilder(32768);
        foreach (var p in Process.GetProcessesByName("ResolveWheel")) {
            try {
                int length = path.Capacity;
                if (p.SessionId == session && !p.HasExited &&
                    QueryFullProcessImageName(p.Handle, 0, path, ref length) &&
                    String.Equals(path.ToString(), Exe, StringComparison.OrdinalIgnoreCase)) {
                    found.Add(p);
                    continue;
                }
            } catch (InvalidOperationException) { }
              catch (System.ComponentModel.Win32Exception) { }
            p.Dispose();
        }
        return found;
    }

    void StopRunning(EventWaitHandle signal, Manifest previous, ref bool restart) {
        var processes = Running();
        try {
            var mains = processes.Where(p => Surface(p) != IntPtr.Zero).ToList();
            restart = mains.Count != 0;
            signal.Set();
            if (processes.Count == 0) return;
            log("正在等待当前目录中的轮盘退出…");
            bool legacy = previous.version == null || new Version(previous.version) < new Version(0, 4, 5);
            if (legacy) {
                foreach (var p in mains) {
                    // The original wheel has a GetMessage loop but no install
                    // event. Ask its verified, idle overlay thread to quit.
                    IntPtr window = Surface(p);
                    for (int i = 0; i < 40 && IsWindowVisible(window) && !p.HasExited; i++) Thread.Sleep(125);
                    int owner;
                    uint thread = GetWindowThreadProcessId(window, out owner);
                    if (p.HasExited) continue;
                    if (thread == 0 || owner != p.Id || IsWindowVisible(window) || Surface(p) != window ||
                        !PostThreadMessageW(thread, 0x0012, UIntPtr.Zero, IntPtr.Zero))
                        throw new IOException("请收起轮盘并退出旧版轮盘后重试。");
                }
            }
            var limit = Stopwatch.StartNew();
            foreach (var p in processes) {
                if (legacy && !mains.Contains(p)) {
                    if (!p.WaitForExit(600)) log("旧版设置服务暂时保留。请关闭原设置页后重新打开。");
                    continue;
                }
                if (!p.WaitForExit(Math.Max(0, 15000 - (int)limit.ElapsedMilliseconds)))
                    throw new IOException("轮盘仍在处理请求，尚未替换文件。请稍后重试。");
            }
        } finally { foreach (var p in processes) p.Dispose(); }
    }

    void Restart(string expected) {
        try {
            if (expected == null || FileHash(Exe) != expected) throw new IOException("轮盘文件校验失败");
            var running = Running();
            try { if (running.Any(p => Surface(p) != IntPtr.Zero)) return; }
            finally { foreach (var p in running) p.Dispose(); }
            var start = new ProcessStartInfo(Exe) { WorkingDirectory = app, UseShellExecute = false, CreateNoWindow = true };
            using (var p = Process.Start(start)) {
                if (p.WaitForExit(800)) log("轮盘已退出。请在达芬奇中通过 ResolveWheel Start 打开。");
                else log("已重新启动轮盘。");
            }
        } catch (Exception e) { log("请手动重新启动轮盘。 " + e.Message); }
    }
}
