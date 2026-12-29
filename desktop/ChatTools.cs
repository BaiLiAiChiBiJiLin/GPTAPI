using System;
using System.IO;
using System.Linq;
using System.Text.RegularExpressions;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using J = System.Collections.Generic.Dictionary<string,object>;

namespace GptApi {
partial class Shell : Window {
    // Scope is deliberately in memory. A restored chat or a project name cannot grant disk access.
    string workspaceTask = Guid.NewGuid().ToString();
    string workspaceRoot = "";
    bool selectingWorkspace;
    string WorkspaceName { get { return Path.GetFileName(workspaceRoot.TrimEnd('/','\\')); } }
    bool WorkspaceGit { get; set; }
    void ResetWorkspace(){
        workspaceTask = Guid.NewGuid().ToString();
        workspaceRoot = "";
        WorkspaceGit = false;
        ClearActions();
    }
    static bool GitMarker(string root){
        // Only probe metadata at the root explicitly picked in the Rust directory dialog.
        // No parent walks, reading config, automatic subprocesses or remote lookups.
        try{
            if(String.IsNullOrEmpty(root) || (File.GetAttributes(root) & FileAttributes.ReparsePoint)!=0) return false;
            return (File.GetAttributes(Path.Combine(root,".git")) & FileAttributes.ReparsePoint)==0;
        }catch(IOException){return false;}
         catch(UnauthorizedAccessException){return false;}
         catch(ArgumentException){return false;}
         catch(NotSupportedException){return false;}
    }

    static readonly string[] LocalVersions = {"git --version","node --version","npm --version","cargo --version","rustc --version"};
    static readonly string[] LocalCommands = LocalVersions.Concat(new[] {
        "git status --short","npm run build","npm test","npm run dev","npm start",
        "cargo check","cargo build","cargo build --release","cargo test","cargo run"
    }).ToArray();
    sealed class LocalIntent {
        public readonly string Kind, Value, Browser;
        public LocalIntent(string kind, string value="", string browser="内置浏览器"){
            Kind=kind;Value=value;Browser=browser;
        }
    }
    static LocalIntent LocalPath(string kind,string value){
        var path=value.Trim().Trim('"','“','”');
        if(kind=="list" && (path==""||path=="."||path=="./"))return new LocalIntent(kind);
        if(path.Length==0 || path.Length>512 || path.IndexOfAny(new[]{':','*','?','<','>','|','"',';','&'})>=0 ||
            path.Any(Char.IsControl) || path.Split('/','\\').Any(part=>part==""||part=="."||part==".."))
            return new LocalIntent("invalid","请填写所选项目内的相对路径，例如 src/main.rs。");
        return new LocalIntent(kind,path);
    }
    static LocalIntent LocalRun(string input){
        string cmd=Regex.Replace(input.Trim()," +"," ");
        if(cmd=="git status")cmd="git status --short";
        if(cmd=="git diff")return new LocalIntent("git");
        if(cmd.StartsWith("git diff ",StringComparison.Ordinal))return LocalPath("diff",cmd.Substring(9));
        if(!LocalCommands.Contains(cmd))
            return new LocalIntent("invalid","没有执行这条命令。仅支持预设的项目命令，每次一条。可输入 /终端 查看。");
        return new LocalIntent("run",cmd);
    }
    static LocalIntent LocalUrl(string input, string browser){
        Uri url;
        if(input.Length>1200 || input.Any(Char.IsWhiteSpace) || input.Any(Char.IsControl) ||
            !input.StartsWith("https://", StringComparison.OrdinalIgnoreCase) ||
            !Uri.TryCreate(input,UriKind.Absolute,out url) || url.UserInfo.Length!=0 || url.Host.Length==0)
            return new LocalIntent("invalid","请提供单个不含登录凭据的 HTTPS 地址。");
        return new LocalIntent("open",input,browser);
    }
    // Parse only complete, explicit user requests. Never feed a model response into this parser.
    static LocalIntent ParseLocalRequest(string question){
        string q=(question??"").Trim();
        if(q=="")return null;
        if(q.Length>2000 || q.Any(Char.IsControl))
            return q.StartsWith("/")?new LocalIntent("invalid","本机指令需要单独一行。"):null;
        if(q[0]=='/'){
            int at=q.IndexOf(' ');
            string name=(at<0?q:q.Substring(0,at)).ToLowerInvariant();
            string arg=at<0?"":q.Substring(at+1).Trim();
            switch(name){
                case "/帮助":case "/help":return new LocalIntent("help");
                case "/项目":case "/project":if(arg=="")return new LocalIntent("choose");break;
                case "/ls":case "/目录":return LocalPath("list",arg);
                case "/cat":case "/read":case "/读取":return LocalPath("read",arg);
                case "/文件":case "/编辑":case "/新建":case "/edit":case "/files":return arg==""?new LocalIntent("files"):LocalPath("files",arg);
                case "/diff":return arg==""?new LocalIntent("git"):LocalPath("diff",arg);
                case "/git":return arg==""?new LocalIntent("git"):LocalRun("git "+arg);
                case "/运行":case "/run":case "/终端":case "/terminal":return arg==""?new LocalIntent("terminal"):LocalRun(arg);
                case "/打开":case "/open":case "/浏览器":case "/browser":return arg==""?new LocalIntent("browser"):LocalUrl(arg,"内置浏览器");
                case "/桌面":case "/截图":case "/desktop":if(arg=="")return new LocalIntent("desktop");break;
                case "/mcp":if(arg=="")return new LocalIntent("mcp");break;
                case "/安装":case "/install":return new LocalIntent("install",arg);
                case "/计划":case "/plan":return new LocalIntent("plan",arg);
                default:return null;
            }
            return new LocalIntent("invalid","指令参数有误，输入 /帮助 查看示例。");
        }
        q=Regex.Replace(q,@"\A(?:请(?:你)?\s*)?(?:(?:麻烦你|麻烦|帮我|帮忙|替我|给我)\s*)?(?:在(?:当前|这个)?项目(?:中|里)?\s*)?","").TrimEnd('。').Trim();
        switch(q.ToLowerInvariant().Replace(" ","")){
            case "选择项目":case "打开项目目录":case "选择项目目录":case "选择项目文件夹":return new LocalIntent("choose");
            case "列出文件":case "列出目录":case "列出项目文件":case "列出项目目录":case "查看项目目录":case "查看项目结构":case "查看目录结构":case "查看当前项目结构":case "看看项目结构":return new LocalIntent("list");
            case "打开项目文件":case "编辑项目文件":return new LocalIntent("files");
            case "打开终端":case "打开项目终端":return new LocalIntent("terminal");
            case "查看git状态":case "查看当前git状态":case "检查git状态":case "看看git状态":case "查看git变更":case "查看代码改动":case "查看仓库状态":case "查看当前仓库状态":return LocalRun("git status --short");
            case "打开git审查":case "审查git变更":case "查看git差异":case "打开git工作树":return new LocalIntent("git");
            case "测试项目":case "运行测试":case "运行项目测试":case "执行项目测试":return new LocalIntent("project-test");
            case "编译项目":case "构建项目":case "打包项目":return new LocalIntent("project-build");
            case "启动项目":case "运行项目":return new LocalIntent("project-start");
            case "打开内置浏览器":case "打开浏览器":case "操作浏览器":case "浏览器截图":return new LocalIntent("browser");
            case "截取窗口":case "截取窗口截图":case "截取屏幕":case "屏幕截图":case "桌面截图":case "操作桌面":return new LocalIntent("desktop");
            case "打开mcp":case "连接mcp":return new LocalIntent("mcp");
            case "打开计划":case "新建计划":return new LocalIntent("plan");
            case "检查开发环境":return new LocalIntent("versions");
        }
        var m=Regex.Match(q,@"\A(?:用|使用)?\s*(内置浏览器|Edge|Chrome)?\s*打开(?:网址|网页|网站)?\s*(https?://.+)\z",RegexOptions.IgnoreCase);
        if(m.Success){
            var b=m.Groups[1].Value.ToLowerInvariant();
            return LocalUrl(m.Groups[2].Value,b=="edge"?"Edge":b=="chrome"?"Chrome":"内置浏览器");
        }
        m=Regex.Match(q,@"\A(读取|查看|编辑|新建|创建|修改|写入)(?:项目文件|文件)?\s*([^\s，。？！,!?]+\.[A-Za-z0-9_-]{1,12})(?:\s*的内容)?\z");
        if(m.Success)return LocalPath(m.Groups[1].Value=="读取"||m.Groups[1].Value=="查看"?"read":"files",m.Groups[2].Value);
        m=Regex.Match(q,@"\A列出目录 +([^\s，。？！,!?]+)\z");
        if(m.Success)return LocalPath("list",m.Groups[1].Value);
        m=Regex.Match(q,@"\A(?:在终端(?:中)?\s*)?(?:(?:运行|执行)(?:一下)?(?:终端)?(?:命令)?[ ：:]*)?((?:npm|node|git|cargo|rustc) .+)\z");
        if(m.Success){
            var cmd=m.Groups[1].Value;
            if(q==cmd && !LocalCommands.Contains(cmd) && cmd!="git status" && cmd!="git diff" &&
               !Regex.IsMatch(cmd,@"\Agit diff [^\s]+$") && !Regex.IsMatch(cmd,@"[|;&<>]"))return null;
            return LocalRun(cmd);
        }
        return null;
    }
    bool IsLocalRequest(string question){return ParseLocalRequest(question)!=null;}
    static bool NeedsDirectory(string kind){
        return kind=="files" || kind=="list" || kind=="read" || kind=="git" || kind=="diff" ||
            kind=="run" || kind=="terminal" || kind=="plan" || kind=="versions" || kind.StartsWith("project-",StringComparison.Ordinal);
    }
    void CheckLocal(string kind){
        if(PersonalMode || UserData==null || !B(UserData,"enabled") || B(UserData,"must_change"))
            throw new InvalidOperationException("本机操作需要登录已获授权的团队账号。");
        var rights=Strings(UserData,"operations");
        if((NeedsDirectory(kind)||kind=="choose") && !rights.Contains("files"))
            throw new InvalidOperationException("此账号未获项目文件权限。");
        if((kind=="git"||kind=="diff"||kind=="terminal"||kind=="run"||kind=="versions"||kind=="mcp"||kind.StartsWith("project-",StringComparison.Ordinal)) && !rights.Contains("terminal"))
            throw new InvalidOperationException("此账号未获终端权限。");
        var required=kind=="open"?"browser":kind;
        if((required=="desktop"||required=="browser"||required=="install") && !rights.Contains(required))
            throw new InvalidOperationException("此账号未获此项操作权限。");
    }
    async Task PickRoot(CancellationToken token){
        CheckLocal("choose");
        if(selectingWorkspace)throw new InvalidOperationException("请先完成项目选择。");
        selectingWorkspace=true;
        var scope=workspaceTask;
        try {
            var selected=await Act(scope,new {kind="choose"},mode,token);
            if(scope!=workspaceTask)throw new OperationCanceledException();
            workspaceRoot=S(selected,"root");
            WorkspaceGit=GitMarker(workspaceRoot);
            if(workspaceRoot=="")throw new InvalidOperationException("请重新选择项目目录。");
        } catch {
            if(scope==workspaceTask)ResetWorkspace();
            throw;
        } finally { selectingWorkspace=false; }
    }
    async void ChooseWorkspace(){
        if(working!=null||selectingWorkspace)return;
        try{
            await PickRoot(CancellationToken.None);
        }catch(Exception e){if(UserData!=null)Warn(e.Message);}
        finally{if(UserData!=null && working==null)BuildWorkspace();}
    }
    async void ShowTask(string kind){
        if(working!=null || selectingWorkspace)return;
        try { await LocalAction(new LocalIntent(kind),CancellationToken.None); }
        catch(Exception e){if(UserData!=null)Warn(e.Message);}
        finally{if(UserData!=null && working==null)BuildWorkspace();}
    }
    async Task<string> HandleLocalRequest(string question,CancellationToken ct){
        var intent=ParseLocalRequest(question);
        if(intent==null)return "没有识别到明确的本机请求。";
        return await LocalAction(intent,ct);
    }
    async Task<string> LocalAction(LocalIntent intent,CancellationToken ct){
        string kind=intent.Kind, arg=intent.Value;
        if(kind=="invalid")return arg;
        if(kind=="help")return "直接输入“查看 Git 状态”“读取 README.md”“运行 npm test”或“打开 https://example.com”。\n"+
            "也可用 /项目、/目录 src、/编辑 src/main.rs、/终端、/git、/diff 文件、/浏览器、/桌面、/计划、/mcp、/安装。";
        CheckLocal(kind);
        if(selectingWorkspace)throw new InvalidOperationException("请先完成项目选择。");
        ct.ThrowIfCancellationRequested();
        var scope=workspaceTask;
        if(kind=="choose")await PickRoot(ct);
        else if(NeedsDirectory(kind)&&workspaceRoot==""){
            await ResolveProjectFolder(ct);
            scope=workspaceTask;
        }
        if(scope!=workspaceTask)throw new OperationCanceledException();
        ct.ThrowIfCancellationRequested();
        if(kind=="choose")return "已选择 "+WorkspaceName+(WorkspaceGit?" · 已识别 Git 仓库。":"。");
        if(kind=="open"){
            var opened=await Act(scope,new {kind="open",browser=intent.Browser,url=arg},mode,ct);
            return S(opened,"message")==""?"已请求打开页面。":S(opened,"message");
        }
        if(kind=="diff"){
            var status=Obj(await Act(scope,new{kind="git",action=new {type="status",tree="main"}},mode,ct),"git");
            string path=arg.Replace('\\','/');
            if(!Arr(status,"changes").OfType<J>().Any(change=>S(change,"path")==path))return "未找到此文件的可见改动。";
            if(scope!=workspaceTask)throw new OperationCanceledException();
            ct.ThrowIfCancellationRequested();
            var diff=Obj(await Act(scope,new{kind="git",action=new {type="diff",tree="main",path,@base=S(status,"base")}},mode,ct),"git");
            if(S(diff,"base")!=S(status,"base")||S(diff,"head")!=S(status,"head")||B(diff,"committed")!=B(status,"committed"))
                throw new InvalidOperationException("提交已变化，请重新查看差异。");
            return S(diff,"patch");
        }
        if(kind.StartsWith("project-",StringComparison.Ordinal)){
            var list=await Act(scope,new {kind="project",action=new {type="list",path=""}},mode,ct);
            var names=Arr(list,"entries").OfType<J>().Where(x=>!B(x,"dir")).Select(x=>S(x,"name")).ToArray();
            bool rust=names.Contains("Cargo.toml"), node=names.Contains("package.json");
            string a=kind=="project-test"?"cargo test":kind=="project-build"?"cargo build":"cargo run";
            string b=kind=="project-test"?"npm test":kind=="project-build"?"npm run build":"npm run dev";
            if(rust==node)return (rust?"此项目有两种构建方式。":"未在根目录识别唯一构建方式。")+"请明确输入 "+a+" 或 "+b+"。";
            if(scope!=workspaceTask)throw new OperationCanceledException();
            ct.ThrowIfCancellationRequested();
            kind="run";arg=rust?a:b;
        }
        if(kind=="run"||kind=="read"||kind=="list"){
            object step;
            if(kind=="run"){
                if(!LocalCommands.Contains(arg))throw new InvalidOperationException("不支持该命令。");
                step=new {type="run",command=arg};
            }else step=new {type=kind,path=arg};
            var result=await Act(scope,new {kind="project",action=step},mode,ct);
            if(kind=="list"){
                var names=Arr(result,"entries").OfType<J>().Select(x=>S(x,"name")+(B(x,"dir")?"/":"")).ToArray();
                return names.Length==0?"没有可访问的条目。":string.Join("\n",names);
            }
            string content=S(result,"text");
            return kind=="run"?arg+"\n"+(content.Length==0?"命令已完成，无输出。":content):arg+"\n"+content;
        }
        if(kind=="versions")kind="plan";
        var pane=new ToolPane(this,kind,arg,intent.Kind=="versions");
        return pane.Show();
    }

#if TEST_UI
    static void TestLocalRouting(){
        string[][] examples={
            new[]{"帮我查看 Git 状态","run","git status --short"},
            new[]{"请在当前项目中运行 npm test","run","npm test"},
            new[]{"查看项目结构","list",""},
            new[]{"帮我运行测试","project-test",""},
            new[]{"读取 README.md","read","README.md"},
            new[]{"查看 README.md 的内容","read","README.md"},
            new[]{"执行终端命令 cargo build","run","cargo build"},
            new[]{"/读取 \"src/my file.js\"","read","src/my file.js"},
            new[]{"帮我编辑文件 src/main.rs","files","src/main.rs"},
            new[]{"使用 Edge 打开 https://example.com","open","https://example.com"},
            new[]{"/git diff src/main.rs","diff","src/main.rs"},
            new[]{"/终端","terminal",""},
            new[]{"检查开发环境","versions",""}
        };
        foreach(var row in examples){
            var parsed=ParseLocalRequest(row[0]);
            if(parsed==null||parsed.Kind!=row[1]||parsed.Value!=row[2])throw new Exception("Local route "+row[0]);
        }
        foreach(string q in new[]{"","请解释如何运行 npm test","git status 怎么用？","你能帮我测试项目吗？","这个项目有哪些特点","不要打开 https://example.com","这里写了 /run cargo run","示例\n运行 npm test"})
            if(ParseLocalRequest(q)!=null)throw new Exception("False local request "+q);
        foreach(string unsafeText in new[]{"/run powershell","/运行 npm test && other","/运行 cargo run\nrun","/read .\\..\\secret.txt","/cat C:\\test.md","/打开 http://example.org","/打开 https://user:pass@example.org","/diff ../x.md","运行 npm install","git status && exit"})
            if(ParseLocalRequest(unsafeText)==null || ParseLocalRequest(unsafeText).Kind!="invalid")throw new Exception("Unsafe route "+unsafeText);
    }
#endif
}
}
