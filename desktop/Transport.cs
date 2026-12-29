using System;
using System.Linq;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Net;
using System.Net.Http;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using System.Web.Script.Serialization;
using System.Windows;
using System.Windows.Interop;
using J = System.Collections.Generic.Dictionary<string,object>;
namespace GptApi {
partial class Shell : Window {
    static JavaScriptSerializer Serializer() {return new JavaScriptSerializer {MaxJsonLength=96*1024*1024,RecursionLimit=64};}
    static string Json(object x){return Serializer().Serialize(x);}
    static J Parse(string text){return Serializer().DeserializeObject(text) as J;}
    static object Field(J o,string k){object v;return o!=null&&o.TryGetValue(k,out v)?v:null;}
    static string S(J o,string k){return Convert.ToString(Field(o,k),System.Globalization.CultureInfo.InvariantCulture)??"";}
    static bool B(J o,string k){return Field(o,k) is bool && (bool)o[k];}
    static J Obj(J o,string k){return Field(o,k) as J;}
    static object[] Arr(J o,string k){return Field(o,k) as object[]??new object[0];}
    static string[] Strings(J o,string k){return Arr(o,k).OfType<string>().ToArray();}
    static string GuidText(){return Guid.NewGuid().ToString();}
    J session;
    J UserData {get{return Obj(session,"user");}}
    string mode="ask",modelId="",effortId="";
    HttpClient http=NewClient();
    static HttpClient NewClient(){
        var h=new HttpClientHandler{AllowAutoRedirect=false,UseCookies=true,CookieContainer=new CookieContainer(),UseDefaultCredentials=false};
        return new HttpClient(h){Timeout=TimeSpan.FromMinutes(8),MaxResponseContentBufferSize=60*1024*1024};
    }
    string Server {
        get {
#if TEST_UI
            if (mockEnabled) return "http://127.0.0.1:19311";
#endif
            return Build.Origin;
        }
    }
    int generation;
    static string SafeError(J response){
        var v=S(response,"error");
        return v.Length>0&&v.Length<=360 && !v.ToLowerInvariant().Contains("sk-")?v:"请求未成功，检查服务或账号权限。";
    }
    async Task<HttpResponseMessage> SendApi(string path,object body,CancellationToken ct,bool stream=false){
        if(PersonalMode||S(UserData,"role")=="personal")throw new InvalidOperationException("个人模式无法访问团队服务。");
        int epoch=generation;
        if(string.IsNullOrEmpty(path)||path.StartsWith("/")||path.Contains("..")||path.Contains("\\")||path.Contains("://")) throw new Exception("接口地址无效。");
        using(var req=new HttpRequestMessage(body==null?HttpMethod.Get:HttpMethod.Post,Server+"/api/"+path)){
            if(body!=null){
                req.Content=new StringContent(Json(body),new UTF8Encoding(false),"application/json");
                req.Headers.TryAddWithoutValidation("Origin",Server);
                if(path!="login")req.Headers.TryAddWithoutValidation("X-CSRF-Token",S(session,"csrf"));
            }
            HttpResponseMessage res;
            try{res=await http.SendAsync(req,stream?HttpCompletionOption.ResponseHeadersRead:HttpCompletionOption.ResponseContentRead,ct);}
            catch(HttpRequestException){throw new Exception("无法连接团队接口，请检查网络与证书。为避免重复扣费，未自动重试。");}
            if(epoch!=generation){res.Dispose();throw new OperationCanceledException();}
            if(res.IsSuccessStatusCode)return res;
            using(res){
                J error=null;
                try{error=Parse(await res.Content.ReadAsStringAsync());}catch{}
                if((int)res.StatusCode==401 && path!="login" && UserData!=null){
                    LocalLogout("登录已失效，请重新登录。");
                    throw new OperationCanceledException();
                }
                throw new Exception(SafeError(error));
            }
        }
    }
    async Task<object> Api(string path,object body=null){
        using(var r=await SendApi(path,body,CancellationToken.None)){
            var data=await r.Content.ReadAsStringAsync();
            return Serializer().DeserializeObject(data);
        }
    }
    async Task RefreshSession(){
        var next=(J)await Api("session");
        if(UserData==null)return;
        J user=Obj(next,"user");
        if(S(user,"id")!=S(UserData,"id")||!B(user,"enabled")||B(user,"must_change")||S(next,"instance_id")!=S(session,"instance_id")){
            LocalLogout("账号状态变化，请重新登录。");throw new OperationCanceledException();
        }
        bool changed=S(user,"revision")!=S(UserData,"revision");
        session=next;
        if(changed){mode="ask";ResetWorkspace();if(working!=null)working.Cancel();BuildWorkspace();}
    }
    async Task<J> StreamChat(object body,Action<string> delta,CancellationToken ct){
        if(PersonalMode)return await PersonalStream(body,delta,ct);
        using(var r=await SendApi("chat",body,ct,true)){
            if(r.Content.Headers.ContentType==null||r.Content.Headers.ContentType.MediaType!="text/event-stream")throw new Exception("服务未返回流式对话。");
            using(ct.Register(r.Dispose))
            using(var reader=new StreamReader(await r.Content.ReadAsStreamAsync(),new UTF8Encoding(false,true))){
                var buf=new StringBuilder();
                for(;;){
                    ct.ThrowIfCancellationRequested();
                    string line=await reader.ReadLineAsync();
                    if(line==null)throw new Exception("连接中断，未收到完成标志。请查看待核账记录。");
                    if(line.StartsWith("data:",StringComparison.Ordinal))buf.AppendLine(line.Substring(5).TrimStart());
                    if(buf.Length>2000000)throw new Exception("返回内容超限。");
                    if(line.Length!=0||buf.Length==0)continue;
                    J evt=Parse(buf.ToString());buf.Clear();
                    switch(S(evt,"type")){
                        case "delta":delta(S(evt,"text"));break;
                        case "done":return evt;
                        case "error":throw new Exception(SafeError(evt));
                        default:throw new Exception("无法识别的对话事件。");
                    }
                }
            }
        }
    }
    J ChatBody(string instructions,object[] messages,object[] files,bool search){
        if(modelId.Length==0)throw new Exception("没有可用的对话模型。");
        J x=new J{{"model",modelId},{"source","team"},{"request_id",GuidText()},{"instructions",instructions},
            {"messages",messages},{"attachments",files},{"search",search}};
        if(effortId.Length>0)x["reasoning_effort"]=effortId;
        return x;
    }
    async Task<string> AskText(string instructions,string prompt,CancellationToken ct){
        var b=new StringBuilder();
        await StreamChat(ChatBody(instructions,new object[]{new{role="user",content=prompt}},new object[0],false),d=>b.Append(d),ct);
        return b.ToString();
    }

    Process engine;
    StreamWriter writer;
    readonly SemaphoreSlim transport=new SemaphoreSlim(1,1);
    static Process StartEngine(){
        string dir=AppDomain.CurrentDomain.BaseDirectory;
        var si=new ProcessStartInfo(Path.Combine(dir,"GPT-API.Engine.exe"),"--native-engine "+Process.GetCurrentProcess().Id.ToString(System.Globalization.CultureInfo.InvariantCulture)){
            UseShellExecute=false,RedirectStandardInput=true,RedirectStandardOutput=true,StandardOutputEncoding=new UTF8Encoding(false),CreateNoWindow=true,WorkingDirectory=dir};
        foreach(string name in new[]{"OPENAI_API_KEY","GPT_API_SETUP_CODE","GPT_API_VAULT_KEY_FILE","GPT_API_OPENAI_ADMIN_KEY_FILE"})si.EnvironmentVariables.Remove(name);
        return Process.Start(si);
    }
    void StopEngine(){
        if(engine==null)return;
        try{writer.Dispose();}catch{}
        engine.Dispose();engine=null;writer=null;
    }
    static async Task<J> ReadEngineReply(Process process){
        var line=await process.StandardOutput.ReadLineAsync();
        if(line==null)throw new IOException("本机操作引擎已关闭。");
        J reply=Parse(line);
        if(reply==null)throw new IOException("本机响应格式错误。");
        if(S(reply,"error")!="")throw new Exception(S(reply,"error"));
        return reply;
    }
    // Network checks never occupy the computer assistant's sequential command channel.
    static async Task<J> ReadRelease(string repo){
        using(var child=StartEngine())
        using(var input=new StreamWriter(child.StandardInput.BaseStream,new UTF8Encoding(false)){AutoFlush=true}){
            await input.WriteLineAsync(Json(new {op="check",data=repo}));
            return await ReadEngineReply(child);
        }
    }
    async Task<J> Pipe(object req){
        await transport.WaitAsync();
        try{
            if(engine==null||engine.HasExited){
                StopEngine();engine=StartEngine();
                writer=new StreamWriter(engine.StandardInput.BaseStream,new UTF8Encoding(false)){AutoFlush=true};
            }
            var raw=Json(req);
            if(Encoding.UTF8.GetByteCount(raw)>1000000)throw new Exception("操作参数过长。");
            await writer.WriteLineAsync(raw);
            return await ReadEngineReply(engine);
        } catch(IOException){StopEngine();throw new Exception("本机引擎连接中断，请核对执行结果。");}
        finally{transport.Release();}
    }
    async void ClearActions(){if(engine!=null)try{await Pipe(new{op="clear"});}catch{}}
    async Task<J> Act(string task,object step,string approval,CancellationToken cancel){
        if(PersonalMode)throw new InvalidOperationException("本机操作需要团队授权。");
        var active=Application.Current.Windows.OfType<Window>().FirstOrDefault(w=>w.IsActive)??this;
        long hwnd=new WindowInteropHelper(active).Handle.ToInt64();
        int epoch=generation;var rev=S(UserData,"revision"); string who=S(UserData,"id");
        if(who==""||hwnd==0)throw new Exception("当前操作窗口无效。");
        await RefreshSession();
        if(epoch!=generation||rev!=S(UserData,"revision"))throw new Exception("权限已改变，请重新检查。");
        var id=GuidText();
        var payload=new J{{"instance",S(session,"instance_id")},{"user",who},{"task",task},{"action",Json(step)},
            {"revision",Field(UserData,"revision")},{"mode",approval},{"proof",new string('0',64)}};
        var digest=await Pipe(new{op="prepare",data=Json(payload)});
        cancel.ThrowIfCancellationRequested();
        var grant=(J)await Api("operations/authorize",new{instance=payload["instance"],user=who,operations=digest["operations"],action_hash=digest["action_hash"]});
        if(!B(grant,"ok"))throw new Exception("本次操作未获授权。");
        payload["proof"]=S(grant,"proof");cancel.ThrowIfCancellationRequested();
        if(epoch!=generation||!active.IsVisible)throw new OperationCanceledException();
        var result=await Pipe(new{op="action",id,owner=hwnd,data=Json(payload)});
        while(B(result,"pending")){
            await Task.Delay(160);
            result=await Pipe(new{op="action",id,owner=hwnd,data=cancel.IsCancellationRequested||epoch!=generation?"stop":"poll"});
        }
        cancel.ThrowIfCancellationRequested();
        if(epoch!=generation)throw new OperationCanceledException();
        await RefreshSession();
        if(rev!=S(UserData,"revision"))throw new Exception("权限已改变，已停止。");
        return result;
    }
}
}
