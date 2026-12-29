using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using Microsoft.Win32;
using J=System.Collections.Generic.Dictionary<string,object>;
namespace GptApi {
partial class Shell : Window {
    readonly Dictionary<string,string> mimeTypes=new Dictionary<string,string>(StringComparer.OrdinalIgnoreCase){
        {".png","image/png"},{".jpg","image/jpeg"},{".jpeg","image/jpeg"},{".webp","image/webp"},{".pdf","application/pdf"},{".txt","text/plain"},{".md","text/markdown"},{".markdown","text/markdown"},{".csv","text/csv"}};
    void PickFiles(){
        var d=new OpenFileDialog{Multiselect=true,Filter="图片、PDF、文本|*.png;*.jpg;*.jpeg;*.webp;*.pdf;*.txt;*.md;*.markdown;*.csv"};
        if(d.ShowDialog(this)==true)AddFiles(d.FileNames);
    }
    void AddFiles(string[] files){
        if(working!=null)return;
        var all=attached.Concat(files).Distinct(StringComparer.OrdinalIgnoreCase).ToArray();
        if(all.Length>4||all.Any(f=>!mimeTypes.ContainsKey(Path.GetExtension(f))||!File.Exists(f))||all.Sum(f=>new FileInfo(f).Length)>8388608)
            throw new Exception("最多 4 份图片、PDF 或文本文件，总计 8 MB 以内。");
        attached.Clear();attached.AddRange(all);BuildWorkspace();
    }
    object[] ReadFiles(){
        var files=new List<object>();int remaining=8388608;
        var chosen=Models("chat").FirstOrDefault(x=>S(x,"id")==modelId);
        foreach(var f in attached){
            string mime=mimeTypes[Path.GetExtension(f)];
            if(mime.StartsWith("image/")&&!B(chosen,"vision")||mime=="application/pdf"&&!B(chosen,"files"))throw new Exception("当前模型不支持该附件，请先切换模型。");
            using(var stream=new FileStream(f,FileMode.Open,FileAccess.Read,FileShare.Read)){
                if(stream.Length<=0||stream.Length>remaining)throw new Exception("附件已变化或大小异常，请重新选择。");
                var bytes=new byte[stream.Length];int n=0;
                while(n<bytes.Length){int read=stream.Read(bytes,n,bytes.Length-n);if(read==0)throw new EndOfStreamException();n+=read;}
                remaining-=bytes.Length;files.Add(new{name=Path.GetFileName(f),mime,data=Convert.ToBase64String(bytes)});
            }
        }
        return files.ToArray();
    }
    async Task<string> AskScreenshot(string instructions,string prompt,string dataUrl,CancellationToken ct){
        const string prefix="data:image/png;base64,";
        if(dataUrl==null||!dataUrl.StartsWith(prefix)||!Models("chat").Any(x=>S(x,"id")==modelId&&B(x,"vision")))throw new Exception("请选择能分析截图的对话模型。");
        var files=new object[]{new{name="window.png",mime="image/png",data=dataUrl.Substring(prefix.Length)}};
        var output=new StringBuilder();
        await StreamChat(ChatBody(instructions,new object[]{new{role="user",content=prompt}},files,false),d=>output.Append(d),ct);
        return output.ToString();
    }
    object[] ContextFor(Chat chat,string question){
        var list=new List<object>();int budget=190*1024-Utf8.GetByteCount(question);
        for(int i=chat.Items.Count-1;i>0&&list.Count<32;i--){
            var a=chat.Items[i];var u=chat.Items[i-1];
            if(a.Local||u.Local||a.Role!="assistant"||u.Role!="user"||a.Interrupted||!string.IsNullOrEmpty(a.Image)||string.IsNullOrEmpty(a.Text)||string.IsNullOrEmpty(u.Text))continue;
            budget-=Utf8.GetByteCount(u.Text)+Utf8.GetByteCount(a.Text);if(budget<0)break;
            list.Insert(0,new{role="assistant",content=a.Text});list.Insert(0,new{role="user",content=u.Text});i--;
        }
        list.Add(new{role="user",content=question});return list.ToArray();
    }
    TextBox lastReply;
    TextBox Bubble(Line item){
        bool mine=item.Role=="user";
        var group=new StackPanel{Margin=new Thickness(5,9,5,13)};
        string label=mine?"我":string.IsNullOrEmpty(item.Model)?"GPT-API":item.Model;
        var head=Row();if(!mine)head.Children.Add(Miku("chat",28));head.Children.Add(Note(label));head.HorizontalAlignment=mine?HorizontalAlignment.Right:HorizontalAlignment.Left;
        group.Children.Add(head);
        var text=Box(item.Text??"");text.IsReadOnly=true;text.BorderThickness=new Thickness(0);text.Background=Brushes.Transparent;text.TextWrapping=TextWrapping.Wrap;text.FontSize=15;text.Padding=new Thickness(3);
        var stack=new StackPanel();
        if(!item.Local&&!mine&&!item.Interrupted&&!string.IsNullOrWhiteSpace(item.Text))stack.Children.Add(RenderAnswer(item.Text));
        else {text.AllowDrop=false;DataObject.AddCopyingHandler(text,(s,e)=>{if(e.IsDragDrop)e.CancelCommand();});stack.Children.Add(text);}
        if(!string.IsNullOrEmpty(item.Image)){
            try{
                var img=new BitmapImage();img.BeginInit();img.CacheOption=BitmapCacheOption.OnLoad;
                using(var stream=new MemoryStream(Convert.FromBase64String(item.Image))){img.StreamSource=stream;img.DecodePixelWidth=820;img.EndInit();}
                stack.Children.Add(new Image{Source=img,MaxHeight=420,Stretch=Stretch.Uniform});
            }catch{stack.Children.Add(Note("无法预览此格式，请保存原图。"));}
            stack.Children.Add(Btn("保存图片",()=>{
                string ext=item.Mime=="image/webp"?".webp":item.Mime=="image/jpeg"?".jpg":".png";
                var d=new SaveFileDialog{FileName="GPT-API-"+DateTime.Now.ToString("yyyyMMddHHmmss")+ext};if(d.ShowDialog(this)==true)File.WriteAllBytes(d.FileName,Convert.FromBase64String(item.Image));
            }));
        }
        var card=Card(stack,mine?soft:paper,10);card.HorizontalAlignment=mine?HorizontalAlignment.Right:HorizontalAlignment.Stretch;
        if(mine)card.MaxWidth=680;
        group.Children.Add(card);timeline.Children.Add(group);lastReply=text;return text;
    }
    static bool AsksForPicture(string text){
        var q=(text??"").Trim();
        if(q.Length==0)return false;
        if(q.StartsWith("/画图 ",StringComparison.Ordinal)||q.StartsWith("/image ",StringComparison.OrdinalIgnoreCase))return true;
        string lead=q.Substring(0,Math.Min(q.Length,120));
        if(System.Text.RegularExpressions.Regex.IsMatch(lead,@"(?:怎么|如何|提示词|教程|代码|写个脚本|不要画|能不能|能否|为什么|报错|多少钱|[?？]|吗[。！\s]*$|(?:生图|生成图片)(?:功能|需要|接口|权限|要|能))"))return false;
        return System.Text.RegularExpressions.Regex.IsMatch(lead,
            @"^(?:(?:请你?|麻烦你?|帮我|给我|为我|我想要?|可以)\s*)*(?:画(?:一[张个幅只]|个|幅|张|一画|出)|(?:生成|绘制|做|制作|设计|创作|创建)[^，。！？\r\n]{0,50}(?:图片|图像|插画|照片|海报|壁纸|头像|图标|封面|配图|风景画|宣传图|效果图|示意图|一张图|logo\b)|生成一[张幅](?!.*(?:表|清单|报表|单据|票据|发票|账单|试卷|问卷|模板|SQL|Excel|CSV|Markdown))\S+|生图[ ：:]|(?:generate|draw|create) (?:a |an )?(?:picture|image|photo|illustration)\b)",
            System.Text.RegularExpressions.RegexOptions.IgnoreCase);
    }
    static bool OfferWeb(string question,bool withFiles){
        string q=question??"";
        if(System.Text.RegularExpressions.Regex.IsMatch(q,@"(不要|无需|不用|别|不允许|禁止|不)(联网|上网|搜索|检索)|仅根据|只根据|do not (?:search|browse)|offline",System.Text.RegularExpressions.RegexOptions.IgnoreCase))return false;
        // Attachments stay outside web-search requests unless explicitly requested.
        return !withFiles||System.Text.RegularExpressions.Regex.IsMatch(q,@"联网|上网|搜索网络|网上查|search the web|browse the web",System.Text.RegularExpressions.RegexOptions.IgnoreCase);
    }
    async void Submit(){
        try{await SendMessage();}catch(Exception ex){Warn(ex.Message);}
    }
    async Task SendMessage(){
        string question=draft.Trim();
        if(working!=null||(!attached.Any()&&question==""))return;
        if(LooksLikeKey(question))throw new Exception("检测到可能的 API Key，请勿把密钥作为聊天内容发送。");
        bool local=IsLocalRequest(question);
        bool imageMode=!local&&AsksForPicture(question);
        if((local||imageMode)&&attached.Count!=0)throw new Exception("本机指令与文字生图不能附带文件，请先移除附件。");
        var imageModels=Models("image");
        if(imageMode&&(!B(UserData,"images")||imageModels.Length==0))throw new Exception("当前账号或 Key 没有可用的生图模型。");
        string requested=imageMode?S(imageModels.FirstOrDefault(x=>S(x,"id")==imageChoice)??imageModels[0],"id"):modelId;
        if(!local&&string.IsNullOrEmpty(requested))throw new Exception("请先选择模型。");
        if(!local&&B(session,"key_management")&&!B(UserData,"key_bound")&&!B(session,"mock"))throw new Exception("尚未绑定此账号的专属 Key，请联系管理员。");
        object[] files=local?new object[0]:ReadFiles();
        int epoch=generation;
        Chat chat=activeChat??new Chat{Id=GuidText(),Title=question==""?Path.GetFileName(attached[0]):new string(question.Take(38).ToArray()).Replace("\n"," "),Project=project};
        if(chat.Title.Length>0&&char.IsHighSurrogate(chat.Title.Last()))chat.Title=chat.Title.Substring(0,chat.Title.Length-1);
        var messages=local?null:ContextFor(chat,question);
        history.Chats.Remove(chat);history.Chats.Insert(0,chat);activeChat=chat;
        var userLine=new Line{Role="user",Local=local,Text=question+(attached.Count>0?"\n附件 · "+string.Join("、",attached.Select(f=>Path.GetFileName(f))):"")};
        var reply=new Line{Role="assistant",Local=local,Text="",Model=local?"此计算机":requested,Interrupted=true};
        chat.Items.Add(userLine);chat.Items.Add(reply);
        var cancel=new CancellationTokenSource(TimeSpan.FromMinutes(9));working=cancel;
        attached.Clear();draft="";SaveHistory();BuildWorkspace();
        var live=lastReply;
        live.Text=local?"正在处理本机请求…":imageMode?"正在生成图片…":"正在等待回复…";
        try{
            if(local){
                reply.Text=await HandleLocalRequest(question,cancel.Token);
                if(epoch!=generation)return;
            }else if(imageMode){
                string prompt=System.Text.RegularExpressions.Regex.Replace(question,@"^/(?:画图|image) +","",System.Text.RegularExpressions.RegexOptions.IgnoreCase);
                var imageBody=new{request_id=GuidText(),model=requested,source="team",prompt,size=imageSize,quality};
                var image=PersonalMode?await PersonalImage(imageBody,cancel.Token):(J)await ApiWithCancel("images",imageBody,cancel.Token);
                if(epoch!=generation)return;
                reply.Image=S(image,"data");reply.Mime=S(image,"mime");
                if(reply.Image=="")throw new Exception("没有收到完整图片。");
                reply.Text=S(image,"warning");
            }else{
                string instructions=voice==""?"":history.Agents[voice];
                var chosen=Models("chat").FirstOrDefault(m=>S(m,"id")==requested);
                bool search=B(UserData,"search")&&B(chosen,"search")&&OfferWeb(question,files.Length>0);
                var body=ChatBody(instructions,messages,files,search);
                var buf=new StringBuilder();
                var done=await StreamChat(body,d=>{
                    if(epoch!=generation)return;buf.Append(d);reply.Text=buf.ToString();
                    if(live!=null){live.Text=reply.Text;scroll.ScrollToEnd();}
                },cancel.Token);
                if(epoch!=generation)return;
                var sources=Arr(done,"sources").OfType<J>().Select(x=>S(x,"title")+"  "+S(x,"url")).ToArray();
                if(sources.Length>0)reply.Text+="\n\n来源\n"+string.Join("\n",sources);
            }
            reply.Interrupted=false;
        }catch(Exception ex){
            if(local)reply.Text=cancel.IsCancellationRequested?"已停止本机操作。":ex.Message;
            else reply.Text+="\n"+(cancel.IsCancellationRequested?"已停止。本次用量请在用量记录中核对。":ex.Message)+" 未自动重发。";
        }finally{
            cancel.Dispose();if(working==cancel)working=null;
            if(epoch==generation){SaveHistory();BuildWorkspace();composer.Focus();scroll.ScrollToEnd();}
        }
    }
    async Task<object> ApiWithCancel(string path,object body,CancellationToken ct){
        using(var response=await SendApi(path,body,ct))return Serializer().DeserializeObject(await response.Content.ReadAsStringAsync());
    }
}
}
