using System;
using System.Diagnostics;
using System.IO;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Threading;

namespace GptApi {
partial class Shell : Window {
    const string DefaultUpdateRepo = "BaiLiAiChiBiJiLin/GPTAPI";
    sealed class UpdatePrefs {
        public string Repo { get; set; }
        public bool Enabled { get; set; }
        public long Attempt { get; set; }
        public long Success { get; set; }
        public string Latest { get; set; }
        // An explicitly cleared source (including a 2.0.0 preference) stays off.
        public UpdatePrefs() { Repo = ""; }
    }

#if TEST_UI
    static readonly string UpdatePath = Path.Combine(Path.GetTempPath(), "gptapi-update-test-" + Guid.NewGuid().ToString("N"), "updates.json");
#else
    static readonly string UpdatePath = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        "GPT-API", "updates.json");
#endif
    static bool UpdateRepoValid(string repo) {
        return !String.IsNullOrEmpty(repo)
            && Regex.IsMatch(repo, @"\A[A-Za-z0-9](?:[A-Za-z0-9-]{0,37}[A-Za-z0-9])?/[A-Za-z0-9._-]{1,100}\z")
            && !repo.Split('/')[0].Contains("--") && !repo.EndsWith("/.") && !repo.EndsWith("/..")
            && !repo.EndsWith(".git", StringComparison.OrdinalIgnoreCase);
    }
    static string NewerVersion(string tag) {
        Version v;
        if (!Version.TryParse(tag, out v) || v.Revision >= 0 || v.Build < 0 || v.Major > 255
            || v.Minor > 255 || v.Build > 65534 || v.ToString() != tag || v <= new Version(Build.Version)) return null;
        return tag;
    }

    UpdatePrefs updates = new UpdatePrefs();
    DispatcherTimer updateTimer;
    bool updateBusy;
    string updateStatus = "";
    Action refreshUpdates;

    static void WriteUpdates(string path, UpdatePrefs prefs) {
        string dir = Path.GetDirectoryName(path);
        Directory.CreateDirectory(dir);
        if ((File.GetAttributes(dir) & FileAttributes.ReparsePoint) != 0 ||
            (File.Exists(path) && (File.GetAttributes(path) & FileAttributes.ReparsePoint) != 0))
            throw new IOException("更新设置不支持链接文件。");
        string temp = Path.Combine(dir, Guid.NewGuid().ToString("N") + ".tmp");
        byte[] data = Encoding.UTF8.GetBytes(Json(prefs));
        bool owned = false;
        try {
            using (var stream = new FileStream(temp, FileMode.CreateNew, FileAccess.Write, FileShare.None)) {
                owned = true;
                stream.Write(data, 0, data.Length);
                stream.Flush(true);
            }
            if (File.Exists(path)) File.Replace(temp, path, null);
            else File.Move(temp, path);
        } finally { if (owned && File.Exists(temp)) File.Delete(temp); }
    }

    static UpdatePrefs LoadUpdates(string path) {
        if (!File.Exists(path)) return new UpdatePrefs { Repo=DefaultUpdateRepo, Enabled=true };
        if ((File.GetAttributes(Path.GetDirectoryName(path)) & FileAttributes.ReparsePoint) != 0 ||
            (File.GetAttributes(path) & FileAttributes.ReparsePoint) != 0 || new FileInfo(path).Length > 4096)
            throw new InvalidDataException();
        var raw = File.ReadAllText(path, Encoding.UTF8);
        var data = Parse(raw);
        if (!(Field(data,"Repo") is string) || !(Field(data,"Enabled") is bool)) throw new InvalidDataException();
        var p = Serializer().Deserialize<UpdatePrefs>(raw);
        if (p.Repo == "") return new UpdatePrefs();
        if (!UpdateRepoValid(p.Repo)) throw new InvalidDataException();
        p.Latest = NewerVersion(p.Latest);
        if (p.Success < 0 || p.Success > DateTime.UtcNow.Ticks) p.Success = 0;
        if (p.Attempt < p.Success || p.Attempt > DateTime.UtcNow.Ticks) p.Attempt = p.Success;
        return p;
    }
    void RefreshUpdatePanel() {
        SetUpdateBadge(updates.Latest);
        if (refreshUpdates != null) refreshUpdates();
    }

    void StartUpdates() {
        if (updateTimer != null) { RefreshUpdatePanel(); return; }
        try { updates = LoadUpdates(UpdatePath); }
        catch { updateStatus = "更新设置读取失败，请重新填写仓库并保存。"; }
        RefreshUpdatePanel();
        updateTimer = new DispatcherTimer { Interval = TimeSpan.FromMinutes(1) };
        updateTimer.Tick += delegate {
            if (DateTime.UtcNow.Ticks - updates.Attempt >= TimeSpan.TicksPerDay) AutoUpdateCheck();
        };
        Closed += delegate { updateTimer.Stop(); };
        updateTimer.Start();
        AutoUpdateCheck();
    }
    static bool AutoCheckDue(UpdatePrefs prefs, long now) {
        return prefs.Enabled && UpdateRepoValid(prefs.Repo) &&
            (prefs.Attempt == 0 || now - prefs.Attempt >= TimeSpan.TicksPerHour);
    }
    async void AutoUpdateCheck() {
        if (!updateBusy && AutoCheckDue(updates, DateTime.UtcNow.Ticks)) await CheckUpdates();
    }

    async Task CheckUpdates() {
        if (!UpdateRepoValid(updates.Repo) || updateBusy) return;
#if TEST_UI
        await Task.Yield();
        updateStatus = "测试模式不请求 GitHub。";
        RefreshUpdatePanel();
#else
        updateBusy = true;
        updateStatus = "正在检查 GitHub 正式发布版…";
        RefreshUpdatePanel();
        updates.Attempt = DateTime.UtcNow.Ticks;
        try {
            var reply = await ReadRelease(updates.Repo);
            if (S(reply,"repo") != updates.Repo || S(reply,"version") != Build.Version || !reply.ContainsKey("latest"))
                throw new Exception("本机引擎与客户端版本不匹配，请修复安装。");
            string latest = NewerVersion(S(reply, "latest"));
            if (reply["latest"] != null && latest == null) throw new Exception("版本信息无效。");
            updates.Latest = latest;
            updates.Success = updates.Attempt;
            updateStatus = latest == null ? "当前已是最新正式版。" : "发现新版本 " + latest + "。";
        } catch (Exception ex) {
            updateStatus = "本次检查未完成。" + ex.Message;
        } finally {
            try { WriteUpdates(UpdatePath, updates); }
            catch { updateStatus += " 无法保存检查记录。"; }
            updateBusy = false;
            RefreshUpdatePanel();
        }
#endif
    }

    void ShowUpdates() {
        StartUpdates();
        var window = PanelWindow("软件更新", 580, 480);
        var body = new StackPanel { Margin = new Thickness(24,14,24,18) };
        window.Content = new ScrollViewer { Content = body, VerticalScrollBarVisibility = ScrollBarVisibility.Auto };
        body.Children.Add(Txt("GPT-API   " + Build.Version, 21, true));
        var info = Txt("更新源为 GitHub 公开仓库。可填写 owner/name 或完整仓库网址，留空并保存可关闭更新。", 13);
        info.TextWrapping = TextWrapping.Wrap;
        info.Margin = new Thickness(0,12,0,8);
        body.Children.Add(info);
        var repo = Box(updates.Repo);
        repo.MaxLength = 180;
        var source = new DockPanel();
        var reset = Btn("恢复默认", () => { repo.Text = DefaultUpdateRepo; });
        DockPanel.SetDock(reset, Dock.Right);
        source.Children.Add(reset);
        source.Children.Add(repo);
        body.Children.Add(source);
        var enabled = new CheckBox {Content="启动时和运行期间每 24 小时检查一次", IsChecked=updates.Enabled,
            Foreground=info.Foreground, Margin=new Thickness(0,14,0,10)};
        body.Children.Add(enabled);
        var status = Txt("");
        status.TextWrapping = TextWrapping.Wrap;
        status.Margin = new Thickness(0,4,0,6);
        body.Children.Add(status);
        var last = Txt("", 12);
        body.Children.Add(last);
        var actions = new WrapPanel {Margin=new Thickness(0,18,0,14)};
        body.Children.Add(actions);
        var save = Btn("保存设置", async () => {
            if (updateBusy) return;
            updateBusy = true;
            RefreshUpdatePanel();
            string input = repo.Text.Trim();
            try {
                if (input.Length == 0) {
                    WriteUpdates(UpdatePath, new UpdatePrefs());
                    updates = new UpdatePrefs();
                    updateStatus = "尚未配置更新仓库。";
                } else {
                    var normalized = await Pipe(new {op="repo", data=input});
                    string name = S(normalized,"repo");
                    if (!UpdateRepoValid(name) || S(normalized,"version") != Build.Version)
                        throw new Exception("仓库名称或本机引擎版本无效。");
                    var next = new UpdatePrefs {Repo=name, Enabled=enabled.IsChecked==true};
                    if (name == updates.Repo) {
                        next.Success = updates.Success; next.Attempt = updates.Attempt; next.Latest = updates.Latest;
                    }
                    WriteUpdates(UpdatePath, next);
                    updates = next;
                    updateStatus = "已保存更新设置。";
                }
                repo.Text = updates.Repo;
                enabled.IsChecked = updates.Enabled;
            } catch (Exception ex) {
                updateStatus = "无法保存更新设置。" + ex.Message;
                return;
            } finally { updateBusy = false; RefreshUpdatePanel(); }
            AutoUpdateCheck();
        });
        var check = Btn("立即检查", async () => { await CheckUpdates(); }, true);
        var open = Btn("打开发布页", () => {
            if (!UpdateRepoValid(updates.Repo)) return;
            string url = "https://github.com/" + updates.Repo + "/releases";
            try { Process.Start(new ProcessStartInfo(url){UseShellExecute=true}); }
            catch { Warn("无法打开默认浏览器。"); }
        });
        foreach (var b in new[] {save,check,open}) {
            b.Margin = new Thickness(0,0,10,6);
            actions.Children.Add(b);
        }
        var note = Txt("仅检查公开版本信息。下载与安装需由你手动完成。",12);
        note.TextWrapping = TextWrapping.Wrap;
        body.Children.Add(note);
        refreshUpdates = () => {
            bool edited = updates.Repo != repo.Text.Trim() || updates.Enabled != (enabled.IsChecked == true);
            bool ready = !updateBusy && UpdateRepoValid(updates.Repo) && !edited;
            repo.IsEnabled = enabled.IsEnabled = save.IsEnabled = reset.IsEnabled = !updateBusy;
            check.IsEnabled = open.IsEnabled = ready;
            status.Text = edited && !updateBusy && !updateStatus.StartsWith("无法保存") ? "请保存设置后再检查更新。" :
                updateStatus.Length > 0 ? updateStatus : (updates.Repo.Length == 0 ? "尚未配置更新仓库。" : "可随时手动检查。");
            last.Text = (updates.Success > 0 ? "上次成功检查  " + new DateTime(updates.Success,DateTimeKind.Utc).ToLocalTime().ToString("yyyy-MM-dd HH:mm") : "尚无成功检查记录")
                + (updates.Latest == null ? "" : "    可用版本  " + updates.Latest);
        };
        repo.TextChanged += delegate { if(refreshUpdates!=null) refreshUpdates(); };
        enabled.Click += delegate { if(refreshUpdates!=null) refreshUpdates(); };
        refreshUpdates();
        try { window.ShowDialog(); } finally { refreshUpdates=null; }
    }
}
}
