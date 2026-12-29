using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading.Tasks;
using System.Web.Script.Serialization;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media.Imaging;
using J=System.Collections.Generic.Dictionary<string,object>;

namespace GptApi {
partial class Shell : Window {
    const int LegacyMaxBytes = 128 * 1024 * 1024;

    sealed class LegacyPreview {
        public readonly List<Chat> Chats = new List<Chat>();
        public readonly List<string> Projects = new List<string>();
        public int Messages, Generated, SkippedImages, Uploads, Incomplete, Empty;
    }

    static object[] LegacyList(J parent, string key) {
        var list = Field(parent,key) as object[];
        if (list == null) throw new InvalidDataException();
        return list;
    }

    static string LegacyId(J record, HashSet<string> ids) {
        string id = Field(record,"id") as string;
        if (id == null || !Regex.IsMatch(id,@"\A[a-zA-Z0-9_-]{1,128}\z") || !ids.Add(id))
            throw new InvalidDataException();
        return id;
    }

    // Only an assistant image reply is eligible. Never reinterpret a user's upload as output.
    static string LegacyImage(J file) {
        const int maxImage = 32 * 1024 * 1024;
        var size = Field(file,"size");
        var data = Field(file,"data") as string;
        if (!(size is int) || (int)size < 12 || (int)size > maxImage ||
            data == null || data.Length != ((int)size + 2) / 3 * 4) return "";
        try {
            byte[] blob = Convert.FromBase64String(data);
            if (blob.Length != (int)size || Convert.ToBase64String(blob) != data) return "";
            string mime = S(file,"mime");
            bool matches = (mime == "image/png" && blob.Take(8).SequenceEqual(new byte[] {137,80,78,71,13,10,26,10})) ||
                (mime == "image/jpeg" && blob[0] == 255 && blob[1] == 216 && blob[2] == 255) ||
                (mime == "image/webp" && Encoding.ASCII.GetString(blob,0,4) == "RIFF" &&
                    Encoding.ASCII.GetString(blob,8,4) == "WEBP");
            if (!matches) return "";
            using (var source = new MemoryStream(blob,false)) {
                var decoder = BitmapDecoder.Create(source, BitmapCreateOptions.DelayCreation |
                    BitmapCreateOptions.IgnoreColorProfile, BitmapCacheOption.None);
                var frame = decoder.Frames.First();
                if (frame.PixelWidth <= 0 || frame.PixelHeight <= 0 ||
                    frame.PixelWidth > 4096 || frame.PixelHeight > 4096) return "";
                var pixel = new byte[16];
                frame.CopyPixels(new Int32Rect(0,0,1,1),pixel,pixel.Length,0);
            }
            return data;
        } catch (Exception e) {
            if (e is OutOfMemoryException) throw;
            return "";
        }
    }

    // The native library has a flat project list. Preserve ancestry in the display name.
    // A project name is always a label, never a path to open on disk.
    static Dictionary<string,string> LegacyLocations(J root, LegacyPreview batch, string[] existing) {
        var folders = new Dictionary<string,J>();
        var folderIds = new HashSet<string>();
        foreach (J folder in Arr(root,"folders")) {
            string id = LegacyId(folder,folderIds);
            string name = S(folder,"name").Trim();
            if (name.Length == 0 || name.Length > 80 || name.Any(Char.IsControl)) throw new InvalidDataException();
            folders.Add(id,folder);
        }
        var byFolder = new Dictionary<string,string>();
        var names = new HashSet<string>(existing,StringComparer.OrdinalIgnoreCase);
        var numbers = new Dictionary<string,int>(StringComparer.OrdinalIgnoreCase);
        foreach (var pair in folders) {
            var parts = new Stack<string>();
            string current = pair.Key;
            while (current != "") {
                J item;
                if (parts.Count >= 8 || !folders.TryGetValue(current,out item)) throw new InvalidDataException();
                parts.Push(S(item,"name").Trim());
                current = S(item,"parentId");
            }
            string original = String.Join("/",parts.Select(p => p.Replace('/','／')));
            if (original.Length > 80)
                original = new string(original.Take(Char.IsHighSurrogate(original[78]) ? 78 : 79).ToArray()) + "…";
            string name = original;
            int suffix;
            numbers.TryGetValue(original,out suffix);
            while (!names.Add(name)) name = original + "（导入 " + (++suffix) + "）";
            numbers[original] = suffix;
            batch.Projects.Add(name);
            byFolder.Add(pair.Key,name);
        }
        var threadIds = new HashSet<string>();
        var locations = new Dictionary<string,string>();
        foreach (J link in Arr(root,"locations")) {
            string folder;
            if (!byFolder.TryGetValue(S(link,"folderId"),out folder)) throw new InvalidDataException();
            locations.Add(LegacyId(link,threadIds),folder);
        }
        return locations;
    }

    static LegacyPreview LegacyRead(string path, string[] existing) {
        string text;
        using (var file = new FileStream(path,FileMode.Open,FileAccess.Read,FileShare.Read)) {
            if (file.Length > LegacyMaxBytes) throw new InvalidDataException("单份 JSON 备份最多支持 128 MB。");
            using (var reader = new StreamReader(file,new UTF8Encoding(false,true),false))
                text = reader.ReadToEnd().TrimStart('\uFEFF');
        }
        var parser = new JavaScriptSerializer { MaxJsonLength = LegacyMaxBytes, RecursionLimit = 32 };
        var root = parser.DeserializeObject(text) as J;
        if (S(root,"format") != "baili" || !Object.Equals(Field(root,"version"),1))
            throw new InvalidDataException("请选择由旧工作台导出的第 1 版 JSON 备份。");

        var batch = new LegacyPreview();
        var locations = LegacyLocations(root,batch,existing);
        var ids = new HashSet<string>();
        foreach (J t in LegacyList(root,"threads")) {
            string projectName;
            locations.TryGetValue(LegacyId(t,ids),out projectName);
            var title = Field(t,"title") as string;
            var messages = LegacyList(t,"messages");
            if (String.IsNullOrWhiteSpace(title) || title.Length > 200 || messages.Length % 2 != 0)
                throw new InvalidDataException();
            var chat = new Chat { Id = GuidText(), Title = title, Project = projectName ?? "", Pinned = B(t,"pinned") };
            var messageIds = new HashSet<string>();
            string promptMode = "";
            for (int i = 0; i < messages.Length; ++i) {
                var msg = messages[i] as J;
                LegacyId(msg,messageIds);
                bool reply = i % 2 != 0;
                var mode = S(msg,"mode");
                var status = S(msg,"status");
                var content = Field(msg,"text") as string;
                var model = Field(msg,"model") as string;
                if (S(msg,"role") != (reply ? "assistant" : "user") || content == null ||
                    model == null || model.Length > 256 || (mode != "chat" && mode != "image") ||
                    (reply && mode != promptMode) || (!reply && status != "done") ||
                    (status != "done" && status != "streaming" && status != "error" && status != "stopped"))
                    throw new InvalidDataException();
                promptMode = mode;
                var files = LegacyList(msg,"files");
                if (files.Length > 4 || (files.Length > 0 && ((mode == "image") != reply)))
                    throw new InvalidDataException();
                var image = "";
                if (!reply) batch.Uploads += files.Length;
                else if (files.Length > 0) {
                    if (files.Length == 1 && status == "done") image = LegacyImage(files[0] as J);
                    if (image.Length > 0) batch.Generated++;
                    else batch.SkippedImages += files.Length;
                }
                if (status != "done") batch.Incomplete++;
                chat.Items.Add(new Line { Role = reply ? "assistant" : "user", Text = content, Model = model, Image = image,
                    Mime = image.Length == 0 ? "" : S(files[0] as J,"mime"), Interrupted = status != "done" });
            }
            if (chat.Items.All(line => String.IsNullOrWhiteSpace(line.Text) && line.Image.Length == 0)) {
                batch.Empty++;
                continue;
            }
            batch.Chats.Add(chat);
            batch.Messages += chat.Items.Count;
        }
        if (locations.Keys.Any(id => !ids.Contains(id))) throw new InvalidDataException();
        return batch;
    }

    void ImportBackup() {
        if (UserData == null || history == null || working != null) {
            Warn("请登录并等待当前请求结束后再导入。");
            return;
        }
        if (frozen) { Warn("当前本机历史无法保存，请先恢复本机数据读写。"); return; }
        var picker = new Microsoft.Win32.OpenFileDialog {
            Title = "选择旧工作台导出的 JSON 备份", Filter = "GPT-API 备份|*.json", CheckFileExists = true,
            Multiselect = false, RestoreDirectory = true
        };
        int epoch = generation;
        var target = history;
        if (picker.ShowDialog(TopWindow()) != true || generation != epoch || target != history) return;
        string path = picker.FileName;
        string[] existing = target.Projects.ToArray();
        var w = PanelWindow("导入旧版聊天",600,495);
        var area = new StackPanel { Margin = new Thickness(22) };
        var info = Txt("正在本机检查备份…");
        var warning = Note("仅从选定的文件读取，不会读取浏览器目录或上传备份。");
        var cancel = Btn("取消",w.Close);
        LegacyPreview preview = null;
        var save = Btn("作为新会话导入",delegate {
            if (generation != epoch || target != history || working != null || frozen || preview == null) {
                Warn("账号或工作台状态已变化，请重新选择备份。");
                return;
            }
            int initial = target.Chats.Count, initialProjects = target.Projects.Count;
            try {
                target.Chats.AddRange(preview.Chats);
                target.Projects.AddRange(preview.Projects);
                // Reject combined histories beyond the native serializer limit before writing.
                Json(target);
                SaveHistory();
                if (frozen) throw new IOException();
            } catch {
                target.Chats.RemoveRange(initial,target.Chats.Count - initial);
                target.Projects.RemoveRange(initialProjects,target.Projects.Count - initialProjects);
                Warn("保存失败，已撤回新增会话。请检查本地存储空间和备份大小。");
                return;
            }
            w.Close();
            BuildWorkspace();
            Warn("已在本机导入 " + preview.Chats.Count + " 个新会话。");
        },true);
        save.IsEnabled = false;
        area.Children.Add(Txt(Path.GetFileName(path),17,true));
        area.Children.Add(info);
        area.Children.Add(warning);
        area.Children.Add(Row(cancel,save));
        w.Content = new ScrollViewer { Content = area,VerticalScrollBarVisibility = ScrollBarVisibility.Auto };
        w.Loaded += async delegate {
            try {
                var parsed = await Task.Run(() => LegacyRead(path,existing));
                if (!w.IsVisible || generation != epoch || target != history) return;
                preview = parsed;
                info.Text = "将为 " + S(UserData,"username") + " 新增 " + parsed.Chats.Count + " 个会话、" +
                    parsed.Messages + " 条消息、" + parsed.Projects.Count + " 个项目和 " + parsed.Generated + " 张生成图。不会替换原有会话，重复导入将保留多份。";
                warning.Text = "本次跳过 " + parsed.Uploads + " 个上传附件、" + parsed.SkippedImages +
                    " 张未完成或无法解码的生成图和 " + parsed.Empty + " 个空会话。\n\n未完成的回复有 " +
                    parsed.Incomplete + " 条，仅保留已有内容，不会重发。\n\n文件夹层级会用 / 拼成项目名，过长时截短，重名时加后缀。草稿、智能体、引用、原时间、错误详情和偏好设置不会恢复。" +
                    "导入内容仅保存在本机。继续对话时可能将相关历史发给模型，请仅导入可信备份。";
                save.IsEnabled = parsed.Chats.Count > 0;
            } catch {
                info.Text = "无法读取备份。请选择旧工作台导出的第 1 版 JSON 文件，最大 128 MB。未更改本机历史。";
            }
        };
        w.ShowDialog();
    }
}
}
