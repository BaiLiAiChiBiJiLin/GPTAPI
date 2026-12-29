#if TEST_UI
using System;
using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using System.IO;
using System.Threading.Tasks;
using System.Linq;
using System.Text;
using J=System.Collections.Generic.Dictionary<string,object>;
namespace GptApi {
partial class Shell : Window {
    bool mockEnabled=true;
    static string TestDir=AppDomain.CurrentDomain.BaseDirectory;
    // Offline test host. Never shows a window, connects to a real account or
    // invokes native actions. All persisted files live under the test directory.
    public static void CheckWorkspace(string destination){
        TestDir=destination;
        TestPersonalApi();TestLocalRouting();TestUpdatePreferences();
        if(!AsksForPicture("帮我画一张蓝色海报")||!AsksForPicture("生成一张测试图片")||
           !AsksForPicture("请生成一张可爱的猫")||AsksForPicture("生成一张月度统计表")||
           AsksForPicture("生成图片需要权限吗")||AsksForPicture("如何生成一张图片？")||AsksForPicture("帮我写生成图片的提示词")||
           OfferWeb("不要联网",false)||OfferWeb("总结这份附件",true)||!OfferWeb("联网查一下",true))throw new Exception("Tool routing");
        var w=new Shell();
        try {
            w.Palette(0);w.Login("");w.RenderTest("login",1060,745);
            w.Login("",false,true);w.RenderTest("personal",1060,745);
            var catalog=Parse(new StreamReader(System.Reflection.Assembly.GetExecutingAssembly().GetManifestResourceStream("models.json"),Utf8).ReadToEnd());
            var models=Arr(catalog,"models").OfType<J>().ToArray();
            var user=new{role="admin",username="BaiLi",enabled=true,id="mock-admin",revision=1,search=true,images=true,models=models.Select(m=>S(m,"id")).ToArray(),operations=new[]{"files","terminal","browser","desktop","install","screenshot","delete"}};
            w.session=Parse(Json(new{models,user,instance_id="preview",mock=true}));
            w.BeginSession();w.RenderTest("workspace",1220,810);
            w.Palette(2);w.BuildWorkspace();w.RenderTest("dark",1400,880);
            w.CheckProjectDialog();
            var schedule=w.SchedulePage(w.scheduleEpoch);
            schedule.Children.Add(w.ScheduleEditor(null,x=>{},w.scheduleEpoch));
            w.Content=schedule;w.RenderTest("schedule",900,655);w.scheduleRefresh=null;
            w.Palette(0);w.history.Projects.Add("示例项目");w.project="示例项目";w.BuildWorkspace();
            w.draft="/帮助";var answer=w.SendMessage();
            if(!answer.IsCompleted)throw new Exception("Offline command did not complete immediately.");
            answer.GetAwaiter().GetResult();
            if(w.activeChat.Items.Any(l=>!l.Local||l.Interrupted)||w.ContextFor(w.activeChat,"新问题").Length!=1)
                throw new Exception("Local messages leaked into model context");
            w.RenderTest("local-chat",1040,705);
            w.NewThread();w.Palette(1);w.BuildWorkspace();w.RenderTest("small",844,548);
            if(w.composer.ActualWidth<380||w.composer.ActualHeight<36)throw new Exception("Small layout");
        }finally{w.StopSchedules();w.PersonalDisconnect();w.http.Dispose();}
    }
    static int RunTests(Application app){
        int result=2;
        app.ShutdownMode=ShutdownMode.OnExplicitShutdown;
        var log=Path.Combine(TestDir,"native-test.log");
        File.WriteAllText(log,"");
        app.Startup+=async (s,e)=>{
            Shell win=null;
            try{
                win=new Shell();
                await win.VerifyDesktop(log);result=0;
            }catch(Exception ex){File.AppendAllText(log,ex.ToString());result=1;}
            finally{if(win!=null){win.StopSchedules();win.StopEngine();win.http.Dispose();}app.Shutdown();}
        };
        app.Run();return result;
    }
    void RenderTest(string name,int width,int height){
        var page=(FrameworkElement)Content;var size=new Size(width,height);page.Width=width;page.Height=height;
        page.Measure(size);page.Arrange(new Rect(size));page.UpdateLayout();
        var v=new DrawingVisual();using(var dc=v.RenderOpen()){dc.DrawRectangle(bg,null,new Rect(size));dc.DrawRectangle(new VisualBrush(page){AutoLayoutContent=false,ViewboxUnits=BrushMappingMode.Absolute,Viewbox=new Rect(size),Stretch=Stretch.Fill},null,new Rect(size));}
        var bmp=new RenderTargetBitmap(width,height,96,96,PixelFormats.Pbgra32);bmp.Render(v);
        var png=new PngBitmapEncoder();png.Frames.Add(BitmapFrame.Create(bmp));
        using(var dest=File.Create(Path.Combine(TestDir,name+".png")))png.Save(dest);
    }
    static void TestUpdatePreferences(){
        var fresh=LoadUpdates(UpdatePath);
        long now=DateTime.UtcNow.Ticks;
        if(fresh.Repo!="BaiLiAiChiBiJiLin/GPTAPI"||!AutoCheckDue(fresh,now))throw new Exception("Missing default source");
        fresh.Attempt=now;
        if(AutoCheckDue(fresh,now+TimeSpan.TicksPerMinute)||!AutoCheckDue(fresh,now+TimeSpan.TicksPerHour))throw new Exception("Update interval");
        WriteUpdates(UpdatePath,new UpdatePrefs{Repo="test-owner/test-repo",Enabled=false,Latest=Build.Version});
        var previous=LoadUpdates(UpdatePath);
        if(previous.Repo!="test-owner/test-repo"||previous.Enabled||previous.Latest!=null||AutoCheckDue(previous,now))throw new Exception("Lost custom update settings");
        WriteUpdates(UpdatePath,new UpdatePrefs{Repo="",Enabled=true});
        var cleared=LoadUpdates(UpdatePath);
        if(cleared.Repo!=""||cleared.Enabled||AutoCheckDue(cleared,now))throw new Exception("Update opt-out lost");
        File.WriteAllText(UpdatePath,"{}");
        bool rejected=false;
        try{LoadUpdates(UpdatePath);}catch(InvalidDataException){rejected=true;}
        if(!rejected)throw new Exception("Malformed configuration enabled");
        File.Delete(UpdatePath);
        Directory.Delete(Path.GetDirectoryName(UpdatePath));
    }
    async Task VerifyDesktop(string log){
        Action<string> ok=s=>File.AppendAllText(log,s+Environment.NewLine);
        TestUpdatePreferences();ok("Team release default, custom repo, opt-out, cooldown and bad configuration OK");
        RenderTest("native-login",1000,700);ok("Offscreen login rendered");
        if(!mockEnabled||Server!="http://127.0.0.1:19311")throw new Exception("not local");
        var engineInfo=await Pipe(new{op="version"});if(S(engineInfo,"version")!=Build.Version||S(engineInfo,"origin")!=Build.Origin)throw new Exception("Wrong engine");
        var repo=await Pipe(new{op="repo",data="https://github.com/test-owner/test-repo"});
        if(S(repo,"repo")!="test-owner/test-repo")throw new Exception("Repo");
        var team=await Pipe(new{op="repo",data="https://github.com/"+DefaultUpdateRepo+".git"});
        if(S(team,"repo")!=DefaultUpdateRepo||S(team,"version")!=Build.Version)throw new Exception("Wrong default update source");
        string guid=GuidText();
        var prep=await Pipe(new{op="prepare",data=Json(new{instance=guid,user=guid,task=guid,revision=1,mode="auto",proof=new string('0',64),action=Json(new{kind="project",action=new{type="read",path="测试/数据.md"}})})});
        if(S(prep,"action_hash").Length!=64||Strings(prep,"operations").Single()!="files")throw new Exception("Native pipe");
        ok("Rust IPC + MSI version + UTF-8 + offline update source");
        var status=(J)await Api("session");
        if(!B(status,"mock"))throw new Exception("Must be mock");
        var creds=new{username="deskci",password="Local_Only_09_test"};
        if(!B(status,"initialized")){session=(J)await Api("setup",creds);await Api("logout",new{});}
        session=(J)await Api("login",creds);
        if(S(UserData,"role")!="admin")throw new Exception("Admin login");
        ok("Mock login OK");BeginSession();RenderTest("native-main",1220,810);
        for(int i=1;i<5;i++){Palette(i);BuildWorkspace();RenderTest("native-theme"+i,920,700);}
        Palette(0);BuildWorkspace();
        await RefreshSession();var secret=GuidText();
        if(Models("chat").Length<2)throw new Exception("Models");
        modelId=S(Models("chat")[1],"id");effortId=Strings(Models("chat")[1],"reasoning_efforts").LastOrDefault()??"";
        draft="帮我整理今天的工作计划";await SendMessage();
        if(activeChat.Items.Count!=2||activeChat.Items[1].Interrupted||activeChat.Items[1].Text=="")throw new Exception("Stream: "+activeChat.Items[1].Text);
        ok("Model switch, reasoning and stream OK");RenderTest("native-chat",1152,740);
        var bytes=File.ReadAllBytes(DataFile("chats"));if(Encoding.UTF8.GetString(bytes).Contains("帮我整理今天的工作计划"))throw new Exception("plain text");
        var previous=ReadPrivate<Library>("chats");if(previous.Chats.Single().Items.Count!=2)throw new Exception("Restore");
        ok("DPAPI + local history restore OK");
        var attachment=Path.Combine(DataDir,"临时说明.txt");File.WriteAllText(attachment,secret,Utf8);
        AddFiles(new[]{attachment});
        draft="再回复一次";await SendMessage();if(activeChat.Items.Last().Interrupted)throw new Exception("Context failed");
        ok("Multi-turn stream with local attachment OK");
        var list=(object[])await Api("users");if(list.Length==0)throw new Exception("Members");
        var usage=(J)await Api("usage");if(Arr(usage,"rows").Length==0)throw new Exception("Usage");
        ok("Member list and usage");
        if(Models("image").Any()){
            draft="生成一张测试图片";await SendMessage();
            if(string.IsNullOrEmpty(activeChat.Items.Last().Image))throw new Exception("Image: "+activeChat.Items.Last().Text);
            ok("Mock image OK");
        }
        var employee=new{username="ci"+GuidText().Substring(0,10),password="LocalOnly_1986718"};
        var one=S(Models("chat")[0],"id");
        await Api("users",new{username=employee.username,password=employee.password,member_key="mock-"+GuidText(),models=new[]{one},
            operations=new[]{"files"},search=false,images=false,budget_mode="platform",monthly_micros=0});
        await Api("logout",new{});if(Obj((J)await Api("session"),"user")!=null)throw new Exception("logout");
        StopSchedules();session=(J)await Api("login",employee);
        if(!B(UserData,"must_change"))throw new Exception("must change missing");
        session=(J)await Api("password",new{old_password=employee.password,new_password="Example_p9_test"});
        BeginSession();
        if(Models("chat").Length!=1||modelId!=one||history.Chats.Count!=0||Strings(UserData,"operations").Single()!="files")throw new Exception("account isolation");
        var prevented=false;try{await Api("users");}catch{prevented=true;}
        if(!prevented)throw new Exception("member got admin data");
        var grants=await Api("operations/authorize",new{instance=S(session,"instance_id"),user=S(UserData,"id"),operations=prep["operations"],action_hash=S(prep,"action_hash")});
        if(!B((J)grants,"ok"))throw new Exception("permission handshake");
        draft="模拟成员请求";await SendMessage();if(activeChat.Items.Last().Interrupted)throw new Exception("member chat");
        ok("Employee setup, password change, scoped permission grant, denial and account separation OK");
        await Api("logout",new{});
        ok("Logout OK");
    }
}
}
#endif
