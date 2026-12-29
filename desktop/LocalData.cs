using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Security.Cryptography;
using System.Text;
using System.Windows;
using System.Windows.Controls;
using Microsoft.Win32;
using J=System.Collections.Generic.Dictionary<string,object>;
namespace GptApi {
public class Chat {
    public string Id,Title,Project;
    public bool Pinned;
    public List<Line> Items = new List<Line>();
}
public class Line {
    public string Role,Text,Model,Image,Mime;
    public bool Interrupted,Local;
}
public class Library {
    public List<Chat> Chats=new List<Chat>();
    public List<string> Projects=new List<string>();
    public List<ProjectSource> Sources=new List<ProjectSource>();
    public Dictionary<string,string> Agents=new Dictionary<string,string>();
    public string Model,Effort,Active,Voice;
}
partial class Shell : Window {
    Library history;
    Chat activeChat;
    string DataDir,project="",voice="";
    bool frozen;
    static readonly UTF8Encoding Utf8=new UTF8Encoding(false,true);
    static string Hash(string s){
        using(var h=SHA256.Create())return BitConverter.ToString(h.ComputeHash(Utf8.GetBytes(s))).Replace("-","").ToLowerInvariant();
    }
    string DataFile(string name){
        if(string.IsNullOrEmpty(DataDir)||string.IsNullOrEmpty(name)||Path.GetFileName(name)!=name||name.IndexOfAny(Path.GetInvalidFileNameChars())>=0)throw new IOException("本机目录无效。");
        return Path.Combine(DataDir,name+".dpapi");
    }
    void SavePrivate(string name,object value){
        string path=DataFile(name);
        Directory.CreateDirectory(DataDir);
        byte[] bytes=ProtectedData.Protect(Utf8.GetBytes(Json(value)),Utf8.GetBytes(DataDir+name),DataProtectionScope.CurrentUser);
        string tmp=path+"."+GuidText()+".tmp";
        try{
            File.WriteAllBytes(tmp,bytes);
            if(File.Exists(path))File.Replace(tmp,path,null);else File.Move(tmp,path);
        }finally{if(File.Exists(tmp))File.Delete(tmp);}
    }
    T ReadPrivate<T>(string name)where T:class,new(){
        var path=DataFile(name);
        if(!File.Exists(path))return new T();
        var bytes=ProtectedData.Unprotect(File.ReadAllBytes(path),Utf8.GetBytes(DataDir+name),DataProtectionScope.CurrentUser);
        return Serializer().Deserialize<T>(Utf8.GetString(bytes))??new T();
    }
    void LoadHistory(){
        DataDir=Path.Combine(LocalRoot,"Profiles",Hash(Build.Origin+"|"+S(session,"instance_id")+"|"+S(UserData,"id")));
#if TEST_UI
        DataDir=Path.Combine(TestDir,"test-data",GuidText());
#endif
        frozen=false;
        try{history=ReadPrivate<Library>("chats");}
        catch{frozen=true;history=new Library();Warn("无法读取本地会话。原文件保留，本次会话暂不保存。");}
        foreach(var chat in history.Chats)foreach(var line in chat.Items)if(line.Interrupted&&string.IsNullOrEmpty(line.Text))line.Text="上次生成已中断，未自动重试。";
        activeChat=history.Chats.Find(x=>x.Id==history.Active);
        project=activeChat==null?"":activeChat.Project??"";
        voice=history.Agents.ContainsKey(history.Voice??"")?history.Voice:"";
        modelId=history.Model??"";effortId=history.Effort??"";
        mode="ask";imageChoice="";imageSize="1024x1024";quality="medium";
    }
    void SaveHistory(){
        if(history==null||frozen)return;
        history.Active=activeChat==null?null:activeChat.Id;
        history.Model=modelId;history.Effort=effortId;
        history.Voice=voice;
        try{SavePrivate("chats",history);}
        catch{frozen=true;Warn("本机历史未能写入。请检查可用空间，退出前请导出备份。");}
    }
    // Directory bookmarks and absolute paths belong only to the protected Windows profile.
    string BackupJson(){
        return Json(new{format="gpt-api-native-v2",library=new{history.Chats,history.Projects,history.Agents,history.Model,history.Effort,history.Active,history.Voice}});
    }
    void ExportBackup(){
        var dlg=new SaveFileDialog{FileName="GPT-API-"+DateTime.Now.ToString("yyyyMMdd")+".json",Filter="JSON 备份|*.json"};
        if(dlg.ShowDialog(TopWindow())==true&&Confirm("将以未加密 JSON 导出当前账号的会话、图片和智能体。请妥善保存。"))
            File.WriteAllText(dlg.FileName,BackupJson(),Utf8);
    }
    void RestoreNative(){
        var dlg=new OpenFileDialog{Filter="桌面版 JSON 备份|*.json"};
        if(dlg.ShowDialog(TopWindow())!=true)return;
        if(new FileInfo(dlg.FileName).Length>96*1024*1024)throw new Exception("备份过大，请先拆分。");
        var j=Parse(File.ReadAllText(dlg.FileName,Utf8));
        if(S(j,"format")!="gpt-api-native-v2"||Obj(j,"library")==null)throw new Exception("请选择原生桌面版备份。");
        var data=Serializer().Deserialize<Library>(Json(j["library"]));
        if(data.Chats==null||data.Agents==null||data.Projects==null||data.Chats.Any(c=>c==null||c.Title==null||c.Items==null||c.Items.Any(l=>l==null||l.Text==null||!new[]{"user","assistant"}.Contains(l.Role))))throw new Exception("会话结构异常。");
        if(!Confirm("从可信备份合并 "+data.Chats.Count+" 个会话与智能体？同名智能体将跳过，原记录会保留。"))return;
        foreach(var c in data.Chats){c.Id=GuidText();history.Chats.Add(c);}
        foreach(var v in data.Agents)if(!history.Agents.ContainsKey(v.Key))history.Agents.Add(v.Key,v.Value);
        history.Projects=history.Projects.Concat(data.Projects).Where(x=>!string.IsNullOrEmpty(x)).Distinct().ToList();
        SaveHistory();BuildWorkspace();
    }
    void LocalSettings(){
        if(working!=null)return;
        var w=PanelWindow("本机数据与账号",590,525);var p=new StackPanel{Margin=new Thickness(24)};w.Content=p;
        p.Children.Add(Txt("本机数据与账号",21,true));
        p.Children.Add(Note(PersonalMode?"个人历史按本机用户与 Key 分开保存。Key 不包含在备份中。":"此 Windows 用户下的会话按团队及账号分开保存。旧网页端的 IndexedDB 不会被自动读取或修改。"));
        p.Children.Add(Row(Btn("导出桌面备份",ExportBackup),Btn("合并桌面备份",RestoreNative),Btn("导入网页版备份",ImportBackup)));
        p.Children.Add(Txt("本机目录",14,true));p.Children.Add(Note(DataDir));
        p.Children.Add(Btn("打开目录",()=>{Directory.CreateDirectory(DataDir);System.Diagnostics.Process.Start("explorer.exe","\""+DataDir+"\"");}));
        if(PersonalMode){p.Children.Add(Txt("本次用量",15,true));p.Children.Add(Note(PersonalUsageText()));p.Children.Add(Btn("关闭",w.Close));w.ShowDialog();return;}
        p.Children.Add(Txt("修改登录密码",15,true));var prev=new PasswordBox{Padding=new Thickness(8),Margin=new Thickness(4)};
        var next=new PasswordBox{Padding=new Thickness(8),Margin=new Thickness(4)};p.Children.Add(Note("当前密码"));p.Children.Add(prev);p.Children.Add(Note("新密码，至少 8 位"));p.Children.Add(next);
        p.Children.Add(Row(Btn("保存密码",async ()=>{
            if(next.Password.Length<8||prev.Password==""){Warn("检查密码长度。");return;}
            if(!Confirm("确认修改？其他设备上的登录将失效。"))return;
            try{session=(J)await Api("password",new{old_password=prev.Password,new_password=next.Password});ClearActions();mode="ask";w.Close();BuildWorkspace();}catch(Exception ex){Warn(ex.Message);}
        },true),Btn("返回",w.Close)));
        w.ShowDialog();
    }
    void Agents(){
        var w=PanelWindow("插件",650,600);
        var p=new StackPanel{Margin=new Thickness(22)};
        p.Children.Add(Txt("插件",21,true));p.Children.Add(Note("仅导入可信的 SKILL.md 或提示词插件。选择后作为当前对话指令发送。不会自动运行外部代码。"));
        var name=Box(voice);var instructions=Box(voice==""?"":history.Agents[voice]);instructions.MinHeight=155;instructions.TextWrapping=TextWrapping.Wrap;instructions.AcceptsReturn=true;instructions.VerticalScrollBarVisibility=ScrollBarVisibility.Auto;instructions.MaxHeight=250;
        var choices=history.Agents.Keys.ToArray();
        p.Children.Add(Choice(new[]{"通用助手"}.Concat(choices).ToArray(),Array.IndexOf(choices,voice)+1,i=>{
            name.Text=i==0?"":choices[i-1];instructions.Text=i==0?"":history.Agents[choices[i-1]];}));
        p.Children.Add(Txt("名称"));p.Children.Add(name);p.Children.Add(Txt("指令"));p.Children.Add(instructions);
        p.Children.Add(Row(Btn("导入 Skill / 插件",()=>{
            var pick=new OpenFileDialog{Filter="文本扩展|*.md;*.txt;*.json"};if(pick.ShowDialog(w)!=true)return;
            if(new FileInfo(pick.FileName).Length>65536)throw new Exception("扩展文件最大 64 KiB。");
            string raw=File.ReadAllText(pick.FileName,Utf8);
            name.Text=Path.GetFileNameWithoutExtension(pick.FileName);
            if(Path.GetExtension(pick.FileName).ToLowerInvariant()==".json"){
                var src=Parse(raw);string prompt=S(src,"prompt");if(prompt=="")prompt=S(src,"instructions");
                if(prompt=="")throw new Exception("此处仅支持文本提示词插件。在对话中输入 /帮助 查看本机指令。");
                if(S(src,"name")!="")name.Text=S(src,"name");raw=prompt;
            }
            instructions.Text=raw;
        }),Btn("删除",()=>{
            if(history.Agents.ContainsKey(name.Text)&&Confirm("移除选中的本机智能体？")){history.Agents.Remove(name.Text);if(voice==name.Text)voice="";w.Close();SaveHistory();BuildWorkspace();}
        }),Btn("恢复通用助手",()=>{voice="";w.Close();SaveHistory();BuildWorkspace();}),Btn("保存并使用",()=>{
            string n=name.Text.Trim();if(n==""||n.Length>60||Utf8.GetByteCount(instructions.Text)>32768||string.IsNullOrWhiteSpace(instructions.Text))throw new Exception("名称限 60 字，指令不能为空且最多 32 KiB。");
            if(history.Agents.ContainsKey(n)&&history.Agents[n]!=instructions.Text&&!Confirm("覆盖同名的本机智能体？"))return;
            voice=n;history.Agents[n]=instructions.Text;w.Close();SaveHistory();BuildWorkspace();
        },true)));
        w.Content=new ScrollViewer{Content=p,VerticalScrollBarVisibility=ScrollBarVisibility.Auto};w.ShowDialog();
    }
}
}
