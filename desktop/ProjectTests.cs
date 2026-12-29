#if TEST_UI
using System;
using System.IO;
using System.Linq;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Automation;
using J=System.Collections.Generic.Dictionary<string,object>;

namespace GptApi {
partial class Shell {
    static void ProjectAssert(bool ok,string detail){
        if(!ok)throw new Exception("Project dialog: "+detail);
    }
    static T ProjectElement<T>(DependencyObject root,string name) where T:FrameworkElement{
        var control=root as T;
        if(control!=null&&(control.Name==name||AutomationProperties.GetName(control)==name))return control;
        foreach(var item in LogicalTreeHelper.GetChildren(root).OfType<DependencyObject>()){
            var found=ProjectElement<T>(item,name);
            if(found!=null)return found;
        }
        return null;
    }
    void ProjectClick(string name){
        var b=ProjectElement<Button>((DependencyObject)Content,name);
        ProjectAssert(b!=null&&b.IsEnabled,"inactive "+name);
        b.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent));
    }
    void CheckProjectDialog(){
        var old=workspaceTask;string original="尚未发送的草稿";
        draft=original;BuildWorkspace();
        var first=Path.Combine(TestDir,"产品设计");
        var second=Path.Combine(TestDir,"素材库");
        Directory.CreateDirectory(Path.Combine(first,".git"));
        Directory.CreateDirectory(second);
        int requests=0;bool cancelled=false;
        string next=first;string active=null;
        mockSource=(scope,step)=>{
            var data=Parse(Json(step));
            requests++;
            if(S(data,"kind")=="pick_source"){
                if(cancelled)throw new OperationCanceledException("未选择项目目录。");
                return Task.FromResult(new J{{"root",next},{"bookmark",next==first?"local-one":"local-two"}});
            }
            ProjectAssert(S(data,"kind")=="use_source"&&S(data,"root")==""&&scope!=old,"scope");
            active=S(data,"bookmark");
            return Task.FromResult(new J{{"root",active=="local-one"?first:second}});
        };
        ProjectClick("创建项目");
        RenderTest("project-dark",930,610);
        ProjectClick("SaveProject");
        ProjectAssert(projectOverlay!=null&&requests==0&&history.Projects.Count==0,"empty name");
        cancelled=true;ProjectClick("AddSource");cancelled=false;
        ProjectAssert(ProjectElement<TextBlock>(projectOverlay,"ProjectNotice").Text=="","cancel picker");
        ProjectClick("AddSource");
        ProjectAssert(ProjectElement<TextBox>(projectOverlay,"ProjectName").Text=="产品设计","suggest name");
        ProjectClick("关闭");
        ProjectAssert(workspaceTask==old&&draft==original&&history.Projects.Count==0&&active==null,"cancel keeps prior state");

        Palette(0);BuildWorkspace();Projects();RenderTest("project",930,610);
        var field=ProjectElement<TextBox>(projectOverlay,"ProjectName");
        field.Text="测试项目";ProjectClick("AddSource");ProjectClick("AddSource");
        ProjectAssert(ProjectElement<TextBlock>(projectOverlay,"ProjectNotice").Text.Contains("已经添加"),"duplicate");
        next=second;ProjectClick("AddSource");
        ProjectAssert(field.Text=="测试项目","custom name");
        RenderTest("project-sources",930,610);
        ProjectClick("移除文件夹");next=first;ProjectClick("AddSource");
        ProjectClick("设为主目录 产品设计");ProjectClick("SaveProject");
        ProjectAssert(projectOverlay==null&&draft==original&&project=="测试项目"&&active=="local-one"&&workspaceRoot==first&&
            WorkspaceGit&&workspaceTask!=old&&ProjectSources(project).Count==2,"create and activate");
        ProjectAssert(ReadPrivate<Library>("chats").Sources.Count==2&&!BackupJson().Contains("local-one")&&!BackupJson().Contains("素材库"),"local only");
        var priorTask=workspaceTask;
        Projects();ProjectClick("AddSource");ProjectClick("关闭");
        ProjectAssert(workspaceTask==priorTask&&workspaceRoot==first&&WorkspaceGit,"cancel after an existing folder is bound");
        Projects();ProjectElement<TextBox>(projectOverlay,"ProjectName").Text="  测试项目  ";ProjectClick("SaveProject");
        ProjectAssert(history.Projects.Count==1&&projectOverlay!=null,"duplicate project name");
        ProjectClick("关闭");NewThread();
        ProjectAssert(workspaceRoot==""&&!WorkspaceGit,"no implicit access on new chat");
        ConnectSource(ProjectSources(project)[1]);
        ProjectAssert(workspaceRoot==second&&!WorkspaceGit&&active=="local-two","switch folder");
        var sample=new Chat{Id=GuidText(),Project=project,Title="示例对话"};history.Chats.Add(sample);
        ProjectEditor(project);ProjectElement<TextBox>(projectOverlay,"ProjectName").Text="改名";
        ProjectClick("SaveProject");
        ProjectAssert(sample.Project=="改名"&&ProjectSources(project).Count==2,"rename");
        var dataPath=DataDir;
        bool rejected=false;
        try{
            DataDir="";
            StoreProject(project,"写入失败",ProjectSources(project));
        }catch(IOException){rejected=true;}
        finally{DataDir=dataPath;}
        ProjectAssert(rejected&&sample.Project=="改名"&&history.Projects.Contains("改名")&&ProjectSources("改名").Count==2,"atomic rollback");
        StoreProject(project,null,null);
        ProjectAssert(sample.Project==""&&history.Chats.Contains(sample)&&history.Sources.Count==0&&Directory.Exists(first),"remove");
        history.Chats.Remove(sample);project="";NewThread();
        var ops=UserData["operations"];UserData["operations"]=new string[0];
        Projects();ProjectAssert(ProjectElement<Button>(projectOverlay,"AddSource")==null,"files permission");
        ProjectElement<TextBox>(projectOverlay,"ProjectName").Text="仅聊天";ProjectClick("SaveProject");
        ProjectAssert(project=="仅聊天"&&workspaceRoot==""&&history.Sources.Count==0,"name only");
        StoreProject(project,null,null);project="";UserData["operations"]=ops;mockSource=null;
        Palette(2);NewThread();
    }
}
}
#endif
